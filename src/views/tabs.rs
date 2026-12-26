use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{
    badge, pane::Pane, tree_badge, ChromeEffect, Error, PageBadge, TreeBadge, Update, Views,
};
use crate::{
    browser::{tab_kind, PageInTree, Standing, TabKind, TreeId, VisitId},
    forest::{resting_visit, ForestProjection},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabGroup {
    pub tree: TreeBadge,
    pub folded: bool,
    /// The tab the tree opens on.
    pub rest: VisitId,
    pub rows: Vec<TabRow>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabRow {
    pub page: PageBadge,
    pub pinned: bool,
    pub waiting: bool,
    /// The picture of an image tab, once this device has it.
    pub picture: Option<PathBuf>,
}

#[derive(Clone, Copy)]
pub(super) enum Arrival {
    Add,
    Replace(VisitId),
}

#[derive(Default, Deserialize, Serialize)]
struct Rows {
    ordered: Vec<VisitId>,
    waiting_without_tab: HashSet<VisitId>,
    /// The pages that began as a tab beside others. A tab moves with everything since.
    #[serde(default)]
    starts: HashSet<VisitId>,
}

#[derive(Default)]
pub(super) struct RemovedTabs {
    open: Vec<(PageInTree, usize)>,
    waiting_without_tab: Vec<PageInTree>,
    starts: Vec<PageInTree>,
}

#[derive(Default)]
pub(super) struct Tabs {
    sessions: HashMap<TreeId, Rows>,
    file: Option<PathBuf>,
    dirty: bool,
    save_failed: bool,
}

impl Views {
    pub fn with_tabs(mut self, data_dir: &Path) -> Self {
        let file = data_dir.join("tabs-v1.json");
        let sessions = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        self.tabs = Tabs {
            sessions,
            file: Some(file),
            ..Tabs::default()
        };
        self.pane = Pane::load(data_dir);
        self.forest = None;
        self
    }

    /// Open tabs in tree order. A matching tree or session name includes every row.
    pub(super) fn open_tabs(&mut self, query: &str) -> Result<Vec<TabGroup>, Error> {
        let forest = self.arranged()?;
        let reading = self.shown_page().map(|(_, page)| page);
        let query = query.trim().to_lowercase();
        let mut groups = Vec::new();
        for tree in forest.tabs() {
            let all = query.is_empty()
                || tree.custom_name && tree.title.to_lowercase().contains(&query)
                || self
                    .pane
                    .session(tree.id)
                    .is_some_and(|session| session.title.to_lowercase().contains(&query));
            let mut rows = Vec::new();
            for (index, &id) in self.tabs.rows(tree.id).iter().enumerate() {
                let page = badge(forest.visit(id).expect("a tab belongs to its open tree"));
                let page = self.pane.tab(&forest, tree, index == 0, page);
                let kind = tab_kind(&page.url);
                if all
                    || page.name.to_lowercase().contains(&query)
                    || match kind {
                        TabKind::Web => page.url.as_str().to_lowercase().contains(&query),
                        TabKind::Note => self.note_versions(id).is_ok_and(|versions| {
                            versions
                                .iter()
                                .any(|v| v.text.to_lowercase().contains(&query))
                        }),
                        TabKind::Image => false,
                    }
                {
                    let picture = match kind {
                        TabKind::Image => {
                            let image = self.browser.image_tab(id)?;
                            image.preview.or(image.original)
                        }
                        TabKind::Web | TabKind::Note => None,
                    };
                    rows.push(TabRow {
                        page,
                        pinned: forest.standing(id) == Some(Standing::Pinned),
                        waiting: forest.is_waiting(id),
                        picture,
                    });
                }
            }
            if !rows.is_empty() {
                groups.push(TabGroup {
                    tree: tree_badge(&forest, tree, reading),
                    folded: self.pane.folded(tree.id),
                    rest: self.tree_target(&forest, tree),
                    rows,
                });
            }
        }
        Ok(groups)
    }
}

impl Tabs {
    pub fn rows(&self, tree: TreeId) -> &[VisitId] {
        self.sessions.get(&tree).map_or(&[], |rows| &rows.ordered)
    }

    pub fn position(
        &self,
        forest: &ForestProjection,
        page: VisitId,
    ) -> Option<(PageInTree, usize)> {
        let tree = forest.tree_of(page)?;
        let index = self.rows(tree).iter().position(|&id| id == page)?;
        Some((PageInTree { tree, page }, index))
    }

    pub fn target(&self, forest: &ForestProjection, page: VisitId) -> Option<VisitId> {
        let rows = self.rows(forest.tree_of(page)?);
        if rows.contains(&page) {
            Some(page)
        } else {
            rows.first().copied()
        }
    }

    /// Whether the page got a tab of its own, not the place of another.
    pub fn arrive(&mut self, forest: &ForestProjection, page: VisitId, arrival: Arrival) -> bool {
        let Some(tree) = forest.tree_of(page).filter(|_| forest.is_drawn(page)) else {
            return false;
        };
        let rows = self.sessions.get_mut(&tree).expect("reconciled open tree");
        if rows.ordered.contains(&page) {
            return false;
        }
        let added = match arrival {
            Arrival::Add => {
                if !rows.ordered.is_empty() {
                    rows.starts.insert(page);
                }
                rows.ordered.push(page);
                true
            }
            Arrival::Replace(previous) => {
                let Some(slot) = rows.ordered.iter_mut().find(|id| **id == previous) else {
                    return false;
                };
                *slot = page;
                false
            }
        };
        rows.waiting_without_tab.remove(&page);
        self.dirty = true;
        added
    }

    /// Puts a tab beside another of its tree. The first tab stands for the tree and stays
    /// first.
    pub fn place(
        &mut self,
        forest: &ForestProjection,
        page: VisitId,
        beside: VisitId,
        after: bool,
    ) -> bool {
        let Some((at, from)) = self.position(forest, page) else {
            return false;
        };
        let rows = &mut self
            .sessions
            .get_mut(&at.tree)
            .expect("an open tab")
            .ordered;
        let Some(to) = rows.iter().position(|&id| id == beside) else {
            return false;
        };
        if from == 0 || from == to {
            return false;
        }
        rows.remove(from);
        let to = to - usize::from(from < to) + usize::from(after);
        rows.insert(to.max(1), page);
        self.dirty = true;
        true
    }

    /// The page a tab's branch began at: what moves when the tab goes to another tree.
    pub fn branch_head(&self, forest: &ForestProjection, page: VisitId) -> VisitId {
        let Some(rows) = forest
            .tree_of(page)
            .and_then(|tree| self.sessions.get(&tree))
        else {
            return page;
        };
        let path = forest.path(page);
        path.iter()
            .rev()
            .copied()
            .take_while(|&id| id != path[0] && (id == page || !rows.ordered.contains(&id)))
            .find(|&id| {
                rows.starts.contains(&id) || forest.visit(id).is_some_and(|v| v.branch_start)
            })
            .unwrap_or(page)
    }

    /// Remembers where a branch begins, to move it whole again.
    pub fn start(&mut self, tree: TreeId, head: VisitId) {
        self.dirty |= self.sessions.entry(tree).or_default().starts.insert(head);
    }

    /// Puts the tabs of a tree back in an earlier order. Tabs it lacks go last.
    pub fn reorder(&mut self, tree: TreeId, order: &[VisitId]) {
        if let Some(rows) = self.sessions.get_mut(&tree) {
            let place = |page: &VisitId| order.iter().position(|id| id == page);
            rows.ordered
                .sort_by_key(|page| place(page).unwrap_or(usize::MAX));
            self.dirty = true;
        }
    }

    pub fn defer_waiting_tab(&mut self, tree: TreeId, page: VisitId) {
        self.sessions
            .entry(tree)
            .or_default()
            .waiting_without_tab
            .insert(page);
        self.dirty = true;
    }

    pub fn remove(&mut self, at: PageInTree, index: usize, waiting: bool) {
        let rows = self.sessions.get_mut(&at.tree).expect("an open tab");
        rows.ordered.remove(index);
        if waiting {
            rows.waiting_without_tab.insert(at.page);
        }
        self.dirty = true;
    }

    pub fn reopen(&mut self, forest: &ForestProjection, at: PageInTree, index: usize) -> bool {
        if forest.tree_of(at.page) != Some(at.tree) || !forest.is_drawn(at.page) {
            return false;
        }
        let rows = self
            .sessions
            .get_mut(&at.tree)
            .expect("reconciled open tree");
        if rows.ordered.contains(&at.page) {
            return false;
        }
        rows.ordered.insert(index.min(rows.ordered.len()), at.page);
        rows.waiting_without_tab.remove(&at.page);
        self.dirty = true;
        true
    }

    pub fn take_matching(&mut self, matches: impl Fn(VisitId) -> bool) -> RemovedTabs {
        let mut removed = RemovedTabs::default();
        self.sessions.retain(|&tree, rows| {
            let mut index = 0;
            rows.ordered.retain(|&page| {
                let take = matches(page);
                if take {
                    removed.open.push((PageInTree { tree, page }, index));
                }
                index += 1;
                !take
            });
            rows.waiting_without_tab.retain(|&page| {
                let take = matches(page);
                if take {
                    removed.waiting_without_tab.push(PageInTree { tree, page });
                }
                !take
            });
            let starts = rows.starts.extract_if(|&page| matches(page));
            removed
                .starts
                .extend(starts.map(|page| PageInTree { tree, page }));
            !matches(tree.root())
        });
        self.dirty |= !removed.open.is_empty() || !removed.waiting_without_tab.is_empty();
        removed
    }

    pub fn restore(&mut self, removed: &RemovedTabs, copies: Option<&HashMap<VisitId, VisitId>>) {
        let restored = |at: PageInTree| match copies {
            None => Some(at),
            Some(ids) => Some(PageInTree {
                tree: ids
                    .get(&at.tree.root())
                    .copied()
                    .map(TreeId)
                    .unwrap_or(at.tree),
                page: *ids.get(&at.page)?,
            }),
        };
        for &(at, index) in &removed.open {
            let Some(at) = restored(at) else { continue };
            let rows = self.sessions.entry(at.tree).or_default();
            if !rows.ordered.contains(&at.page) {
                rows.ordered.insert(index.min(rows.ordered.len()), at.page);
                self.dirty = true;
            }
        }
        for &at in &removed.waiting_without_tab {
            if let Some(at) = restored(at) {
                self.defer_waiting_tab(at.tree, at.page);
            }
        }
        for &at in &removed.starts {
            if let Some(at) = restored(at) {
                self.start(at.tree, at.page);
            }
        }
    }

    /// Takes tabs along with their pages to another open tree.
    fn follow(&mut self, forest: &ForestProjection) {
        let mut arrived: HashMap<TreeId, Rows> = HashMap::new();
        for (&tree, rows) in &mut self.sessions {
            let to = |page: &VisitId| forest.tree_of(*page).filter(|&to| to != tree);
            for page in rows.ordered.extract_if(.., |page| to(page).is_some()) {
                let rows = arrived.entry(to(&page).unwrap()).or_default();
                rows.ordered.push(page);
            }
            for page in rows.starts.extract_if(|page| to(page).is_some()) {
                let rows = arrived.entry(to(&page).unwrap()).or_default();
                rows.starts.insert(page);
            }
            let waiting = &mut rows.waiting_without_tab;
            for page in waiting.extract_if(|page| to(page).is_some()) {
                let rows = arrived.entry(to(&page).unwrap()).or_default();
                rows.waiting_without_tab.insert(page);
            }
        }
        self.dirty |= !arrived.is_empty();
        for (tree, moved) in arrived {
            let rows = self.sessions.entry(tree).or_default();
            for page in moved.ordered {
                if !rows.ordered.contains(&page) {
                    rows.ordered.push(page);
                }
            }
            rows.starts.extend(moved.starts);
            rows.waiting_without_tab.extend(moved.waiting_without_tab);
        }
    }

    pub fn reconcile(&mut self, forest: &ForestProjection) {
        self.follow(forest);
        for tree in forest.tabs() {
            let rows = self.sessions.entry(tree.id).or_default();
            rows.starts
                .retain(|&id| forest.tree_of(id) == Some(tree.id));
            let before = rows.ordered.len() + rows.waiting_without_tab.len();
            let mut seen = HashSet::new();
            rows.ordered.retain(|&id| {
                forest.tree_of(id) == Some(tree.id) && forest.is_drawn(id) && seen.insert(id)
            });
            rows.waiting_without_tab.retain(|&id| {
                forest.tree_of(id) == Some(tree.id) && forest.is_waiting(id) && seen.insert(id)
            });
            self.dirty |= before != seen.len();

            let seed = rows.ordered.is_empty();
            if seed {
                let rest = resting_visit(
                    forest,
                    tree,
                    forest.current().filter(|&p| forest.is_drawn(p)),
                )
                .id;
                if forest.is_drawn(rest) {
                    rows.ordered.push(rest);
                    seen.insert(rest);
                    self.dirty = true;
                }
            }
            if tree.dot_count == 0 {
                continue;
            }
            let known_waiting = rows.waiting_without_tab.len()
                + rows
                    .ordered
                    .iter()
                    .filter(|&&id| forest.is_waiting(id))
                    .count();
            if seed || forest.tree_waiting(tree.id) > known_waiting {
                for (visit, _) in forest.session_pages(tree.id) {
                    if (forest.is_waiting(visit.id)
                        || seed && forest.standing(visit.id) == Some(Standing::Pinned))
                        && seen.insert(visit.id)
                    {
                        rows.starts.insert(visit.id);
                        rows.ordered.push(visit.id);
                        self.dirty = true;
                    }
                }
            }
        }
    }

    pub fn save(&mut self, update: &mut Update) {
        let Some(file) = &self.file else { return };
        if !self.dirty {
            return;
        }
        let bytes = serde_json::to_vec(&self.sessions).expect("tab IDs serialize as strings");
        if crate::atomic_file::write(file, bytes).is_ok() {
            self.dirty = false;
            self.save_failed = false;
        } else if !self.save_failed {
            self.save_failed = true;
            update
                .chrome
                .push(ChromeEffect::Notice("Could not save open tabs.".into()));
        }
    }
}
