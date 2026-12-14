use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use canopy::{
    browser::{
        BookmarkDraft, BranchBatch, Browser, Deleted, Document, ForestScope, Landing, Move,
        Navigation, NavigationTarget, Place, Sound, Standing, Step, TreeId, Visibility, VisitId,
        policy::{StartupPage, clicked_route, startup_choice},
    },
    forest::{ForestProjection, waiting::Waiting},
};
use url::Url;

pub struct Tree {
    pub browser: Browser,
    pub audible: HashSet<VisitId>,
    undo: Option<Closed>,
    navigation: Navigation,
    pending_scroll: Option<(Document, i64)>,
    press: Option<Instant>,
}

#[derive(Debug, PartialEq)]
pub struct Forgotten {
    pub pending: bool,
    pub current: bool,
}

pub struct LivePage {
    pub document: u32,
    pub committed: Document,
    pub site: Option<canopy::address::WebOrigin>,
    pub playing: bool,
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
    Back,
    Forward,
    Reload,
    Select(VisitId),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Select { document: u32, step: Step },
    Load { scroll: i64 },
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

enum Closed {
    Tree(TreeId, Option<VisitId>),
    Branch(BranchBatch, VisitId),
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
            Self::Note(_) => "Tree note",
        }
    }
}

pub enum Change {
    PinPage(VisitId),
    PinTree(TreeId),
    Bookmark,
    Close(TreeId),
    CloseBranch,
    Undo,
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.flush_scroll();
    }
}

impl Tree {
    pub fn open(db: &Path) -> Result<Self> {
        Ok(Self {
            browser: Browser::open(db)?,
            audible: HashSet::new(),
            undo: None,
            navigation: Navigation::default(),
            pending_scroll: None,
            press: None,
        })
    }

    pub fn request(&mut self, act: Act, live: &[LivePage]) -> Result<Option<(Url, Target)>> {
        self.flush_scroll();
        let fragment = match (&act, self.location()) {
            (Act::Go(url, NavigationTarget::Root), Some(page)) => {
                use url::Position::AfterQuery;
                url != page && url[..AfterQuery] == page[..AfterQuery]
            }
            _ => false,
        };
        self.press = None;
        let Self {
            browser,
            navigation,
            ..
        } = self;
        let mut step = Step::Switch;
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
            Act::Back => {
                let left = if navigation
                    .current
                    .as_ref()
                    .is_some_and(|doc| self.audible.contains(&doc.visit))
                {
                    Sound::Playing
                } else {
                    Sound::Silent
                };
                step = Step::Back { left };
                browser.back(navigation, left)
            }
            Act::Forward => {
                step = Step::Advance;
                let forest = browser.forest(ForestScope::Open)?;
                let Some(current) = forest.current() else {
                    return Ok(None);
                };
                browser
                    .forward(&forest, current)?
                    .map(|id| browser.forward_to(navigation, id))
                    .transpose()
            }
            Act::Reload => {
                step = Step::Reload;
                browser.reload(navigation)
            }
            Act::Select(id) => browser.restore(navigation, id).map(Some),
        }?;
        let Some(url) = url else {
            return Ok(None);
        };
        let target = match browser.requested_restore(navigation) {
            Some(visit) => match live.iter().find(|p| p.committed.visit == visit) {
                Some(page) if step != Step::Reload => Target::Select {
                    document: page.document,
                    step,
                },
                _ => self.cold_restore(visit)?,
            },
            None if fragment => Target::Fragment,
            None => Target::Load { scroll: 0 },
        };
        Ok(Some((url, target)))
    }

    fn cold_restore(&self, visit: VisitId) -> Result<Target> {
        let y = self.browser.scroll(visit)?.unwrap_or_default();
        Ok(Target::Load {
            scroll: y.clamp(0, 100_000_000),
        })
    }

    pub fn missing_document(&self) -> Result<Target> {
        let visit = self
            .browser
            .requested_restore(&self.navigation)
            .context("No visit to reopen.")?;
        self.cold_restore(visit)
    }

    #[cfg(test)]
    pub fn act(&mut self, act: Act) -> Result<Option<Url>> {
        Ok(self.request(act, &[])?.map(|(url, _)| url))
    }

    pub fn commit(&mut self, issued: bool, url: Url) -> Result<()> {
        self.flush_scroll();
        self.press = None;
        check_address(&url)?;
        let ticket = if issued {
            self.navigation
                .pending_ticket()
                .context("No pending navigation to commit.")?
        } else {
            self.navigation.native_request(url.clone())
        };
        self.navigation.started(ticket);
        ensure!(
            self.browser
                .commit_load(&mut self.navigation, ticket, url, Visibility::Selected)?,
            "The navigation ticket expired before commit."
        );
        Ok(())
    }

    pub fn failed(&mut self) {
        self.press = None;
        if let Some(ticket) = self.navigation.pending_ticket() {
            self.navigation.failed(ticket);
        }
    }

    pub fn forget(&mut self, removed: &HashSet<VisitId>) -> Forgotten {
        self.forget_if(|id| removed.contains(&id))
    }

    fn forget_if(&mut self, removed: impl Fn(VisitId) -> bool) -> Forgotten {
        let pending = self.navigation.pending_anchor().is_some_and(&removed);
        let current = self
            .navigation
            .current
            .as_ref()
            .is_some_and(|doc| removed(doc.visit));
        if pending {
            self.failed();
        }
        if current {
            self.press = None;
            self.navigation.current = None;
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
            Closed::Tree(tree, _) => deleted.holds(tree.root()),
            Closed::Branch(batch, page) => {
                deleted.holds(*page) || batch.heads().iter().any(|&head| deleted.holds(head))
            }
        });
        Ok(Some((deleted, landing)))
    }

    pub fn pending(&self) -> bool {
        self.navigation.pending_ticket().is_some()
    }

    pub fn current(&self) -> Option<&Document> {
        self.navigation.current.as_ref()
    }

    pub fn select(&mut self, page: &Document, step: Step, url: Url) -> Result<()> {
        ensure!(
            self.browser.requested_restore(&self.navigation) == Some(page.visit),
            "The live page no longer matches the requested visit."
        );
        check_address(&url)?;
        self.failed();
        let previous = self.navigation.current.replace(page.clone());
        if let Err(error) = self.browser.select_document(&self.navigation, page, step) {
            self.navigation.current = previous;
            return Err(error);
        }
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

    pub fn flush_scroll(&mut self) {
        if let Some((doc, y)) = self.pending_scroll.take() {
            let _ = self.browser.scroll_for_document(&self.navigation, &doc, y);
        }
    }

    pub fn location(&self) -> Option<&Url> {
        self.navigation.current.as_ref().map(|doc| &doc.page_url)
    }

    pub fn queue(&mut self, url: Url) -> Result<()> {
        if let Some(doc) = self.navigation.current.as_ref() {
            self.browser
                .queue_from_document(&self.navigation, doc, url, "")?;
        }
        Ok(())
    }

    pub fn page_press(&mut self) {
        self.press = Some(Instant::now());
    }

    pub fn same_document(&mut self, url: Url, added: bool) -> Result<bool> {
        self.flush_scroll();
        check_address(&url)?;
        if added
            && let Some(press) = self.press.take()
            && let Some(page) = self.location()
            && let Some(route) = clicked_route(press.elapsed(), false, page, url.as_str())
        {
            self.commit(false, route)?;
            return Ok(true);
        }
        self.navigation.same_document(url);
        Ok(false)
    }

    pub fn title(&mut self, title: &str) -> Result<()> {
        if let Some(doc) = &self.navigation.current {
            self.browser
                .title_for_document(&self.navigation, doc, title)?;
        }
        Ok(())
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

    pub fn change(&mut self, forest: &ForestProjection, action: Change) -> Result<Landing> {
        self.flush_scroll();
        let browser = &mut self.browser;
        let mut landing = Landing::Unchanged;
        match action {
            Change::Bookmark => {
                browser.toggle_current_bookmark()?;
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
                let here = forest.current().filter(|&v| forest.tree_of(v) == Some(id));
                landing = browser.place_tree(id, Move::History)?;
                if here.is_some() {
                    self.navigation.current = None;
                }
                if self
                    .navigation
                    .pending_anchor()
                    .is_some_and(|visit| forest.tree_of(visit) == Some(id))
                {
                    self.failed();
                }
                self.undo = Some(Closed::Tree(id, here));
            }
            Change::CloseBranch => {
                let Some(here) = forest.current() else {
                    return Ok(landing);
                };
                if let Some(head) = forest.closable_branch(&self.audible)
                    && let Some(put) = browser.put_away_branches(&[head])?
                {
                    self.forget(&put.affected);
                    landing = Waiting::of_at(forest, here)
                        .pages()
                        .iter()
                        .find(|p| forest.is_waiting(p.id) && !put.affected.contains(&p.id))
                        .map_or(put.landing, |p| Landing::Restore(p.id));
                    self.undo = Some(Closed::Branch(put.batch, here));
                }
            }
            Change::Undo => {
                match &self.undo {
                    Some(Closed::Tree(id, here)) => {
                        browser.place_tree(*id, Move::Open)?;
                        if let Some(page) = here {
                            let tree = forest.tree(*id).context("Tree no longer exists")?;
                            landing = Landing::Restore(if forest.tree_of(*page) == Some(*id) {
                                *page
                            } else {
                                tree.last_visit
                            });
                        }
                    }
                    Some(Closed::Branch(batch, page)) => {
                        let restored = browser.undo_put_away(batch)?;
                        if !restored.is_empty() {
                            landing = Landing::Restore(*page);
                        }
                    }
                    None => {}
                }
                self.undo = None;
            }
        }
        if landing == Landing::Start {
            self.press = None;
            self.navigation = Navigation::default();
        }
        Ok(landing)
    }
}

fn check_address(url: &Url) -> Result<()> {
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Remove the username and password from this address before saving it in history."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::column::Column;
    use canopy::address::{Destination, destination};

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
                .flat_map(|t| Column::new(&forest, t.id, true, &self.audible).rows)
                .map(|row| {
                    let v = forest.visit(row.id).unwrap();
                    Row {
                        id: row.id,
                        depth: row.depth,
                        title: v.label().to_owned(),
                        url: v.url.clone(),
                        current: forest.current() == Some(row.id),
                    }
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
            document,
            committed: tree.current().unwrap().clone(),
            playing: false,
            site: None,
        }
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
        let before = tree.forest()?;
        tree.change(&before, Change::CloseBranch)?;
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
