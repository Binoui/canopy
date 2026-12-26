use super::local;
use canopy::{
    browser::{Browser, NamedSession, Standing, TreeId, VisitId, VisitState},
    forest::ForestProjection,
    layout::Layout,
};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::fs;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[cfg(test)]
mod tests;

const FILE: &str = "sidebar.json";
const SESSIONS: &str = "sessions.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Hide {
    Page,
    Branch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DropAt {
    Before,
    After,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Position {
    parent: Option<VisitId>,
    index: usize,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Organization {
    #[serde(skip)]
    preserve_original: bool,
    #[serde(skip)]
    preserve_sessions: bool,
    #[serde(skip)]
    pub(super) layout: Layout,
    labels: HashMap<VisitId, String>,
    hidden: HashMap<VisitId, Hide>,
    #[serde(skip_serializing_if = "HashSet::is_empty")]
    pub(super) closed: HashSet<VisitId>,
    #[serde(skip_serializing_if = "HashSet::is_empty")]
    folded: HashSet<VisitId>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    positions: HashMap<VisitId, Position>,
    tabs: HashMap<TreeId, Vec<VisitId>>,
    #[serde(skip_serializing_if = "HashSet::is_empty")]
    starts: HashSet<VisitId>,
}

#[derive(Default)]
pub(super) struct Column {
    pub rows: Vec<VisitId>,
}

impl Column {
    pub fn next(&self, current: Option<VisitId>) -> Option<VisitId> {
        let index = self.rows.iter().position(|&id| Some(id) == current);
        let next = index.map_or(0, |i| (i + 1) % self.rows.len());
        self.rows
            .get(next)
            .copied()
            .filter(|&id| Some(id) != current)
    }
}

pub(super) enum TabUpdate {
    Refresh,
    Arrival {
        previous: Option<VisitId>,
        id: VisitId,
    },
    Sessions(Vec<NamedSession>),
}

impl Organization {
    pub fn open(
        dir: &Path,
        browser: &mut Browser,
        forest: &ForestProjection,
    ) -> anyhow::Result<Self> {
        let mut sidebar = Self::load(dir);
        if sidebar.preserve_sessions
            && let Ok(entries) = local::load(dir, SESSIONS)
            && let Some(layout) = Layout::legacy(entries, forest)
        {
            browser.import_sessions(&layout.sessions())?;
            sidebar.layout = layout;
            sidebar.preserve_sessions = false;
            sidebar.save_layout(dir)?;
        }
        Ok(sidebar)
    }

    pub fn load(dir: &Path) -> Self {
        let mut sidebar = local::load(dir, FILE).unwrap_or_else(|_| Self {
            preserve_original: true,
            ..Self::default()
        });
        match local::load(dir, SESSIONS) {
            Ok(layout) => sidebar.layout = layout,
            Err(_) => sidebar.preserve_sessions = true,
        }
        sidebar
    }

    pub fn save(&mut self, dir: &Path) -> anyhow::Result<()> {
        let empty = self.labels.is_empty()
            && self.hidden.is_empty()
            && self.closed.is_empty()
            && self.folded.is_empty()
            && self.positions.is_empty()
            && self.tabs.is_empty()
            && self.starts.is_empty();
        local::save(
            dir,
            FILE,
            self.preserve_original,
            (!empty).then_some(&*self),
        )?;
        self.preserve_original = false;
        self.save_layout(dir)
    }

    fn save_layout(&mut self, dir: &Path) -> anyhow::Result<()> {
        local::save(
            dir,
            SESSIONS,
            self.preserve_sessions,
            (!self.layout.is_empty()).then_some(&self.layout),
        )?;
        self.preserve_sessions = false;
        Ok(())
    }

    pub fn label(&self, id: VisitId) -> Option<&str> {
        self.labels.get(&id).map(String::as_str)
    }

    pub fn matching_labels(&self, query: &str) -> Vec<VisitId> {
        if self.labels.is_empty() || query.is_empty() {
            return Vec::new();
        }
        let needle = query.to_lowercase();
        let mut ids: Vec<_> = self
            .labels
            .iter()
            .filter(|(_, name)| name.to_lowercase().contains(&needle))
            .map(|(&id, _)| id)
            .collect();
        ids.sort_by_cached_key(|id| std::cmp::Reverse(id.to_string()));
        ids
    }

    pub fn rename(&mut self, id: VisitId, label: &str) {
        let label = label.trim();
        if label.is_empty() {
            self.labels.remove(&id);
        } else {
            self.labels.insert(id, label.to_owned());
        }
    }

    pub fn hide(&mut self, id: VisitId, how: Hide) {
        self.hidden.insert(id, how);
    }

    pub fn restore(&mut self, tree: TreeId, id: VisitId) {
        self.hidden.remove(&id);
        self.arrive(tree, None, id);
    }

    pub fn hidden(&self, forest: &ForestProjection, tree: TreeId) -> Vec<(VisitId, Hide)> {
        if self.hidden.is_empty() {
            return Vec::new();
        }
        let mut entries: Vec<_> = self
            .hidden
            .iter()
            .filter(|(id, _)| {
                forest.tree_of(**id) == Some(tree)
                    && forest.is_drawn(**id)
                    && !self.closed.contains(*id)
            })
            .map(|(&id, &hide)| (id, hide))
            .collect();
        entries.sort_by_cached_key(|(id, _)| id.to_string());
        entries
    }

    pub fn tabs(&self, tree: TreeId) -> &[VisitId] {
        self.tabs.get(&tree).map_or(&[], Vec::as_slice)
    }

    pub fn starts_tab(&self, id: VisitId) -> bool {
        self.starts.contains(&id)
    }

    pub fn start_tab(&mut self, id: VisitId) {
        self.starts.insert(id);
    }

    pub fn branch_to_move(
        &self,
        forest: &ForestProjection,
        page: VisitId,
        to: Option<TreeId>,
    ) -> Option<VisitId> {
        let from = forest.tree_of(page)?;
        if Some(from) == to || page == from.root() || !self.visible_tabs(from).any(|id| id == page)
        {
            return None;
        }
        let mut head = page;
        for id in forest.path(page).into_iter().rev() {
            if id == from.root() || (id != page && self.tabs(from).contains(&id)) {
                break;
            }
            if self.starts_tab(id) || forest.visit(id)?.branch_start {
                head = id;
                break;
            }
        }
        let open = |tree| forest.tree(tree).is_some_and(|t| t.place.is_tab());
        let opened = |id| {
            forest
                .visit(id)
                .is_some_and(|v| v.state == VisitState::Opened)
        };
        let opened_in_branch = |id| forest.opened_descendant_count(id) + usize::from(opened(id));
        let valid = match to {
            Some(target) => {
                open(target) && opened(target.root()) && !forest.is_settled(target.root())
            }
            None => opened_in_branch(head) > 0,
        };
        (valid
            && open(from)
            && forest.is_drawn(head)
            && opened_in_branch(from.root()) > opened_in_branch(head))
        .then_some(head)
    }

    pub fn folded(&self, tree: TreeId) -> bool {
        self.folded.contains(&tree.root())
    }

    pub fn toggle_fold(&mut self, tree: TreeId) {
        if !self.folded.remove(&tree.root()) {
            self.folded.insert(tree.root());
        }
    }

    pub fn reveal(&mut self, tree: TreeId) {
        self.folded.remove(&tree.root());
        self.layout.reveal(tree);
    }

    pub fn reconcile(&mut self, forest: &ForestProjection) -> bool {
        let before = self.starts.len();
        self.starts.retain(|&id| forest.visit(id).is_some());
        let first_layout = self.layout.is_empty();
        let mut changed = self.layout.reconcile(forest) || before != self.starts.len();
        let folds = self.folded.len();
        self.folded.retain(|&id| forest.visit(id).is_some());
        changed |= folds != self.folded.len();
        let mut moved: HashMap<TreeId, Vec<VisitId>> = HashMap::new();
        self.tabs.retain(|&tree, tabs| {
            let mut seen = HashSet::new();
            let before = tabs.len();
            tabs.retain(|&id| {
                if !forest.is_drawn(id) || self.closed.contains(&id) || !seen.insert(id) {
                    return false;
                }
                if let Some(to) = forest.tree_of(id)
                    && to != tree
                {
                    moved.entry(to).or_default().push(id);
                    return false;
                }
                true
            });
            changed |= before != tabs.len() || tabs.is_empty();
            !tabs.is_empty()
        });
        for tree in forest.tabs() {
            if let Some(rows) = self.tabs.get_mut(&tree.id) {
                if let Some(incoming) = moved.remove(&tree.id) {
                    let mut existing: HashSet<_> = rows.iter().copied().collect();
                    rows.extend(incoming.into_iter().filter(|id| existing.insert(*id)));
                }
                if tree.waiting > rows.iter().filter(|&&id| forest.is_waiting(id)).count() {
                    let existing: HashSet<_> = rows.iter().copied().collect();
                    for (page, _) in forest.session_pages(tree.id) {
                        if forest.is_waiting(page.id)
                            && !existing.contains(&page.id)
                            && !self.closed.contains(&page.id)
                        {
                            self.starts.insert(page.id);
                            rows.push(page.id);
                            changed = true;
                        }
                    }
                }
                continue;
            }
            let mut rows = Vec::new();
            let mut hidden_branch = None;
            for (page, depth) in forest.session_pages(tree.id) {
                if hidden_branch.is_some_and(|parent| depth <= parent) || page.branch_start {
                    hidden_branch = None;
                }
                if self.hidden.get(&page.id) == Some(&Hide::Branch) {
                    hidden_branch.get_or_insert(depth);
                }
                if forest.is_drawn(page.id)
                    && !self.closed.contains(&page.id)
                    && (forest.standing(page.id).is_some_and(Standing::in_session)
                        || self.hidden.contains_key(&page.id))
                {
                    if hidden_branch.is_some() {
                        self.hidden.insert(page.id, Hide::Page);
                    }
                    if forest.is_waiting(page.id) {
                        self.starts.insert(page.id);
                    }
                    rows.push(page.id);
                }
            }
            rows.sort_by_key(|page| self.positions.get(page).map_or(usize::MAX, |p| p.index));
            self.tabs.insert(tree.id, rows);
            changed = true;
        }
        if first_layout {
            let current = forest.current().and_then(|id| forest.tree_of(id));
            for tree in forest.tabs() {
                if Some(tree.id) != current && self.visible_tabs(tree.id).nth(1).is_some() {
                    self.folded.insert(tree.id.root());
                }
            }
        }
        changed
    }

    pub fn arrive(&mut self, tree: TreeId, previous: Option<VisitId>, id: VisitId) -> bool {
        let rows = self.tabs.entry(tree).or_default();
        let reopened = self.closed.remove(&id);
        if rows.contains(&id) {
            return reopened;
        }
        if let Some(old) = previous
            && let Some(slot) = rows.iter_mut().find(|row| **row == old)
        {
            *slot = id;
            if let Some(hidden) = self.hidden.remove(&old) {
                self.hidden.insert(id, hidden);
            }
        } else {
            if previous.is_none() && !rows.is_empty() {
                self.starts.insert(id);
            }
            rows.push(id);
        }
        true
    }

    pub fn close(&mut self, tree: TreeId, id: VisitId) -> usize {
        self.closed.insert(id);
        let rows = self.tabs.entry(tree).or_default();
        let index = rows.iter().position(|&v| v == id).unwrap_or(rows.len());
        rows.retain(|&v| v != id);
        index
    }

    pub fn reopen(&mut self, tree: TreeId, id: VisitId, index: usize) {
        self.closed.remove(&id);
        let rows = self.tabs.entry(tree).or_default();
        if !rows.contains(&id) {
            rows.insert(index.min(rows.len()), id);
        }
    }

    pub fn visible_tabs(&self, tree: TreeId) -> impl Iterator<Item = VisitId> {
        self.tabs(tree)
            .iter()
            .copied()
            .filter(|id| !self.hidden.contains_key(id))
    }

    pub fn column(&self, tree: TreeId) -> Column {
        Column {
            rows: self.visible_tabs(tree).collect(),
        }
    }

    pub fn position_branch(&mut self, tree: TreeId, source: &[VisitId], row: VisitId, at: DropAt) {
        let Some(tabs) = self.tabs.get_mut(&tree) else {
            return;
        };
        let incoming: HashSet<_> = source.iter().copied().collect();
        let moved: Vec<_> = tabs.extract_if(.., |id| incoming.contains(id)).collect();
        let index = tabs
            .iter()
            .position(|&id| id == row)
            .map_or(tabs.len(), |i| i + usize::from(at == DropAt::After));
        tabs.splice(index..index, moved);
    }

    pub fn move_row(
        &mut self,
        forest: &ForestProjection,
        from: VisitId,
        to: VisitId,
        at: DropAt,
    ) -> bool {
        let Some(rows) = forest
            .tree_of(from)
            .and_then(|tree| self.tabs.get_mut(&tree))
        else {
            return false;
        };
        let Some(source) = rows.iter().position(|&id| id == from) else {
            return false;
        };
        if from == to || !rows.contains(&to) {
            return false;
        }
        rows.remove(source);
        let anchor = rows.iter().position(|&id| id == to).unwrap();
        rows.insert(anchor + usize::from(at == DropAt::After), from);
        true
    }
}
