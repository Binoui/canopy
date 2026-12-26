//! The order and grouping of open trees in the side pane. Each device keeps its own.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{
    browser::{Browser, NamedSession, SessionId, TreeId},
    forest::ForestProjection,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Anchor {
    Tree(TreeId),
    Session(TreeId),
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Layout(Vec<Entry>);

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Entry {
    Tree(TreeId),
    Group(Group),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: SessionId,
    pub title: String,
    pub trees: Vec<TreeId>,
    pub folded: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LegacyEntry {
    Tree(TreeId),
    Group {
        title: String,
        trees: Vec<TreeId>,
        folded: bool,
    },
}

impl Entry {
    fn trees(&self) -> &[TreeId] {
        match self {
            Self::Tree(id) => std::slice::from_ref(id),
            Self::Group(group) => &group.trees,
        }
    }
}

impl Layout {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn legacy(entries: Vec<LegacyEntry>, forest: &ForestProjection) -> Option<Self> {
        let mut layout = Self::default();
        let mut seen = HashSet::new();
        for entry in entries {
            let entry = match entry {
                LegacyEntry::Tree(tree) => Entry::Tree(tree),
                LegacyEntry::Group {
                    title,
                    trees,
                    folded,
                } => {
                    if title.trim().is_empty() || trees.is_empty() {
                        return None;
                    }
                    Entry::Group(Group {
                        id: SessionId::fresh(),
                        title,
                        trees,
                        folded,
                    })
                }
            };
            if entry.trees().iter().any(|&tree| !seen.insert(tree)) {
                return None;
            }
            layout.0.push(entry);
        }
        layout.reconcile(forest);
        let has_groups = layout.groups().next().is_some();
        has_groups.then_some(layout)
    }

    fn groups(&self) -> impl Iterator<Item = &Group> {
        self.0.iter().filter_map(|entry| match entry {
            Entry::Tree(_) => None,
            Entry::Group(group) => Some(group),
        })
    }

    pub fn sessions(&self) -> Vec<NamedSession> {
        self.groups()
            .map(|group| NamedSession {
                id: group.id,
                title: group.title.clone(),
                trees: group.trees.clone(),
            })
            .collect()
    }

    fn membership(&self) -> HashMap<TreeId, (SessionId, &str)> {
        self.groups()
            .flat_map(|group| {
                group
                    .trees
                    .iter()
                    .map(move |&tree| (tree, (group.id, group.title.as_str())))
            })
            .collect()
    }

    pub fn update_sessions(&self, browser: &mut Browser, next: &Self) -> anyhow::Result<bool> {
        if self.membership() == next.membership() {
            return Ok(false);
        }
        browser.update_sessions(&self.sessions(), &next.sessions())?;
        Ok(true)
    }

    pub fn apply_sessions(&mut self, sessions: Vec<NamedSession>) -> bool {
        let mut positions = HashMap::new();
        let mut groups = HashMap::new();
        for (index, entry) in self.0.iter().enumerate() {
            if let Entry::Group(group) = entry {
                groups.insert(group.id, (index, group.folded));
            }
            for (offset, &tree) in entry.trees().iter().enumerate() {
                positions.insert(tree, (index, offset));
            }
        }

        let mut entries = Vec::new();
        for NamedSession {
            id,
            title,
            mut trees,
        } in sessions
        {
            let position = |tree: &TreeId| positions.get(tree).copied().unwrap_or((usize::MAX, 0));
            trees.sort_by_key(position);
            let Some(first) = trees.first() else { continue };
            let (slot, folded) = match groups.get(&id) {
                Some(&(index, folded)) => ((index, 0), folded),
                None => (position(first), false),
            };
            for tree in &trees {
                positions.remove(tree);
            }
            entries.push((
                slot,
                Entry::Group(Group {
                    id,
                    title,
                    trees,
                    folded,
                }),
            ));
        }
        entries.extend(
            positions
                .into_iter()
                .map(|(tree, slot)| (slot, Entry::Tree(tree))),
        );
        entries.sort_by_key(|(slot, _)| *slot);
        let next: Vec<_> = entries.into_iter().map(|(_, entry)| entry).collect();
        if self.0 == next {
            return false;
        }
        self.0 = next;
        true
    }

    fn retain(&mut self, mut keep: impl FnMut(TreeId) -> bool) -> bool {
        let before = self.0.len();
        let mut changed = false;
        self.0.retain_mut(|entry| match entry {
            Entry::Tree(id) => keep(*id),
            Entry::Group(group) => {
                let count = group.trees.len();
                group.trees.retain(|&id| keep(id));
                changed |= group.trees.len() != count;
                !group.trees.is_empty()
            }
        });
        changed || self.0.len() != before
    }

    pub fn reconcile(&mut self, forest: &ForestProjection) -> bool {
        self.reconcile_keeping(forest, |_| false)
    }

    /// Reconciles with a projection of the open trees alone. `keep` tells whether a tree it
    /// lacks is closed rather than gone, and so holds its place.
    pub fn reconcile_keeping(
        &mut self,
        forest: &ForestProjection,
        mut keep: impl FnMut(TreeId) -> bool,
    ) -> bool {
        let mut seen = HashSet::new();
        let mut changed =
            self.retain(|id| (forest.tree(id).is_some() || keep(id)) && seen.insert(id));
        for tree in forest.tabs() {
            if seen.insert(tree.id) {
                self.0.push(Entry::Tree(tree.id));
                changed = true;
            }
        }
        self.pins_first(forest) || changed
    }

    pub fn rows(&self, forest: &ForestProjection) -> Vec<Entry> {
        let mut visible = self.clone();
        visible.retain(|id| forest.tree(id).is_some_and(|tree| tree.place.is_tab()));
        visible.pins_first(forest);
        visible.0
    }

    fn pins_first(&mut self, forest: &ForestProjection) -> bool {
        let pinned = |&id: &TreeId| forest.tree(id).is_some_and(|tree| tree.place.pinned());
        let mut changed = false;
        for entry in &mut self.0 {
            if let Entry::Group(group) = entry {
                if !group.trees.is_sorted_by_key(|id| !pinned(id)) {
                    group.trees.sort_by_key(|id| !pinned(id));
                    changed = true;
                }
            }
        }
        let unpinned = |entry: &Entry| !entry.trees().iter().any(pinned);
        if !self.0.is_sorted_by_key(unpinned) {
            self.0.sort_by_key(unpinned);
            changed = true;
        }
        changed
    }

    fn index(&self, tree: TreeId) -> Option<usize> {
        self.0
            .iter()
            .position(|entry| entry.trees().contains(&tree))
    }

    pub fn session(&self, id: SessionId) -> Option<&Group> {
        self.groups().find(|group| group.id == id)
    }

    pub fn group(&self, tree: TreeId) -> Option<&Group> {
        match &self.0[self.index(tree)?] {
            Entry::Group(group) => Some(group),
            Entry::Tree(_) => None,
        }
    }

    fn group_mut(&mut self, member: TreeId) -> Option<&mut Group> {
        let index = self.index(member)?;
        match &mut self.0[index] {
            Entry::Group(group) => Some(group),
            Entry::Tree(_) => None,
        }
    }

    pub fn new_title(&self) -> String {
        let titles: HashSet<_> = self.groups().map(|group| group.title.as_str()).collect();
        let mut title = "New session".to_owned();
        let mut n = 2;
        while titles.contains(title.as_str()) {
            title = format!("New session {n}");
            n += 1;
        }
        title
    }

    pub fn create(&mut self, trees: &[TreeId], title: String) {
        let mut first = None;
        let mut members = Vec::new();
        for (index, entry) in self.0.iter().enumerate() {
            match entry {
                Entry::Tree(id) if trees.contains(id) => {
                    first.get_or_insert(index);
                    members.push(*id);
                }
                _ => {}
            }
        }
        let Some(first) = first else { return };
        self.0
            .retain(|entry| !matches!(entry, Entry::Tree(id) if trees.contains(id)));
        self.0.insert(
            first,
            Entry::Group(Group {
                id: SessionId::fresh(),
                title,
                trees: members,
                folded: false,
            }),
        );
    }

    pub fn rename(&mut self, member: TreeId, title: String) {
        if let Some(group) = self.group_mut(member) {
            group.title = title;
        }
    }

    pub fn toggle(&mut self, member: TreeId) {
        if let Some(group) = self.group_mut(member) {
            group.folded = !group.folded;
        }
    }

    pub fn reveal(&mut self, member: TreeId) {
        if let Some(group) = self.group_mut(member) {
            group.folded = false;
        }
    }

    pub fn ungroup(&mut self, member: TreeId) {
        let Some(index) = self.index(member) else {
            return;
        };
        if let Entry::Group(group) = &mut self.0[index] {
            let trees = std::mem::take(&mut group.trees);
            self.0
                .splice(index..=index, trees.into_iter().map(Entry::Tree));
        }
    }

    pub fn move_to(&mut self, tree: TreeId, destination: Option<TreeId>) {
        let Some(source) = self.index(tree) else {
            return;
        };
        if let Some(member) = destination {
            let Some(group) = self.group_mut(member) else {
                return;
            };
            if group.trees.contains(&tree) {
                return;
            }
            group.trees.push(tree);
        } else if matches!(self.0[source], Entry::Group(_)) {
            self.0.insert(source + 1, Entry::Tree(tree));
        } else {
            return;
        }

        self.remove_from(source, tree);
    }

    fn remove_from(&mut self, source: usize, tree: TreeId) {
        if let Entry::Group(group) = &mut self.0[source] {
            group.trees.retain(|&id| id != tree);
            if !group.trees.is_empty() {
                return;
            }
        }
        self.0.remove(source);
    }

    pub fn place(&mut self, tree: TreeId, anchor: Anchor, after: bool) {
        let target = match anchor {
            Anchor::Tree(id) if id == tree => return,
            Anchor::Session(id) if self.group(id).is_none() => return,
            Anchor::Tree(id) | Anchor::Session(id) => id,
        };
        let (Some(from), Some(to)) = (self.index(tree), self.index(target)) else {
            return;
        };

        match (anchor, &mut self.0[to]) {
            (Anchor::Tree(_), Entry::Group(group)) => {
                group.trees.retain(|&id| id != tree);
                let at = group.trees.iter().position(|&id| id == target).unwrap();
                group.trees.insert(at + usize::from(after), tree);
                if from != to {
                    self.remove_from(from, tree);
                }
            }
            _ => {
                let at = to + usize::from(after);
                self.0.insert(at, Entry::Tree(tree));
                self.remove_from(from + usize::from(at <= from), tree);
            }
        }
    }

    /// Moves a whole session next to another top-level entry.
    pub fn place_session(&mut self, member: TreeId, anchor: Anchor, after: bool) {
        let (Anchor::Tree(target) | Anchor::Session(target)) = anchor;
        let (Some(from), Some(to)) = (self.index(member), self.index(target)) else {
            return;
        };
        if from == to || !matches!(self.0[from], Entry::Group(_)) {
            return;
        }
        let entry = self.0.remove(from);
        let to = to - usize::from(from < to);
        self.0.insert(to + usize::from(after), entry);
    }

    pub fn join(&mut self, tree: TreeId, target: TreeId) {
        if tree == target || self.index(tree).is_none() || self.index(target).is_none() {
            return;
        }
        if self.group(target).is_some() {
            self.move_to(tree, Some(target));
            self.reveal(tree);
        } else {
            self.move_to(tree, None);
            self.create(&[tree, target], self.new_title());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry::*, *};
    use crate::browser::{ForestScope, Move};
    use std::path::Path;

    fn start() -> (Browser, ForestProjection, Layout, [TreeId; 4]) {
        let mut browser = Browser::open(Path::new(":memory:")).unwrap();
        let urls =
            ["a", "b", "c", "d"].map(|s| format!("https://example.test/{s}").parse().unwrap());
        browser.add_roots(&urls).unwrap();
        let forest = browser.forest(ForestScope::All).unwrap();
        let trees = std::array::from_fn(|i| forest.tabs()[i].id);
        let mut layout = Layout::default();
        assert!(layout.is_empty());
        assert!(layout.reconcile(&forest));
        (browser, forest, layout, trees)
    }

    fn session(id: SessionId, title: &str, trees: &[TreeId], folded: bool) -> Entry {
        Entry::Group(super::Group {
            id,
            title: title.into(),
            trees: trees.to_vec(),
            folded,
        })
    }

    #[test]
    fn shared_membership_keeps_local_order_and_folds_even_when_the_first_tree_leaves() {
        let (_, forest, mut layout, [a, b, c, d]) = start();
        layout.place(d, Anchor::Tree(b), false);
        layout.create(&[b, c, d], "Trip".into());
        layout.toggle(b);
        let id = layout.group(d).unwrap().id;
        let shared = NamedSession {
            id,
            title: "Routes".into(),
            trees: vec![c, b],
        };
        assert!(layout.apply_sessions(vec![shared.clone()]));
        assert_eq!(
            layout.rows(&forest),
            [Tree(a), session(id, "Routes", &[b, c], true), Tree(d)]
        );
        assert!(!layout.apply_sessions(vec![shared]));
        assert!(layout.apply_sessions(vec![]));
        assert_eq!(layout.rows(&forest), [Tree(a), Tree(b), Tree(c), Tree(d)]);
    }

    #[test]
    fn remote_groups_keep_closed_members_through_local_rename_and_undo() -> anyhow::Result<()> {
        let (mut browser, _, _, [a, b, c, d]) = start();
        let (closed, _) = browser.close_tab(b)?.unwrap();
        let forest = browser.forest(ForestScope::All)?;
        let mut layout = Layout::default();
        layout.reconcile(&forest);
        let shared = NamedSession {
            id: SessionId::fresh(),
            title: "Trip".into(),
            trees: vec![a, b],
        };
        browser.update_sessions(&[], std::slice::from_ref(&shared))?;
        layout.apply_sessions(browser.named_sessions()?);
        assert_eq!(
            layout.rows(&forest),
            [session(shared.id, "Trip", &[a], false), Tree(c), Tree(d)]
        );
        let mut next = layout.clone();
        next.toggle(a);
        next.place(b, Anchor::Tree(a), false);
        assert!(!layout.update_sessions(&mut browser, &next)?);
        next.rename(a, "Routes".into());
        next.move_to(c, Some(a));
        assert!(layout.update_sessions(&mut browser, &next)?);
        let groups = browser.named_sessions()?;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].id, shared.id);
        assert_eq!(groups[0].title, "Routes");
        assert_eq!(
            groups[0].trees.iter().copied().collect::<HashSet<_>>(),
            HashSet::from([a, b, c])
        );
        assert!(next.update_sessions(&mut browser, &layout)?);
        layout.apply_sessions(browser.named_sessions()?);
        assert!(browser.undo_close_tab(&closed)?);
        let forest = browser.forest(ForestScope::All)?;
        assert_eq!(
            layout.rows(&forest),
            [session(shared.id, "Trip", &[a, b], false), Tree(c), Tree(d)]
        );

        let mut ungrouped = layout.clone();
        ungrouped.ungroup(a);
        assert!(layout.update_sessions(&mut browser, &ungrouped)?);
        assert!(browser.named_sessions()?.is_empty());
        assert!(ungrouped.update_sessions(&mut browser, &layout)?);
        assert_eq!(browser.named_sessions()?[0].id, shared.id);
        Ok(())
    }

    #[test]
    fn groups_replace_the_first_selected_tree_in_sidebar_order() {
        let (_, forest, mut layout, [a, b, c, d]) = start();
        assert_eq!(layout.rows(&forest), [Tree(a), Tree(b), Tree(c), Tree(d)]);
        layout.place(d, Anchor::Tree(b), false);
        layout.create(&[c, d, d], "Work".into());
        let home = layout.group(c).unwrap().id;
        layout.create(&[d], "Nested".into());
        layout.rename(c, "Home".into());
        layout.toggle(d);
        assert_eq!(
            layout.rows(&forest),
            [Tree(a), session(home, "Home", &[d, c], true), Tree(b)]
        );
        layout.reveal(c);
        assert!(!layout.group(d).unwrap().folded);
        layout.ungroup(d);
        assert_eq!(layout.rows(&forest), [Tree(a), Tree(d), Tree(c), Tree(b)]);
    }

    #[test]
    fn tree_edges_move_only_the_dragged_member_between_containers() {
        let (_, forest, mut layout, [a, b, c, d]) = start();
        layout.create(&[a, b], "Work".into());
        let work = layout.group(a).unwrap().id;
        layout.create(&[c, d], "Home".into());
        let home = layout.group(c).unwrap().id;
        layout.place(b, Anchor::Tree(c), true);
        assert_eq!(
            layout.rows(&forest),
            [
                session(work, "Work", &[a], false),
                session(home, "Home", &[c, b, d], false)
            ]
        );
        layout.place(d, Anchor::Tree(c), false);
        layout.place(a, Anchor::Tree(b), true);
        assert_eq!(
            layout.rows(&forest),
            [session(home, "Home", &[d, c, b, a], false)]
        );
        layout.place(b, Anchor::Session(d), true);
        layout.place(d, Anchor::Tree(b), true);
        assert_eq!(
            layout.rows(&forest),
            [session(home, "Home", &[c, a], false), Tree(b), Tree(d)]
        );
        layout.place(b, Anchor::Tree(a), false);
        layout.place(b, Anchor::Tree(a), false);
        assert_eq!(
            layout.rows(&forest),
            [session(home, "Home", &[c, b, a], false), Tree(d)]
        );
    }

    #[test]
    fn session_edges_extract_even_the_member_identifying_the_session() {
        let (_, forest, mut layout, [a, b, c, d]) = start();
        layout.create(&[b, c], "Work".into());
        let work = layout.group(b).unwrap().id;
        layout.place(b, Anchor::Session(b), false);
        layout.place(d, Anchor::Session(c), false);
        assert_eq!(
            layout.rows(&forest),
            [
                Tree(a),
                Tree(b),
                Tree(d),
                session(work, "Work", &[c], false)
            ]
        );
        layout.place(c, Anchor::Session(c), true);
        assert_eq!(layout.rows(&forest), [Tree(a), Tree(b), Tree(d), Tree(c)]);
    }

    #[test]
    fn joining_a_standalone_tree_uses_sidebar_order_and_keeps_old_peers() {
        let (_, forest, mut layout, [a, b, c, d]) = start();
        layout.create(&[a, b], "Work".into());
        let work = layout.group(a).unwrap().id;
        layout.join(a, d);
        let first = layout.group(d).unwrap().id;
        assert_eq!(
            layout.rows(&forest),
            [
                session(work, "Work", &[b], false),
                session(first, "New session", &[a, d], false),
                Tree(c)
            ]
        );
        layout.ungroup(d);
        layout.join(c, a);
        let second = layout.group(c).unwrap().id;
        assert_ne!(first, second);
        assert_eq!(
            layout.rows(&forest),
            [
                session(work, "Work", &[b], false),
                session(second, "New session", &[a, c], false),
                Tree(d)
            ]
        );
    }

    #[test]
    fn default_titles_distinguish_new_sessions_in_the_move_menu() {
        let (_, forest, mut layout, [a, b, c, d]) = start();
        layout.join(a, b);
        layout.join(c, d);
        let first = layout.group(a).unwrap().id;
        let second = layout.group(c).unwrap().id;
        assert_ne!(first, second);
        assert_eq!(
            layout.rows(&forest),
            [
                session(first, "New session", &[a, b], false),
                session(second, "New session 2", &[c, d], false)
            ]
        );
    }

    #[test]
    fn joining_a_folded_session_appends_once_and_reveals_it() {
        let (_, forest, mut layout, [a, b, c, d]) = start();
        layout.create(&[a], "Work".into());
        layout.create(&[b, c], "Home".into());
        let home = layout.group(b).unwrap().id;
        layout.toggle(b);
        layout.join(a, b);
        layout.join(a, b);
        assert_eq!(
            layout.rows(&forest),
            [session(home, "Home", &[b, c, a], false), Tree(d)]
        );
    }

    #[test]
    fn self_and_stale_drops_leave_the_layout_unchanged() {
        let (_, forest, _, [a, b, c, missing]) = start();
        let mut layout = Layout(vec![
            session(SessionId::fresh(), "Work", &[a, b], true),
            Tree(c),
        ]);
        let before = layout.rows(&forest);
        layout.place(a, Anchor::Tree(a), true);
        layout.place(a, Anchor::Tree(missing), true);
        layout.place(a, Anchor::Session(c), false);
        layout.place(missing, Anchor::Tree(a), true);
        layout.join(a, a);
        layout.join(c, c);
        layout.join(a, missing);
        layout.join(missing, c);
        assert_eq!(layout.rows(&forest), before);
    }

    #[test]
    fn moving_keeps_singletons_and_releases_after_the_source() {
        let (_, forest, mut layout, [a, b, c, d]) = start();
        layout.create(&[a, b], "One".into());
        let one = layout.group(a).unwrap().id;
        layout.create(&[d], "Two".into());
        let two = layout.group(d).unwrap().id;
        layout.move_to(a, Some(c));
        layout.move_to(b, Some(d));
        layout.move_to(b, Some(d));
        layout.move_to(c, Some(a));
        layout.move_to(a, None);
        assert_eq!(
            layout.rows(&forest),
            [
                session(one, "One", &[c], false),
                Tree(a),
                session(two, "Two", &[d, b], false)
            ]
        );
        layout.move_to(c, Some(b));
        assert_eq!(
            layout.rows(&forest),
            [Tree(a), session(two, "Two", &[d, b, c], false)]
        );
    }

    #[test]
    fn closing_hides_members_until_reopened_and_deletion_removes_them() {
        let (mut browser, _, mut layout, [a, b, c, d]) = start();
        layout.create(&[a, c], "Read".into());
        let read = layout.group(a).unwrap().id;
        layout.toggle(c);
        let (closed, _) = browser.close_tab(a).unwrap().unwrap();
        let forest = browser.forest(ForestScope::All).unwrap();
        assert!(!layout.reconcile(&forest));
        assert_eq!(
            layout.rows(&forest),
            [session(read, "Read", &[c], true), Tree(b), Tree(d)]
        );
        browser.place_tree(c, Move::History).unwrap();
        let forest = browser.forest(ForestScope::All).unwrap();
        assert!(!layout.reconcile(&forest));
        assert_eq!(layout.rows(&forest), [Tree(b), Tree(d)]);
        let mut restored: Layout =
            serde_json::from_slice(&serde_json::to_vec(&layout).unwrap()).unwrap();
        assert!(browser.undo_close_tab(&closed).unwrap());
        browser.delete_trees(&[c]).unwrap();
        let forest = browser.forest(ForestScope::All).unwrap();
        assert!(restored.reconcile(&forest));
        assert!(restored.group(c).is_none());
        assert_eq!(
            restored.rows(&forest),
            [session(read, "Read", &[a], true), Tree(b), Tree(d)]
        );
        assert!(!restored.reconcile(&forest));
    }

    #[test]
    fn pins_lift_a_session_and_new_trees_append_without_losing_manual_order() {
        let (mut browser, _, mut layout, [a, b, c, d]) = start();
        layout.create(&[b, c], "Work".into());
        let work = layout.group(b).unwrap().id;
        layout.place(d, Anchor::Tree(a), false);
        browser.place_tree(c, Move::Pin(true)).unwrap();
        browser
            .add_roots(&["https://example.test/e".parse().unwrap()])
            .unwrap();
        let forest = browser.forest(ForestScope::All).unwrap();
        let e = forest.tabs().last().unwrap().id;
        assert!(layout.reconcile(&forest));
        assert_eq!(
            layout.rows(&forest),
            [
                session(work, "Work", &[c, b], false),
                Tree(d),
                Tree(a),
                Tree(e)
            ]
        );
        assert!(!layout.reconcile(&forest));
        browser.place_tree(a, Move::Pin(true)).unwrap();
        let forest = browser.forest(ForestScope::All).unwrap();
        assert!(layout.reconcile(&forest));
        layout.create(&[d, a], "Play".into());
        let play = layout.group(d).unwrap().id;
        assert_eq!(
            layout.rows(&forest),
            [
                session(work, "Work", &[c, b], false),
                session(play, "Play", &[a, d], false),
                Tree(e)
            ]
        );
    }

    #[test]
    fn reconciliation_keeps_only_the_first_copy_and_drops_empty_groups() {
        let (_, forest, _, [a, b, c, d]) = start();
        let work = SessionId::fresh();
        let mut layout = Layout(vec![
            Tree(a),
            session(work, "Work", &[b, a, b], false),
            session(SessionId::fresh(), "Empty", &[a], true),
            Tree(b),
        ]);
        assert!(layout.reconcile(&forest));
        assert_eq!(
            layout.rows(&forest),
            [
                Tree(a),
                session(work, "Work", &[b], false),
                Tree(c),
                Tree(d)
            ]
        );
        assert!(!layout.reconcile(&forest));
    }
}
