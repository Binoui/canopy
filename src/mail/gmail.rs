use std::time::Duration;
use url::Url;

use super::{feed, Account, SignedOut, SourceId, SourceSnapshot, Trouble};

pub(super) const LABEL: &str = "Gmail";
pub(super) const SIGN_IN_HOST: &str = "accounts.google.com";
const MAX_ACCOUNTS: u64 = 10;
const FIRST: Duration = Duration::from_secs(3);
const EVERY: Duration = Duration::from_secs(180);
const RETRY: Duration = Duration::from_secs(30);
const RETRY_MAX: Duration = Duration::from_secs(900);
const GAP: Duration = Duration::from_secs(20);
const PAGE_DELAY: Duration = Duration::from_secs(2);
#[cfg(feature = "desktop")]
const LINGER: Duration = Duration::from_secs(8);
#[cfg(feature = "desktop")]
const CONFIRM: Duration = Duration::from_secs(3);
#[cfg(feature = "desktop")]
const SETTLE: Duration = Duration::from_secs(15);
#[cfg(feature = "desktop")]
const UNCONFIRMED: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct AccountNumber(u8);

impl AccountNumber {
    pub(super) fn new(n: u64) -> Option<Self> {
        (n < MAX_ACCOUNTS).then_some(Self(n as u8))
    }

    pub(super) fn get(self) -> u8 {
        self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Origin {
    web: Url,
    kind: OriginKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OriginKind {
    Gmail,
    Fixture,
}

impl Origin {
    pub fn gmail() -> Self {
        Self {
            web: Url::parse("https://mail.google.com").unwrap(),
            kind: OriginKind::Gmail,
        }
    }

    pub fn configured() -> Option<Self> {
        match std::env::var("CANOPY_GMAIL_ORIGIN") {
            Ok(value) => Self::parse(&value).or_else(|| {
                eprintln!("Invalid CANOPY_GMAIL_ORIGIN; mail checks disabled.");
                None
            }),
            Err(_) if cfg!(feature = "gui-smoke") => None,
            Err(_) => Some(Self::gmail()),
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let url = Url::parse(text).ok()?;
        (matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none())
        .then_some(Self {
            web: url,
            kind: OriginKind::Fixture,
        })
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn sender_logo_url(&self, host: &str) -> Url {
        // The mail provider already knows the sender. Contacting the sender's site
        // would let that site know when the user opens the popup.
        let mut url = match self.kind {
            OriginKind::Gmail => Url::parse("https://t3.gstatic.com/faviconV2").unwrap(),
            OriginKind::Fixture => self.web.join("/faviconV2").unwrap(),
        };
        url.query_pairs_mut()
            .append_pair("client", "SOCIAL")
            .append_pair("type", "FAVICON")
            .append_pair("fallback_opts", "TYPE,SIZE,URL")
            .append_pair("url", &format!("http://{host}"))
            .append_pair("size", "64");
        url
    }

    pub(super) fn feed(&self, number: AccountNumber) -> Url {
        self.web
            .join(&format!("/mail/u/{}/feed/atom", number.get()))
            .unwrap()
    }

    /// Gmail resolves an address in place of the account number to that account's current
    /// number, so the link survives renumbering (measured 2026-11-17).
    pub(super) fn inbox(&self, address: &str) -> Url {
        self.web.join(&format!("/mail/u/{address}")).unwrap()
    }

    pub(super) fn serves(&self, url: &Url) -> bool {
        self.web.origin() == url.origin()
    }

    fn concerns(&self, page: &Url) -> bool {
        self.serves(page) || page.host_str() == Some(SIGN_IN_HOST)
    }
}

#[derive(Debug)]
enum Check {
    Read {
        accounts: Vec<Account>,
        max_number: Option<AccountNumber>,
    },
    Failed(Trouble),
}

struct Walk {
    read: Vec<Account>,
    number: AccountNumber,
    known_max: Option<AccountNumber>,
    max_seen: Option<AccountNumber>,
}

#[derive(Debug)]
enum Step {
    Fetch(AccountNumber),
    Done(Check),
}

impl Walk {
    fn start(known_max: Option<AccountNumber>) -> (Self, AccountNumber) {
        let number = AccountNumber(0);
        (
            Self {
                read: vec![],
                number,
                known_max,
                max_seen: None,
            },
            number,
        )
    }

    fn take(&mut self, outcome: feed::Outcome) -> Step {
        // Gmail can serve an already-seen account (typically u/0) directly with HTTP 200
        // for an unoccupied slot instead of redirecting to u/0/feed/atom.
        let outcome = match outcome {
            feed::Outcome::Inbox(account)
                if self
                    .read
                    .iter()
                    .any(|seen| seen.address.eq_ignore_ascii_case(&account.address)) =>
            {
                feed::Outcome::SignedOut
            }
            other => other,
        };
        match outcome {
            feed::Outcome::Inbox(account) => {
                self.max_seen = Some(self.max_seen.map_or(self.number, |m| m.max(self.number)));
                self.read.push(*account);
            }
            feed::Outcome::SignedOut if Some(self.number) > self.known_max => {
                return Step::Done(Check::Read {
                    accounts: std::mem::take(&mut self.read),
                    max_number: self.max_seen,
                })
            }
            feed::Outcome::SignedOut => (),
            feed::Outcome::Trouble(t) => return Step::Done(Check::Failed(t)),
        }
        match AccountNumber::new(u64::from(self.number.get()) + 1) {
            Some(next) => {
                self.number = next;
                Step::Fetch(next)
            }
            None => Step::Done(Check::Read {
                accounts: std::mem::take(&mut self.read),
                max_number: self.max_seen,
            }),
        }
    }
}

fn delay_after(check: &Check, failures: u32) -> Duration {
    match check {
        Check::Read { .. } => EVERY,
        Check::Failed(_) => RETRY
            .saturating_mul(1u32 << failures.saturating_sub(1).min(5))
            .min(RETRY_MAX),
    }
}

fn trigger_delay(wanted: Duration, since_last: Option<Duration>, gap: Duration) -> Duration {
    wanted.max(since_last.map_or(Duration::ZERO, |since| gap.saturating_sub(since)))
}

fn apply_check(
    previous: &SourceSnapshot,
    check: Check,
    now_ms: i64,
) -> (SourceSnapshot, Vec<SignedOut>, Option<AccountNumber>) {
    match check {
        Check::Read {
            accounts,
            max_number,
        } => {
            let gone = previous
                .accounts
                .iter()
                .filter(|old| !accounts.iter().any(|a| a.address == old.address))
                .map(|a| SignedOut {
                    source: SourceId::gmail(),
                    label: LABEL.to_owned(),
                    address: a.address.clone(),
                })
                .collect();
            (
                SourceSnapshot {
                    source: SourceId::gmail(),
                    label: LABEL.to_owned(),
                    accounts,
                    read_at: now_ms,
                    trouble: None,
                    trouble_detail: None,
                    locked: false,
                },
                gone,
                max_number,
            )
        }
        Check::Failed(trouble) => (
            SourceSnapshot {
                trouble: Some(trouble),
                ..previous.clone()
            },
            vec![],
            None,
        ),
    }
}

#[cfg(feature = "desktop")]
mod desktop {
    use std::{
        cell::{Cell, RefCell},
        rc::{Rc, Weak},
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    use gio::prelude::CancellableExt;
    use url::Url;

    use super::{
        apply_check, delay_after, trigger_delay, AccountNumber, Check, Origin, Step, Walk, CONFIRM,
        FIRST, GAP, LABEL, LINGER, PAGE_DELAY, SETTLE, UNCONFIRMED,
    };
    use crate::{
        mail::{
            feed,
            marks::{Key, Marks},
            MailSource, SignedOut, SourceId, SourceSnapshot, Unmarked,
        },
        pages::{ErrandEnd, ErrandTicket, Fetched, Pages},
        ui::mail_settings::{GmailMode, MailSettings},
    };

    type ChangedCallback = Box<dyn Fn(Vec<SignedOut>)>;

    pub(crate) struct GmailSource {
        me: Weak<Self>,
        id: SourceId,
        pages: Rc<Pages>,
        origin: Option<Origin>,
        gmail_mode: Cell<GmailMode>,
        gmail_seen: Cell<bool>,
        known_max: Cell<Option<AccountNumber>>,
        snapshot: RefCell<SourceSnapshot>,
        marks: RefCell<Marks<ErrandTicket>>,
        linger: Cell<Duration>,
        settle: Cell<Duration>,
        confirm: Cell<Duration>,
        unconfirmed: Cell<Duration>,
        phase: RefCell<Phase>,
        stopped: Cell<bool>,
        failures: Cell<u32>,
        ended: Cell<Option<Instant>>,
        page: RefCell<Option<(Url, String)>>,
        gap: Cell<Duration>,
        pending: Cell<Option<Duration>>,
        changed: RefCell<Option<ChangedCallback>>,
        on_gmail_seen: Box<dyn Fn()>,
    }

    enum Phase {
        Idle,
        Waiting {
            timer: glib::SourceId,
            due: Instant,
        },
        Checking {
            walk: Walk,
            cancel: gio::Cancellable,
            began: Instant,
        },
    }

    impl GmailSource {
        pub(crate) fn new(
            pages: Rc<Pages>,
            origin: Option<Origin>,
            settings: MailSettings,
            on_gmail_seen: impl Fn() + 'static,
        ) -> Rc<Self> {
            let source = Rc::new_cyclic(|me| Self {
                me: me.clone(),
                id: SourceId::gmail(),
                pages,
                origin,
                gmail_mode: Cell::new(settings.gmail),
                gmail_seen: Cell::new(settings.gmail_seen),
                known_max: Cell::new(None),
                snapshot: RefCell::new(SourceSnapshot::empty(SourceId::gmail(), LABEL)),
                marks: RefCell::default(),
                linger: Cell::new(LINGER),
                settle: Cell::new(SETTLE),
                confirm: Cell::new(CONFIRM),
                unconfirmed: Cell::new(UNCONFIRMED),
                phase: RefCell::new(Phase::Idle),
                stopped: Cell::new(false),
                failures: Cell::new(0),
                ended: Cell::new(None),
                page: RefCell::default(),
                gap: Cell::new(GAP),
                pending: Cell::new(None),
                changed: RefCell::default(),
                on_gmail_seen: Box::new(on_gmail_seen),
            });
            if source.origin.is_some() && source.gmail_active() {
                source.wait(FIRST);
            }
            source
        }

        fn gmail_active(&self) -> bool {
            MailSettings {
                gmail: self.gmail_mode.get(),
                gmail_seen: self.gmail_seen.get(),
                helpers: vec![],
            }
            .gmail_active()
        }

        pub(crate) fn set_mode(&self, mode: GmailMode, gmail_seen: bool) {
            if self.stopped.get() {
                return;
            }
            let was_active = self.gmail_active();
            self.gmail_mode.set(mode);
            self.gmail_seen.set(gmail_seen);
            let now_active = self.gmail_active();
            if was_active && !now_active {
                self.cancel_activity();
                self.pending.set(None);
                self.failures.set(0);
                self.ended.set(None);
                self.known_max.set(None);
                self.page.borrow_mut().take();
                self.marks.replace(Marks::default());
                *self.snapshot.borrow_mut() = SourceSnapshot::empty(SourceId::gmail(), LABEL);
                self.emit_changed(vec![]);
            } else if !was_active && now_active {
                self.pull_forward(Duration::ZERO);
            }
        }

        #[cfg(feature = "gui-smoke")]
        pub(crate) fn set_gap(&self, gap: Duration) {
            self.gap.set(gap);
        }

        #[cfg(feature = "gui-smoke")]
        pub(crate) fn set_mark_pace(
            &self,
            linger: Duration,
            settle: Duration,
            confirm: Duration,
            unconfirmed: Duration,
        ) {
            self.linger.set(linger);
            self.settle.set(settle);
            self.confirm.set(confirm);
            self.unconfirmed.set(unconfirmed);
        }

        fn emit_changed(&self, signed_out: Vec<SignedOut>) {
            if let Some(callback) = self.changed.borrow().as_ref() {
                callback(signed_out);
            }
        }

        fn page_left(&self, key: Key, end: ErrandEnd) {
            if self.stopped.get() || !self.gmail_active() {
                return;
            }
            let result = match end {
                ErrandEnd::Done => Ok(()),
                ErrandEnd::Strayed => Err(Unmarked::SignIn),
                ErrandEnd::Failed => Err(Unmarked::NoAnswer),
            };
            let changed = self
                .marks
                .borrow_mut()
                .page_left(&key, result, Instant::now());
            match result {
                Ok(()) => self.pull_forward(self.confirm.get()),
                Err(Unmarked::SignIn) => self.pull_forward(Duration::ZERO),
                Err(_) => (),
            }
            if changed {
                self.emit_changed(vec![]);
            }
        }

        fn cancel_activity(&self) {
            match self.phase.replace(Phase::Idle) {
                Phase::Waiting { timer, .. } => timer.remove(),
                Phase::Checking { cancel, .. } => cancel.cancel(),
                Phase::Idle => (),
            }
        }

        fn pull_forward(&self, wanted: Duration) {
            if self.stopped.get() || self.origin.is_none() || !self.gmail_active() {
                return;
            }
            let delay = trigger_delay(
                wanted,
                self.ended.get().map(|t| t.elapsed()),
                self.gap.get(),
            );
            match &*self.phase.borrow() {
                Phase::Checking { .. } => {
                    let wanted = self.pending.get().map_or(wanted, |p| p.min(wanted));
                    self.pending.set(Some(wanted));
                    return;
                }
                Phase::Waiting { due, .. } if *due <= Instant::now() + delay => return,
                _ => (),
            }
            if let Phase::Waiting { timer, .. } = self.phase.replace(Phase::Idle) {
                timer.remove();
            }
            self.wait(delay);
        }

        fn wait(&self, delay: Duration) {
            let weak = self.me.clone();
            let timer = glib::timeout_add_local_once(delay, move || {
                if let Some(source) = weak.upgrade() {
                    source.begin();
                }
            });
            *self.phase.borrow_mut() = Phase::Waiting {
                timer,
                due: Instant::now() + delay,
            };
        }

        fn begin(&self) {
            if self.stopped.get() || !self.gmail_active() {
                return;
            }
            let (walk, first) = Walk::start(self.known_max.get());
            *self.phase.borrow_mut() = Phase::Checking {
                walk,
                cancel: gio::Cancellable::new(),
                began: Instant::now(),
            };
            self.fetch(first);
        }

        fn fetch(&self, number: AccountNumber) {
            let Some(origin) = &self.origin else { return };
            let cancel = match &*self.phase.borrow() {
                Phase::Checking { cancel, .. } => cancel.clone(),
                _ => return,
            };
            let weak = self.me.clone();
            self.pages
                .fetch(&origin.feed(number), Some(&cancel), move |fetched| {
                    if let Some(source) = weak.upgrade() {
                        source.answered(number, fetched);
                    }
                });
        }

        fn answered(&self, number: AccountNumber, fetched: anyhow::Result<Fetched>) {
            if self.stopped.get() || !self.gmail_active() {
                return;
            }
            let Some(origin) = &self.origin else { return };
            let answer = fetched.as_ref().ok().map(|f| feed::Answer {
                status: f.status,
                location: f.location.as_deref(),
                body: &f.body,
            });
            let outcome = feed::read(answer.as_ref(), origin, number);
            let step = match &mut *self.phase.borrow_mut() {
                Phase::Checking { walk, .. } => walk.take(outcome),
                _ => return,
            };
            match step {
                Step::Fetch(next) => self.fetch(next),
                Step::Done(check) => self.finish(check),
            }
        }

        fn finish(&self, check: Check) {
            let began = match &*self.phase.borrow() {
                Phase::Checking { began, .. } => *began,
                _ => return,
            };
            let good = matches!(check, Check::Read { .. });
            let failures = if matches!(check, Check::Failed(_)) {
                self.failures.get().saturating_add(1)
            } else {
                0
            };
            self.failures.set(failures);
            self.ended.set(Some(Instant::now()));
            let mut delay = delay_after(&check, failures);
            if let Some(wanted) = self.pending.take() {
                delay = delay.min(trigger_delay(wanted, Some(Duration::ZERO), self.gap.get()));
            }
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            let (snapshot, signed_out, max_number) =
                apply_check(&self.snapshot.borrow(), check, now_ms);
            if good {
                self.known_max.set(max_number);
            }
            *self.snapshot.borrow_mut() = snapshot;
            let now = Instant::now();
            if good {
                if let Some(wanted) = self.marks.borrow_mut().checked(
                    &self.snapshot.borrow(),
                    began,
                    self.settle.get(),
                    now,
                ) {
                    delay = delay.min(trigger_delay(wanted, Some(Duration::ZERO), self.gap.get()));
                }
            }
            self.marks.borrow_mut().expire(now, self.unconfirmed.get());
            self.wait(delay);
            self.emit_changed(signed_out);
        }
    }

    impl MailSource for GmailSource {
        fn id(&self) -> &SourceId {
            &self.id
        }

        fn label(&self) -> &str {
            LABEL
        }

        fn snapshot(&self) -> SourceSnapshot {
            self.marks.borrow().shown(&self.snapshot.borrow())
        }

        fn connect_changed(&self, callback: ChangedCallback) {
            *self.changed.borrow_mut() = Some(callback);
        }

        fn check_soon(&self) {
            self.pull_forward(Duration::ZERO);
        }

        fn mark_read(&self, address: &str, id: &str) {
            if self.stopped.get() || !self.gmail_active() {
                return;
            }
            let changed =
                self.marks
                    .borrow_mut()
                    .mark(&self.snapshot.borrow(), address, id, |key, link| {
                        let weak = self.me.clone();
                        self.pages.run_errand(link, self.linger.get(), move |end| {
                            if let Some(source) = weak.upgrade() {
                                source.page_left(key, end);
                            }
                        })
                    });
            if changed {
                self.emit_changed(vec![]);
            }
        }

        fn notice_page(&self, url: &Url, title: &str) {
            if self.stopped.get() {
                return;
            }
            let Some(origin) = &self.origin else { return };
            if !origin.concerns(url) {
                self.page.borrow_mut().take();
                return;
            }
            if self.gmail_mode.get() == GmailMode::Off {
                return;
            }
            let activated = self.gmail_mode.get() == GmailMode::Auto && !self.gmail_seen.get();
            if activated {
                self.gmail_seen.set(true);
                (self.on_gmail_seen)();
            }
            let seen = (url.clone(), title.to_owned());
            if !activated && self.page.borrow().as_ref() == Some(&seen) {
                return;
            }
            *self.page.borrow_mut() = Some(seen);
            self.pull_forward(PAGE_DELAY);
        }

        fn stop(&self) {
            self.stopped.set(true);
            self.marks.replace(Marks::default());
            self.cancel_activity();
        }
    }

    impl Drop for GmailSource {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(feature = "desktop")]
pub(crate) use desktop::GmailSource;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::LogoPolicy;
    use feed::Outcome;

    fn account(n: u8) -> Box<Account> {
        let address = format!("a{n}@example.test");
        Box::new(Account {
            source: SourceId::gmail(),
            source_label: LABEL.to_owned(),
            inbox: Some(Origin::gmail().inbox(&address)),
            address,
            unread: 3,
            messages: vec![],
            logo_policy: LogoPolicy::ProviderProxy(Origin::gmail()),
            can_mark_read: true,
        })
    }

    fn read_accounts(step: Step) -> (Vec<Account>, Option<AccountNumber>) {
        let Step::Done(Check::Read {
            accounts,
            max_number,
        }) = step
        else {
            panic!("expected a complete good check, got {step:?}")
        };
        (accounts, max_number)
    }

    #[test]
    fn walks_accounts_and_stops_at_the_first_unknown_signed_out_slot() {
        let (mut walk, first) = Walk::start(None);
        assert_eq!(first, AccountNumber(0));
        assert!(matches!(
            walk.take(Outcome::Inbox(account(0))),
            Step::Fetch(AccountNumber(1))
        ));
        assert!(matches!(
            walk.take(Outcome::Inbox(account(1))),
            Step::Fetch(AccountNumber(2))
        ));
        let (accounts, max_number) = read_accounts(walk.take(Outcome::SignedOut));
        assert_eq!(accounts.len(), 2);
        assert_eq!(max_number, Some(AccountNumber(1)));
        let (empty, max_empty) = read_accounts(Walk::start(None).0.take(Outcome::SignedOut));
        assert!(empty.is_empty());
        assert_eq!(max_empty, None);
    }

    #[test]
    fn treats_duplicate_address_responses_as_unoccupied_slots() {
        // Single-account Gmail can return HTTP 200 with u/0's feed for u/1..u/9 instead of 302.
        let (mut walk, _) = Walk::start(None);
        assert!(matches!(
            walk.take(Outcome::Inbox(account(0))),
            Step::Fetch(AccountNumber(1))
        ));
        let mut upper = account(0);
        upper.address = upper.address.to_ascii_uppercase();
        let (accounts, max_number) = read_accounts(walk.take(Outcome::Inbox(upper)));
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].address, "a0@example.test");
        assert_eq!(max_number, Some(AccountNumber(0)));

        // When walking past a known hole at u/1, a fallback copy of u/0 skips the hole and
        // still discovers u/2, then stops once u/3 repeats u/0 past known_max.
        let (mut walk, _) = Walk::start(Some(AccountNumber(2)));
        assert!(matches!(
            walk.take(Outcome::Inbox(account(0))),
            Step::Fetch(AccountNumber(1))
        ));
        assert!(matches!(
            walk.take(Outcome::Inbox(account(0))),
            Step::Fetch(AccountNumber(2))
        ));
        assert!(matches!(
            walk.take(Outcome::Inbox(account(2))),
            Step::Fetch(AccountNumber(3))
        ));
        let (accounts, max_number) = read_accounts(walk.take(Outcome::Inbox(account(0))));
        assert_eq!(
            accounts
                .iter()
                .map(|a| a.address.as_str())
                .collect::<Vec<_>>(),
            ["a0@example.test", "a2@example.test"]
        );
        assert_eq!(max_number, Some(AccountNumber(2)));
    }

    #[test]
    fn walks_past_known_holes_and_discovers_new_accounts() {
        let (mut walk, _) = Walk::start(Some(AccountNumber(2)));
        walk.take(Outcome::Inbox(account(0)));
        assert!(matches!(
            walk.take(Outcome::SignedOut),
            Step::Fetch(AccountNumber(2))
        ));
        assert!(matches!(
            walk.take(Outcome::Inbox(account(2))),
            Step::Fetch(AccountNumber(3))
        ));
        assert!(matches!(
            walk.take(Outcome::Inbox(account(3))),
            Step::Fetch(AccountNumber(4))
        ));
        let (accounts, max_number) = read_accounts(walk.take(Outcome::SignedOut));
        assert_eq!(
            accounts
                .iter()
                .map(|a| a.address.as_str())
                .collect::<Vec<_>>(),
            ["a0@example.test", "a2@example.test", "a3@example.test"]
        );
        assert_eq!(max_number, Some(AccountNumber(3)));
    }

    #[test]
    fn failure_discards_a_partial_walk_and_ten_accounts_bound_it() {
        let (mut walk, _) = Walk::start(None);
        walk.take(Outcome::Inbox(account(0)));
        assert!(matches!(
            walk.take(Outcome::Trouble(Trouble::Unreachable)),
            Step::Done(Check::Failed(Trouble::Unreachable))
        ));
        let (mut walk, _) = Walk::start(None);
        for n in 0..9 {
            assert!(matches!(
                walk.take(Outcome::Inbox(account(n))),
                Step::Fetch(_)
            ));
        }
        let (accounts, max_number) = read_accounts(walk.take(Outcome::Inbox(account(9))));
        assert_eq!(accounts.len(), 10);
        assert_eq!(max_number, Some(AccountNumber(9)));
        assert!(AccountNumber::new(10).is_none());
        assert!(AccountNumber::new(256).is_none());
    }

    #[test]
    fn failures_keep_the_last_complete_list_and_success_names_missing_addresses() {
        let snapshot = SourceSnapshot {
            source: SourceId::gmail(),
            label: LABEL.to_owned(),
            accounts: vec![*account(0), *account(1)],
            read_at: 100,
            trouble: None,
            trouble_detail: None,
            locked: false,
        };
        let (failed, gone, _) = apply_check(&snapshot, Check::Failed(Trouble::Unreadable), 200);
        assert_eq!(failed.accounts, snapshot.accounts);
        assert_eq!(failed.read_at, 100);
        assert_eq!(failed.trouble, Some(Trouble::Unreadable));
        assert!(gone.is_empty());
        let renumbered = *account(1);
        let (good, gone, max_number) = apply_check(
            &failed,
            Check::Read {
                accounts: vec![renumbered.clone()],
                max_number: Some(AccountNumber(0)),
            },
            300,
        );
        assert_eq!(
            gone,
            [SignedOut {
                source: SourceId::gmail(),
                label: LABEL.to_owned(),
                address: "a0@example.test".to_owned(),
            }]
        );
        assert_eq!(good.trouble, None);
        assert_eq!(max_number, Some(AccountNumber(0)));
        let (again, gone, _) = apply_check(
            &good,
            Check::Read {
                accounts: vec![renumbered],
                max_number: Some(AccountNumber(0)),
            },
            300,
        );
        assert_eq!(again, good);
        assert!(gone.is_empty());
    }

    #[test]
    fn cadence_backs_off_and_triggers_respect_the_gap() {
        for (n, seconds) in [
            (1, 30),
            (2, 60),
            (3, 120),
            (4, 240),
            (5, 480),
            (6, 900),
            (u32::MAX, 900),
        ] {
            assert_eq!(
                delay_after(&Check::Failed(Trouble::Unreachable), n),
                Duration::from_secs(seconds)
            );
        }
        assert_eq!(
            delay_after(
                &Check::Read {
                    accounts: vec![],
                    max_number: None
                },
                9
            ),
            EVERY
        );
        assert_eq!(trigger_delay(Duration::ZERO, None, GAP), Duration::ZERO);
        assert_eq!(
            trigger_delay(PAGE_DELAY, Some(Duration::from_secs(5)), GAP),
            Duration::from_secs(15)
        );
        assert_eq!(trigger_delay(PAGE_DELAY, Some(GAP), GAP), PAGE_DELAY);
        assert_eq!(FIRST, Duration::from_secs(3));
    }

    #[test]
    fn accepts_only_bare_web_origins() {
        for text in ["http://localhost:42", "https://mail.google.com/"] {
            assert!(Origin::parse(text).is_some());
        }
        for text in [
            "file:///tmp/x",
            "https://host/path",
            "https://host/?x",
            "https://host/#x",
            "https://user:pass@host/",
        ] {
            assert!(Origin::parse(text).is_none(), "{text}");
        }
        let origin = Origin::gmail();
        assert!(origin.concerns(&Url::parse("https://accounts.google.com/login").unwrap()));
        assert_eq!(origin.feed(AccountNumber(2)).path(), "/mail/u/2/feed/atom");
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn each_mail_origin_chooses_its_own_logo_service() {
        for (origin, service) in [
            (Origin::gmail(), "https://t3.gstatic.com"),
            (
                Origin::parse("http://localhost:42").unwrap(),
                "http://localhost:42",
            ),
        ] {
            let url = origin.sender_logo_url("example.test");
            assert_eq!(url.origin().ascii_serialization(), service);
            assert_eq!(url.path(), "/faviconV2");
            assert_eq!(
                url.query_pairs().collect::<Vec<_>>(),
                [
                    ("client".into(), "SOCIAL".into()),
                    ("type".into(), "FAVICON".into()),
                    ("fallback_opts".into(), "TYPE,SIZE,URL".into()),
                    ("url".into(), "http://example.test".into()),
                    ("size".into(), "64".into()),
                ]
            );
        }
    }
}
