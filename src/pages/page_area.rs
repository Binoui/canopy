use crate::{
    browser::{PendingTarget, VisitId},
    forest::ForestProjection,
};

/// Whether the page viewport shows the current document or a loading veil for another tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PageArea {
    #[default]
    Current,
    Veiled(PendingTarget),
}

pub(super) struct Stage {
    pub(super) shown: Option<VisitId>,
    pub(super) heading: Option<PendingTarget>,
}

impl PageArea {
    pub fn visit(&self) -> Option<VisitId> {
        match self {
            Self::Veiled(PendingTarget::Visit(visit)) => Some(*visit),
            _ => None,
        }
    }

    pub fn is_veiled(&self) -> bool {
        matches!(self, Self::Veiled(_))
    }

    pub(super) fn of(stage: &Stage, forest: &ForestProjection) -> Self {
        let Some(target) = stage.heading.clone() else {
            return Self::Current;
        };
        let target_tree = match &target {
            PendingTarget::Visit(visit) => forest.tree_of(*visit),
            PendingTarget::NewTree(_) => None,
        };
        let shown_tree = stage.shown.and_then(|visit| forest.tree_of(visit));
        if target_tree.is_some() && target_tree == shown_tree {
            Self::Current
        } else {
            Self::Veiled(target)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Snapshot, Spot, TreeId, TreeState, Visit, VisitState};
    use url::Url;

    fn visit(id: VisitId, parent: Option<VisitId>, path: &str) -> Visit {
        Visit {
            id,
            parent,
            url: Url::parse(&format!("https://example.test/{path}")).unwrap(),
            title: path.to_owned(),
            state: VisitState::Opened,
            source: None,
            created_at: 1,
            opened_at: Some(1),
            dismissed_at: None,
            branch_settled_at: None,
            branch_start: false,
            later_at: None,
            seat: None,
        }
    }

    fn two_tree_forest() -> (ForestProjection, VisitId, VisitId, VisitId) {
        let a_root: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
        let a_child: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
        let b_root: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
        let snapshot = Snapshot {
            current: Some(a_root),
            visits: vec![
                visit(a_root, None, "a"),
                visit(a_child, Some(a_root), "a-child"),
                visit(b_root, None, "b"),
            ],
        };
        let trees = vec![
            TreeState {
                root: TreeId(a_root),
                name: None,
                spot: Spot::Tab {
                    pinned: false,
                    position: 0,
                },
                last_visit: a_root,
                last_event_at: None,
                note: None,
            },
            TreeState {
                root: TreeId(b_root),
                name: None,
                spot: Spot::Tab {
                    pinned: false,
                    position: 1,
                },
                last_visit: b_root,
                last_event_at: None,
                note: None,
            },
        ];
        let forest = ForestProjection::from_snapshot(snapshot, trees).unwrap();
        (forest, a_root, a_child, b_root)
    }

    #[test]
    fn current_when_heading_is_none() {
        let (forest, a_root, _, _) = two_tree_forest();
        let stage = Stage {
            shown: Some(a_root),
            heading: None,
        };
        assert_eq!(PageArea::of(&stage, &forest), PageArea::Current);
        assert!(!PageArea::of(&stage, &forest).is_veiled());
        assert_eq!(PageArea::of(&stage, &forest).visit(), None);
    }

    #[test]
    fn current_for_same_tree_visit() {
        let (forest, a_root, a_child, _) = two_tree_forest();
        let stage = Stage {
            shown: Some(a_root),
            heading: Some(PendingTarget::Visit(a_child)),
        };
        assert_eq!(PageArea::of(&stage, &forest), PageArea::Current);
    }

    #[test]
    fn veiled_for_cross_tree_visit() {
        let (forest, a_root, _, b_root) = two_tree_forest();
        let target = PendingTarget::Visit(b_root);
        let stage = Stage {
            shown: Some(a_root),
            heading: Some(target.clone()),
        };
        let area = PageArea::of(&stage, &forest);
        assert_eq!(area, PageArea::Veiled(target));
        assert!(area.is_veiled());
        assert_eq!(area.visit(), Some(b_root));
    }

    #[test]
    fn veiled_for_new_tree() {
        let (forest, a_root, _, _) = two_tree_forest();
        let url = Url::parse("https://example.test/new").unwrap();
        let target = PendingTarget::NewTree(url);
        let stage = Stage {
            shown: Some(a_root),
            heading: Some(target.clone()),
        };
        let area = PageArea::of(&stage, &forest);
        assert_eq!(area, PageArea::Veiled(target));
        assert!(area.is_veiled());
        assert_eq!(area.visit(), None);
    }

    #[test]
    fn veiled_when_nothing_shown_yet() {
        let (forest, a_root, _, _) = two_tree_forest();
        let target = PendingTarget::Visit(a_root);
        let stage = Stage {
            shown: None,
            heading: Some(target.clone()),
        };
        assert_eq!(PageArea::of(&stage, &forest), PageArea::Veiled(target));
    }

    #[test]
    fn veiled_for_unknown_visit() {
        let (forest, a_root, _, _) = two_tree_forest();
        let unknown: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
        let target = PendingTarget::Visit(unknown);
        let stage = Stage {
            shown: Some(a_root),
            heading: Some(target.clone()),
        };
        assert_eq!(PageArea::of(&stage, &forest), PageArea::Veiled(target));
    }
}
