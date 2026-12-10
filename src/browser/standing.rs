use anyhow::{bail, Context, Result};
use url::Url;

use super::{Landing, Showings, TreeId, Visit, VisitId, VisitState};
use crate::forest::ForestProjection;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PageInTree {
    pub tree: TreeId,
    pub page: VisitId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sound {
    Silent,
    Playing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Advance,
    Back { left: Sound },
    Switch,
    Reload,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionVerb {
    Pin(PageInTree),
    Unpin(PageInTree),
    Archive(PageInTree),
}

impl SessionVerb {
    pub const fn target(self) -> PageInTree {
        match self {
            Self::Pin(target) | Self::Unpin(target) | Self::Archive(target) => target,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ReturnedTab {
    pub(crate) pinned: bool,
    pub(crate) next_in_group: Option<TreeId>,
}

/// What one `SessionVerb::Archive` changed, recorded inside its transaction so Undo
/// reverses only the state this archive wrote.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ArchiveReceipt {
    pub(crate) target: PageInTree,
    pub(crate) cleared_seat: Option<SeatMark>,
    pub(crate) dismissed_at: Option<i64>,
    pub(crate) last_visit: Option<(VisitId, VisitId)>,
    pub(crate) tree_put_away: Option<ReturnedTab>,
    pub(crate) was_current: bool,
}

impl ArchiveReceipt {
    pub const fn page(self) -> VisitId {
        self.target.page
    }

    pub const fn tree(self) -> TreeId {
        self.target.tree
    }

    pub const fn tree_put_away(&self) -> bool {
        self.tree_put_away.is_some()
    }

    pub fn remap(&mut self, copies: &std::collections::HashMap<VisitId, VisitId>) {
        if let Some(&copy) = copies.get(&self.target.page) {
            self.target.page = copy;
        }
        if let Some(&copy) = copies.get(&self.target.tree.root()) {
            self.target.tree = TreeId(copy);
        }
        if let Some((before, written)) = &mut self.last_visit {
            if let Some(&copy) = copies.get(before) {
                *before = copy;
            }
            if let Some(&copy) = copies.get(written) {
                *written = copy;
            }
        }
        if let Some(returned) = &mut self.tree_put_away {
            if let Some(next) = &mut returned.next_in_group {
                if let Some(&copy) = copies.get(&next.root()) {
                    *next = TreeId(copy);
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionOutcome {
    pub changed: bool,
    pub landing: Landing,
    pub receipt: Option<ArchiveReceipt>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LinkPlan {
    Navigate(Url),
    Beside(VisitId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Relation {
    Child,
    SameTree,
    OtherTree,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeftFacts {
    pub id: VisitId,
    pub standing: Standing,
    pub busy_children: bool,
    pub relation: Relation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelectFacts {
    pub selected: VisitId,
    pub selected_standing: Standing,
    pub left: Option<LeftFacts>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SeatWrite {
    Active(VisitId),
    Archive(VisitId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArchiveLanding {
    Select(VisitId),
    PutTreeAway(TreeId),
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Seat {
    Active,
    Pinned,
}

impl Seat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Pinned => "pinned",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "pinned" => Some(Self::Pinned),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SeatMark {
    pub seat: Seat,
    pub since: i64,
}

impl SeatMark {
    pub(crate) fn from_columns(kind: Option<String>, since: Option<i64>) -> Result<Option<Self>> {
        match (kind, since) {
            (Some(raw), Some(since)) => Ok(Some(Self {
                seat: Seat::parse(&raw).with_context(|| format!("Unknown visit seat: {raw}"))?,
                since,
            })),
            (None, None) => Ok(None),
            _ => bail!("Inconsistent visit seat columns."),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Standing {
    Waiting,
    Active,
    Pinned,
    Archived,
}

impl Standing {
    pub fn of(visit: &Visit) -> Self {
        if visit.branch_settled_at.is_some() {
            return Self::Archived;
        }
        if matches!(
            visit.seat,
            Some(SeatMark {
                seat: Seat::Pinned,
                ..
            })
        ) {
            return Self::Pinned;
        }
        match visit.state {
            VisitState::Queued => {
                if visit.dismissed_at.is_none() {
                    Self::Waiting
                } else {
                    Self::Archived
                }
            }
            VisitState::Opened => {
                if matches!(
                    visit.seat,
                    Some(SeatMark {
                        seat: Seat::Active,
                        ..
                    })
                ) {
                    Self::Active
                } else {
                    Self::Archived
                }
            }
        }
    }

    pub const fn in_session(self) -> bool {
        !matches!(self, Self::Archived)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Active => "active",
            Self::Pinned => "pinned",
            Self::Archived => "archived",
        }
    }
}

pub fn on_select(facts: &SelectFacts, step: Step) -> Vec<SeatWrite> {
    let mut writes = Vec::with_capacity(2);
    if facts.selected_standing != Standing::Pinned {
        writes.push(SeatWrite::Active(facts.selected));
    }
    if let Some(left) = facts.left {
        if left.id != facts.selected
            && left.standing == Standing::Active
            && left.relation != Relation::OtherTree
        {
            let archive = match step {
                Step::Advance => true,
                Step::Back {
                    left: Sound::Silent,
                } => !left.busy_children,
                Step::Back {
                    left: Sound::Playing,
                }
                | Step::Switch
                | Step::Reload => false,
            };
            if archive {
                writes.push(SeatWrite::Archive(left.id));
            }
        }
    }
    writes
}

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct RecencyKey {
    last_shown: Option<super::LogOrder>,
    opened_at: Option<i64>,
    created_at: i64,
    id: String,
}

impl RecencyKey {
    pub(super) fn of(visit: &Visit, recency: &Showings) -> Self {
        Self {
            last_shown: recency.last_shown(visit.id),
            opened_at: visit.opened_at,
            created_at: visit.created_at,
            id: visit.id.to_string(),
        }
    }
}

pub fn landing_after_archive(
    forest: &ForestProjection,
    archived: VisitId,
    recency: &Showings,
) -> ArchiveLanding {
    let Some(tree) = forest.tree_of(archived) else {
        return ArchiveLanding::PutTreeAway(TreeId(archived));
    };
    let mut best_seated: Option<(RecencyKey, VisitId)> = None;
    let mut best_waiting: Option<((i64, String), VisitId)> = None;

    let mut stack = vec![tree.root()];
    while let Some(id) = stack.pop() {
        stack.extend(forest.children(id).iter().copied());
        if id == archived || forest.is_settled(id) {
            continue;
        }
        let Some(visit) = forest.visit(id) else {
            continue;
        };
        match Standing::of(visit) {
            Standing::Active | Standing::Pinned => {
                let key = RecencyKey::of(visit, recency);
                if best_seated.as_ref().is_none_or(|(best, _)| key > *best) {
                    best_seated = Some((key, id));
                }
            }
            Standing::Waiting => {
                let key = (visit.created_at, id.to_string());
                if best_waiting.as_ref().is_none_or(|(best, _)| key > *best) {
                    best_waiting = Some((key, id));
                }
            }
            Standing::Archived => {}
        }
    }

    if let Some((_, id)) = best_seated {
        return ArchiveLanding::Select(id);
    }
    if let Some((_, id)) = best_waiting {
        return ArchiveLanding::Select(id);
    }
    let path = forest.path(archived);
    if let Some(ancestor) = path.into_iter().rev().skip(1).find(|&id| {
        forest
            .visit(id)
            .is_some_and(|v| v.state == VisitState::Opened)
    }) {
        return ArchiveLanding::Select(ancestor);
    }
    ArchiveLanding::PutTreeAway(tree)
}

#[cfg(test)]
mod tests {
    use ulid::Ulid;
    use url::Url;

    use super::*;
    use crate::browser::{Snapshot, Spot, TreeState, VisitId};

    fn visit_with(
        state: VisitState,
        seat: Option<SeatMark>,
        dismissed_at: Option<i64>,
        branch_settled_at: Option<i64>,
    ) -> Visit {
        Visit {
            dismissed_at,
            branch_settled_at,
            id: VisitId(Ulid::new()),
            parent: None,
            url: Url::parse("https://example.org/").unwrap(),
            title: String::new(),
            created_at: 100,
            opened_at: (state == VisitState::Opened).then_some(100),
            later_at: None,
            seat,
            state,
            source: None,
        }
    }

    fn node(
        parent: Option<VisitId>,
        created_at: i64,
        state: VisitState,
        seat: Option<SeatMark>,
    ) -> Visit {
        Visit {
            dismissed_at: None,
            branch_settled_at: None,
            id: VisitId(Ulid::new()),
            parent,
            url: Url::parse("https://example.org/").unwrap(),
            title: String::new(),
            created_at,
            opened_at: (state == VisitState::Opened).then_some(created_at),
            later_at: None,
            seat,
            state,
            source: None,
        }
    }

    fn single_tree(visits: Vec<Visit>, current: VisitId) -> ForestProjection {
        let root = visits
            .iter()
            .find(|v| v.parent.is_none())
            .expect("tree has a root")
            .id;
        ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(current),
            },
            vec![TreeState {
                last_event_at: None,
                root: TreeId(root),
                last_visit: current,
                name: None,
                spot: Spot::Tab {
                    pinned: false,
                    position: 0,
                },
            }],
        )
        .unwrap()
    }

    #[test]
    fn on_select_truth_table_covers_every_step_standing_relation_and_busy_child() {
        let selected = VisitId(Ulid::new());
        let left_id = VisitId(Ulid::new());
        let standings = [
            Standing::Waiting,
            Standing::Active,
            Standing::Pinned,
            Standing::Archived,
        ];
        let steps = [
            Step::Advance,
            Step::Back {
                left: Sound::Silent,
            },
            Step::Back {
                left: Sound::Playing,
            },
            Step::Switch,
            Step::Reload,
        ];
        let relations = [Relation::Child, Relation::SameTree, Relation::OtherTree];

        for selected_standing in standings {
            for step in steps {
                let writes = on_select(
                    &SelectFacts {
                        selected,
                        selected_standing,
                        left: None,
                    },
                    step,
                );
                let expected = if selected_standing == Standing::Pinned {
                    vec![]
                } else {
                    vec![SeatWrite::Active(selected)]
                };
                assert_eq!(writes, expected, "no left: {selected_standing:?} {step:?}");

                for left_standing in standings {
                    for relation in relations {
                        for busy_children in [false, true] {
                            let writes = on_select(
                                &SelectFacts {
                                    selected,
                                    selected_standing,
                                    left: Some(LeftFacts {
                                        id: left_id,
                                        standing: left_standing,
                                        busy_children,
                                        relation,
                                    }),
                                },
                                step,
                            );
                            let mut expected = Vec::new();
                            if selected_standing != Standing::Pinned {
                                expected.push(SeatWrite::Active(selected));
                            }
                            let should_archive = left_standing == Standing::Active
                                && relation != Relation::OtherTree
                                && match step {
                                    Step::Advance => true,
                                    Step::Back {
                                        left: Sound::Silent,
                                    } => !busy_children,
                                    Step::Back {
                                        left: Sound::Playing,
                                    }
                                    | Step::Switch
                                    | Step::Reload => false,
                                };
                            if should_archive {
                                expected.push(SeatWrite::Archive(left_id));
                            }
                            assert_eq!(
                                writes, expected,
                                "sel={selected_standing:?} left={left_standing:?} rel={relation:?} busy={busy_children} step={step:?}"
                            );
                        }
                    }
                }
            }
        }

        let same_page = on_select(
            &SelectFacts {
                selected,
                selected_standing: Standing::Active,
                left: Some(LeftFacts {
                    id: selected,
                    standing: Standing::Active,
                    busy_children: false,
                    relation: Relation::SameTree,
                }),
            },
            Step::Advance,
        );
        assert_eq!(same_page, vec![SeatWrite::Active(selected)]);
    }

    #[test]
    fn landing_after_archive_follows_all_four_fallback_tiers() {
        let active = Some(SeatMark {
            seat: Seat::Active,
            since: 10,
        });
        let pinned = Some(SeatMark {
            seat: Seat::Pinned,
            since: 10,
        });

        // Tier 1: most recently shown Active or Pinned page beats Waiting and ancestors.
        let root = node(None, 1, VisitState::Opened, None);
        let a = node(Some(root.id), 2, VisitState::Opened, active);
        let p = node(Some(root.id), 3, VisitState::Opened, pinned);
        let w = node(Some(root.id), 4, VisitState::Queued, None);
        let current = node(Some(root.id), 5, VisitState::Opened, None);
        let (a_id, p_id, cur_id) = (a.id, p.id, current.id);
        let forest = single_tree(vec![root, a, p, w, current], cur_id);
        let recency = Showings::from_test_order([(a_id, 50), (p_id, 90)]);
        assert_eq!(
            landing_after_archive(&forest, cur_id, &recency),
            ArchiveLanding::Select(p_id)
        );
        let recency = Showings::from_test_order([(a_id, 95), (p_id, 90)]);
        assert_eq!(
            landing_after_archive(&forest, cur_id, &recency),
            ArchiveLanding::Select(a_id)
        );

        // Tier 2: newest Waiting page when no other Active or Pinned page exists.
        let root = node(None, 1, VisitState::Opened, None);
        let w_old = node(Some(root.id), 2, VisitState::Queued, None);
        let w_new = node(Some(root.id), 3, VisitState::Queued, None);
        let current = node(Some(root.id), 4, VisitState::Opened, None);
        let (w_new_id, cur_id) = (w_new.id, current.id);
        let forest = single_tree(vec![root, w_old, w_new, current], cur_id);
        assert_eq!(
            landing_after_archive(&forest, cur_id, &Showings::default()),
            ArchiveLanding::Select(w_new_id)
        );

        // Tier 3: nearest opened ancestor when no other Active, Pinned, or Waiting exists.
        let root = node(None, 1, VisitState::Opened, None);
        let mid = node(Some(root.id), 2, VisitState::Opened, None);
        let leaf = node(Some(mid.id), 3, VisitState::Opened, None);
        let (mid_id, leaf_id) = (mid.id, leaf.id);
        let forest = single_tree(vec![root, mid, leaf], leaf_id);
        assert_eq!(
            landing_after_archive(&forest, leaf_id, &Showings::default()),
            ArchiveLanding::Select(mid_id)
        );

        // Tier 4: sole root archived puts the tree away (prevents empty zombie tab).
        let root = node(None, 1, VisitState::Opened, None);
        let root_id = root.id;
        let forest = single_tree(vec![root], root_id);
        assert_eq!(
            landing_after_archive(&forest, root_id, &Showings::default()),
            ArchiveLanding::PutTreeAway(TreeId(root_id))
        );

        // Settled Active/Pinned/Waiting pages are ignored as archive landings.
        let root = node(None, 1, VisitState::Opened, None);
        let mut settled_pinned = node(Some(root.id), 2, VisitState::Opened, pinned);
        settled_pinned.branch_settled_at = Some(99);
        let mut settled_waiting = node(Some(root.id), 3, VisitState::Queued, None);
        settled_waiting.branch_settled_at = Some(99);
        let root_id = root.id;
        let forest = single_tree(vec![root, settled_pinned, settled_waiting], root_id);
        assert_eq!(
            landing_after_archive(&forest, root_id, &Showings::default()),
            ArchiveLanding::PutTreeAway(TreeId(root_id))
        );
    }

    #[test]
    fn seat_round_trips_and_rejects_unknown() {
        for (seat, raw) in [(Seat::Active, "active"), (Seat::Pinned, "pinned")] {
            assert_eq!(seat.as_str(), raw);
            assert_eq!(Seat::parse(raw), Some(seat));
        }
        assert_eq!(Seat::parse("archived"), None);
        assert_eq!(Seat::parse(""), None);
        assert_eq!(Seat::parse("ACTIVE"), None);
    }

    #[test]
    fn standing_truth_table_covers_all_column_combinations() {
        let active = Some(SeatMark {
            seat: Seat::Active,
            since: 200,
        });
        let pinned = Some(SeatMark {
            seat: Seat::Pinned,
            since: 200,
        });

        for state in [VisitState::Queued, VisitState::Opened] {
            for seat in [None, active, pinned] {
                for dismissed_at in [None, Some(300)] {
                    for branch_settled_at in [None, Some(400)] {
                        let visit =
                            visit_with(state.clone(), seat, dismissed_at, branch_settled_at);
                        let expected = if branch_settled_at.is_some() {
                            Standing::Archived
                        } else if matches!(
                            seat,
                            Some(SeatMark {
                                seat: Seat::Pinned,
                                ..
                            })
                        ) {
                            Standing::Pinned
                        } else if state == VisitState::Queued && dismissed_at.is_none() {
                            Standing::Waiting
                        } else if state == VisitState::Queued {
                            Standing::Archived
                        } else if matches!(
                            seat,
                            Some(SeatMark {
                                seat: Seat::Active,
                                ..
                            })
                        ) {
                            Standing::Active
                        } else {
                            Standing::Archived
                        };
                        let actual = Standing::of(&visit);
                        assert_eq!(
                            actual, expected,
                            "state={state:?} seat={seat:?} dismissed={dismissed_at:?} settled={branch_settled_at:?}"
                        );
                        assert_eq!(actual.in_session(), actual != Standing::Archived);
                    }
                }
            }
        }
    }

    #[test]
    fn seat_mark_from_columns_validates_pairs() {
        assert_eq!(SeatMark::from_columns(None, None).unwrap(), None);
        assert_eq!(
            SeatMark::from_columns(Some("active".into()), Some(42)).unwrap(),
            Some(SeatMark {
                seat: Seat::Active,
                since: 42
            })
        );
        assert_eq!(
            SeatMark::from_columns(Some("pinned".into()), Some(99)).unwrap(),
            Some(SeatMark {
                seat: Seat::Pinned,
                since: 99
            })
        );
        assert!(SeatMark::from_columns(Some("active".into()), None).is_err());
        assert!(SeatMark::from_columns(None, Some(42)).is_err());
        assert!(SeatMark::from_columns(Some("bogus".into()), Some(42)).is_err());
    }
}
