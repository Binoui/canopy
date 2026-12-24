use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{badge, tree_badge, ChromeEffect, Error, PageBadge, TreeBadge, Update, Views};
use crate::{
    browser::{tab_kind, PageInTree, Standing, TabKind, TreeId, VisitId},
    forest::{resting_visit, ForestProjection},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabGroup {
    pub tree: TreeBadge,
    pub rows: Vec<TabRow>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabRow {
    pub page: PageBadge,
    pub pinned: bool,
    pub waiting: bool,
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
}

#[derive(Default)]
pub(super) struct RemovedTabs {
    open: Vec<(PageInTree, usize)>,
    waiting_without_tab: Vec<PageInTree>,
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
        self.forest = None;
        self
    }

    /// Open tabs in tree order. A matching tree or session name includes every row.
    pub fn open_tabs(&mut self, query: &str) -> Result<Vec<TabGroup>, Error> {
        let forest = self.forest()?;
        let reading = self.shown_page().map(|(_, page)| page);
        let query = query.trim().to_lowercase();
        let mut groups = Vec::new();
        let mut matching = HashSet::new();
        if !query.is_empty() {
            for group in self.named_sessions()? {
                if group.title.to_lowercase().contains(&query) {
                    matching.extend(group.trees);
                }
            }
        }
        for tree in forest.tabs() {
            let all = query.is_empty()
                || matching.contains(&tree.id)
                || tree.title.to_lowercase().contains(&query);
            let mut rows = Vec::new();
            for &id in self.tabs.rows(tree.id) {
                let page = badge(forest.visit(id).expect("a tab belongs to its open tree"));
                if all
                    || page.name.to_lowercase().contains(&query)
                    || match tab_kind(&page.url) {
                        TabKind::Web => page.url.as_str().to_lowercase().contains(&query),
                        TabKind::Note => self.note_versions(id).is_ok_and(|versions| {
                            versions
                                .iter()
                                .any(|v| v.text.to_lowercase().contains(&query))
                        }),
                        TabKind::Image => false,
                    }
                {
                    rows.push(TabRow {
                        page,
                        pinned: forest.standing(id) == Some(Standing::Pinned),
                        waiting: forest.is_waiting(id),
                    });
                }
            }
            if !rows.is_empty() {
                groups.push(TabGroup {
                    tree: tree_badge(&forest, tree, reading),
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

    pub fn arrive(&mut self, forest: &ForestProjection, page: VisitId, arrival: Arrival) {
        let Some(tree) = forest.tree_of(page).filter(|_| forest.is_drawn(page)) else {
            return;
        };
        let rows = self.sessions.get_mut(&tree).expect("reconciled open tree");
        if rows.ordered.contains(&page) {
            return;
        }
        match arrival {
            Arrival::Add => rows.ordered.push(page),
            Arrival::Replace(previous) => {
                let Some(slot) = rows.ordered.iter_mut().find(|id| **id == previous) else {
                    return;
                };
                *slot = page;
            }
        }
        rows.waiting_without_tab.remove(&page);
        self.dirty = true;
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
    }

    pub fn reconcile(&mut self, forest: &ForestProjection) {
        for tree in forest.tabs() {
            let rows = self.sessions.entry(tree.id).or_default();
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
