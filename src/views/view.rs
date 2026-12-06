use url::Url;

use crate::browser::{policy::BackEntry, LoadTicket, Navigation, VisitId};

use super::EngineHistory;

const SUPERSEDED_KEPT: usize = 8;

#[derive(Default)]
pub(super) struct View {
    pub navigation: Navigation,
    pub flight: Option<Flight>,
    pub superseded: Vec<Url>,
    pub slots: Slots,
    pub press_at_ms: Option<u64>,
    pub form_post: bool,
    pub error_page: Option<Url>,
    pub scroll_after_load: Option<(VisitId, i64)>,
    pub shown_at: u64,
}

impl View {
    pub fn replace_flight(&mut self, flight: Flight) {
        if let Some(old) = self.flight.replace(flight) {
            self.superseded.extend(old.lineage);
            let excess = self.superseded.len().saturating_sub(SUPERSEDED_KEPT);
            self.superseded.drain(..excess);
        }
    }

    pub fn holds_a_page(&self) -> bool {
        self.navigation.current.is_some() || self.flight.is_some()
    }

    pub fn page(&self) -> Option<VisitId> {
        self.navigation
            .current
            .as_ref()
            .map(|document| document.visit)
    }
}

pub(super) struct Flight {
    pub ticket: LoadTicket,
    pub source: Source,
    pub lineage: Vec<Url>,
    pub started: bool,
    pub finished: bool,
    pub forget_earlier: bool,
}

pub(super) enum Source {
    Issued {
        id: u64,
        acked: bool,
        traverse_to: Option<usize>,
    },
    Native,
}

impl Flight {
    pub fn issued(ticket: LoadTicket, id: u64, url: Url, traverse_to: Option<usize>) -> Self {
        Self::new(
            ticket,
            Source::Issued {
                id,
                acked: false,
                traverse_to,
            },
            url,
            false,
        )
    }

    pub fn native(ticket: LoadTicket, url: Url) -> Self {
        Self::new(ticket, Source::Native, url, true)
    }

    fn new(ticket: LoadTicket, source: Source, url: Url, started: bool) -> Self {
        Self {
            ticket,
            source,
            lineage: vec![url],
            started,
            finished: false,
            forget_earlier: false,
        }
    }

    pub fn acked(&self) -> bool {
        match self.source {
            Source::Issued { acked, .. } => acked,
            Source::Native => true,
        }
    }

    pub fn issue(&self) -> Option<u64> {
        match self.source {
            Source::Issued { id, .. } => Some(id),
            Source::Native => None,
        }
    }

    pub fn traverses_to(&self, index: usize) -> bool {
        matches!(self.source, Source::Issued { traverse_to: Some(to), .. } if to == index)
    }

    pub fn address(&self) -> &Url {
        self.lineage.last().expect("a flight has an address")
    }
}

#[derive(Default)]
pub(super) struct Slots {
    entries: Vec<Slot>,
    index: Option<usize>,
}

struct Slot {
    url: Url,
    visit: Option<VisitId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Step {
    Added,
    Replaced,
    Moved,
    Same,
}

impl Slots {
    pub fn follow(&mut self, history: &EngineHistory) -> Step {
        let kept = self
            .entries
            .iter()
            .zip(history.entries())
            .take_while(|(slot, url)| slot.url == **url)
            .count();
        let index = history.index();
        let step = match self.index {
            Some(old) if index < kept && index == old => Step::Same,
            Some(_) if index < kept => Step::Moved,
            Some(old) if index > old => Step::Added,
            Some(_) => Step::Replaced,
            None => Step::Added,
        };
        self.entries.truncate(kept);
        self.entries
            .extend(history.entries()[kept..].iter().map(|url| Slot {
                url: url.clone(),
                visit: None,
            }));
        self.index = Some(index);
        step
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn bind(&mut self, visit: VisitId) {
        if let Some(slot) = self.index.and_then(|index| self.entries.get_mut(index)) {
            slot.visit = Some(visit);
        }
    }

    pub fn current(&self) -> Option<VisitId> {
        self.index
            .and_then(|index| self.entries.get(index))
            .and_then(|slot| slot.visit)
    }

    pub fn earlier(&self) -> Vec<BackEntry> {
        let index = self.index.unwrap_or(0);
        self.entries[..index]
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(at, slot)| {
                slot.visit.map(|visit| BackEntry {
                    steps: index - at,
                    visit,
                    changes_uri: self.changes_uri(slot),
                })
            })
            .collect()
    }

    pub fn earlier_entry_of(&self, visit: VisitId) -> Option<BackEntry> {
        let index = self.index.unwrap_or(0);
        let at = self.entries[..index]
            .iter()
            .rposition(|slot| slot.visit == Some(visit))?;
        Some(BackEntry {
            steps: index - at,
            visit,
            changes_uri: self.changes_uri(&self.entries[at]),
        })
    }

    fn changes_uri(&self, slot: &Slot) -> bool {
        self.index
            .and_then(|index| self.entries.get(index))
            .is_none_or(|current| current.url != slot.url)
    }

    pub fn forget_earlier(&mut self) {
        let index = self.index.unwrap_or(0);
        for slot in &mut self.entries[..index] {
            slot.visit = None;
        }
    }

    pub fn index(&self) -> Option<usize> {
        self.index
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(path: &str) -> Url {
        Url::parse(&format!("https://example.org/{path}")).unwrap()
    }

    fn list(paths: &[&str], index: usize) -> EngineHistory {
        EngineHistory::new(paths.iter().map(|path| url(path)).collect(), index).unwrap()
    }

    fn visit() -> VisitId {
        ulid::Ulid::new().to_string().parse().unwrap()
    }

    #[test]
    fn steps_tell_a_new_entry_from_a_replacement_and_a_traversal() {
        let mut slots = Slots::default();
        assert_eq!(slots.follow(&list(&["a"], 0)), Step::Added);
        assert_eq!(slots.follow(&list(&["a"], 0)), Step::Same);
        assert_eq!(slots.follow(&list(&["a", "b"], 1)), Step::Added);
        assert_eq!(slots.follow(&list(&["a", "b2"], 1)), Step::Replaced);
        assert_eq!(slots.follow(&list(&["a", "b2"], 0)), Step::Moved);
        // Going forward to an entry that is still there is a traversal, not a new entry.
        assert_eq!(slots.follow(&list(&["a", "b2"], 1)), Step::Moved);
        assert_eq!(slots.follow(&list(&["a", "b2"], 0)), Step::Moved);
        assert_eq!(slots.follow(&list(&["a", "c"], 1)), Step::Added);
    }

    #[test]
    fn pages_stay_bound_by_position_until_the_list_drops_them() {
        let (a, x1, y, x2) = (visit(), visit(), visit(), visit());
        let mut slots = Slots::default();
        for (paths, index, page) in [
            (&["a"][..], 0, a),
            (&["a", "x"][..], 1, x1),
            (&["a", "x", "y"][..], 2, y),
            (&["a", "x", "y", "x"][..], 3, x2),
        ] {
            slots.follow(&list(paths, index));
            slots.bind(page);
        }
        let earlier = slots.earlier();
        assert_eq!(
            earlier,
            [
                BackEntry {
                    steps: 1,
                    visit: y,
                    changes_uri: true,
                },
                BackEntry {
                    steps: 2,
                    visit: x1,
                    changes_uri: false,
                },
                BackEntry {
                    steps: 3,
                    visit: a,
                    changes_uri: true,
                },
            ]
        );
        assert_eq!(slots.earlier_entry_of(x1), Some(earlier[1]));

        slots.follow(&list(&["a", "z"], 1));
        assert_eq!(slots.current(), None);
        assert_eq!(
            slots.earlier_entry_of(a),
            Some(BackEntry {
                steps: 1,
                visit: a,
                changes_uri: true,
            })
        );
        slots.forget_earlier();
        assert!(slots.earlier().is_empty());
    }
}
