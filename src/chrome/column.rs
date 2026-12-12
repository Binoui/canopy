use std::collections::HashSet;

use super::ChromeFrame;
use crate::{
    browser::{Showings, TreeId, VisitId},
    forest::ForestProjection,
};

pub(super) struct ColumnTree {
    pub(super) tree: TreeId,
    pub(super) here: VisitId,
    pub(super) nodes: Vec<ColumnNode>,
    pub(super) preview: bool,
}

pub(super) struct ColumnNode {
    pub(super) id: VisitId,
    pub(super) depth: usize,
    pub(super) shown_rank: Option<u32>,
    pub(super) children: Vec<VisitId>,
    pub(super) put_away: Vec<PutAwayHead>,
}

pub(super) struct PutAwayHead {
    pub(super) id: VisitId,
    pub(super) depth: usize,
    pub(super) descendants: usize,
}

impl ColumnTree {
    pub(super) fn of(frame: &ChromeFrame) -> Option<Self> {
        Self::project(
            &frame.forest,
            &frame.shown,
            frame.reading.as_ref()?.here,
            false,
        )
    }

    pub(super) fn for_rest(frame: &ChromeFrame, rest: VisitId) -> Option<Self> {
        Self::project(&frame.forest, &frame.shown, rest, true)
    }

    fn project(
        forest: &ForestProjection,
        shown: &Showings,
        here: VisitId,
        preview: bool,
    ) -> Option<Self> {
        let reopened: HashSet<_> = if preview {
            forest.path(here).into_iter().collect()
        } else {
            HashSet::new()
        };
        let tree = forest.tree_of(here)?;
        let root = tree.root();
        let mut stack = vec![(root, None::<usize>, 0)];
        let mut nodes: Vec<ColumnNode> = Vec::new();
        let mut ranks = Vec::new();
        while let Some((id, parent, depth)) = stack.pop() {
            let visit = forest.visit(id).unwrap();
            let put_away = if preview {
                visit.branch_settled_at.is_some() && !reopened.contains(&id)
            } else {
                forest.is_settled(id)
            };
            if put_away {
                if let Some(parent) = parent.filter(|_| !preview) {
                    nodes[parent].put_away.push(PutAwayHead {
                        id,
                        depth,
                        descendants: count_descendants(forest, id),
                    });
                }
                continue;
            }
            let parent = if id == root || visit.dismissed_at.is_none() || (preview && id == here) {
                let index = nodes.len();
                if let Some(parent) = parent {
                    nodes[parent].children.push(id);
                }
                nodes.push(ColumnNode {
                    id,
                    depth,
                    shown_rank: None,
                    children: Vec::new(),
                    put_away: Vec::new(),
                });
                if let Some(rank) = shown.last_shown(id) {
                    ranks.push((rank, index));
                }
                Some(index)
            } else {
                parent
            };
            stack.extend(
                forest
                    .children(id)
                    .iter()
                    .rev()
                    .map(|&child| (child, parent, depth + 1)),
            );
        }
        ranks.sort_unstable();
        for ((_, index), rank) in ranks.into_iter().zip(0..) {
            nodes[index].shown_rank = Some(rank);
        }
        (!nodes.is_empty()).then_some(Self {
            tree,
            here,
            nodes,
            preview,
        })
    }
}

fn count_descendants(forest: &ForestProjection, id: VisitId) -> usize {
    let mut stack = forest.children(id).to_vec();
    let mut count = 0;
    while let Some(child) = stack.pop() {
        count += usize::from(
            forest
                .visit(child)
                .is_some_and(|visit| visit.dismissed_at.is_none()),
        );
        stack.extend_from_slice(forest.children(child));
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Snapshot, Spot, TreeState, Visit, VisitState};

    #[test]
    fn slice_keeps_creation_order_through_dismissed_ancestors_and_stops_at_put_away_heads() {
        let ids: [VisitId; 10] =
            std::array::from_fn(|i| ulid::Ulid::from(i as u128 + 1).to_string().parse().unwrap());
        let visits = [
            (None, true, false),
            (Some(0), true, false),
            (Some(0), false, false),
            (Some(2), false, true),
            (Some(1), false, false),
            (Some(3), false, false),
            (Some(4), false, false),
            (Some(0), false, false),
            (Some(5), true, false),
            (Some(1), false, true),
        ]
        .into_iter()
        .enumerate()
        .rev()
        .map(|(i, (parent, dismissed, settled))| Visit {
            id: ids[i],
            parent: parent.map(|p| ids[p]),
            title: format!("Page {i}"),
            url: url::Url::parse("https://example.org").unwrap(),
            created_at: i as i64,
            opened_at: (!dismissed).then_some(i as i64),
            dismissed_at: dismissed.then_some(i as i64),
            later_at: None,
            seat: None,
            branch_settled_at: settled.then_some(i as i64),
            branch_start: false,
            state: if dismissed {
                VisitState::Queued
            } else {
                VisitState::Opened
            },
            source: None,
        })
        .collect();
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[4]),
            },
            vec![TreeState {
                root: TreeId(ids[0]),
                spot: Spot::Tab {
                    position: 0,
                    pinned: false,
                },
                last_visit: ids[4],
                last_event_at: None,
                note: None,
                name: None,
            }],
        )
        .unwrap();
        let shown = Showings::default();
        let column = ColumnTree::project(&forest, &shown, ids[2], false).unwrap();
        assert_eq!(column.tree.root(), ids[0]);
        assert_eq!(
            column.here, ids[2],
            "follows the shown target even before commit"
        );
        assert_eq!(
            column.nodes.iter().map(|n| n.id).collect::<Vec<_>>(),
            [ids[0], ids[4], ids[6], ids[2], ids[7]]
        );
        assert_eq!(column.nodes[0].children, [ids[4], ids[2], ids[7]]);
        assert_eq!(
            column.nodes[1].depth, 2,
            "keeps the surviving page's actual depth"
        );
        assert_eq!(column.nodes[1].children, [ids[6]]);
        assert!(
            column.nodes[3].children.is_empty(),
            "put away heads and descendants have no regular row"
        );
        let heads = |row: usize| {
            column.nodes[row]
                .put_away
                .iter()
                .map(|head| (head.id, head.depth, head.descendants))
                .collect::<Vec<_>>()
        };
        assert_eq!(heads(0), [(ids[9], 2, 0)]);
        assert_eq!(heads(3), [(ids[3], 2, 1)]);
    }
}
