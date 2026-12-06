use crate::browser::{Snapshot, Spot, TreeState, Visit, VisitState};
use ulid::Ulid;
use url::Url;

use super::{flow, Point, Rect, Room};
use crate::{
    browser::{TreeId, VisitId},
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
        later_at: None,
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
    branch.later_at = Some(8);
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
