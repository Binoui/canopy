use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

use crate::app::column::Organization;
use crate::app::history::History;
use crate::app::panes::{ClosedPanes, Panes};
use anyhow::{Context, Result, ensure};
use canopy::{
    browser::{
        ArchiveReceipt, BookmarkDraft, BranchReceipt, Browser, ClosedTab, Deleted, Document,
        ForestScope, Landing, Move, MoveOutcome, MoveSet, MoveTo, Navigation, NavigationTarget,
        PageInTree, PendingTarget, Place, SessionVerb, Sound, Standing, Step, TabKind,
        TabPlacement, TreeId, Visibility, VisitId, VisitState,
        policy::{StartupPage, clicked_route, same_open_tree, startup_choice},
        tab_kind,
    },
    forest::ForestProjection,
};
use canopy_desktop::page::{EntryId, HistorySnapshot};
use url::Url;

pub struct Tree {
    pub browser: Browser,
    pub audible: HashSet<VisitId>,
    undo: Option<Closed>,
    pub view: View,
}

#[derive(Default)]
pub struct View {
    pub(super) navigation: Navigation,
    forward: std::collections::HashMap<VisitId, VisitId>,
    step: Option<Step>,
    pending_scroll: Option<(Document, i64)>,
    press: Option<Instant>,
}

#[derive(Debug, PartialEq)]
pub struct Forgotten {
    pub pending: bool,
    pub current: bool,
}

pub struct LivePage {
    pub history: History,
    pub document: u32,
    pub committed: Document,
    pub site: Option<canopy::address::WebOrigin>,
    pub playing: bool,
    pub hand: bool,
    pub idle: Idle,
    pub(super) text: super::page_text::Schedule,
}

#[derive(Default)]
pub enum Idle {
    #[default]
    Active,
    AfterAudio(Instant),
    Since(Instant),
    FreezeRequested(u32),
}

impl Idle {
    pub fn awake(&mut self, token: u32) {
        if matches!(*self, Self::FreezeRequested(id) if id == token) {
            *self = Self::Active;
        }
    }
}

impl LivePage {
    pub fn is_open(&self, forest: &ForestProjection) -> bool {
        !forest.is_settled(self.committed.visit)
            && forest
                .tree_of(self.committed.visit)
                .and_then(|id| forest.tree(id))
                .is_some_and(|tree| tree.place.is_tab())
    }
}

pub enum Act {
    Resume,
    Go(Url, NavigationTarget),
    NewChild(Url, VisitId),
    Back,
    Forward,
    Reload,
    HardReload,
    Select(VisitId),
    FormReturn(EntryId),
}

impl Act {
    pub fn replaces_tab(&self) -> bool {
        matches!(
            self,
            Self::Back
                | Self::Forward
                | Self::FormReturn(_)
                | Self::Reload
                | Self::HardReload
                | Self::Go(_, NavigationTarget::ChildOf(_))
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Native(VisitId),
    Select {
        document: u32,
        step: Step,
    },
    Traverse {
        document: u32,
        entry: EntryId,
        step: Step,
        post: bool,
    },
    Reload {
        document: u32,
        scroll: i64,
        bypass_cache: bool,
    },
    Load {
        scroll: i64,
    },
    Fragment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryTarget {
    Tree(TreeId),
    Page(TreeId, VisitId),
    Branch(TreeId, VisitId, usize),
}

impl HistoryTarget {
    pub fn at(forest: &ForestProjection, visit: VisitId) -> Option<Self> {
        let tree = forest.tree_of(visit)?;
        if !matches!(forest.tree(tree)?.place, Place::History { .. }) {
            return None;
        }
        Some(match forest.descendant_count(visit)? {
            _ if visit == tree.root() => Self::Tree(tree),
            0 => Self::Page(tree, visit),
            n => Self::Branch(tree, visit, n + 1),
        })
    }

    pub fn visit(self) -> VisitId {
        match self {
            Self::Tree(tree) => tree.root(),
            Self::Page(_, id) | Self::Branch(_, id, _) => id,
        }
    }
}

pub(super) struct BranchUndo {
    pub receipt: BranchReceipt,
    prior_close: Option<Closed>,
    layout: Option<ClosedPanes>,
}

enum Closed {
    Tree {
        tab: ClosedTab,
        selected: Option<VisitId>,
        layout: Option<ClosedPanes>,
    },
    Page {
        target: PageInTree,
        index: Option<usize>,
        receipt: Option<ArchiveReceipt>,
        layout: Option<ClosedPanes>,
    },
}

impl Closed {
    fn restore(
        &self,
        browser: &mut Browser,
        forest: &ForestProjection,
        panes: &mut Panes,
        sidebar: &mut Organization,
    ) -> Result<Landing> {
        match self {
            Self::Tree {
                tab,
                selected,
                layout,
            } => {
                if !browser.undo_close_tab(tab)? {
                    return Ok(Landing::Unchanged);
                }
                let id = tab.tree();
                if let Some(layout) = layout {
                    panes.restore(id, *layout);
                }
                let Some(page) = selected else {
                    return Ok(Landing::Unchanged);
                };
                let visit = if forest.tree_of(*page) == Some(id) && !forest.is_settled(*page) {
                    *page
                } else {
                    forest.tree(id).context("Tree no longer exists")?.last_visit
                };
                Ok(Landing::Restore(visit))
            }
            Self::Page {
                target,
                index,
                receipt,
                layout,
            } => {
                if !sidebar.closed.contains(&target.page)
                    || forest.tree_of(target.page) != Some(target.tree)
                {
                    return Ok(Landing::Unchanged);
                }
                let landing = match receipt {
                    Some(receipt) => browser.undo_archive(receipt)?,
                    None => Landing::Unchanged,
                };
                let index = index.unwrap_or_else(|| sidebar.tabs(target.tree).len());
                sidebar.reopen(target.tree, target.page, index);
                if let Some(layout) = layout {
                    panes.restore(target.tree, *layout);
                }
                Ok(landing)
            }
        }
    }
}

#[derive(Clone, Copy)]
pub enum Draft {
    Bookmark,
    Note(TreeId),
}

impl Draft {
    pub fn title(self) -> &'static str {
        match self {
            Self::Bookmark => "Add bookmark",
            Self::Note(_) => "Session note",
        }
    }
}

pub enum Change {
    PinPage(VisitId),
    PinTree(TreeId),
    Bookmark(VisitId),
    Close(TreeId),
    ClosePage(VisitId),
    MoveTab(VisitId),
    Undo,
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.flush_scroll();
    }
}

pub struct Arrival<'a> {
    pub owner: Option<&'a LivePage>,
    pub document: u32,
    pub target: Option<Target>,
    pub url: Url,
    pub snapshot: &'a HistorySnapshot,
}

impl View {
    pub fn arrive(
        &mut self,
        browser: &mut Browser,
        visibility: Visibility,
        arrival: Arrival<'_>,
    ) -> Result<()> {
        let Arrival {
            owner,
            document,
            target,
            url,
            snapshot,
        } = arrival;
        check_address(&url)?;
        if let Some(page) = owner {
            let history = &page.history;
            let current = snapshot.current();
            let moved = current != history.current();
            let known = current.and_then(|id| history.entry(id));
            if let Some(Target::Traverse {
                document,
                entry,
                step,
                post,
            }) = target
            {
                ensure!(
                    page.document == document && current == Some(entry) && moved,
                    "History changed before the page opened."
                );
                let bound = known.context("History entry expired.")?;
                ensure!(
                    browser.requested_restore(&self.navigation) == Some(bound.visit)
                        && bound.post == post,
                    "The requested visit changed."
                );
                return self.restore_entry(browser, visibility, page, bound.visit, step, url);
            }
            if target.is_none() {
                if moved && let (Some(id), Some(bound)) = (current, known) {
                    ensure!(
                        !bound.post,
                        "Use Back or Forward to return to a form result."
                    );
                    return self.restore_entry(
                        browser,
                        visibility,
                        page,
                        bound.visit,
                        history.step(
                            id,
                            Step::Back {
                                left: if page.playing {
                                    Sound::Playing
                                } else {
                                    Sound::Silent
                                },
                            },
                        ),
                        url,
                    );
                }
                ensure!(
                    !snapshot.traversal || known.is_some(),
                    "This history entry is no longer available."
                );
                if page.document == document {
                    self.same_document(
                        browser,
                        url,
                        moved && current.is_some() && known.is_none(),
                        visibility,
                    )?;
                    return Ok(());
                }
            }
        }
        self.commit_load(
            browser,
            target.is_some(),
            url,
            snapshot.submission,
            visibility,
        )
    }

    fn restore_entry(
        &mut self,
        browser: &mut Browser,
        visibility: Visibility,
        owner: &LivePage,
        visit: VisitId,
        step: Step,
        url: Url,
    ) -> Result<()> {
        let forest = browser.forest(ForestScope::Open)?;
        ensure!(
            same_open_tree(&forest, owner.committed.visit, visit) && !forest.is_settled(visit),
            "This visit is no longer open."
        );
        let stored = forest.visit(visit).context("Visit removed.")?.url.clone();
        self.flush_scroll(browser);
        self.failed();
        let previous = self.navigation.current.take();
        self.navigation.publish_history(visit, stored, url);
        let document = self
            .navigation
            .current
            .as_ref()
            .context("Missing restored document.")?;
        if visibility == Visibility::Selected
            && let Err(error) = browser.select_document(&self.navigation, document, step)
        {
            self.navigation.current = previous;
            return Err(error);
        }
        self.record_step(previous.map(|d| d.visit), Some(step));
        Ok(())
    }
}

impl View {
    pub fn from_document(doc: Document) -> Self {
        let mut view = Self::default();
        view.navigation.current = Some(doc);
        view
    }

    fn record_step(&mut self, old: Option<VisitId>, step: Option<Step>) {
        if let (Some(old), Some(page)) = (old, self.current().map(|p| p.visit)) {
            if matches!(step, Some(Step::Back { .. })) {
                self.forward.insert(page, old);
            } else if old != page {
                self.forward.remove(&old);
            }
        }
    }

    pub fn focus(&self, browser: &mut Browser) -> Result<()> {
        let doc = self.current().context("Page has closed")?;
        browser.select_document(&self.navigation, doc, Step::Switch)
    }
    fn commit_load(
        &mut self,
        browser: &mut Browser,
        issued: bool,
        url: Url,
        submission: bool,
        visibility: Visibility,
    ) -> Result<()> {
        self.flush_scroll(browser);
        self.press = None;
        check_address(&url)?;
        let stored = browser
            .requested_restore(&self.navigation)
            .map(|visit| browser.visit(visit))
            .transpose()?
            .filter(|visit| visit.opened_at.is_some())
            .map(|visit| visit.url);
        let ticket = if issued {
            self.navigation
                .pending_ticket()
                .context("No pending navigation to commit.")?
        } else {
            self.navigation.native_request(url.clone())
        };
        let old = self.current().map(|d| d.visit);
        self.navigation.started(ticket);
        if submission {
            self.navigation.mark_form_post(ticket);
        }
        ensure!(
            browser.commit_load(
                &mut self.navigation,
                ticket,
                stored.unwrap_or_else(|| url.clone()),
                visibility
            )?,
            "The navigation ticket expired before commit."
        );
        if let Some(document) = &mut self.navigation.current {
            document.page_url = url;
        }
        let step = self.step.take().filter(|_| issued);
        self.record_step(old, step);
        Ok(())
    }

    pub fn failed(&mut self) {
        self.step = None;
        self.press = None;
        if let Some(ticket) = self.navigation.pending_ticket() {
            self.navigation.failed(ticket);
        }
    }

    pub fn pending(&self) -> bool {
        self.navigation.pending_ticket().is_some()
    }

    pub fn pending_target(&self) -> Option<PendingTarget> {
        self.navigation.pending_target()
    }

    pub fn pending_anchor(&self) -> Option<VisitId> {
        self.navigation.pending_anchor()
    }

    pub fn restoring(&self, browser: &Browser) -> Option<VisitId> {
        browser.requested_restore(&self.navigation)
    }

    pub fn visit(&self) -> Option<VisitId> {
        if let Some(doc) = self.current() {
            return Some(doc.visit);
        }
        match self.navigation.pending_target()? {
            PendingTarget::Visit(visit) => Some(visit),
            PendingTarget::NewTree(_) => None,
        }
    }

    pub fn current(&self) -> Option<&Document> {
        self.navigation.current.as_ref()
    }

    pub fn select(
        &mut self,
        browser: &mut Browser,
        page: &Document,
        step: Step,
        url: Url,
        visibility: Visibility,
    ) -> Result<()> {
        ensure!(
            browser.requested_restore(&self.navigation) == Some(page.visit),
            "The live page no longer matches the requested visit."
        );
        check_address(&url)?;
        self.failed();
        let previous = self.navigation.current.replace(page.clone());
        if visibility == Visibility::Selected
            && let Err(error) = browser.select_document(&self.navigation, page, step)
        {
            self.navigation.current = previous;
            return Err(error);
        }
        self.record_step(previous.map(|d| d.visit), Some(step));
        self.navigation.same_document(url);
        Ok(())
    }

    pub fn record_scroll(&mut self, y: i64) -> bool {
        if let Some((_, latest)) = &mut self.pending_scroll {
            *latest = y;
            return false;
        }
        self.pending_scroll = self.navigation.current.clone().map(|doc| (doc, y));
        self.pending_scroll.is_some()
    }

    pub fn flush_scroll(&mut self, browser: &mut Browser) {
        if let Some((doc, y)) = self.pending_scroll.take() {
            let _ = browser.scroll_for_document(&self.navigation, &doc, y);
        }
    }

    pub fn native(&self) -> Option<VisitId> {
        self.current()
            .filter(|d| tab_kind(&d.page_url) != TabKind::Web)
            .map(|d| d.visit)
    }

    pub fn select_native(
        &mut self,
        browser: &mut Browser,
        id: VisitId,
        visibility: Visibility,
    ) -> Result<()> {
        let old = self.current().map(|d| d.visit);
        browser.select_native(&mut self.navigation, id, visibility)?;
        let step = self.step.take();
        self.record_step(old, step);
        Ok(())
    }

    pub fn location(&self) -> Option<&Url> {
        self.navigation.current.as_ref().map(|doc| &doc.page_url)
    }

    pub fn page_press(&mut self) {
        self.press = Some(Instant::now());
    }

    pub fn same_document(
        &mut self,
        browser: &mut Browser,
        url: Url,
        added: bool,
        visibility: Visibility,
    ) -> Result<bool> {
        self.flush_scroll(browser);
        check_address(&url)?;
        if added
            && let Some(press) = self.press.take()
            && let Some(page) = self.location()
            && let Some(route) = clicked_route(press.elapsed(), false, page, url.as_str())
        {
            self.commit_load(browser, false, route, false, visibility)?;
            return Ok(true);
        }
        self.navigation.same_document(url);
        Ok(false)
    }

    pub fn title(&mut self, browser: &mut Browser, title: &str) -> Result<()> {
        if let Some(doc) = &self.navigation.current {
            browser.title_for_document(&self.navigation, doc, title)?;
        }
        Ok(())
    }
}

impl Tree {
    pub fn current(&self) -> Option<&Document> {
        self.view.current()
    }
    pub fn location(&self) -> Option<&Url> {
        self.view.location()
    }
    pub fn page_press(&mut self) {
        self.view.page_press()
    }
    pub fn pending(&self) -> bool {
        self.view.pending()
    }
    pub fn failed(&mut self) {
        self.view.failed()
    }
    pub fn flush_scroll(&mut self) {
        self.view.flush_scroll(&mut self.browser)
    }
    pub fn record_scroll(&mut self, y: i64) -> bool {
        self.view.record_scroll(y)
    }
    #[cfg(test)]
    pub fn commit(&mut self, issued: bool, url: Url) -> Result<()> {
        self.view
            .commit_load(&mut self.browser, issued, url, false, Visibility::Selected)
    }
    pub fn select(&mut self, page: &Document, step: Step, url: Url) -> Result<()> {
        self.view
            .select(&mut self.browser, page, step, url, Visibility::Selected)
    }
    pub fn title(&mut self, title: &str) -> Result<()> {
        self.view.title(&mut self.browser, title)
    }
    #[cfg(test)]
    pub fn same_document(&mut self, url: Url, added: bool) -> Result<bool> {
        self.view
            .same_document(&mut self.browser, url, added, Visibility::Selected)
    }

    pub fn open(db: &Path) -> Result<Self> {
        Ok(Self::new(Browser::open(db)?))
    }

    pub fn new(browser: Browser) -> Self {
        Self {
            browser,
            audible: HashSet::new(),
            undo: None,
            view: View::default(),
        }
    }

    #[cfg(test)]
    pub fn request(&mut self, act: Act, live: &[LivePage]) -> Result<Option<(Url, Target)>> {
        self.view.request(
            &mut self.browser,
            &self.audible,
            &Organization::default(),
            act,
            live,
        )
    }

    pub fn restore_peer(&mut self, view: &mut View, visit: VisitId) -> Result<(Url, Target)> {
        let url = self.browser.restore(&mut view.navigation, visit)?;
        let target = if tab_kind(&url) == TabKind::Web {
            check_address(&url)?;
            View::cold_restore(&self.browser, visit)?
        } else {
            Target::Native(visit)
        };
        Ok((url, target))
    }

    pub fn missing_document(&self) -> Result<Target> {
        let visit = self
            .browser
            .requested_restore(&self.view.navigation)
            .context("No visit to reopen.")?;
        View::cold_restore(&self.browser, visit)
    }

    #[cfg(test)]
    pub fn act(&mut self, act: Act) -> Result<Option<Url>> {
        Ok(self.request(act, &[])?.map(|(url, _)| url))
    }
}

impl View {
    pub fn queue(&self, browser: &mut Browser, url: Url, text: &str) -> Result<Option<VisitId>> {
        let Some(doc) = self.current() else {
            return Ok(None);
        };
        browser.queue_from_document(&self.navigation, doc, url, text)
    }

    pub fn request(
        &mut self,
        browser: &mut Browser,
        audible: &HashSet<VisitId>,
        tabs: &Organization,
        act: Act,
        live: &[LivePage],
    ) -> Result<Option<(Url, Target)>> {
        self.flush_scroll(browser);
        let fragment = match (&act, self.location()) {
            (Act::Go(url, NavigationTarget::Root), Some(page)) => {
                use url::Position::AfterQuery;
                url != page && url[..AfterQuery] == page[..AfterQuery]
            }
            _ => false,
        };
        self.press = None;
        let current = self
            .current()
            .and_then(|doc| live.iter().find(|p| p.committed.visit == doc.visit));
        let back = self.back_step(audible);
        let mut wanted = None;
        let navigation = &mut self.navigation;
        let mut step = Step::Switch;
        let bypass_cache = matches!(act, Act::HardReload);
        let url = match act {
            Act::Resume => match startup_choice(browser)?.page {
                StartupPage::Reload => browser.reload(navigation),
                StartupPage::Show(id) => browser.restore(navigation, id).map(Some),
                StartupPage::Blank => Ok(None),
            },
            Act::Go(url, target) => {
                check_address(&url)?;
                browser.navigate(navigation, url, target).map(Some)
            }
            Act::NewChild(url, parent) => {
                check_address(&url)?;
                browser
                    .navigate(navigation, url, NavigationTarget::ChildOf(parent))
                    .map(Some)
            }
            Act::Back => {
                step = back;
                let Some(shown) = navigation.current.as_ref() else {
                    return Ok(None);
                };
                let forest = browser.forest(ForestScope::Open)?;
                let cold = History::default();
                let history = current.map_or(&cold, |page| &page.history);
                let Some((visit, entry)) =
                    history.back(&forest, shown, tabs.starts_tab(shown.visit))
                else {
                    return Ok(None);
                };
                wanted = entry;
                browser.restore_with_step(navigation, visit, step).map(Some)
            }
            Act::Forward => {
                step = Step::Advance;
                let forest = browser.forest(ForestScope::Open)?;
                let Some(shown) = navigation
                    .current
                    .as_ref()
                    .map(|d| d.visit)
                    .or(forest.current())
                else {
                    return Ok(None);
                };
                let local = self.forward.get(&shown).copied().filter(|id| {
                    forest
                        .visit(*id)
                        .is_some_and(|v| v.navigation_parent() == Some(shown))
                        && !forest.is_settled(*id)
                });
                let child = local
                    .or(browser.forward(&forest, shown)?)
                    .filter(|&id| !tabs.starts_tab(id) && !tabs.closed.contains(&id));
                let native = current.and_then(|page| page.history.forward(&forest, shown));
                let next = child.or_else(|| native.map(|(visit, _)| visit));
                if let Some((visit, entry)) = native
                    && next == Some(visit)
                {
                    wanted = Some(entry);
                }
                next.map(|id| browser.forward_to(navigation, id))
                    .transpose()
            }
            Act::FormReturn(entry) => {
                let Some(page) = current else { return Ok(None) };
                let Some(bound) = page.history.entry(entry).filter(|e| e.post) else {
                    return Ok(None);
                };
                step = page.history.step(entry, back);
                wanted = Some(entry);
                browser
                    .restore_with_step(navigation, bound.visit, step)
                    .map(Some)
            }
            Act::Reload | Act::HardReload => {
                step = Step::Reload;
                browser.reload(navigation)
            }
            Act::Select(id) => browser.restore(navigation, id).map(Some),
        }?;
        let Some(url) = url else {
            return Ok(None);
        };
        let target = match browser.requested_restore(navigation) {
            Some(visit) if tab_kind(&url) != TabKind::Web => Target::Native(visit),
            Some(visit) if step == Step::Reload => {
                match current.filter(|page| {
                    page.committed.page_url == url && page.history.current().is_some()
                }) {
                    Some(page) => Target::Reload {
                        document: page.document,
                        scroll: Self::saved_scroll(browser, visit)?,
                        bypass_cache,
                    },
                    None => Self::cold_restore(browser, visit)?,
                }
            }
            Some(visit) => {
                let resident = live.iter().find(|p| p.committed.visit == visit);
                let target = match (resident, wanted) {
                    (Some(page), _)
                        if wanted.is_none()
                            || navigation
                                .current
                                .as_ref()
                                .is_none_or(|doc| doc.visit != visit) =>
                    {
                        Some(Target::Select {
                            document: page.document,
                            step,
                        })
                    }
                    (_, Some(entry)) => {
                        current.and_then(|page| page.traversal(visit, Some(entry), step))
                    }
                    (_, None) => live
                        .iter()
                        .rev()
                        .find_map(|page| page.traversal(visit, None, step)),
                };
                match target {
                    Some(target) => target,
                    None => Self::cold_restore(browser, visit)?,
                }
            }
            None if fragment => Target::Fragment,
            None => Target::Load { scroll: 0 },
        };
        self.step = Some(step);
        Ok(Some((url, target)))
    }

    fn saved_scroll(browser: &Browser, visit: VisitId) -> Result<i64> {
        Ok(browser
            .scroll(visit)?
            .unwrap_or_default()
            .clamp(0, 100_000_000))
    }

    fn cold_restore(browser: &Browser, visit: VisitId) -> Result<Target> {
        Ok(Target::Load {
            scroll: Self::saved_scroll(browser, visit)?,
        })
    }

    fn back_step(&self, audible: &HashSet<VisitId>) -> Step {
        let playing = self
            .current()
            .is_some_and(|doc| audible.contains(&doc.visit));
        Step::Back {
            left: if playing {
                Sound::Playing
            } else {
                Sound::Silent
            },
        }
    }
}
impl Tree {
    pub fn arrive(
        &mut self,
        owner: Option<&LivePage>,
        document: u32,
        target: Option<Target>,
        url: Url,
        snapshot: &HistorySnapshot,
    ) -> Result<()> {
        self.view.arrive(
            &mut self.browser,
            Visibility::Selected,
            Arrival {
                owner,
                document,
                target,
                url,
                snapshot,
            },
        )
    }
    pub fn forget(&mut self, removed: &HashSet<VisitId>) -> Forgotten {
        self.forget_if(|id| removed.contains(&id))
    }

    fn forget_if(&mut self, removed: impl Fn(VisitId) -> bool) -> Forgotten {
        let pending = self.view.navigation.pending_anchor().is_some_and(&removed);
        let current = self
            .view
            .navigation
            .current
            .as_ref()
            .is_some_and(|doc| removed(doc.visit));
        if pending {
            self.failed();
        }
        if current {
            self.view.press = None;
            self.view.navigation.current = None;
        }
        Forgotten { pending, current }
    }

    pub fn delete_history(&mut self, target: HistoryTarget) -> Result<Option<(Deleted, Landing)>> {
        self.flush_scroll();
        if HistoryTarget::at(&self.forest()?, target.visit()) != Some(target) {
            return Ok(None);
        }
        let deletion = match target {
            HistoryTarget::Tree(id) => self.browser.delete_trees(&[id])?,
            HistoryTarget::Page(_, id) | HistoryTarget::Branch(_, id, _) => {
                self.browser.delete_branch(id)?
            }
        };
        let Some((_, deleted, landing)) = deletion else {
            return Ok(None);
        };
        self.forget_if(|visit| deleted.holds(visit));
        self.undo.take_if(|closed| match closed {
            Closed::Tree { tab, .. } => deleted.holds(tab.tree().root()),
            Closed::Page { target, .. } => deleted.holds(target.page),
        });
        Ok(Some((deleted, landing)))
    }

    pub fn queue(&mut self, url: Url) -> Result<Option<VisitId>> {
        self.view.queue(&mut self.browser, url, "")
    }

    /// Records where a page nobody has opened yet is now, including its own redirects. It stays
    /// waiting, and the page being read stays selected.
    pub fn arrive_unseen(
        &mut self,
        visit: VisitId,
        document: u32,
        url: Url,
        snapshot: &HistorySnapshot,
    ) -> Result<Document> {
        let mut view = View::default();
        self.browser.restore(&mut view.navigation, visit)?;
        view.arrive(
            &mut self.browser,
            Visibility::Hidden,
            Arrival {
                owner: None,
                document,
                target: Some(Target::Load { scroll: 0 }),
                url,
                snapshot,
            },
        )?;
        view.navigation.current.context("The page did not arrive.")
    }

    pub fn forest(&self) -> Result<ForestProjection> {
        self.browser.forest(ForestScope::All)
    }

    pub fn save(&mut self, forest: &ForestProjection, draft: Draft, value: &str) -> Result<()> {
        match draft {
            Draft::Bookmark => {
                let mut bookmark = BookmarkDraft::from_input(value, "", None)?;
                let url = bookmark.url.as_url();
                check_address(url)?;
                bookmark.title = forest
                    .current()
                    .and_then(|id| forest.visit(id))
                    .filter(|v| v.url == *url)
                    .map(|v| v.label().to_owned())
                    .unwrap_or_else(|| canopy::naming::site_key(url).to_owned());
                self.browser.add_bookmark(bookmark)?;
            }
            Draft::Note(tree) => self.browser.set_tree_note(tree, value)?,
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn change(&mut self, forest: &ForestProjection, action: Change) -> Result<Landing> {
        self.change_with_panes(
            forest,
            action,
            &mut Panes::default(),
            &mut Organization::default(),
        )
    }

    pub(super) fn move_branch(
        &mut self,
        forest: &ForestProjection,
        sidebar: &mut Organization,
        panes: &Panes,
        page: VisitId,
        to: Option<TreeId>,
    ) -> Result<Option<BranchUndo>> {
        let Some(head) = sidebar.branch_to_move(forest, page, to) else {
            return Ok(None);
        };
        self.flush_scroll();
        let Some(receipt) = self.browser.transfer_branch(head, to)? else {
            return Ok(None);
        };
        sidebar.start_tab(head);
        sidebar.reveal(receipt.destination());
        let prior_close = match &self.undo {
            Some(Closed::Page {
                target,
                receipt: archive,
                ..
            }) if receipt.carried(*target) => self.undo.replace(Closed::Page {
                target: PageInTree {
                    tree: receipt.destination(),
                    page: target.page,
                },
                index: None,
                receipt: archive.map(|a| receipt.moved_archive(a)),
                layout: None,
            }),
            _ => None,
        };
        Ok(Some(BranchUndo {
            layout: panes.capture(receipt.source()),
            receipt,
            prior_close,
        }))
    }

    pub(super) fn undo_branch(&mut self, moved: BranchUndo, panes: &mut Panes) -> Result<bool> {
        if !self.browser.undo_branch_transfer(&moved.receipt)? {
            return Ok(false);
        }
        if let (Some(Closed::Page { target: old, .. }), Some(Closed::Page { target, .. })) =
            (&moved.prior_close, &self.undo)
            && old.page == target.page
        {
            self.undo = moved.prior_close;
        }
        if let Some(layout) = moved.layout {
            panes.restore(moved.receipt.source(), layout);
        }
        Ok(true)
    }

    pub(super) fn change_with_panes(
        &mut self,
        forest: &ForestProjection,
        action: Change,
        panes: &mut Panes,
        sidebar: &mut Organization,
    ) -> Result<Landing> {
        self.flush_scroll();
        let browser = &mut self.browser;
        let mut landing = Landing::Unchanged;
        match action {
            Change::Bookmark(id) => {
                browser.toggle_bookmark(id)?;
            }
            Change::PinPage(id) => {
                browser.set_later(id, forest.standing(id) != Some(Standing::Pinned))?;
            }
            Change::PinTree(id) => {
                let pinned = forest
                    .tree(id)
                    .context("Tree no longer exists")?
                    .place
                    .pinned();
                landing = browser.place_tree(id, Move::Pin(!pinned))?;
            }
            Change::Close(id) => {
                let Some((tab, next)) = browser.close_tab(id)? else {
                    return Ok(landing);
                };
                let here = forest.current().filter(|&v| forest.tree_of(v) == Some(id));
                landing = next;
                if here.is_some() {
                    self.view.navigation.current = None;
                }
                if self
                    .view
                    .navigation
                    .pending_anchor()
                    .is_some_and(|visit| forest.tree_of(visit) == Some(id))
                {
                    self.failed();
                }
                self.undo = Some(Closed::Tree {
                    tab,
                    selected: here,
                    layout: panes.capture(id),
                });
            }
            Change::ClosePage(page) => {
                let Some(tree) = forest.tree_of(page) else {
                    return Ok(landing);
                };
                let tabs = sidebar.tabs(tree);
                let Some(index) = tabs.iter().position(|&id| id == page) else {
                    return Ok(landing);
                };
                if !forest.tree(tree).is_some_and(|t| t.place.is_tab()) {
                    return Ok(landing);
                }
                let fallback = panes
                    .peer(tree, page)
                    .filter(|id| tabs.contains(id))
                    .or_else(|| tabs.get(index + 1).copied())
                    .or_else(|| index.checked_sub(1).map(|i| tabs[i]));
                let Some(fallback) = fallback else {
                    return self.change_with_panes(forest, Change::Close(tree), panes, sidebar);
                };
                let target = PageInTree { tree, page };
                let outcome = if forest.current() == Some(page) {
                    browser.archive_page(target, fallback)?
                } else {
                    browser.session(SessionVerb::Archive(target))?
                };
                let forgotten = self.forget_if(|id| id == page);
                landing = if forgotten.pending && self.current().is_none() {
                    Landing::Restore(fallback)
                } else {
                    outcome.landing
                };
                let index = sidebar.close(tree, page);
                self.undo = Some(Closed::Page {
                    target,
                    index: Some(index),
                    receipt: outcome.receipt,
                    layout: panes.close_page(tree, page),
                });
            }
            Change::MoveTab(page) => {
                let Some(tree) = forest.tree_of(page) else {
                    return Ok(landing);
                };
                let tabs = sidebar.tabs(tree);
                if !tabs.contains(&page) || !forest.tree(tree).is_some_and(|t| t.place.is_tab()) {
                    return Ok(landing);
                }
                let visit = forest.visit(page).unwrap();
                if page != tree.root() && visit.state == VisitState::Opened && tabs.len() > 1 {
                    let outcome = browser
                        .move_pages(MoveSet::Page(page), MoveTo::OwnTree(TabPlacement::End))?;
                    ensure!(
                        matches!(outcome, MoveOutcome::BranchMoved { .. }),
                        "Could not move this tab."
                    );
                    panes.close_page(tree, page);
                    self.undo = None;
                    landing = Landing::Restore(page);
                } else {
                    let new = browser.add_roots(std::slice::from_ref(&visit.url))?[0];
                    self.change_with_panes(forest, Change::ClosePage(page), panes, sidebar)?;
                    self.undo = None;
                    landing = Landing::Restore(new);
                }
            }
            Change::Undo => {
                if let Some(closed) = &self.undo {
                    landing = closed.restore(browser, forest, panes, sidebar)?;
                }
                self.undo = None;
            }
        }
        if landing == Landing::Start {
            self.view.press = None;
            self.view.navigation = Navigation::default();
        }
        Ok(landing)
    }
}

fn check_address(url: &Url) -> Result<()> {
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "Only web addresses can be opened here."
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Remove the username and password from this address before saving it in history."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use canopy::address::{Destination, destination};

    #[test]
    fn delayed_wake_preserves_audio_grace_and_later_freezes() {
        let mut idle = Idle::AfterAudio(Instant::now());
        idle.awake(1);
        assert!(matches!(idle, Idle::AfterAudio(_)));
        idle = Idle::FreezeRequested(2);
        idle.awake(1);
        assert!(matches!(idle, Idle::FreezeRequested(2)));
        idle.awake(2);
        assert!(matches!(idle, Idle::Active));
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct Row {
        pub id: VisitId,
        pub depth: usize,
        pub title: String,
        pub url: Url,
        pub current: bool,
    }

    impl Tree {
        fn rows(&self) -> Result<Vec<Row>> {
            let forest = self.forest()?;
            Ok(forest
                .tabs()
                .iter()
                .flat_map(|t| forest.session_pages(t.id))
                .map(|(v, depth)| Row {
                    id: v.id,
                    depth,
                    title: v.label().to_owned(),
                    url: v.url.clone(),
                    current: forest.current() == Some(v.id),
                })
                .collect())
        }
    }

    fn go(text: &str) -> Act {
        let (Destination::Address(url) | Destination::Search(url)) = destination(text).unwrap();
        Act::Go(url, NavigationTarget::Root)
    }

    const A: &str = "https://example.test/a";
    const B: &str = "https://example.test/b";
    const C: &str = "https://example.test/c";

    fn load(tree: &mut Tree, act: Act, expected: &str) -> Result<()> {
        let url = tree.act(act)?.context("Expected a load.")?;
        assert_eq!(url.as_str(), expected);
        tree.commit(true, url)
    }

    fn resident(tree: &Tree, document: u32) -> LivePage {
        LivePage {
            history: History::default(),
            document,
            committed: tree.current().unwrap().clone(),
            playing: false,
            hand: false,
            idle: Idle::Active,
            text: Default::default(),
            site: None,
        }
    }

    #[test]
    fn native_visits_restore_in_either_pane_and_survive_web_history() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let db = profile.path().join("tree.db");
        let mut tree = Tree::open(&db)?;
        let note = tree.browser.create_note(NavigationTarget::Root, "")?;
        let (url, target) = tree.request(Act::Select(note), &[])?.unwrap();
        assert_eq!(target, Target::Native(note));
        assert!(
            super::super::Load::new(1, url.clone(), target)
                .command()
                .is_none()
        );
        assert!(
            tree.request(Act::Go(url.clone(), NavigationTarget::Root), &[])
                .is_err()
        );
        tree.view
            .select_native(&mut tree.browser, note, Visibility::Selected)?;
        assert_eq!(tree.forest()?.current(), Some(note));
        load(
            &mut tree,
            Act::Go(A.parse()?, NavigationTarget::ChildOf(note)),
            A,
        )?;
        let link = tree.current().unwrap().visit;
        let mut peer = View::default();
        assert_eq!(tree.restore_peer(&mut peer, note)?.1, Target::Native(note));
        peer.select_native(&mut tree.browser, note, Visibility::Unfocused)?;
        assert_eq!(tree.forest()?.current(), Some(link));
        assert_eq!(
            tree.request(Act::Back, &[])?.unwrap().1,
            Target::Native(note)
        );
        tree.view
            .select_native(&mut tree.browser, note, Visibility::Selected)?;
        load(&mut tree, Act::Forward, A)?;
        assert_eq!(tree.current().unwrap().visit, link);
        tree.request(Act::Select(note), &[])?;
        tree.view
            .select_native(&mut tree.browser, note, Visibility::Selected)?;
        drop(tree);
        let mut tree = Tree::open(&db)?;
        assert_eq!(
            tree.request(Act::Resume, &[])?,
            Some((url, Target::Native(note)))
        );
        Ok(())
    }

    #[test]
    fn restoring_the_other_page_reuses_its_visit_and_scroll_without_selecting_it() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        let left = tree.current().unwrap().visit;
        tree.record_scroll(415);
        load(
            &mut tree,
            Act::Go(B.parse()?, NavigationTarget::ChildOf(left)),
            B,
        )?;
        let right = tree.current().unwrap().visit;

        let mut other = View::default();
        let (url, target) = tree.restore_peer(&mut other, left)?;
        assert_eq!(url.as_str(), A);
        assert_eq!(target, Target::Load { scroll: 415 });
        assert_eq!(other.restoring(&tree.browser), Some(left));
        other.commit_load(&mut tree.browser, true, url, false, Visibility::Unfocused)?;
        assert_eq!(other.current().unwrap().visit, left);
        assert_eq!(tree.forest()?.current(), Some(right));
        assert_eq!(tree.rows()?.len(), 2);
        Ok(())
    }

    #[test]
    fn unfocused_redirect_preserves_both_history_and_selection() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        let root = tree.current().unwrap().visit;
        let mut other = View::from_document(tree.current().unwrap().clone());
        load(
            &mut tree,
            Act::Go(B.parse()?, NavigationTarget::ChildOf(root)),
            B,
        )?;
        let right = tree.current().unwrap().visit;
        tree.act(Act::Go(C.parse()?, NavigationTarget::ChildOf(right)))?;
        other.focus(&mut tree.browser)?;
        std::mem::swap(&mut other, &mut tree.view);
        tree.act(Act::Go(C.parse()?, NavigationTarget::ChildOf(root)))?;
        other.commit_load(
            &mut tree.browser,
            true,
            C.parse()?,
            false,
            Visibility::Unfocused,
        )?;
        let child = other.current().unwrap().visit;
        assert_eq!(tree.forest()?.current(), Some(root));
        assert_eq!(
            tree.forest()?.visit(child).unwrap().navigation_parent(),
            Some(right)
        );
        assert!(tree.pending());
        tree.commit(true, C.parse()?)?;
        let sibling = tree.current().unwrap().visit;
        assert_ne!(sibling, child);
        assert_eq!(
            tree.forest()?.visit(sibling).unwrap().navigation_parent(),
            Some(root)
        );
        load(&mut tree, Act::Back, A)?;
        other.focus(&mut tree.browser)?;
        tree.view.focus(&mut tree.browser)?;
        load(&mut tree, Act::Forward, C)?;
        assert_eq!(tree.current().unwrap().visit, sibling);
        Ok(())
    }

    #[test]
    fn warm_back_and_forward_keep_each_visit_and_its_live_address() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        let mut live = vec![resident(&tree, 41)];
        let parent = tree.current().unwrap().visit;
        load(
            &mut tree,
            Act::Go(B.parse()?, NavigationTarget::ChildOf(parent)),
            B,
        )?;
        live.push(resident(&tree, 52));
        let before = tree.rows()?;
        let changed = Url::parse("https://example.test/a?panel=1#notes")?;
        let back = Step::Back {
            left: Sound::Silent,
        };
        assert_eq!(
            tree.request(Act::Back, &live)?,
            Some((
                A.parse()?,
                Target::Select {
                    document: 41,
                    step: back
                }
            ))
        );
        tree.select(&live[0].committed, back, changed.clone())?;
        assert_eq!(tree.location(), Some(&changed));
        assert_eq!(tree.forest()?.current(), Some(before[0].id));
        tree.title("Transient panel")?;
        assert_eq!(
            tree.request(Act::Forward, &live)?,
            Some((
                B.parse()?,
                Target::Select {
                    document: 52,
                    step: Step::Advance
                }
            ))
        );
        tree.select(&live[1].committed, Step::Advance, B.parse()?)?;
        assert_eq!(tree.rows()?, before);
        Ok(())
    }

    #[test]
    fn cancelled_switch_between_same_address_trees_keeps_the_visible_visit() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        let first = resident(&tree, 1);
        load(&mut tree, go(A), A)?;
        let live = [first, resident(&tree, 2)];
        let before = tree.rows()?;
        let visit = live[0].committed.visit;
        assert_eq!(
            tree.request(Act::Select(visit), &live)?,
            Some((
                A.parse()?,
                Target::Select {
                    document: 1,
                    step: Step::Switch
                }
            ))
        );
        tree.failed();
        assert!(
            tree.select(&live[0].committed, Step::Switch, A.parse()?)
                .is_err()
        );
        assert_eq!(tree.rows()?, before);
        assert_eq!(
            tree.request(Act::Reload, &live)?,
            Some((A.parse()?, Target::Load { scroll: 0 }))
        );
        tree.commit(true, A.parse()?)?;
        assert_eq!(tree.rows()?, before);
        assert_eq!(
            tree.request(go("https://example.test/a#form"), &live)?
                .unwrap()
                .1,
            Target::Fragment
        );
        Ok(())
    }

    #[test]
    fn closing_a_tab_keeps_its_seatless_child_tab_and_session() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        let tab = tree.forest()?.tabs()[0].id;
        tree.commit(false, B.parse()?)?;
        let child = tree.current().unwrap().visit;
        load(&mut tree, Act::Back, A)?;
        assert!(tree.forest()?.visit(child).unwrap().seat.is_none());
        tree.browser.place_tree(tab, Move::Pin(true))?;
        let mut panes = Panes::default();
        let mut org = Organization::default();
        org.arrive(tab, None, tab.root());
        org.arrive(tab, None, child);
        let before = tree.forest()?;
        assert_eq!(org.column(tab).rows.len(), 2);
        assert_eq!(
            tree.change_with_panes(&before, Change::ClosePage(tab.root()), &mut panes, &mut org)?,
            Landing::Restore(child)
        );
        let after = tree.forest()?;
        assert!(after.tabs()[0].place.pinned());
        assert_eq!(after.tabs()[0].last_visit, child);
        assert_eq!(after.visit(child).unwrap().parent, Some(tab.root()));
        let profile = tempfile::tempdir()?;
        org.save(profile.path())?;
        let mut org = Organization::load(profile.path());
        let outline = org.column(tab);
        assert_eq!(outline.rows.len(), 1);
        assert_eq!(outline.rows[0], child);
        load(&mut tree, Act::Select(child), B)?;
        assert_eq!(
            tree.change_with_panes(
                &tree.forest()?,
                Change::ClosePage(child),
                &mut panes,
                &mut org
            )?,
            Landing::Start
        );
        assert!(tree.forest()?.tabs().is_empty());
        assert_eq!(
            tree.change_with_panes(&tree.forest()?, Change::Undo, &mut panes, &mut org)?,
            Landing::Restore(child)
        );
        Ok(())
    }

    #[test]
    fn undo_close_returns_the_third_tree_to_its_slot_and_selected_page() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        for _ in 0..20 {
            load(&mut tree, go(A), A)?;
        }
        let before = tree.forest()?;
        let third = before.tabs()[2].id;
        load(&mut tree, Act::Select(third.root()), A)?;
        tree.commit(false, B.parse()?)?;
        let selected = tree.current().unwrap().visit;
        for pinned in [false, true] {
            if pinned {
                for tab in &before.tabs()[..4] {
                    tree.browser.place_tree(tab.id, Move::Pin(true))?;
                }
            }
            let Landing::Restore(next) = tree.change(&tree.forest()?, Change::Close(third))? else {
                panic!("expected another open tree");
            };
            load(&mut tree, Act::Select(next), A)?;
            assert_eq!(
                tree.change(&tree.forest()?, Change::Undo)?,
                Landing::Restore(selected)
            );
            load(&mut tree, Act::Select(selected), B)?;
            let after = tree.forest()?;
            assert_eq!(after.tabs().iter().position(|tab| tab.id == third), Some(2));
            assert_eq!(after.tabs()[2].place.pinned(), pinned);
            assert_eq!(after.current(), Some(selected));
        }
        Ok(())
    }

    #[test]
    fn closing_a_branch_releases_its_page_and_closing_a_pending_tree_cancels_the_switch()
    -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        let root = resident(&tree, 1);
        let parent = tree.current().unwrap().visit;
        load(
            &mut tree,
            Act::Go(B.parse()?, NavigationTarget::ChildOf(parent)),
            B,
        )?;
        let child = resident(&tree, 2);
        tree.browser.put_away_branches(&[child.committed.visit])?;
        let forest = tree.forest()?;
        assert!(root.is_open(&forest));
        assert!(!child.is_open(&forest));
        let root_id = root.committed.visit;
        let tab = forest.tree_of(root_id).unwrap();
        load(&mut tree, go(C), C)?;
        tree.request(Act::Select(root_id), std::slice::from_ref(&root))?;
        let forest = tree.forest()?;
        tree.change(&forest, Change::Close(tab))?;
        assert!(!root.is_open(&tree.forest()?));
        assert!(!tree.pending());
        assert!(
            tree.select(&root.committed, Step::Switch, A.parse()?)
                .is_err()
        );
        assert_eq!(tree.location().unwrap().as_str(), C);
        Ok(())
    }

    #[test]
    fn only_a_cold_restore_reads_the_saved_scroll_for_its_visit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("tree.sqlite3");
        let mut tree = Tree::open(&path)?;
        load(&mut tree, go(A), A)?;
        let a = resident(&tree, 9);
        let visit = a.committed.visit;
        assert!(tree.record_scroll(120));
        assert!(!tree.record_scroll(720));
        load(&mut tree, go(B), B)?;
        assert!(tree.record_scroll(380));
        assert_eq!(
            tree.request(Act::Select(visit), &[a])?.unwrap().1,
            Target::Select {
                document: 9,
                step: Step::Switch
            }
        );
        assert_eq!(tree.missing_document()?, Target::Load { scroll: 720 });
        tree.failed();
        assert_eq!(
            tree.request(Act::Select(visit), &[])?,
            Some((A.parse()?, Target::Load { scroll: 720 }))
        );
        tree.commit(true, A.parse()?)?;
        assert!(tree.record_scroll(1250));
        drop(tree);
        let mut tree = Tree::open(&path)?;
        assert_eq!(
            tree.request(Act::Resume, &[])?,
            Some((A.parse()?, Target::Load { scroll: 1250 }))
        );
        Ok(())
    }

    #[test]
    fn deleting_a_restore_target_rejects_the_late_commit_but_keeps_the_visible_page() -> Result<()>
    {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        let a = tree.forest()?.current().unwrap();
        load(&mut tree, go(B), B)?;
        let url = tree.act(Act::Select(a))?.unwrap();
        tree.browser.delete_branch(a)?;
        assert_eq!(
            tree.forget(&[a].into()),
            Forgotten {
                pending: true,
                current: false
            }
        );
        assert!(tree.commit(true, url).is_err());
        assert_eq!(tree.location().unwrap().as_str(), B);
        assert!(tree.forest()?.visit(a).is_none());
        Ok(())
    }

    #[test]
    fn deleting_the_document_preserves_an_independent_root_load() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        let a = tree.forest()?.current().unwrap();
        let url = tree.act(go(B))?.unwrap();
        tree.browser.delete_branch(a)?;
        assert_eq!(
            tree.forget(&[a].into()),
            Forgotten {
                pending: false,
                current: true
            }
        );
        assert!(tree.location().is_none());
        tree.commit(true, url)?;
        assert_eq!(tree.location().unwrap().as_str(), B);
        Ok(())
    }

    #[test]
    fn a_page_changing_its_address_does_not_replace_the_saved_visit() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        let saved = tree.rows()?;
        let fragment = Url::parse(&format!("{A}#section"))?;
        tree.page_press();
        assert!(!tree.same_document(fragment.clone(), true)?);
        assert_eq!(tree.location(), Some(&fragment));
        tree.same_document(Url::parse("https://other.test/")?, false)?;
        assert_eq!(tree.location(), Some(&fragment));
        assert!(!tree.same_document(B.parse()?, true)?);
        assert_eq!(tree.rows()?, saved);
        load(&mut tree, Act::Reload, A)?;
        assert_eq!(tree.rows()?, saved);
        Ok(())
    }

    #[test]
    fn a_scripted_link_creates_a_child_only_for_a_new_history_entry_after_a_press() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        tree.page_press();
        assert!(!tree.same_document(B.parse()?, false)?);
        assert!(tree.same_document(C.parse()?, true)?);
        assert!(!tree.same_document(B.parse()?, true)?);
        let rows = tree.rows()?;
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[1].depth, rows[1].url.as_str()), (1, C));
        load(&mut tree, Act::Back, A)?;
        Ok(())
    }

    #[test]
    fn credentials_never_reach_the_saved_tree() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let address = "https://name:password@example.test/";
        assert!(tree.act(go(address)).is_err());
        assert!(tree.commit(false, address.parse()?).is_err());
        assert!(tree.rows()?.is_empty());
        Ok(())
    }

    #[test]
    fn restart_on_c_and_reopen_both_siblings_by_id() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("tree.sqlite3");
        let mut tree = Tree::open(&db)?;
        assert_eq!(tree.act(Act::Resume)?, None);
        load(&mut tree, go(A), A)?;
        tree.commit(false, B.parse()?)?;
        tree.title("Page B")?;
        load(&mut tree, Act::Back, A)?;
        tree.commit(false, C.parse()?)?;
        tree.title("Page C")?;
        let before = tree.rows()?;
        assert_eq!(
            before
                .iter()
                .map(|r| (r.url.as_str(), r.depth, r.current))
                .collect::<Vec<_>>(),
            [(A, 0, false), (B, 1, false), (C, 1, true)]
        );
        let (b, c) = (before[1].id, before[2].id);
        drop(tree);

        let mut tree = Tree::open(&db)?;
        load(&mut tree, Act::Resume, C)?;
        assert_eq!(tree.rows()?, before);
        load(&mut tree, Act::Select(b), B)?;
        let rows = tree.rows()?;
        assert!(rows[1].current);
        assert_eq!(rows[1].title, "Page B");
        assert_eq!(rows[2].title, "Page C");
        load(&mut tree, Act::Select(c), C)?;
        assert_eq!(tree.rows()?, before);
        Ok(())
    }

    #[test]
    fn forward_and_reload_reuse_the_latest_child() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        assert_eq!(tree.act(Act::Back)?, None);
        tree.commit(false, B.parse()?)?;
        load(&mut tree, Act::Back, A)?;
        let parent = tree.forest()?.current().unwrap();
        load(
            &mut tree,
            Act::Go(C.parse()?, NavigationTarget::ChildOf(parent)),
            C,
        )?;
        let before = tree.rows()?;
        load(&mut tree, Act::Back, A)?;
        load(&mut tree, Act::Forward, C)?;
        assert_eq!(tree.rows()?, before);
        assert_eq!(tree.act(Act::Forward)?, None);
        load(&mut tree, Act::Reload, C)?;
        assert_eq!(tree.rows()?, before);
        Ok(())
    }

    #[test]
    fn failed_load_keeps_the_committed_document() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go(A), A)?;
        tree.title("Page A")?;
        let before = tree.rows()?;
        let url = tree.act(go(B))?.unwrap();
        tree.title("Uncommitted")?;
        tree.failed();
        assert!(tree.commit(true, url).is_err());
        assert_eq!(tree.rows()?, before);
        tree.title("Updated A")?;
        tree.commit(false, C.parse()?)?;
        let rows = tree.rows()?;
        assert_eq!(rows[0].title, "Updated A");
        assert_eq!(rows[1].depth, 1);
        Ok(())
    }

    #[test]
    fn search_opens_a_separate_root_and_rows_follow_depth_first_order() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        load(&mut tree, go("example.test/a"), A)?;
        tree.commit(false, B.parse()?)?;
        load(&mut tree, Act::Back, A)?;
        tree.commit(false, C.parse()?)?;
        let b = tree.rows()?[1].id;
        load(&mut tree, Act::Select(b), B)?;
        tree.commit(false, "https://example.test/d".parse()?)?;
        let search = canopy::address::web_search("tree canopy");
        load(&mut tree, go("tree canopy"), search.as_str())?;
        let rows = tree.rows()?;
        assert_eq!(
            rows.iter()
                .map(|r| (r.url.path(), r.depth))
                .collect::<Vec<_>>(),
            [
                ("/a", 0),
                ("/b", 1),
                ("/d", 2),
                ("/c", 1),
                (search.path(), 0)
            ]
        );
        assert!(rows[4].current);
        assert_eq!(tree.act(Act::Back)?, None);
        Ok(())
    }
}
