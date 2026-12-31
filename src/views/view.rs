use url::Url;

use crate::{
    address::{same_resource, web_url},
    browser::{
        policy::{self, BackEntry},
        Document, LoadTicket, Navigation, PendingTarget, VisitId,
    },
    forest::ForestProjection,
};

use super::{
    listener::Listener, memory::PendingCapture, pane::Home, Arrival, DocumentKey, EngineHistory,
    Failure, FailureReason, ViewKey,
};

#[derive(Default)]
pub(super) struct View {
    pub navigation: Navigation,
    pub tab_arrival: Option<(LoadTicket, Arrival)>,
    pub site_pin: Option<PendingSitePin>,
    /// Where the tree this view starts belongs.
    pub home: Option<Home>,
    pub path: Path,
    pub screen: Screen,
    /// Counts the documents the engine started in this view.
    pub generation: u64,
    pub slots: Slots,
    /// A tap or Enter in the document on screen, which its first history change spends.
    pub press_at_ms: Option<u64>,
    /// The press that added the current same-document slot.
    pub added_in_page_at_ms: Option<u64>,
    pub form_post: bool,
    pub scroll_after_load: Option<(VisitId, i64)>,
    pub pending_capture: Option<PendingCapture>,
    pub auto_captured: Option<(DocumentKey, Url)>,
    pub finished_url: Option<Url>,
    pub failure: Option<FailureNote>,
    pub path_continuation: Option<PathContinuation>,
    pub desktop: bool,
    pub shown_at: u64,
}

pub(super) struct PendingSitePin {
    pub ticket: LoadTicket,
    pub token: u64,
    pub site: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PathContinuation {
    pub ticket: LoadTicket,
    pub issue: u64,
    pub second: Url,
}

pub(super) struct FailureNote {
    pub url: Url,
    pub reason: FailureReason,
}

/// How the engine reports this view's navigations.
pub(super) enum Path {
    /// The classic WebView callbacks, which name no navigation.
    Classic(Box<Classic>),
    /// AndroidX's navigation listener, which reports each navigation as one object.
    Listener(Listener),
}

impl Default for Path {
    fn default() -> Self {
        Self::Classic(Box::default())
    }
}

#[derive(Default)]
pub(super) struct Classic {
    /// The newest navigation that has not started.
    pub attempt: Option<Attempt>,
    /// A navigation the page began while an accepted traversal was in flight. The engine runs
    /// one of the two, or both when the traversal stays inside the document.
    pub rival: Option<Attempt>,
    /// Older navigations replaced since the engine last answered one. A redirect can still
    /// come for them, and a document they could have started writes nothing.
    pub superseded: Vec<Attempt>,
    /// Navigations replaced before the engine last answered one, kept until it answers the
    /// next. A start that no live attempt reached can still be theirs, and writes nothing.
    pub late: Vec<Attempt>,
}

impl View {
    pub fn is_native(&self) -> bool {
        self.navigation
            .current
            .as_ref()
            .is_some_and(|doc| super::tab_kind(&doc.stored_url) != super::TabKind::Web)
    }

    pub fn holds_a_page(&self) -> bool {
        self.navigation.current.is_some()
            || matches!(self.screen, Screen::Committing(_))
            || match &self.path {
                Path::Classic(classic) => classic.attempt.is_some(),
                Path::Listener(listener) => listener.holds_a_navigation(),
            }
    }

    pub fn page(&self) -> Option<VisitId> {
        self.navigation
            .current
            .as_ref()
            .map(|document| document.visit)
    }

    pub fn warm_document(&self) -> Option<&Document> {
        self.navigation
            .current
            .as_ref()
            .filter(|_| !self.issued_pending() && matches!(self.screen, Screen::Page))
    }

    pub fn pending_restore(&self) -> Option<VisitId> {
        match self.navigation.pending_target()? {
            PendingTarget::Visit(page) => Some(page),
            PendingTarget::NewTree(_) => None,
        }
    }

    pub fn document(&self, key: ViewKey) -> Option<DocumentKey> {
        match self.screen {
            Screen::Page if !self.is_native() => Some(DocumentKey {
                view: key,
                page: self.page()?,
                generation: self.generation,
            }),
            _ => None,
        }
    }

    /// The page bound to the entry the engine shows, when it is in the same open tree as the
    /// recorded page. A traversal or a reload returns to it.
    pub fn bound_page(&self, forest: &ForestProjection) -> Option<VisitId> {
        let document = self.navigation.current.as_ref()?;
        self.slots
            .current()
            .filter(|&visit| policy::same_open_tree(forest, document.visit, visit))
    }

    pub fn issued_pending(&self) -> bool {
        match &self.path {
            Path::Classic(classic) => classic.attempt.as_ref().is_some_and(Attempt::is_issued),
            Path::Listener(listener) => listener.issued_pending(),
        }
    }

    /// The address of the load or traversal the driver issued that the bar shows as loading.
    pub fn loading(&self) -> Option<&Url> {
        match &self.path {
            Path::Classic(classic) => classic
                .attempt
                .as_ref()
                .filter(|attempt| attempt.is_issued() && !attempt.doubtful)
                .map(Attempt::address),
            Path::Listener(listener) => listener.loading(),
        }
    }

    /// The load or traversal the driver issued last, while it is unanswered.
    pub fn newest_issued(&mut self) -> Option<&mut Attempt> {
        match &mut self.path {
            Path::Classic(classic) => classic.attempt.as_mut(),
            Path::Listener(listener) => listener.newest_issued(),
        }
    }

    pub fn begin(&mut self, attempt: Attempt) {
        if self
            .path_continuation
            .as_ref()
            .is_some_and(|c| c.issue != attempt.id)
        {
            self.path_continuation = None;
        }
        match &mut self.path {
            Path::Classic(classic) => classic.begin(attempt, &mut self.navigation),
            Path::Listener(listener) => listener.begin(attempt),
        }
    }

    /// The host answered the issue `id`, before running it when `accepted`.
    pub fn acknowledged(&mut self, id: u64, accepted: bool) {
        if !accepted
            && self
                .path_continuation
                .as_ref()
                .is_some_and(|c| c.issue == id)
        {
            self.path_continuation = None;
        }
        match &mut self.path {
            Path::Classic(classic) => classic.acknowledged(id, accepted, &mut self.navigation),
            Path::Listener(listener) => listener.acknowledged(id, accepted, &mut self.navigation),
        }
    }

    /// `onPageStarted`: the engine commits a new document at `url`.
    pub fn started(&mut self, url: Url) {
        let Path::Classic(classic) = &mut self.path else {
            return;
        };
        let form_post = std::mem::take(&mut self.form_post);
        if web_url(url.as_str()).is_err()
            || matches!(&self.screen, Screen::Committing(committing) if committing.url == url)
        {
            return;
        }
        if matches!(&self.screen, Screen::Unreached { url: unreached, .. } if *unreached == url) {
            let Screen::Unreached { retry, .. } = std::mem::take(&mut self.screen) else {
                unreachable!("matched above");
            };
            self.press_at_ms = None;
            self.added_in_page_at_ms = None;
            self.pending_capture = None;
            self.finished_url = None;
            self.generation += 1;
            self.screen = Screen::Committing(Committing {
                url,
                owner: retry.map_or(Owner::Nobody, Owner::Attempt),
                failed: true,
                finished: false,
                title: None,
            });
            return;
        }
        let owner = classic.owner_of_start(&url, form_post, &mut self.screen);
        classic.answered();
        if let Some(cont) = &self.path_continuation {
            if !matches!(&owner, Owner::Attempt(attempt) if attempt.id == cont.issue) {
                self.path_continuation = None;
            }
        }
        self.press_at_ms = None;
        self.added_in_page_at_ms = None;
        self.pending_capture = None;
        self.finished_url = None;
        self.generation += 1;
        self.screen = Screen::Committing(Committing {
            url,
            owner,
            failed: false,
            finished: false,
            title: None,
        });
    }

    pub fn note_failure(&mut self, url: Url, reason: FailureReason) {
        let keep_certificate = self.failure.as_ref().is_some_and(|existing| {
            existing.url == url
                && matches!(existing.reason, FailureReason::Certificate(_))
                && !matches!(reason, FailureReason::Certificate(_))
        });
        if !keep_certificate {
            self.failure = Some(FailureNote { url, reason });
        }
    }

    pub fn failure_for(&self, url: &Url) -> Failure {
        let reason = self
            .failure
            .as_ref()
            .filter(|note| note.url == *url)
            .map_or(FailureReason::Unknown, |note| note.reason.clone());
        Failure {
            url: url.clone(),
            reason,
        }
    }

    /// `onReceivedError` for the main frame, or a certificate the host refused. The error
    /// page belongs to the attempt that failed, and its store request stays for a retry.
    pub fn failed(&mut self, url: Url, reason: FailureReason) {
        self.path_continuation = None;
        self.note_failure(url.clone(), reason.clone());
        let Path::Classic(classic) = &mut self.path else {
            return;
        };
        match &mut self.screen {
            Screen::Committing(committing) if committing.url == url => committing.failed = true,
            _ => {
                let Some(owner) = classic.claim(&url) else {
                    return;
                };
                classic.answered();
                if reason.leaves_page() {
                    let retry = match owner {
                        Owner::Attempt(attempt) => Some(attempt),
                        Owner::Unannounced { .. } | Owner::Nobody | Owner::Contested(_) => None,
                    };
                    self.screen = Screen::Unreached { url, retry };
                } else {
                    self.screen = Screen::Committing(Committing {
                        url,
                        owner,
                        failed: true,
                        finished: false,
                        title: None,
                    });
                }
            }
        }
        self.scroll_after_load = None;
        self.pending_capture = None;
        self.finished_url = None;
    }

    pub fn stop(&mut self) {
        self.path_continuation = None;
        self.pending_capture = None;
        self.finished_url = None;
        match &mut self.path {
            Path::Classic(classic) => {
                let mut abandoned = Vec::new();
                if let Some(attempt) = classic.attempt.take() {
                    abandoned.push(attempt);
                }
                if let Some(rival) = classic.rival.take() {
                    abandoned.push(rival);
                }
                abandoned.append(&mut classic.superseded);
                for attempt in abandoned {
                    if let Some(ticket) = attempt.ticket() {
                        self.navigation.failed(ticket);
                    }
                    if self
                        .failure
                        .as_ref()
                        .is_some_and(|note| attempt.hop(&note.url).is_some())
                        && !matches!(self.screen, Screen::Error { .. } | Screen::Unreached { .. })
                    {
                        self.failure = None;
                    }
                    classic.late.push(attempt);
                }
            }
            Path::Listener(listener) => {
                listener.stop(&mut self.navigation, &mut self.failure, &self.screen);
            }
        }
        self.scroll_after_load = None;
    }
}

impl Classic {
    /// A newer navigation replaces the one that had not started. A newer one with no store
    /// request of its own cancels the older one's.
    fn begin(&mut self, attempt: Attempt, navigation: &mut Navigation) {
        let requests = attempt.ticket().is_some();
        if let Some(old) = self.attempt.replace(attempt) {
            if let Some(ticket) = old.ticket().filter(|_| !requests) {
                navigation.failed(ticket);
            }
            if old.doubtful {
                self.late.push(old);
            } else {
                self.superseded.push(old);
            }
        }
        self.superseded.extend(self.rival.take());
    }

    /// `shouldOverrideUrlLoading` for a navigation the page began.
    pub fn announced(&mut self, attempt: Attempt, navigation: &mut Navigation) {
        match &self.attempt {
            // The issued load reaches the engine after it and replaces it.
            Some(issued) if issued.is_issued() && !issued.acked => self.superseded.push(attempt),
            Some(Attempt {
                kind: Kind::Traverse { .. },
                doubtful: false,
                ..
            }) => self.superseded.extend(self.rival.replace(attempt)),
            _ => self.begin(attempt, navigation),
        }
    }

    fn acknowledged(&mut self, id: u64, accepted: bool, navigation: &mut Navigation) {
        if self
            .attempt
            .as_ref()
            .is_some_and(|attempt| attempt.id == id)
        {
            if accepted {
                self.attempt.as_mut().expect("matched").acked = true;
            } else if let Some(ticket) = self.attempt.take().and_then(|attempt| attempt.ticket()) {
                navigation.failed(ticket);
            }
        } else if let Some(at) = self.superseded.iter().position(|attempt| attempt.id == id) {
            if accepted {
                self.superseded[at].acked = true;
            } else {
                self.superseded.remove(at);
            }
        }
    }

    /// A redirect of a navigation the engine knows. With more than one candidate the hop
    /// is unsure, and a document started there belongs to no attempt.
    pub fn redirected(&mut self, url: Url) {
        let owners: Vec<&mut Attempt> = self
            .attempt
            .iter_mut()
            .chain(&mut self.rival)
            .chain(&mut self.superseded)
            .filter(|attempt| attempt.acked)
            .collect();
        let sure = owners.len() == 1;
        for owner in owners {
            owner.lineage.push(Hop {
                url: url.clone(),
                sure,
            });
        }
    }

    fn owner_of_start(&mut self, url: &Url, form_post: bool, screen: &mut Screen) -> Owner {
        if self
            .attempt
            .as_ref()
            .is_some_and(|attempt| attempt.is_issued() && !attempt.acked)
        {
            // The issued load replaces whatever the engine was doing before it.
            return Owner::Nobody;
        }
        if let Some(owner) = self.claim(url) {
            return owner;
        }
        if self.attempt.is_none() {
            if let Screen::Error { url: failed, retry } = screen {
                if let Some(attempt) = retry.take_if(|_| failed == url) {
                    return Owner::Attempt(attempt);
                }
            }
        }
        let late = self
            .superseded
            .iter()
            .chain(&self.late)
            .any(|attempt| attempt.hop(url).is_some());
        if late {
            Owner::Nobody
        } else {
            Owner::Unannounced { form_post }
        }
    }

    /// The owner of a document at `url`, or `None` when no live attempt reached it. When a
    /// navigation replaced since the engine last answered one could have reached it too, or
    /// a hop there is unsure, it is nobody's, and the newest attempt may be the one that
    /// started it.
    fn claim(&mut self, url: &Url) -> Option<Owner> {
        let newest = self
            .attempt
            .as_ref()
            .filter(|attempt| attempt.acked)
            .and_then(|attempt| attempt.hop(url));
        let rival = self.rival.as_ref().and_then(|attempt| attempt.hop(url));
        if newest.is_none() && rival.is_none() {
            return None;
        }
        let replaced = self
            .superseded
            .iter()
            .any(|attempt| attempt.hop(url).is_some());
        Some(match (newest, rival) {
            (Some(true), None) if !replaced => {
                self.superseded.extend(self.rival.take());
                Owner::Attempt(self.attempt.take().expect("it reached the address"))
            }
            (None, Some(true)) if !replaced => {
                self.superseded.extend(self.attempt.take());
                Owner::Attempt(self.rival.take().expect("it reached the address"))
            }
            (Some(true), Some(true)) if !replaced => {
                self.superseded.extend(self.rival.take());
                Owner::Contested(self.attempt.take().expect("it reached the address"))
            }
            _ => {
                if let Some(attempt) = self.attempt.as_mut().filter(|_| newest.is_some()) {
                    attempt.doubtful = true;
                }
                if rival.is_some() {
                    self.superseded.extend(self.rival.take());
                }
                Owner::Nobody
            }
        })
    }

    /// The engine started or failed a navigation, so those replaced before it can no longer
    /// be redirected.
    fn answered(&mut self) {
        self.late = std::mem::take(&mut self.superseded);
    }
}

/// One navigation of a view: a load or traversal the driver issued, or one the page began.
pub(super) struct Attempt {
    /// Assigned by the driver. An issued attempt's id is its issue id.
    pub id: u64,
    pub kind: Kind,
    /// Its address, then each redirect reported for it.
    pub lineage: Vec<Hop>,
    /// Whether the engine knows it: the host answered its issue, or the page began it.
    pub acked: bool,
    /// It reached the address of a document that another navigation could have started, so
    /// it may be done. It no longer shows as loading, and once replaced it counts as late.
    pub doubtful: bool,
    pub forget_earlier: bool,
}

pub(super) struct Hop {
    url: Url,
    /// No other attempt could have been redirected here.
    sure: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    /// A load the driver issued for the store's request `ticket`.
    Load(LoadTicket),
    /// A traversal the driver issued to the entry at `index`. `ticket` is the store's request
    /// to return to another page; an earlier address of the same page has none.
    Traverse {
        index: usize,
        ticket: Option<LoadTicket>,
    },
    /// The page began it. Its store request is made when its document commits.
    Page,
}

impl Attempt {
    pub fn issued(id: u64, kind: Kind, url: Url) -> Self {
        Self::new(id, kind, url, false)
    }

    pub fn page(id: u64, url: Url) -> Self {
        Self::new(id, Kind::Page, url, true)
    }

    fn new(id: u64, kind: Kind, url: Url, acked: bool) -> Self {
        Self {
            id,
            kind,
            lineage: vec![Hop { url, sure: true }],
            acked,
            doubtful: false,
            forget_earlier: false,
        }
    }

    pub fn is_issued(&self) -> bool {
        !matches!(self.kind, Kind::Page)
    }

    /// Whether a history notice at `index` can be this attempt's: a traversal lands only at
    /// the entry it was issued for.
    pub fn lands_at(&self, index: usize) -> bool {
        match self.kind {
            Kind::Traverse { index: to, .. } => to == index,
            Kind::Load(_) | Kind::Page => true,
        }
    }

    pub fn ticket(&self) -> Option<LoadTicket> {
        match self.kind {
            Kind::Load(ticket) => Some(ticket),
            Kind::Traverse { ticket, .. } => ticket,
            Kind::Page => None,
        }
    }

    /// Whether a history notice at `url` and `index` with no start before it completes this
    /// attempt inside the document on screen, whose address is `page_url`. A load stays in
    /// the document only when it goes to a fragment of it. Any other load starts a new one.
    pub fn ends_in_page(&self, url: &Url, index: usize, page_url: &Url) -> bool {
        let reached = self.acked && self.hop(url) == Some(true);
        match self.kind {
            Kind::Traverse { index: to, .. } => reached && to == index,
            Kind::Load(_) | Kind::Page => {
                reached && url.fragment().is_some() && same_resource(url, page_url)
            }
        }
    }

    /// Whether this attempt reached `url`: `Some(true)` when no other attempt could have.
    pub fn hop(&self, url: &Url) -> Option<bool> {
        let mut hops = self.lineage.iter().filter(|hop| hop.url == *url).peekable();
        hops.peek()?;
        Some(hops.all(|hop| hop.sure))
    }

    pub fn address(&self) -> &Url {
        &self.lineage.last().expect("an attempt has an address").url
    }

    /// A redirect of this attempt, which the engine named.
    pub fn redirected(&mut self, url: Url) {
        self.lineage.push(Hop { url, sure: true });
    }
}

/// What the engine shows in the view.
#[derive(Default)]
pub(super) enum Screen {
    /// The view's committed page, or nothing before its first commit.
    #[default]
    Page,
    /// A new document started; its history notice decides what it is.
    Committing(Committing),
    /// The engine's error page for `url`, committed. `retry` is the attempt that failed.
    Error { url: Url, retry: Option<Attempt> },
    /// A refused navigation that never left the page underneath.
    Unreached { url: Url, retry: Option<Attempt> },
    /// A committed document no attempt owns. Nothing is recorded for it.
    Foreign,
}

impl Screen {
    /// The address whose error page the engine shows or is about to show, or refused.
    pub fn failed(&self) -> Option<&Url> {
        match self {
            Self::Committing(Committing {
                url, failed: true, ..
            })
            | Self::Error { url, .. }
            | Self::Unreached { url, .. } => Some(url),
            _ => None,
        }
    }
}

pub(super) struct Committing {
    /// The exact address the document started at.
    pub url: Url,
    pub owner: Owner,
    /// The engine reported an error for it: it is the engine's error page.
    pub failed: bool,
    pub finished: bool,
    /// The newest title reported for it, saved when it commits.
    pub title: Option<String>,
}

pub(super) enum Owner {
    Attempt(Attempt),
    /// No attempt announced it: a reload, a traversal or a form post of the page.
    Unannounced {
        form_post: bool,
    },
    /// A replaced attempt's late start, or one that more than one attempt could own.
    Nobody,
    /// An accepted traversal, when a navigation the page began reached this address too. The
    /// history notice decides.
    Contested(Attempt),
}

impl Owner {
    pub fn lands_at(&self, index: usize) -> bool {
        match self {
            Self::Attempt(attempt) => attempt.lands_at(index),
            Self::Unannounced { .. } | Self::Nobody | Self::Contested(_) => true,
        }
    }
}

#[derive(Default)]
pub(super) struct Slots {
    entries: Vec<Slot>,
    index: Option<usize>,
}

struct Slot {
    url: Url,
    visit: Option<VisitId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Step {
    Added,
    ReplacedCurrent,
    Replaced,
    Moved,
    Same,
}

impl Slots {
    pub fn follow(&mut self, history: &EngineHistory) -> Step {
        self.follow_list(history, false)
    }

    /// Follows the list after a navigation that is no traversal. Moving forward, it added its
    /// entry, even when the list equals the one a forward traversal would give.
    pub fn follow_new(&mut self, history: &EngineHistory) -> Step {
        self.follow_list(history, true)
    }

    fn follow_list(&mut self, history: &EngineHistory, new_entry: bool) -> Step {
        let entries = history.entries();
        let mut kept = self
            .entries
            .iter()
            .zip(entries)
            .take_while(|(slot, url)| slot.url == **url)
            .count();
        // A list only gets shorter when a navigation drops the entries after the current one
        // and adds its own at the end, whatever its address.
        if entries.len() < self.entries.len() {
            kept = kept.min(entries.len() - 1);
        }
        let index = history.index();
        if new_entry && self.index.is_some_and(|old| index > old) {
            kept = kept.min(index);
        }
        // `replaceState` and `location.replace` change the current entry alone.
        let replaced_alone = self.index == Some(index)
            && kept == index
            && self.entries.len() == entries.len()
            && self.entries[index + 1..]
                .iter()
                .zip(&entries[index + 1..])
                .all(|(slot, url)| slot.url == *url);
        let step = match self.index {
            Some(old) if index < kept && index == old => Step::Same,
            Some(_) if index < kept => Step::Moved,
            Some(old) if index > old => Step::Added,
            Some(_) if replaced_alone => Step::ReplacedCurrent,
            Some(_) => Step::Replaced,
            None => Step::Added,
        };
        if replaced_alone {
            self.entries[index] = Slot {
                url: entries[index].clone(),
                visit: None,
            };
        } else {
            self.entries.truncate(kept);
            self.entries.extend(entries[kept..].iter().map(|url| Slot {
                url: url.clone(),
                visit: None,
            }));
        }
        self.index = Some(index);
        step
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn bind(&mut self, visit: VisitId) {
        if let Some(slot) = self.index.and_then(|index| self.entries.get_mut(index)) {
            slot.visit = Some(visit);
        }
    }

    pub fn current(&self) -> Option<VisitId> {
        self.index
            .and_then(|index| self.entries.get(index))
            .and_then(|slot| slot.visit)
    }

    pub fn earlier(&self) -> Vec<BackEntry> {
        let index = self.index.unwrap_or(0);
        self.entries[..index]
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(at, slot)| {
                slot.visit.map(|visit| BackEntry {
                    steps: index - at,
                    visit,
                    changes_uri: self.changes_uri(slot),
                })
            })
            .collect()
    }

    pub fn earlier_entry_of(&self, visit: VisitId) -> Option<BackEntry> {
        let index = self.index.unwrap_or(0);
        let at = self.entries[..index]
            .iter()
            .rposition(|slot| slot.visit == Some(visit))?;
        Some(BackEntry {
            steps: index - at,
            visit,
            changes_uri: self.changes_uri(&self.entries[at]),
        })
    }

    fn changes_uri(&self, slot: &Slot) -> bool {
        self.index
            .and_then(|index| self.entries.get(index))
            .is_none_or(|current| current.url != slot.url)
    }

    pub fn forget_earlier(&mut self) {
        let index = self.index.unwrap_or(0);
        for slot in &mut self.entries[..index] {
            slot.visit = None;
        }
    }

    pub fn unbind(&mut self, mut drop: impl FnMut(VisitId) -> bool) {
        for slot in &mut self.entries {
            if slot.visit.is_some_and(&mut drop) {
                slot.visit = None;
            }
        }
    }

    pub fn index(&self) -> Option<usize> {
        self.index
    }

    pub fn later_entry_of(&self, visit: VisitId) -> Option<usize> {
        let index = self.index?;
        let offset = self.entries[index + 1..]
            .iter()
            .position(|slot| slot.visit == Some(visit))?;
        Some(index + 1 + offset)
    }

    pub fn history(&self) -> Option<EngineHistory> {
        let index = self.index?;
        EngineHistory::new(
            self.entries.iter().map(|slot| slot.url.clone()).collect(),
            index,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(path: &str) -> Url {
        Url::parse(&format!("https://example.org/{path}")).unwrap()
    }

    fn list(paths: &[&str], index: usize) -> EngineHistory {
        EngineHistory::new(paths.iter().map(|path| url(path)).collect(), index).unwrap()
    }

    fn visit() -> VisitId {
        ulid::Ulid::new().to_string().parse().unwrap()
    }

    #[test]
    fn steps_tell_a_new_entry_from_a_replacement_and_a_traversal() {
        let mut slots = Slots::default();
        assert_eq!(slots.follow(&list(&["a"], 0)), Step::Added);
        assert_eq!(slots.follow(&list(&["a"], 0)), Step::Same);
        assert_eq!(slots.follow(&list(&["a", "b"], 1)), Step::Added);
        assert_eq!(slots.follow(&list(&["a", "b2"], 1)), Step::ReplacedCurrent);
        assert_eq!(slots.follow(&list(&["a", "b2"], 0)), Step::Moved);
        // Going forward to an entry that is still there is a traversal, not a new entry.
        assert_eq!(slots.follow(&list(&["a", "b2"], 1)), Step::Moved);
        assert_eq!(slots.follow(&list(&["a", "b2"], 0)), Step::Moved);
        assert_eq!(slots.follow(&list(&["a", "c"], 1)), Step::Added);
        assert_eq!(slots.follow(&list(&["a", "c", "d"], 2)), Step::Added);
        assert_eq!(slots.follow(&list(&["a", "c", "d"], 0)), Step::Moved);
        assert_eq!(slots.follow(&list(&["a", "c"], 1)), Step::Added);
    }

    #[test]
    fn pages_stay_bound_by_position_until_the_list_drops_them() {
        let (a, x1, y, x2) = (visit(), visit(), visit(), visit());
        let mut slots = Slots::default();
        for (paths, index, page) in [
            (&["a"][..], 0, a),
            (&["a", "x"][..], 1, x1),
            (&["a", "x", "y"][..], 2, y),
            (&["a", "x", "y", "x"][..], 3, x2),
        ] {
            slots.follow(&list(paths, index));
            slots.bind(page);
        }
        let earlier = slots.earlier();
        assert_eq!(
            earlier,
            [
                BackEntry {
                    steps: 1,
                    visit: y,
                    changes_uri: true,
                },
                BackEntry {
                    steps: 2,
                    visit: x1,
                    changes_uri: false,
                },
                BackEntry {
                    steps: 3,
                    visit: a,
                    changes_uri: true,
                },
            ]
        );
        assert_eq!(slots.earlier_entry_of(x1), Some(earlier[1]));

        slots.follow(&list(&["a", "z"], 1));
        assert_eq!(slots.current(), None);
        assert_eq!(
            slots.earlier_entry_of(a),
            Some(BackEntry {
                steps: 1,
                visit: a,
                changes_uri: true,
            })
        );
        slots.forget_earlier();
        assert!(slots.earlier().is_empty());
    }

    #[test]
    fn replacing_the_current_entry_keeps_the_pages_after_it() {
        let (a, b, c) = (visit(), visit(), visit());
        let mut slots = Slots::default();
        for (paths, index, page) in [
            (&["a"][..], 0, a),
            (&["a", "b"][..], 1, b),
            (&["a", "b", "c"][..], 2, c),
        ] {
            slots.follow(&list(paths, index));
            slots.bind(page);
        }
        slots.follow(&list(&["a", "b", "c"], 1));
        assert_eq!(
            slots.follow(&list(&["a", "b2", "c"], 1)),
            Step::ReplacedCurrent
        );
        assert_eq!(slots.current(), None);
        assert_eq!(slots.follow(&list(&["a", "b2", "c"], 2)), Step::Moved);
        assert_eq!(slots.current(), Some(c));
        slots.follow(&list(&["a", "b2", "c"], 1));
        slots.follow(&list(&["a", "b3"], 1));
        assert_eq!(slots.follow(&list(&["a", "b3", "c"], 2)), Step::Added);
        assert_eq!(slots.current(), None);
    }

    #[test]
    fn unbind_drops_matching_visits_and_keeps_others() {
        let (a, b, c) = (visit(), visit(), visit());
        let mut slots = Slots::default();
        for (paths, index, page) in [
            (&["a"][..], 0, a),
            (&["a", "b"][..], 1, b),
            (&["a", "b", "c"][..], 2, c),
        ] {
            slots.follow(&list(paths, index));
            slots.bind(page);
        }
        slots.unbind(|id| id == b);
        assert_eq!(slots.current(), Some(c));
        assert_eq!(
            slots.earlier(),
            [BackEntry {
                steps: 2,
                visit: a,
                changes_uri: true,
            }]
        );
        slots.unbind(|id| id == c);
        assert_eq!(slots.current(), None);
    }
}
