use std::collections::HashSet;

use crate::{
    browser::{TreeId, VisitId},
    forest::ForestProjection,
};

/// Combines automatic background/retired muting with the user's own mute toggle.
/// A system-muted view stays silent even when the user unmutes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MuteState {
    system: bool,
    user: bool,
}

impl MuteState {
    pub(crate) fn system_muted(self) -> bool {
        self.system
    }

    pub(crate) fn effective(self) -> bool {
        self.system || self.user
    }

    pub(crate) fn set_system(&mut self, muted: bool) -> bool {
        self.system = muted;
        self.effective()
    }

    pub(crate) fn set_user(&mut self, muted: bool) -> bool {
        self.user = muted;
        self.effective()
    }
}

/// Tracks which pages and open trees the user chose to mute.
#[derive(Default)]
pub(crate) struct MutePolicy {
    visits: HashSet<VisitId>,
    trees: HashSet<TreeId>,
}

impl MutePolicy {
    pub(crate) fn is_visit_muted(&self, visit: VisitId, tree: Option<TreeId>) -> bool {
        self.visits.contains(&visit) || tree.is_some_and(|t| self.trees.contains(&t))
    }

    pub(crate) fn set_visit_muted(&mut self, visit: VisitId, tree: Option<TreeId>, muted: bool) {
        if muted {
            self.visits.insert(visit);
        } else {
            self.visits.remove(&visit);
            if let Some(tree) = tree {
                self.trees.remove(&tree);
            }
        }
    }

    pub(crate) fn set_tree_muted(&mut self, tree: TreeId, forest: &ForestProjection, muted: bool) {
        if muted {
            self.trees.insert(tree);
        } else {
            self.trees.remove(&tree);
            self.visits.retain(|&v| forest.tree_of(v) != Some(tree));
        }
    }

    pub(crate) fn clear_tree(&mut self, tree: TreeId, forest: &ForestProjection) {
        self.trees.remove(&tree);
        self.visits.retain(|&v| forest.tree_of(v) != Some(tree));
    }

    pub(crate) fn clear_matching(&mut self, predicate: impl Fn(VisitId) -> bool) {
        self.visits.retain(|&v| !predicate(v));
        self.trees.retain(|t| !predicate(t.root()));
    }

    pub(crate) fn muted_visits(&self) -> HashSet<VisitId> {
        self.visits.clone()
    }

    pub(crate) fn muted_trees(&self) -> HashSet<TreeId> {
        self.trees.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Snapshot, Spot, TreeState, Visit, VisitState};

    fn fixture() -> (ForestProjection, [VisitId; 3]) {
        let ids: [VisitId; 3] =
            std::array::from_fn(|_| ulid::Ulid::new().to_string().parse().unwrap());
        let visits = [
            (None, "https://example.org/a"),
            (Some(ids[0]), "https://example.org/b"),
            (None, "https://other.org/c"),
        ]
        .into_iter()
        .zip(ids)
        .map(|((parent, url), id)| Visit {
            id,
            parent,
            url: url::Url::parse(url).unwrap(),
            title: "Page".into(),
            created_at: 0,
            opened_at: Some(0),
            state: VisitState::Opened,
            dismissed_at: None,
            branch_settled_at: None,
            branch_start: false,
            later_at: None,
            seat: None,
            source: None,
        })
        .collect();
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[0]),
            },
            vec![
                TreeState {
                    root: TreeId(ids[0]),
                    last_visit: ids[0],
                    name: None,
                    spot: Spot::Tab {
                        pinned: false,
                        position: 0,
                    },
                    last_event_at: None,
                    note: None,
                },
                TreeState {
                    root: TreeId(ids[2]),
                    last_visit: ids[2],
                    name: None,
                    spot: Spot::Tab {
                        pinned: false,
                        position: 1,
                    },
                    last_event_at: None,
                    note: None,
                },
            ],
        )
        .unwrap();
        (forest, ids)
    }

    #[test]
    fn system_mute_always_wins_over_user_unmute_and_preserves_user_mute() {
        let mut mute = MuteState::default();
        assert!(!mute.effective());

        assert!(mute.set_system(true));
        assert!(mute.set_user(false));
        assert!(mute.effective());

        assert!(mute.set_user(true));
        assert!(mute.set_system(false));
        assert!(mute.user);
        assert!(!mute.system_muted());

        assert!(!mute.set_user(false));
        assert!(mute.set_system(true));
    }

    #[test]
    fn tree_and_visit_mutes_stay_consistent_and_clear_on_settle_or_delete() {
        let (forest, ids) = fixture();
        let tree_a = TreeId(ids[0]);
        let tree_b = TreeId(ids[2]);
        let mut policy = MutePolicy::default();

        policy.set_visit_muted(ids[0], Some(tree_a), true);
        assert!(policy.is_visit_muted(ids[0], Some(tree_a)));
        assert!(!policy.is_visit_muted(ids[1], Some(tree_a)));

        policy.set_tree_muted(tree_a, &forest, false);
        assert!(!policy.is_visit_muted(ids[0], Some(tree_a)));

        policy.set_tree_muted(tree_a, &forest, true);
        assert!(policy.is_visit_muted(ids[0], Some(tree_a)));
        assert!(policy.is_visit_muted(ids[1], Some(tree_a)));
        assert!(!policy.is_visit_muted(ids[2], Some(tree_b)));

        policy.set_visit_muted(ids[0], Some(tree_a), false);
        assert!(!policy.is_visit_muted(ids[0], Some(tree_a)));
        assert!(!policy.is_visit_muted(ids[1], Some(tree_a)));

        policy.set_tree_muted(tree_a, &forest, true);
        policy.set_visit_muted(ids[2], Some(tree_b), true);
        policy.clear_tree(tree_a, &forest);
        assert!(!policy.is_visit_muted(ids[0], Some(tree_a)));
        assert!(policy.is_visit_muted(ids[2], Some(tree_b)));

        policy.clear_matching(|v| v == ids[2]);
        assert!(!policy.is_visit_muted(ids[2], Some(tree_b)));
    }
}
