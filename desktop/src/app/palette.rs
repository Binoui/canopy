use crate::app::{
    address::Address,
    column::Organization,
    launcher,
    tree::{Act, HistoryTarget, Tree},
};
use anyhow::Result;
use canopy::{
    address::{SearchEngine, SearchPreset},
    browser::{Bookmark, Browser, DeleteId, Deleted, Landing, NavigationTarget, TreeId, VisitId},
    days::now_ms,
    forest::ForestProjection,
    palette::{Group, PaletteItem, PaletteScope, results},
    suggest,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Scope {
    Search(PaletteScope),
    Branch(TreeId),
    NewSession,
    InSession(TreeId),
    Pane(VisitId),
    Third(VisitId),
    Reference(VisitId),
    History,
    Trees,
}

impl Scope {
    fn is_launch_destination(self) -> bool {
        matches!(
            self,
            Self::Branch(_)
                | Self::NewSession
                | Self::InSession(_)
                | Self::Search(PaletteScope::NewTree)
        )
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Search(PaletteScope::NewTree)
            | Self::Branch(_)
            | Self::NewSession
            | Self::InSession(_)
            | Self::Pane(_) => "New page",
            Self::Search(_) => "Search",
            Self::Third(_) => "Add third pane",
            Self::Reference(_) => "Reference address",
            Self::History => "History",
            Self::Trees => "Find tabs",
        }
    }

    pub fn directory(self) -> bool {
        matches!(self, Self::History | Self::Trees)
    }

    pub fn target(self) -> NavigationTarget {
        match self {
            Self::Branch(tree) => NavigationTarget::Branch(tree),
            Self::Search(PaletteScope::From(parent))
            | Self::Pane(parent)
            | Self::Third(parent)
            | Self::Reference(parent) => NavigationTarget::ChildOf(parent),
            _ => NavigationTarget::Root,
        }
    }
}

#[derive(Clone, Copy)]
pub enum HistoryAction {
    Delete(HistoryTarget),
    Undo(DeleteId),
}

impl HistoryTarget {
    pub fn for_item(forest: &ForestProjection, item: &PaletteItem) -> Option<Self> {
        match item {
            PaletteItem::Tree(id) => Self::at(forest, id.root()),
            PaletteItem::Page(id) => Self::at(forest, *id).filter(|t| !matches!(t, Self::Tree(_))),
            _ => None,
        }
    }

    fn item(self) -> PaletteItem {
        match self {
            Self::Tree(id) => PaletteItem::Tree(id),
            Self::Page(_, id) | Self::Branch(_, id, _) => PaletteItem::Page(id),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Tree(_) => "Delete tree".into(),
            Self::Page(..) => "Delete page".into(),
            Self::Branch(_, _, pages) => format!("Delete branch ({pages} pages)"),
        }
    }

    pub fn feedback(self) -> &'static str {
        match self {
            Self::Tree(_) => "Tree deleted.",
            Self::Page(_, _) => "Page deleted.",
            Self::Branch(..) => "Branch deleted.",
        }
    }
}

pub(super) enum Presentation {
    Page,
    Arrange(Option<url::Url>),
    Quick,
    AllBookmarks(gpui::UniformListScrollHandle),
}

pub struct Palette {
    pub scope: Scope,
    pub address: Address,
    pub items: Vec<(Group, PaletteItem)>,
    pub index: usize,
    pub(super) presentation: Presentation,
    pub(super) launcher: Option<launcher::Layout>,
    pub expanded: Option<TreeId>,
    pub deleted: Option<(HistoryTarget, Deleted)>,
    pub history_error: Option<&'static str>,
}

impl Palette {
    pub fn new(scope: Scope, text: String) -> Self {
        Self {
            scope,
            address: Address::selected(text),
            items: vec![],
            index: 0,
            presentation: Presentation::Page,
            launcher: None,
            expanded: None,
            deleted: None,
            history_error: None,
        }
    }

    pub fn quick(&self) -> bool {
        matches!(
            self.presentation,
            Presentation::Quick | Presentation::AllBookmarks(_)
        )
    }

    pub fn launching(&self) -> bool {
        !self.quick() && self.scope.is_launch_destination()
    }

    pub fn switch_destination(&mut self, scope: Scope) -> bool {
        if !self.launching() || !scope.is_launch_destination() || self.scope == scope {
            return false;
        }
        self.scope = scope;
        true
    }

    pub(super) fn bookmark_scroll(&self) -> Option<&gpui::UniformListScrollHandle> {
        match &self.presentation {
            Presentation::AllBookmarks(scroll) if self.start() => Some(scroll),
            _ => None,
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
        organization: &Organization,
        preferences: &launcher::Preferences,
    ) -> Result<()> {
        let q = self.address.text().trim();
        if self.scope.directory() {
            self.refresh_directory(forest, Some(organization));
            if self.scope == Scope::Trees {
                for id in organization.matching_labels(self.address.text().trim()) {
                    if forest
                        .tree_of(id)
                        .and_then(|t| forest.tree(t))
                        .is_some_and(|t| t.place.is_tab())
                    {
                        self.items.push((Group::Forest, PaletteItem::Page(id)));
                    }
                }
            }
            return Ok(());
        }
        self.launcher = None;
        if self.start() {
            self.items.clear();
            self.index = 0;
            let now = now_ms();
            let layout = launcher::layout(
                bookmarks,
                &browser.arrivals(forest, now - suggest::WINDOW)?,
                &browser.declined()?,
                preferences,
                now,
            );
            if self.quick() {
                let all = matches!(self.presentation, Presentation::AllBookmarks(_));
                let shortcuts = layout.shortcuts.iter().flatten();
                let rest = layout.remaining.iter().filter(|_| all);
                self.items.extend(shortcuts.chain(rest).map(|&i| {
                    (
                        Group::Bookmarks,
                        PaletteItem::Bookmark(bookmarks[i].clone()),
                    )
                }));
            }
            self.launcher = Some(layout);
            return Ok(());
        }
        if matches!(self.presentation, Presentation::Arrange(_)) {
            self.presentation = Presentation::Page;
        }
        let scope = match self.scope {
            Scope::Search(s) => s,
            Scope::Pane(parent) | Scope::Third(parent) | Scope::Reference(parent) => {
                PaletteScope::From(parent)
            }
            _ => PaletteScope::NewTree,
        };
        let mut hits = browser.search_pages_and_captures(q)?;
        let matches = organization.matching_labels(q);
        if !matches.is_empty() {
            hits.retain(|h| h.capture_id.is_some() || !matches.contains(&h.visit));
            hits.splice(
                0..0,
                matches.into_iter().filter_map(|id| {
                    let v = forest.visit(id)?;
                    Some(canopy::browser::SearchHit {
                        visit: id,
                        title: organization.label(id)?.to_owned(),
                        excerpt: String::new(),
                        capture_id: None,
                        captured_at: None,
                        source: v.source.clone(),
                        state: v.state.clone(),
                    })
                }),
            );
        }
        (self.items, self.index) = results(
            q,
            hits,
            browser.search_imported(q, 8)?,
            bookmarks,
            forest,
            scope,
            engine,
        );
        if self.quick()
            && matches!(self.items.first(), Some((Group::Web, _)))
            && q.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && let Some(i) = self.items.iter().position(|(_, item)| {
                matches!(item, PaletteItem::Bookmark(b) if b.title.trim().eq_ignore_ascii_case(q))
            })
        {
            self.index = i;
        }
        Ok(())
    }

    pub(super) fn restrict_to_free_pages(
        &mut self,
        forest: &ForestProjection,
        parent: VisitId,
        peer: Option<VisitId>,
    ) {
        let tree = forest.tree_of(parent);
        let selected = self.items.get(self.index).cloned();
        self.items.retain(|(_, item)| match item {
            PaletteItem::Page(id) => {
                *id != parent && Some(*id) != peer && forest.tree_of(*id) == tree
            }
            PaletteItem::Saved { .. } | PaletteItem::Tree(_) => false,
            _ => true,
        });
        self.index = self
            .items
            .iter()
            .position(|row| Some(row) == selected.as_ref())
            .unwrap_or_default();
    }

    fn refresh_directory(&mut self, forest: &ForestProjection, sidebar: Option<&Organization>) {
        let history = self.scope == Scope::History;
        let trees = if history {
            forest.history()
        } else {
            forest.tabs()
        };
        let needle = self.address.text().trim().to_lowercase();
        let selected = self.items.get(self.index).cloned();
        self.items.clear();
        let mut fallback = if history && needle.is_empty() {
            self.index
        } else {
            0
        };
        let remote = if history { &[][..] } else { forest.elsewhere() };
        for t in trees.iter().chain(remote) {
            let summary = needle.is_empty()
                || t.title.to_lowercase().contains(&needle)
                || t.root_host.to_lowercase().contains(&needle)
                || t.matches_note(&needle)
                || (!history
                    && sidebar
                        .and_then(|o| o.layout.group(t.id))
                        .is_some_and(|group| group.title.to_lowercase().contains(&needle)));
            let start = self.items.len();
            let group = if !history && t.place.open_elsewhere().is_some() {
                Group::Elsewhere
            } else {
                Group::Trees
            };
            self.items.push((group, PaletteItem::Tree(t.id)));
            let expanded = self.expanded == Some(t.id);
            let mut first_match = None;
            if history && (expanded || !needle.is_empty()) {
                for (v, _) in forest.session_pages(t.id) {
                    let matched = !needle.is_empty()
                        && (v.title.to_lowercase().contains(&needle)
                            || v.url.as_str().to_lowercase().contains(&needle));
                    if matched {
                        first_match.get_or_insert(self.items.len());
                    }
                    if t.page_count > 1 && (expanded || matched) {
                        self.items.push((Group::Trees, PaletteItem::Page(v.id)));
                    }
                }
            }
            if !summary {
                match first_match {
                    None => self.items.truncate(start),
                    Some(i) if start == 0 && t.page_count > 1 => fallback = i,
                    _ => {}
                }
            }
        }
        self.index = selected
            .filter(|_| history)
            .and_then(|row| self.items.iter().position(|r| *r == row))
            .unwrap_or_else(|| fallback.min(self.items.len().saturating_sub(1)));
    }

    pub fn disclose(&mut self, forest: &ForestProjection, id: TreeId, expand: bool) {
        if self.scope == Scope::History
            && forest.tree(id).is_some_and(|t| t.page_count > 1)
            && let Some(i) = self
                .items
                .iter()
                .position(|(_, item)| *item == PaletteItem::Tree(id))
        {
            self.index = i;
            self.expanded = expand.then_some(id);
            self.refresh_directory(forest, None);
        }
    }

    pub fn history_action(&mut self, tree: &mut Tree, action: HistoryAction) -> Result<Landing> {
        if self.scope != Scope::History {
            return Ok(Landing::Unchanged);
        }
        match action {
            HistoryAction::Delete(target) => {
                if let Some(index) = self
                    .items
                    .iter()
                    .position(|(_, item)| *item == target.item())
                    && let Some((deleted, landing)) = tree.delete_history(target)?
                {
                    self.deleted = Some((target, deleted));
                    self.index = index;
                    return Ok(landing);
                }
            }
            HistoryAction::Undo(id) => {
                if let Some((_, d)) = &self.deleted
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
        let target = if alt {
            NavigationTarget::Root
        } else {
            self.scope.target()
        };
        let open = |id| {
            if (alt || self.launching())
                && canopy::browser::tab_kind(&forest.visit(id)?.url)
                    == canopy::browser::TabKind::Web
            {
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
            PaletteItem::Bookmark(b) => {
                let target = if self.quick() && matches!(self.scope, Scope::Search(_)) {
                    NavigationTarget::Root
                } else {
                    target
                };
                Some(Act::Go(b.url.clone(), target))
            }
            PaletteItem::Saved { .. } | PaletteItem::Suggestion(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tree::Change;
    use anyhow::Context;
    use canopy::browser::{Move, Slot, VisitId};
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
            &tree.browser.bookmarks()?,
            &SearchEngine::default(),
            &Organization::default(),
            &launcher::Preferences::default(),
        )
    }

    #[test]
    fn find_matches_members_of_a_folded_session_once() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let trains = root(&mut tree, "https://train.test/")?;
        let hotels = root(&mut tree, "https://hotel.test/")?;
        root(&mut tree, "https://unrelated.test/")?;
        let forest = tree.forest()?;
        let mut organization = Organization::default();
        organization.reconcile(&forest);
        organization
            .layout
            .create(&[trains, hotels], "Train trip".into());
        organization.layout.toggle(trains);
        let mut find = Palette::new(Scope::Trees, "TRAIN".into());
        find.refresh_directory(&forest, Some(&organization));
        assert_eq!(
            find.items,
            [
                (Group::Trees, PaletteItem::Tree(trains)),
                (Group::Trees, PaletteItem::Tree(hotels))
            ]
        );
        Ok(())
    }

    #[test]
    fn new_tree_starts_an_independent_page() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut p = Palette::new(
            Scope::Search(PaletteScope::NewTree),
            "https://garden.test/".into(),
        );
        assert_eq!(p.scope.title(), "New page");
        refresh(&mut p, &tree)?;
        let initial = p
            .action(&tree.forest()?, &p.items[p.index].1, false)
            .unwrap();
        follow(&mut tree, initial)?;
        let forest = tree.forest()?;
        let session = forest.tabs()[0].id;
        let mut p = Palette::new(
            Scope::Search(PaletteScope::NewTree),
            "https://orchard.test/".into(),
        );
        assert_eq!(p.scope.title(), "New page");
        refresh(&mut p, &tree)?;
        follow(
            &mut tree,
            p.action(&forest, &p.items[p.index].1, false).unwrap(),
        )?;
        let forest = tree.forest()?;
        let tab = forest.visit(forest.current().unwrap()).unwrap();
        assert_eq!(forest.tabs().len(), 2);
        assert_ne!(forest.tree_of(tab.id), Some(session));
        assert_eq!(tab.url.as_str(), "https://orchard.test/");
        assert!(!tab.branch_start);
        assert_eq!(tab.navigation_parent(), None);
        Ok(())
    }

    #[test]
    fn switching_destinations_keeps_the_query_and_selected_bookmark() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let session = root(&mut tree, "https://garden.test/")?;
        tree.browser
            .add_bookmark(canopy::browser::BookmarkDraft::from_input(
                "https://orchard.test/pears",
                "Pear varieties",
                None,
            )?)?;
        let forest = tree.forest()?;
        let tab = Scope::InSession(session);
        let mut p = Palette::new(tab, String::new());
        p.address.insert("Pear");
        refresh(&mut p, &tree)?;
        p.index = p
            .items
            .iter()
            .position(|(_, item)| matches!(item, PaletteItem::Bookmark(_)))
            .unwrap();
        for (scope, expected) in [
            (Scope::Search(PaletteScope::NewTree), NavigationTarget::Root),
            (Scope::Branch(session), NavigationTarget::Branch(session)),
            (Scope::NewSession, NavigationTarget::Root),
            (tab, NavigationTarget::Root),
        ] {
            assert!(p.switch_destination(scope));
            assert_eq!(p.address.text(), "Pear");
            assert_eq!(p.address.selection(), 4..4);
            assert!(matches!(p.action(&forest, &p.items[p.index].1, false),
                Some(Act::Go(url, target)) if url.path() == "/pears" && target == expected));
            assert!(matches!(p.google(), Some(Act::Go(_, target)) if target == expected));
        }
        assert!(matches!(
            p.action(&forest, &p.items[p.index].1, true),
            Some(Act::Go(_, NavigationTarget::Root))
        ));
        Ok(())
    }

    #[test]
    fn address_bar_opens_addresses_and_bookmarks_from_the_current_page() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let parent = root(&mut tree, "https://garden.test/")?.root();
        tree.browser
            .add_bookmark(canopy::browser::BookmarkDraft::from_input(
                "https://orchard.test/pears",
                "Pear varieties",
                None,
            )?)?;
        let forest = tree.forest()?;
        for query in ["https://orchard.test/pears", "Pear varieties"] {
            let mut p = Palette::new(Scope::Search(PaletteScope::From(parent)), query.into());
            refresh(&mut p, &tree)?;
            assert!(matches!(p.action(&forest, &p.items[p.index].1, false),
                Some(Act::Go(url, NavigationTarget::ChildOf(id))) if id == parent && url.path() == "/pears"));
        }
        Ok(())
    }

    #[test]
    fn quick_open_selects_visible_bookmarks_and_keeps_the_address_target() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let parent = root(&mut tree, "https://garden.test/")?.root();
        for name in ["lime", "fig", "mint", "plum", "pear", "berry", "apple"] {
            tree.browser
                .add_bookmark(canopy::browser::BookmarkDraft::from_input(
                    &format!("https://{name}.com/fruit"),
                    name,
                    None,
                )?)?;
        }
        let forest = tree.forest()?;
        let mut p = Palette::new(Scope::Search(PaletteScope::From(parent)), String::new());
        refresh(&mut p, &tree)?;
        assert!(p.items.is_empty());
        p.presentation = Presentation::Quick;
        refresh(&mut p, &tree)?;
        let shortcuts = p.items.clone();
        assert_eq!(shortcuts.len(), launcher::SLOTS);
        p.presentation = Presentation::AllBookmarks(gpui::UniformListScrollHandle::new());
        refresh(&mut p, &tree)?;
        assert!(p.items.starts_with(&shortcuts));
        assert_eq!(p.items.len(), 7);
        p.step(true);
        assert_eq!(p.index, 6);
        assert!(matches!(
            p.action(&forest, &p.items[p.index].1, false),
            Some(Act::Go(_, NavigationTarget::Root))
        ));

        p.address = Address::selected("Lime".into());
        refresh(&mut p, &tree)?;
        assert!(
            matches!(&p.items[p.index].1, PaletteItem::Bookmark(b) if b.url.path() == "/fruit")
        );
        p.address = Address::selected("https://lime.com/other".into());
        refresh(&mut p, &tree)?;
        assert!(matches!(p.action(&forest, &p.items[p.index].1, false),
            Some(Act::Go(url, NavigationTarget::ChildOf(id))) if id == parent && url.path() == "/other"));
        p.address = Address::default();
        refresh(&mut p, &tree)?;
        assert_eq!(p.items.len(), 7);
        assert_eq!(p.index, 0);
        Ok(())
    }

    fn fork(tree: &mut Tree) -> Result<(TreeId, VisitId, VisitId, VisitId)> {
        let id = root(tree, "https://garden.test/")?;
        tree.commit(false, "https://garden.test/sibling".parse()?)?;
        let sibling = tree.forest()?.current().unwrap();
        follow(tree, Act::Back)?;
        tree.commit(false, "https://garden.test/branch".parse()?)?;
        tree.title("Blackberry")?;
        let branch = tree.forest()?.current().unwrap();
        tree.commit(false, "https://garden.test/leaf".parse()?)?;
        let leaf = tree.forest()?.current().unwrap();
        Ok((id, sibling, branch, leaf))
    }

    #[test]
    fn page_nicknames_are_searchable_without_duplicating_a_title_match() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let (session, _, branch, _) = fork(&mut tree)?;
        let mut organization = Organization::default();
        organization.rename(branch, "Blackberry project");
        let forest = tree.forest()?;
        for scope in [
            Scope::Trees,
            Scope::Search(PaletteScope::From(session.root())),
        ] {
            for query in ["PROJECT", "blackberry"] {
                let mut palette = Palette::new(scope, query.to_owned());
                palette.refresh(
                    &tree.browser,
                    &forest,
                    &[],
                    &SearchEngine::default(),
                    &organization,
                    &launcher::Preferences::default(),
                )?;
                let item = PaletteItem::Page(branch);
                assert_eq!(
                    palette.items.iter().filter(|(_, row)| *row == item).count(),
                    1
                );
                assert_eq!(palette.items[palette.index].1, item);
            }
        }
        Ok(())
    }

    #[test]
    fn history_search_selects_the_exact_child_and_undo_restores_the_leaf_closed() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let (id, sibling, branch, leaf) = fork(&mut tree)?;
        tree.change(&tree.forest()?, Change::Close(id))?;
        let mut p = Palette::new(Scope::History, "/LEAF".into());
        refresh(&mut p, &tree)?;
        assert_eq!(p.items[p.index].1, PaletteItem::Page(leaf));
        let target = HistoryTarget::for_item(&tree.forest()?, &p.items[p.index].1).unwrap();
        assert_eq!(target.label(), "Delete page");
        p.history_action(&mut tree, HistoryAction::Delete(target))?;
        refresh(&mut p, &tree)?;
        assert_eq!(p.address.text(), "/LEAF");
        assert!(p.items.is_empty());
        let forest = tree.forest()?;
        assert!(forest.visit(leaf).is_none());
        assert_eq!(forest.tree_of(sibling), Some(id));
        assert_eq!(forest.history()[0].last_visit, branch);

        p.address.insert("bLaCkBeRrY");
        refresh(&mut p, &tree)?;
        assert_eq!(p.items[p.index].1, PaletteItem::Page(branch));
        let undo = HistoryAction::Undo(p.deleted.as_ref().unwrap().1.id());
        p.history_action(&mut tree, undo)?;
        refresh(&mut p, &tree)?;
        let forest = tree.forest()?;
        let restored = forest.history()[0].last_visit;
        assert_ne!(restored, leaf);
        assert_eq!(forest.visit(restored).unwrap().parent, Some(branch));
        assert_eq!(forest.visit(restored).unwrap().url.path(), "/leaf");
        assert!(forest.tabs().is_empty());
        follow(
            &mut tree,
            p.action(&forest, &p.items[p.index].1, false).unwrap(),
        )?;
        assert_eq!(tree.forest()?.current(), Some(branch));
        Ok(())
    }

    #[test]
    fn expanded_history_deletes_a_branch_and_reopens_at_the_surviving_ancestor() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let (id, sibling, branch, leaf) = fork(&mut tree)?;
        tree.change(&tree.forest()?, Change::Close(id))?;
        let mut p = Palette::new(Scope::History, String::new());
        refresh(&mut p, &tree)?;
        let forest = tree.forest()?;
        p.disclose(&forest, id, true);
        p.step(false);
        assert_eq!(p.items[p.index].1, PaletteItem::Page(id.root()));
        assert!(HistoryTarget::for_item(&forest, &p.items[p.index].1).is_none());
        let i = p
            .items
            .iter()
            .position(|(_, row)| *row == PaletteItem::Page(branch))
            .unwrap();
        assert_eq!(p.items[i + 1].1, PaletteItem::Page(leaf));
        let target = HistoryTarget::for_item(&forest, &p.items[i].1).unwrap();
        assert_eq!(target.label(), "Delete branch (2 pages)");
        p.history_action(&mut tree, HistoryAction::Delete(target))?;
        let forest = tree.forest()?;
        assert_eq!(forest.history()[0].page_count, 2);
        assert_eq!(forest.tree_of(sibling), Some(id));
        assert!(forest.visit(branch).is_none());
        assert!(forest.visit(leaf).is_none());
        assert_eq!(
            tree.change(&forest, Change::Undo)?,
            Landing::Restore(id.root())
        );
        Ok(())
    }

    #[test]
    fn undo_restores_the_closed_branch_and_its_last_visit_with_fresh_ids() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let (id, sibling, branch, leaf) = fork(&mut tree)?;
        tree.change(&tree.forest()?, Change::Close(id))?;
        let mut p = Palette::new(Scope::History, "blackberry".into());
        refresh(&mut p, &tree)?;
        let target = HistoryTarget::for_item(&tree.forest()?, &p.items[p.index].1).unwrap();
        p.history_action(&mut tree, HistoryAction::Delete(target))?;
        refresh(&mut p, &tree)?;
        assert!(p.items.is_empty());
        let undo = HistoryAction::Undo(p.deleted.as_ref().unwrap().1.id());
        p.history_action(&mut tree, undo)?;
        refresh(&mut p, &tree)?;
        let forest = tree.forest()?;
        let last = forest.history()[0].last_visit;
        let parent = forest.visit(last).unwrap().parent.unwrap();
        assert_ne!(last, leaf);
        assert_ne!(parent, branch);
        assert_eq!(forest.path(last), [id.root(), parent, last]);
        assert_eq!(forest.tree_of(sibling), Some(id));
        assert_eq!(p.items[p.index].1, PaletteItem::Page(parent));
        assert_eq!(tree.change(&forest, Change::Undo)?, Landing::Restore(last));
        Ok(())
    }

    #[test]
    fn history_rejects_hidden_reopened_saved_and_newly_branched_pages() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let (id, _, branch, leaf) = fork(&mut tree)?;
        let active = root(&mut tree, "https://other.test/")?;
        tree.change(&tree.forest()?, Change::Close(id))?;
        let mut p = Palette::new(Scope::History, String::new());
        refresh(&mut p, &tree)?;
        let forest = tree.forest()?;
        p.disclose(&forest, id, true);
        let delete = HistoryAction::Delete(
            HistoryTarget::for_item(&forest, &PaletteItem::Page(leaf)).unwrap(),
        );
        let delete_branch = HistoryAction::Delete(HistoryTarget::at(&forest, branch).unwrap());
        p.disclose(&forest, id, false);
        p.history_action(&mut tree, delete)?;
        assert!(tree.forest()?.visit(leaf).is_some());
        p.disclose(&forest, id, true);
        p.history_action(
            &mut tree,
            HistoryAction::Delete(HistoryTarget::Page(active, leaf)),
        )?;
        assert_eq!(tree.forest()?.tree_of(leaf), Some(id));
        tree.browser.place_tree(id, Move::Shelf(Slot::First))?;
        p.history_action(&mut tree, delete)?;
        assert!(tree.forest()?.visit(leaf).is_some());
        tree.browser.place_tree(id, Move::History)?;
        assert_eq!(
            tree.change(&tree.forest()?, Change::Undo)?,
            Landing::Unchanged
        );
        assert_eq!(tree.forest()?.current(), Some(active.root()));
        p.history_action(&mut tree, delete)?;
        follow(&mut tree, Act::Select(leaf))?;
        tree.commit(false, "https://garden.test/bud".parse()?)?;
        tree.change(&tree.forest()?, Change::Close(id))?;
        p.history_action(&mut tree, delete)?;
        assert_eq!(tree.forest()?.children(leaf).len(), 1);
        p.history_action(&mut tree, delete_branch)?;
        assert_eq!(tree.forest()?.descendant_count(branch), Some(2));
        assert!(p.deleted.is_none());
        Ok(())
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
        assert_eq!(p.items[p.index].1, PaletteItem::Tree(target));
        assert_eq!(p.items.len(), 3);
        assert_eq!(tree.browser.search_pages_and_captures("jasmine")?.len(), 2);
        let pending = tree.act(Act::Select(target.root()))?.unwrap();
        assert_eq!(
            p.history_action(
                &mut tree,
                HistoryAction::Delete(HistoryTarget::Tree(target))
            )?,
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
        let undo = HistoryAction::Undo(p.deleted.as_ref().unwrap().1.id());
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
        p.history_action(&mut tree, HistoryAction::Delete(HistoryTarget::Tree(first)))?;
        refresh(&mut p, &tree)?;
        assert_eq!(p.index, 0);
        assert!(matches!(p.items[p.index].1, PaletteItem::Tree(t) if t == second));
        tree.change(&tree.forest()?, Change::Undo)?;
        assert!(tree.forest()?.tree(second).unwrap().place.is_tab());
        p.history_action(
            &mut tree,
            HistoryAction::Delete(HistoryTarget::Tree(second)),
        )?;
        let undo = HistoryAction::Undo(p.deleted.as_ref().unwrap().1.id());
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
        search.history_action(&mut tree, HistoryAction::Delete(HistoryTarget::Tree(b)))?;
        let mut p = Palette::new(Scope::History, "alder".into());
        refresh(&mut p, &tree)?;
        p.history_action(&mut tree, HistoryAction::Delete(HistoryTarget::Tree(a)))?;
        let old = HistoryAction::Undo(p.deleted.as_ref().unwrap().1.id());
        p.history_action(&mut tree, HistoryAction::Delete(HistoryTarget::Tree(b)))?;
        assert!(tree.forest()?.tree(b).is_some());
        p.address.insert("birch");
        refresh(&mut p, &tree)?;
        p.history_action(&mut tree, HistoryAction::Delete(HistoryTarget::Tree(b)))?;
        p.history_action(&mut tree, old)?;
        assert!(tree.forest()?.history().is_empty());
        let latest = HistoryAction::Undo(p.deleted.as_ref().unwrap().1.id());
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
        p.history_action(
            &mut tree,
            HistoryAction::Delete(HistoryTarget::Tree(target)),
        )?;
        let undo = HistoryAction::Undo(p.deleted.as_ref().unwrap().1.id());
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
        p.refresh(
            &tree.browser,
            &forest,
            &[],
            engine.get(),
            &Organization::default(),
            &launcher::Preferences::default(),
        )?;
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
        p.refresh(
            &tree.browser,
            &forest,
            &[],
            &SearchEngine::default(),
            &Organization::default(),
            &launcher::Preferences::default(),
        )?;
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
        p.refresh(
            &tree.browser,
            &forest,
            &[],
            &SearchEngine::default(),
            &Organization::default(),
            &launcher::Preferences::default(),
        )?;
        let item = &p.items[p.index].1;
        follow(&mut tree, p.action(&forest, item, false).unwrap())?;
        let state = tree.forest()?;
        assert_eq!(state.current(), Some(start));
        assert_eq!(state.tabs()[0].page_count, 2);
        let branch = Palette::new(Scope::InSession(id), String::new());
        follow(&mut tree, branch.action(&state, item, false).unwrap())?;
        let state = tree.forest()?;
        let page = state.visit(state.current().unwrap()).unwrap();
        assert!(!page.branch_start);
        assert_eq!(page.parent, None);
        assert_eq!(page.navigation_parent(), None);
        follow(&mut tree, p.action(&state, item, true).unwrap())?;
        let state = tree.forest()?;
        assert_eq!(state.tabs().len(), 3);
        assert_eq!(state.tree(id).unwrap().page_count, 2);
        assert_ne!(state.current(), Some(start));
        let session = Palette::new(Scope::Search(PaletteScope::NewTree), String::new());
        follow(&mut tree, session.action(&state, item, false).unwrap())?;
        assert_eq!(tree.forest()?.tabs().len(), 4);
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
    fn adding_a_third_pane_skips_occupied_pages_and_other_trees() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let other = root(&mut tree, "https://another.test/")?;
        let (_, sibling, branch, leaf) = fork(&mut tree)?;
        let mut p = Palette::new(Scope::Third(leaf), String::new());
        p.items = [other.root(), leaf, sibling, branch]
            .into_iter()
            .map(|id| (Group::Trees, PaletteItem::Page(id)))
            .collect();
        p.index = 2;
        p.restrict_to_free_pages(&tree.forest()?, leaf, Some(branch));
        assert_eq!(p.index, 0);
        assert_eq!(p.items, [(Group::Trees, PaletteItem::Page(sibling))]);
        Ok(())
    }
}
