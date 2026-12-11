//! Saved logins in the window: which accounts the page is offered, filling the one the
//! user picks, offering to keep a login the user signed in with, and managing the vault.

use std::{
    cell::{Cell, RefCell},
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use gtk::prelude::*;
use serde_json::json;
use url::Url;
use zeroize::Zeroizing;

use super::Ui;
use crate::{
    address::WebOrigin,
    chrome::{
        PasswordActiveMode, PasswordChoice, PasswordHelperOption, PasswordSettingsView,
        PasswordsIntent, SaveAnswer, SaveOffer, SelectedPasswordProvider, Toast,
    },
    login_helper::{self, ConfiguredProvider, LoginHelper},
    logins::{
        autofill::{self, Autofill, Looked, Seen, Settled, Step},
        Change, CsvImportOutcome, CsvImportPreview, Login, LoginProvider, Logins, LoginsError,
        Reply, Source, MAX_CSV_IMPORT_BYTES,
    },
    pages::LoginEvent,
    secret::Secret,
};

pub(super) struct PendingCsvImport {
    file_name: String,
    bytes: Zeroizing<Vec<u8>>,
    preview: CsvImportPreview,
}

const UNDO_TTL: Duration = Duration::from_secs(10);

pub(super) fn open_vault(
    data_dir: &Path,
    #[cfg(feature = "sync")] sync_config: &crate::pages::SyncConfig,
) -> Option<Arc<Logins>> {
    #[cfg(all(feature = "sync", any(test, debug_assertions, feature = "gui-smoke")))]
    let opened = match sync_config.secret_store {
        crate::pages::SecretStoreKind::File => Logins::open_with(
            data_dir,
            Box::new(crate::secrets::FileSecret::new(
                data_dir,
                crate::secrets::Purpose::Logins,
            )),
        ),
        crate::pages::SecretStoreKind::Keyring => Logins::open(data_dir),
    };
    #[cfg(not(all(feature = "sync", any(test, debug_assertions, feature = "gui-smoke"))))]
    let opened = {
        #[cfg(feature = "sync")]
        let _ = sync_config;
        Logins::open(data_dir)
    };
    match opened {
        Ok(vault) => Some(Arc::new(vault)),
        Err(error) => {
            eprintln!("Canopy: saved logins are unavailable. {error}");
            None
        }
    }
}

enum ActiveProvider {
    Vault(Rc<dyn LoginProvider>),
    Helper(Rc<dyn LoginProvider>),
    Off,
    Unavailable,
}

/// Holds both the shared Canopy vault (for management, sync, and never-save rules)
/// and the active autofill provider (vault, external helper, off, or unavailable).
pub struct LoginSources {
    vault: RefCell<Option<Arc<Logins>>>,
    provider: RefCell<ActiveProvider>,
    generation: Cell<u64>,
    drivers: RefCell<Vec<Weak<LoginDriver>>>,
}

impl LoginSources {
    pub fn from_vault(data_dir: &Path, vault: Option<Arc<Logins>>) -> (Self, Option<String>) {
        let mut problem = None;
        let active_vault = |v: &Option<Arc<Logins>>| match v {
            Some(v) => ActiveProvider::Vault(Rc::new(v.clone())),
            None => ActiveProvider::Unavailable,
        };
        let provider = match login_helper::configured(data_dir) {
            ConfiguredProvider::Vault => active_vault(&vault),
            ConfiguredProvider::Off => ActiveProvider::Off,
            ConfiguredProvider::Helper(name) => match LoginHelper::find(&name) {
                Ok(helper) => ActiveProvider::Helper(Rc::new(helper)),
                Err(error) => {
                    problem = Some(format!(
                        "{error} Saved logins come from the vault on this computer for now."
                    ));
                    active_vault(&vault)
                }
            },
        };
        (
            Self {
                vault: RefCell::new(vault),
                provider: RefCell::new(provider),
                generation: Cell::new(0),
                drivers: RefCell::default(),
            },
            problem,
        )
    }

    pub fn vault(&self) -> Option<Arc<Logins>> {
        self.vault.borrow().clone()
    }

    pub fn set_vault(&self, vault: Arc<Logins>) {
        *self.vault.borrow_mut() = Some(vault.clone());
        let replace_provider = matches!(
            *self.provider.borrow(),
            ActiveProvider::Vault(_) | ActiveProvider::Unavailable
        );
        if replace_provider {
            *self.provider.borrow_mut() = ActiveProvider::Vault(Rc::new(vault));
            self.bump_generation();
        }
    }

    pub fn provider(&self) -> Option<Rc<dyn LoginProvider>> {
        match &*self.provider.borrow() {
            ActiveProvider::Vault(provider) | ActiveProvider::Helper(provider) => {
                Some(provider.clone())
            }
            ActiveProvider::Off | ActiveProvider::Unavailable => None,
        }
    }

    pub fn set_provider(&self, provider: Rc<dyn LoginProvider>) {
        *self.provider.borrow_mut() = ActiveProvider::Helper(provider);
        self.bump_generation();
    }

    pub fn use_vault(&self) {
        let next = match self.vault() {
            Some(vault) => ActiveProvider::Vault(Rc::new(vault)),
            None => ActiveProvider::Unavailable,
        };
        *self.provider.borrow_mut() = next;
        self.bump_generation();
    }

    pub fn disable(&self) {
        *self.provider.borrow_mut() = ActiveProvider::Off;
        self.bump_generation();
    }

    pub fn provider_name(&self) -> Option<String> {
        self.provider().map(|provider| provider.name())
    }

    pub fn provider_is_vault(&self) -> bool {
        matches!(*self.provider.borrow(), ActiveProvider::Vault(_))
    }

    fn active_view(&self) -> (PasswordActiveMode, Option<String>) {
        match &*self.provider.borrow() {
            ActiveProvider::Vault(provider) => (PasswordActiveMode::Vault, Some(provider.name())),
            ActiveProvider::Helper(provider) => (PasswordActiveMode::Helper, Some(provider.name())),
            ActiveProvider::Off => (PasswordActiveMode::Off, None),
            ActiveProvider::Unavailable => (PasswordActiveMode::Unavailable, None),
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    fn bump_generation(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    pub fn register_driver(&self, driver: &Rc<LoginDriver>) {
        let mut drivers = self.drivers.borrow_mut();
        drivers.retain(|weak| weak.strong_count() > 0);
        drivers.push(Rc::downgrade(driver));
    }

    pub fn notify_provider_changed(&self) {
        let live: Vec<Rc<LoginDriver>> = {
            let mut drivers = self.drivers.borrow_mut();
            drivers.retain(|weak| weak.strong_count() > 0);
            drivers.iter().filter_map(Weak::upgrade).collect()
        };
        for driver in live {
            driver.on_provider_changed();
        }
    }

    pub fn saves_allowed(&self, origin: &WebOrigin) -> bool {
        self.vault()
            .is_none_or(|vault| vault.saves_allowed(origin).unwrap_or(true))
    }

    pub fn never_save(&self, origin: &WebOrigin) -> Result<()> {
        let vault = self.vault().context("Canopy vault is unavailable.")?;
        vault.never_save(origin)?;
        Ok(())
    }
}

/// Surface-specific chrome and page hooks driven by `LoginDriver` (main window or popup).
pub trait LoginBar {
    fn offer_logins(&self, offer: u64, usernames: &[String]);
    fn logins_locked(&self, keeper: Option<&str>);
    fn offer_save(&self, offer: Option<&SaveOffer>);
    fn toast_info(&self, message: String);
    fn report_error(&self, message: &str);
    fn fill(
        &self,
        origin: &WebOrigin,
        username: &str,
        password: &Secret,
        on_error: Box<dyn FnOnce(String)>,
    );
    fn on_never_saved(&self) {}
}

/// Bridges `Autofill` state transitions to a `LoginBar` and async `LoginProvider` lookups.
pub struct LoginDriver {
    sources: Rc<LoginSources>,
    bar: Weak<dyn LoginBar>,
    autofill: RefCell<Autofill>,
    sweep_id: Cell<u64>,
}

impl LoginDriver {
    pub fn new(sources: Rc<LoginSources>, bar: Weak<dyn LoginBar>) -> Rc<Self> {
        let provider_name = sources.provider_name().unwrap_or_default();
        let driver = Rc::new(Self {
            sources: sources.clone(),
            bar,
            autofill: RefCell::new(Autofill::new(provider_name)),
            sweep_id: Cell::new(0),
        });
        sources.register_driver(&driver);
        driver
    }

    pub fn on_event(self: &Rc<Self>, event: LoginEvent) {
        let seen = match event {
            LoginEvent::NewDocument => Seen::NewDocument,
            LoginEvent::Fields {
                page,
                username,
                password,
                asks_password,
            } => Seen::Fields {
                page,
                username,
                password,
                asks: asks_password,
            },
            LoginEvent::Sent(login) => Seen::Sent(login),
        };
        let steps = self.autofill.borrow_mut().seen(seen, Instant::now());
        self.apply_steps(steps);
    }

    pub fn on_provider_changed(self: &Rc<Self>) {
        let name = self.sources.provider_name().unwrap_or_default();
        let steps = self.autofill.borrow_mut().provider_changed(name);
        self.apply_steps(steps);
    }

    pub fn refresh(self: &Rc<Self>) {
        let steps = self.autofill.borrow_mut().refresh();
        self.apply_steps(steps);
    }

    pub fn consider_save(self: &Rc<Self>, login: Login) {
        let steps = self.autofill.borrow_mut().consider_save(login);
        self.apply_steps(steps);
    }

    pub fn script_closed(self: &Rc<Self>) -> Option<Login> {
        self.autofill.borrow_mut().script_closed(Instant::now())
    }

    pub fn unlock(self: &Rc<Self>) {
        let Some(provider) = self.sources.provider() else {
            return;
        };
        let generation = self.sources.generation();
        let weak = Rc::downgrade(self);
        provider.unlock(Box::new(move |unlocked| {
            let Some(driver) = weak.upgrade() else {
                return;
            };
            if driver.sources.generation() != generation {
                return;
            }
            match unlocked {
                Ok(true) => driver.on_provider_changed(),
                Ok(false) => {}
                Err(error) => {
                    if let Some(bar) = driver.bar.upgrade() {
                        bar.report_error(&error.to_string());
                    }
                }
            }
        }));
    }

    pub fn fill(self: &Rc<Self>, offer: u64, index: usize) -> Result<()> {
        let login = self
            .autofill
            .borrow()
            .pick(offer, index)
            .context("That login is no longer offered for this page.")?;
        let provider = self
            .sources
            .provider()
            .context("Saved logins are unavailable.")?;
        let password = provider.password(&login)?;
        if self.sources.provider_is_vault() {
            if let Some(vault) = self.sources.vault() {
                let _ = vault.touch_used(login.id, now_ms());
            }
        }
        let bar = self.bar.upgrade().context("The window closed.")?;
        let weak_bar = self.bar.clone();
        bar.fill(
            &login.origin,
            &login.username,
            &password,
            Box::new(move |message| {
                if let Some(bar) = weak_bar.upgrade() {
                    bar.report_error(&message);
                }
            }),
        );
        Ok(())
    }

    pub fn answer_save(self: &Rc<Self>, offer: u64, answer: SaveAnswer) -> Result<()> {
        let (settled, steps) = self.autofill.borrow_mut().answer(offer, answer);
        self.apply_steps(steps);
        match settled {
            Settled::Nothing => Ok(()),
            Settled::Never(origin) => {
                self.sources.never_save(&origin)?;
                if let Some(bar) = self.bar.upgrade() {
                    let host = origin_host(&origin);
                    bar.toast_info(format!("Won't ask to save logins for {host}."));
                    bar.on_never_saved();
                }
                Ok(())
            }
            Settled::Save(login) => {
                let provider = self
                    .sources
                    .provider()
                    .context("Saved logins are unavailable.")?;
                let name = provider.name();
                let weak_bar = self.bar.clone();
                provider.save(
                    login,
                    Box::new(move |reply| {
                        let Some(bar) = weak_bar.upgrade() else {
                            return;
                        };
                        match reply {
                            Ok(Reply::Ready(())) => {
                                bar.toast_info(format!("Login saved in {name}."))
                            }
                            Ok(Reply::Locked) => bar.report_error(&format!(
                                "{name} is locked, so the login was not saved. Unlock it and sign in again."
                            )),
                            Err(error) => bar.report_error(&error.to_string()),
                        }
                    }),
                );
                Ok(())
            }
        }
    }
    fn apply_steps(self: &Rc<Self>, steps: Vec<Step>) {
        let Some(bar) = self.bar.upgrade() else {
            return;
        };
        for step in steps {
            match step {
                Step::LookUp { ticket, page } => {
                    let Some(provider) = self.sources.provider() else {
                        continue;
                    };
                    let asked = provider.clone();
                    let weak = Rc::downgrade(self);
                    let page_for_cb = page.clone();
                    provider.for_page(
                        &page,
                        Box::new(move |accounts| {
                            let Some(driver) = weak.upgrade() else {
                                return;
                            };
                            let is_offer = driver.autofill.borrow().is_offer_lookup(ticket);
                            let error_msg = accounts
                                .as_ref()
                                .err()
                                .filter(|_| is_offer)
                                .map(|error| error.to_string());
                            let saves_allowed = WebOrigin::of(&page_for_cb)
                                .is_none_or(|origin| driver.sources.saves_allowed(&origin));
                            let next = driver.autofill.borrow_mut().looked(
                                ticket,
                                Looked {
                                    accounts,
                                    saves_allowed,
                                },
                                &*asked,
                                Instant::now(),
                            );
                            driver.apply_steps(next);
                            if let (Some(msg), Some(bar)) = (error_msg, driver.bar.upgrade()) {
                                bar.report_error(&msg);
                            }
                        }),
                    );
                }
                Step::Offer { offer, usernames } => bar.offer_logins(offer, &usernames),
                Step::Locked(keeper) => bar.logins_locked(keeper.as_deref()),
                Step::AskSave(offer) => {
                    bar.offer_save(offer.as_ref());
                    if offer.is_some() {
                        let sweep_id = self.sweep_id.get().wrapping_add(1);
                        self.sweep_id.set(sweep_id);
                        let weak = Rc::downgrade(self);
                        glib::timeout_add_local_once(autofill::OFFER_LIFE, move || {
                            if let Some(driver) =
                                weak.upgrade().filter(|d| d.sweep_id.get() == sweep_id)
                            {
                                let next = driver.autofill.borrow_mut().sweep(Instant::now());
                                driver.apply_steps(next);
                            }
                        });
                    }
                }
            }
        }
    }
}

impl LoginBar for Ui {
    fn offer_logins(&self, offer: u64, usernames: &[String]) {
        let names: Vec<&str> = usernames.iter().map(String::as_str).collect();
        self.chrome.offer_logins(offer, &names);
    }

    fn logins_locked(&self, keeper: Option<&str>) {
        self.chrome.logins_locked(keeper);
    }

    fn offer_save(&self, offer: Option<&SaveOffer>) {
        self.chrome.offer_save(offer);
    }

    fn toast_info(&self, message: String) {
        self.chrome.toast(Toast::Info(message));
    }

    fn report_error(&self, message: &str) {
        Ui::report_error(self, message);
    }

    fn fill(
        &self,
        origin: &WebOrigin,
        username: &str,
        password: &Secret,
        on_error: Box<dyn FnOnce(String)>,
    ) {
        if let Err(error) = self
            .pages
            .fill_login(origin, username, password, move |result| {
                if let Err(error) = result {
                    on_error(error.to_string());
                }
            })
        {
            self.report_error(&error.to_string());
        }
    }

    fn on_never_saved(&self) {
        self.refresh_passwords_modal();
    }
}

impl Ui {
    /// Reads saved logins from `provider` from now on.
    pub fn set_login_provider(&self, provider: Rc<dyn LoginProvider>) {
        self.login_sources.set_provider(provider);
        self.login_sources.notify_provider_changed();
        self.show_password_settings();
        self.refresh_passwords_modal();
    }

    /// Replaces the local Canopy vault instance (used by tests to avoid system keyring access).
    pub fn set_login_vault(&self, vault: Arc<Logins>) {
        self.login_sources.set_vault(vault);
        self.login_sources.notify_provider_changed();
        self.show_password_settings();
        self.refresh_passwords_modal();
    }

    pub fn login_vault(&self) -> Option<Arc<Logins>> {
        self.login_sources.vault()
    }

    pub fn clipboard(&self) -> &super::clipboard::SecretClipboard {
        &self.clipboard
    }

    pub(super) fn refresh_passwords_modal(&self) {
        if self.passwords_open.get() {
            if let Err(error) = self.send_passwords_state() {
                self.report_error(&error.to_string());
            }
        }
    }

    fn refresh_active_vault(&self) {
        if self.login_sources.provider_is_vault() {
            self.login_driver.refresh();
        }
    }

    #[cfg(feature = "sync")]
    pub(super) fn synced_logins_changed(&self) {
        self.refresh_active_vault();
        self.refresh_passwords_modal();
    }

    pub(super) fn show_password_settings(&self) {
        let (active_mode, active_name) = self.login_sources.active_view();
        let selected = match login_helper::configured(&self.data_dir) {
            ConfiguredProvider::Vault => SelectedPasswordProvider::Vault,
            ConfiguredProvider::Off => SelectedPasswordProvider::Off,
            ConfiguredProvider::Helper(name) => SelectedPasswordProvider::Helper {
                display_name: LoginHelper::configured_display_name(&name),
                name,
            },
        };
        let helpers = LoginHelper::discover()
            .into_iter()
            .map(|helper| PasswordHelperOption {
                name: helper.name,
                display_name: helper.display_name,
            })
            .collect();
        self.chrome.password_settings(&PasswordSettingsView {
            active_mode,
            active_name,
            selected,
            helpers,
        });
    }

    pub(super) fn choose_password_provider(&self, choice: PasswordChoice) -> Result<()> {
        let result = match choice {
            PasswordChoice::Vault => {
                login_helper::configure(&self.data_dir, &ConfiguredProvider::Vault)
                    .map(|()| self.login_sources.use_vault())
            }
            PasswordChoice::Off => {
                login_helper::configure(&self.data_dir, &ConfiguredProvider::Off)
                    .map(|()| self.login_sources.disable())
            }
            PasswordChoice::Helper(name) => LoginHelper::find(&name).and_then(|helper| {
                login_helper::configure(&self.data_dir, &ConfiguredProvider::Helper(name))?;
                self.login_sources.set_provider(Rc::new(helper));
                Ok(())
            }),
        };
        if result.is_ok() {
            self.login_sources.notify_provider_changed();
            self.refresh_passwords_modal();
        }
        self.show_password_settings();
        result
    }

    pub(super) fn popup_logins(&self) -> Rc<crate::pages::PopupLogins> {
        let weak = self.me.clone();
        let handoff_save = Rc::new(move |login| {
            if let Some(ui) = weak.upgrade() {
                ui.login_driver.consider_save(login);
            }
        });
        let weak = self.me.clone();
        let notify_info = Rc::new(move |message| {
            if let Some(ui) = weak.upgrade() {
                ui.chrome.toast(Toast::Info(message));
            }
        });
        let weak = self.me.clone();
        let notify_error = Rc::new(move |message: String| {
            if let Some(ui) = weak.upgrade() {
                Ui::report_error(&ui, &message);
            }
        });
        let weak = self.me.clone();
        let on_never_saved = Rc::new(move || {
            if let Some(ui) = weak.upgrade() {
                if ui.passwords_open.get() {
                    let _ = ui.send_passwords_state();
                }
            }
        });
        let weak = self.me.clone();
        let is_fill_shortcut = Rc::new(move |window: &gtk::Window, event: &gdk::EventKey| {
            let Some(ui) = weak.upgrade() else {
                return false;
            };
            let keymap = gdk::Keymap::for_display(&window.display());
            let combo = crate::shortcuts::KeyCombo::from_event(event, keymap.as_ref());
            let matches = ui.shortcuts.borrow().bindings().resolve(combo)
                == Some(crate::shortcuts::Shortcut::FillLogin);
            matches
        });
        Rc::new(crate::pages::PopupLogins {
            sources: self.login_sources.clone(),
            handoff_save,
            notify_info,
            notify_error,
            on_never_saved,
            is_fill_shortcut,
        })
    }

    pub(super) fn login_event(&self, event: LoginEvent) {
        self.login_driver.on_event(event);
    }

    pub(super) fn unlock_logins(&self) {
        self.login_driver.unlock();
    }

    pub(super) fn fill_login(&self, offer: u64, index: usize) -> Result<()> {
        self.login_driver.fill(offer, index)
    }

    pub(super) fn answer_save(&self, offer: u64, answer: SaveAnswer) -> Result<()> {
        self.login_driver.answer_save(offer, answer)
    }

    pub(super) fn handle_passwords(&self, intent: PasswordsIntent) -> Result<()> {
        match intent {
            PasswordsIntent::Open => {
                self.passwords_open.set(true);
                *self.passwords_query.borrow_mut() = String::new();
                self.send_passwords_state()
            }
            PasswordsIntent::Close => {
                self.passwords_open.set(false);
                self.deleted_login.borrow_mut().take();
                self.pending_csv_import.borrow_mut().take();
                Ok(())
            }
            PasswordsIntent::Search(query) => {
                *self.passwords_query.borrow_mut() = query;
                self.send_passwords_state()
            }
            PasswordsIntent::Reveal(id) => {
                let vault = self.require_vault()?;
                let secret = vault.secret(id)?;
                self.chrome.passwords_revealed(id, &secret);
                Ok(())
            }
            PasswordsIntent::CopyPassword(id) => {
                let vault = self.require_vault()?;
                let secret = vault.secret(id)?;
                if self.clipboard.copy_secret(secret) {
                    self.chrome.toast(Toast::Info("Password copied".into()));
                } else {
                    self.report_error("Could not copy password to the clipboard.");
                }
                Ok(())
            }
            PasswordsIntent::CopyUsername(id) => {
                let vault = self.require_vault()?;
                let entry = vault
                    .entries("")?
                    .into_iter()
                    .find(|entry| entry.id == id)
                    .ok_or(LoginsError::Gone)?;
                self.clipboard.copy_text(&entry.username);
                self.chrome.toast(Toast::Info("Username copied".into()));
                Ok(())
            }
            PasswordsIntent::Add {
                origin,
                username,
                password,
            } => {
                let origin = match normalize_origin(&origin) {
                    Ok(origin) => origin,
                    Err(message) => {
                        self.chrome
                            .passwords_form_reply(false, Some("origin"), Some(message));
                        return Ok(());
                    }
                };
                if password.expose().is_empty() {
                    self.chrome.passwords_form_reply(
                        false,
                        Some("password"),
                        Some("Enter a password."),
                    );
                    return Ok(());
                }
                let vault = match self.require_vault() {
                    Ok(vault) => vault,
                    Err(error) => {
                        self.chrome
                            .passwords_form_reply(false, None, Some(&error.to_string()));
                        return Ok(());
                    }
                };
                let login = Login {
                    origin,
                    username: username.trim().to_owned(),
                    password,
                    last_used: now_ms(),
                };
                match vault.add(login) {
                    Ok(_) => {
                        self.chrome.passwords_form_reply(true, None, None);
                        self.refresh_active_vault();
                        self.send_passwords_state()?;
                        self.chrome.toast(Toast::Info("Login added".into()));
                    }
                    Err(LoginsError::Taken) => {
                        self.chrome.passwords_form_reply(
                            false,
                            Some("username"),
                            Some(&LoginsError::Taken.to_string()),
                        );
                    }
                    Err(error) => {
                        self.chrome
                            .passwords_form_reply(false, None, Some(&error.to_string()));
                    }
                }
                Ok(())
            }
            PasswordsIntent::Update {
                id,
                origin,
                username,
                password,
            } => {
                let origin = match normalize_origin(&origin) {
                    Ok(origin) => origin,
                    Err(message) => {
                        self.chrome
                            .passwords_form_reply(false, Some("origin"), Some(message));
                        return Ok(());
                    }
                };
                let vault = match self.require_vault() {
                    Ok(vault) => vault,
                    Err(error) => {
                        self.chrome
                            .passwords_form_reply(false, None, Some(&error.to_string()));
                        return Ok(());
                    }
                };
                let change = Change {
                    origin: Some(origin),
                    username: Some(username.trim().to_owned()),
                    password,
                };
                match vault.change(id, change) {
                    Ok(()) => {
                        self.chrome.passwords_form_reply(true, None, None);
                        self.refresh_active_vault();
                        self.send_passwords_state()?;
                        self.chrome.toast(Toast::Info("Login updated".into()));
                    }
                    Err(LoginsError::Taken) => {
                        self.chrome.passwords_form_reply(
                            false,
                            Some("username"),
                            Some(&LoginsError::Taken.to_string()),
                        );
                    }
                    Err(error) => {
                        self.chrome
                            .passwords_form_reply(false, None, Some(&error.to_string()));
                    }
                }
                Ok(())
            }
            PasswordsIntent::Delete(id) => {
                let vault = self.require_vault()?;
                let deleted = vault.delete(id)?;
                let token = self.deleted_token.get().wrapping_add(1);
                self.deleted_token.set(token);
                *self.deleted_login.borrow_mut() = Some((token, deleted));
                let weak = self.me.clone();
                glib::timeout_add_local_once(UNDO_TTL, move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.deleted_login
                            .borrow_mut()
                            .take_if(|(held, _)| *held == token);
                    }
                });
                self.refresh_active_vault();
                self.send_passwords_state()?;
                self.chrome.login_removed(token, "Login removed".into());
                Ok(())
            }
            PasswordsIntent::UndoDelete(token) => {
                let Some((_, deleted)) = self
                    .deleted_login
                    .borrow_mut()
                    .take_if(|(held, _)| *held == token)
                else {
                    return Ok(());
                };
                let vault = self.require_vault()?;
                vault.restore(deleted)?;
                self.refresh_active_vault();
                if self.passwords_open.get() {
                    self.send_passwords_state()?;
                }
                self.chrome.toast(Toast::Info("Login restored".into()));
                Ok(())
            }
            PasswordsIntent::AllowSave(raw_origin) => {
                let origin = normalize_origin(&raw_origin).map_err(anyhow::Error::msg)?;
                let vault = self.require_vault()?;
                vault.allow_save(&origin)?;
                self.send_passwords_state()
            }
            PasswordsIntent::ExportCsv => {
                let vault = self.require_vault()?;
                let dialog = gtk::FileChooserNative::new(
                    Some("Export passwords as CSV"),
                    Some(&self.window),
                    gtk::FileChooserAction::Save,
                    Some("Export"),
                    Some("Cancel"),
                );
                dialog.set_do_overwrite_confirmation(true);
                dialog.set_current_name("canopy-passwords.csv");
                let filter = gtk::FileFilter::new();
                filter.set_name(Some("CSV files"));
                filter.add_pattern("*.csv");
                dialog.add_filter(filter);
                if dialog.run() == gtk::ResponseType::Accept {
                    if let Some(path) = dialog.filename() {
                        let count = export_csv_atomic(&vault, &path)?;
                        let label = if count == 1 {
                            "Exported 1 login.".to_owned()
                        } else {
                            format!("Exported {count} logins.")
                        };
                        self.chrome.toast(Toast::Info(label));
                    }
                }
                Ok(())
            }
            PasswordsIntent::ImportCsv => {
                let vault = self.require_vault()?;
                let dialog = gtk::FileChooserNative::new(
                    Some("Import passwords from CSV"),
                    Some(&self.window),
                    gtk::FileChooserAction::Open,
                    Some("Import"),
                    Some("Cancel"),
                );
                let filter = gtk::FileFilter::new();
                filter.set_name(Some("CSV files"));
                filter.add_pattern("*.csv");
                dialog.add_filter(filter);
                if dialog.run() == gtk::ResponseType::Accept {
                    if let Some(path) = dialog.filename() {
                        match read_csv_bounded(&path) {
                            Ok(bytes) => match vault.preview_csv_import(&bytes) {
                                Ok(preview) => {
                                    let file_name = path
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| "passwords.csv".to_owned());
                                    *self.pending_csv_import.borrow_mut() =
                                        Some(PendingCsvImport {
                                            file_name,
                                            bytes,
                                            preview,
                                        });
                                    self.send_passwords_state()?;
                                }
                                Err(error) => {
                                    self.chrome.toast(Toast::Error(error.to_string()));
                                }
                            },
                            Err(error) => {
                                self.chrome.toast(Toast::Error(error.to_string()));
                            }
                        }
                    }
                }
                Ok(())
            }
            PasswordsIntent::ConfirmImportCsv(policy) => {
                let vault = self.require_vault()?;
                let outcome = {
                    let pending_ref = self.pending_csv_import.borrow();
                    let Some(pending) = pending_ref.as_ref() else {
                        return Ok(());
                    };
                    vault.import_csv(&pending.bytes, policy)?
                };
                self.pending_csv_import.borrow_mut().take();
                self.refresh_active_vault();
                self.send_passwords_state()?;
                self.chrome
                    .toast(Toast::Info(format_csv_import_outcome(outcome)));
                Ok(())
            }
            PasswordsIntent::CancelImportCsv => {
                self.pending_csv_import.borrow_mut().take();
                self.send_passwords_state()
            }
        }
    }

    fn require_vault(&self) -> Result<Arc<Logins>> {
        self.login_sources
            .vault()
            .context("Canopy vault is unavailable.")
    }

    fn send_passwords_state(&self) -> Result<()> {
        let query = self.passwords_query.borrow().clone();
        let (active_mode, provider) = self.login_sources.active_view();
        let provider_is_vault = self.login_sources.provider_is_vault();
        let Some(vault) = self.login_sources.vault() else {
            self.chrome.passwords_state(json!({
                "query": query,
                "entries": [],
                "neverSave": [],
                "activeMode": active_mode,
                "provider": provider,
                "providerIsVault": provider_is_vault,
                "held": 0,
                "available": false,
            }));
            return Ok(());
        };
        let entries = vault.entries(&query)?;
        let never_saves = vault.never_saves()?;
        let summary = vault.summary()?;
        let rows: Vec<_> = entries
            .into_iter()
            .map(|entry| {
                let source = match &entry.source {
                    Source::Saved => "canopy",
                    Source::Imported { from } => from.as_str(),
                };
                json!({
                    "id": entry.id.value(),
                    "site": origin_host(&entry.origin),
                    "origin": entry.origin.as_str(),
                    "username": entry.username,
                    "source": source,
                    "changedMs": entry.changed_ms,
                })
            })
            .collect();
        let never_rows: Vec<_> = never_saves
            .into_iter()
            .map(|origin| {
                json!({
                    "origin": origin.as_str(),
                    "site": origin_host(&origin),
                })
            })
            .collect();
        let import_preview = self.pending_csv_import.borrow().as_ref().map(|pending| {
            json!({
                "fileName": pending.file_name,
                "totalRows": pending.preview.total_rows,
                "newCount": pending.preview.new_count,
                "conflictCount": pending.preview.conflict_count,
                "skippedInvalid": pending.preview.skipped_invalid,
            })
        });
        self.chrome.passwords_state(json!({
            "query": query,
            "entries": rows,
            "neverSave": never_rows,
            "activeMode": active_mode,
            "provider": provider,
            "providerIsVault": provider_is_vault,
            "held": summary.held,
            "available": true,
            "importPreview": import_preview,
        }));
        Ok(())
    }
}

pub(crate) fn normalize_origin(raw: &str) -> std::result::Result<WebOrigin, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a site address.");
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    let url = Url::parse(&candidate).map_err(|_| "Enter a valid http:// or https:// site.")?;
    WebOrigin::of(&url).ok_or("Enter a valid http:// or https:// site.")
}

pub(crate) fn export_csv_atomic(vault: &Logins, destination: &Path) -> Result<usize> {
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let tmp_path = temp_export_path(parent);
    let result = (|| -> Result<usize> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp_path)
            .context("Could not create the export file.")?;
        let count = vault.export_csv(&mut file)?;
        file.sync_all()
            .context("Could not flush the export file.")?;
        drop(file);
        std::fs::rename(&tmp_path, destination).context("Could not save the export file.")?;
        Ok(count)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

fn temp_export_path(dir: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    dir.join(format!(
        ".canopy-passwords-export-{}-{nanos}.tmp",
        std::process::id()
    ))
}

fn read_csv_bounded(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let file = std::fs::File::open(path).context("Could not open the CSV file.")?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take((MAX_CSV_IMPORT_BYTES as u64) + 1)
        .read_to_end(&mut bytes)
        .context("Could not read the CSV file.")?;
    if bytes.len() > MAX_CSV_IMPORT_BYTES {
        anyhow::bail!("The CSV file exceeds the 16 MB import limit.");
    }
    Ok(bytes)
}

fn format_csv_import_outcome(outcome: CsvImportOutcome) -> String {
    let mut parts = Vec::new();
    if outcome.added > 0 {
        parts.push(if outcome.added == 1 {
            "1 added".to_owned()
        } else {
            format!("{} added", outcome.added)
        });
    }
    if outcome.updated > 0 {
        parts.push(if outcome.updated == 1 {
            "1 updated".to_owned()
        } else {
            format!("{} updated", outcome.updated)
        });
    }
    if outcome.skipped_conflicts > 0 {
        parts.push(format!("{} existing skipped", outcome.skipped_conflicts));
    }
    if outcome.skipped_invalid > 0 {
        parts.push(format!("{} invalid skipped", outcome.skipped_invalid));
    }
    if parts.is_empty() {
        "No logins imported.".to_owned()
    } else {
        format!("Password import complete: {}.", parts.join(", "))
    }
}

fn origin_host(origin: &WebOrigin) -> String {
    Url::parse(origin.as_str())
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| origin.as_str().to_owned())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::{FileSecret, Purpose};
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn normalize_origin_accepts_bare_host_and_full_url() {
        assert_eq!(
            normalize_origin("github.com").unwrap().as_str(),
            "https://github.com"
        );
        assert_eq!(
            normalize_origin("https://example.com/login?next=/")
                .unwrap()
                .as_str(),
            "https://example.com"
        );
        assert_eq!(
            normalize_origin("http://127.0.0.1:8080/a")
                .unwrap()
                .as_str(),
            "http://127.0.0.1:8080"
        );
        assert!(normalize_origin("").is_err());
        assert!(normalize_origin("javascript:alert(1)").is_err());
    }

    #[test]
    fn export_csv_atomic_writes_0600_file_without_leaving_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Logins::open_with(
            dir.path(),
            Box::new(FileSecret::new(dir.path(), Purpose::Logins)),
        )
        .unwrap();
        vault
            .add(Login {
                origin: normalize_origin("https://example.com").unwrap(),
                username: "alice".into(),
                password: Secret::new("s3cr3t!".into()),
                last_used: 100,
            })
            .unwrap();
        let out = dir.path().join("export.csv");
        let count = export_csv_atomic(&vault, &out).unwrap();
        assert_eq!(count, 1);
        let mode = std::fs::metadata(&out).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let content = std::fs::read_to_string(&out).unwrap();
        assert!(content.contains("https://example.com"));
        assert!(content.contains("alice"));
        assert!(content.contains("s3cr3t!"));
        let temps: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(temps.is_empty());
    }

    #[test]
    fn login_sources_off_mode_starts_quiet_and_bumps_generation_on_swaps() {
        let dir = tempfile::tempdir().unwrap();
        login_helper::configure(dir.path(), &ConfiguredProvider::Off).unwrap();
        let vault = Arc::new(
            Logins::open_with(
                dir.path(),
                Box::new(FileSecret::new(dir.path(), Purpose::Logins)),
            )
            .unwrap(),
        );
        let (sources, problem) = LoginSources::from_vault(dir.path(), Some(vault));
        assert!(problem.is_none());
        assert!(sources.provider().is_none());
        assert_eq!(sources.provider_name(), None);
        assert!(!sources.provider_is_vault());
        assert_eq!(sources.active_view(), (PasswordActiveMode::Off, None));

        let g0 = sources.generation();
        sources.use_vault();
        assert_eq!(sources.generation(), g0 + 1);
        assert!(sources.provider_is_vault());
        assert_eq!(sources.provider_name().as_deref(), Some("Canopy vault"));

        sources.disable();
        assert_eq!(sources.generation(), g0 + 2);
        assert!(sources.provider().is_none());
        assert_eq!(sources.provider_name(), None);
    }

    #[test]
    fn login_sources_unavailable_vault_does_not_lie_about_provider_name() {
        let dir = tempfile::tempdir().unwrap();
        let (sources, problem) = LoginSources::from_vault(dir.path(), None);
        assert!(problem.is_none());
        assert!(sources.provider().is_none());
        assert_eq!(sources.provider_name(), None);
        assert_eq!(
            sources.active_view(),
            (PasswordActiveMode::Unavailable, None)
        );
    }
}
