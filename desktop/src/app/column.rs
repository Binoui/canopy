use super::local;
use canopy::{
    browser::{Standing, TreeId, VisitId},
    forest::ForestProjection,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Hide {
    Page,
    Branch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DropAt {
    Before,
    Inside,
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
    labels: HashMap<VisitId, String>,
    hidden: HashMap<VisitId, Hide>,
    #[serde(skip_serializing_if = "HashSet::is_empty")]
    pub(super) closed: HashSet<VisitId>,
    folded: HashSet<VisitId>,
    positions: HashMap<VisitId, Position>,
}

#[derive(Default)]
pub(super) struct Outline {
    pub full: bool,
    pub revealed: HashSet<VisitId>,
}

#[derive(Debug)]
pub struct Line {
    pub id: VisitId,
    pub depth: usize,
    pub skipped: Vec<VisitId>,
    pub guides: u8,
    pub folded: bool,
    pub has_children: bool,
    pub descendants: usize,
}

impl Line {
    pub const MAX_INDENT: usize = 3;

    pub fn indent(&self) -> usize {
        self.depth.min(Self::MAX_INDENT)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Trail {
    Off,
    Branch,
    End,
    Through(usize),
}

#[derive(Default)]
pub struct Column {
    pub rows: Vec<Line>,
    pub hidden: usize,
    folded_into: HashMap<VisitId, usize>,
}

impl Column {
    pub fn trail(&self, focus: Option<VisitId>) -> Vec<Trail> {
        let mut trail = vec![Trail::Off; self.rows.len()];
        let Some(end) = focus.and_then(|id| {
            self.folded_into
                .get(&id)
                .copied()
                .or_else(|| self.rows.iter().position(|row| row.id == id))
        }) else {
            return trail;
        };
        let mut depth = self.rows[end].depth;
        trail[end] = Trail::End;
        for i in (0..end).rev() {
            if depth == 0 {
                break;
            }
            let row = &self.rows[i];
            if row.depth < depth {
                trail[i] = Trail::Branch;
                depth = row.depth;
            } else {
                trail[i] = Trail::Through(depth.min(Line::MAX_INDENT));
            }
        }
        trail
    }

    #[cfg(test)]
    pub fn new(
        forest: &ForestProjection,
        tree: TreeId,
        whole: bool,
        keep_visible: &HashSet<VisitId>,
    ) -> Self {
        Organization::default().column(forest, tree, whole, keep_visible)
    }
}

impl Organization {
    pub fn load(dir: &Path) -> Self {
        local::load(dir, FILE).unwrap_or_else(|_| Self {
            preserve_original: true,
            ..Self::default()
        })
    }

    pub fn save(&mut self, dir: &Path) -> anyhow::Result<()> {
        let empty = self.labels.is_empty()
            && self.hidden.is_empty()
            && self.closed.is_empty()
            && self.folded.is_empty()
            && self.positions.is_empty();
        local::save(
            dir,
            FILE,
            self.preserve_original,
            (!empty).then_some(&*self),
        )?;
        self.preserve_original = false;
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

    pub fn restore(&mut self, id: VisitId) {
        self.hidden.remove(&id);
    }

    pub fn hidden(&self, forest: &ForestProjection, tree: TreeId) -> Vec<(VisitId, Hide)> {
        if self.hidden.is_empty() {
            return Vec::new();
        }
        let mut entries: Vec<_> = self
            .hidden
            .iter()
            .filter(|(id, _)| forest.tree_of(**id) == Some(tree))
            .map(|(&id, &hide)| (id, hide))
            .collect();
        entries.sort_by_cached_key(|(id, _)| id.to_string());
        entries
    }

    pub fn toggle_fold(&mut self, id: VisitId) {
        if !self.folded.remove(&id) {
            self.folded.insert(id);
        }
    }

    fn parent(&self, forest: &ForestProjection, tree: TreeId, id: VisitId) -> Option<VisitId> {
        if let Some(position) = self.positions.get(&id)
            && position
                .parent
                .is_none_or(|parent| forest.tree_of(parent) == Some(tree))
        {
            return position.parent;
        }
        forest.visit(id)?.parent
    }

    pub fn can_move(
        &self,
        forest: &ForestProjection,
        from: VisitId,
        to: VisitId,
        _at: DropAt,
    ) -> bool {
        let Some(tree) = forest.tree_of(from) else {
            return false;
        };
        if forest.tree_of(to) != Some(tree) {
            return false;
        }
        let mut seen = HashSet::new();
        let mut cursor = Some(to);
        while let Some(id) = cursor {
            if id == from || !seen.insert(id) {
                return false;
            }
            cursor = self.parent(forest, tree, id);
        }
        true
    }

    fn children(
        &self,
        forest: &ForestProjection,
        tree: TreeId,
    ) -> HashMap<Option<VisitId>, Vec<VisitId>> {
        let mut children = HashMap::<_, Vec<_>>::new();
        for (page, _) in forest.session_pages(tree) {
            let parent = self.parent(forest, tree, page.id);
            children.entry(parent).or_default().push(page.id);
        }
        for (parent, siblings) in &mut children {
            siblings.sort_by_key(|id| {
                self.positions
                    .get(id)
                    .filter(|p| p.parent == *parent)
                    .map_or(usize::MAX, |p| p.index)
            });
        }
        children
    }

    pub fn move_row(
        &mut self,
        forest: &ForestProjection,
        from: VisitId,
        to: VisitId,
        at: DropAt,
    ) -> bool {
        if !self.can_move(forest, from, to, at) {
            return false;
        }
        let tree = forest.tree_of(to).unwrap();
        let parent = match at {
            DropAt::Inside => Some(to),
            DropAt::Before | DropAt::After => self.parent(forest, tree, to),
        };
        let mut siblings = self
            .children(forest, tree)
            .remove(&parent)
            .unwrap_or_default();
        siblings.retain(|&id| id != from);
        if at == DropAt::Inside {
            self.folded.remove(&to);
            siblings.push(from);
        } else {
            let anchor = siblings.iter().position(|&id| id == to).unwrap();
            siblings.insert(anchor + usize::from(at == DropAt::After), from);
        }
        // Only the destination needs an explicit order. Future children follow it in history order.
        for (index, id) in siblings.into_iter().enumerate() {
            self.positions.insert(id, Position { parent, index });
        }
        true
    }

    fn ordered(&self, forest: &ForestProjection, tree: TreeId) -> Vec<(VisitId, usize)> {
        let natural = || {
            forest
                .session_pages(tree)
                .map(|(page, depth)| (page.id, depth))
                .collect()
        };
        if self.positions.is_empty() {
            return natural();
        }
        let mut children = self.children(forest, tree);
        let mut stack: Vec<_> = children
            .remove(&None)
            .unwrap_or_default()
            .into_iter()
            .rev()
            .map(|id| (id, 0))
            .collect();
        let mut pages = Vec::new();
        while let Some((id, depth)) = stack.pop() {
            pages.push((id, depth));
            if let Some(group) = children.remove(&Some(id)) {
                stack.extend(group.into_iter().rev().map(|child| (child, depth + 1)));
            }
        }
        // A cycle in saved positions must never make history disappear.
        if !children.is_empty() {
            return natural();
        }
        pages
    }

    pub fn column(
        &self,
        forest: &ForestProjection,
        tree: TreeId,
        whole: bool,
        keep_visible: &HashSet<VisitId>,
    ) -> Column {
        struct Node {
            id: VisitId,
            parent: Option<usize>,
            keep: bool,
            forks: usize,
            descendants: usize,
            folded: bool,
            concealed: bool,
            depth: usize,
        }
        let mut nodes = Vec::new();
        let mut stack = Vec::new();
        let mut hidden_depth = None;
        for (id, depth) in self.ordered(forest, tree) {
            if hidden_depth.is_some_and(|level| depth > level) {
                continue;
            }
            hidden_depth = None;
            stack.truncate(depth);
            let parent = stack.last().copied().flatten();
            let visible = Some(id) == forest.current() || keep_visible.contains(&id);
            let hide = self.hidden.get(&id);
            if hide == Some(&Hide::Branch) {
                hidden_depth = Some(depth);
                continue;
            }
            if hide.is_some() || self.closed.contains(&id) || (!forest.is_drawn(id) && !visible) {
                stack.push(parent);
                continue;
            }
            nodes.push(Node {
                id,
                parent,
                keep: whole || visible || forest.standing(id).is_some_and(Standing::in_session),
                forks: 0,
                descendants: 0,
                folded: self.folded.contains(&id),
                concealed: false,
                depth: 0,
            });
            stack.push(Some(nodes.len() - 1));
        }
        for i in (0..nodes.len()).rev() {
            let (ancestors, rest) = nodes.split_at_mut(i);
            let node = &mut rest[0];
            node.folded &= node.descendants > 0;
            node.keep |= node.forks > 1 || node.folded;
            if let Some(parent) = node.parent {
                ancestors[parent].forks += usize::from(node.keep || node.descendants > 0);
                ancestors[parent].descendants += usize::from(node.keep) + node.descendants;
            }
        }
        let mut rows = Vec::new();
        let mut folded_into = HashMap::new();
        let mut hidden = 0;
        for i in 0..nodes.len() {
            let (ancestors, rest) = nodes.split_at_mut(i);
            let node = &mut rest[0];
            if let Some(parent) = node.parent {
                let p = &ancestors[parent];
                node.depth = p.depth + usize::from(p.keep);
                node.concealed = p.concealed || p.folded;
            }
            if node.concealed {
                if Some(node.id) == forest.current() || keep_visible.contains(&node.id) {
                    folded_into.insert(node.id, rows.len() - 1);
                }
                continue;
            }
            if node.keep {
                let mut skipped = Vec::new();
                let mut parent = node.parent;
                while let Some(p) = parent.map(|i| &ancestors[i]).filter(|p| !p.keep) {
                    skipped.push(p.id);
                    parent = p.parent;
                }
                rows.push(Line {
                    id: node.id,
                    depth: node.depth,
                    skipped,
                    guides: 0,
                    folded: node.folded,
                    has_children: node.descendants > 0,
                    descendants: node.descendants,
                });
            } else {
                hidden += 1;
            }
        }
        let mut guides = 0;
        for row in rows.iter_mut().rev() {
            let level = 1 << row.indent();
            row.guides = guides & (level * 2 - 1);
            guides &= level - 1;
            guides |= level;
        }
        Column {
            hidden,
            rows,
            folded_into,
        }
    }
}
