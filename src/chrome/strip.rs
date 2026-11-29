use super::{pins::PinSlots, waiting::Waiting, ChromeFrame};
use crate::{
    browser::{Browser, PendingTarget, VisitId, VisitState},
    forest::ForestProjection,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Previous {
    Page(VisitId),
    InPage {
        page: VisitId,
        title: Option<String>,
    },
}

impl Previous {
    pub(crate) fn page(&self) -> VisitId {
        match *self {
            Self::Page(page) | Self::InPage { page, .. } => page,
        }
    }
}

pub struct Reading {
    pub(crate) here: VisitId,
    pub(crate) committed: Option<VisitId>,
    pub(crate) previous: Option<Previous>,
    pub(crate) next: Option<VisitId>,
    pub(crate) can_keep: bool,
}

impl Reading {
    pub(crate) fn of(
        forest: &ForestProjection,
        browser: &Browser,
        back: Option<Previous>,
        pending: Option<&PendingTarget>,
    ) -> anyhow::Result<Option<Self>> {
        let Some(here) = (match pending {
            Some(PendingTarget::Visit(id)) => Some(*id),
            Some(PendingTarget::NewTree(_)) => None,
            None => forest.current(),
        }) else {
            return Ok(None);
        };
        let Some(visit) = forest.visit(here) else {
            return Ok(None);
        };
        Ok(Some(Self {
            here,
            committed: forest.current(),
            previous: if pending.is_some() {
                visit.parent.map(Previous::Page)
            } else {
                back
            },
            next: browser.forward(forest, here)?,
            can_keep: pending.is_none()
                && visit.state == VisitState::Opened
                && !forest.is_settled(here),
        }))
    }
}

#[derive(Default)]
pub(super) struct Later {
    pub below: Vec<VisitId>,
    pub elsewhere: Vec<VisitId>,
}

impl Later {
    pub(super) fn ids(&self) -> impl Iterator<Item = VisitId> + '_ {
        self.below.iter().chain(&self.elsewhere).copied()
    }

    pub(super) fn len(&self) -> usize {
        self.below.len() + self.elsewhere.len()
    }
}

pub(super) struct Strip<'a> {
    pub reading: Option<&'a Reading>,
    pub other_read: usize,
    pub later: Later,
    pub pins: PinSlots,
}

impl<'a> Strip<'a> {
    pub(super) fn of(frame: &'a ChromeFrame) -> Self {
        let mut strip = Self::from_reading(&frame.forest, frame.reading.as_ref());
        strip.pins = PinSlots::of(frame, strip.reading.map(|r| r.here));
        strip
    }

    pub(super) fn from_reading(forest: &ForestProjection, reading: Option<&'a Reading>) -> Self {
        let mut later = Later::default();
        let mut other_read = 0;
        if let Some(reading) = reading {
            if let Some(next) = reading.next {
                other_read = forest
                    .children(reading.here)
                    .iter()
                    .filter(|&&id| {
                        id != next
                            && !forest.is_settled(id)
                            && forest.dot(id).is_none()
                            && forest.visit(id).is_some_and(|v| {
                                v.state == VisitState::Opened && v.dismissed_at.is_none()
                            })
                    })
                    .count();
            }
            let waiting = Waiting::of_at(forest, reading.here);
            for (index, page) in waiting.pages().iter().enumerate() {
                if Some(page.id) == reading.next
                    || reading
                        .previous
                        .as_ref()
                        .is_some_and(|p| p.page() == page.id)
                {
                    continue;
                }
                let group = if index < waiting.below() {
                    &mut later.below
                } else {
                    &mut later.elsewhere
                };
                group.push(page.id);
            }
        }
        Self {
            reading,
            other_read,
            later,
            pins: PinSlots::default(),
        }
    }

    pub(super) fn fit(&self, width: usize) -> StripFit {
        let steps = self.reading.map_or(0, |r| {
            CURRENT
                + GAP
                + usize::from(r.previous.is_some()) * (STEP + GAP)
                + usize::from(r.next.is_some()) * (STEP + GAP)
        });
        let count = if self.other_read == 0 {
            0
        } else {
            count_width(self.other_read) + GAP
        };
        let room = width.saturating_sub(PADDING * 2 + self.pins.reserved_width() + steps + count);
        let mut fit = StripFit::new(&self.later, room);
        fit.other_read = self.other_read;
        fit
    }
}

pub(super) const PADDING: usize = 8;
pub(super) const GAP: usize = 5;
const STEP: usize = 72;
const CURRENT: usize = 158;
const NAMED: usize = 116;
const ICON: usize = 32;
const DIVIDER: usize = 7;
const COUNT_BASE: usize = 27;
const COUNT_DIGIT: usize = 8;

pub(super) fn count_width(n: usize) -> usize {
    COUNT_BASE + COUNT_DIGIT * (n.max(1).ilog10() as usize + 1)
}

pub(super) fn stylesheet() -> String {
    format!(
        "#strip{{--strip-padding:{PADDING}px;--strip-gap:{GAP}px;--step-min:{STEP}px;          --current-min:{CURRENT}px;--later-named:{NAMED}px;--later-icon:{ICON}px;          --later-divider:{DIVIDER}px;--count-base:{COUNT_BASE}px;--count-digit:{COUNT_DIGIT}px}}"
    )
}

pub(super) struct StripFit {
    visible: usize,
    named: usize,
    other_read: usize,
    step_width: usize,
    current_width: usize,
    named_width: usize,
}

impl StripFit {
    fn baseline() -> Self {
        Self {
            visible: 0,
            named: 0,
            other_read: 0,
            step_width: STEP,
            current_width: CURRENT,
            named_width: NAMED,
        }
    }

    fn new(later: &Later, room: usize) -> Self {
        let total = later.len();
        let footprint = |visible| {
            let divider = if !later.below.is_empty() && visible > later.below.len() {
                DIVIDER + GAP
            } else {
                0
            };
            visible * (ICON + GAP) + divider
        };
        if footprint(total) <= room {
            return Self {
                visible: total,
                named: total.min((room - footprint(total)) / (NAMED - ICON)),
                ..Self::baseline()
            };
        }
        let visible = (0..total.min(room / (ICON + GAP) + 1))
            .rev()
            .find(|&visible| footprint(visible) + count_width(total - visible) + GAP <= room)
            .unwrap_or(0);
        Self {
            visible,
            ..Self::baseline()
        }
    }

    pub(super) fn visible(&self) -> usize {
        self.visible
    }

    pub(super) fn named(&self) -> usize {
        self.named
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Snapshot, Spot, TreeId, TreeState, Visit};

    fn fixture() -> (ForestProjection, [VisitId; 9]) {
        let ids = std::array::from_fn(|_| ulid::Ulid::new().to_string().parse().unwrap());
        let visits = [
            (None, true, Some(2), false),
            (Some(0), true, Some(3), false),
            (Some(1), true, Some(4), false),
            (Some(1), true, None, false),
            (Some(1), false, None, false),
            (Some(1), false, None, false),
            (Some(1), true, None, true),
            (Some(0), true, Some(12), false),
            (Some(0), false, None, false),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (parent, opened, later_at, settled))| Visit {
            id: ids[i],
            parent: parent.map(|p| ids[p]),
            title: format!("Page {i}"),
            url: url::Url::parse("https://example.org").unwrap(),
            created_at: i as i64,
            opened_at: opened.then_some(i as i64),
            state: if opened {
                VisitState::Opened
            } else {
                VisitState::Queued
            },
            dismissed_at: None,
            branch_settled_at: settled.then_some(1),
            later_at,
            source: None,
        })
        .collect();
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[1]),
            },
            vec![TreeState {
                root: TreeId(ids[0]),
                last_visit: ids[1],
                last_event_at: None,
                name: None,
                spot: Spot::Tab {
                    pinned: false,
                    position: 0,
                },
            }],
        )
        .unwrap();
        (forest, ids)
    }

    #[test]
    fn previous_can_be_a_different_page_or_native_history_within_the_same_page() {
        let (forest, ids) = fixture();
        let browser = Browser::open(std::path::Path::new(":memory:")).unwrap();
        let previous = |back: Previous| {
            Reading::of(&forest, &browser, Some(back), None)
                .unwrap()
                .unwrap()
                .previous
        };
        assert_eq!(
            previous(Previous::Page(ids[0])),
            Some(Previous::Page(ids[0]))
        );
        let entry = Previous::InPage {
            page: ids[1],
            title: Some("Earlier title".into()),
        };
        assert_eq!(previous(entry.clone()), Some(entry));
    }

    #[test]
    fn pending_page_uses_its_own_parent_and_disables_later_until_commit() {
        let (forest, ids) = fixture();
        let browser = Browser::open(std::path::Path::new(":memory:")).unwrap();
        let reading = Reading::of(
            &forest,
            &browser,
            Some(Previous::Page(ids[0])),
            Some(&PendingTarget::Visit(ids[4])),
        )
        .unwrap()
        .unwrap();
        assert_eq!(reading.here, ids[4]);
        assert_eq!(reading.previous, Some(Previous::Page(ids[1])));
        assert!(!reading.can_keep);
    }

    #[test]
    fn next_count_only_includes_other_available_read_children() {
        let (forest, ids) = fixture();
        let reading = Reading {
            here: ids[1],
            committed: Some(ids[1]),
            previous: None,
            next: Some(ids[2]),
            can_keep: true,
        };
        assert_eq!(Strip::from_reading(&forest, Some(&reading)).other_read, 1);
    }

    #[test]
    fn later_groups_descendants_first_by_newest_dot_and_excludes_the_steps() {
        let (forest, ids) = fixture();
        let reading = Reading {
            here: ids[1],
            committed: Some(ids[1]),
            previous: Some(Previous::Page(ids[0])),
            next: Some(ids[2]),
            can_keep: true,
        };
        let strip = Strip::from_reading(&forest, Some(&reading));
        assert_eq!(strip.later.below, [ids[5], ids[4]]);
        assert_eq!(strip.later.elsewhere, [ids[7], ids[8]]);
    }

    #[test]
    fn ctrl_tab_uses_the_first_later_page_then_the_read_order() {
        use super::super::switcher::SwitchChoices;
        let (forest, ids) = fixture();
        let reading = Reading {
            here: ids[1],
            committed: Some(ids[1]),
            previous: Some(Previous::Page(ids[0])),
            next: Some(ids[2]),
            can_keep: true,
        };
        let mut strip = Strip::from_reading(&forest, Some(&reading));
        assert_eq!(
            SwitchChoices::of(&strip, vec![ids[3]]).first(),
            Some(ids[5])
        );
        strip.later = Later::default();
        assert_eq!(
            SwitchChoices::of(&strip, vec![ids[3]]).first(),
            Some(ids[3])
        );
        assert_eq!(SwitchChoices::of(&strip, vec![]).first(), None);
    }

    #[test]
    fn narrow_strip_reserves_later_count_before_other_read_count() {
        let (forest, ids) = fixture();
        let reading = Reading {
            here: ids[1],
            committed: Some(ids[1]),
            previous: Some(Previous::Page(ids[0])),
            next: Some(ids[2]),
            can_keep: true,
        };
        let mut strip = Strip::from_reading(&forest, Some(&reading));
        strip.pins.zoom = true;
        let fit = strip.fit(390);
        let hidden = strip.later.len() - fit.visible();
        assert!(hidden > 0);
        assert_eq!(fit.other_read, 0, "the other-read count yields to Later");
        assert!(
            PADDING * 2
                + strip.pins.reserved_width()
                + fit.step_width * 2
                + fit.current_width
                + (3 + fit.visible()) * GAP
                + fit.visible() * ICON
                + count_width(hidden)
                <= 390,
            "the Later count fits alongside all three steps and the tree button"
        );
    }

    #[test]
    fn named_later_tabs_keep_readable_step_slots() {
        let (forest, ids) = fixture();
        let reading = Reading {
            here: ids[1],
            committed: Some(ids[1]),
            previous: Some(Previous::Page(ids[0])),
            next: Some(ids[2]),
            can_keep: true,
        };
        let strip = Strip::from_reading(&forest, Some(&reading));
        let fit = strip.fit(840);
        assert!(fit.named() > 0);
        assert!(fit.step_width >= 132 && fit.current_width >= 240);
    }

    #[test]
    fn named_later_tabs_share_room_up_to_two_hundred_pixels() {
        let (forest, ids) = fixture();
        let reading = Reading {
            here: ids[1],
            committed: Some(ids[1]),
            previous: None,
            next: None,
            can_keep: true,
        };
        let mut strip = Strip::from_reading(&forest, Some(&reading));
        strip.later.below.truncate(1);
        strip.later.elsewhere.truncate(2);
        strip.pins.zoom = true;
        let fit = strip.fit(1240);
        assert_eq!(fit.named(), 3);
        assert_eq!(fit.named_width, 200);
    }

    #[test]
    fn fit_drops_names_from_the_end_then_reserves_room_for_the_hidden_count() {
        let (_, ids) = fixture();
        let later = Later {
            below: ids[..2].to_vec(),
            elsewhere: ids[2..4].to_vec(),
        };
        let fit = |room| {
            let fit = StripFit::new(&later, room);
            (fit.visible(), fit.named())
        };
        assert_eq!(fit(496), (4, 4));
        assert_eq!(fit(244), (4, 1));
        assert_eq!(fit(160), (4, 0));
        assert_eq!(fit(159), (2, 0));
        assert_eq!(fit(40), (0, 0));
    }
}
