use crate::{
    address::Address,
    tree::{Act, Tree},
};
use anyhow::Result;
use canopy::{
    address::{SearchEngine, SearchPreset},
    browser::{Bookmark, Browser, DeleteId, Deleted, Landing, NavigationTarget, TreeId},
    days::now_ms,
    forest::ForestProjection,
    palette::{Group, PaletteItem, PaletteScope, results},
    suggest::{self, Suggestion},
    views::{Continuation, continuations},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Scope {
    Search(PaletteScope),
    Branch(TreeId),
    History,
    Trees,
}

impl Scope {
    pub fn title(self) -> &'static str {
        match self {
            Self::Search(PaletteScope::NewTree) => "New tree",
            Self::Search(_) => "Search",
            Self::Branch(_) => "New branch",
            Self::History => "History",
            Self::Trees => "Open trees",
        }
    }

    pub fn directory(self) -> bool {
        matches!(self, Self::History | Self::Trees)
    }

    pub fn shortcut_target(self) -> NavigationTarget {
        match self {
            Self::Branch(tree) => NavigationTarget::Branch(tree),
            _ => NavigationTarget::Root,
        }
    }

    fn target(self) -> NavigationTarget {
        match self {
            Self::Search(PaletteScope::From(id)) => NavigationTarget::ChildOf(id),
            _ => self.shortcut_target(),
        }
    }
}

#[derive(Clone, Copy)]
pub enum HistoryAction {
    Delete(TreeId),
    Undo(DeleteId),
}

pub struct Palette {
    pub scope: Scope,
    pub address: Address,
    pub items: Vec<(Group, PaletteItem)>,
    pub index: usize,
    pub cards: Vec<Continuation>,
    pub suggested: Vec<Suggestion>,
    pub deleted: Option<Deleted>,
    pub history_error: Option<&'static str>,
}

impl Palette {
    pub fn new(scope: Scope, text: String) -> Self {
        Self {
            scope,
            address: Address::selected(text),
            items: vec![],
            index: 0,
            cards: vec![],
            suggested: vec![],
            deleted: None,
            history_error: None,
        }
    }

    pub fn start(&self) -> bool {
        !self.scope.directory() && self.address.text().trim().is_empty()
    }

    pub fn refresh(
        &mut self,
        browser: &Browser,
        forest: &ForestProjection,
        bookmarks: &[Bookmark],
        engine: &SearchEngine,
    ) -> Result<()> {
        let q = self.address.text().trim();
        if self.scope.directory() {
            let trees = if self.scope == Scope::Trees {
                forest.tabs()
            } else {
                forest.history()
            };
            let needle = q.to_lowercase();
            self.items = trees
                .iter()
                .filter(|t| {
                    t.title.to_lowercase().contains(&needle)
                        || t.root_host.to_lowercase().contains(&needle)
                        || t.matches_note(&needle)
                })
                .map(|t| (Group::Trees, PaletteItem::Tree(t.id)))
                .collect();
            self.index = if self.scope == Scope::History {
                self.index.min(self.items.len().saturating_sub(1))
            } else {
                0
            };
            return Ok(());
        }
        let scope = match self.scope {
            Scope::Search(s) => s,
            _ => PaletteScope::NewTree,
        };
        (self.items, self.index) = results(
            q,
            browser.search_pages_and_captures(q)?,
            browser.search_imported(q, 8)?,
            bookmarks,
            forest,
            scope,
            engine,
        );
        if self.start() {
            let now = now_ms();
            let devices = browser
                .sync_devices()?
                .into_iter()
                .map(|d| (d.id, d))
                .collect();
            self.cards = continuations(forest, &devices, now);
            self.suggested = suggest::rank(
                &suggest::Inputs {
                    forest,
                    bookmarks,
                    declined: &browser.declined()?,
                    arrivals: &browser.arrivals(forest, now - suggest::WINDOW)?,
                    chrome: &[],
                    left: forest.current().and_then(|v| forest.tree_of(v)),
                },
                now,
            )
            .into_iter()
            .filter(|s| !matches!(s, Suggestion::Path { .. }))
            .take(6)
            .collect();
        }
        Ok(())
    }

    pub fn history_action(&mut self, tree: &mut Tree, action: HistoryAction) -> Result<Landing> {
        if self.scope != Scope::History {
            return Ok(Landing::Unchanged);
        }
        match action {
            HistoryAction::Delete(id) => {
                if let Some(index) = self
                    .items
                    .iter()
                    .position(|(_, item)| *item == PaletteItem::Tree(id))
                    && let Some((deleted, landing)) = tree.delete_history(id)?
                {
                    self.deleted = Some(deleted);
                    self.index = index;
                    return Ok(landing);
                }
            }
            HistoryAction::Undo(id) => {
                if let Some(d) = &self.deleted
                    && d.id() == id
                {
                    let copies = tree.browser.undo_delete(d.id(), d)?;
                    if !copies.is_empty() {
                        self.deleted = None;
                    }
                }
            }
        }
        Ok(Landing::Unchanged)
    }

    pub fn step(&mut self, up: bool) {
        let n = self.items.len().max(1);
        self.index = (self.index + if up { n - 1 } else { 1 }) % n;
    }

    pub fn google(&self) -> Option<Act> {
        let q = self.address.text().trim();
        (!q.is_empty() && !self.scope.directory()).then(|| {
            Act::Go(
                SearchEngine::Preset(SearchPreset::Google).search_url(q),
                self.scope.target(),
            )
        })
    }

    pub fn action(&self, forest: &ForestProjection, item: &PaletteItem, alt: bool) -> Option<Act> {
        let scope = if alt {
            Scope::Search(PaletteScope::NewTree)
        } else {
            self.scope
        };
        let target = scope.target();
        let open = |id| {
            if alt || matches!(self.scope, Scope::Branch(_)) {
                Some(Act::Go(forest.visit(id)?.url.clone(), target))
            } else {
                Some(Act::Select(id))
            }
        };
        match item {
            PaletteItem::Tree(id) => open(forest.tree(*id)?.last_visit),
            PaletteItem::Page(id) => open(*id),
            PaletteItem::Go(url) | PaletteItem::WebSearch { url, .. } => {
                Some(Act::Go(url.clone(), target))
            }
            PaletteItem::Imported(p) => Some(Act::Go(p.url.clone(), target)),
            PaletteItem::Bookmark(b) => Some(Act::Go(b.url.clone(), scope.shortcut_target())),
            PaletteItem::Saved { .. } | PaletteItem::Suggestion(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{column::Column, tree::Change};
    use anyhow::Context;
    use std::path::Path;
    use url::Url;

    fn follow(tree: &mut Tree, act: Act) -> Result<()> {
        let url = tree.act(act)?.context("missing load")?;
        tree.commit(true, url)
    }

    fn root(tree: &mut Tree, url: &str) -> Result<TreeId> {
        follow(tree, Act::Go(url.parse()?, NavigationTarget::Root))?;
        let forest = tree.forest()?;
        Ok(forest.tree_of(forest.current().unwrap()).unwrap())
    }

    fn refresh(p: &mut Palette, tree: &Tree) -> Result<()> {
        p.refresh(
            &tree.browser,
            &tree.forest()?,
            &[],
            &SearchEngine::default(),
        )
    }

    #[test]
    fn history_deletes_the_whole_filtered_tree_and_undo_restores_it_closed() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let target = root(&mut tree, "https://jasmine.test/")?;
        tree.commit(false, "https://jasmine.test/flower".parse()?)?;
        let other = root(&mut tree, "https://other.test/")?;
        let open = root(&mut tree, "https://open.test/")?;
        tree.change(&tree.forest()?, Change::Close(other))?;
        tree.change(&tree.forest()?, Change::Close(target))?;
        let mut p = Palette::new(Scope::History, "jasmine".into());
        refresh(&mut p, &tree)?;
        assert_eq!(p.items.len(), 1);
        assert_eq!(tree.browser.search_pages_and_captures("jasmine")?.len(), 2);
        let pending = tree.act(Act::Select(target.root()))?.unwrap();
        assert_eq!(
            p.history_action(&mut tree, HistoryAction::Delete(target))?,
            Landing::Unchanged
        );
        assert!(!tree.pending());
        assert!(tree.commit(true, pending).is_err());
        refresh(&mut p, &tree)?;
        assert_eq!(p.address.text(), "jasmine");
        assert!(p.items.is_empty());
        assert!(
            tree.browser
                .search_pages_and_captures("jasmine")?
                .is_empty()
        );
        let forest = tree.forest()?;
        assert_eq!(forest.current(), Some(open.root()));
        assert_eq!(forest.history().len(), 1);
        assert_eq!(forest.history()[0].id, other);
        assert_eq!(tree.change(&forest, Change::Undo)?, Landing::Unchanged);
        p.address.insert("");
        refresh(&mut p, &tree)?;
        let undo = HistoryAction::Undo(p.deleted.as_ref().unwrap().id());
        p.history_action(&mut tree, undo)?;
        refresh(&mut p, &tree)?;
        assert!(p.deleted.is_none());
        let restored = tree.forest()?;
        assert_eq!(restored.current(), Some(open.root()));
        assert_eq!(restored.tabs().len(), 1);
        assert_eq!(restored.history().len(), 2);
        let copy = restored.history().iter().find(|t| t.id != other).unwrap();
        assert_ne!(copy.id, target);
        assert_eq!(copy.page_count, 2);
        assert_eq!(tree.browser.search_pages_and_captures("jasmine")?.len(), 2);
        Ok(())
    }

    #[test]
    fn stale_history_rows_preserve_both_undo_actions() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let first = root(&mut tree, "https://first.test/")?;
        let second = root(&mut tree, "https://second.test/")?;
        root(&mut tree, "https://open.test/")?;
        tree.change(&tree.forest()?, Change::Close(first))?;
        tree.change(&tree.forest()?, Change::Close(second))?;
        let mut p = Palette::new(Scope::History, String::new());
        refresh(&mut p, &tree)?;
        p.history_action(&mut tree, HistoryAction::Delete(first))?;
        refresh(&mut p, &tree)?;
        assert_eq!(p.index, 0);
        assert!(matches!(p.items[p.index].1, PaletteItem::Tree(t) if t == second));
        tree.change(&tree.forest()?, Change::Undo)?;
        assert!(tree.forest()?.tree(second).unwrap().place.is_tab());
        p.history_action(&mut tree, HistoryAction::Delete(second))?;
        let undo = HistoryAction::Undo(p.deleted.as_ref().unwrap().id());
        p.history_action(&mut tree, undo)?;
        let forest = tree.forest()?;
        assert!(forest.tree(second).unwrap().place.is_tab());
        assert_eq!(forest.history().len(), 1);
        assert_eq!(forest.history()[0].root_host, "first.test");
        Ok(())
    }

    #[test]
    fn only_a_visible_history_tree_can_replace_the_last_deletion() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let a = root(&mut tree, "https://alder.test/")?;
        let b = root(&mut tree, "https://birch.test/")?;
        tree.browser.set_tree_note(b, "woodland")?;
        tree.change(&tree.forest()?, Change::Close(a))?;
        tree.change(&tree.forest()?, Change::Close(b))?;
        let mut search = Palette::new(Scope::Search(PaletteScope::NewTree), "woodland".into());
        refresh(&mut search, &tree)?;
        assert!(search.items.contains(&(Group::Trees, PaletteItem::Tree(b))));
        search.history_action(&mut tree, HistoryAction::Delete(b))?;
        let mut p = Palette::new(Scope::History, "alder".into());
        refresh(&mut p, &tree)?;
        p.history_action(&mut tree, HistoryAction::Delete(a))?;
        let old = HistoryAction::Undo(p.deleted.as_ref().unwrap().id());
        p.history_action(&mut tree, HistoryAction::Delete(b))?;
        assert!(tree.forest()?.tree(b).is_some());
        p.address.insert("birch");
        refresh(&mut p, &tree)?;
        p.history_action(&mut tree, HistoryAction::Delete(b))?;
        p.history_action(&mut tree, old)?;
        assert!(tree.forest()?.history().is_empty());
        let latest = HistoryAction::Undo(p.deleted.as_ref().unwrap().id());
        p.history_action(&mut tree, latest)?;
        assert_eq!(tree.forest()?.history()[0].root_host, "birch.test");
        Ok(())
    }

    #[test]
    fn history_undo_can_retry_a_failed_restore() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("forest.sqlite3");
        let mut tree = Tree::open(&path)?;
        let target = root(&mut tree, "https://closed.test/")?;
        tree.change(&tree.forest()?, Change::Close(target))?;
        let mut p = Palette::new(Scope::History, String::new());
        refresh(&mut p, &tree)?;
        p.history_action(&mut tree, HistoryAction::Delete(target))?;
        let undo = HistoryAction::Undo(p.deleted.as_ref().unwrap().id());
        let db = rusqlite::Connection::open(path)?;
        db.execute_batch("CREATE TRIGGER reject_restore BEFORE INSERT ON visits BEGIN SELECT RAISE(ABORT,'refused'); END")?;
        assert!(p.history_action(&mut tree, undo).is_err());
        assert!(tree.forest()?.history().is_empty());
        db.execute_batch("DROP TRIGGER reject_restore")?;
        p.history_action(&mut tree, undo)?;
        assert_eq!(tree.forest()?.history().len(), 1);
        Ok(())
    }

    #[test]
    fn search_uses_the_saved_engine_and_shift_enter_still_uses_google() -> Result<()> {
        use canopy::address::{CustomSearchTemplate, SearchEngineStore};
        let profile = tempfile::tempdir()?;
        SearchEngineStore::load(profile.path()).set(SearchEngine::Custom(
            CustomSearchTemplate::parse("https://example.test/find?q=%s")?,
        ))?;
        let engine = SearchEngineStore::load(profile.path());
        let tree = Tree::open(Path::new(":memory:"))?;
        let forest = tree.forest()?;
        let mut p = Palette::new(Scope::Search(PaletteScope::NewTree), "ash & elm".into());
        p.refresh(&tree.browser, &forest, &[], engine.get())?;
        let Some(Act::Go(url, NavigationTarget::Root)) =
            p.action(&forest, &p.items[p.index].1, false)
        else {
            panic!("expected web search");
        };
        assert_eq!(url.as_str(), "https://example.test/find?q=ash%20%26%20elm");
        let Some(Act::Go(url, _)) = p.google() else {
            panic!("expected Google")
        };
        assert_eq!(url.host_str(), Some("www.google.com"));
        Ok(())
    }

    #[test]
    fn a_site_name_opens_home_without_reopening_a_closed_tree() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let page = Url::parse("https://www.reddit.com/r/gardening/")?;
        follow(&mut tree, Act::Go(page, NavigationTarget::Root))?;
        let closed = tree.forest()?.tabs()[0].id;
        follow(
            &mut tree,
            Act::Go(Url::parse("https://other.test/")?, NavigationTarget::Root),
        )?;
        tree.change(&tree.forest()?, Change::Close(closed))?;
        let forest = tree.forest()?;
        let parent = forest.current().unwrap();
        let mut p = Palette::new(Scope::Search(PaletteScope::From(parent)), "reddit".into());
        p.refresh(&tree.browser, &forest, &[], &SearchEngine::default())?;
        follow(
            &mut tree,
            p.action(&forest, &p.items[p.index].1, false).unwrap(),
        )?;
        let after = tree.forest()?;
        let opened = after.visit(after.current().unwrap()).unwrap();
        assert_eq!(opened.url.as_str(), "https://www.reddit.com/");
        assert_eq!(opened.parent, Some(parent));
        assert_eq!(after.history()[0].id, closed);
        Ok(())
    }

    #[test]
    fn search_reuses_a_visit_while_alt_and_branch_create_new_ones() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let root = Url::parse("https://example.test/")?;
        follow(&mut tree, Act::Go(root.clone(), NavigationTarget::Root))?;
        tree.title("Alder")?;
        let forest = tree.forest()?;
        let start = forest.current().unwrap();
        let id = forest.tree_of(start).unwrap();
        tree.commit(false, root.join("leaf")?)?;
        let forest = tree.forest()?;
        let mut p = Palette::new(
            Scope::Search(PaletteScope::From(forest.current().unwrap())),
            "Alder".into(),
        );
        p.refresh(&tree.browser, &forest, &[], &SearchEngine::default())?;
        let item = &p.items[p.index].1;
        follow(&mut tree, p.action(&forest, item, false).unwrap())?;
        let state = tree.forest()?;
        assert_eq!(state.current(), Some(start));
        assert_eq!(state.tabs()[0].page_count, 2);
        let branch = Palette::new(Scope::Branch(id), String::new());
        follow(&mut tree, branch.action(&state, item, false).unwrap())?;
        let state = tree.forest()?;
        let page = state.visit(state.current().unwrap()).unwrap();
        assert!(page.branch_start);
        assert_eq!(page.parent, Some(start));
        assert_eq!(page.navigation_parent(), None);
        follow(&mut tree, p.action(&state, item, true).unwrap())?;
        let state = tree.forest()?;
        assert_eq!(state.tabs().len(), 2);
        assert_eq!(state.tabs()[0].page_count, 3);
        assert_ne!(state.current(), Some(start));
        Ok(())
    }

    #[test]
    fn identical_tabs_resume_independently_after_the_last_tree_closes() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let url = Url::parse("https://example.test/")?;
        for _ in 0..2 {
            follow(&mut tree, Act::Go(url.clone(), NavigationTarget::Root))?;
        }
        let forest = tree.forest()?;
        let first = forest.tabs()[0].id;
        let second = forest.tabs()[1].id;
        assert_ne!(first, second);
        assert_eq!(
            tree.change(&forest, Change::Close(second))?,
            Landing::Restore(first.root())
        );
        follow(&mut tree, Act::Select(first.root()))?;
        assert_eq!(
            tree.change(&tree.forest()?, Change::Close(first))?,
            Landing::Start
        );
        assert!(tree.location().is_none());
        let state = tree.forest()?;
        assert!(state.tabs().is_empty());
        assert_eq!(state.history().len(), 2);
        assert_eq!(
            tree.change(&state, Change::Undo)?,
            Landing::Restore(first.root())
        );
        follow(&mut tree, Act::Select(first.root()))?;
        let state = tree.forest()?;
        assert_eq!(state.tabs()[0].id, first);
        assert_eq!(state.history()[0].id, second);
        Ok(())
    }

    #[test]
    fn compact_column_keeps_pinned_forks_and_whole_tree_is_local() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let root = Url::parse("https://example.test/")?;
        follow(&mut tree, Act::Go(root.clone(), NavigationTarget::Root))?;
        follow(&mut tree, Act::Go(root.clone(), NavigationTarget::Root))?;
        let id = tree.forest()?.tabs()[1].id;
        tree.commit(false, root.join("first")?)?;
        let leaf = tree.forest()?.current().unwrap();
        tree.change(&tree.forest()?, Change::PinPage(leaf))?;
        follow(&mut tree, Act::Back)?;
        tree.commit(false, root.join("second")?)?;
        tree.commit(false, root.join("third")?)?;
        let forest = tree.forest()?;
        let compact = Column::new(&forest, id, false, &tree.audible);
        assert_eq!(compact.hidden, 1);
        assert_eq!(
            compact.rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            [id.root(), leaf, forest.current().unwrap()]
        );
        assert_eq!(compact.rows.last().unwrap().skip, 1);
        let parent = forest
            .visit(forest.current().unwrap())
            .unwrap()
            .parent
            .unwrap();
        tree.audible.insert(parent);
        let playing = Column::new(&forest, id, false, &tree.audible);
        assert!(playing.rows.iter().any(|r| r.id == parent));
        let full = Column::new(&forest, id, true, &tree.audible);
        assert_eq!(full.rows.len(), 4);
        assert!(full.rows.iter().all(|r| forest.tree_of(r.id) == Some(id)));
        Ok(())
    }
}
