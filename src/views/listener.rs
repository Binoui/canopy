//! The listener path, for web views whose engine has AndroidX's navigation listener.
//!
//! The listener reports each main-frame navigation as one object from start to completion,
//! and the host names each object, and each document (`Page`) a navigation commits into,
//! with an id of its own. So a document is attributed by the navigation that committed it,
//! not by its address: the driver issued it, the page began it, or neither. Measured on
//! WebView 158 (`.cache/android-build/navlistener-logs/phone-*.log`):
//! - Completion reports whether the navigation committed and whether it committed the
//!   engine's error page. A replaced navigation completes without a commit.
//! - Completion comes before `onPageStarted`, `doUpdateVisitedHistory` and the title.
//! - A same-document navigation keeps the `Page` of its document.
//!
//! The completion carries the back-forward list the host read when it fired, so a traversal
//! lands on the page bound to its exact entry.

use std::collections::BTreeMap;

use url::Url;

use crate::{address::web_url, browser::Navigation};

use super::{
    view::{Attempt, FailureNote, Kind, Path, Screen, Step, View},
    EngineHistory, Error, NavigationEnd, NavigationFlags, Update, ViewKey, Views,
};

/// One view's navigations on the listener path.
#[derive(Default)]
pub(super) struct Listener {
    /// Loads and traversals the driver issued whose navigation has not started, oldest first.
    issued: Vec<Attempt>,
    /// Navigations that started and have not completed, by the host's id.
    flights: BTreeMap<u64, Initiator>,
    /// The `Page` of the document on screen.
    page: Option<u64>,
}

/// Who began a navigation.
enum Initiator {
    /// The driver issued it.
    Driver(Attempt),
    /// The page, through a link, a script or a form.
    Page,
    /// The app, with no issue that explains it.
    Unknown,
    /// Abandoned by `ViewAct::Stop`; drop its completion cleanly.
    Stopped,
}

impl Listener {
    /// Takes over the issues the host has not run yet, oldest first.
    pub fn new(issued: Vec<Attempt>) -> Self {
        Self {
            issued,
            ..Self::default()
        }
    }

    pub fn holds_a_navigation(&self) -> bool {
        !self.issued.is_empty()
            || self
                .flights
                .values()
                .any(|initiator| !matches!(initiator, Initiator::Stopped))
    }

    fn issued_attempts(&self) -> impl Iterator<Item = &Attempt> {
        self.issued.iter().chain(
            self.flights
                .values()
                .filter_map(|initiator| match initiator {
                    Initiator::Driver(attempt) => Some(attempt),
                    Initiator::Page | Initiator::Unknown | Initiator::Stopped => None,
                }),
        )
    }

    pub fn issued_pending(&self) -> bool {
        self.issued_attempts().next().is_some()
    }

    pub fn loading(&self) -> Option<&Url> {
        self.issued_attempts()
            .max_by_key(|attempt| attempt.id)
            .map(Attempt::address)
    }

    pub fn newest_issued(&mut self) -> Option<&mut Attempt> {
        self.issued.last_mut()
    }

    /// The engine replaces an older navigation by itself and reports it uncommitted.
    pub fn begin(&mut self, attempt: Attempt) {
        self.issued.push(attempt);
    }

    pub fn acknowledged(&mut self, id: u64, accepted: bool, navigation: &mut Navigation) {
        let Some(at) = self.issued.iter().position(|attempt| attempt.id == id) else {
            return;
        };
        if accepted {
            self.issued[at].acked = true;
        } else if let Some(ticket) = self.issued.remove(at).ticket() {
            navigation.failed(ticket);
        }
    }

    /// `onNavigationStarted`. A navigation the app began is the oldest issue the host ran that
    /// has not started, of its kind, preferring one issued for its address. The host's calls
    /// start their navigations in the order it made them, so the issues it ran before that
    /// one will not start any more.
    fn started(&mut self, navigation: u64, url: &Url, flags: NavigationFlags) {
        let initiator = if flags.initiated_by_page {
            Initiator::Page
        } else {
            let fits = |attempt: &Attempt| {
                attempt.acked && matches!(attempt.kind, Kind::Traverse { .. }) == flags.history
            };
            let at = self
                .issued
                .iter()
                .position(|attempt| fits(attempt) && attempt.address() == url)
                .or_else(|| self.issued.iter().position(fits));
            match at {
                Some(at) => {
                    let attempt = self.issued.remove(at);
                    let mut position = 0;
                    self.issued.retain(|older| {
                        position += 1;
                        position > at || !older.acked
                    });
                    Initiator::Driver(attempt)
                }
                None => Initiator::Unknown,
            }
        };
        self.flights.insert(navigation, initiator);
    }

    fn redirected(&mut self, navigation: u64, url: Url) {
        if let Some(Initiator::Driver(attempt)) = self.flights.get_mut(&navigation) {
            attempt.redirected(url);
        }
    }

    pub fn stop(
        &mut self,
        navigation: &mut Navigation,
        failure: &mut Option<FailureNote>,
        screen: &Screen,
    ) {
        let keep_failure = matches!(screen, Screen::Error { .. } | Screen::Unreached { .. });
        for attempt in self.issued.drain(..) {
            if let Some(ticket) = attempt.ticket() {
                navigation.failed(ticket);
            }
            if !keep_failure
                && failure
                    .as_ref()
                    .is_some_and(|note| attempt.hop(&note.url).is_some())
            {
                *failure = None;
            }
        }
        for initiator in self.flights.values_mut() {
            let previous = std::mem::replace(initiator, Initiator::Stopped);
            if let Initiator::Driver(attempt) = previous {
                if let Some(ticket) = attempt.ticket() {
                    navigation.failed(ticket);
                }
                if !keep_failure
                    && failure
                        .as_ref()
                        .is_some_and(|note| attempt.hop(&note.url).is_some())
                {
                    *failure = None;
                }
            }
        }
    }
}

impl View {
    /// The host reports this view's navigations through the listener from now on. It says so
    /// before it runs the view's first issue, so the issues waiting for it move over.
    pub fn listen(&mut self) {
        let Path::Classic(classic) = &mut self.path else {
            return;
        };
        let unanswered = classic.rival.is_none()
            && classic.late.is_empty()
            && classic
                .superseded
                .iter()
                .chain(&classic.attempt)
                .all(|attempt| attempt.is_issued() && !attempt.acked);
        if self.generation > 0 || !unanswered {
            return;
        }
        let issued = std::mem::take(&mut classic.superseded)
            .into_iter()
            .chain(classic.attempt.take())
            .collect();
        self.path = Path::Listener(Listener::new(issued));
    }

    /// Follows the list read when a navigation completed. `None` when the list moved on
    /// before the host read it, so the navigation's entry is unknown.
    fn follow(
        &mut self,
        url: &Url,
        flags: NavigationFlags,
        history: Option<&EngineHistory>,
    ) -> Option<(Step, usize)> {
        let history = history.filter(|history| history.current() == url)?;
        let step = if flags.history || flags.reload {
            self.slots.follow(history)
        } else {
            self.slots.follow_new(history)
        };
        Some((step, history.index()))
    }
}

impl Views {
    pub(super) fn navigation_started(
        &mut self,
        key: ViewKey,
        navigation: u64,
        url: &Url,
        flags: NavigationFlags,
    ) {
        let Some(view) = self.views.get_mut(&key) else {
            return;
        };
        if flags.initiated_by_page {
            view.path_continuation = None;
        }
        if !flags.same_document {
            view.pending_capture = None;
            view.finished_url = None;
        }
        if let Path::Listener(listener) = &mut view.path {
            listener.started(navigation, url, flags);
        }
    }

    pub(super) fn navigation_redirected(&mut self, key: ViewKey, navigation: u64, url: Url) {
        if let Some(Path::Listener(listener)) = self.views.get_mut(&key).map(|view| &mut view.path)
        {
            listener.redirected(navigation, url);
        }
    }

    /// `onNavigationCompleted`. A committed navigation the driver issued commits its own
    /// request. Otherwise a traversal or a reload returns to the page bound to its entry, and
    /// a navigation the page began makes a child of the page, unless an issued load is still
    /// pending. An error page and an uncommitted navigation write nothing.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn navigation_completed(
        &mut self,
        key: ViewKey,
        at_ms: u64,
        navigation: u64,
        url: Url,
        flags: NavigationFlags,
        end: NavigationEnd,
        history: Option<EngineHistory>,
        update: &mut Update,
    ) -> Result<(), Error> {
        let forest = self.forest()?;
        let Some(view) = self.views.get_mut(&key) else {
            return Ok(());
        };
        let initiator = {
            let Path::Listener(listener) = &mut view.path else {
                return Ok(());
            };
            let Some(initiator) = listener.flights.remove(&navigation) else {
                return Ok(());
            };
            initiator
        };
        if matches!(initiator, Initiator::Stopped) {
            return Ok(());
        }
        let (page, error_page) = match end {
            NavigationEnd::Committed { page } => (page, false),
            NavigationEnd::ErrorPage { page, reason } => {
                view.path_continuation = None;
                if let Some(reason) = reason {
                    view.note_failure(url.clone(), reason);
                }
                (page, true)
            }
            NavigationEnd::NotCommitted => {
                if let Initiator::Driver(attempt) = &initiator {
                    if view
                        .path_continuation
                        .as_ref()
                        .is_some_and(|c| c.issue == attempt.id)
                    {
                        view.path_continuation = None;
                    }
                }
                let leaves_page = !flags.same_document
                    && view
                        .failure
                        .as_ref()
                        .is_some_and(|note| note.url == url && note.reason.leaves_page());
                if leaves_page {
                    view.scroll_after_load = None;
                    let retry = match initiator {
                        Initiator::Driver(attempt) => Some(attempt),
                        Initiator::Page | Initiator::Unknown | Initiator::Stopped => None,
                    };
                    view.screen = Screen::Unreached { url, retry };
                } else if let Initiator::Driver(attempt) = initiator {
                    if let Some(ticket) = attempt.ticket() {
                        view.navigation.failed(ticket);
                    }
                }
                return Ok(());
            }
        };

        if flags.same_document {
            let listener_page = match &view.path {
                Path::Listener(listener) => listener.page,
                Path::Classic(_) => return Ok(()),
            };
            let in_document = page.is_none_or(|page| listener_page == Some(page));
            let Some((step, index)) = view.follow(&url, flags, history.as_ref()) else {
                return Ok(());
            };
            if error_page
                || !in_document
                || !matches!(view.screen, Screen::Page)
                || view.navigation.current.is_none()
                || web_url(url.as_str()).is_err()
            {
                return Ok(());
            }
            let ended = match initiator {
                Initiator::Driver(attempt) if attempt.lands_at(index) => Some(attempt),
                _ => None,
            };
            return self.in_page(key, at_ms, url, step, ended, &forest, update);
        }

        if let Path::Listener(listener) = &mut view.path {
            listener.page = page;
        }
        view.generation += 1;
        view.press_at_ms = None;
        view.added_in_page_at_ms = None;
        view.pending_capture = None;
        let finished = view.finished_url.take().as_ref() == Some(&url);
        let form_post = std::mem::take(&mut view.form_post);
        let index = match view.follow(&url, flags, history.as_ref()) {
            Some((_, index)) => Some(index),
            None => {
                view.slots.clear();
                None
            }
        };
        if error_page {
            view.scroll_after_load = None;
            let retry = match initiator {
                Initiator::Driver(attempt) => Some(attempt),
                Initiator::Page | Initiator::Unknown | Initiator::Stopped => None,
            };
            view.screen = Screen::Error { url, retry };
            return Ok(());
        }
        if web_url(url.as_str()).is_err() {
            view.screen = Screen::Foreign;
            return Ok(());
        }
        let request = match initiator {
            Initiator::Driver(Attempt {
                kind: Kind::Load(ticket),
                forget_earlier,
                ..
            }) => Some((ticket, forget_earlier)),
            Initiator::Driver(Attempt {
                kind:
                    Kind::Traverse {
                        index: to,
                        ticket: Some(ticket),
                    },
                forget_earlier,
                ..
            }) if index == Some(to) => Some((ticket, forget_earlier)),
            // The newer load replaces this document, which keeps its store request.
            _ if view.issued_pending() => None,
            _ if flags.history || flags.reload => match view.bound_page(&forest) {
                Some(visit) => {
                    self.browser.restore(&mut view.navigation, visit)?;
                    view.navigation
                        .pending_ticket()
                        .map(|ticket| (ticket, false))
                }
                None => None,
            },
            Initiator::Page => {
                let ticket = view.navigation.native_request(url.clone());
                if form_post {
                    view.navigation.started(ticket);
                    view.navigation.mark_form_post(ticket);
                }
                Some((ticket, false))
            }
            Initiator::Driver(_) | Initiator::Unknown | Initiator::Stopped => None,
        };
        let committed = match request {
            Some((ticket, forget_earlier)) => {
                self.commit(key, ticket, url, forget_earlier, finished, None, update)?
            }
            None => false,
        };
        let view = self.views.get_mut(&key).expect("a live view");
        view.screen = if committed {
            Screen::Page
        } else {
            Screen::Foreign
        };
        if committed && finished {
            self.maybe_auto_capture(key, update);
        }
        Ok(())
    }
}
