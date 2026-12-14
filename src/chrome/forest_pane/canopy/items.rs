use super::{
    focus::{activity_at, branches_count, DayGroup, DayKey, Focus},
    Level, Unfolded,
};
use crate::{
    browser::{Showings, Standing, TreeId, VisitId},
    chrome::{days::Calendar, view, ChromeFrame},
    forest::{ForestProjection, TreeSummary},
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub(super) struct Facts<'a> {
    pub forest: &'a ForestProjection,
    pub previous: Option<VisitId>,
    pub panes: Option<crate::pages::PanePair>,
    pub live: &'a HashSet<VisitId>,
    /// Pages playing sound. Each keeps its own item at every level, never folded into a site.
    pub playing: &'a HashSet<VisitId>,
    pub shown: &'a Showings,
    pub calendar: &'a dyn Calendar,
}

impl<'a> Facts<'a> {
    pub fn new(frame: &'a ChromeFrame, calendar: &'a dyn Calendar) -> Self {
        Self {
            forest: &frame.forest,
            previous: frame.shown.previous(&frame.forest),
            panes: frame.panes,
            live: &frame.live,
            playing: &frame.playing,
            shown: &frame.shown,
            calendar,
        }
    }

    pub fn pane(&self, id: VisitId) -> Option<&'static str> {
        let panes = self.panes?;
        if id == panes.left {
            Some(if panes.detached { "Main" } else { "Left" })
        } else if id == panes.right {
            Some(if panes.detached { "Window" } else { "Right" })
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Memory {
    Open,
    Visited,
    Waiting,
}

impl Memory {
    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Visited => "visited",
            Self::Waiting => "waiting",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "still open",
            Self::Visited => "visited",
            Self::Waiting => "waiting",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Appearance {
    pub current: bool,
    pub previous: bool,
    pub playing: bool,
    pub memory: Memory,
    pub standing: Standing,
}

#[derive(Debug)]
pub(super) struct Item {
    pub pages: Vec<VisitId>,
    pub parent: Option<usize>,
    pub pane: Option<&'static str>,
    pub appearance: Appearance,
    pub shown: u32,
    pub go: VisitId,
    pub named: bool,
    pub dormant: bool,
    folds: bool,
}

#[derive(Debug)]
pub(super) struct Chip {
    pub key: DayKey,
    pub short_label: String,
    pub long_label: String,
    pub open: bool,
    pub bars: Vec<usize>,
    pub more: usize,
    pub branch_count: usize,
    pub page_count: usize,
    pub pages: Vec<VisitId>,
    pub newest: VisitId,
}

impl Chip {
    fn from_group(facts: &Facts<'_>, group: &DayGroup, open: bool) -> Self {
        let mut by_recency: Vec<_> = group.branches.iter().collect();
        by_recency.sort_by_key(|b| std::cmp::Reverse(b.last_at));
        let bars: Vec<usize> = by_recency.iter().take(12).map(|b| b.pages.len()).collect();
        let more = group.branches.len().saturating_sub(12);
        let newest = group
            .branches
            .iter()
            .flat_map(|b| b.pages.iter().copied())
            .max_by_key(|&id| (activity_at(facts, id), facts.shown.last_shown(id)))
            .unwrap_or(group.branches[0].pages[0]);
        let pages = if open {
            Vec::new()
        } else {
            group
                .branches
                .iter()
                .flat_map(|b| b.pages.iter().copied())
                .collect()
        };
        Self {
            key: group.key.clone(),
            short_label: group.short_label.clone(),
            long_label: group.long_label.clone(),
            open,
            bars,
            more,
            branch_count: group.branches.len(),
            page_count: group.page_count(),
            pages,
            newest,
        }
    }

    pub fn width(&self, level: Level) -> f64 {
        match level {
            Level::Far => 72.,
            Level::Middle => 142.,
            Level::Near | Level::Compact => 158.,
        }
    }

    pub fn height(&self, level: Level) -> f64 {
        match level {
            Level::Far => 26.,
            Level::Middle => 54.,
            Level::Near | Level::Compact => 58.,
        }
    }

    pub fn key(&self, tree: TreeId) -> String {
        format!("d:{}:{}", tree.root(), self.key.wire())
    }

    pub fn paint(&self, tree: TreeId, level: Level, hits: usize) -> Value {
        let key = self.key(tree);
        let sub = if level == Level::Far {
            format!("{}b", self.branch_count)
        } else {
            format!(
                "{} · {}",
                branches_count(self.branch_count),
                view::plural(self.page_count, "page")
            )
        };
        let toggle_act = if self.open { "close" } else { "open" };
        let toggle_label = if self.open {
            format!("Hide {} again", self.short_label)
        } else {
            format!("Show {} here", self.short_label)
        };
        let put_away_label = format!(
            "Put away {} ({})",
            self.short_label,
            branches_count(self.branch_count)
        );
        let tip = format!(
            "{} · {}, {}\n{}",
            self.long_label,
            branches_count(self.branch_count),
            view::plural(self.page_count, "page"),
            if self.open {
                "A click folds these back onto the rail"
            } else {
                "A click shows them here · zoom in to open"
            }
        );
        let mut value = json!({
            "k": key,
            "kind": "day",
            "id": key,
            "tree": tree.root().to_string(),
            "day": self.key.wire(),
            "open": self.open,
            "t": self.short_label,
            "sub": sub,
            "bars": self.bars,
            "more": self.more,
            "pages": self.pages.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "anchorPage": self.newest.to_string(),
            "go": Value::Null,
            "page": Value::Null,
            "menu": [
                {
                    "act": toggle_act,
                    "label": toggle_label,
                    "forest": {
                        "do": "day",
                        "tree": tree.root().to_string(),
                        "day": self.key.wire(),
                        "act": toggle_act,
                    }
                },
                {
                    "act": "put-away",
                    "label": put_away_label,
                    "forest": {
                        "do": "day",
                        "tree": tree.root().to_string(),
                        "day": self.key.wire(),
                        "act": "put-away",
                    }
                }
            ],
            "tip": tip,
        });
        if !self.open && hits > 0 {
            value["hits"] = json!(hits);
        }
        value
    }
}

#[derive(Debug)]
pub(super) struct Folded {
    pub items: Vec<Item>,
    pub rail: Vec<Chip>,
    pub active_children: usize,
}

pub(super) fn site(forest: &ForestProjection, id: VisitId) -> &str {
    let url = &forest.visit(id).unwrap().url;
    let host = url.host_str().unwrap_or(url.scheme());
    host.strip_prefix("www.").unwrap_or(host)
}

struct Folder<'a> {
    facts: &'a Facts<'a>,
    focus: &'a Focus,
    level: Level,
    items: Vec<Item>,
    of: HashMap<VisitId, usize>,
}

impl<'a> Folder<'a> {
    fn push(&mut self, id: VisitId, force_alone: bool, dormant: bool) {
        let notable = Some(id) == self.facts.forest.current()
            || Some(id) == self.facts.previous
            || (self.facts.shown.times(id) >= 3 && self.focus.recent(self.facts.shown.last_at(id)));
        let pane = self.facts.pane(id);
        let alone = force_alone
            || matches!(self.level, Level::Near | Level::Compact)
            || (self.level == Level::Middle && notable)
            || pane.is_some()
            || self.facts.playing.contains(&id);
        let parent: Option<usize> = self
            .facts
            .forest
            .visit(id)
            .unwrap()
            .parent
            .and_then(|p| self.of.get(&p).copied());
        let join = !alone
            && parent.is_some_and(|p| {
                self.items[p].folds
                    && self.items[p].dormant == dormant
                    && site(self.facts.forest, self.items[p].pages[0])
                        == site(self.facts.forest, id)
            });
        let index = if join {
            let index = parent.unwrap();
            self.items[index].pages.push(id);
            index
        } else {
            let index = self.items.len();
            self.items.push(Item {
                pages: vec![id],
                parent,
                pane,
                appearance: Appearance {
                    current: false,
                    previous: false,
                    playing: false,
                    memory: Memory::Visited,
                    standing: Standing::Archived,
                },
                shown: 0,
                go: id,
                named: alone,
                dormant,
                folds: !alone,
            });
            index
        };
        self.of.insert(id, index);
    }

    fn walk(&mut self, start: VisitId, dormant: bool) {
        let mut stack = vec![start];
        while let Some(id) = stack.pop() {
            if self.facts.forest.is_settled(id) {
                continue;
            }
            stack.extend(self.facts.forest.children(id).iter().rev());
            if !self.facts.forest.is_drawn(id) {
                continue;
            }
            self.push(id, false, dormant);
        }
    }
}

pub(super) fn fold(
    facts: &Facts<'_>,
    tree: &TreeSummary,
    focus: &Focus,
    unfolded: &Unfolded,
    level: Level,
) -> Folded {
    let mut folder = Folder {
        facts,
        focus,
        level,
        items: Vec::new(),
        of: HashMap::new(),
    };
    let mut rail = Vec::new();
    let active_children;

    if focus.has_rail() {
        let root = tree.id.root();
        folder.push(root, true, false);
        for &head in facts.forest.children(root) {
            if !facts.forest.is_settled(head) && focus.is_active(head) {
                folder.walk(head, false);
            }
        }
        active_children = folder.items.iter().filter(|i| i.parent == Some(0)).count();
        for group in &focus.days {
            let open = unfolded.is_open(tree.id, &group.key);
            if open {
                for branch in &group.branches {
                    folder.walk(branch.head, true);
                }
            }
            rail.push(Chip::from_group(facts, group, open));
        }
    } else {
        folder.walk(tree.id.root(), false);
        active_children = folder.items.iter().filter(|i| i.parent == Some(0)).count();
    }
    let mut items = folder.items;

    for item in &mut items {
        let standing = item_standing(facts.forest, &item.pages);
        item.appearance = Appearance {
            current: item
                .pages
                .iter()
                .any(|id| Some(*id) == facts.forest.current()),
            previous: item.pages.iter().any(|id| Some(*id) == facts.previous),
            playing: item.pages.iter().any(|id| facts.playing.contains(id)),
            memory: if item.pane.is_some() {
                Memory::Open
            } else if item.pages.iter().all(|id| facts.forest.is_waiting(*id)) {
                Memory::Waiting
            } else if item
                .pages
                .iter()
                .any(|id| facts.live.contains(id) || Some(*id) == facts.forest.current())
            {
                Memory::Open
            } else {
                Memory::Visited
            },
            standing,
        };
        item.shown = item
            .pages
            .iter()
            .map(|id| facts.shown.times(*id))
            .max()
            .unwrap_or(0);
        item.go = item
            .pages
            .iter()
            .copied()
            .max_by_key(|id| facts.shown.last_shown(*id))
            .filter(|id| facts.shown.last_shown(*id).is_some())
            .unwrap_or(item.pages[0]);
    }

    #[cfg(debug_assertions)]
    {
        let mut expected = HashSet::new();
        let mut stack = vec![tree.id.root()];
        while let Some(id) = stack.pop() {
            if facts.forest.is_settled(id) {
                continue;
            }
            stack.extend(facts.forest.children(id).iter().rev());
            if facts.forest.is_drawn(id) {
                expected.insert(id);
            }
        }
        let mut seen = HashSet::new();
        for &id in items
            .iter()
            .flat_map(|i| &i.pages)
            .chain(rail.iter().flat_map(|c| &c.pages))
        {
            debug_assert!(expected.contains(&id), "emitted unexpected page {id}");
            debug_assert!(seen.insert(id), "emitted duplicate page {id}");
        }
        debug_assert_eq!(seen.len(), expected.len(), "missing drawn pages in fold");
    }

    Folded {
        items,
        rail,
        active_children,
    }
}

pub(super) fn size(shown: u32, base: f64) -> f64 {
    (base * (1. + 0.3 * f64::from(shown.max(1)).log2()).min(2.1)).round()
}

impl Item {
    pub fn width(&self, level: Level) -> f64 {
        match level {
            Level::Near => 316.,
            Level::Compact => 236.,
            Level::Far if self.appearance.current || self.pane.is_some() => 80.,
            Level::Far => {
                size(self.shown, level.metrics().icon)
                    + (19. + self.pages.len().to_string().len() as f64 * 6.).max(30.)
            }
            Level::Middle
                if self.appearance.current || self.pane.is_some() || self.appearance.previous =>
            {
                size(self.shown, level.metrics().icon) + 12. + 8. + 160.
            }
            Level::Middle if self.named || self.pages.len() > 1 => {
                let mark = size(self.shown, level.metrics().icon)
                    + if self.pages.len() > 1 {
                        26. + self.pages.len().to_string().len() as f64 * 6.
                    } else {
                        12.
                    };
                mark + 8. + 124.
            }
            _ => size(self.shown, level.metrics().icon) + 30.,
        }
    }

    pub fn height(&self, level: Level) -> f64 {
        if level == Level::Compact {
            return 46.;
        }
        if level == Level::Near {
            match self.appearance.memory {
                Memory::Open => 226.,
                Memory::Waiting => 162.,
                Memory::Visited => 94.,
            }
        } else {
            size(self.shown, level.metrics().icon) + 10.
        }
    }

    pub fn extent(&self, level: Level) -> (f64, f64) {
        let half = self.height(level) / 2.;
        if level == Level::Near {
            return (half, half);
        }
        let tagged = self.pane.is_some()
            || self.appearance.current
            || (self.appearance.previous && level != Level::Far);
        let above = if tagged {
            if level == Level::Compact {
                52.
            } else if level == Level::Far {
                40.
            } else {
                50.
            }
        } else {
            half
        };
        (above, half)
    }

    pub fn key(&self) -> String {
        format!("{}:{}", if self.folds { "r" } else { "p" }, self.pages[0])
    }

    pub fn paint(&self, facts: &Facts<'_>, level: Level) -> Value {
        let page = facts.forest.visit(self.go).unwrap();
        let site = site(facts.forest, self.go);
        let run = level == Level::Far || (self.pages.len() > 1 && level == Level::Middle);
        let title = if level == Level::Far {
            None
        } else if run {
            Some(site.to_owned())
        } else if self.named {
            Some(page.label().to_owned())
        } else {
            None
        };
        let status_label = if self.appearance.standing == Standing::Archived
            && self.appearance.memory == Memory::Visited
        {
            "archived"
        } else {
            self.appearance.memory.label()
        };
        let sub = match level {
            Level::Far => None,
            Level::Middle if run => Some(view::plural(self.pages.len(), "page")),
            Level::Middle => (self.shown > 1).then(|| format!("shown {}×", self.shown)),
            Level::Near | Level::Compact => Some(format!(
                "{site} · {}{}",
                if self.appearance.playing {
                    "playing sound"
                } else {
                    status_label
                },
                if self.shown > 1 {
                    format!(" · {}×", self.shown)
                } else {
                    String::new()
                }
            )),
        };
        let mut tip = format!("{}\n{site} · {status_label}", page.label());
        if let Some(pane) = self.pane {
            tip.push_str(&format!(" · {pane}"));
            if self.appearance.current {
                tip.push_str(" (selected)");
            }
        }
        if self.appearance.playing {
            tip.push_str(" · playing sound");
        }
        if run {
            tip.push_str(&format!(
                "\n{} · A click opens {}",
                view::plural(self.pages.len(), "page"),
                page.label()
            ));
        }
        if self.shown > 1 {
            tip.push_str(&format!("\nshown {} times", self.shown));
        }
        let edge = if self.appearance.memory == Memory::Waiting {
            "waiting"
        } else if self.dormant {
            "dormant"
        } else {
            "plain"
        };
        let mut value = json!({
            "k": self.key(),
            "kind": if run { "run" } else { "page" },
            "go": self.go.to_string(),
            "page": self.go.to_string(),
            "anchorPage": if self.appearance.current {
                facts.forest.current().unwrap()
            } else {
                self.go
            }.to_string(),
            "pages": self.pages.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "st": self.appearance.memory.name(),
            "standing": self.appearance.standing.as_str(),
            "current": self.appearance.current,
            "playing": self.appearance.playing,
            "previous": self.appearance.previous,
            "sz": size(self.shown, level.metrics().icon),
            "t": title,
            "sub": sub,
            "n": run.then_some(self.pages.len()),
            "tags": ([
                self.pane.or(self.appearance.current.then_some("You are here")),
                (self.appearance.previous && level != Level::Far).then_some("Back"),
            ].into_iter().flatten().collect::<Vec<_>>()),
            "tip": tip,
            "url": page.url.as_str(),
            "e": edge,
        });
        if let Some(pane) = self.pane {
            value["pane"] = json!(pane);
        }
        if self.dormant {
            value["dormant"] = json!(true);
        }
        value
    }
}

fn item_standing(forest: &ForestProjection, pages: &[VisitId]) -> Standing {
    let mut best = Standing::Archived;
    for &id in pages {
        match forest.standing(id).unwrap_or(Standing::Archived) {
            Standing::Pinned => return Standing::Pinned,
            Standing::Active => best = Standing::Active,
            Standing::Waiting if best == Standing::Archived => best = Standing::Waiting,
            Standing::Waiting | Standing::Archived => {}
        }
    }
    best
}
