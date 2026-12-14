use super::*;
use crate::{
    browser::{Browser, TreeId, VisitId},
    chrome::days::{Calendar, Civil, LocalCalendar},
    days::Transitions,
    forest::ForestProjection,
};

struct FixedCalendar(Transitions);

impl Calendar for FixedCalendar {
    fn now(&self) -> Civil {
        Civil::at(1_765_000_000_000, &self.0)
    }
    fn civil(&self, ms: i64) -> Civil {
        Civil::at(ms, &self.0)
    }
}

fn utc_calendar() -> FixedCalendar {
    FixedCalendar(Transitions::UTC)
}

fn fold_plain(facts: &Facts<'_>, tree: &TreeSummary, level: Level) -> items::Folded {
    let focus = Focus::of(facts, tree);
    items::fold(facts, tree, &focus, &Unfolded::default(), level)
}
fn fixture(n: usize, two_sites: bool, waiting: bool) -> (ChromeFrame, Vec<VisitId>) {
    fixture_with_parents(
        &(0..n).map(|i| i.checked_sub(1)).collect::<Vec<_>>(),
        two_sites,
        waiting,
    )
}
fn fixture_with_parents(
    parents: &[Option<usize>],
    two_sites: bool,
    waiting: bool,
) -> (ChromeFrame, Vec<VisitId>) {
    let n = parents.len();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let mut b = Browser::open(&path).unwrap();
    let root = b
        .add_roots(&[url::Url::parse("https://hub.test/").unwrap()])
        .unwrap()[0];
    let db = rusqlite::Connection::open(&path).unwrap();
    let mut ids = vec![root];
    for (i, parent) in parents.iter().enumerate().skip(1) {
        let id: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
        db.execute(
            "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?,?,?,?,?,?)",
            rusqlite::params![
                id.to_string(),
                parent.map(|p| ids[p].to_string()),
                format!(
                    "https://{}/{i}",
                    if two_sites { "test.test" } else { "hub.test" }
                ),
                format!("Question {i}"),
                i as i64,
                (!waiting).then_some(i as i64)
            ],
        )
        .unwrap();
        ids.push(id);
    }
    if !waiting {
        for id in ids.iter().skip(1) {
            db.execute(
                "INSERT INTO visit_events(visit_id,kind,at) VALUES(?,'new',1)",
                [id.to_string()],
            )
            .unwrap();
        }
    }
    for _ in 0..12 {
        db.execute(
            "INSERT INTO visit_events(visit_id,kind,at) VALUES(?,'return',1)",
            [root.to_string()],
        )
        .unwrap();
    }
    let current = if waiting { root } else { ids[n - 1] };
    db.execute("UPDATE session SET current_id=?", [current.to_string()])
        .unwrap();
    db.execute(
        "UPDATE tree_state SET last_visit_id=?",
        [current.to_string()],
    )
    .unwrap();
    let forest =
        ForestProjection::from_snapshot(b.snapshot().unwrap(), b.tree_states().unwrap()).unwrap();
    let mut frame = super::super::tests::fixture(1, 1);
    frame.forest = forest;
    frame.shown = b.showings().unwrap();
    (frame, ids)
}
#[test]
fn fold_owner_hub_and_six_page_chain_at_every_level() {
    let (f, ids) = fixture(7, true, false);
    let cal = utc_calendar();
    let facts = Facts {
        previous: Some(ids[0]),
        ..Facts::new(&f, &cal)
    };
    let tree = &f.forest.tabs()[0];
    let far = fold_plain(&facts, tree, Level::Far).items;
    assert_eq!(
        far.iter().map(|i| i.pages.len()).collect::<Vec<_>>(),
        [1, 6]
    );
    assert_eq!(far[1].go, ids[6]);
    assert!(far[0].appearance.previous);
    assert!(far[1].appearance.current);
    let mid = fold_plain(&facts, tree, Level::Middle).items;
    assert_eq!(
        mid.iter().map(|i| i.pages.len()).collect::<Vec<_>>(),
        [1, 5, 1]
    );
    assert_eq!(
        mid.iter()
            .filter(|i| i.named)
            .map(|i| i.go)
            .collect::<Vec<_>>(),
        [ids[0], ids[6]]
    );
    assert_eq!(mid[1].go, ids[5]);
    let near = fold_plain(&facts, tree, Level::Near).items;
    assert_eq!(near.iter().map(|i| i.go).collect::<Vec<_>>(), ids);
    for l in Level::ALL {
        for i in fold_plain(&facts, tree, l).items {
            let v = i.paint(&facts, l);
            assert!(v["tip"]
                .as_str()
                .unwrap()
                .contains(items::site(&f.forest, i.go)));
        }
    }
}
#[test]
fn ninety_page_run_preserves_both_roles_and_folds_at_each_level() {
    let (f, ids) = fixture(90, false, false);
    let cal = utc_calendar();
    let facts = Facts {
        previous: Some(ids[0]),
        ..Facts::new(&f, &cal)
    };
    let tree = &f.forest.tabs()[0];
    let far = fold_plain(&facts, tree, Level::Far).items;
    assert_eq!(far.len(), 1);
    assert_eq!(far[0].pages.len(), 90);
    assert!(far[0].appearance.current && far[0].appearance.previous);
    assert_eq!(far[0].go, ids[0]);
    assert_eq!(
        far[0].paint(&facts, Level::Far)["anchorPage"],
        ids[89].to_string()
    );
    assert_eq!(
        far[0].paint(&facts, Level::Far)["tags"],
        json!(["You are here"])
    );
    assert_eq!(fold_plain(&facts, tree, Level::Middle).items.len(), 3);
    assert_eq!(fold_plain(&facts, tree, Level::Near).items.len(), 90);
}
#[test]
fn same_site_panes_keep_separate_targets_and_labels_at_every_level() {
    let (mut frame, ids) = fixture(7, false, false);
    let room = Room {
        width: 1196.,
        height: 600.,
    };
    for (detached, labels) in [(false, ["Left", "Right"]), (true, ["Main", "Window"])] {
        frame.panes = Some(crate::pages::PanePair {
            left: ids[2],
            right: ids[6],
            detached,
        });
        for current in [ids[2], ids[6]] {
            frame.forest.show_current(current);
            for level in Level::ALL {
                let state = State {
                    level,
                    ..State::default()
                };
                let value = state.value(&frame, room, &utc_calendar());
                let items = value["items"].as_array().unwrap();
                for (id, label) in [(ids[2], labels[0]), (ids[6], labels[1])] {
                    let item = items.iter().find(|i| i["go"] == id.to_string()).unwrap();
                    assert_eq!(item["pages"], json!([id.to_string()]));
                    assert_eq!(item["tags"][0], label);
                    assert!(item["tip"].as_str().unwrap().contains(label));
                    assert_eq!(item["current"], id == current);
                    assert_eq!(item["st"], "open");
                }
            }
        }
    }
}

#[test]
fn opening_the_map_frames_both_panes_across_trees() {
    let mut frame = super::super::tests::fixture(8, 1);
    super::super::tests::change(&mut frame, |trees| {
        for (i, tree) in trees.iter_mut().enumerate() {
            tree.spot = crate::browser::Spot::Tab {
                pinned: false,
                position: i as _,
            };
        }
    });
    let left = frame.forest.current().unwrap();
    let right = frame.forest.tabs().last().unwrap().last_visit;
    frame.panes = Some(crate::pages::PanePair {
        left,
        right,
        detached: false,
    });
    let room = Room {
        width: 750.,
        height: 320.,
    };
    for layout in [Layout::Flow, Layout::Islands] {
        frame.canopy_layout = layout;
        let value = State::default().value(&frame, room, &utc_calendar());
        let pan = &value["place"]["pan"];
        let scale = value["place"]["k"].as_f64().unwrap() / Level::Middle.band().rest;
        let items = value["items"].as_array().unwrap();
        for id in [left, right] {
            let item = items.iter().find(|i| i["go"] == id.to_string()).unwrap();
            let x = item["x"].as_f64().unwrap() * scale + pan[0].as_f64().unwrap();
            let y = item["y"].as_f64().unwrap() * scale + pan[1].as_f64().unwrap();
            let half = item["w"].as_f64().unwrap() / 2.;
            assert!((half..=room.width - half).contains(&x), "{layout:?} x={x}");
            assert!((50. ..=room.height - 20.).contains(&y), "{layout:?} y={y}");
        }
    }
}

#[test]
fn waiting_runs_choose_the_head_even_when_background_loaded() {
    let (mut f, ids) = fixture(12, false, true);
    f.loaded.extend(ids.iter().skip(1));
    let cal = utc_calendar();
    let facts = Facts {
        previous: None,
        ..Facts::new(&f, &cal)
    };
    let mut tree = f.forest.tabs()[0].clone();
    tree.id = TreeId(ids[1]);
    for l in Level::ALL {
        let folded = fold_plain(&facts, &tree, l).items;
        assert!(!folded.is_empty());
        for i in folded.iter().filter(|i| !i.pages.contains(&ids[0])) {
            assert_eq!(i.appearance.memory, items::Memory::Waiting);
            assert_eq!(i.go, i.pages[0]);
        }
    }
}
#[test]
fn size_grows_slowly_and_is_capped_and_tips_report_showings() {
    assert_eq!(items::size(0, 20.), 20.);
    assert_eq!(items::size(1, 20.), 20.);
    assert!(items::size(3, 20.) > 20.);
    assert!(items::size(5, 20.) < 40.);
    assert_eq!(items::size(u32::MAX, 20.), 42.);
    let (f, ids) = fixture(7, true, false);
    let cal = utc_calendar();
    let facts = Facts {
        previous: Some(ids[0]),
        ..Facts::new(&f, &cal)
    };
    let i = fold_plain(&facts, &f.forest.tabs()[0], Level::Middle).items;
    assert!(i[0].paint(&facts, Level::Middle)["tip"]
        .as_str()
        .unwrap()
        .contains("shown 12 times"));
    assert!(!i[2].paint(&facts, Level::Middle)["tip"]
        .as_str()
        .unwrap()
        .contains("shown"));
}
#[test]
fn flow_item_boxes_do_not_overlap_and_trees_fit_resting_room() {
    let chain = |n| (0..n).map(|i: usize| i.checked_sub(1)).collect::<Vec<_>>();
    let mut trail = vec![];
    let mut previous = None;
    for i in 0..34 {
        let current = trail.len();
        trail.push(previous);
        previous = Some(current);
        if i % 5 == 4 && i < 30 {
            trail.push(Some(current));
            trail.push(Some(current + 1));
        }
    }
    assert_eq!(trail.len(), 46);
    let cases = [
        (chain(7), true),
        (chain(90), false),
        (chain(500), false),
        ((0..500).map(|i| (i > 0).then_some(0)).collect(), false),
        ((0..21).map(|i| (i > 0).then_some(0)).collect(), true),
        (
            (0..39)
                .map(|i| match i {
                    0 => None,
                    1..=6 => Some(0),
                    _ => Some(i - 1),
                })
                .collect(),
            true,
        ),
        (trail, true),
    ];
    for (parents, two_sites) in cases {
        let n = parents.len();
        for level in Level::ALL {
            let (f, ids) = fixture_with_parents(&parents, two_sites, false);
            let cal = utc_calendar();
            let facts = Facts {
                previous: Some(ids[0]),
                ..Facts::new(&f, &cal)
            };
            let folded = vec![fold_plain(&facts, &f.forest.tabs()[0], level)];
            for width in [390., 728., 1440., 1920.] {
                let placed = Layout::Flow.place(
                    level,
                    &folded,
                    Room {
                        width,
                        height: 800.,
                    },
                );
                let scale = level.band().min / level.band().rest;
                for (i, a) in placed.items[0].iter().enumerate() {
                    for (j, b) in placed.items[0].iter().enumerate().skip(i + 1) {
                        assert!(
                            (a.x - b.x).abs() * scale
                                >= (folded[0].items[i].width(level)
                                    + folded[0].items[j].width(level))
                                    / 2.
                                || a.y * scale + folded[0].items[i].extent(level).1
                                    <= b.y * scale - folded[0].items[j].extent(level).0
                                || b.y * scale + folded[0].items[j].extent(level).1
                                    <= a.y * scale - folded[0].items[i].extent(level).0,
                            "overlapping boxes {n} {level:?}"
                        );
                    }
                }
                for (i, item) in folded[0].items.iter().enumerate() {
                    if let Some(p) = item.parent {
                        assert!(placed.items[0][i].x > placed.items[0][p].x);
                    }
                }
                let home = placed.items[0].last().unwrap();
                let pan = place::camera(
                    &placed,
                    Some((0, folded[0].items.len() - 1)),
                    Room {
                        width,
                        height: 800.,
                    },
                    1.,
                );
                assert!((0. ..width).contains(&(home.x + pan[0])));
            }
        }
    }
    let (f, ids) = fixture(7, true, false);
    let cal = utc_calendar();
    let facts = Facts {
        previous: Some(ids[0]),
        ..Facts::new(&f, &cal)
    };
    for l in Level::ALL {
        let trees = (0..4)
            .map(|_| fold_plain(&facts, &f.forest.tabs()[0], l))
            .collect::<Vec<_>>();
        let room = Room {
            width: 1920.,
            height: 800.,
        };
        let p = Layout::Flow.place(l, &trees, room);
        if l == Level::Near {
            assert!(p.trees[1].y > p.trees[0].y);
        } else {
            assert!(p.trees[1].x > p.trees[0].x);
        }
        if l != Level::Near {
            for (t, tree) in p.items.iter().zip(&trees) {
                assert!(
                    t.iter()
                        .zip(&tree.items)
                        .map(|(v, item)| v.x + item.width(l) / 2.)
                        .fold(0_f64, f64::max)
                        <= room.width
                );
            }
        }
    }
}
#[test]
fn neighbours_choose_directional_nearest_and_include_tree_names() {
    let p = [
        Point { x: 0., y: 0. },
        Point { x: 30., y: 0. },
        Point { x: 0., y: 20. },
        Point { x: 10., y: 1. },
    ];
    let nav = place::neighbours(&p);
    assert_eq!(nav[0][1], Some(3));
    assert_eq!(nav[0][3], Some(2));
    assert_eq!(nav[0][0], None);
    assert_eq!(nav[1][0], Some(3));
}
#[test]
fn value_carries_targets_menus_and_correspondence_at_every_level() {
    let (f, ids) = fixture(7, true, false);
    let cal = LocalCalendar;
    let mut state = State::default();
    for (request, level) in Level::ALL.into_iter().enumerate() {
        state.input(
            Input::Zoom {
                request: request as u64 + 1,
                level,
                anchor: Some(ids[5]),
            },
            &f,
            &cal,
        );
        let v = state.value(
            &f,
            Room {
                width: 1196.,
                height: 600.,
            },
            &cal,
        );
        let i = v["place"]["anchor"].as_u64().unwrap() as usize;
        assert!(v["items"][i]["pages"]
            .as_array()
            .unwrap()
            .contains(&json!(ids[5].to_string())));
        assert!(v["items"][0]["menu"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["act"] == "save"));
        assert_eq!(
            state.value(
                &f,
                Room {
                    width: 1196.,
                    height: 600.
                },
                &cal,
            ),
            v
        );
    }
    assert!(matches!(
        state.input(Input::Go(ids[6]), &f, &cal),
        Reply::Return
    ));
    assert!(
        matches!(state.input(Input::Go(ids[0]), &f, &cal), Reply::Go(ChromeIntent::Restore(id)) if id == ids[0])
    );
}

#[test]
fn aggregate_memory_and_current_previous_marks_are_independent() {
    let (mut f, ids) = fixture(7, true, false);
    f.forest.show_current(ids[0]);
    let cal = utc_calendar();
    let facts = Facts {
        previous: Some(ids[6]),
        ..Facts::new(&f, &cal)
    };
    let folded = fold_plain(&facts, &f.forest.tabs()[0], Level::Far).items;
    assert_eq!(folded[1].appearance.memory, items::Memory::Visited);
    assert!(folded[1].appearance.previous);
    assert!(folded[0].appearance.current);
    f.live.insert(ids[3]);
    let facts = Facts {
        previous: Some(ids[6]),
        ..Facts::new(&f, &cal)
    };
    let folded = fold_plain(&facts, &f.forest.tabs()[0], Level::Far).items;
    assert_eq!(folded[1].appearance.memory, items::Memory::Open);
    assert!(folded[1].appearance.previous);
}

#[test]
fn back_is_absent_in_a_tree_with_only_one_read_page() {
    let (f, _) = fixture(1, false, false);
    assert!(State::default().value(
        &f,
        Room {
            width: 1196.,
            height: 600.
        },
        &LocalCalendar,
    )["back"]
        .is_null());
}

#[test]
fn islands_boxes_clear_at_minimum_and_rest_and_chains_stay_compact() {
    let chain = |n| (0..n).map(|i: usize| i.checked_sub(1)).collect::<Vec<_>>();
    for parents in [
        chain(90),
        chain(500),
        (0..500).map(|i| (i > 0).then_some(0)).collect(),
        (0..80)
            .map(|i| if i == 0 { None } else { Some((i - 1) / 3) })
            .collect(),
    ] {
        let (f, ids) = fixture_with_parents(&parents, false, false);
        let cal = utc_calendar();
        let facts = Facts {
            previous: Some(ids[0]),
            ..Facts::new(&f, &cal)
        };
        for level in Level::ALL {
            let mut folded = fold_plain(&facts, &f.forest.tabs()[0], Level::Near);
            for item in &mut folded.items {
                item.named = true;
            }
            for width in [390., 728., 1920.] {
                let p = Layout::Islands.place(
                    level,
                    std::slice::from_ref(&folded),
                    Room {
                        width,
                        height: 800.,
                    },
                );
                for scale in [level.band().min / level.band().rest, 1.] {
                    for (i, a) in p.items[0].iter().enumerate() {
                        for (j, b) in p.items[0].iter().enumerate().skip(i + 1) {
                            assert!(
                                (a.x - b.x).abs() * scale
                                    >= (folded.items[i].width(level)
                                        + folded.items[j].width(level))
                                        / 2.
                                    || a.y * scale + folded.items[i].extent(level).1
                                        <= b.y * scale - folded.items[j].extent(level).0
                                    || b.y * scale + folded.items[j].extent(level).1
                                        <= a.y * scale - folded.items[i].extent(level).0,
                                "Islands overlap {} {level:?} {i} {j}",
                                parents.len()
                            );
                        }
                    }
                }
                {
                    let root = p.items[0][0];
                    let max = p.items[0]
                        .iter()
                        .map(|v| (v.x - root.x).hypot(v.y - root.y))
                        .fold(0_f64, f64::max);
                    let unit = folded
                        .items
                        .iter()
                        .map(|i| {
                            let (a, b) = i.extent(level);
                            i.width(level).hypot(2. * a.max(b)) + 20.
                        })
                        .fold(1_f64, f64::max)
                        * level.band().rest
                        / level.band().min;
                    assert!(
                        max <= 15. * unit,
                        "tree {} {level:?} needs more than fifteen rings, max {max} unit {unit}",
                        parents.len()
                    );
                    assert!(p.items[0].iter().any(|p| p.x < root.x));
                    assert!(p.items[0].iter().any(|p| p.x > root.x));
                }
            }
        }
    }
}

#[test]
fn islands_wraps_trees_at_every_resting_zoom() {
    let (f, _) = fixture(1, false, false);
    let cal = utc_calendar();
    let facts = Facts {
        previous: None,
        ..Facts::new(&f, &cal)
    };
    for level in Level::ALL {
        let trees = (0..20)
            .map(|_| fold_plain(&facts, &f.forest.tabs()[0], level))
            .collect::<Vec<_>>();
        let p = Layout::Islands.place(
            level,
            &trees,
            Room {
                width: 1920.,
                height: 800.,
            },
        );
        assert!(p.trees[1].x > p.trees[0].x);
        assert!(p.trees.last().unwrap().y > p.trees[0].y);
    }
}

fn island_items(parents: &[Option<usize>]) -> Vec<items::Item> {
    let (mut f, ids) = fixture_with_parents(parents, false, false);
    f.forest.show_current(ids[0]);
    let cal = utc_calendar();
    let facts = Facts {
        previous: ids.last().copied(),
        ..Facts::new(&f, &cal)
    };
    fold_plain(&facts, &f.forest.tabs()[0], Level::Near).items
}
#[test]
fn islands_short_chain_is_one_outward_spoke() {
    let items = island_items(&[None, Some(0), Some(1)]);
    for level in Level::ALL {
        let (at, _) = place::island_points(&items, level);
        let a = at[1].y.atan2(at[1].x);
        let b = at[2].y.atan2(at[2].x);
        assert!((a - b).abs() < 0.01);
        assert!(at[1].x.hypot(at[1].y) < at[2].x.hypot(at[2].y));
    }
}
#[test]
fn islands_children_stay_in_their_parents_share_and_hubs_surround_the_root() {
    let parents: Vec<_> = (0..31)
        .map(|i| if i == 0 { None } else { Some((i - 1) / 5) })
        .collect();
    let items = island_items(&parents);
    for level in Level::ALL {
        let (at, shares) = place::island_points(&items, level);
        let mut angles = Vec::new();
        for (i, item) in items.iter().enumerate().skip(1) {
            let parent = item.parent.unwrap();
            assert!(shares[i].start >= shares[parent].start - 1e-9);
            assert!(shares[i].end <= shares[parent].end + 1e-9);
            let mut angle = at[i].y.atan2(at[i].x);
            while angle < shares[i].start {
                angle += std::f64::consts::TAU;
            }
            assert!(angle <= shares[i].end + 1e-9);
            if parent == 0 {
                angles.push(angle);
            }
        }
        angles.sort_by(f64::total_cmp);
        assert_eq!(angles.len(), 5);
        for i in 0..5 {
            let next = if i == 4 {
                angles[0] + std::f64::consts::TAU
            } else {
                angles[i + 1]
            };
            assert!(next - angles[i] < std::f64::consts::PI);
        }
    }
}
fn segment_hits_box(
    a: Point,
    b: Point,
    c: Point,
    item: &items::Item,
    level: Level,
    scale: f64,
) -> bool {
    let a = Point {
        x: a.x * scale,
        y: a.y * scale,
    };
    let b = Point {
        x: b.x * scale,
        y: b.y * scale,
    };
    let (above, below) = item.extent(level);
    let x = c.x * scale;
    let y = c.y * scale;
    let w = item.width(level) / 2.;
    let corners = [
        Point {
            x: x - w,
            y: y - above,
        },
        Point {
            x: x + w,
            y: y - above,
        },
        Point {
            x: x + w,
            y: y + below,
        },
        Point {
            x: x - w,
            y: y + below,
        },
    ];
    let inside = |p: Point| p.x >= x - w && p.x <= x + w && p.y >= y - above && p.y <= y + below;
    let cross =
        |p: Point, q: Point, r: Point| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    inside(a)
        || inside(b)
        || (0..4).any(|i| {
            let c = corners[i];
            let d = corners[(i + 1) % 4];
            cross(a, b, c) * cross(a, b, d) <= 0.
                && cross(c, d, a) * cross(c, d, b) <= 0.
                && a.x.min(b.x) <= c.x.max(d.x)
                && c.x.min(d.x) <= a.x.max(b.x)
                && a.y.min(b.y) <= c.y.max(d.y)
                && c.y.min(d.y) <= a.y.max(b.y)
        })
}
#[test]
fn islands_edges_clear_unrelated_boxes_in_short_chains_hubs_and_branches() {
    let cases = [
        vec![None, Some(0), Some(1)],
        (0..12)
            .map(|i| match i {
                0 => None,
                1..=5 => Some(0),
                _ => Some(i - 1),
            })
            .collect(),
        (0..30)
            .map(|i| if i == 0 { None } else { Some((i - 1) / 3) })
            .collect(),
        (0..21)
            .map(|i| if i == 0 { None } else { Some(0) })
            .collect(),
    ];
    for parents in cases {
        let items = island_items(&parents);
        for level in Level::ALL {
            let (at, _) = place::island_points(&items, level);
            for scale in [1., level.band().min / level.band().rest] {
                for (i, item) in items.iter().enumerate() {
                    if let Some(parent) = item.parent {
                        for (j, other) in items.iter().enumerate() {
                            if j != i && j != parent {
                                assert!(
                                    !segment_hits_box(
                                        at[parent], at[i], at[j], other, level, scale
                                    ),
                                    "edge {parent}-{i} hits {j} in {} items at {level:?}",
                                    items.len()
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn islands_thirty_item_tree_fits_the_middle_room() {
    let parents: Vec<_> = (0..30)
        .map(|i| if i == 0 { None } else { Some((i - 1) / 5) })
        .collect();
    let mut items = island_items(&parents);
    for item in &mut items {
        item.named = item.appearance.current || item.appearance.previous;
    }
    let active_children = items.iter().filter(|i| i.parent == Some(0)).count();
    let folded = items::Folded {
        items,
        rail: Vec::new(),
        active_children,
    };
    let room = Room {
        width: 1400.,
        height: 760.,
    };
    let p = Layout::Islands.place(Level::Middle, std::slice::from_ref(&folded), room);
    let pan = place::camera(&p, Some((0, 0)), room, 1.);
    for (at, item) in p.items[0].iter().zip(&folded.items) {
        assert!(at.x + pan[0] - item.width(Level::Middle) / 2. >= 0.);
        assert!(at.x + pan[0] + item.width(Level::Middle) / 2. <= room.width);
        assert!(at.y + pan[1] - item.extent(Level::Middle).0 >= 0.);
        assert!(
            at.y + pan[1] + item.extent(Level::Middle).1 <= room.height,
            "bottom {}",
            at.y + pan[1] + item.extent(Level::Middle).1
        );
    }
}

#[test]
fn islands_resting_spoke_spacing_uses_the_item_boxes() {
    let mut items = island_items(&[None, Some(0), Some(1)]);
    items[1].named = false;
    items[1].pages = vec![items[1].go; 8];
    for level in Level::ALL {
        let (at, _) = place::island_points(&items, level);
        let before = items
            .iter()
            .map(|i| {
                let (a, b) = i.extent(level);
                i.width(level).hypot(2. * a.max(b)) + 20.
            })
            .fold(1_f64, f64::max)
            * level.band().rest
            / level.band().min;
        let spacing = at[1].x.hypot(at[1].y);
        println!("spacing {level:?}: before {before:.3}, after {spacing:.3} CSS px at rest");
        let range = match level {
            Level::Far => 50. ..60.,
            Level::Middle => 100. ..150.,
            Level::Near | Level::Compact => 230. ..260.,
        };
        assert!(range.contains(&spacing));
    }
}
#[test]
fn islands_coiled_chains_keep_their_edges_clear() {
    for n in [90, 500] {
        let items = island_items(&(0..n).map(|i: usize| i.checked_sub(1)).collect::<Vec<_>>());
        for level in Level::ALL {
            let (at, shares) = place::island_points(&items, level);
            for (i, item) in items.iter().enumerate().skip(1) {
                let parent = item.parent.unwrap();
                let mut angle = at[i].y.atan2(at[i].x);
                while angle < shares[parent].start {
                    angle += std::f64::consts::TAU;
                }
                assert!(angle <= shares[parent].end + 1e-9);
                for scale in [1., level.band().min / level.band().rest] {
                    for (j, other) in items.iter().enumerate() {
                        if j != i && j != parent {
                            assert!(
                                !segment_hits_box(at[parent], at[i], at[j], other, level, scale),
                                "chain {n} edge {parent}-{i} hits {j} {level:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_page_playing_sound_keeps_its_own_item_at_every_level() {
    let (mut f, ids) = fixture(7, false, false);
    f.playing = [ids[2]].into_iter().collect();
    let cal = utc_calendar();
    let facts = Facts {
        previous: None,
        ..Facts::new(&f, &cal)
    };
    let tree = &f.forest.tabs()[0];
    for level in Level::ALL {
        let items = fold_plain(&facts, tree, level).items;
        let playing: Vec<_> = items.iter().filter(|i| i.appearance.playing).collect();
        assert_eq!(playing.len(), 1, "{level:?}");
        assert_eq!(playing[0].pages, [ids[2]], "{level:?}");
        let value = playing[0].paint(&facts, level);
        assert_eq!(value["playing"], true);
        assert!(value["tip"].as_str().unwrap().contains("playing sound"));
        assert!(items
            .iter()
            .filter(|i| !i.appearance.playing)
            .all(|i| !i.pages.contains(&ids[2])));
    }
}

fn dated_hub_fixture(
    branches: &[(i64, usize, &str, bool, bool)],
    root_at: i64,
    current_branch: Option<usize>,
    previous_branch: Option<usize>,
) -> (ChromeFrame, VisitId, Vec<Vec<VisitId>>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let mut b = Browser::open(&path).unwrap();
    let root = b
        .add_roots(&[url::Url::parse("https://youtube.test/").unwrap()])
        .unwrap()[0];
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute(
        "UPDATE visits SET title='YouTube', created_at=?1, opened_at=?1 WHERE id=?2",
        rusqlite::params![root_at, root.to_string()],
    )
    .unwrap();
    db.execute(
        "UPDATE visit_events SET at=?1 WHERE visit_id=?2",
        rusqlite::params![root_at, root.to_string()],
    )
    .unwrap();
    let mut branch_ids = Vec::new();
    for (bi, &(at, depth, label, waiting, later)) in branches.iter().enumerate() {
        let mut chain = Vec::new();
        let mut parent = root;
        for step in 0..depth {
            let id: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
            let opened = (!waiting || step < depth - 1).then_some(at + step as i64);
            let (seat, seat_at) = if later && step == depth - 1 {
                (Some("pinned"), Some(at))
            } else {
                (None, None)
            };
            db.execute(
                "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at,seat,seat_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                rusqlite::params![
                    id.to_string(),
                    parent.to_string(),
                    format!("https://video{bi}.test/watch/{step}"),
                    format!("{label} {step}"),
                    at + step as i64,
                    opened,
                    seat,
                    seat_at,
                ],
            )
            .unwrap();
            if opened.is_some() {
                db.execute(
                    "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'new',?2)",
                    rusqlite::params![id.to_string(), at + step as i64],
                )
                .unwrap();
            }
            chain.push(id);
            parent = id;
        }
        branch_ids.push(chain);
    }
    if let Some(prev) = previous_branch {
        let id = *branch_ids[prev].last().unwrap();
        let at = branches[prev].0;
        db.execute(
            "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'return',?2)",
            rusqlite::params![id.to_string(), at],
        )
        .unwrap();
    } else {
        db.execute(
            "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'return',?2)",
            rusqlite::params![root.to_string(), root_at],
        )
        .unwrap();
    }
    let current = current_branch
        .map(|i| *branch_ids[i].last().unwrap())
        .unwrap_or(root);
    db.execute("UPDATE session SET current_id=?1", [current.to_string()])
        .unwrap();
    db.execute(
        "UPDATE tree_state SET last_visit_id=?1",
        [current.to_string()],
    )
    .unwrap();
    let forest =
        ForestProjection::from_snapshot(b.snapshot().unwrap(), b.tree_states().unwrap()).unwrap();
    let mut frame = super::super::tests::fixture(1, 1);
    frame.forest = forest;
    frame.shown = b.showings().unwrap();
    (frame, root, branch_ids)
}

#[test]
fn day_key_parse_validates_calendar_dates() {
    assert_eq!(DayKey::parse("2026-12-02").unwrap().wire(), "2026-12-02");
    assert_eq!(DayKey::parse("2024-02-29").unwrap().wire(), "2024-02-29");
    for bad in [
        "",
        "2026-12",
        "2026-02-29",
        "2026-04-31",
        "2026-13-01",
        "2026-00-10",
        "2026/12/02",
        "abcd-12-02",
    ] {
        assert!(DayKey::parse(bad).is_none(), "expected invalid: {bad}");
    }
}

#[test]
fn focus_dormancy_recency_protection_min_folded_and_dst_civil_days() {
    let (plain, _) = fixture(7, true, false);
    let cal = utc_calendar();
    let plain_facts = Facts::new(&plain, &cal);
    assert!(Focus::of(&plain_facts, &plain.forest.tabs()[0])
        .days
        .is_empty());

    let day_ms = 86_400_000_i64;
    let base = 1_774_915_200_000_i64; // 2026-03-31T00:00:00Z
    let paris = FixedCalendar(
        Transitions::new(
            3600,
            vec![(1_774_746_000_000, 7200)], // 2026-03-29T01:00:00Z spring forward
        )
        .unwrap(),
    );
    let branches = vec![
        (base - 9 * day_ms, 1, "CurrOld", false, false),
        (base - 9 * day_ms, 1, "PrevOld", false, false),
        (base - 9 * day_ms, 1, "PlayingOld", false, false),
        (base - 9 * day_ms, 1, "WaitingOld", true, false),
        (base - 9 * day_ms, 1, "DotOld", false, true),
        (base - 9 * day_ms, 1, "LiveOld", false, false),
        (
            base - 3 * day_ms + 23 * 3_600_000 + 30 * 60_000,
            2,
            "SpringDst",
            false,
            false,
        ),
        (base - 5 * day_ms, 2, "OlderDay", false, false),
        (base - 3_600_000, 1, "Recent", false, false),
    ];
    let (mut frame, _, ids) = dated_hub_fixture(&branches, base, Some(0), Some(1));
    frame.playing.insert(ids[2][0]);
    frame.live.insert(ids[5][0]);

    let facts = Facts::new(&frame, &paris);
    let focus = Focus::of(&facts, &frame.forest.tabs()[0]);
    for protected in [0, 1, 2, 3, 4, 8] {
        assert!(focus.is_active(ids[protected][0]), "branch {protected}");
    }
    assert!(!focus.is_active(ids[5][0]), "live alone does not protect");
    let keys: Vec<_> = focus.days.iter().map(|d| d.key.wire()).collect();
    assert_eq!(keys, ["2026-03-29", "2026-03-26", "2026-03-22"]);

    frame.panes = Some(crate::pages::PanePair {
        left: ids[0][0],
        right: ids[5][0],
        detached: true,
    });
    let focus = Focus::of(&Facts::new(&frame, &paris), &frame.forest.tabs()[0]);
    assert!(
        focus.is_active(ids[5][0]),
        "a visible window stays on the map"
    );

    let one_dormant = vec![
        (base - 5 * day_ms, 1, "LoneOld", false, false),
        (base - 3_600_000, 1, "Recent", false, false),
    ];
    let (frame1, _, ids1) = dated_hub_fixture(&one_dormant, base, Some(1), None);
    let focus1 = Focus::of(&Facts::new(&frame1, &cal), &frame1.forest.tabs()[0]);
    assert!(focus1.days.is_empty());
    assert!(focus1.is_active(ids1[0][0]));
}

#[test]
fn fold_partition_dormant_marking_and_recency_gated_notable() {
    let day_ms = 86_400_000_i64;
    let base = 1_765_000_000_000_i64;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let mut b = Browser::open(&path).unwrap();
    let root = b
        .add_roots(&[url::Url::parse("https://youtube.test/").unwrap()])
        .unwrap()[0];
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute(
        "UPDATE visits SET title='YouTube', created_at=?1, opened_at=?1 WHERE id=?2",
        rusqlite::params![base, root.to_string()],
    )
    .unwrap();
    db.execute(
        "UPDATE visit_events SET at=?1 WHERE visit_id=?2",
        rusqlite::params![base, root.to_string()],
    )
    .unwrap();
    let specs = [
        (base - 6 * day_ms, 2, "OldA", 5usize),
        (base - 6 * day_ms, 2, "OldB", 1usize),
        (base - 4 * day_ms, 2, "MidOld", 1usize),
        (base - 3_600_000, 2, "RecentA", 5usize),
        (base - 60_000, 1, "Curr", 1usize),
    ];
    let mut branch_ids = Vec::new();
    for (bi, &(at, depth, label, shows)) in specs.iter().enumerate() {
        let mut chain = Vec::new();
        let mut parent = root;
        for step in 0..depth {
            let id: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
            db.execute(
                "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,?4,?5,?5)",
                rusqlite::params![
                    id.to_string(),
                    parent.to_string(),
                    format!("https://video{bi}.test/watch/{step}"),
                    format!("{label} {step}"),
                    at + step as i64,
                ],
            )
            .unwrap();
            for s in 0..shows {
                let kind = if s == 0 { "new" } else { "return" };
                db.execute(
                    "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,?2,?3)",
                    rusqlite::params![id.to_string(), kind, at + step as i64],
                )
                .unwrap();
            }
            chain.push(id);
            parent = id;
        }
        branch_ids.push(chain);
    }
    let current = branch_ids[4][0];
    db.execute("UPDATE session SET current_id=?1", [current.to_string()])
        .unwrap();
    db.execute(
        "UPDATE tree_state SET last_visit_id=?1",
        [current.to_string()],
    )
    .unwrap();
    let mut frame = super::super::tests::fixture(1, 1);
    frame.forest =
        ForestProjection::from_snapshot(b.snapshot().unwrap(), b.tree_states().unwrap()).unwrap();
    frame.shown = b.showings().unwrap();

    let cal = utc_calendar();
    let facts = Facts::new(&frame, &cal);
    let tree = &frame.forest.tabs()[0];
    let focus = Focus::of(&facts, tree);
    assert_eq!(focus.days.len(), 2);

    let mut unfolded = Unfolded::default();
    for open in [false, true] {
        if open {
            unfolded.set(tree.id, focus.days[0].key.clone(), true);
            unfolded.set(tree.id, focus.days[1].key.clone(), true);
        }
        for level in Level::ALL {
            let folded = items::fold(&facts, tree, &focus, &unfolded, level);
            let mut seen = HashSet::new();
            for &id in folded
                .items
                .iter()
                .flat_map(|i| &i.pages)
                .chain(folded.rail.iter().flat_map(|c| &c.pages))
            {
                assert!(
                    seen.insert(id),
                    "duplicate {id} open={open} level={level:?}"
                );
            }
            assert_eq!(seen.len(), 1 + 2 + 2 + 2 + 2 + 1);
            if open {
                assert!(folded.rail.iter().all(|c| c.pages.is_empty()));
                assert!(folded.items.iter().any(|i| i.dormant));
                let root_children: Vec<_> = folded
                    .items
                    .iter()
                    .filter(|i| i.parent == Some(0))
                    .collect();
                assert!(root_children[..folded.active_children]
                    .iter()
                    .all(|i| !i.dormant));
                assert!(root_children[folded.active_children..]
                    .iter()
                    .all(|i| i.dormant));
                if level == Level::Middle {
                    let old_a = folded
                        .items
                        .iter()
                        .find(|i| i.pages.contains(&branch_ids[0][0]))
                        .unwrap();
                    assert!(!old_a.named, "stale page with 5 showings is not notable");
                    let recent_a = folded
                        .items
                        .iter()
                        .find(|i| i.pages.contains(&branch_ids[3][0]))
                        .unwrap();
                    assert!(recent_a.named, "recent page with 5 showings is notable");
                }
            } else {
                assert!(folded.items.iter().all(|i| !i.dormant));
                assert_eq!(folded.rail[0].pages.len(), 2);
                assert_eq!(folded.rail[1].pages.len(), 4);
            }
        }
    }
}

#[test]
fn wide_hub_middle_is_shorter_than_near_and_root_aligns_to_active_work() {
    let day_ms = 86_400_000_i64;
    let base = 1_765_000_000_000_i64;
    let all_recent: Vec<_> = (0..30)
        .map(|i| (base - (i as i64) * 60_000, 1, "Video", false, false))
        .collect();
    let (frame, _, _) = dated_hub_fixture(&all_recent, base, Some(20), None);
    let cal = utc_calendar();
    let facts = Facts::new(&frame, &cal);
    let tree = &frame.forest.tabs()[0];
    let focus = Focus::of(&facts, tree);
    let mid = items::fold(&facts, tree, &focus, &Unfolded::default(), Level::Middle);
    let near = items::fold(&facts, tree, &focus, &Unfolded::default(), Level::Near);
    let room = Room {
        width: 1440.,
        height: 900.,
    };
    let placed_mid = Layout::Flow.place(Level::Middle, std::slice::from_ref(&mid), room);
    let placed_near = Layout::Flow.place(Level::Near, std::slice::from_ref(&near), room);
    let mid_bounds = placed_mid.fit(Some((0, 0))).unwrap();
    let near_bounds = placed_near.fit(Some((0, 0))).unwrap();
    assert!(
        (mid_bounds.y1 - mid_bounds.y0) < (near_bounds.y1 - near_bounds.y0),
        "Middle height {} should be shorter than Near height {}",
        mid_bounds.y1 - mid_bounds.y0,
        near_bounds.y1 - near_bounds.y0
    );
    let current_idx = mid.items.iter().position(|i| i.appearance.current).unwrap();
    assert!((placed_mid.items[0][0].y - placed_mid.items[0][current_idx].y).abs() < 1e-6);

    let mut mixed: Vec<_> = (0..26)
        .map(|i| (base - (3 + (i % 5) as i64) * day_ms, 2, "Old", false, false))
        .collect();
    for i in 0..4 {
        mixed.push((base - (i as i64) * 60_000, 1, "Recent", false, false));
    }
    let (mixed_frame, _, _) = dated_hub_fixture(&mixed, base, Some(29), None);
    let m_facts = Facts::new(&mixed_frame, &cal);
    let m_tree = &mixed_frame.forest.tabs()[0];
    let m_focus = Focus::of(&m_facts, m_tree);
    let mut unfolded = Unfolded::default();
    unfolded.set(m_tree.id, m_focus.days[0].key.clone(), true);
    let m_folded = items::fold(&m_facts, m_tree, &m_focus, &unfolded, Level::Middle);
    assert_eq!(m_folded.active_children, 4);
    let m_placed = Layout::Flow.place(Level::Middle, std::slice::from_ref(&m_folded), room);
    let active_ys: Vec<_> = m_folded
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.parent == Some(0))
        .take(m_folded.active_children)
        .map(|(i, _)| m_placed.items[0][i].y)
        .collect();
    let expected_root_y = (active_ys[0] + *active_ys.last().unwrap()) / 2.;
    assert!((m_placed.items[0][0].y - expected_root_y).abs() < 1e-6);
}

fn segment_hits_rect(
    a: Point,
    b: Point,
    cx: f64,
    cy: f64,
    hw: f64,
    above: f64,
    below: f64,
) -> bool {
    let mut lo = 0_f64;
    let mut hi = 1_f64;
    for (origin, delta, min, max) in [
        (a.x, b.x - a.x, cx - hw, cx + hw),
        (a.y, b.y - a.y, cy - above, cy + below),
    ] {
        if delta.abs() < 1e-9 {
            if origin < min || origin > max {
                return false;
            }
        } else {
            let u = (min - origin) / delta;
            let v = (max - origin) / delta;
            lo = lo.max(u.min(v));
            hi = hi.min(u.max(v));
        }
    }
    lo <= hi
}

#[test]
fn rail_non_overlap_edge_clearance_and_fit_bounds_in_flow_and_islands() {
    let day_ms = 86_400_000_i64;
    let base = 1_765_000_000_000_i64;
    let mut branches = Vec::new();
    for d in 3..=10 {
        branches.push((base - d * day_ms, 2, "ArchiveA", false, false));
        branches.push((base - d * day_ms, 1, "ArchiveB", false, false));
    }
    branches.push((base - 1_000_000, 2, "ActiveA", false, false));
    branches.push((base - 500_000, 1, "ActiveB", false, false));
    let (frame, _, _) = dated_hub_fixture(&branches, base, Some(branches.len() - 1), None);
    let cal = utc_calendar();
    let facts = Facts::new(&frame, &cal);
    let tree = &frame.forest.tabs()[0];
    let focus = Focus::of(&facts, tree);
    assert_eq!(focus.days.len(), 8);

    let room = Room {
        width: 1440.,
        height: 900.,
    };
    for open_first in [false, true] {
        let mut unfolded = Unfolded::default();
        if open_first {
            unfolded.set(tree.id, focus.days[0].key.clone(), true);
        }
        for layout in [Layout::Flow, Layout::Islands] {
            for level in Level::ALL {
                let folded = items::fold(&facts, tree, &focus, &unfolded, level);
                let placed = layout.place(level, std::slice::from_ref(&folded), room);
                let fit = placed.fit(Some((0, 0))).unwrap();
                let mut boxes: Vec<(Point, f64, f64, f64)> = Vec::new();
                for (p, item) in placed.items[0].iter().zip(&folded.items) {
                    let (above, below) = item.extent(level);
                    let hw = item.width(level) / 2.;
                    assert!(p.x - hw >= fit.x0 - 1e-6 && p.x + hw <= fit.x1 + 1e-6);
                    assert!(p.y - above >= fit.y0 - 1e-6 && p.y + below <= fit.y1 + 1e-6);
                    boxes.push((*p, hw, above, below));
                }
                let item_count = boxes.len();
                let item_bottom = boxes
                    .iter()
                    .map(|(p, _, _, below)| p.y + below)
                    .fold(0_f64, f64::max);
                for (stop, chip) in placed.rails[0].iter().zip(&folded.rail) {
                    let hw = chip.width(level) / 2.;
                    let hh = chip.height(level) / 2.;
                    assert!(stop.at.x - hw >= fit.x0 - 1e-6 && stop.at.x + hw <= fit.x1 + 1e-6);
                    assert!(stop.at.y - hh >= fit.y0 - 1e-6 && stop.at.y + hh <= fit.y1 + 1e-6);
                    if layout == Layout::Islands {
                        assert!(stop.via.is_empty());
                        assert!(stop.at.y - hh > item_bottom);
                    } else {
                        assert_eq!(stop.via.len(), 4);
                    }
                    boxes.push((stop.at, hw, hh, hh));
                }
                for scale in [level.band().min / level.band().rest, 1.] {
                    for i in 0..boxes.len() {
                        for j in (i + 1)..boxes.len() {
                            let (a, ahw, aa, ab) = boxes[i];
                            let (b, bhw, ba, bb) = boxes[j];
                            assert!(
                                (a.x - b.x).abs() * scale >= ahw + bhw
                                    || a.y * scale + ab <= b.y * scale - ba
                                    || b.y * scale + bb <= a.y * scale - aa,
                                "overlap {layout:?} {level:?} open={open_first} scale={scale} {i} {j}"
                            );
                        }
                    }
                    if layout == Layout::Flow {
                        for (c_idx, stop) in placed.rails[0].iter().enumerate() {
                            let chip_box_idx = item_count + c_idx;
                            for seg in stop.via.windows(2) {
                                let a = Point {
                                    x: seg[0].x * scale,
                                    y: seg[0].y * scale,
                                };
                                let b = Point {
                                    x: seg[1].x * scale,
                                    y: seg[1].y * scale,
                                };
                                for (idx, &(p, hw, above, below)) in boxes.iter().enumerate() {
                                    if idx == 0 || idx == chip_box_idx {
                                        continue;
                                    }
                                    assert!(
                                        !segment_hits_rect(
                                            a,
                                            b,
                                            p.x * scale,
                                            p.y * scale,
                                            hw,
                                            above,
                                            below,
                                        ),
                                        "rail segment crosses box {idx} at {level:?} scale={scale}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn day_actions_zoom_unfold_find_reveal_and_escape() {
    let day_ms = 86_400_000_i64;
    let base = 1_765_000_000_000_i64;
    let branches = vec![
        (base - 5 * day_ms, 2, "RustAsync", false, false),
        (base - 5 * day_ms, 1, "OtherOld", false, false),
        (base - 3_600_000, 1, "RustRecent", false, false),
    ];
    let (frame, root, ids) = dated_hub_fixture(&branches, base, Some(2), None);
    let tree = TreeId(root);
    let cal = utc_calendar();
    let room = Room {
        width: 1200.,
        height: 800.,
    };
    let mut state = State::default();
    let v = state.value(&frame, room, &cal);
    let chips: Vec<_> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "day")
        .collect();
    assert_eq!(chips.len(), 1);
    let day_str = chips[0]["day"].as_str().unwrap().to_owned();
    let day_key = DayKey::parse(&day_str).unwrap();

    let stale = DayKey::parse("1999-01-01").unwrap();
    assert!(matches!(
        state.input(
            Input::Day {
                tree,
                day: stale,
                act: DayAct::Open
            },
            &frame,
            &cal,
        ),
        Reply::Unchanged
    ));

    state.input(
        Input::Day {
            tree,
            day: day_key.clone(),
            act: DayAct::Open,
        },
        &frame,
        &cal,
    );
    let v_open = state.value(&frame, room, &cal);
    assert!(v_open["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["kind"] == "day" && i["open"] == true));
    state.input(
        Input::Day {
            tree,
            day: day_key.clone(),
            act: DayAct::Close,
        },
        &frame,
        &cal,
    );
    let v_closed = state.value(&frame, room, &cal);
    assert!(v_closed["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["kind"] == "day" && i["open"] == false));

    let reply = state.input(
        Input::Day {
            tree,
            day: day_key.clone(),
            act: DayAct::PutAway,
        },
        &frame,
        &cal,
    );
    match reply {
        Reply::Act(ChromeIntent::PutAwayDormant(batch)) => {
            assert_eq!(batch.tree, tree);
            assert_eq!(batch.heads, vec![ids[0][0], ids[1][0]]);
            assert!(batch.label.contains("2 branches"));
        }
        _ => panic!("expected PutAwayDormant"),
    }

    assert!(state.find("rust".into()));
    let v_find = state.value(&frame, room, &cal);
    assert_eq!(v_find["find"]["count"], "3 matches");
    let chip = v_find["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "day")
        .unwrap();
    assert_eq!(chip["hits"], 2);

    state.input(Input::Reveal, &frame, &cal);
    let r1 = state.value(&frame, room, &cal);
    assert_eq!(r1["place"]["reveal"]["seq"], 1);
    assert_eq!(r1["place"]["reveal"]["page"], ids[2][0].to_string());

    state.input(Input::Reveal, &frame, &cal);
    let r2 = state.value(&frame, room, &cal);
    assert_eq!(r2["place"]["reveal"]["seq"], 2);
    assert_eq!(r2["place"]["reveal"]["page"], ids[0][0].to_string());
    assert!(r2["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["kind"] == "day" && i["open"] == true));

    assert!(state.escape());
    assert!(state.query().is_empty());
    assert!(!state.escape());

    state.input(
        Input::Day {
            tree,
            day: day_key,
            act: DayAct::Close,
        },
        &frame,
        &cal,
    );
    state.input(
        Input::Zoom {
            level: Level::Near,
            request: 1,
            anchor: Some(ids[0][1]),
        },
        &frame,
        &cal,
    );
    let v_near = state.value(&frame, room, &cal);
    assert!(v_near["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["kind"] == "day" && i["open"] == true));
    let anchor_idx = v_near["place"]["anchor"].as_u64().unwrap() as usize;
    assert!(v_near["items"][anchor_idx]["pages"]
        .as_array()
        .unwrap()
        .contains(&json!(ids[0][1].to_string())));
}

#[test]
fn canopy_emits_standing_and_keeps_unsettled_archived_pages_drawn() {
    let base = 1_780_000_000_000_i64;
    let cal = utc_calendar();
    let branches = vec![
        (base - 3_600_000, 1, "Archived", false, false),
        (base - 1_800_000, 1, "Pinned", false, true),
        (base - 900_000, 1, "Waiting", true, false),
        (base, 1, "Current", false, false),
    ];
    let (frame, root, ids) = dated_hub_fixture(&branches, base, Some(3), None);
    let mut state = State::default();
    let room = Room {
        width: 1200.,
        height: 700.,
    };
    state.input(
        Input::Zoom {
            level: Level::Near,
            request: 1,
            anchor: None,
        },
        &frame,
        &cal,
    );
    let value = state.value(&frame, room, &cal);
    let standing_of = |visit: VisitId| -> String {
        value["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["page"] == visit.to_string())
            .expect("page item drawn in canopy")["standing"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(standing_of(root), "active");
    assert_eq!(standing_of(ids[0][0]), "archived");
    assert_eq!(standing_of(ids[1][0]), "pinned");
    assert_eq!(standing_of(ids[2][0]), "waiting");
    assert_eq!(standing_of(ids[3][0]), "active");

    assert!(matches!(
        state.input(Input::Go(ids[0][0]), &frame, &cal),
        Reply::Go(ChromeIntent::Restore(id)) if id == ids[0][0]
    ));
}
