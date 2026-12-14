mod focus;
mod items;
mod place;

use super::{Reply, Room};
use crate::{
    browser::{DormantBatch, TreeId, Visit, VisitId},
    chrome::{days::Calendar, tree_card, view, ChromeFrame, ChromeIntent},
    forest::{ForestProjection, TreeSummary},
};
use anyhow::{bail, Context, Result};
use focus::{DayKey, Focus};
use items::Facts;
pub use place::Layout;
use place::Point;
use serde_json::{json, Value};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::chrome) enum Level {
    Far,
    Middle,
    Near,
    Compact,
}

struct Band {
    min: f64,
    max: f64,
    rest: f64,
}

impl Level {
    const ALL: [Self; 3] = [Self::Far, Self::Middle, Self::Near];
    fn name(self) -> &'static str {
        match self {
            Self::Far => "far",
            Self::Middle => "middle",
            Self::Near | Self::Compact => "near",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Far => "Far",
            Self::Middle => "Middle",
            Self::Near => "Pages",
            Self::Compact => "Near",
        }
    }
    fn band(self) -> Band {
        match self {
            Self::Far => Band {
                min: 0.42,
                max: 0.8,
                rest: 0.62,
            },
            Self::Middle => Band {
                min: 0.8,
                max: 1.55,
                rest: 1.15,
            },
            Self::Near | Self::Compact => Band {
                min: 1.55,
                max: 2.6,
                rest: 1.9,
            },
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.name() == s)
    }
    fn hint(self) -> &'static str {
        match self {
            Self::Far => "every open tree, one mark per site",
            Self::Middle => "sites folded, the pages that matter named",
            Self::Near | Self::Compact => "every page in the tree",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::chrome) enum DayAct {
    Open,
    Close,
    PutAway,
}

#[derive(Debug)]
pub(in crate::chrome) enum Input {
    Zoom {
        level: Level,
        request: u64,
        anchor: Option<VisitId>,
    },
    Go(VisitId),
    Layout(Layout),
    Day {
        tree: TreeId,
        day: DayKey,
        act: DayAct,
    },
    Reveal,
}

impl Input {
    pub fn parse(m: &Value) -> Result<Option<Self>> {
        Ok(match m["do"].as_str() {
            Some("layout") => Some(Self::Layout(
                Layout::parse(m["layout"].as_str().unwrap_or_default())
                    .context("Unknown map layout")?,
            )),
            Some("go") => Some(Self::Go(m["id"].as_str().context("Missing page")?.parse()?)),
            Some("zoom") => Some(Self::Zoom {
                level: Level::parse(m["level"].as_str().unwrap_or_default())
                    .context("Unknown zoom level")?,
                request: m["request"].as_u64().context("Missing zoom request")?,
                anchor: m["anchor"].as_str().map(str::parse).transpose()?,
            }),
            Some("day") => Some(Self::Day {
                tree: TreeId(m["tree"].as_str().context("Missing tree")?.parse()?),
                day: DayKey::parse(m["day"].as_str().unwrap_or_default())
                    .context("Invalid day key")?,
                act: match m["act"].as_str() {
                    Some("open") => DayAct::Open,
                    Some("close") => DayAct::Close,
                    Some("put-away") => DayAct::PutAway,
                    _ => bail!("Unknown day action"),
                },
            }),
            Some("reveal") => Some(Self::Reveal),
            _ => None,
        })
    }
}

#[derive(Default)]
pub(super) struct Unfolded(HashSet<(TreeId, DayKey)>);

impl Unfolded {
    pub fn is_open(&self, tree: TreeId, key: &DayKey) -> bool {
        self.0.contains(&(tree, key.clone()))
    }

    pub fn set(&mut self, tree: TreeId, key: DayKey, open: bool) {
        if open {
            self.0.insert((tree, key));
        } else {
            self.0.remove(&(tree, key));
        }
    }
}

#[derive(Default)]
struct Find {
    raw: String,
    key: String,
    last: Option<VisitId>,
    seq: u64,
}

pub(super) struct State {
    level: Level,
    request: u64,
    anchor: Option<VisitId>,
    focus_tree: Option<TreeId>,
    unfolded: Unfolded,
    find: Find,
}

impl Default for State {
    fn default() -> Self {
        Self {
            level: Level::Middle,
            request: 0,
            anchor: None,
            focus_tree: None,
            unfolded: Unfolded::default(),
            find: Find::default(),
        }
    }
}

fn ordered_trees(frame: &ChromeFrame, focus_tree: Option<TreeId>) -> Vec<&TreeSummary> {
    let forest = &frame.forest;
    let lead = focus_tree
        .filter(|id| forest.tabs().iter().any(|t| t.id == *id))
        .or_else(|| forest.current().and_then(|id| forest.tree_of(id)));
    let mut trees: Vec<_> = forest.tabs().iter().collect();
    let other = frame.panes.and_then(|panes| {
        let peer = if Some(panes.left) == forest.current() {
            panes.right
        } else {
            panes.left
        };
        forest.tree_of(peer)
    });
    trees.sort_by_key(|t| (Some(t.id) != lead, Some(t.id) != other));
    trees
}

fn page_matches(visit: &Visit, key: &str) -> bool {
    !key.is_empty()
        && (visit.title.to_lowercase().contains(key)
            || visit.url.as_str().to_lowercase().contains(key))
}

fn tree_pages_in_paint_order(facts: &Facts<'_>, tree: &TreeSummary, focus: &Focus) -> Vec<VisitId> {
    let mut pages = Vec::new();
    let root = tree.id.root();
    if focus.has_rail() {
        pages.push(root);
        for &head in facts.forest.children(root) {
            if !facts.forest.is_settled(head) && focus.is_active(head) {
                collect_drawn(facts.forest, head, &mut pages);
            }
        }
        for group in &focus.days {
            for branch in &group.branches {
                pages.extend(&branch.pages);
            }
        }
    } else {
        collect_drawn(facts.forest, root, &mut pages);
    }
    pages
}

fn collect_drawn(forest: &ForestProjection, start: VisitId, out: &mut Vec<VisitId>) {
    let mut stack = vec![start];
    while let Some(id) = stack.pop() {
        if forest.is_settled(id) {
            continue;
        }
        stack.extend(forest.children(id).iter().rev());
        if forest.is_drawn(id) {
            out.push(id);
        }
    }
}

impl State {
    pub fn page_overview() -> Self {
        Self {
            level: Level::Near,
            ..Self::default()
        }
    }

    pub fn focus_tree(&mut self, tree: TreeId) {
        self.focus_tree = Some(tree);
    }

    pub fn query(&self) -> &str {
        &self.find.raw
    }

    pub fn find(&mut self, query: String) -> bool {
        if query == self.find.raw {
            return false;
        }
        let key = query.trim().to_lowercase();
        if key != self.find.key {
            self.find.last = None;
        }
        self.find.raw = query;
        self.find.key = key;
        true
    }

    pub fn escape(&mut self) -> bool {
        if self.find.raw.is_empty() {
            return false;
        }
        self.find.raw.clear();
        self.find.key.clear();
        self.find.last = None;
        true
    }

    fn unfold_around(&mut self, anchor: Option<VisitId>, facts: &Facts<'_>) {
        let Some(page) = anchor else { return };
        let Some(tree) = facts
            .forest
            .tree_of(page)
            .and_then(|id| facts.forest.tree(id))
            .filter(|t| t.place.is_tab())
        else {
            return;
        };
        let focus = Focus::of(facts, tree);
        if let Some(group) = focus.day_of(page) {
            self.unfolded.set(tree.id, group.key.clone(), true);
        }
    }

    pub fn input(&mut self, input: Input, frame: &ChromeFrame, calendar: &dyn Calendar) -> Reply {
        match input {
            Input::Layout(layout) => return Reply::Act(ChromeIntent::SetCanopyLayout(layout)),
            Input::Zoom {
                level,
                request,
                anchor,
            } => {
                if request > self.request {
                    if level == Level::Near && self.level != Level::Near {
                        self.unfold_around(anchor, &Facts::new(frame, calendar));
                    }
                    self.level = level;
                    self.request = request;
                    self.anchor = anchor;
                }
            }
            Input::Go(id) => {
                if frame.forest.is_drawn(id)
                    && frame
                        .forest
                        .tree_of(id)
                        .and_then(|t| frame.forest.tree(t))
                        .is_some_and(|t| t.place.is_tab())
                {
                    return if Some(id) == frame.forest.current() {
                        Reply::Return
                    } else {
                        Reply::Go(ChromeIntent::Restore(id))
                    };
                }
            }
            Input::Day { tree, day, act } => {
                let facts = Facts::new(frame, calendar);
                let Some(summary) = frame.forest.tree(tree).filter(|t| t.place.is_tab()) else {
                    return Reply::Unchanged;
                };
                let focus = Focus::of(&facts, summary);
                let Some(group) = focus.day(&day) else {
                    return Reply::Unchanged;
                };
                match act {
                    DayAct::Open => self.unfolded.set(tree, day, true),
                    DayAct::Close => self.unfolded.set(tree, day, false),
                    DayAct::PutAway => {
                        return Reply::Act(ChromeIntent::PutAwayDormant(DormantBatch {
                            tree,
                            heads: group.heads(),
                            label: group.put_away_label(),
                        }));
                    }
                }
            }
            Input::Reveal => {
                if self.find.key.is_empty() {
                    return Reply::Unchanged;
                }
                let facts = Facts::new(frame, calendar);
                let trees = ordered_trees(frame, self.focus_tree);
                let mut matches: Vec<(TreeId, VisitId, Option<DayKey>)> = Vec::new();
                for tree in &trees {
                    let focus = Focus::of(&facts, tree);
                    for id in tree_pages_in_paint_order(&facts, tree, &focus) {
                        if frame
                            .forest
                            .visit(id)
                            .is_some_and(|v| page_matches(v, &self.find.key))
                        {
                            let day = focus.day_of(id).map(|g| g.key.clone());
                            matches.push((tree.id, id, day));
                        }
                    }
                }
                if matches.is_empty() {
                    return Reply::Unchanged;
                }
                let next_index = self
                    .find
                    .last
                    .and_then(|last| matches.iter().position(|&(_, id, _)| id == last))
                    .map_or(0, |i| (i + 1) % matches.len());
                let (tree_id, page_id, day) = &matches[next_index];
                if let Some(day) = day {
                    self.unfolded.set(*tree_id, day.clone(), true);
                }
                self.find.last = Some(*page_id);
                self.find.seq += 1;
            }
        }
        Reply::Unchanged
    }

    pub fn value(&self, frame: &ChromeFrame, room: Room, calendar: &dyn Calendar) -> Value {
        let display_level = |l| {
            if l == Level::Near && !frame.page_windows {
                Level::Compact
            } else {
                l
            }
        };
        let level = display_level(self.level);
        let forest = &frame.forest;
        let facts = Facts::new(frame, calendar);
        let current = forest.current().and_then(|id| forest.tree_of(id));
        let trees = ordered_trees(frame, self.focus_tree);
        let folded: Vec<_> = trees
            .iter()
            .map(|t| {
                let focus = Focus::of(&facts, t);
                items::fold(&facts, t, &focus, &self.unfolded, level)
            })
            .collect();
        let placed = frame.canopy_layout.place(level, &folded, room);

        let hits: HashSet<VisitId> = if self.find.key.is_empty() {
            HashSet::new()
        } else {
            folded
                .iter()
                .flat_map(|f| {
                    f.items
                        .iter()
                        .flat_map(|i| i.pages.iter().copied())
                        .chain(f.rail.iter().flat_map(|c| c.pages.iter().copied()))
                })
                .filter(|&id| {
                    forest
                        .visit(id)
                        .is_some_and(|v| page_matches(v, &self.find.key))
                })
                .collect()
        };

        let mut values = Vec::new();
        let mut points = Vec::new();
        let mut home = None;
        let mut panes = Vec::new();
        let mut anchor = None;
        let mut visits = serde_json::Map::new();
        for (t, tree) in trees.iter().enumerate() {
            let p = placed.trees[t];
            values.push(json!({
                "k": format!("t:{}", tree.id.root()),
                "kind": "tree",
                "id": tree.id.root().to_string(),
                "t": tree.title,
                "tip": format!("{} · {}",tree.title, view::plural(tree.page_count, "page")),
                "sub": view::plural(tree.page_count, "page"),
                "current": Some(tree.id) == current,
                "menu": tree_card::menu(tree),
                "x": p.x,
                "y": p.y,
                "w": 180,
                "h": 24,
            }));
            points.push(p);
            let offset = values.len();
            for (i, item) in folded[t].items.iter().enumerate() {
                let p = placed.items[t][i];
                let index = values.len();
                if item.appearance.current {
                    home = Some((t, i));
                }
                if item.pane.is_some() && self.focus_tree.is_none() {
                    panes.push((p, item));
                }
                if self.anchor.is_some_and(|id| item.pages.contains(&id)) {
                    anchor = Some(index);
                }
                let mut value = item.paint(&facts, level);
                if item.pages.iter().any(|id| hits.contains(id)) {
                    value["hit"] = json!(true);
                }
                value["x"] = json!(p.x);
                value["y"] = json!(p.y);
                value["w"] = json!(item.width(level));
                value["h"] = json!(item.height(level));
                value["up"] = json!(item.parent.map(|p| p + offset));
                for id in &item.pages {
                    if Some(tree.id) != current {
                        visits.insert(
                            id.to_string(),
                            view::visit_value(
                                forest,
                                forest.visit(*id).unwrap(),
                                &frame.loaded,
                                &frame.live,
                                &frame.playing,
                                view::visit_muted(frame, *id),
                            ),
                        );
                    }
                }
                points.push(Point { x: p.x, y: p.y });
                values.push(value);
            }
            for (c, chip) in folded[t].rail.iter().enumerate() {
                let stop = &placed.rails[t][c];
                let index = values.len();
                if self.anchor.is_some_and(|id| chip.pages.contains(&id)) {
                    anchor = Some(index);
                }
                let chip_hits = chip.pages.iter().filter(|id| hits.contains(id)).count();
                let mut value = chip.paint(tree.id, level, chip_hits);
                value["x"] = json!(stop.at.x);
                value["y"] = json!(stop.at.y);
                value["w"] = json!(chip.width(level));
                value["h"] = json!(chip.height(level));
                value["up"] = json!((!folded[t].items.is_empty()).then_some(offset));
                value["e"] = json!(if stop.via.is_empty() { "none" } else { "rail" });
                value["via"] = json!(stop.via.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>());
                points.push(stop.at);
                values.push(value);
            }
        }
        for (value, nav) in values.iter_mut().zip(place::neighbours(&points)) {
            value["nav"] = json!(nav);
        }
        let b = level.band();
        let back = facts
            .previous
            .and_then(|id| forest.visit(id))
            .map(|v| json!({"id": v.id.to_string(), "label": "Back to", "title": v.label()}));
        let find_value = (!self.find.key.is_empty()).then(|| {
            let count = hits.len();
            json!({
                "query": self.find.raw,
                "count": if count == 1 { "1 match".into() } else { format!("{count} matches") },
            })
        });
        let focus_home = self.focus_tree.and_then(|target| {
            let t = trees.iter().position(|tree| tree.id == target)?;
            let items = &folded[t].items;
            let idx = items
                .iter()
                .position(|item| item.appearance.current)
                .or_else(|| {
                    items
                        .iter()
                        .position(|item| item.pages.contains(&trees[t].last_visit))
                })
                .or_else(|| (!items.is_empty()).then_some(0))?;
            Some((t, idx))
        });
        let home = focus_home.or(home);
        let bounds = placed.fit(home);
        let full_tree = bounds.filter(|area| {
            level == Level::Near
                && area.x1 - area.x0 <= room.width - 24.
                && area.y1 - area.y0 <= room.height - 24.
        });
        let (pan, k) = if let Some(area) = full_tree {
            (
                [
                    (room.width - area.x0 - area.x1) / 2.,
                    (room.height - area.y0 - area.y1) / 2.,
                ],
                b.rest,
            )
        } else {
            place::pane_camera(&panes, room, level)
                .unwrap_or_else(|| (place::camera(&placed, home, room, 1.), b.rest))
        };
        let fit = bounds.map(|b| [b.x0, b.y0, b.x1, b.y1]);
        let reveal = self
            .find
            .last
            .map(|id| json!({"seq": self.find.seq, "page": id.to_string()}));
        json!({
            "level": level.name(),
            "layout": frame.canopy_layout.name(),
            "focusedTree": self.focus_tree.map(|t| t.root().to_string()),
            "hint": level.hint(),
            "field": {"label": "Find in Canopy", "placeholder": "Find a page in open trees"},
            "find": find_value,
            "items": values,
            "visits": visits,
            "back": back,
            "edge": frame.canopy_layout.edge(),
            "css": level.metrics().css(),
            "levels": Level::ALL.map(|l| {
                let l = display_level(l);
                let b = l.band();
                json!({"level": l.name(), "label": l.label(), "min": b.min, "max": b.max, "rest": b.rest})
            }),
            "legend": [
                ["current", if frame.panes.is_some() { "selected pane" } else { "you are here" }],
                ["previous", "where you were"],
                ["open", "still open"],
                ["visited", "visited"],
                ["waiting", "waiting"],
                ["playing", "playing sound"],
                ["dormant", "older days"],
            ],
            "layouts": Layout::choices(),
            "help": "wheel zooms · drag moves · a click goes to the page · 0 fits",
            "place": {
                "request": self.request,
                "anchor": anchor,
                "page": self.anchor.map(|id| id.to_string()),
                "pan": pan,
                "k": k,
                "fit": fit,
                "reveal": reveal,
            }
        })
    }
}

#[cfg(test)]
mod tests;
