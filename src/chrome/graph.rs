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
