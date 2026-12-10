use serde_json::{json, Value};

use super::{tabs, tree_card, view, ChromeFrame};
use crate::{
    browser::{Standing, Visit, VisitId, VisitState},
    forest::{ForestProjection, TreeSummary},
};

const ROW_PADDING: i32 = 16;
const ARCHIVE_CHIP_WIDTH: i32 = 132;
const ARCHIVE_CHIP_EMPTY_WIDTH: i32 = 112;
const MIN_CHIP_WIDTH: i32 = 120;
const CHIP_GAP: i32 = 6;
const OVERFLOW_BUTTON_WIDTH: i32 = 44;

pub(super) struct Session<'f> {
    pub trees: Vec<TreeRow<'f>>,
    pub open: Option<TreeSession<'f>>,
}

pub(super) struct TreeRow<'f> {
    pub tree: &'f TreeSummary,
    pub icon: VisitId,
    pub line: String,
    pub line_kind: &'static str,
    pub other_site: Option<VisitId>,
    pub selected: bool,
    pub pinned_tab: bool,
    pub playing: bool,
    pub waiting: usize,
    pub archived: usize,
    pub active_count: usize,
}

pub(super) struct TreeSession<'f> {
    pub tree: &'f TreeSummary,
    pub current: Option<VisitId>,
    pub pinned: Vec<PageChip<'f>>,
    pub list: Vec<PageChip<'f>>,
    pub archived: usize,
    pub archive_label: String,
}

pub(super) struct PageChip<'f> {
    pub id: VisitId,
    pub visit: &'f Visit,
    pub standing: Standing,
    pub current: bool,
    pub depth: usize,
    pub unread: bool,
    pub loaded: bool,
    pub live: bool,
    pub playing: bool,
    pub pinned_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct TopFit {
    pub visible: usize,
    pub overflow: usize,
}

impl TopFit {
    pub(super) fn compute(chip_count: usize, archived: usize, row_width: i32) -> Self {
        if chip_count == 0 {
            return Self {
                visible: 0,
                overflow: 0,
            };
        }
        let archive_width = if archived > 0 {
            ARCHIVE_CHIP_WIDTH
        } else {
            ARCHIVE_CHIP_EMPTY_WIDTH
        };
        let usable = (row_width - ROW_PADDING - archive_width - CHIP_GAP).max(0);
        let needed_for = |count: usize| -> i32 {
            if count == 0 {
                0
            } else {
                let count = count as i32;
                count * MIN_CHIP_WIDTH + (count - 1) * CHIP_GAP
            }
        };
        if needed_for(chip_count) <= usable {
            return Self {
                visible: chip_count,
                overflow: 0,
            };
        }
        let budget = (usable - OVERFLOW_BUTTON_WIDTH - CHIP_GAP).max(0);
        let step = MIN_CHIP_WIDTH + CHIP_GAP;
        let fit = if budget < MIN_CHIP_WIDTH {
            0
        } else {
            ((budget + CHIP_GAP) / step) as usize
        };
        let visible = fit.min(chip_count.saturating_sub(1));
        Self {
            visible,
            overflow: chip_count - visible,
        }
    }
}

impl<'f> Session<'f> {
    pub(super) fn of(frame: &'f ChromeFrame) -> Self {
        let forest = &frame.forest;
        let current = forest.current();
        let selected_tree = current.and_then(|id| forest.tree_of(id));
        let trees = forest
            .tabs()
            .iter()
            .map(|tree| {
                let rest = tabs::rest(forest, tree);
                let (line, line_kind) = match rest.line {
                    tabs::RestLine::Page(line) => (line, "page"),
                    tabs::RestLine::Site(line) => (line, "site"),
                };
                let playing = frame
                    .playing
                    .iter()
                    .any(|id| forest.tree_of(*id) == Some(tree.id));
                let active_count = count_seated(forest, tree);
                TreeRow {
                    tree,
                    icon: rest.icon,
                    line,
                    line_kind,
                    other_site: rest.other_site,
                    selected: Some(tree.id) == selected_tree,
                    pinned_tab: tree.place.pinned(),
                    playing,
                    waiting: tree.waiting,
                    archived: tree.archived,
                    active_count,
                }
            })
            .collect();
        let open = selected_tree
            .and_then(|id| forest.tree(id))
            .filter(|tree| tree.place.is_tab())
            .map(|tree| TreeSession::of(frame, tree, current));
        Self { trees, open }
    }

    pub(super) fn value(&self, forest: &ForestProjection, row_width: i32) -> Value {
        let trees: Vec<Value> = self
            .trees
            .iter()
            .map(|row| {
                json!({
                    "id": row.tree.id.root().to_string(),
                    "icon": row.icon.to_string(),
                    "title": row.tree.title,
                    "line": row.line,
                    "lineKind": row.line_kind,
                    "otherSite": row.other_site.map(|id| id.to_string()),
                    "selected": row.selected,
                    "pinnedTab": row.pinned_tab,
                    "playing": row.playing,
                    "waiting": row.waiting,
                    "archived": row.archived,
                    "activeCount": row.active_count,
                    "menu": tree_card::menu(row.tree),
                })
            })
            .collect();
        let open = self.open.as_ref().map(|open| {
            let chip_value = |chip: &PageChip<'_>| {
                json!({
                    "id": chip.id.to_string(),
                    "title": chip.visit.label(),
                    "shortName": crate::naming::short_name(forest, chip.id),
                    "site": view::site_line(chip.visit),
                    "url": chip.visit.url.as_str(),
                    "standing": chip.standing.as_str(),
                    "current": chip.current,
                    "depth": chip.depth,
                    "unread": chip.unread,
                    "loaded": chip.loaded,
                    "live": chip.live,
                    "playing": chip.playing,
                })
            };
            let pinned: Vec<Value> = open.pinned.iter().map(chip_value).collect();
            let list: Vec<Value> = open.list.iter().map(chip_value).collect();
            let fit = TopFit::compute(
                open.pinned.len() + open.list.len(),
                open.archived,
                row_width,
            );
            json!({
                "tree": open.tree.id.root().to_string(),
                "title": open.tree.title,
                "current": open.current.map(|id| id.to_string()),
                "pinned": pinned,
                "list": list,
                "archived": open.archived,
                "archive": {
                    "count": open.archived,
                    "label": open.archive_label,
                },
                "fit": {
                    "visible": fit.visible,
                    "overflow": fit.overflow,
                },
            })
        });
        json!({
            "trees": trees,
            "open": open,
        })
    }
}

impl<'f> TreeSession<'f> {
    fn of(frame: &'f ChromeFrame, tree: &'f TreeSummary, current: Option<VisitId>) -> Self {
        let forest = &frame.forest;
        let mut pinned = Vec::new();
        let mut list = Vec::new();
        let mut stack = vec![(tree.id.root(), 0usize)];
        while let Some((id, depth)) = stack.pop() {
            let Some(visit) = forest.visit(id) else {
                continue;
            };
            let standing = forest.standing(id).unwrap_or_else(|| Standing::of(visit));
            let next_depth = match standing {
                Standing::Pinned => {
                    pinned.push(PageChip::new(frame, visit, standing, current, 0));
                    depth
                }
                Standing::Active | Standing::Waiting => {
                    list.push(PageChip::new(frame, visit, standing, current, depth));
                    depth + 1
                }
                Standing::Archived => depth,
            };
            let mut children: Vec<VisitId> = forest.children(id).to_vec();
            children.sort_by_key(|&child| {
                let created_at = forest.visit(child).map_or(0, |v| v.created_at);
                (created_at, child.to_string())
            });
            for child in children.into_iter().rev() {
                stack.push((child, next_depth));
            }
        }
        pinned.sort_by(|a, b| {
            let a_since = a.pinned_at.unwrap_or(a.visit.created_at);
            let b_since = b.pinned_at.unwrap_or(b.visit.created_at);
            a_since
                .cmp(&b_since)
                .then_with(|| a.visit.created_at.cmp(&b.visit.created_at))
                .then_with(|| a.id.to_string().cmp(&b.id.to_string()))
        });
        let archived = tree.archived;
        let archive_label = if archived == 0 {
            "Tree archive".to_owned()
        } else {
            format!("Tree archive ({archived})")
        };
        Self {
            tree,
            current,
            pinned,
            list,
            archived,
            archive_label,
        }
    }
}

impl<'f> PageChip<'f> {
    fn new(
        frame: &'f ChromeFrame,
        visit: &'f Visit,
        standing: Standing,
        current: Option<VisitId>,
        depth: usize,
    ) -> Self {
        let id = visit.id;
        let unread = visit.state == VisitState::Queued;
        let is_current = current == Some(id);
        let live = frame.live.contains(&id);
        let loaded = if unread {
            frame.loaded.contains(&id)
        } else {
            live || is_current
        };
        let pinned_at = (standing == Standing::Pinned)
            .then(|| visit.seat.map(|mark| mark.since))
            .flatten();
        Self {
            id,
            visit,
            standing,
            current: is_current,
            depth,
            unread,
            loaded,
            live,
            playing: frame.playing.contains(&id),
            pinned_at,
        }
    }
}

fn count_seated(forest: &ForestProjection, tree: &TreeSummary) -> usize {
    let mut count = 0;
    let mut stack = vec![tree.id.root()];
    while let Some(id) = stack.pop() {
        if matches!(
            forest.standing(id),
            Some(Standing::Active | Standing::Pinned)
        ) {
            count += 1;
        }
        stack.extend(forest.children(id).iter().copied());
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Seat, SeatMark, Snapshot, Spot, ThemeMode, TreeId, TreeState};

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
    fn session_partitions_pinned_sorted_by_seat_since_and_preorder_list() {
        let ids: Vec<VisitId> = (0..7)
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

        // Tree 0:
        //   0 (Archived root)
        //   ├── 1 (Pinned, since=300)
        //   │   └── 2 (Active, child of pinned -> depth 0 in list)
        //   │       └── 3 (Waiting, child of active -> depth 1 in list)
        //   ├── 4 (Active, current -> depth 0 in list)
        //   └── 5 (Pinned, unread queued, since=100 -> sorts before 1!)
        // Tree 1:
        //   6 (Active root, tab 2)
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
                Some(ids[0]),
                50,
                VisitState::Opened,
                active(50),
                "Current",
            ),
            make_visit(
                ids[5],
                Some(ids[0]),
                60,
                VisitState::Queued,
                pinned(100),
                "Pin Early Unread",
            ),
            make_visit(
                ids[6],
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
                current: Some(ids[4]),
            },
            vec![
                TreeState {
                    root: TreeId(ids[0]),
                    last_visit: ids[4],
                    name: Some("Alpha".into()),
                    spot: Spot::Tab {
                        pinned: true,
                        position: 0,
                    },
                    last_event_at: None,
                },
                TreeState {
                    root: TreeId(ids[6]),
                    last_visit: ids[6],
                    name: Some("Beta".into()),
                    spot: Spot::Tab {
                        pinned: false,
                        position: 1,
                    },
                    last_event_at: None,
                },
            ],
        )
        .unwrap();

        let mut frame = frame_with(forest);
        frame.playing.insert(ids[2]);
        frame.loaded.insert(ids[3]);
        let session = Session::of(&frame);

        assert_eq!(session.trees.len(), 2);
        let t0 = &session.trees[0];
        assert!(t0.selected);
        assert!(t0.pinned_tab);
        assert!(t0.playing);
        assert_eq!(t0.waiting, 1);
        assert_eq!(t0.archived, 1);
        assert_eq!(t0.active_count, 4);
        assert_eq!(
            t0.active_count + t0.waiting + t0.archived,
            t0.tree.page_count
        );

        let t1 = &session.trees[1];
        assert!(!t1.selected);
        assert!(!t1.pinned_tab);
        assert!(!t1.playing);
        assert_eq!(t1.active_count, 1);
        assert_eq!(t1.waiting, 0);
        assert_eq!(t1.archived, 0);

        let open = session
            .open
            .as_ref()
            .expect("selected tab has open session");
        let pinned_ids: Vec<VisitId> = open.pinned.iter().map(|c| c.id).collect();
        assert_eq!(pinned_ids, vec![ids[5], ids[1]]);
        assert!(open.pinned[0].unread);
        assert!(!open.pinned[1].unread);

        let list_summary: Vec<(VisitId, Standing, usize, bool)> = open
            .list
            .iter()
            .map(|c| (c.id, c.standing, c.depth, c.current))
            .collect();
        assert_eq!(
            list_summary,
            vec![
                (ids[2], Standing::Active, 0, false),
                (ids[3], Standing::Waiting, 1, false),
                (ids[4], Standing::Active, 0, true),
            ]
        );
        assert!(open.list[0].playing);
        assert!(open.list[1].loaded);
        assert_eq!(open.archived, 1);
        assert_eq!(open.archive_label, "Tree archive (1)");

        let json = session.value(&frame.forest, 1240);
        assert_eq!(json["trees"].as_array().unwrap().len(), 2);
        assert_eq!(json["open"]["archive"]["count"], 1);
        assert_eq!(json["open"]["archive"]["label"], "Tree archive (1)");
        assert_eq!(json["open"]["fit"]["visible"], 5);
        assert_eq!(json["open"]["fit"]["overflow"], 0);
    }

    #[test]
    fn top_fit_computes_visible_and_overflow_deterministically() {
        assert_eq!(
            TopFit::compute(0, 0, 1240),
            TopFit {
                visible: 0,
                overflow: 0,
            }
        );
        assert_eq!(
            TopFit::compute(5, 3, 1240),
            TopFit {
                visible: 5,
                overflow: 0,
            }
        );
        for total in 1..=12 {
            for width in [120, 260, 420, 640, 900, 1240] {
                let fit = TopFit::compute(total, 2, width);
                assert_eq!(fit.visible + fit.overflow, total);
                if fit.overflow > 0 {
                    assert!(fit.visible < total);
                }
            }
        }
        let narrow = TopFit::compute(6, 2, 520);
        assert!(narrow.visible > 0);
        assert!(narrow.overflow > 0);
        assert_eq!(narrow.visible + narrow.overflow, 6);
    }
}
