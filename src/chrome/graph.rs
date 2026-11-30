use crate::{browser::VisitId, forest::ForestProjection};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub s: f64,
    pub w: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EdgeKind {
    Path,
    Pending,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Edge {
    pub from: VisitId,
    pub to: VisitId,
    pub kind: EdgeKind,
    pub from_bottom: bool,
}

pub(crate) fn short_name(forest: &ForestProjection, id: VisitId) -> String {
    let v = forest.visit(id).unwrap();
    let name = crate::naming::page_name(&v.title, &v.url);
    v.parent.and_then(|id| forest.visit(id)).map_or_else(
        || name.clone(),
        |parent| distinct_name(&name, &crate::naming::page_name(&parent.title, &parent.url)),
    )
}

pub(crate) fn distinct_name(name: &str, related: &str) -> String {
    for sep in [" · ", " - ", " | ", " — ", " – ", " : "] {
        let pieces: Vec<_> = name.split(sep).collect();
        let parent_pieces: Vec<_> = related.split(sep).collect();
        let unique: Vec<_> = pieces
            .iter()
            .filter(|p| !parent_pieces.contains(p))
            .copied()
            .collect();
        if !unique.is_empty() && unique.len() < pieces.len() {
            return unique.join(sep);
        }
    }
    name.to_owned()
}

pub(crate) fn edge_kind(forest: &ForestProjection, id: VisitId) -> EdgeKind {
    if forest.is_waiting(id) {
        EdgeKind::Pending
    } else {
        EdgeKind::Plain
    }
}

pub(crate) fn edge_curve(edge: &Edge, a: Rect, b: Rect) -> [(f64, f64); 4] {
    let (ex, ey) = (b.x - b.w / 2., b.y);
    if edge.from_bottom {
        let (sx, sy) = (a.x, a.y + a.s / 2.);
        return [(sx, sy), (sx, ey), (sx + (ex - sx) * 0.3, ey), (ex, ey)];
    }
    let (sx, sy) = (a.x + a.w / 2., a.y);
    let dx = ((ex - sx) / 2.).max(5.);
    [(sx, sy), (sx + dx, sy), (ex - dx, ey), (ex, ey)]
}
