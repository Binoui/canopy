use super::{pins::PinSlots, ChromeFrame};
use crate::{
    browser::{
        policy::{back_target, BackFrom, BackTarget},
        Browser, PendingTarget, VisitId, VisitState,
    },
    forest::{waiting::Waiting, ForestProjection},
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
                match back_target(forest, BackFrom::Pending(here)) {
                    BackTarget::Parent(parent) => Some(Previous::Page(parent)),
                    _ => None,
                }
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

    pub(super) fn fit(&self, width: usize, column_button: bool) -> StripFit {
        let opener = usize::from(column_button) * (COLUMN_BUTTON + GAP);
        StripFit::new(self, width.saturating_sub(opener))
    }
}

pub(super) const PADDING: usize = 8;
pub(super) const GAP: usize = 5;
const STEP_MIN: usize = 54;
const CURRENT_MIN: usize = 136;
const STEP_ICON: usize = 88;
const CURRENT_ICON: usize = 204;
const STEP_NAMED: usize = 132;
const CURRENT_NAMED: usize = 240;
const NAMED_MIN: usize = 116;
const NAMED_MAX: usize = 200;
const ICON: usize = 32;
const DIVIDER: usize = 7;
const COLUMN_BUTTON: usize = 30;
const COUNT_BASE: usize = 27;
const COUNT_DIGIT: usize = 8;

pub(super) fn count_width(n: usize) -> usize {
    COUNT_BASE + COUNT_DIGIT * (n.max(1).ilog10() as usize + 1)
}

fn count_slot(n: usize) -> usize {
    if n == 0 {
        0
    } else {
        count_width(n) + GAP
    }
}

pub(super) fn stylesheet() -> String {
    format!(
        "#strip{{--strip-padding:{PADDING}px;--strip-gap:{GAP}px;--later-icon:{ICON}px;--later-divider:{DIVIDER}px;--column-button:{COLUMN_BUTTON}px;--count-base:{COUNT_BASE}px;--count-digit:{COUNT_DIGIT}px}}"
    )
}

#[derive(Default)]
pub(super) struct StripFit {
    pub visible: usize,
    pub named: usize,
    pub other_read: usize,
    pub step_width: usize,
    pub current_width: usize,
    pub named_width: usize,
    pub compact_pins: bool,
}

impl StripFit {
    fn new(strip: &Strip<'_>, width: usize) -> Self {
        let Some(reading) = strip.reading else {
            return Self::default();
        };
        let step_count =
            usize::from(reading.previous.is_some()) + usize::from(reading.next.is_some());
        let steps = |step, current| step_count * (step + GAP) + current + GAP;

        // Each slot pays for a gap. The last slot in the track has no trailing gap.
        let track_budget = (width + GAP).saturating_sub(PADDING * 2);
        let hard_steps = steps(STEP_MIN, CURRENT_MIN);
        let roomy_steps = steps(STEP_NAMED, CURRENT_NAMED);
        let total = strip.later.len();
        let cheapest_later = if total == 1 {
            ICON + GAP
        } else {
            count_slot(total)
        };
        let compact_pins =
            track_budget < strip.pins.reserved_width(false) + hard_steps + cheapest_later;
        let room = track_budget.saturating_sub(strip.pins.reserved_width(compact_pins));

        let footprint = |visible| {
            let split = !strip.later.below.is_empty() && visible > strip.later.below.len();
            visible * (ICON + GAP)
                + usize::from(split) * (DIVIDER + GAP)
                + count_slot(total - visible)
        };
        let fit_icons = |width: usize| {
            let limit = total.min(width / (ICON + GAP));
            (0..=limit)
                .rev()
                .find(|&visible| footprint(visible) <= width)
                .unwrap_or(0)
        };
        let hard_room = room.saturating_sub(hard_steps);
        let first_icon = footprint(total.min(1)).min(footprint(total));
        let reserved_later = if first_icon <= hard_room {
            first_icon
        } else {
            cheapest_later
        };
        let icon_growth = steps(STEP_ICON, CURRENT_ICON) - hard_steps;
        let growth = hard_room.saturating_sub(reserved_later).min(icon_growth);
        let step_width = STEP_MIN + growth * (STEP_ICON - STEP_MIN) / icon_growth;
        let current_width = CURRENT_MIN + growth * (CURRENT_ICON - CURRENT_MIN) / icon_growth;

        let icon_room = room.saturating_sub(steps(step_width, current_width));
        let other_read = if cheapest_later + count_slot(strip.other_read) <= icon_room {
            strip.other_read
        } else {
            0
        };
        let visible = fit_icons(icon_room.saturating_sub(count_slot(other_read)));
        let icons = footprint(visible);
        let roomy_later = room.saturating_sub(roomy_steps + count_slot(other_read));
        let name_room = roomy_later.saturating_sub(icons);
        let named = if visible == total {
            total.min(name_room / (NAMED_MIN - ICON))
        } else {
            0
        };
        let named_width = name_room
            .checked_div(named)
            .map_or(0, |share| (ICON + share).min(NAMED_MAX));
        let (step_width, current_width) = if named > 0 {
            (STEP_NAMED, CURRENT_NAMED)
        } else {
            (step_width, current_width)
        };
        Self {
            visible,
            named,
            other_read,
            step_width,
            current_width,
            named_width,
            compact_pins,
        }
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
            branch_start: false,
            later_at: None,
            seat: later_at.map(|since| crate::browser::SeatMark {
                seat: crate::browser::Seat::Pinned,
                since,
            }),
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
                note: None,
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
        strip.pins.unread_mail = Some(0);
        let fit = strip.fit(390, false);
        let hidden = strip.later.len() - fit.visible;
        assert!(hidden > 0);
        assert_eq!(fit.other_read, 0, "the other-read count yields to Later");
        assert!(
            PADDING * 2
                + strip.pins.reserved_width(fit.compact_pins)
                + fit.step_width * 2
                + fit.current_width
                + (3 + fit.visible) * GAP
                + fit.visible * ICON
                + count_width(hidden)
                <= 390,
            "the Later count fits alongside all three steps and the mail pin"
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
        let mut strip = Strip::from_reading(&forest, Some(&reading));
        let fit = strip.fit(840, false);
        assert!(fit.named > 0);
        assert!(fit.step_width >= 132 && fit.current_width >= 240);

        strip.later.elsewhere.resize(28, ids[8]);
        let fit = strip.fit(1240, false);
        assert!(fit.visible < strip.later.len());
        assert_eq!(fit.named, 0);
        assert!(fit.step_width >= 88 && fit.current_width >= 200);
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
        strip.pins.unread_mail = Some(0);
        let fit = strip.fit(1240, false);
        assert_eq!(fit.named, 3);
        assert_eq!(fit.named_width, 200);
    }

    #[test]
    fn fit_drops_names_from_the_end_then_reserves_room_for_the_hidden_count() {
        let (_, ids) = fixture();
        let reading = Reading {
            here: ids[0],
            committed: Some(ids[0]),
            previous: None,
            next: None,
            can_keep: true,
        };
        let strip = Strip {
            reading: Some(&reading),
            other_read: 0,
            later: Later {
                below: ids[1..3].to_vec(),
                elsewhere: ids[3..5].to_vec(),
            },
            pins: PinSlots::default(),
        };
        let fit = |width| {
            let fit = strip.fit(width, false);
            (fit.visible, fit.named)
        };
        assert_eq!(fit(752), (4, 4));
        assert_eq!(fit(500), (4, 1));
        assert_eq!(fit(380), (4, 0));
        assert_eq!(fit(379), (2, 0));
        assert_eq!(fit(192), (0, 0));
        assert_eq!(strip.fit(380, true).visible, 2);
        assert_eq!(strip.fit(380 + COLUMN_BUTTON + GAP, true).visible, 4);
    }
}
