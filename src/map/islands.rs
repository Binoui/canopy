use std::f64::consts::TAU;

use crate::{
    browser::{TreeId, VisitId},
    forest::{resting_visit, site_icon, Dot, ForestProjection},
    naming::site_key,
};

use super::{Point, Room};

const ROW_HEIGHT: f64 = 146.0;
const CENTER_Y: f64 = 56.0;
const RING_RADIUS: f64 = 40.0;
const MAX_PREVIEWS: usize = 8;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Islands {
    /// Full scrollable height in dp. Island positions are at scale 1.
    pub height: f64,
    pub islands: Vec<Island>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Island {
    pub tree: TreeId,
    pub resting_page: VisitId,
    pub title: String,
    pub kind: crate::browser::TabKind,
    pub icon_site: String,
    pub center: Point,
    pub page_count: usize,
    pub waiting_count: usize,
    pub here: bool,
    pub pages: Vec<IslandPage>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IslandPage {
    pub kind: crate::browser::TabKind,
    pub icon_site: String,
    /// Position relative to the island center, in dp.
    pub offset: Point,
    pub dot: Option<Dot>,
}

/// Lays out the open trees in tab order. Rows are centered and scroll vertically.
pub fn islands(forest: &ForestProjection, here: Option<VisitId>, room: Room) -> Islands {
    let tabs = forest.tabs();
    if !room.is_measured() || tabs.is_empty() {
        return Islands::default();
    }

    let columns = if room.width >= 380.0 { 3 } else { 2 };
    let column_width = room.width / columns as f64;
    let current_tree = here.and_then(|id| forest.tree_of(id));
    let mut placed = Vec::with_capacity(tabs.len());
    for (row, trees) in tabs.chunks(columns).enumerate() {
        for (column, tree) in trees.iter().enumerate() {
            let center = Point {
                x: room.width / 2.0
                    + (column as f64 - (trees.len() - 1) as f64 / 2.0) * column_width,
                y: CENTER_Y + row as f64 * ROW_HEIGHT,
            };
            let root = forest.visit(tree.id.root()).unwrap();
            let rest = resting_visit(forest, tree, here);
            let icon = site_icon(forest, root, rest);
            let (page_count, pages) = ring(forest, root.id);
            placed.push(Island {
                tree: tree.id,
                resting_page: rest.id,
                title: tree.title.clone(),
                kind: crate::browser::tab_kind(&icon.url),
                icon_site: site_key(&icon.url).to_owned(),
                center,
                page_count,
                waiting_count: tree.dot_count,
                here: current_tree == Some(tree.id),
                pages,
            });
        }
    }
    Islands {
        height: tabs.len().div_ceil(columns) as f64 * ROW_HEIGHT + 8.0,
        islands: placed,
    }
}

fn ring(forest: &ForestProjection, root: VisitId) -> (usize, Vec<IslandPage>) {
    let mut page_count = 0;
    let mut previews = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if forest.is_settled(id) {
            continue;
        }
        stack.extend(forest.children(id).iter().rev().copied());
        if forest.is_drawn(id) {
            page_count += 1;
            if id != root && previews.len() < MAX_PREVIEWS {
                previews.push(id);
            }
        }
    }
    let count = previews.len() as f64;
    let pages = previews
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            let angle = -TAU / 4.0 + i as f64 * TAU / count;
            let (y, x) = angle.sin_cos();
            IslandPage {
                kind: crate::browser::tab_kind(&forest.visit(id).unwrap().url),
                icon_site: site_key(&forest.visit(id).unwrap().url).to_owned(),
                offset: Point {
                    x: RING_RADIUS * x,
                    y: RING_RADIUS * y,
                },
                dot: forest.dot(id),
            }
        })
        .collect();
    (page_count, pages)
}
