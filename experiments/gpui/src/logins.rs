use std::time::Instant;

use anyhow::{Context, Result, ensure};
use canopy::{
    address::WebOrigin,
    days::now_ms,
    logins::{
        Login, Logins, Reply, VAULT_NAME,
        autofill::{Answer, Autofill, Looked, SaveOffer, Seen, Settled, Step},
    },
    secret::Secret,
};
use url::Url;

pub(super) struct LoginsUi {
    autofill: Autofill,
    password_field: bool,
    pub accounts: Option<(u64, Vec<String>)>,
    pub save: Option<SaveOffer>,
}

impl LoginsUi {
    pub(super) fn new() -> Self {
        Self {
            autofill: Autofill::new(VAULT_NAME.to_owned()),
            password_field: false,
            accounts: None,
            save: None,
        }
    }

    pub(super) fn new_document(&mut self) {
        if let Some(offer) = self.save.take() {
            self.autofill.answer(offer.id, Answer::NotNow);
        }
        self.password_field = false;
        let steps = self.autofill.seen(Seen::NewDocument, Instant::now());
        self.apply(steps, None);
    }

    pub(super) fn fields(
        &mut self,
        vault: &Logins,
        page: Url,
        username: bool,
        password: bool,
        asks: bool,
    ) {
        self.password_field = password;
        let fields = Seen::Fields {
            page,
            username,
            password,
            asks,
        };
        let steps = self.autofill.seen(fields, Instant::now());
        self.apply(steps, Some(vault));
    }

    pub(super) fn sent(&mut self, login: Login) {
        let steps = self.autofill.seen(Seen::Sent(login), Instant::now());
        self.apply(steps, None);
    }

    pub(super) fn refresh(&mut self, vault: &Logins) {
        let steps = self.autofill.refresh();
        self.apply(steps, Some(vault));
    }

    pub(super) fn sweep(&mut self) {
        self.sweep_at(Instant::now());
    }

    fn sweep_at(&mut self, now: Instant) {
        let steps = self.autofill.sweep(now);
        self.apply(steps, None);
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.autofill.deadline()
    }

    pub(super) fn answer(&mut self, vault: &Logins, id: u64, answer: Answer) -> Result<()> {
        self.sweep();
        let (settled, steps) = self.autofill.answer(id, answer);
        self.apply(steps, None);
        match settled {
            Settled::Save(login) => {
                ensure!(
                    vault.saves_allowed(&login.origin)?,
                    "Saving is disabled for this site."
                );
                vault.keep(login)?;
                self.refresh(vault);
            }
            Settled::Never(origin) => vault.never_save(&origin)?,
            Settled::Nothing => {}
        }
        Ok(())
    }

    pub(super) fn pick(
        &self,
        vault: &Logins,
        origin: &WebOrigin,
        offer: u64,
        index: usize,
    ) -> Result<(String, Option<Secret>)> {
        let login = self
            .autofill
            .pick(offer, index)
            .context("That login is no longer offered.")?;
        ensure!(&login.origin == origin, "The page origin changed.");
        let page = Url::parse(origin.as_str())?;
        ensure!(
            vault.for_page(&page)?.contains(&login),
            "That login is no longer available."
        );
        let password = self
            .password_field
            .then(|| vault.password(&login))
            .transpose()?;
        vault.touch_used(login.id, now_ms())?;
        Ok((login.username, password))
    }

    fn apply(&mut self, steps: Vec<Step>, vault: Option<&Logins>) {
        for step in steps {
            match step {
                Step::LookUp { ticket, page } => {
                    let vault = vault.expect("only fields and refresh request a lookup");
                    let accounts = vault.for_page(&page).map(Reply::Ready).map_err(Into::into);
                    let saving = !self.autofill.is_offer_lookup(ticket);
                    let saves_allowed = saving
                        && WebOrigin::of(&page)
                            .is_some_and(|origin| vault.saves_allowed(&origin).unwrap_or(false));
                    let mut next = self.autofill.looked(
                        ticket,
                        Looked {
                            accounts,
                            saves_allowed,
                        },
                        vault,
                        Instant::now(),
                    );
                    for action in &mut next {
                        if let Step::AskSave(Some(offer)) = action {
                            offer.site = page.origin().ascii_serialization();
                        }
                    }
                    self.apply(next, Some(vault));
                }
                Step::Offer { offer, usernames } => {
                    self.accounts = (!usernames.is_empty()).then_some((offer, usernames));
                }
                Step::AskSave(offer) => self.save = offer,
                Step::Locked(_) => {}
            }
        }
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use canopy::{
        logins::Change,
        secrets::{FileSecret, Purpose},
    };
    use tempfile::{TempDir, tempdir};

    fn vault(dir: &TempDir) -> Result<Logins> {
        let store = FileSecret::new(dir.path(), Purpose::Logins);
        Ok(Logins::open_with(dir.path(), Box::new(store))?)
    }

    fn page() -> Url {
        Url::parse("https://example.test/sign-in").unwrap()
    }

    fn login(password: &str) -> Login {
        Login {
            origin: WebOrigin::of(&page()).unwrap(),
            username: "test".into(),
            password: Secret::new(password.into()),
            last_used: 0,
        }
    }

    #[test]
    fn only_a_current_choice_on_the_right_origin_can_fill() -> Result<()> {
        let dir = tempdir()?;
        let vault = vault(&dir)?;
        vault.keep(login("first"))?;
        let mut ui = LoginsUi::new();
        let origin = WebOrigin::of(&page()).unwrap();
        let other = WebOrigin::parse("https://example.test:8443").unwrap();
        ui.fields(&vault, page(), true, true, true);
        let old = ui.accounts.as_ref().unwrap().0;
        ui.refresh(&vault);
        let offer = ui.accounts.as_ref().unwrap().0;
        assert!(ui.pick(&vault, &origin, old, 0).is_err());
        assert!(ui.pick(&vault, &other, offer, 0).is_err());
        assert!(ui.pick(&vault, &origin, offer, 1).is_err());
        assert_eq!(vault.entries("")?[0].last_used, 0);
        let (username, password) = ui.pick(&vault, &origin, offer, 0)?;
        assert!(username == "test");
        assert_eq!(password, Some(Secret::new("first".into())));
        assert!(vault.entries("")?[0].last_used > 0);
        ui.new_document();
        assert!(ui.accounts.is_none());
        assert!(ui.pick(&vault, &origin, offer, 0).is_err());
        Ok(())
    }

    #[test]
    fn username_only_needs_a_live_account_but_no_decryption_key() -> Result<()> {
        let dir = tempdir()?;
        let vault = vault(&dir)?;
        let id = vault.keep(login("first"))?;
        let other = tempdir()?;
        let keyless = Logins::open_with(
            dir.path(),
            Box::new(FileSecret::new(other.path(), Purpose::Logins)),
        )?;
        let mut ui = LoginsUi::new();
        let origin = WebOrigin::of(&page()).unwrap();
        ui.fields(&keyless, page(), true, true, true);
        let offer = ui.accounts.as_ref().unwrap().0;
        assert!(ui.pick(&keyless, &origin, offer, 0).is_err());
        ui.fields(&keyless, page(), true, false, true);
        let offer = ui.accounts.as_ref().unwrap().0;
        let (username, password) = ui.pick(&keyless, &origin, offer, 0)?;
        assert!(username == "test" && password.is_none());
        vault.change(
            id,
            Change {
                username: Some("renamed".into()),
                ..Change::default()
            },
        )?;
        assert!(ui.pick(&keyless, &origin, offer, 0).is_err());
        ui.refresh(&keyless);
        let offer = ui.accounts.as_ref().unwrap().0;
        vault.delete(id)?;
        assert!(ui.pick(&keyless, &origin, offer, 0).is_err());
        ui.refresh(&keyless);
        assert!(ui.accounts.is_none());
        Ok(())
    }

    fn submit(ui: &mut LoginsUi, vault: &Logins, password: &str) {
        ui.sent(login(password));
        ui.new_document();
        ui.fields(vault, page(), false, false, false);
    }

    #[test]
    fn saving_and_updating_require_confirmation() -> Result<()> {
        let dir = tempdir()?;
        let vault = vault(&dir)?;
        let mut ui = LoginsUi::new();
        submit(&mut ui, &vault, "first");
        let offer = ui.save.as_ref().unwrap();
        assert!(!offer.update);
        assert_eq!(offer.site, page().origin().ascii_serialization());
        assert!(vault.for_page(&page())?.is_empty());
        let id = offer.id;
        ui.answer(&vault, id, Answer::Save)?;
        let saved = vault.for_page(&page())?.remove(0);
        assert_eq!(vault.password(&saved)?, Secret::new("first".into()));
        submit(&mut ui, &vault, "first");
        assert!(ui.save.is_none());
        submit(&mut ui, &vault, "second");
        ui.answer(&vault, id, Answer::Save)?;
        let update = ui.save.as_ref().unwrap();
        assert!(update.update);
        assert_eq!(vault.password(&saved)?, Secret::new("first".into()));
        ui.answer(&vault, update.id, Answer::Save)?;
        assert_eq!(vault.password(&saved)?, Secret::new("second".into()));
        Ok(())
    }

    #[test]
    fn leaving_the_confirmation_page_discards_the_save_offer() -> Result<()> {
        let dir = tempdir()?;
        let vault = vault(&dir)?;
        let mut ui = LoginsUi::new();
        submit(&mut ui, &vault, "first");
        let id = ui.save.as_ref().unwrap().id;
        ui.new_document();
        assert!(ui.save.is_none() && ui.deadline().is_none());
        ui.answer(&vault, id, Answer::Save)?;
        assert!(vault.for_page(&page())?.is_empty());
        Ok(())
    }

    #[test]
    fn dismissed_and_expired_offers_do_not_save_and_never_stops_future_offers() -> Result<()> {
        let dir = tempdir()?;
        let vault = vault(&dir)?;
        let mut ui = LoginsUi::new();
        submit(&mut ui, &vault, "first");
        ui.answer(&vault, ui.save.as_ref().unwrap().id, Answer::NotNow)?;
        assert!(ui.save.is_none() && ui.deadline().is_none());
        submit(&mut ui, &vault, "first");
        let id = ui.save.as_ref().unwrap().id;
        ui.sweep_at(ui.deadline().unwrap());
        assert!(ui.save.is_none() && ui.deadline().is_none());
        ui.answer(&vault, id, Answer::Save)?;
        submit(&mut ui, &vault, "first");
        ui.answer(&vault, ui.save.as_ref().unwrap().id, Answer::Never)?;
        submit(&mut ui, &vault, "first");
        assert!(ui.save.is_none());
        assert!(vault.for_page(&page())?.is_empty());
        Ok(())
    }
}
