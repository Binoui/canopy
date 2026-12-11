//! Pure sign-in autofill and save-offer state machine shared across windows, popups, and mobile.

use std::time::{Duration, Instant};

use url::Url;

use super::{Login, LoginProvider, Reply, SavedLogin};
use crate::address::WebOrigin;

pub const PATIENCE: Duration = Duration::from_secs(60);
pub const OFFER_LIFE: Duration = Duration::from_secs(300);

/// Decides when a login sent to a page is worth offering to save.
#[derive(Default)]
pub struct SaveWatch {
    candidate: Option<Candidate>,
}

struct Candidate {
    login: Login,
    sent: Instant,
    new_document: bool,
}

impl SaveWatch {
    pub fn sent(&mut self, login: Login, now: Instant) {
        self.candidate = Some(Candidate {
            login,
            sent: now,
            new_document: false,
        });
    }

    pub fn new_document(&mut self) {
        if let Some(candidate) = &mut self.candidate {
            candidate.new_document = true;
        }
    }

    /// Reports whether the page shows a password field and yields the login once accepted.
    pub fn fields(&mut self, asks_password: bool, now: Instant) -> Option<Login> {
        let candidate = self.candidate.take()?;
        if now.duration_since(candidate.sent) > PATIENCE {
            return None;
        }
        if !asks_password {
            return Some(candidate.login);
        }
        if !candidate.new_document {
            self.candidate = Some(candidate);
        }
        None
    }

    /// Yields a pending sent login when a popup calls `window.close()` after a trusted submit.
    pub fn script_closed(&mut self, now: Instant) -> Option<Login> {
        let candidate = self.candidate.take()?;
        if now.duration_since(candidate.sent) > PATIENCE {
            return None;
        }
        Some(candidate.login)
    }
}

/// Whether `login` differs from what is saved: `Some(true)` for a new password on a saved
/// account, `Some(false)` for a new account, `None` when there is nothing to save. A login
/// sent without a user name belongs to the site's only saved account.
pub fn unsaved(
    provider: &dyn LoginProvider,
    login: &mut Login,
    saved: &[SavedLogin],
) -> Option<bool> {
    if login.username.is_empty() {
        match saved {
            [] => {}
            [only] => login.username.clone_from(&only.username),
            _ => return None,
        }
    }
    let mut update = false;
    for account in saved.iter().filter(|s| s.username == login.username) {
        if provider.password(account).ok()?.expose() == login.password.expose() {
            return None;
        }
        update = true;
    }
    Some(update)
}

#[derive(Debug)]
pub enum Seen {
    NewDocument,
    Fields {
        page: Url,
        username: bool,
        password: bool,
        asks: bool,
    },
    Sent(Login),
    ScriptClosed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket(u64);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Step {
    LookUp { ticket: Ticket, page: Url },
    Offer { offer: u64, usernames: Vec<String> },
    Locked(Option<String>),
    AskSave(Option<SaveOffer>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SaveOffer {
    pub id: u64,
    pub site: String,
    pub username: String,
    pub update: bool,
    pub keeper: String,
}

pub struct Looked {
    pub accounts: anyhow::Result<Reply<Vec<SavedLogin>>>,
    pub saves_allowed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Answer {
    Save,
    NotNow,
    Never,
}

#[derive(Debug)]
pub enum Settled {
    Save(Login),
    Never(WebOrigin),
    Nothing,
}

pub struct Autofill {
    provider: String,
    ticket: u64,
    offer_lookup: Option<Ticket>,
    save_lookup: Option<(Ticket, Login)>,
    page: Option<Url>,
    offer: (u64, Vec<SavedLogin>),
    locked: bool,
    watch: SaveWatch,
    asking: Option<(SaveOffer, Login, Instant)>,
    next_save: u64,
}

impl Autofill {
    pub fn new(provider: String) -> Self {
        Self {
            provider,
            ticket: 0,
            offer_lookup: None,
            save_lookup: None,
            page: None,
            offer: (0, Vec::new()),
            locked: false,
            watch: SaveWatch::default(),
            asking: None,
            next_save: 0,
        }
    }

    pub fn seen(&mut self, seen: Seen, now: Instant) -> Vec<Step> {
        let mut steps = Vec::new();
        match seen {
            Seen::NewDocument => {
                self.watch.new_document();
                self.clear_offer(&mut steps);
            }
            Seen::Fields {
                page,
                username,
                password,
                asks,
            } => {
                if username || password {
                    self.page = Some(page.clone());
                    let ticket = self.next_ticket();
                    self.offer_lookup = Some(ticket);
                    steps.push(Step::LookUp { ticket, page });
                } else {
                    self.clear_offer(&mut steps);
                }
                if let Some(login) = self.watch.fields(asks, now) {
                    self.begin_save_lookup(login, &mut steps);
                }
            }
            Seen::Sent(login) => {
                self.watch.sent(login, now);
            }
            Seen::ScriptClosed => {
                self.clear_offer(&mut steps);
                if let Some(login) = self.watch.script_closed(now) {
                    self.begin_save_lookup(login, &mut steps);
                }
            }
        }
        steps
    }

    /// Extracts a pending sent login on popup script-close so another surface can offer to save it.
    pub fn script_closed(&mut self, now: Instant) -> Option<Login> {
        self.page = None;
        self.offer_lookup = None;
        self.watch
            .script_closed(now)
            .or_else(|| self.save_lookup.take().map(|(_, login)| login))
            .or_else(|| {
                self.asking
                    .take()
                    .and_then(|(_, login, until)| (now < until).then_some(login))
            })
    }

    /// Begins a save-offer lookup for a login handed off from another surface (never auto-saves).
    pub fn consider_save(&mut self, login: Login) -> Vec<Step> {
        let mut steps = Vec::new();
        self.begin_save_lookup(login, &mut steps);
        steps
    }

    pub fn is_offer_lookup(&self, ticket: Ticket) -> bool {
        self.offer_lookup == Some(ticket)
    }

    /// Processes a provider lookup result for `ticket`. Stale tickets are ignored.
    pub fn looked(
        &mut self,
        ticket: Ticket,
        looked: Looked,
        provider: &dyn LoginProvider,
        now: Instant,
    ) -> Vec<Step> {
        let mut steps = Vec::new();
        if self.offer_lookup == Some(ticket) {
            self.offer_lookup = None;
            match looked.accounts {
                Ok(Reply::Ready(logins)) => self.apply_offer(logins, false, &mut steps),
                Ok(Reply::Locked) => self.apply_offer(Vec::new(), true, &mut steps),
                Err(_) => self.apply_offer(Vec::new(), false, &mut steps),
            }
            return steps;
        }
        if self
            .save_lookup
            .as_ref()
            .is_some_and(|(pending, _)| *pending == ticket)
        {
            let (_, mut login) = self.save_lookup.take().unwrap();
            if !looked.saves_allowed {
                return steps;
            }
            if let Ok(Reply::Ready(saved)) = looked.accounts {
                if let Some(update) = unsaved(provider, &mut login, &saved) {
                    self.next_save += 1;
                    let site = Url::parse(login.origin.as_str())
                        .ok()
                        .and_then(|url| url.host_str().map(str::to_owned))
                        .unwrap_or_default();
                    let offer = SaveOffer {
                        id: self.next_save,
                        site,
                        username: login.username.clone(),
                        update,
                        keeper: self.provider.clone(),
                    };
                    self.asking = Some((offer.clone(), login, now + OFFER_LIFE));
                    steps.push(Step::AskSave(Some(offer)));
                }
            }
        }
        steps
    }

    pub fn pick(&self, offer: u64, index: usize) -> Option<SavedLogin> {
        (self.offer.0 == offer)
            .then(|| self.offer.1.get(index).cloned())
            .flatten()
    }

    pub fn answer(&mut self, offer: u64, answer: Answer) -> (Settled, Vec<Step>) {
        let Some((_, login, _)) = self.asking.take_if(|(pending, _, _)| pending.id == offer) else {
            return (Settled::Nothing, Vec::new());
        };
        let settled = match answer {
            Answer::Save => Settled::Save(login),
            Answer::NotNow => Settled::Nothing,
            Answer::Never => Settled::Never(login.origin),
        };
        (settled, vec![Step::AskSave(None)])
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.asking.as_ref().map(|(_, _, until)| *until)
    }

    pub fn sweep(&mut self, now: Instant) -> Vec<Step> {
        if self
            .asking
            .as_ref()
            .is_some_and(|(_, _, until)| now >= *until)
        {
            self.asking = None;
            return vec![Step::AskSave(None)];
        }
        Vec::new()
    }

    pub fn provider_changed(&mut self, provider: String) -> Vec<Step> {
        self.provider = provider;
        self.offer_lookup = None;
        self.save_lookup = None;
        self.watch = SaveWatch::default();
        let mut steps = Vec::new();
        self.apply_offer(Vec::new(), false, &mut steps);
        if self.asking.take().is_some() {
            steps.push(Step::AskSave(None));
        }
        if let Some(page) = self.page.clone() {
            let ticket = self.next_ticket();
            self.offer_lookup = Some(ticket);
            steps.push(Step::LookUp { ticket, page });
        }
        steps
    }

    /// Re-queries accounts for the current sign-in page without changing provider or pending saves.
    pub fn refresh(&mut self) -> Vec<Step> {
        let Some(page) = self.page.clone() else {
            return Vec::new();
        };
        let ticket = self.next_ticket();
        self.offer_lookup = Some(ticket);
        vec![Step::LookUp { ticket, page }]
    }

    fn next_ticket(&mut self) -> Ticket {
        self.ticket += 1;
        Ticket(self.ticket)
    }

    fn begin_save_lookup(&mut self, login: Login, steps: &mut Vec<Step>) {
        let Ok(page) = Url::parse(login.origin.as_str()) else {
            return;
        };
        let ticket = self.next_ticket();
        self.save_lookup = Some((ticket, login));
        steps.push(Step::LookUp { ticket, page });
    }

    fn clear_offer(&mut self, steps: &mut Vec<Step>) {
        self.page = None;
        self.offer_lookup = None;
        self.apply_offer(Vec::new(), false, steps);
    }

    fn apply_offer(&mut self, logins: Vec<SavedLogin>, locked: bool, steps: &mut Vec<Step>) {
        if self.locked != locked {
            self.locked = locked;
            steps.push(Step::Locked(locked.then(|| self.provider.clone())));
        }
        if logins.is_empty() && self.offer.1.is_empty() {
            return;
        }
        self.offer.0 += 1;
        let usernames = logins.iter().map(|login| login.username.clone()).collect();
        self.offer.1 = logins;
        steps.push(Step::Offer {
            offer: self.offer.0,
            usernames,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret::Secret;

    #[test]
    fn provider_changed_clears_pending_save_watch() {
        let now = Instant::now();
        let origin = WebOrigin::of(&Url::parse("https://example.test/login").unwrap()).unwrap();
        let mut af = Autofill::new("Canopy vault".into());
        af.seen(
            Seen::Sent(Login {
                origin,
                username: "alice".into(),
                password: Secret::new("fake-pass".into()),
                last_used: 0,
            }),
            now,
        );
        af.provider_changed("External".into());
        let steps = af.seen(
            Seen::Fields {
                page: Url::parse("https://example.test/welcome").unwrap(),
                username: false,
                password: false,
                asks: false,
            },
            now + Duration::from_secs(1),
        );
        assert!(
            !steps.iter().any(|step| matches!(step, Step::LookUp { .. })),
            "switching providers must drop pending save candidates: {steps:?}"
        );
    }
}
