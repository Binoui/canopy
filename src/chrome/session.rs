use serde_json::{json, Value};

use super::{strip::Previous, ChromeFrame};
use crate::{
    browser::{Standing, Visit, VisitId, VisitState},
    forest::{ForestProjection, TreeSummary},
};

#[derive(Clone, Copy, Debug)]
pub(super) struct TopRow {
    pub pad: i32,
    pub gap: i32,
    pub chip_min: i32,
    pub chip_max: i32,
    pub back: i32,
    pub overflow: i32,
    pub whole: i32,
}

pub(super) const TOP_ROW: TopRow = TopRow {
    pad: 8,
    gap: 8,
    chip_min: 120,
    chip_max: 210,
    back: 120,
    overflow: 44,
    whole: 132,
};

pub(super) fn stylesheet() -> String {
    format!(
        "#session-top-row{{--session-row-pad:{}px;--session-chip-gap:{}px;--session-chip-min:{}px;--session-chip-max:{}px;--session-back-width:{}px;--session-overflow-width:{}px;--session-whole-width:{}px}}\n",
        TOP_ROW.pad,
        TOP_ROW.gap,
        TOP_ROW.chip_min,
        TOP_ROW.chip_max,
        TOP_ROW.back,
        TOP_ROW.overflow,
        TOP_ROW.whole,
    )
}

// A small slice of the resting path and its forks. Keep the mark bounded even
// for trees with thousands of pages. Each column holds up to three side shoots.
pub(super) fn shape(forest: &ForestProjection, tree: &TreeSummary) -> Vec<usize> {
    let mut path = Vec::with_capacity(4);
    let mut at = Some(tree.last_visit);
    // Keep the forks nearest the current page when a long trail is folded.
    let mut linear = 0;
    while let Some(id) = at {
        let forks = forest
            .children(id)
            .len()
            .saturating_sub(usize::from(!path.is_empty()))
            .min(3);
        if path.is_empty() || forks > 0 {
            path.push(forks);
        } else {
            linear += 1;
        }
        if path.len() == 4 || linear == 64 {
            break;
        }
        at = forest.visit(id).and_then(|v| v.parent);
    }
    path.resize((path.len() + linear).min(4), 0);
    path.reverse();
    path
}

// Inactive visits stay out of the normal chrome frame. Read them only for a
// requested preview or an explicit search, and never search closed trees.
pub(super) fn directory(forest: &ForestProjection, tree: Option<&str>, query: &str) -> Value {
    let mut pages = Vec::new();
    let query = query.trim().to_lowercase();
    for tab in forest.tabs() {
        let root = tab.id.root().to_string();
        if tree.is_some_and(|id| id != root) {
            continue;
        }
        let mut stack = vec![tab.id.root()];
        while let Some(id) = stack.pop() {
            stack.extend(forest.children(id).iter().rev().copied());
            if !forest.is_drawn(id) && tab.last_visit != id {
                continue;
            }
            let Some(v) = forest.visit(id) else { continue };
            if tree.is_none()
                && (query.is_empty()
                    || !(v.label().to_lowercase().contains(&query)
                        || v.url.host_str().is_some_and(|host| host.contains(&query))))
            {
                continue;
            }
            pages.push(json!({
                "tree": root, "id": id.to_string(), "title": v.label(),
                "url": v.url.as_str(), "pinned": forest.standing(id) == Some(Standing::Pinned),
            }));
            if tree.is_none() && pages.len() >= 80 {
                return Value::Array(pages);
            }
        }
    }
    Value::Array(pages)
}

pub(super) fn value(frame: &ChromeFrame, row_width: i32) -> Value {
    let open = OpenTree::of(frame);
    json!({
        "open": open.as_ref().map(|open| open.value(row_width)),
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Indent(u8);

impl Indent {
    const MAX: u8 = 3;

    fn of(depth: usize) -> Self {
        Self(depth.min(Self::MAX as usize) as u8)
    }
}

struct OpenTree<'f> {
    tree: &'f TreeSummary,
    current: Option<VisitId>,
    outline: Vec<String>,
    pinned: Vec<PageFace<'f>>,
    list: Vec<PageFace<'f>>,
    back: Option<BackJump<'f>>,
    whole: WholeTree,
}

struct PageFace<'f> {
    id: VisitId,
    visit: &'f Visit,
    standing: Standing,
    current: bool,
    indent: Indent,
    nested: bool,
    waiting: bool,
    unread: bool,
    loaded: bool,
    playing: bool,
    pinned_at: Option<i64>,
}

struct BackJump<'f> {
    from: VisitId,
    to: VisitId,
    visit: &'f Visit,
}

struct WholeTree {
    pages: usize,
    hidden: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct TopFit {
    pub visible: usize,
    pub overflow: usize,
}

impl TopFit {
    pub(super) fn compute(chips: usize, has_back: bool, row_width: i32) -> Self {
        if chips == 0 {
            return Self {
                visible: 0,
                overflow: 0,
            };
        }
        let back_reserved = if has_back {
            TOP_ROW.back + TOP_ROW.gap
        } else {
            0
        };
        let usable =
            (row_width - TOP_ROW.pad * 2 - TOP_ROW.whole - back_reserved - TOP_ROW.gap).max(0);
        let needed_for = |count: usize| -> i32 {
            if count == 0 {
                0
            } else {
                let count = count as i32;
                count * TOP_ROW.chip_min + (count - 1) * TOP_ROW.gap
            }
        };
        if needed_for(chips) <= usable {
            return Self {
                visible: chips,
                overflow: 0,
            };
        }
        let budget = (usable - TOP_ROW.overflow - TOP_ROW.gap).max(0);
        let step = TOP_ROW.chip_min + TOP_ROW.gap;
        let fit = if budget < TOP_ROW.chip_min {
            0
        } else {
            ((budget + TOP_ROW.gap) / step) as usize
        };
        let visible = fit.min(chips.saturating_sub(1));
        Self {
            visible,
            overflow: chips - visible,
        }
    }
}

impl<'f> OpenTree<'f> {
    fn of(frame: &'f ChromeFrame) -> Option<Self> {
        let forest = &frame.forest;
        let current = forest.current();
        let tree = current
            .and_then(|id| forest.tree_of(id))
            .and_then(|id| forest.tree(id))
            .filter(|tree| tree.place.is_tab())?;

        let mut pinned = Vec::new();
        let mut list = Vec::new();
        let mut outline = Vec::new();
        let mut list_depths = Vec::new();
        let mut stack = vec![(tree.id.root(), 0usize)];
        while let Some((id, depth)) = stack.pop() {
            let Some(visit) = forest.visit(id) else {
                continue;
            };
            let standing = forest.standing(id).unwrap_or_else(|| Standing::of(visit));
            if forest.is_drawn(id) || current == Some(id) {
                outline.push(id.to_string());
            }
            match standing {
                Standing::Pinned => {
                    pinned.push(PageFace::new(frame, visit, standing, current, Indent(0)));
                }
                Standing::Active | Standing::Waiting => {
                    list.push(PageFace::new(
                        frame,
                        visit,
                        standing,
                        current,
                        Indent::of(depth),
                    ));
                    list_depths.push(depth);
                }
                Standing::Archived => {}
            }
            let mut children: Vec<VisitId> = forest.children(id).to_vec();
            children.sort_by_key(|&child| {
                let created_at = forest.visit(child).map_or(0, |v| v.created_at);
                let branch = forest.visit(child).is_some_and(|v| v.branch_start);
                (branch, created_at, child.to_string())
            });
            for child in children.into_iter().rev() {
                stack.push((child, depth + 1));
            }
        }
        for i in 1..list.len() {
            list[i].nested = list_depths[i] > list_depths[i - 1];
        }
        pinned.sort_by(|a, b| {
            let a_since = a.pinned_at.unwrap_or(a.visit.created_at);
            let b_since = b.pinned_at.unwrap_or(b.visit.created_at);
            a_since
                .cmp(&b_since)
                .then_with(|| a.visit.created_at.cmp(&b.visit.created_at))
                .then_with(|| a.id.to_string().cmp(&b.id.to_string()))
        });
        let back = frame.reading.as_ref().and_then(|reading| {
            let Previous::Page(to) = reading.previous.as_ref()? else {
                return None;
            };
            let to = *to;
            let from = reading.here;
            if to == from
                || forest.tree_of(from) != Some(tree.id)
                || forest.tree_of(to) != Some(tree.id)
            {
                return None;
            }
            if pinned.iter().any(|p| p.id == to) || list.iter().any(|p| p.id == to) {
                return None;
            }
            let visit = forest.visit(to)?;
            Some(BackJump { from, to, visit })
        });
        let whole = WholeTree {
            pages: tree.page_count,
            hidden: tree.archived,
        };
        Some(Self {
            tree,
            current,
            outline,
            pinned,
            list,
            back,
            whole,
        })
    }

    fn list_label(&self) -> String {
        let open_count = self
            .list
            .iter()
            .filter(|p| p.standing == Standing::Active)
            .count();
        let waiting_count = self
            .list
            .iter()
            .filter(|p| p.standing == Standing::Waiting)
            .count();
        match (open_count, waiting_count) {
            (0, 0) => "Pages".to_owned(),
            (o, 0) => format!("{o} open"),
            (0, w) => format!("{w} waiting"),
            (o, w) => format!("{o} open, {w} waiting"),
        }
    }

    fn value(&self, row_width: i32) -> Value {
        let pinned: Vec<Value> = self.pinned.iter().map(PageFace::value).collect();
        let list: Vec<Value> = self.list.iter().map(PageFace::value).collect();
        let fit = TopFit::compute(
            self.pinned.len() + self.list.len(),
            self.back.is_some(),
            row_width,
        );
        json!({
            "tree": self.tree.id.root().to_string(),
            "title": self.tree.title,
            "current": self.current.map(|id| id.to_string()),
            "pinned": pinned,
            "list": list,
            "outline": self.outline,
            "listLabel": self.list_label(),
            "back": self.back.as_ref().map(BackJump::value),
            "whole": self.whole.value(),
            "fit": {
                "visible": fit.visible,
                "overflow": fit.overflow,
            },
        })
    }
}

impl<'f> PageFace<'f> {
    fn new(
        frame: &'f ChromeFrame,
        visit: &'f Visit,
        standing: Standing,
        current: Option<VisitId>,
        indent: Indent,
    ) -> Self {
        let id = visit.id;
        let unread = visit.state == VisitState::Queued;
        let waiting = standing == Standing::Waiting || (standing == Standing::Pinned && unread);
        let is_current = current == Some(id);
        let loaded = if unread {
            frame.loaded.contains(&id)
        } else {
            frame.live.contains(&id) || is_current
        };
        let pinned_at = (standing == Standing::Pinned)
            .then(|| visit.seat.map(|mark| mark.since))
            .flatten();
        Self {
            id,
            visit,
            standing,
            current: is_current,
            indent,
            nested: false,
            waiting,
            unread,
            loaded,
            playing: frame.playing.contains(&id),
            pinned_at,
        }
    }

    fn label(&self) -> String {
        let mut parts = vec![self.visit.label().to_owned()];
        if self.standing == Standing::Pinned {
            parts.push("pinned".to_owned());
        }
        if self.waiting {
            parts.push(if self.loaded {
                "waiting, loaded".to_owned()
            } else {
                "waiting, not loaded".to_owned()
            });
        }
        if self.playing {
            parts.push("playing sound".to_owned());
        }
        parts.join(", ")
    }

    fn value(&self) -> Value {
        json!({
            "id": self.id.to_string(),
            "title": self.visit.label(),
            "url": self.visit.url.as_str(),
            "standing": self.standing.as_str(),
            "current": self.current,
            "indent": self.indent.0,
            "nested": self.nested,
            "waiting": self.waiting,
            "unread": self.unread,
            "loaded": self.loaded,
            "playing": self.playing,
            "label": self.label(),
        })
    }
}

impl BackJump<'_> {
    fn value(&self) -> Value {
        let title = self.visit.label();
        json!({
            "from": self.from.to_string(),
            "id": self.to.to_string(),
            "title": title,
            "url": self.visit.url.as_str(),
            "label": format!("Back to {title}"),
        })
    }
}

impl WholeTree {
    fn label(&self) -> String {
        let pages = if self.pages == 1 {
            "1 page".to_owned()
        } else {
            format!("{} pages", self.pages)
        };
        if self.hidden == 0 {
            format!("Whole tree, {pages}")
        } else {
            format!("Whole tree, {pages}, {} not listed here", self.hidden)
        }
    }

    fn value(&self) -> Value {
        json!({
            "pages": self.pages,
            "hidden": self.hidden,
            "label": self.label(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        browser::{Seat, SeatMark, Snapshot, Spot, ThemeMode, TreeId, TreeState},
        chrome::strip::Reading,
        forest::ForestProjection,
    };

    fn make_visit(
        id: VisitId,
        parent: Option<VisitId>,
        created_at: i64,
        state: VisitState,
        seat: Option<SeatMark>,
        title: &str,
    ) -> Visit {
        Visit {
            id,
            parent,
            url: url::Url::parse(&format!("https://example.org/{created_at}")).unwrap(),
            title: title.to_owned(),
            created_at,
            opened_at: (state == VisitState::Opened).then_some(created_at),
            state,
            dismissed_at: None,
            branch_settled_at: None,
            branch_start: false,
            later_at: None,
            seat,
            source: None,
        }
    }

    fn frame_with(forest: ForestProjection) -> ChromeFrame {
        ChromeFrame {
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: Default::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
            bookmarks: vec![],
            forest,
            loaded: Default::default(),
            live: Default::default(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            capture_enabled: true,
            agent_writes: false,
            blocking: Default::default(),
            permissions: vec![],
            search_engine: Default::default(),
            trees_help: false,
            theme: ThemeMode::Dark,
            declined: Default::default(),
            files: vec![],
            reading: None,
            pending: None,
            page_area: Default::default(),
            sync_devices: Default::default(),
        }
    }

    #[test]
    fn open_tree_partitions_pinned_computes_true_depth_cap_nested_and_whole_tree() {
        let ids: Vec<VisitId> = (0..8)
            .map(|_| ulid::Ulid::new().to_string().parse().unwrap())
            .collect();
        let active = |since| {
            Some(SeatMark {
                seat: Seat::Active,
                since,
            })
        };
        let pinned = |since| {
            Some(SeatMark {
                seat: Seat::Pinned,
                since,
            })
        };

        let visits = vec![
            make_visit(ids[0], None, 10, VisitState::Opened, None, "Root"),
            make_visit(
                ids[1],
                Some(ids[0]),
                20,
                VisitState::Opened,
                pinned(300),
                "Pin Late",
            ),
            make_visit(
                ids[2],
                Some(ids[1]),
                30,
                VisitState::Opened,
                active(30),
                "Branch A",
            ),
            make_visit(
                ids[3],
                Some(ids[2]),
                40,
                VisitState::Queued,
                None,
                "Waiting A1",
            ),
            make_visit(
                ids[4],
                Some(ids[3]),
                45,
                VisitState::Queued,
                None,
                "Waiting A2 Deep",
            ),
            make_visit(
                ids[5],
                Some(ids[0]),
                50,
                VisitState::Opened,
                active(50),
                "Current",
            ),
            make_visit(
                ids[6],
                Some(ids[0]),
                60,
                VisitState::Queued,
                pinned(100),
                "Pin Early Unread",
            ),
            make_visit(
                ids[7],
                None,
                70,
                VisitState::Opened,
                active(70),
                "Other Tree",
            ),
        ];
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[5]),
            },
            vec![
                TreeState {
                    root: TreeId(ids[0]),
                    last_visit: ids[5],
                    name: Some("Alpha".into()),
                    spot: Spot::Tab {
                        pinned: true,
                        position: 0,
                    },
                    last_event_at: None,
                    note: None,
                },
                TreeState {
                    root: TreeId(ids[7]),
                    last_visit: ids[7],
                    name: Some("Beta".into()),
                    spot: Spot::Tab {
                        pinned: false,
                        position: 1,
                    },
                    last_event_at: None,
                    note: None,
                },
            ],
        )
        .unwrap();

        let mut frame = frame_with(forest);
        frame.playing.insert(ids[2]);
        frame.loaded.insert(ids[3]);
        let open = OpenTree::of(&frame).expect("selected tab has open tree");

        let pinned_ids: Vec<VisitId> = open.pinned.iter().map(|c| c.id).collect();
        assert_eq!(pinned_ids, vec![ids[6], ids[1]]);
        assert!(open.pinned[0].waiting);
        assert!(!open.pinned[1].waiting);
        assert_eq!(
            open.pinned[0].label(),
            "Pin Early Unread, pinned, waiting, not loaded"
        );

        let list_summary: Vec<(VisitId, Standing, u8, bool, bool)> = open
            .list
            .iter()
            .map(|c| (c.id, c.standing, c.indent.0, c.nested, c.current))
            .collect();
        assert_eq!(
            list_summary,
            vec![
                (ids[2], Standing::Active, 2, false, false),
                (ids[3], Standing::Waiting, 3, true, false),
                (ids[4], Standing::Waiting, 3, true, false),
                (ids[5], Standing::Active, 1, false, true),
            ]
        );
        assert_eq!(open.list[0].label(), "Branch A, playing sound");
        assert_eq!(open.list[1].label(), "Waiting A1, waiting, loaded");
        assert_eq!(open.whole.pages, 7);
        assert_eq!(open.whole.hidden, 1);
        assert_eq!(open.whole.label(), "Whole tree, 7 pages, 1 not listed here");
        assert_eq!(open.list_label(), "2 open, 2 waiting");

        let json = value(&frame, 1240);
        assert!(json.get("trees").is_none());
        assert_eq!(json["open"]["outline"].as_array().unwrap().len(), 7);
        let matches = directory(&frame.forest, None, "  other TREE ");
        assert_eq!(matches[0]["id"], ids[7].to_string());
        assert_eq!(matches.as_array().unwrap().len(), 1);
        let preview = directory(&frame.forest, Some(&ids[0].to_string()), "");
        let pages = preview.as_array().unwrap();
        assert_eq!(pages.len(), 7);
        assert!(pages.iter().all(|v| v["tree"] == ids[0].to_string()));
        assert_eq!(pages.iter().filter(|v| v["pinned"] == true).count(), 2);
        assert_eq!(directory(&frame.forest, Some("unknown"), ""), json!([]));
        assert_eq!(json["open"]["whole"]["pages"], 7);
        assert_eq!(json["open"]["whole"]["hidden"], 1);
        assert_eq!(
            json["open"]["whole"]["label"],
            "Whole tree, 7 pages, 1 not listed here"
        );
        assert_eq!(json["open"]["listLabel"], "2 open, 2 waiting");
        assert!(json["open"]["list"][0].get("shortName").is_none());
        assert!(json["open"]["list"][0].get("site").is_none());
        assert!(json["open"]["list"][0].get("live").is_none());
        assert_eq!(json["open"]["fit"]["visible"], 6);
        assert_eq!(json["open"]["fit"]["overflow"], 0);
    }

    #[test]
    fn back_jump_only_appears_for_unlisted_same_tree_page_previous() {
        let ids: Vec<VisitId> = (0..4)
            .map(|_| ulid::Ulid::new().to_string().parse().unwrap())
            .collect();
        let active = |since| {
            Some(SeatMark {
                seat: Seat::Active,
                since,
            })
        };
        let visits = vec![
            make_visit(ids[0], None, 10, VisitState::Opened, None, "Archived Root"),
            make_visit(
                ids[1],
                Some(ids[0]),
                20,
                VisitState::Opened,
                active(20),
                "Listed Parent",
            ),
            make_visit(
                ids[2],
                Some(ids[1]),
                30,
                VisitState::Opened,
                active(30),
                "Current Child",
            ),
            make_visit(ids[3], None, 40, VisitState::Opened, active(40), "Other"),
        ];
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[2]),
            },
            vec![
                TreeState {
                    root: TreeId(ids[0]),
                    last_visit: ids[2],
                    name: Some("Main".into()),
                    spot: Spot::Tab {
                        pinned: false,
                        position: 0,
                    },
                    last_event_at: None,
                    note: None,
                },
                TreeState {
                    root: TreeId(ids[3]),
                    last_visit: ids[3],
                    name: Some("Other".into()),
                    spot: Spot::Tab {
                        pinned: false,
                        position: 1,
                    },
                    last_event_at: None,
                    note: None,
                },
            ],
        )
        .unwrap();

        let mut frame = frame_with(forest);

        frame.reading = Some(Reading {
            here: ids[2],
            committed: Some(ids[2]),
            previous: Some(Previous::Page(ids[0])),
            next: None,
            can_keep: true,
        });
        let archived_back = OpenTree::of(&frame).unwrap();
        let back = archived_back
            .back
            .as_ref()
            .expect("archived previous page shows BackJump");
        assert_eq!((back.from, back.to), (ids[2], ids[0]));
        assert_eq!(back.value()["label"], "Back to Archived Root");

        frame.reading = Some(Reading {
            here: ids[2],
            committed: Some(ids[2]),
            previous: Some(Previous::Page(ids[1])),
            next: None,
            can_keep: true,
        });
        assert!(OpenTree::of(&frame).unwrap().back.is_none());

        frame.reading = Some(Reading {
            here: ids[2],
            committed: Some(ids[2]),
            previous: Some(Previous::InPage {
                page: ids[2],
                title: Some("Earlier section".into()),
            }),
            next: None,
            can_keep: true,
        });
        assert!(OpenTree::of(&frame).unwrap().back.is_none());

        frame.reading = Some(Reading {
            here: ids[2],
            committed: Some(ids[2]),
            previous: Some(Previous::Page(ids[3])),
            next: None,
            can_keep: true,
        });
        assert!(OpenTree::of(&frame).unwrap().back.is_none());
    }

    #[test]
    fn whole_tree_label_distinguishes_zero_and_nonzero_hidden_pages() {
        let all_visible = WholeTree {
            pages: 1,
            hidden: 0,
        };
        assert_eq!(all_visible.label(), "Whole tree, 1 page");

        let with_hidden = WholeTree {
            pages: 46,
            hidden: 42,
        };
        assert_eq!(
            with_hidden.label(),
            "Whole tree, 46 pages, 42 not listed here"
        );
    }

    #[test]
    fn top_fit_computes_visible_and_overflow_with_and_without_back_chip() {
        assert_eq!(
            TopFit::compute(0, false, 1240),
            TopFit {
                visible: 0,
                overflow: 0,
            }
        );
        assert_eq!(
            TopFit::compute(5, false, 1240),
            TopFit {
                visible: 5,
                overflow: 0,
            }
        );
        for total in 1..=12 {
            for width in [120, 260, 420, 520, 640, 900, 1240] {
                let without_back = TopFit::compute(total, false, width);
                let with_back = TopFit::compute(total, true, width);
                for fit in [without_back, with_back] {
                    assert_eq!(fit.visible + fit.overflow, total);
                    if fit.overflow > 0 {
                        assert!(fit.visible < total);
                    }
                }
                assert!(with_back.visible <= without_back.visible);
            }
        }
        let without = TopFit::compute(6, false, 520);
        let with = TopFit::compute(6, true, 520);
        assert!(without.visible > with.visible);
        assert!(with.overflow > 0);
    }

    #[test]
    fn session_css_reads_top_row_dimensions_from_rust_stylesheet_variables() {
        let css = include_str!("assets/session.css");
        let vars = [
            "--session-row-pad",
            "--session-chip-gap",
            "--session-chip-min",
            "--session-chip-max",
            "--session-back-width",
            "--session-overflow-width",
            "--session-whole-width",
        ];
        let emitted = stylesheet();
        for var in vars {
            assert!(
                emitted.contains(var),
                "session::stylesheet() must emit {var}"
            );
            assert!(css.contains(var), "session.css must consume {var}");
        }
    }
}
