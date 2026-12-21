use std::time::{Duration, Instant};

use ulid::Ulid;
use url::Url;

use super::{flow, flow_trees, islands, Islands, Point, Rect, Room};
use crate::{
    browser::{Snapshot, Spot, TreeId, TreeState, Visit, VisitId, VisitState},
    forest::{Dot, ForestProjection},
};

const ROOM: Room = Room {
    width: 412.0,
    height: 616.0,
};

fn id(number: u32) -> VisitId {
    Ulid::from(u128::from(number)).to_string().parse().unwrap()
}

fn page(number: u32, parent: Option<u32>) -> Visit {
    Visit {
        id: id(number),
        parent: parent.map(id),
        dismissed_at: None,
        branch_settled_at: None,
        branch_start: false,
        later_at: None,
        seat: None,
        url: Url::parse("https://www.example.org/page").unwrap(),
        title: format!("Page {number}"),
        created_at: i64::from(number),
        opened_at: Some(i64::from(number)),
        state: VisitState::Opened,
        source: None,
    }
}

fn queued(mut visit: Visit) -> Visit {
    visit.opened_at = None;
    visit.state = VisitState::Queued;
    visit
}

fn tab(root: u32, last_visit: u32) -> TreeState {
    TreeState {
        root: TreeId(id(root)),
        last_visit: id(last_visit),
        last_event_at: None,
        note: None,
        name: None,
        spot: Spot::Tab {
            pinned: false,
            position: root,
        },
    }
}

fn forest(visits: Vec<Visit>, trees: Vec<TreeState>) -> ForestProjection {
    ForestProjection::from_snapshot(
        Snapshot {
            visits,
            current: None,
        },
        trees,
    )
    .unwrap()
}

#[test]
fn flow_centers_one_unscaled_card_and_caps_its_fit() {
    let tree = TreeId(id(1));
    let forest = forest(vec![page(1, None)], vec![tab(1, 1)]);
    let map = flow(&forest, tree, Some(id(1)), ROOM);
    assert_eq!((map.width, map.height, map.scale), (92.0, 172.0, 1.1));
    assert_eq!(map.origin.x + map.width * map.scale / 2.0, ROOM.width / 2.0);
    assert_eq!(
        map.origin.y + map.height * map.scale / 2.0,
        ROOM.height / 2.0
    );
    let [card] = map.cards.as_slice() else {
        panic!("one card for one page");
    };
    assert_eq!(
        card.rect,
        Rect {
            origin: Point { x: 0.0, y: 28.0 },
            width: 92.0,
            height: 120.0,
        }
    );
    assert_eq!(card.visit, id(1));
    assert_eq!(card.parent, None);
    assert_eq!(card.label, "Page 1");
    assert_eq!(card.icon_site, "example.org");
    assert_eq!(card.dot, None);
    assert!(card.here && card.on_path);
    assert!(map.edges.is_empty());
}

#[test]
fn flow_fits_a_chain_by_height_without_changing_card_positions() {
    let tree = TreeId(id(1));
    let forest = forest(
        (1..=16)
            .map(|n| page(n, n.checked_sub(1).filter(|&p| p > 0)))
            .collect(),
        vec![tab(1, 16)],
    );
    let map = flow(&forest, tree, Some(id(16)), ROOM);
    assert_eq!((map.width, map.height), (92.0, 2872.0));
    assert_eq!(map.scale, ROOM.height / 2872.0);
    for (depth, card) in map.cards.iter().enumerate() {
        assert_eq!(
            card.rect.origin,
            Point {
                x: 0.0,
                y: 28.0 + depth as f64 * 180.0
            }
        );
        assert!(card.on_path);
    }
    assert_eq!(map.edges.len(), 15);
    let small = flow(
        &forest,
        tree,
        Some(id(16)),
        Room {
            width: 240.0,
            height: 120.0,
        },
    );
    assert_eq!(small.scale, 120.0 / 2872.0);
    assert_eq!(small.cards, map.cards);
    assert_eq!(small.edges, map.edges);
}

#[test]
fn flow_fits_a_wide_fan_by_width() {
    let tree = TreeId(id(1));
    let forest = forest(
        std::iter::once(page(1, None))
            .chain((2..=9).map(|n| page(n, Some(1))))
            .collect(),
        vec![tab(1, 1)],
    );
    let map = flow(&forest, tree, None, ROOM);
    assert_eq!(map.width, 834.0);
    assert_eq!(map.scale, 388.0 / 834.0);
    assert_eq!(map.origin.x, 12.0);
    assert_eq!(map.cards[0].rect.origin.x, 371.0);
    for (column, card) in map.cards[1..].iter().enumerate() {
        assert_eq!(card.visit, id(column as u32 + 2));
        assert_eq!(card.rect.origin.x, column as f64 * 106.0);
    }
}

#[test]
fn flow_marks_only_the_selected_path_and_centers_a_branch_over_its_leaves() {
    let mut root = page(1, None);
    root.title = "Guide · Home".to_owned();
    let mut branch = page(2, Some(1));
    branch.title = "Guide · Setup".to_owned();
    branch.seat = Some(crate::browser::SeatMark {
        seat: crate::browser::Seat::Pinned,
        since: 8,
    });
    let forest = forest(
        vec![
            page(5, Some(2)),
            queued(page(4, Some(2))),
            page(3, Some(1)),
            branch,
            root,
        ],
        vec![tab(1, 3)],
    );
    let map = flow(&forest, TreeId(id(1)), Some(id(5)), ROOM);
    assert_eq!(
        map.cards
            .iter()
            .map(|c| (c.visit, c.rect.origin.x, c.here, c.on_path))
            .collect::<Vec<_>>(),
        vec![
            (id(1), 106.0, false, true),
            (id(2), 53.0, false, true),
            (id(4), 0.0, false, false),
            (id(5), 106.0, true, true),
            (id(3), 212.0, false, false),
        ]
    );
    assert_eq!(map.cards[1].label, "Setup");
    assert_eq!(map.cards[1].dot, Some(Dot::Kept { since: 8 }));
    assert_eq!(map.cards[2].dot, Some(Dot::Queued { since: 4 }));
    assert_eq!(
        map.edges
            .iter()
            .filter(|edge| edge.on_path)
            .map(|edge| (edge.from, edge.to))
            .collect::<Vec<_>>(),
        vec![(id(1), id(2)), (id(2), id(5))]
    );
    let edge = map.edges[2];
    assert_eq!(edge.start, Point { x: 99.0, y: 350.0 });
    assert_eq!(edge.control_a, Point { x: 99.0, y: 354.0 });
    assert_eq!(edge.control_b, Point { x: 152.0, y: 354.0 });
    assert_eq!(edge.end, Point { x: 152.0, y: 358.0 });
}

#[test]
fn flow_trees_fits_only_requested_trees_in_the_given_order() {
    let mut closed = tab(8, 8);
    closed.spot = Spot::History { settled_at: 20 };
    let forest = forest(
        vec![
            page(1, None),
            page(2, Some(1)),
            page(3, Some(1)),
            page(7, None),
            page(8, None),
            page(10, None),
            page(11, Some(10)),
            queued(page(12, Some(10))),
        ],
        vec![tab(1, 3), tab(7, 7), tab(10, 11), closed],
    );
    let session = [8, 1].map(|n| TreeId(id(n)));
    let map = flow_trees(&forest, session[1], &session, Some(id(3)), ROOM);
    assert_eq!(
        map.cards.iter().map(|c| c.visit).collect::<Vec<_>>(),
        [8, 1, 2, 3].map(id)
    );
    assert!(flow(&forest, session[0], None, ROOM).cards.is_empty());
    let trees = [10, 9, 1].map(|n| TreeId(id(n)));
    let map = flow_trees(&forest, trees[0], &trees, Some(id(3)), ROOM);
    assert_eq!(map.tree, trees[0]);
    assert_eq!(
        map.cards.iter().map(|c| c.visit).collect::<Vec<_>>(),
        [10, 11, 12, 1, 2, 3].map(id)
    );
    assert_eq!(map.cards[2].dot, Some(Dot::Queued { since: 12 }));
    assert_eq!(map.cards[5].label, "Page 3");
    assert!(map.cards[5].here);
    assert_eq!(
        map.edges
            .iter()
            .map(|e| (e.from, e.to, e.on_path))
            .collect::<Vec<_>>(),
        [
            (id(10), id(11), false),
            (id(10), id(12), false),
            (id(1), id(2), false),
            (id(1), id(3), true),
        ]
    );
    assert_eq!((map.width, map.height), (410.0, 352.0));
    assert_eq!(map.scale, 388.0 / map.width);
    assert_eq!(map.origin.x, 12.0);
    for (i, card) in map.cards.iter().enumerate() {
        let rect = card.rect;
        assert!(rect.origin.x + rect.width <= map.width);
        for other in &map.cards[i + 1..] {
            if other.rect.origin.y == rect.origin.y {
                assert!(rect.origin.x + rect.width <= other.rect.origin.x);
            }
        }
    }
}

#[test]
fn flow_trees_keeps_a_branch_start_outside_its_storage_parents_leaf_span() {
    let mut branch = page(3, Some(1));
    branch.branch_start = true;
    let forest = forest(
        vec![
            page(1, None),
            page(2, Some(1)),
            branch,
            page(4, Some(1)),
            page(5, Some(3)),
            page(6, None),
        ],
        vec![tab(1, 5), tab(6, 6)],
    );
    let map = flow_trees(
        &forest,
        TreeId(id(1)),
        &[TreeId(id(1)), TreeId(id(6))],
        Some(id(5)),
        ROOM,
    );
    assert_eq!(
        map.cards
            .iter()
            .map(|c| (c.visit, c.parent, c.on_path))
            .collect::<Vec<_>>(),
        [
            (id(1), None, false),
            (id(2), Some(id(1)), false),
            (id(4), Some(id(1)), false),
            (id(3), None, true),
            (id(5), Some(id(3)), true),
            (id(6), None, false),
        ]
    );
    let branch = map.cards[3].rect;
    assert_eq!(branch.origin.y, map.cards[0].rect.origin.y);
    assert!(branch.origin.x >= map.cards[2].rect.origin.x + branch.width);
    assert!(branch.origin.x + branch.width <= map.cards[5].rect.origin.x);
    assert_eq!(map.edges.len(), 3);
    assert_eq!(
        map.edges
            .iter()
            .filter(|e| e.on_path)
            .map(|e| (e.from, e.to))
            .collect::<Vec<_>>(),
        [(id(3), id(5))]
    );
    assert_eq!(forest.visit(id(3)).unwrap().parent, Some(id(1)));
}

#[test]
fn flow_omits_the_settled_branch_and_dismissed_waiting_page() {
    let mut settled = page(2, Some(1));
    settled.branch_settled_at = Some(12);
    let mut dismissed = queued(page(3, Some(1)));
    dismissed.dismissed_at = Some(14);
    let forest = forest(
        vec![
            page(1, None),
            settled,
            dismissed,
            page(4, Some(2)),
            queued(page(5, Some(1))),
        ],
        vec![tab(1, 1)],
    );
    let map = flow(&forest, TreeId(id(1)), Some(id(4)), ROOM);
    assert_eq!(
        map.cards.iter().map(|card| card.visit).collect::<Vec<_>>(),
        vec![id(1), id(5)]
    );
    assert_eq!(map.edges.len(), 1);
    assert_eq!(map.cards[1].parent, Some(id(1)));
    assert!(map.cards.iter().all(|card| !card.here && !card.on_path));
    assert_eq!(map.width, 92.0);
}

#[test]
fn islands_keep_tab_order_and_center_partial_rows_at_both_widths() {
    let order = [2, 1, 4, 3, 5];
    let forest = forest(
        (1..=5).map(|n| page(n, None)).collect(),
        order.map(|n| tab(n, n)).to_vec(),
    );
    let centers = |width| {
        let map = islands(
            &forest,
            None,
            Room {
                width,
                height: 100.0,
            },
        );
        assert_eq!(
            map.islands
                .iter()
                .map(|island| island.tree.root())
                .collect::<Vec<_>>(),
            order.map(id),
        );
        (
            map.islands
                .iter()
                .map(|island| (island.center.x, island.center.y))
                .collect::<Vec<_>>(),
            map.height,
        )
    };
    assert_eq!(
        centers(379.0),
        (
            vec![
                (94.75, 56.0),
                (284.25, 56.0),
                (94.75, 202.0),
                (284.25, 202.0),
                (189.5, 348.0)
            ],
            446.0
        )
    );
    assert_eq!(
        centers(384.0),
        (
            vec![
                (64.0, 56.0),
                (192.0, 56.0),
                (320.0, 56.0),
                (128.0, 202.0),
                (256.0, 202.0)
            ],
            300.0
        )
    );
    assert_eq!(centers(380.0).0[2].1, 56.0);
}

#[test]
fn islands_use_the_open_trees_resting_pages_icons_and_visible_counts() {
    let mut root = page(1, None);
    root.url = Url::parse("https://search.example/search?q=trees").unwrap();
    let mut dismissed = queued(page(5, Some(1)));
    dismissed.dismissed_at = Some(12);
    let mut settled = page(6, Some(1));
    settled.branch_settled_at = Some(12);
    let mut kept = page(7, Some(1));
    kept.seat = Some(crate::browser::SeatMark {
        seat: crate::browser::Seat::Pinned,
        since: 13,
    });
    let mut main = tab(1, 2);
    main.name = Some("Tree notes".to_owned());
    let mut shelved = tab(8, 8);
    shelved.spot = Spot::Shelf {
        position: 0,
        key: crate::browser::ShelfKey(String::from("V")),
        saved_at: 20,
        open_on: None,
    };
    let mut closed = tab(9, 9);
    closed.spot = Spot::History { settled_at: 22 };
    let forest = forest(
        vec![
            root,
            page(2, Some(1)),
            page(3, None),
            queued(page(4, Some(1))),
            dismissed,
            settled,
            kept,
            page(8, None),
            page(9, None),
        ],
        vec![main, tab(3, 3), shelved, closed],
    );
    let map = islands(&forest, Some(id(7)), ROOM);
    let [main, other] = map.islands.as_slice() else {
        panic!("one island per open tree");
    };
    assert_eq!(main.tree, TreeId(id(1)));
    assert_eq!(main.title, "Tree notes");
    assert_eq!(main.icon_site, "example.org");
    assert_eq!((main.resting_page, main.here), (id(7), true));
    assert_eq!((other.resting_page, other.here), (id(3), false));
    assert_eq!((main.page_count, main.waiting_count), (4, 2));
    assert_eq!(main.pages.len(), 3);
    assert_eq!(main.pages[0].dot, None);
    assert_eq!(main.pages[1].dot, Some(Dot::Queued { since: 4 }));
    assert_eq!(main.pages[2].dot, Some(Dot::Kept { since: 13 }));
    assert!(main.pages[0].offset.x.abs() < 1e-10);
    assert_eq!(main.pages[0].offset.y, -40.0);
    assert!(main.pages[1].offset.x > 0.0);
    assert!(main.pages[2].offset.x < 0.0);
    assert_eq!(islands(&forest, None, ROOM).islands[0].resting_page, id(2));
    assert!(flow(&forest, TreeId(id(8)), None, ROOM).cards.is_empty());
}

#[test]
fn empty_forest_and_unmeasured_rooms_have_empty_maps() {
    let empty = forest(vec![], vec![]);
    let tree = TreeId(id(1));
    assert_eq!(islands(&empty, None, ROOM), Islands::default());
    let map = flow(&empty, tree, Some(id(1)), ROOM);
    assert!(map.cards.is_empty() && map.edges.is_empty());

    let populated = forest(vec![page(1, None)], vec![tab(1, 1)]);
    for room in [
        Room { width: 0.0, ..ROOM },
        Room {
            height: f64::NAN,
            ..ROOM
        },
    ] {
        assert_eq!(islands(&populated, None, room), Islands::default());
        assert_eq!(flow(&populated, tree, None, room), map);
    }
}

#[test]
fn both_layouts_finish_a_deep_and_wide_tree_within_the_time_bound() {
    const HALF: u32 = 6_000;
    const BUDGET: Duration = Duration::from_secs(2);
    let forest = forest(
        std::iter::once(page(1, None))
            .chain((2..=HALF).map(|n| page(n, Some(n - 1))))
            .chain((HALF + 1..=2 * HALF).map(|n| page(n, Some(1))))
            .collect(),
        vec![tab(1, HALF)],
    );
    let tree = TreeId(id(1));
    let start = Instant::now();
    let map = flow(&forest, tree, Some(id(HALF)), ROOM);
    let elapsed = start.elapsed();
    assert!(elapsed < BUDGET, "Flow took {elapsed:?}");
    assert_eq!(map.cards.len(), (2 * HALF) as usize);
    assert_eq!(map.edges.len(), (2 * HALF - 1) as usize);
    assert!(map.cards[HALF as usize - 1].here);
    assert_eq!(
        map.cards[HALF as usize - 1].rect.origin.y,
        28.0 + 5_999.0 * 180.0
    );
    assert_eq!(map.cards.last().unwrap().visit, id(2 * HALF));

    let start = Instant::now();
    let map = islands(&forest, Some(id(HALF)), ROOM);
    let elapsed = start.elapsed();
    assert!(elapsed < BUDGET, "Islands took {elapsed:?}");
    assert_eq!(map.islands.len(), 1);
    assert_eq!(map.islands[0].page_count, (2 * HALF) as usize);
    assert_eq!(map.islands[0].pages.len(), 8);
}
