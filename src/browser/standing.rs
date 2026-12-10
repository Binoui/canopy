use anyhow::{bail, Context, Result};

use super::{Visit, VisitState};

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
}

#[cfg(test)]
mod tests {
    use ulid::Ulid;
    use url::Url;

    use super::*;
    use crate::browser::VisitId;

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
