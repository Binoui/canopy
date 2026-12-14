use super::items::Facts;
use crate::{
    browser::{Standing, VisitId},
    chrome::days::Civil,
    forest::TreeSummary,
};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) const RECENT_MS: i64 = 48 * 3_600_000;
const MIN_FOLDED: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(in crate::chrome) struct DayKey(String);

impl DayKey {
    pub(super) fn from_civil(civil: &Civil) -> Self {
        Self(civil.date())
    }

    pub fn parse(s: &str) -> Option<Self> {
        let b = s.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        if !b[0..4]
            .iter()
            .chain(&b[5..7])
            .chain(&b[8..10])
            .all(u8::is_ascii_digit)
        {
            return None;
        }
        let year: i32 = s[0..4].parse().ok()?;
        let month: u8 = s[5..7].parse().ok()?;
        let day: u8 = s[8..10].parse().ok()?;
        Civil::from_parts(year, month, day, 0, 0)?;
        Some(Self(s.to_owned()))
    }

    pub fn wire(&self) -> &str {
        &self.0
    }
}

pub(super) fn branches_count(count: usize) -> String {
    if count == 1 {
        "1 branch".into()
    } else {
        format!("{count} branches")
    }
}

pub(super) struct Branch {
    pub head: VisitId,
    pub pages: Vec<VisitId>,
    pub last_at: i64,
}

pub(super) struct DayGroup {
    pub key: DayKey,
    pub short_label: String,
    pub long_label: String,
    pub branches: Vec<Branch>,
}

impl DayGroup {
    pub fn heads(&self) -> Vec<VisitId> {
        self.branches.iter().map(|b| b.head).collect()
    }

    pub fn page_count(&self) -> usize {
        self.branches.iter().map(|b| b.pages.len()).sum()
    }

    pub fn put_away_label(&self) -> String {
        format!(
            "Put away {} ({})",
            self.short_label,
            branches_count(self.branches.len())
        )
    }
}

pub(super) struct Focus {
    pub latest_at: i64,
    active: HashSet<VisitId>,
    pub days: Vec<DayGroup>,
    page_day: HashMap<VisitId, usize>,
}

impl Focus {
    pub fn of(facts: &Facts<'_>, tree: &TreeSummary) -> Self {
        let root = tree.id.root();
        if !facts.forest.is_drawn(root) {
            return Self {
                latest_at: 0,
                active: HashSet::new(),
                days: Vec::new(),
                page_day: HashMap::new(),
            };
        }
        let mut latest_at = activity_at(facts, root);
        let mut candidates: Vec<(Branch, bool)> = Vec::new();
        for &head in facts.forest.children(root) {
            if facts.forest.is_settled(head) {
                continue;
            }
            let mut stack = vec![head];
            let mut pages = Vec::new();
            let mut branch_last_at: Option<i64> = None;
            let mut protected = false;
            while let Some(id) = stack.pop() {
                if facts.forest.is_settled(id) {
                    continue;
                }
                if protects(facts, id) {
                    protected = true;
                }
                stack.extend(facts.forest.children(id).iter().rev());
                if facts.forest.is_drawn(id) {
                    let at = activity_at(facts, id);
                    branch_last_at = Some(branch_last_at.map_or(at, |m| m.max(at)));
                    latest_at = latest_at.max(at);
                    pages.push(id);
                }
            }
            if let Some(last_at) = branch_last_at {
                candidates.push((
                    Branch {
                        head,
                        pages,
                        last_at,
                    },
                    protected,
                ));
            }
        }
        let mut active = HashSet::new();
        let mut dormant = Vec::new();
        for (branch, protected) in candidates {
            if protected || latest_at.saturating_sub(branch.last_at) <= RECENT_MS {
                active.insert(branch.head);
            } else {
                dormant.push(branch);
            }
        }
        if dormant.len() < MIN_FOLDED {
            for branch in dormant {
                active.insert(branch.head);
            }
            return Self {
                latest_at,
                active,
                days: Vec::new(),
                page_day: HashMap::new(),
            };
        }
        let mut grouped: BTreeMap<DayKey, (Civil, Vec<Branch>)> = BTreeMap::new();
        for branch in dormant {
            let civil = facts.calendar.civil(branch.last_at);
            let key = DayKey::from_civil(&civil);
            grouped
                .entry(key)
                .or_insert_with(|| (civil, Vec::new()))
                .1
                .push(branch);
        }
        let ref_day = facts.calendar.civil(latest_at);
        let mut days = Vec::with_capacity(grouped.len());
        let mut page_day = HashMap::new();
        for (key, (civil, branches)) in grouped.into_iter().rev() {
            let day_index = days.len();
            for branch in &branches {
                for &page in &branch.pages {
                    page_day.insert(page, day_index);
                }
            }
            days.push(DayGroup {
                key,
                short_label: civil.short_date(&ref_day),
                long_label: civil.label(&ref_day),
                branches,
            });
        }
        Self {
            latest_at,
            active,
            days,
            page_day,
        }
    }

    pub fn has_rail(&self) -> bool {
        !self.days.is_empty()
    }

    pub fn is_active(&self, head: VisitId) -> bool {
        self.active.contains(&head)
    }

    pub fn day(&self, key: &DayKey) -> Option<&DayGroup> {
        self.days.iter().find(|d| d.key == *key)
    }

    pub fn day_of(&self, page: VisitId) -> Option<&DayGroup> {
        self.page_day.get(&page).map(|&i| &self.days[i])
    }

    pub fn recent(&self, at: Option<i64>) -> bool {
        at.is_some_and(|t| self.latest_at.saturating_sub(t) <= RECENT_MS)
    }
}

pub(super) fn activity_at(facts: &Facts<'_>, id: VisitId) -> i64 {
    let visit = facts.forest.visit(id).unwrap();
    facts
        .shown
        .last_at(id)
        .or(visit.opened_at)
        .unwrap_or(visit.created_at)
}

fn protects(facts: &Facts<'_>, id: VisitId) -> bool {
    Some(id) == facts.forest.current()
        || Some(id) == facts.previous
        || facts.pane(id).is_some()
        || facts.playing.contains(&id)
        || facts.forest.is_waiting(id)
        || facts.forest.dot(id).is_some()
        || facts.forest.standing(id).is_some_and(Standing::in_session)
}
