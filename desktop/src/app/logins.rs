use std::time::Instant;

use anyhow::{Context, Result, ensure};
use canopy::{
    address::WebOrigin,
    days::now_ms,
    login_helper::{HelperRequest, LoginHelper},
    logins::{
        Login, LoginProvider, Logins, Reply, SavedLogin, VAULT_NAME,
        autofill::{Answer, Autofill, Looked, SaveOffer, Seen, Settled, Step, Ticket},
    },
    secret::Secret,
    sync::Zeroizing,
};
use url::Url;

struct External {
    helper: LoginHelper,
    replies: async_channel::Sender<Response>,
    _requests: async_channel::Sender<HelperRequest>,
    _process: gpui::Task<()>,
    _listener: gpui::Task<()>,
}

pub(super) enum Response {
    Found(Ticket, Url, Result<Reply<Vec<SavedLogin>>>),
    Unlocked(Result<bool>),
    Stored(Result<Reply<()>>),
}

async fn run(request: &HelperRequest) -> Result<Zeroizing<String>> {
    use futures_lite::{AsyncReadExt, AsyncWriteExt, future};
    use std::process::Stdio;

    const MAX_REPLY: u64 = 4 * 1024 * 1024;
    let exchange = async {
        let mut child = async_process::Command::new(&request.program)
            .arg(request.verb)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(request.input.as_bytes()).await?;
        drop(stdin);
        let mut output = Zeroizing::new(String::new());
        child
            .stdout
            .take()
            .unwrap()
            .take(MAX_REPLY + 1)
            .read_to_string(&mut output)
            .await?;
        ensure!(
            output.len() as u64 <= MAX_REPLY,
            "The login helper reply was too large."
        );
        child.status().await?;
        Ok(output)
    };
    future::or(exchange, async {
        async_io::Timer::after(request.patience).await;
        anyhow::bail!("The login helper took too long to answer.")
    })
    .await
}

pub(super) struct LoginsUi {
    external: Option<External>,
    pub locked: Option<String>,
    unlocking: bool,
    autofill: Autofill,
    password_field: bool,
    pub accounts: Option<(u64, Vec<String>)>,
    pub save: Option<SaveOffer>,
}

impl LoginsUi {
    pub(super) fn new() -> Self {
        Self {
            external: None,
            locked: None,
            unlocking: false,
            autofill: Autofill::new(VAULT_NAME.to_owned()),
            password_field: false,
            accounts: None,
            save: None,
        }
    }

    pub(super) fn with_helper(name: &str, cx: &mut gpui::Context<super::Shell>) -> Result<Self> {
        let (send, requests) = async_channel::bounded::<HelperRequest>(8);
        let dispatch = send.downgrade();
        let helper = LoginHelper::find_with(name, move |request| {
            let Some(send) = dispatch.upgrade() else {
                return;
            };
            if let Err(error) = send.try_send(request) {
                (error.into_inner().done)(Err(anyhow::anyhow!("The login helper is busy.")));
            }
        })?;
        let process = cx.foreground_executor().spawn(async move {
            while let Ok(request) = requests.recv().await {
                let output = run(&request).await;
                (request.done)(output);
            }
        });
        let (replies, events) = async_channel::unbounded();
        let listener = cx.spawn(async move |this, cx| {
            while let Ok(reply) = events.recv().await {
                if this
                    .update(cx, |shell, cx| shell.helper_reply(reply, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            autofill: Autofill::new(helper.name()),
            external: Some(External {
                helper,
                replies,
                _requests: send,
                _process: process,
                _listener: listener,
            }),
            ..Self::new()
        })
    }

    pub(super) fn uses_helper(&self) -> bool {
        self.external.is_some()
    }

    pub(super) fn unlock(&mut self) {
        if self.unlocking || self.locked.is_none() {
            return;
        }
        if let Some(external) = &self.external {
            self.unlocking = true;
            let tx = external.replies.clone();
            external.helper.unlock(Box::new(move |result| {
                let _ = tx.try_send(Response::Unlocked(result));
            }));
        }
    }

    pub(super) fn reply(&mut self, vault: &Logins, reply: Response) -> Result<()> {
        match reply {
            Response::Found(ticket, page, accounts) => {
                let failed = accounts.is_err() && self.autofill.is_offer_lookup(ticket);
                self.looked(vault, ticket, page, accounts);
                ensure!(!failed, "The login helper could not look up accounts.");
            }
            Response::Unlocked(result) => {
                self.unlocking = false;
                if result? {
                    self.refresh(vault);
                }
            }
            Response::Stored(result) => {
                ensure!(
                    matches!(result?, Reply::Ready(())),
                    "The password manager is locked. The login was not saved."
                );
                self.refresh(vault);
            }
        }
        Ok(())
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
                if let Some(external) = &self.external {
                    let tx = external.replies.clone();
                    external.helper.save(
                        login,
                        Box::new(move |result| {
                            let _ = tx.try_send(Response::Stored(result));
                        }),
                    );
                } else {
                    vault.keep(login)?;
                    self.refresh(vault);
                }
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
        if let Some(external) = &self.external {
            let password = external.helper.password(&login)?;
            return Ok((login.username, self.password_field.then_some(password)));
        }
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

    fn looked(
        &mut self,
        vault: &Logins,
        ticket: Ticket,
        page: Url,
        accounts: Result<Reply<Vec<SavedLogin>>>,
    ) {
        let saves_allowed = !self.autofill.is_offer_lookup(ticket)
            && WebOrigin::of(&page)
                .is_some_and(|origin| vault.saves_allowed(&origin).unwrap_or(false));
        let provider: &dyn LoginProvider = match &self.external {
            Some(external) => &external.helper,
            None => vault,
        };
        let mut next = self.autofill.looked(
            ticket,
            Looked {
                accounts,
                saves_allowed,
            },
            provider,
            Instant::now(),
        );
        for action in &mut next {
            if let Step::AskSave(Some(offer)) = action {
                offer.site = page.origin().ascii_serialization();
            }
        }
        self.apply(next, Some(vault));
    }

    fn apply(&mut self, steps: Vec<Step>, vault: Option<&Logins>) {
        for step in steps {
            match step {
                Step::LookUp { ticket, page } => {
                    let vault = vault.expect("only fields and refresh request a lookup");
                    if let Some(external) = &self.external {
                        let tx = external.replies.clone();
                        external.helper.for_page(
                            &page.clone(),
                            Box::new(move |result| {
                                let _ = tx.try_send(Response::Found(ticket, page, result));
                            }),
                        );
                    } else {
                        let accounts = vault.for_page(&page).map(Reply::Ready).map_err(Into::into);
                        self.looked(vault, ticket, page, accounts);
                    }
                }
                Step::Offer { offer, usernames } => {
                    self.accounts = (!usernames.is_empty()).then_some((offer, usernames));
                }
                Step::AskSave(offer) => self.save = offer,
                Step::Locked(name) => self.locked = name,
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
