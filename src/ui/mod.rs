mod agent;
mod appearance;
mod canopy_layout;
mod chrome_mode;
mod clipboard;
mod column;
mod logins;
mod mail_popup;
pub mod mail_settings;
mod window_state;

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
};

use anyhow::{Context, Result};
use gtk::prelude::*;
use url::Url;

use crate::{
    browser::{
        Browser, Download, ImportedPage, SearchHit, Snapshot, ThemeMode, VisitId, VisitPreview,
    },
    chrome::{
        ChromeFrame, ChromeHost, ChromeIntent, HtmlChrome, MailView, PageFile, PaletteScope,
        PaletteSeed, Toast,
    },
    forest::ForestProjection,
    logins::DeletedLogin,
    pages::{DownloadEvent, FindAction, FindTarget, Go, PageEvent, Pages},
    shortcuts::{is_modifier_key, EditorKey, EditorUpdate, KeyCombo, Shortcut, ShortcutSettings},
    window_layout::{Arrangement, ChromeMode, LayoutStamp, SidePlacement, Size, WindowLayout},
};

pub use crate::window_layout::ColumnRest;
pub use clipboard::SecretClipboard;
pub use column::ColumnIntent;
use column::{ColumnFocus, NativeColumnEvent, WindowColumn};
pub use logins::{LoginBar, LoginDriver, LoginSources};

pub struct Ui {
    pub window: gtk::Window,
    pub pages: Rc<Pages>,
    pub chrome: HtmlChrome,
    pub mail: Rc<crate::mail::MailWatch>,
    /// The desktop's light or dark preference, which `Theme: System` follows.
    desktop: Rc<appearance::Desktop>,
    canopy_layout: canopy_layout::Setting,
    chrome_mode: chrome_mode::Setting,
    agent_writes: crate::agent::Switch,
    search_engine: RefCell<crate::address::SearchEngineStore>,
    mail_popup: mail_popup::Setting,
    mail_settings: mail_settings::Setting,
    mail_helpers: RefCell<Vec<crate::mail::helper::DiscoveredHelper>>,
    column: RefCell<WindowColumn>,
    window_state: RefCell<window_state::WindowStateTracker>,
    window_save_timer: Cell<Option<glib::SourceId>>,
    layout: Cell<WindowLayout>,
    layout_stamp: Cell<LayoutStamp>,
    refresh_scheduled: Cell<bool>,
    shortcuts: RefCell<ShortcutSettings>,
    shortcut_clicks: gtk::GestureMultiPress,
    /// The pending target the chrome last drew, so a load that starts or ends redraws it.
    shown_pending: RefCell<Option<crate::browser::PendingTarget>>,
    me: Weak<Ui>,
    inbox: crate::cookies::Inbox,
    cookie_monitor: gio::FileMonitor,
    draining_cookies: Cell<bool>,
    cookies_pending: Cell<bool>,
    data_dir: PathBuf,
    login_sources: Rc<LoginSources>,
    login_driver: Rc<LoginDriver>,
    clipboard: SecretClipboard,
    passwords_open: Cell<bool>,
    passwords_query: RefCell<String>,
    deleted_login: RefCell<Option<(u64, DeletedLogin)>>,
    deleted_token: Cell<u64>,
    pending_csv_import: RefCell<Option<logins::PendingCsvImport>>,
}

impl Ui {
    pub fn new(data_dir: &Path) -> Result<Rc<Self>> {
        #[cfg(feature = "sync")]
        {
            Self::new_with_sync(data_dir, crate::pages::SyncConfig::from_env())
        }
        #[cfg(not(feature = "sync"))]
        {
            Self::new_inner(data_dir)
        }
    }

    #[cfg(feature = "sync")]
    pub fn new_with_sync(
        data_dir: &Path,
        sync_config: crate::pages::SyncConfig,
    ) -> Result<Rc<Self>> {
        Self::new_inner(data_dir, sync_config)
    }

    fn new_inner(
        data_dir: &Path,
        #[cfg(feature = "sync")] sync_config: crate::pages::SyncConfig,
    ) -> Result<Rc<Self>> {
        let browser = Browser::open(&data_dir.join("forest.sqlite3"))?;
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title("Canopy");
        // Found in the icon theme once installed; Wayland takes the icon from the desktop entry.
        window.set_icon_name(Some("canopy"));
        let window_state = window_state::WindowStateTracker::load(data_dir);
        let initial_geometry = window_state.geometry();
        window.set_default_size(initial_geometry.width, initial_geometry.height);
        if initial_geometry.maximized {
            window.maximize();
        }
        window.set_widget_name("canopy");
        // wry sizes its views with size requests; inside this wrapper they cannot pin the
        // window's minimum size, so a tiling compositor can still shrink it.
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::External)
            .build();
        let fixed = crate::pages::stack::Stack::fixed();
        scroller.add(&fixed);
        window.add(&scroller);
        let chrome_mode = chrome_mode::Setting::load(data_dir);
        let column = WindowColumn::load(data_dir, fixed.allocated_width());
        let layout = WindowLayout::new(
            Size {
                width: fixed.allocated_width(),
                height: fixed.allocated_height(),
            },
            column.arrangement(chrome_mode.get()),
        );
        #[cfg(feature = "sync")]
        let vault = logins::open_vault(data_dir, &sync_config);
        #[cfg(not(feature = "sync"))]
        let vault = logins::open_vault(data_dir);
        #[cfg(feature = "sync")]
        let pages = Pages::mount_in_window_with_sync(
            &fixed,
            browser,
            data_dir,
            layout,
            sync_config,
            vault.clone(),
        )?;
        #[cfg(not(feature = "sync"))]
        let pages = Pages::mount_in_window(&fixed, browser, data_dir, layout)?;
        let mail_origin = crate::mail::Origin::configured();
        let (shortcuts, shortcuts_problem) = ShortcutSettings::load(data_dir);
        let shortcut_clicks = gtk::GestureMultiPress::new(&window);
        shortcut_clicks.set_button(0);
        shortcut_clicks.set_propagation_phase(gtk::PropagationPhase::Capture);
        let chrome = HtmlChrome::mount_with_mail(&fixed, &pages, data_dir, &shortcuts, layout)?;
        pages.set_chrome(chrome.native().upcast_ref());
        {
            let confined = pages.sandbox_enabled() && chrome.sandbox_enabled();
            if !confined {
                eprintln!(
                    "Canopy: WebKit's sandbox is off. Pages run with your full user permissions."
                );
            }
        }
        use gio::prelude::FileExt;
        let inbox = crate::cookies::Inbox::new(data_dir);
        inbox.prepare()?;
        let cookie_monitor = gio::File::for_path(inbox.directory())
            .monitor_directory(gio::FileMonitorFlags::NONE, None::<&gio::Cancellable>)?;
        let (login_sources, logins_problem) = LoginSources::from_vault(data_dir, vault);
        let login_sources = Rc::new(login_sources);
        let mail_settings = mail_settings::Setting::load(data_dir);
        let initial_mail_settings = mail_settings.get();
        let ui = Rc::new_cyclic(|me: &Weak<Ui>| {
            let host: Weak<dyn ChromeHost> = me.clone();
            chrome.attach(host);
            let bar: Weak<dyn LoginBar> = me.clone();
            let login_driver = LoginDriver::new(login_sources.clone(), bar);
            let mail = crate::mail::MailWatch::start(
                pages.clone(),
                mail_origin,
                initial_mail_settings,
                {
                    let me = me.clone();
                    move |signed_out| {
                        if let Some(ui) = me.upgrade() {
                            ui.mail_checked(&signed_out);
                        }
                    }
                },
                {
                    let me = me.clone();
                    move || {
                        if let Some(ui) = me.upgrade() {
                            ui.mail_gmail_seen();
                        }
                    }
                },
            );
            let desktop = appearance::Desktop::watch({
                let me = me.clone();
                move || {
                    if let Some(ui) = me.upgrade() {
                        ui.desktop_appearance_changed();
                    }
                }
            });
            Ui {
                mail,
                desktop,
                canopy_layout: canopy_layout::Setting::load(data_dir),
                chrome_mode,
                agent_writes: crate::agent::Switch::load(data_dir),
                search_engine: RefCell::new(crate::address::SearchEngineStore::load(data_dir)),
                mail_popup: mail_popup::Setting::load(data_dir),
                mail_settings,
                mail_helpers: RefCell::new(crate::mail::helper::discover_helpers()),
                window,
                pages,
                chrome,
                column: RefCell::new(column),
                window_state: RefCell::new(window_state),
                window_save_timer: Cell::new(None),
                layout: Cell::new(layout),
                layout_stamp: Cell::default(),
                refresh_scheduled: Cell::new(false),
                shortcuts: RefCell::new(shortcuts),
                shortcut_clicks,
                shown_pending: RefCell::new(None),
                me: me.clone(),
                inbox,
                cookie_monitor,
                draining_cookies: Cell::new(false),
                cookies_pending: Cell::new(false),
                data_dir: data_dir.to_owned(),
                login_sources,
                login_driver,
                clipboard: SecretClipboard::new(),
                passwords_open: Cell::new(false),
                passwords_query: RefCell::new(String::new()),
                deleted_login: RefCell::new(None),
                deleted_token: Cell::new(0),
                pending_csv_import: RefCell::new(None),
            }
        });
        ui.pages.set_popup_logins(ui.popup_logins());
        let mail = Rc::downgrade(&ui.mail);
        let weak_destroy = Rc::downgrade(&ui);
        ui.window.connect_destroy(move |_| {
            if let Some(mail) = mail.upgrade() {
                mail.stop();
            }
            if let Some(ui) = weak_destroy.upgrade() {
                ui.pages.destroy_pop_out();
                ui.cancel_window_state_timer();
                let _ = ui.window_state.borrow_mut().save_if_changed();
                ui.clipboard.clear_if_owned();
                ui.deleted_login.borrow_mut().take();
                ui.pending_csv_import.borrow_mut().take();
            }
        });
        let weak = Rc::downgrade(&ui);
        ui.window.connect_delete_event(move |_, _| {
            if let Some(ui) = weak.upgrade() {
                ui.pages.clear_pending_permissions();
                ui.commit_window_state();
                ui.pages.answer_form_return(false);
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(&ui);
        ui.window.connect_configure_event(move |_, _| {
            if let Some(ui) = weak.upgrade() {
                ui.schedule_window_state_save();
            }
            false
        });
        let weak = Rc::downgrade(&ui);
        ui.window.connect_window_state_event(move |_, event| {
            if let Some(ui) = weak.upgrade() {
                let state = event.new_window_state();
                let changed_maximized = event.changed_mask().contains(gdk::WindowState::MAXIMIZED);
                let is_maximized = state.contains(gdk::WindowState::MAXIMIZED);
                let is_abnormal = state.intersects(
                    gdk::WindowState::MAXIMIZED
                        | gdk::WindowState::FULLSCREEN
                        | gdk::WindowState::TILED
                        | gdk::WindowState::TOP_TILED
                        | gdk::WindowState::BOTTOM_TILED
                        | gdk::WindowState::LEFT_TILED
                        | gdk::WindowState::RIGHT_TILED
                        | gdk::WindowState::ICONIFIED,
                );
                ui.window_state.borrow_mut().on_window_state(
                    changed_maximized,
                    is_maximized,
                    is_abnormal,
                );
                ui.schedule_window_state_save();
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(&ui);
        scroller.connect_size_allocate(move |_, allocation| {
            if let Some(ui) = weak.upgrade() {
                ui.apply_window_layout(Size {
                    width: allocation.width(),
                    height: allocation.height(),
                });
            }
        });
        let weak = Rc::downgrade(&ui);
        ui.pages.observe(move |event| {
            let Some(ui) = weak.upgrade() else { return };
            ui.chrome.raise();
            match event {
                PageEvent::FormReturn(open) => {
                    if open.is_some() {
                        ui.dismiss_shortcut_editor();
                    }
                    ui.chrome.form_return(open);
                }
                PageEvent::PageScale(value) => ui.chrome.page_scale(value),
                PageEvent::Selected => ui.refresh(),
                PageEvent::PaneWindow(window) => {
                    let weak = ui.me.clone();
                    window.connect_focus_in_event(move |_, _| {
                        if let Some(ui) = weak.upgrade() {
                            ui.report(ui.pages.focus_pop_out());
                        }
                        glib::Propagation::Proceed
                    });
                    let weak = ui.me.clone();
                    window.connect_key_press_event(move |_, event| {
                        let Some(ui) = weak.upgrade() else {
                            return glib::Propagation::Proceed;
                        };
                        ui.report(ui.pages.focus_pop_out());
                        ui.shortcut(event)
                    });
                    let weak = ui.me.clone();
                    window.connect_key_release_event(move |_, event| {
                        if let Some(ui) = weak.upgrade() {
                            ui.chrome.release_switcher_modifier(event.keyval());
                        }
                        glib::Propagation::Proceed
                    });
                }
                PageEvent::BranchMoved => {
                    ui.chrome.toast(Toast::Info("Moved branch".into()));
                    ui.schedule_refresh();
                }
                PageEvent::Changed | PageEvent::Loading(false) => ui.schedule_refresh(),
                PageEvent::Loading(true) | PageEvent::BlockingStoreReady => {}
                PageEvent::LoadState(value) => {
                    let pending = ui.pages.pending_target();
                    if pending != *ui.shown_pending.borrow() {
                        if matches!(pending, Some(crate::browser::PendingTarget::NewTree(_))) {
                            ui.column_event(NativeColumnEvent::TreeAvailable(true));
                        }
                        ui.schedule_refresh();
                    }
                    ui.chrome.loading(value);
                }
                PageEvent::Queued { child, from } => {
                    ui.refresh();
                    ui.chrome.queued(child, from);
                }
                PageEvent::Waiting {
                    parent,
                    child,
                    label,
                } => ui.chrome.waiting(parent, child, &label),
                PageEvent::Info(message) => ui.chrome.toast(Toast::Info(message)),
                PageEvent::AtTreeRoot => {
                    let shortcuts = ui.shortcuts.borrow().presentation();
                    let key = shortcuts.text(crate::shortcuts::CommandId::Settle);
                    let hint = if key.is_empty() {
                        "Use the tree menu to put away this tree".to_owned()
                    } else {
                        format!("Press {key} to put away the whole tree")
                    };
                    ui.chrome
                        .toast(Toast::Info(format!("At the root · {hint}")));
                }
                PageEvent::Deleted { id, text, visits } => {
                    if let Ok(forest) = ui
                        .pages
                        .read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))
                    {
                        ui.chrome.rerank_suggestions(&forest);
                    }
                    ui.chrome.deleted(id, text, &visits);
                    ui.refresh();
                    ui.schedule_refresh();
                }
                PageEvent::Settled(notice) => ui.chrome.settled(notice),
                PageEvent::Error(message) | PageEvent::BlockingError(message) => {
                    ui.chrome.toast(Toast::Error(message));
                }
                PageEvent::Remembered(_) => ui
                    .chrome
                    .toast(Toast::Info("Selection remembered on this computer.".into())),
                PageEvent::Download(event) => ui.chrome.toast(download_toast(event)),
                PageEvent::Login(event) => ui.login_event(event),
                PageEvent::OpenBranchPalette { visit } => {
                    ui.refresh();
                    ui.chrome
                        .open_palette(PaletteScope::From(visit), PaletteSeed::Empty);
                }
                PageEvent::Find(update) => ui.chrome.find(update),
                PageEvent::PermissionPrompt(prompt) => {
                    ui.chrome.permission_prompt(prompt.as_ref());
                }
                PageEvent::Fullscreen(true) => {
                    ui.dismiss_shortcut_editor();
                    ui.column_event(NativeColumnEvent::Fullscreen(true));
                    ui.pages.focus();
                }
                PageEvent::Fullscreen(false) => {
                    ui.column_event(NativeColumnEvent::Fullscreen(false));
                }
                #[cfg(feature = "sync")]
                PageEvent::Sync(status) => {
                    ui.chrome.sync_status(&status);
                    ui.schedule_refresh();
                }
                #[cfg(feature = "sync")]
                PageEvent::LoginsChanged => {
                    ui.synced_logins_changed();
                }
            }
        });
        #[cfg(feature = "sync")]
        ui.chrome.sync_status(&ui.pages.sync_status());
        let weak = Rc::downgrade(&ui);
        ui.shortcut_clicks.connect_pressed(move |gesture, _, _, _| {
            if let Some(ui) = weak.upgrade() {
                if gesture
                    .last_event(gesture.last_updated_sequence().as_ref())
                    .and_then(|mut event| gtk::event_widget(&mut event))
                    .is_some_and(|widget| ui.pages.is_selected_page_target(&widget))
                {
                    ui.chrome.page_press();
                    ui.column_event(NativeColumnEvent::PagePress);
                }
                let update = ui.shortcuts.borrow_mut().editor_pointer_press();
                ui.update_shortcut_editor(Ok(update));
            }
        });
        let weak = Rc::downgrade(&ui);
        ui.window.connect_key_press_event(move |_, event| {
            weak.upgrade()
                .map_or(glib::Propagation::Proceed, |ui| ui.shortcut(event))
        });
        let weak = Rc::downgrade(&ui);
        ui.window.connect_key_release_event(move |_, event| {
            if let Some(ui) = weak.upgrade() {
                ui.shortcuts
                    .borrow_mut()
                    .editor_key_release(event.hardware_keycode());
                ui.chrome.release_switcher_modifier(event.keyval());
            }
            // Page scale also listens for Control's release on this window.
            glib::Propagation::Proceed
        });
        let chrome_widget = ui.chrome.native();
        chrome_widget.add_events(gdk::EventMask::LEAVE_NOTIFY_MASK);
        let weak = Rc::downgrade(&ui);
        chrome_widget.connect_leave_notify_event(move |widget, event| {
            if event.window() == widget.window()
                && event.mode() == gdk::CrossingMode::Normal
                && event.detail() != gdk::NotifyType::Inferior
            {
                if let Some(ui) = weak.upgrade() {
                    ui.column_event(NativeColumnEvent::PointerLeftColumn);
                    ui.chrome.pointer_left_chrome();
                }
            }
            glib::Propagation::Proceed
        });
        ui.window.add_events(gdk::EventMask::LEAVE_NOTIFY_MASK);
        let weak = Rc::downgrade(&ui);
        ui.window.connect_leave_notify_event(move |window, event| {
            if event.window() == window.window()
                && event.mode() == gdk::CrossingMode::Normal
                && event.detail() != gdk::NotifyType::Inferior
            {
                if let Some(ui) = weak.upgrade() {
                    ui.column_event(NativeColumnEvent::PointerLeftColumn);
                    let (x, y) = event.position();
                    if x < 0.
                        || y < 0.
                        || x >= f64::from(window.allocated_width())
                        || y >= f64::from(window.allocated_height())
                    {
                        ui.chrome.pointer_left_window();
                    }
                }
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(&ui);
        ui.window.connect_focus_out_event(move |_, _| {
            if let Some(ui) = weak.upgrade() {
                let update = ui.shortcuts.borrow_mut().editor_focus_out();
                ui.update_shortcut_editor(Ok(update));
                ui.chrome.finish_switcher(false);
            }
            glib::Propagation::Proceed
        });
        if let Some(settings) = gtk::Settings::default() {
            // Not `gtk-application-prefer-dark-theme`: Canopy sets that one for its pages.
            let weak = Rc::downgrade(&ui);
            settings.connect_notify_local(Some("gtk-theme-name"), move |_, _| {
                if let Some(ui) = weak.upgrade() {
                    ui.desktop_appearance_changed();
                }
            });
        }
        let weak = Rc::downgrade(&ui);
        ui.cookie_monitor.connect_changed(move |_, _, _, _| {
            if let Some(ui) = weak.upgrade() {
                ui.drain_cookies();
            }
        });
        ui.chrome.set_system_dark(ui.desktop.prefers_dark());
        ui.show_password_settings();
        ui.refresh();
        if let Some(problem) = logins_problem {
            ui.report_error(&problem);
        }
        if let Some(problem) = shortcuts_problem {
            ui.report_error(&problem);
        }
        Ok(ui)
    }

    fn cancel_window_state_timer(&self) {
        if let Some(source) = self.window_save_timer.take() {
            source.remove();
        }
    }

    fn schedule_window_state_save(&self) {
        self.cancel_window_state_timer();
        let weak = self.me.clone();
        let source =
            glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
                if let Some(ui) = weak.upgrade() {
                    ui.window_save_timer.set(None);
                    ui.commit_window_state();
                }
            });
        self.window_save_timer.set(Some(source));
    }

    fn commit_window_state(&self) {
        self.cancel_window_state_timer();
        if !self.window.is_maximized() {
            let (width, height) = self.window.size();
            self.window_state.borrow_mut().record_size(width, height);
        }
        let _ = self.window_state.borrow_mut().save_if_changed();
    }

    fn apply_window_layout(&self, size: Size) {
        let mode = self.chrome_mode.get();
        let (layout, rail_session) = {
            let mut column = self.column.borrow_mut();
            column.resize(size.width);
            (
                WindowLayout::new(size, column.arrangement(mode)),
                column.rail_session(),
            )
        };
        let stamp = self.layout_stamp.get();
        if self.layout.replace(layout) != layout || stamp.rail_session != rail_session {
            let stamp = LayoutStamp {
                id: stamp.id.wrapping_add(1),
                rail_session,
            };
            self.layout_stamp.set(stamp);
            self.pages.set_layout(layout);
            self.chrome.set_layout(layout, stamp);
        }
    }

    fn set_chrome_mode(&self, mode: ChromeMode) -> Result<()> {
        self.chrome_mode.save(mode)?;
        self.column.borrow_mut().reset_for_mode_change();
        self.apply_window_layout(self.layout.get().window().size());
        self.schedule_refresh();
        Ok(())
    }

    fn column_command(&self, intent: ColumnIntent) -> Result<()> {
        let focus = self.column.borrow_mut().command(intent)?;
        self.apply_column_change(focus);
        Ok(())
    }

    fn column_event(&self, event: NativeColumnEvent) -> bool {
        let focus = self.column.borrow_mut().native_event(event);
        if let Some(focus) = focus {
            self.apply_column_change(focus);
            return true;
        }
        false
    }

    fn apply_column_change(&self, focus: ColumnFocus) {
        let previous = self.layout.get();
        self.apply_window_layout(previous.window().size());
        match focus {
            ColumnFocus::CurrentRow { keyboard }
                if self.layout.get().column().is_some()
                    || (!self.layout.get().fullscreen()
                        && self.layout.get().mode() == ChromeMode::Top) =>
            {
                self.chrome.focus_column(keyboard)
            }
            ColumnFocus::Page => self.pages.focus(),
            ColumnFocus::Keep
                if self.layout.get().column().map_or(0, |rect| rect.width)
                    < previous.column().map_or(0, |rect| rect.width)
                    && self.chrome.column_focused() =>
            {
                self.pages.focus()
            }
            _ => {}
        }
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        self.pages.read(|b| b.snapshot())
    }

    pub fn search_hits(&self, query: &str) -> Result<Vec<SearchHit>> {
        self.pages.read(|b| b.search(query))
    }

    pub fn downloads(&self) -> Result<Vec<Download>> {
        self.pages.read(|b| b.downloads())
    }

    /// Restores the forest, then opens `urls` as new trees in place of reloading the last page.
    pub fn resume(&self, urls: &[Url]) -> Result<()> {
        self.pages.prepare_resume(urls)?;
        // A failed open is already on screen as an error, and the window still starts.
        let _ = self.open(urls);
        self.drain_cookies();
        Ok(())
    }

    /// Plants each URL as a new tree and shows the last one. A failure is shown in the
    /// window and returned, so the launch that sent the URLs can fail too.
    pub fn open(&self, urls: &[Url]) -> Result<()> {
        let shown = self.plant(urls);
        if let Err(error) = &shown {
            self.report_error(&error.to_string());
        }
        shown
    }

    fn plant(&self, urls: &[Url]) -> Result<()> {
        self.pages.open_roots(urls)
    }

    /// Raises the window, using the launching app's activation token when it passed one.
    pub fn bring_forward(&self, activation: Option<&str>) {
        if let Some(token) = activation {
            self.window.set_startup_id(token);
        }
        self.window.present();
    }

    fn show_start_page(&self) {
        let result = self.pages.resume();
        self.report(result);
    }

    fn drain_cookies(&self) {
        if self.draining_cookies.replace(true) {
            self.cookies_pending.set(true);
            return;
        }
        let batches = match self.inbox.collect() {
            Ok(batches) => batches,
            Err(_) => {
                self.draining_cookies.set(false);
                self.report_error("Could not read imported cookies.");
                self.show_start_page();
                return;
            }
        };
        let weak = self.me.clone();
        self.pages.apply_cookie_batches(batches, move |result| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.draining_cookies.set(false);
            match result {
                Ok(0) => {}
                Ok(count) => ui
                    .chrome
                    .toast(Toast::Info(format!("Added {count} cookies from Chrome."))),
                Err(_) => ui.report_error("Could not add imported cookies."),
            }
            if ui.cookies_pending.replace(false) {
                ui.drain_cookies();
            } else {
                ui.show_start_page();
            }
        });
    }

    fn read_frame(&self) -> Result<ChromeFrame> {
        let pending = self.pages.pending_target();
        let mut frame = self.pages.read(|browser| -> Result<_> {
            let forest =
                ForestProjection::from_snapshot(browser.snapshot()?, browser.tree_states()?)?;
            let back = self.pages.back_target(&forest);
            let reading =
                crate::chrome::strip::Reading::of(&forest, browser, back, pending.as_ref())?;
            let committed_tree = forest.current().and_then(|id| forest.tree_of(id));
            let reading_tree = reading
                .as_ref()
                .and_then(|reading| forest.tree_of(reading.here));
            let files = browser
                .downloads()?
                .into_iter()
                .filter(|download| {
                    forest.tree_of(download.visit).is_some_and(|tree| {
                        Some(tree) == committed_tree || Some(tree) == reading_tree
                    })
                })
                .map(|download| PageFile {
                    missing: !download.path.exists(),
                    download,
                })
                .collect();
            let sync_devices = browser
                .sync_devices()?
                .into_iter()
                .map(|d| (d.id, d))
                .collect();
            let mail_popup = self.mail_popup.get();
            let page_area = self.pages.page_area(&forest);
            Ok(ChromeFrame {
                shown: browser.showings()?,
                canopy_layout: self.canopy_layout.get(),
                panes: None,
                chrome_mode: self.chrome_mode.get(),
                mail: self.mail.mail(),
                mail_view: MailView::new(mail_popup.look.new_after(), mail_popup.grouping),
                mail_settings: self.mail_settings.get(),
                mail_helpers: self.mail_helpers.borrow().clone(),
                loaded: self.pages.loaded_visits(),
                live: self.pages.hidden_visits(),
                playing: self.pages.playing_visits(),
                muted: self.pages.muted_visits(),
                muted_trees: self.pages.muted_trees(),
                forest,
                capture_enabled: browser.capture_enabled()?,
                page_windows: self.pages.page_windows(),
                agent_writes: self.agent_writes.on(),
                blocking: self.pages.blocking_view(),
                permissions: self.pages.permission_entries(),
                search_engine: self.search_engine.borrow().get().clone(),
                trees_help: browser.trees_help()?,
                theme: browser.theme_mode()?,
                declined: browser.declined()?,
                bookmarks: browser.bookmarks()?,
                files,
                reading,
                pending,
                page_area,
                sync_devices,
            })
        })?;
        frame.panes = self.pages.reconcile_panes(&frame.forest);
        Ok(frame)
    }

    /// Bursts of engine events collapse into one frame on the next idle.
    fn schedule_refresh(&self) {
        if self.refresh_scheduled.replace(true) {
            return;
        }
        let weak = self.me.clone();
        glib::idle_add_local_once(move || {
            if let Some(ui) = weak.upgrade() {
                ui.refresh_scheduled.set(false);
                ui.refresh();
            }
        });
    }

    #[cfg(feature = "gui-smoke")]
    pub fn set_mail_now(&self, now_ms: i64) {
        self.mail_popup.set_now_ms(now_ms);
    }

    fn mail_checked(&self, signed_out: &[crate::mail::SignedOut]) {
        if let Some(message) = signed_out_toast(signed_out) {
            self.chrome.toast(Toast::Info(message));
        }
        self.schedule_refresh();
    }

    fn mail_gmail_seen(&self) {
        if let Err(error) = self.mail_settings.mark_gmail_seen() {
            self.report_error(&error.to_string());
        }
        self.schedule_refresh();
    }

    fn leave_for_page(&self) {
        self.chrome.leave_for_page();
        self.schedule_refresh();
    }

    fn refresh(&self) {
        match self.read_frame() {
            Ok(frame) => {
                let title = match &frame.pending {
                    Some(crate::browser::PendingTarget::Visit(id)) => frame
                        .forest
                        .visit(*id)
                        .map(|v| format!("{} · Canopy", v.label())),
                    Some(crate::browser::PendingTarget::NewTree(url)) => Some(format!(
                        "{} · Canopy",
                        url.host_str().map_or_else(
                            || url.to_string(),
                            |host| host.trim_start_matches("www.").to_owned(),
                        )
                    )),
                    None => None,
                }
                .or_else(|| {
                    frame
                        .forest
                        .current()
                        .and_then(|id| frame.forest.visit(id))
                        .map(|v| format!("{} · Canopy", v.label()))
                })
                .unwrap_or_else(|| "Canopy".to_owned());
                self.window.set_title(&title);
                self.column_event(NativeColumnEvent::TreeAvailable(
                    frame.pending.is_some() || frame.forest.current().is_some(),
                ));
                self.shown_pending.replace(frame.pending.clone());
                if let Some(visit) = frame.forest.current().and_then(|id| frame.forest.visit(id)) {
                    self.mail.notice_page(&visit.url, &visit.title);
                }
                let dark = match frame.theme {
                    ThemeMode::Dark => true,
                    ThemeMode::Light => false,
                    ThemeMode::System => self.desktop.prefers_dark(),
                };
                appearance::show_pages(dark);
                self.chrome.present(frame);
            }
            Err(error) => self.report_error(&error.to_string()),
        }
    }

    fn desktop_appearance_changed(&self) {
        self.chrome.set_system_dark(self.desktop.prefers_dark());
        self.schedule_refresh();
    }

    fn report(&self, result: Result<()>) {
        if let Err(error) = result {
            self.report_error(&error.to_string());
        }
    }

    fn report_error(&self, message: &str) {
        self.chrome.toast(Toast::Error(message.to_owned()));
    }

    fn dismiss_shortcut_editor(&self) {
        let update = self.shortcuts.borrow_mut().close_editor(false);
        self.update_shortcut_editor(Ok(update));
    }

    fn update_shortcut_editor(&self, outcome: Result<EditorUpdate>) {
        match outcome {
            Ok(EditorUpdate::Unchanged) => {}
            Ok(update) => self
                .chrome
                .present_shortcuts(self.shortcuts.borrow().presentation(), update),
            Err(error) => self.report_error(&error.to_string()),
        }
    }

    fn open_palette(&self, seed: PaletteSeed) {
        self.pages.answer_form_return(false);
        let current = self.snapshot().ok().and_then(|s| s.current);
        let scope = current.map_or(PaletteScope::NewTree, PaletteScope::From);
        self.chrome.open_palette(scope, seed);
    }

    fn handle_bookmark(
        &self,
        action: crate::browser::BookmarkAction,
        editor_token: Option<u64>,
    ) -> Result<()> {
        use crate::browser::{BookmarkAction, BookmarkError, BookmarkOutcome};
        let is_toggle = matches!(action, BookmarkAction::ToggleCurrent);
        let undo_retry = match &action {
            BookmarkAction::UndoRemove(id) => Some(*id),
            _ => None,
        };
        let outcome = match self.pages.bookmark_action(action) {
            Ok(outcome) => outcome,
            Err(error) => {
                if let Some(token) = editor_token {
                    self.chrome.bookmark_reply(serde_json::json!({
                        "token": token,
                        "ok": false,
                        "field": "form",
                        "error": error.to_string(),
                    }));
                } else if let Some(undo_id) = undo_retry {
                    if let Some(label) = self.pages.pending_bookmark_undo_label(undo_id) {
                        self.chrome
                            .bookmark_removed(undo_id, format!("Could not restore {label}"));
                    }
                }
                return Err(error);
            }
        };
        self.schedule_refresh();
        match outcome {
            BookmarkOutcome::Added(bm) => {
                if let Some(token) = editor_token {
                    self.chrome.bookmark_reply(serde_json::json!({
                        "token": token,
                        "ok": true,
                        "id": bm.id.get(),
                    }));
                } else if is_toggle {
                    self.chrome.toast(Toast::Info("Bookmarked".into()));
                }
            }
            BookmarkOutcome::CurrentReady(bm) => {
                self.chrome.edit_bookmark(&bm);
            }
            BookmarkOutcome::Updated(bm) | BookmarkOutcome::Unchanged(bm) => {
                if let Some(token) = editor_token {
                    self.chrome.bookmark_reply(serde_json::json!({
                        "token": token,
                        "ok": true,
                        "id": bm.id.get(),
                    }));
                }
            }
            BookmarkOutcome::AlreadySaved(_) => {
                if let Some(token) = editor_token {
                    self.chrome.bookmark_reply(serde_json::json!({
                        "token": token,
                        "ok": false,
                        "field": "url",
                        "error": BookmarkError::DuplicateUrl.to_string(),
                    }));
                }
            }
            BookmarkOutcome::ChangedElsewhere => {
                if let Some(token) = editor_token {
                    self.chrome.bookmark_reply(serde_json::json!({
                        "token": token,
                        "ok": false,
                        "field": "form",
                        "error": BookmarkError::ChangedElsewhere.to_string(),
                    }));
                } else {
                    self.chrome
                        .toast(Toast::Info(BookmarkError::ChangedElsewhere.to_string()));
                }
            }
            BookmarkOutcome::Placed(placement) => {
                if let Some(token) = editor_token {
                    self.chrome.bookmark_reply(serde_json::json!({
                        "token": token,
                        "ok": true,
                        "folder": placement.folder.as_ref().map(crate::browser::FolderName::as_str),
                    }));
                }
                if let Some(text) = placement.notice() {
                    self.chrome.toast(Toast::Info(text));
                }
            }
            BookmarkOutcome::Refused(err) => {
                if let Some(token) = editor_token {
                    self.chrome.bookmark_reply(serde_json::json!({
                        "token": token,
                        "ok": false,
                        "field": err.field(),
                        "error": err.to_string(),
                    }));
                } else {
                    self.chrome.toast(Toast::Info(err.to_string()));
                }
            }
            BookmarkOutcome::Removed { undo, label } => {
                if let Some(token) = editor_token {
                    self.chrome.bookmark_reply(serde_json::json!({
                        "token": token,
                        "ok": true,
                    }));
                }
                let text = if is_toggle {
                    "Bookmark removed".to_owned()
                } else {
                    format!("Removed {label}")
                };
                self.chrome.bookmark_removed(undo, text);
            }
            BookmarkOutcome::Restored(restored) => {
                let text = match (restored.restored, restored.skipped) {
                    (1, 0) => "Bookmark restored".to_owned(),
                    (n, 0) => format!("Restored {n} bookmarks"),
                    (n, s) => format!("Restored {n} of {} bookmarks; {s} saved again since", n + s),
                };
                self.chrome.toast(Toast::Info(text));
            }
            BookmarkOutcome::NoPage => {
                self.chrome.toast(Toast::Info("No page to bookmark".into()));
            }
            BookmarkOutcome::NoOp => {
                if let Some(token) = editor_token {
                    self.chrome.bookmark_reply(serde_json::json!({
                        "token": token,
                        "ok": true,
                    }));
                }
            }
        }
        Ok(())
    }

    fn shortcut(&self, event: &gdk::EventKey) -> glib::Propagation {
        // The fullscreen page gets every key; the chrome its shortcuts drive is hidden.
        if self.pages.is_fullscreen() {
            return glib::Propagation::Proceed;
        }
        let keymap = gdk::Keymap::for_display(&self.window.display());
        let combo = KeyCombo::from_event(event, keymap.as_ref());
        let editor = self.shortcuts.borrow_mut().editor_key(event, combo);
        match editor {
            EditorKey::Dispatch => {}
            EditorKey::Chrome => return glib::Propagation::Proceed,
            EditorKey::Take(update) => {
                self.update_shortcut_editor(update);
                return glib::Propagation::Stop;
            }
        }
        let shortcut = self
            .shortcuts
            .borrow()
            .bindings()
            .resolve(combo)
            .filter(|key| *key != Shortcut::PastePlainText || self.pages.has_focus());
        if self.chrome.switcher_active() {
            use gdk::keys::constants as key;
            let value = event.keyval();
            let stepped = match (self.chrome.switcher_tab(combo), shortcut, value) {
                (Some(back), _, _) => self.chrome.step_switcher(back, true),
                (_, Some(Shortcut::Switch), _) => self.chrome.step_switcher(false, true),
                (_, Some(Shortcut::PreviousTree), _) => self.chrome.step_switcher(true, true),
                (_, _, key::Left) => self.chrome.step_switcher(true, false),
                (_, _, key::Right) => self.chrome.step_switcher(false, false),
                (_, _, key::Delete) => self.chrome.dismiss_switcher_selection(),
                _ => false,
            };
            if stepped {
                return glib::Propagation::Stop;
            }
            if !is_modifier_key(value) {
                self.chrome.finish_switcher(false);
                if value == key::Escape {
                    return glib::Propagation::Stop;
                }
            }
        }
        let Some(shortcut) = shortcut else {
            return glib::Propagation::Proceed;
        };
        if !matches!(shortcut, Shortcut::Escape) && self.pages.has_form_return() {
            self.pages.answer_form_return(false);
            let weak = self.me.clone();
            let event = event.clone();
            self.pages.after_form_return_cancel(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.shortcut(&event);
                }
            });
            return glib::Propagation::Stop;
        }
        if matches!(shortcut, Shortcut::PreviousSibling | Shortcut::NextSibling)
            && self.chrome.forest_open()
        {
            return glib::Propagation::Proceed;
        }
        self.pages.cancel_path_continuation();
        if matches!(
            shortcut,
            Shortcut::Forest(_)
                | Shortcut::Palette(_)
                | Shortcut::NewTree
                | Shortcut::ShowTree
                | Shortcut::Switch
        ) && !self.window.is_active()
        {
            self.window.present();
        }
        match shortcut {
            Shortcut::Palette(seed) => self.open_palette(seed),
            Shortcut::KeepForLater => {
                if !self.chrome.start_open() {
                    self.report(self.pages.toggle_later());
                }
            }
            Shortcut::CloseBranch => self.chrome.close_current(ChromeIntent::CloseCurrentBranch),
            Shortcut::SettleTree => self.chrome.close_current(ChromeIntent::SettleCurrent),
            Shortcut::UndoSettle => {
                self.report(self.pages.undo_settle(crate::pages::UndoTarget::Latest))
            }
            Shortcut::Bookmark => self
                .report(self.handle_bookmark(crate::browser::BookmarkAction::ToggleCurrent, None)),
            Shortcut::NewTree => self.chrome.new_tree(),
            Shortcut::Forest(view) => self.chrome.toggle_forest(view),
            Shortcut::ShowTree => {
                self.report(self.column_command(ColumnIntent::Show { keyboard: true }))
            }
            Shortcut::MoveTree { next } => {
                self.report(self.pages.move_current_tree(next));
                self.schedule_refresh();
            }
            Shortcut::PreviousTree => match self.pages.read(|b| b.previous_tree()) {
                Ok(Some(tree)) => self.dispatch(ChromeIntent::SelectTree(tree)),
                Ok(None) => {}
                Err(error) => self.report(Err(error)),
            },
            Shortcut::Switch => {
                self.report(self.chrome.arm_switcher(&self.pages, &self.window, combo))
            }
            Shortcut::PageScale(action) => self.report(self.pages.page_scale(action)),
            Shortcut::Reload => {
                self.chrome.uncover();
                self.report(self.pages.reload());
            }
            Shortcut::Print => {
                if !self.chrome.start_open() && !self.chrome.forest_open() {
                    self.pages.print();
                }
            }
            Shortcut::Inspect => {
                if !self.chrome.start_open() && !self.chrome.forest_open() {
                    self.pages.toggle_inspector();
                }
            }
            Shortcut::RememberSelection => self.report(self.pages.remember_selection()),
            Shortcut::FillLogin => self.chrome.fill_login(),
            Shortcut::PastePlainText => self.pages.paste_plain_text(),
            Shortcut::Quit => self.window.close(),
            Shortcut::Tree(index) => {
                let tree = self.chrome.tab(index);
                if let Some(tree) = tree {
                    self.dispatch(ChromeIntent::SelectTab(tree));
                }
            }
            Shortcut::Forward => {
                self.leave_for_page();
                self.report(self.pages.go(Go::Forward));
            }
            Shortcut::PreviousSibling => self.report(self.pages.go(Go::Sibling { next: false })),
            Shortcut::NextSibling => self.report(self.pages.go(Go::Sibling { next: true })),
            Shortcut::Back => {
                self.leave_for_page();
                self.report(self.pages.go(Go::Parent));
            }
            Shortcut::TreesHelp => self.dispatch(ChromeIntent::ShowTreesHelp(true)),
            Shortcut::ToggleFocus => self.chrome.toggle_focus(),
            Shortcut::Find => self.pages.find(FindTarget::Selected, FindAction::Open),
            Shortcut::FindNext => self.pages.find(FindTarget::Selected, FindAction::Next),
            Shortcut::FindPrevious => self.pages.find(FindTarget::Selected, FindAction::Previous),
            Shortcut::Escape if self.chrome.escape() => {}
            Shortcut::Escape
                if self.column_event(NativeColumnEvent::Escape {
                    column_focused: self.chrome.column_focused(),
                }) => {}
            Shortcut::Escape if self.pages.stop() => {
                self.refresh();
            }
            Shortcut::Escape => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }
}

pub(crate) fn standalone_layout(width: i32, height: i32) -> WindowLayout {
    WindowLayout::new(
        Size { width, height },
        Arrangement::Left {
            rest: ColumnRest::Open,
            placement: SidePlacement::Unavailable,
        },
    )
}

impl ChromeHost for Ui {
    fn start_content(&self, forest: &ForestProjection) -> Result<crate::chrome::StartContent> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis() as i64;
        self.pages.read(|b| {
            let bookmarks = b.bookmarks()?;
            let declined = b.declined()?;
            let arrivals = b.arrivals(forest, now - crate::suggest::WINDOW)?;
            let chrome = b.chrome_favorites(3 + bookmarks.len() + declined.len())?;
            let left = forest
                .current()
                .and_then(|v| forest.tree_of(v))
                .or(b.last_event_tree(forest)?);
            let suggestions = crate::suggest::rank(
                &crate::suggest::Inputs {
                    forest,
                    bookmarks: &bookmarks,
                    declined: &declined,
                    arrivals: &arrivals,
                    chrome: &chrome,
                    left,
                },
                now,
            );
            Ok(crate::chrome::StartContent {
                bookmarks,
                suggestions,
            })
        })
    }

    fn dispatch(&self, intent: ChromeIntent) {
        let Some(ui) = self.me.upgrade() else { return };
        match intent {
            ChromeIntent::Column(intent) => {
                self.report(self.column_command(intent));
                return;
            }
            ChromeIntent::SetChromeMode(mode) => {
                self.report(self.set_chrome_mode(mode));
                return;
            }
            ChromeIntent::Shortcuts(intent) => {
                if !self.pages.is_fullscreen() && !self.pages.has_form_return() {
                    let update = self.shortcuts.borrow_mut().editor_input(intent);
                    self.update_shortcut_editor(update);
                }
                return;
            }
            ChromeIntent::Mail(ask) => {
                self.mail.ask(ask);
                return;
            }
            ChromeIntent::MailOpened => {
                if let Err(error) = self.mail_popup.open() {
                    self.report_error(&error.to_string());
                }
                self.mail.check_soon();
                self.schedule_refresh();
                return;
            }
            ChromeIntent::SetMailGrouping(grouping) => {
                if let Err(error) = self.mail_popup.set_grouping(grouping) {
                    self.report_error(&error.to_string());
                }
                self.schedule_refresh();
                return;
            }
            ChromeIntent::SetMailGmail(mode) => {
                match self.mail_settings.set_gmail(mode) {
                    Ok(settings) => {
                        self.mail
                            .set_gmail_mode(settings.gmail, settings.gmail_seen);
                    }
                    Err(error) => {
                        self.report_error(&error.to_string());
                    }
                }
                self.schedule_refresh();
                return;
            }
            ChromeIntent::ToggleMailHelper { name, enabled } => {
                *self.mail_helpers.borrow_mut() = crate::mail::helper::discover_helpers();
                match self.mail_settings.set_helper_enabled(&name, enabled) {
                    Ok(settings) => {
                        self.mail.set_helpers(&settings.helpers);
                    }
                    Err(error) => {
                        self.report_error(&error.to_string());
                    }
                }
                self.schedule_refresh();
                return;
            }
            ChromeIntent::RefreshMailHelpers => {
                *self.mail_helpers.borrow_mut() = crate::mail::helper::discover_helpers();
                self.schedule_refresh();
                return;
            }
            _ => {}
        }
        if let ChromeIntent::AnswerFormReturn { question, proceed } = intent {
            self.pages.answer_form_return_for(question, proceed);
            return;
        }
        if let ChromeIntent::AnswerPermission {
            id,
            decision,
            remember,
        } = intent
        {
            self.report(self.pages.answer_permission(id, decision, remember));
            return;
        }
        if let ChromeIntent::RevokePermission { origin, kind } = intent {
            self.report(self.pages.revoke_permission(&origin, kind));
            return;
        }
        if let ChromeIntent::RevokeOriginPermissions(origin) = intent {
            self.report(self.pages.revoke_origin_permissions(&origin));
            return;
        }
        if self.pages.has_form_return() {
            self.pages.answer_form_return(false);
            self.pages
                .after_form_return_cancel(move || ui.dispatch(intent));
            return;
        }
        self.pages.cancel_continuation();
        if matches!(
            intent,
            ChromeIntent::Restore(_)
                | ChromeIntent::ShowBeside { .. }
                | ChromeIntent::ContinuePage { .. }
                | ChromeIntent::RestoreTabRow { .. }
                | ChromeIntent::RestorePendingStep { .. }
                | ChromeIntent::Back
                | ChromeIntent::Forward
                | ChromeIntent::SelectTree(_)
                | ChromeIntent::SelectTab(_)
                | ChromeIntent::OpenCitation(_)
                | ChromeIntent::OpenSaved(_)
        ) {
            self.leave_for_page();
        }
        // The chrome waits for the next frame to learn whether a page it asked for opens a
        // new tree, so every navigation answers with one.
        let navigates = matches!(
            intent,
            ChromeIntent::Navigate { .. }
                | ChromeIntent::OpenPath { .. }
                | ChromeIntent::Restore(_)
                | ChromeIntent::ShowBeside { .. }
                | ChromeIntent::ContinuePage { .. }
                | ChromeIntent::RestoreTabRow { .. }
                | ChromeIntent::RestorePendingStep { .. }
                | ChromeIntent::SelectTree(_)
                | ChromeIntent::SelectTab(_)
                | ChromeIntent::OpenCitation(_)
                | ChromeIntent::OpenSaved(_)
                | ChromeIntent::BranchFromQueued(_)
        );
        if navigates {
            self.schedule_refresh();
        }
        let result = match intent {
            ChromeIntent::Column(_)
            | ChromeIntent::SetChromeMode(_)
            | ChromeIntent::Shortcuts(_)
            | ChromeIntent::AnswerFormReturn { .. }
            | ChromeIntent::AnswerPermission { .. }
            | ChromeIntent::RevokePermission { .. }
            | ChromeIntent::RevokeOriginPermissions(_)
            | ChromeIntent::Mail(_)
            | ChromeIntent::MailOpened
            | ChromeIntent::SetMailGrouping(_)
            | ChromeIntent::SetMailGmail(_)
            | ChromeIntent::ToggleMailHelper { .. }
            | ChromeIntent::RefreshMailHelpers => unreachable!(),
            ChromeIntent::CancelContinuation => Ok(()),
            ChromeIntent::OpenPath { first, second } => self.pages.open_path(first, second),
            ChromeIntent::Bookmark {
                action,
                editor_token,
            } => self.handle_bookmark(action, editor_token),
            ChromeIntent::Decline(key) => {
                let result = self.pages.decline(&key);
                self.schedule_refresh();
                result
            }
            ChromeIntent::OpenFind => {
                self.pages.find(FindTarget::Selected, FindAction::Open);
                Ok(())
            }
            ChromeIntent::Inspect => {
                if !self.chrome.start_open() && !self.chrome.forest_open() {
                    self.pages.show_inspector();
                }
                Ok(())
            }
            ChromeIntent::Print => {
                if !self.chrome.start_open() && !self.chrome.forest_open() {
                    self.pages.print();
                }
                Ok(())
            }
            ChromeIntent::SetPageMuted { visit, muted } => self.pages.set_page_muted(visit, muted),
            ChromeIntent::SetTreeMuted { tree, muted } => self.pages.set_tree_muted(tree, muted),
            ChromeIntent::Quit => {
                self.window.close();
                Ok(())
            }
            ChromeIntent::ShowTreesHelp(show) => {
                let result = self.pages.set_trees_help(show);
                self.schedule_refresh();
                if show {
                    self.chrome.show_trees_help();
                }
                result
            }
            ChromeIntent::SetCanopyLayout(layout) => {
                let result = self.canopy_layout.save(layout);
                self.schedule_refresh();
                result
            }
            ChromeIntent::SetTheme(mode) => {
                let result = self.pages.set_theme(mode);
                self.schedule_refresh();
                result
            }
            ChromeIntent::SetSearchEngine { engine, revision } => {
                let save_result = self.search_engine.borrow_mut().set(engine);
                match save_result {
                    Ok(()) => {
                        let committed = self.search_engine.borrow().get().clone();
                        self.chrome
                            .search_engine_result(true, Some(&committed), None, revision);
                    }
                    Err(error) => {
                        self.chrome.search_engine_result(
                            false,
                            None,
                            Some(&error.to_string()),
                            revision,
                        );
                    }
                }
                self.schedule_refresh();
                Ok(())
            }
            ChromeIntent::ImportBookmarksHtml => self.handle_import_bookmarks_html(),
            ChromeIntent::ExportBookmarksHtml => self.handle_export_bookmarks_html(),
            ChromeIntent::ListImportProfiles => {
                let profiles: Vec<_> = crate::import::discover_profiles()
                    .into_iter()
                    .map(|p| {
                        serde_json::json!({
                            "browser": p.browser.id(),
                            "label": p.browser.label(),
                            "name": p.name,
                            "path": p.path.to_string_lossy(),
                        })
                    })
                    .collect();
                self.chrome
                    .import_profiles(serde_json::Value::Array(profiles));
                Ok(())
            }
            ChromeIntent::ImportBrowserProfile { browser, path } => {
                self.handle_import_browser_profile(browser, &path)
            }
            ChromeIntent::PlaceTree { tree, to } => {
                let result = self.pages.place_tree(tree, to);
                self.schedule_refresh();
                result
            }
            ChromeIntent::DeleteTrees(trees) => self.pages.delete_trees(&trees),
            ChromeIntent::DeleteBranch(head) => self.pages.delete_branch(head),
            ChromeIntent::UndoDelete(id) => self.pages.undo_delete(id),
            ChromeIntent::ForgetDeleted => {
                self.pages.forget_deleted();
                Ok(())
            }
            ChromeIntent::SetTreeNote(tree, text) => {
                let result = self.pages.set_tree_note(tree, &text);
                self.schedule_refresh();
                result
            }
            ChromeIntent::ContinuePage { tree, page } => {
                self.pages.continue_page(tree, page, || self.refresh())
            }
            ChromeIntent::RenameTree(tree, name) => {
                let result = self.pages.rename_tree(tree, &name);
                self.schedule_refresh();
                result
            }
            ChromeIntent::CloseCurrentBranch => self
                .chrome
                .current_page()
                .map_or(Ok(()), |here| self.pages.close_current_branch(here)),
            ChromeIntent::SettleCurrent => {
                if let Some(tree) = self.chrome.current_tree() {
                    self.dispatch(ChromeIntent::PlaceTree {
                        tree,
                        to: crate::browser::Move::History,
                    });
                }
                Ok(())
            }
            ChromeIntent::Dismiss(head) => self
                .pages
                .dismiss_with(head, self.chrome.dismiss_completion(head)),
            ChromeIntent::SetLater(id, keep) => self.pages.set_later(id, keep),
            ChromeIntent::DropLater(id) => self
                .pages
                .drop_later(id, self.chrome.dismiss_completion(id)),
            ChromeIntent::CloseColumnPage(head, expected) => {
                self.pages.close_column_page(head, expected)
            }
            ChromeIntent::Tidy(scope) => self.pages.tidy(scope),
            ChromeIntent::PutAwayBranch(head) => self.pages.put_away_branch(head),
            ChromeIntent::PutAwayDormant(batch) => self.pages.put_away_dormant(batch),
            ChromeIntent::MoveBranch { head, to } => self
                .pages
                .move_pages(crate::browser::MoveSet::Branch(head), to),
            ChromeIntent::Move { what, to } => self.pages.move_pages(what, to),
            ChromeIntent::Session(verb) => self.pages.session(verb),
            ChromeIntent::OpenArchive(tree) => {
                self.chrome.open_archive(tree);
                Ok(())
            }
            ChromeIntent::UndoSettle(id) => {
                self.pages.undo_settle(crate::pages::UndoTarget::Toast(id))
            }
            ChromeIntent::SelectTree(tree) => self
                .pages
                .go_deferring_cold_cross_tree(Go::Tree(tree), || self.refresh()),
            ChromeIntent::SelectTab(tree) => self
                .pages
                .go_deferring_cold_cross_tree(Go::OpenTab(tree), || self.refresh()),
            ChromeIntent::ShowBeside {
                source,
                visit,
                target,
            } => self.pages.show_beside(source, visit, target),
            ChromeIntent::PlacePage {
                source,
                visit,
                target,
            } => self.pages.place_page(source, visit, target),
            ChromeIntent::FillPane {
                source,
                url,
                target,
            } => self.pages.open_link_beside(source, url, target),
            ChromeIntent::DetachPane(detached) => {
                self.pages.set_detached(detached);
                Ok(())
            }
            ChromeIntent::SinglePane => {
                self.pages.single_pane();
                Ok(())
            }
            ChromeIntent::Restore(visit) => self
                .pages
                .go_deferring_cold_cross_tree(Go::Visit(visit), || self.refresh()),
            ChromeIntent::RestoreTabRow { tree, page } => self
                .pages
                .go_deferring_cold_cross_tree(Go::RestoreTabRow { tree, page }, || self.refresh()),
            ChromeIntent::RestorePendingStep { shown, target } => {
                if self.pages.pending_target() == Some(crate::browser::PendingTarget::Visit(shown))
                {
                    self.pages.stop();
                }
                self.pages.go(Go::Visit(target))
            }
            ChromeIntent::PageScale(action) => self.pages.page_scale(action),
            ChromeIntent::Reload => self.pages.reload(),
            ChromeIntent::Back => self.pages.go(Go::Parent),
            ChromeIntent::Forward => self.pages.go(Go::Forward),
            ChromeIntent::Stop => {
                self.pages.stop();
                self.refresh();
                Ok(())
            }
            ChromeIntent::BranchFromQueued(visit) => self.pages.branch_from_queued(visit),
            ChromeIntent::OpenCitation(child) => self.pages.go(Go::Citation(child)),
            ChromeIntent::Navigate { url, target } => {
                self.pages.go(Go::AddressFromChrome { url, target })
            }
            ChromeIntent::ReadCapture(id) => ui.read_capture(id),
            ChromeIntent::ReadCaptures(visit) => ui.read_captures(visit),
            ChromeIntent::OpenSaved(id) => self.pages.go(Go::Saved(id)),
            ChromeIntent::SetBlocking(on) => self.pages.set_blocking(on),
            ChromeIntent::SetSiteBlocking { document, on } => {
                let result = self.pages.set_site_blocking(document, on);
                self.schedule_refresh();
                result
            }
            ChromeIntent::ClearSiteData {
                categories,
                scope,
                token,
            } => {
                let summary = categories.summary();
                let target = scope.display_target();
                let weak = Rc::downgrade(&ui);
                self.pages
                    .clear_site_data(categories, scope, move |result| {
                        let Some(ui) = weak.upgrade() else {
                            return;
                        };
                        match result {
                            Ok(()) => {
                                let message = match target {
                                    Some(target) => format!("Cleared {summary} for {target}."),
                                    None => format!("Cleared {summary}."),
                                };
                                ui.chrome.site_data_result(token, true, &message);
                                ui.chrome.toast(Toast::Info(message));
                            }
                            Err(error) => {
                                let message = format!("Could not clear site data: {error}");
                                ui.chrome.site_data_result(token, false, &message);
                                ui.chrome.toast(Toast::Error(message));
                            }
                        }
                    });
                Ok(())
            }
            ChromeIntent::SetCaptureEnabled(enabled) => {
                let result = self.pages.set_capture_enabled(enabled);
                self.schedule_refresh();
                result
            }
            ChromeIntent::SetPageWindows(on) => {
                let result = self.pages.set_page_windows(on);
                self.schedule_refresh();
                result
            }
            ChromeIntent::SetAgentWrites(on) => {
                let result = self.agent_writes.set(on);
                self.schedule_refresh();
                result
            }
            ChromeIntent::RememberSelection => self.pages.remember_selection(),
            ChromeIntent::OpenFile(id) => ui.open_file(id, false),
            ChromeIntent::OpenFileFolder(id) => ui.open_file(id, true),
            ChromeIntent::FillLogin { offer, index } => ui.fill_login(offer, index),
            ChromeIntent::AnswerSave { offer, answer } => ui.answer_save(offer, answer),
            ChromeIntent::Passwords(intent) => ui.handle_passwords(intent),
            ChromeIntent::SetPasswordProvider(choice) => ui.choose_password_provider(choice),
            ChromeIntent::UnlockLogins => {
                ui.unlock_logins();
                Ok(())
            }
            ChromeIntent::Find { session, action } => {
                self.pages.find(FindTarget::Session(session), action);
                Ok(())
            }
            #[cfg(feature = "sync")]
            ChromeIntent::Sync(crate::chrome::SyncIntent::CopyRecoveryKey) => {
                if let Some(crate::sync::Notice::RecoveryKey(secret)) =
                    self.pages.sync_status().notice
                {
                    if ui.clipboard.copy_secret(secret) {
                        ui.chrome.toast(Toast::Info("Recovery key copied".into()));
                    } else {
                        ui.report_error("Could not copy recovery key to the clipboard.");
                    }
                }
                Ok(())
            }
            #[cfg(feature = "sync")]
            ChromeIntent::Sync(action) => {
                if let Some(request) = action.into_request() {
                    self.pages.sync_request(request);
                }
                Ok(())
            }
        };
        self.report(result);
    }

    fn search(&self, query: &str) -> Result<Vec<SearchHit>> {
        self.pages.read(|b| b.search_pages_and_captures(query))
    }

    fn search_imported(&self, query: &str) -> Result<Vec<ImportedPage>> {
        self.pages.read(|b| b.search_imported(query, 24))
    }

    fn preview(&self, visit: VisitId) -> Result<VisitPreview> {
        self.pages.read(|b| b.preview(visit))
    }

    fn focus_page(&self) {
        self.pages.focus();
        self.chrome.raise();
    }
}

impl Ui {
    fn read_capture(&self, id: i64) -> Result<()> {
        let (capture, visit, forest) = self.pages.read(|browser| -> Result<_> {
            let capture = browser.capture(id)?;
            let visit = browser.visit(capture.visit)?;
            Ok((
                capture,
                visit,
                ForestProjection::from_snapshot(browser.snapshot()?, browser.tree_states()?)?,
            ))
        })?;
        self.chrome.read(&capture, &visit, &forest);
        Ok(())
    }

    fn read_captures(&self, visit: VisitId) -> Result<()> {
        let captures = self.pages.read(|b| b.captures(visit))?;
        match captures.as_slice() {
            [] => anyhow::bail!(
                "No saved text for this page yet. Select some text and remember it, or turn on Remember pages."
            ),
            [only] => self.read_capture(only.id),
            several => {
                self.chrome.choose(several);
                Ok(())
            }
        }
    }

    fn handle_import_bookmarks_html(&self) -> Result<()> {
        let dialog = gtk::FileChooserNative::new(
            Some("Import bookmarks from HTML"),
            Some(&self.window),
            gtk::FileChooserAction::Open,
            Some("Import"),
            Some("Cancel"),
        );
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("HTML bookmark files"));
        filter.add_pattern("*.html");
        filter.add_pattern("*.htm");
        dialog.add_filter(filter);
        if dialog.run() == gtk::ResponseType::Accept {
            if let Some(path) = dialog.filename() {
                let html = std::fs::read_to_string(&path)
                    .context("Could not read the bookmarks HTML file.")?;
                let added = self.pages.import_bookmarks_html(&html)?;
                self.schedule_refresh();
                let label = match added {
                    0 => "No new bookmarks found in file.".to_owned(),
                    1 => "Imported 1 bookmark.".to_owned(),
                    n => format!("Imported {n} bookmarks."),
                };
                self.chrome.toast(Toast::Info(label));
            }
        }
        Ok(())
    }

    fn handle_export_bookmarks_html(&self) -> Result<()> {
        let dialog = gtk::FileChooserNative::new(
            Some("Export bookmarks as HTML"),
            Some(&self.window),
            gtk::FileChooserAction::Save,
            Some("Export"),
            Some("Cancel"),
        );
        dialog.set_do_overwrite_confirmation(true);
        dialog.set_current_name("canopy-bookmarks.html");
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("HTML files"));
        filter.add_pattern("*.html");
        dialog.add_filter(filter);
        if dialog.run() == gtk::ResponseType::Accept {
            if let Some(path) = dialog.filename() {
                let html = self.pages.export_bookmarks_html()?;
                crate::atomic_file::write(&path, html.as_bytes())?;
                self.chrome
                    .toast(Toast::Info("Exported bookmarks as HTML.".into()));
            }
        }
        Ok(())
    }

    fn handle_import_browser_profile(
        &self,
        browser: crate::import::BrowserKind,
        path: &Path,
    ) -> Result<()> {
        match browser {
            crate::import::BrowserKind::Firefox => {
                let profile = crate::import::firefox_profile(path)?;
                let added =
                    self.pages
                        .import_pages(&profile.source, &profile.pages, &profile.bookmarks)?;
                self.schedule_refresh();
                self.chrome.toast(Toast::Info(format!(
                    "Imported {} history pages and {added} new bookmarks from Firefox ({}).",
                    profile.pages.len(),
                    profile.name
                )));
            }
            crate::import::BrowserKind::Chrome
            | crate::import::BrowserKind::Chromium
            | crate::import::BrowserKind::Brave => {
                let profile = crate::import::chromium_profile(browser, path)?;
                let added =
                    self.pages
                        .import_pages(&profile.source, &profile.pages, &profile.bookmarks)?;
                let logins_result = match profile.logins {
                    Ok(read) => match self.login_sources.vault() {
                        Some(vault) => vault
                            .upsert_imported(&profile.source, &read.items)
                            .map(|count| (count, read.skipped))
                            .map_err(|err| err.to_string()),
                        None => Err("Canopy vault is unavailable.".to_owned()),
                    },
                    Err(err) => Err(err.to_string()),
                };
                let cookies_result = match profile.cookies {
                    Ok(read) => self
                        .inbox
                        .post(&read.items)
                        .map(|count| (count, read.skipped))
                        .map_err(|_| "Could not post imported cookies.".to_owned()),
                    Err(err) => Err(err.to_string()),
                };
                self.schedule_refresh();
                self.chrome.toast(chromium_import_toast(
                    browser,
                    &profile.name,
                    profile.pages.len(),
                    added,
                    logins_result,
                    cookies_result,
                ));
            }
        }
        Ok(())
    }
}

impl Ui {
    /// Hands a downloaded file, or the folder it was saved in, to the desktop's usual app.
    fn open_file(&self, id: i64, folder: bool) -> Result<()> {
        let download = self.pages.read(|b| b.download(id))?;
        let name = download.name();
        let directory = download.path.parent().unwrap_or(Path::new("/"));
        let directory_name = directory
            .file_name()
            .map_or_else(|| "its folder".into(), |name| name.to_string_lossy());
        let target = if folder { directory } else { &download.path };
        if !target.exists() {
            // The strip may still draw the file as present.
            self.schedule_refresh();
            if folder {
                anyhow::bail!("{directory_name}, where {name} was saved, no longer exists.");
            }
            anyhow::bail!("{name} is no longer in {directory_name}. It was moved or deleted.");
        }
        let launch = self.window.display().app_launch_context();
        gio::AppInfo::launch_default_for_uri(&gio::File::for_path(target).uri(), launch.as_ref())
            .map_err(|error| {
                let shown = if folder { &*directory_name } else { &*name };
                anyhow::anyhow!("Could not open {shown}. {}", error.message())
            })
    }
}

fn download_toast(event: DownloadEvent) -> Toast {
    let name = |path: &Path| {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    match event {
        DownloadEvent::Started(name) => Toast::Info(format!("Downloading {name}…")),
        DownloadEvent::Saved(path) => Toast::Info(format!(
            "Saved {} in {}.",
            name(&path),
            path.parent().map(name).unwrap_or_default()
        )),
        DownloadEvent::Failed { name, reason } => Toast::Error(format!(
            "Could not download {}. {reason}",
            name.as_deref().unwrap_or("the file")
        )),
    }
}

fn format_import_skipped(
    counts: &std::collections::BTreeMap<crate::import::SkipReason, usize>,
) -> Option<String> {
    if counts.is_empty() {
        return None;
    }
    let details: Vec<String> = counts
        .iter()
        .map(|(reason, count)| format!("{count} {}", reason.label()))
        .collect();
    Some(format!("skipped {}", details.join(", ")))
}

fn chromium_import_toast(
    browser: crate::import::BrowserKind,
    profile_name: &str,
    history_count: usize,
    bookmarks_added: usize,
    logins: std::result::Result<
        (
            usize,
            std::collections::BTreeMap<crate::import::SkipReason, usize>,
        ),
        String,
    >,
    cookies: std::result::Result<
        (
            usize,
            std::collections::BTreeMap<crate::import::SkipReason, usize>,
        ),
        String,
    >,
) -> Toast {
    let mut parts = vec![
        format!("{history_count} history pages"),
        format!("{bookmarks_added} new bookmarks"),
    ];
    let mut issues = Vec::new();

    match logins {
        Ok((count, skipped)) => match format_import_skipped(&skipped) {
            Some(note) => parts.push(format!("{count} passwords ({note})")),
            None if count > 0 => parts.push(format!("{count} passwords")),
            None => {}
        },
        Err(err) => issues.push(format!("Passwords not imported: {err}")),
    }

    match cookies {
        Ok((count, skipped)) => match format_import_skipped(&skipped) {
            Some(note) => parts.push(format!("{count} cookies ({note})")),
            None if count > 0 => parts.push(format!("{count} cookies")),
            None => {}
        },
        Err(err) => issues.push(format!("Cookies not imported: {err}")),
    }

    let summary = format!(
        "Imported {} from {} ({profile_name}).",
        parts.join(", "),
        browser.label()
    );
    if issues.is_empty() {
        Toast::Info(summary)
    } else {
        Toast::Error(format!("{summary} {}", issues.join(" ")))
    }
}

fn signed_out_toast(signed_out: &[crate::mail::SignedOut]) -> Option<String> {
    let first = signed_out.first()?;
    if signed_out.iter().all(|item| item.label == first.label) {
        let addresses = signed_out
            .iter()
            .map(|item| item.address.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!("Signed out of {} as {addresses}.", first.label))
    } else {
        let entries = signed_out
            .iter()
            .map(|item| format!("{} ({})", item.address, item.label))
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!("Signed out of mail as {entries}."))
    }
}

#[cfg(test)]
mod import_toast_tests {
    use super::*;
    use crate::import::{BrowserKind, SkipReason};
    use std::collections::BTreeMap;

    #[test]
    fn signed_out_toast_uses_source_labels() {
        use crate::mail::{SignedOut, SourceId};
        assert_eq!(signed_out_toast(&[]), None);
        assert_eq!(
            signed_out_toast(&[SignedOut {
                source: SourceId::gmail(),
                label: "Gmail".to_owned(),
                address: "ana@example.test".to_owned(),
            }])
            .as_deref(),
            Some("Signed out of Gmail as ana@example.test.")
        );
        assert_eq!(
            signed_out_toast(&[SignedOut {
                source: SourceId::new("fastmail"),
                label: "Fastmail".to_owned(),
                address: "ana@fastmail.test".to_owned(),
            }])
            .as_deref(),
            Some("Signed out of Fastmail as ana@fastmail.test.")
        );
        assert_eq!(
            signed_out_toast(&[
                SignedOut {
                    source: SourceId::gmail(),
                    label: "Gmail".to_owned(),
                    address: "ana@example.test".to_owned(),
                },
                SignedOut {
                    source: SourceId::new("fastmail"),
                    label: "Fastmail".to_owned(),
                    address: "ana@fastmail.test".to_owned(),
                },
            ])
            .as_deref(),
            Some("Signed out of mail as ana@example.test (Gmail), ana@fastmail.test (Fastmail).")
        );
    }

    #[test]
    fn chromium_import_toast_surfaces_section_errors_and_skipped_counts() {
        let mut skipped_logins = BTreeMap::new();
        skipped_logins.insert(SkipReason::Undecryptable, 2);

        let toast = chromium_import_toast(
            BrowserKind::Brave,
            "Default",
            10,
            3,
            Ok((4, skipped_logins)),
            Err("Chrome Safe Storage is unavailable.".into()),
        );
        let Toast::Error(text) = toast else {
            panic!("expected Toast::Error when a section fails");
        };
        assert!(text.contains("10 history pages"));
        assert!(text.contains("3 new bookmarks"));
        assert!(text.contains("4 passwords (skipped 2 unreadable)"));
        assert!(text.contains("Cookies not imported: Chrome Safe Storage is unavailable."));

        let ok_toast = chromium_import_toast(
            BrowserKind::Chrome,
            "Default",
            5,
            1,
            Ok((2, BTreeMap::new())),
            Ok((7, BTreeMap::new())),
        );
        assert!(
            matches!(ok_toast, Toast::Info(ref s) if s.contains("2 passwords") && s.contains("7 cookies"))
        );
    }
}
