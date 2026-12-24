use std::collections::VecDeque;

use crate::{
    browser::{Place, TreeId, VisitId},
    forest::{Dot, ForestProjection},
    naming::{short_name, site_key},
};

use super::{Point, Rect, Room};

const CARD_WIDTH: f64 = 92.0;
const CARD_HEIGHT: f64 = 120.0;
const COLUMN_STRIDE: f64 = CARD_WIDTH + 14.0;
const ROW_STRIDE: f64 = CARD_HEIGHT + 60.0;
const TOP_PAD: f64 = 28.0;
const BOTTOM_PAD: f64 = 24.0;
const SIDE_PAD: f64 = 12.0;

/// The size, cards and curves use the map's unscaled coordinate space.
/// Multiply a point by `scale` and add `origin` to fit it in the room.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowMap {
    pub tree: TreeId,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    pub origin: Point,
    pub cards: Vec<FlowCard>,
    pub edges: Vec<FlowEdge>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlowCard {
    pub visit: VisitId,
    /// The parent card, when the map draws one.
    pub parent: Option<VisitId>,
    pub rect: Rect,
    pub label: String,
    pub kind: crate::browser::TabKind,
    pub icon_site: String,
    pub dot: Option<Dot>,
    pub here: bool,
    pub on_path: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlowEdge {
    pub from: VisitId,
    pub to: VisitId,
    pub start: Point,
    pub control_a: Point,
    pub control_b: Point,
    pub end: Point,
    pub on_path: bool,
}

impl FlowEdge {
    fn between(parent: &FlowCard, child: &FlowCard) -> Self {
        let start = Point {
            x: parent.rect.origin.x + CARD_WIDTH / 2.0,
            y: parent.rect.origin.y + CARD_HEIGHT + 22.0,
        };
        let end = Point {
            x: child.rect.origin.x + CARD_WIDTH / 2.0,
            y: child.rect.origin.y - if child.here { 30.0 } else { 6.0 },
        };
        let mid = (start.y + end.y) / 2.0;
        Self {
            from: parent.visit,
            to: child.visit,
            start,
            control_a: Point { x: start.x, y: mid },
            control_b: Point { x: end.x, y: mid },
            end,
            on_path: child.on_path,
        }
    }
}

struct Node {
    visit: VisitId,
    parent: Option<usize>,
    depth: usize,
    child_leaves: usize,
    on_path: bool,
}

/// Lays out one open tree in preorder. An absent or closed tree, a tree without
/// drawable pages, and an unmeasured room each yield an empty map.
pub fn flow(forest: &ForestProjection, tree: TreeId, here: Option<VisitId>, room: Room) -> FlowMap {
    flow_trees(forest, tree, &[tree], here, room)
}

/// Draws open and history trees in the supplied order. Returns an empty map
/// if the active tree is closed or the room is unmeasured.
pub fn flow_trees(
    forest: &ForestProjection,
    active: TreeId,
    trees: &[TreeId],
    here: Option<VisitId>,
    room: Room,
) -> FlowMap {
    let mut map = FlowMap {
        tree: active,
        width: 0.0,
        height: 0.0,
        scale: 1.0,
        origin: Point::default(),
        cards: Vec::new(),
        edges: Vec::new(),
    };
    if !room.is_measured() || !forest.tree(active).is_some_and(|t| t.place.is_tab()) {
        return map;
    }

    let mut nodes: Vec<Node> = Vec::new();
    let mut roots = trees
        .iter()
        .filter_map(|&id| forest.tree(id))
        .filter(|tree| tree.place.is_tab() || matches!(tree.place, Place::History { .. }))
        .map(|tree| (tree.id.root(), None::<usize>));
    let mut pending = VecDeque::new();
    let mut max_depth = 0;
    while let Some((visit, parent)) = pending.pop_front().or_else(|| roots.next()) {
        if forest.is_settled(visit) {
            continue;
        }
        if parent.is_some() && forest.visit(visit).unwrap().navigation_parent().is_none() {
            pending.push_back((visit, None));
            continue;
        }
        let drawn_parent = if forest.is_drawn(visit) {
            let depth = parent.map_or(0, |i| nodes[i].depth + 1);
            max_depth = max_depth.max(depth);
            let index = nodes.len();
            nodes.push(Node {
                visit,
                parent,
                depth,
                child_leaves: 0,
                on_path: here == Some(visit),
            });
            Some(index)
        } else {
            parent
        };
        for &child in forest.children(visit).iter().rev() {
            pending.push_front((child, drawn_parent));
        }
    }
    if nodes.is_empty() {
        return map;
    }

    let mut leaf_count = 0;
    for i in (0..nodes.len()).rev() {
        let node = &nodes[i];
        leaf_count += usize::from(node.child_leaves == 0);
        if let Some(parent) = node.parent {
            let leaves = node.child_leaves.max(1);
            let on_path = node.on_path;
            nodes[parent].child_leaves += leaves;
            nodes[parent].on_path |= on_path;
        }
    }

    map.width = CARD_WIDTH + (leaf_count - 1) as f64 * COLUMN_STRIDE;
    map.height = TOP_PAD + max_depth as f64 * ROW_STRIDE + CARD_HEIGHT + BOTTOM_PAD;
    let side_pad = SIDE_PAD.min(room.width / 4.0);
    map.scale = 1.1_f64
        .min((room.width - 2.0 * side_pad) / map.width)
        .min(room.height / map.height);
    map.origin = Point {
        x: (room.width - map.width * map.scale) / 2.0,
        y: (room.height - map.height * map.scale) / 2.0,
    };

    map.cards.reserve(nodes.len());
    map.edges.reserve(nodes.len() - 1);
    let mut next_leaf = 0;
    for node in nodes {
        let leaf_span = node.child_leaves.max(1);
        let rect = Rect {
            origin: Point {
                x: (next_leaf as f64 + (leaf_span - 1) as f64 / 2.0) * COLUMN_STRIDE,
                y: TOP_PAD + node.depth as f64 * ROW_STRIDE,
            },
            width: CARD_WIDTH,
            height: CARD_HEIGHT,
        };
        let parent = node.parent.map(|i| &map.cards[i]);
        let visit = forest.visit(node.visit).unwrap();
        let card = FlowCard {
            visit: node.visit,
            parent: parent.map(|card| card.visit),
            rect,
            label: short_name(forest, node.visit),
            kind: crate::browser::tab_kind(&visit.url),
            icon_site: site_key(&visit.url).to_owned(),
            dot: forest.dot(node.visit),
            here: here == Some(node.visit),
            on_path: node.on_path,
        };
        if let Some(parent) = parent {
            map.edges.push(FlowEdge::between(parent, &card));
        }
        map.cards.push(card);
        next_leaf += usize::from(node.child_leaves == 0);
    }
    map
}
