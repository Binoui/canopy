use canopy::{forest::Dot, map, views};

use super::{BrowserError, MobileBrowser, PageId, TreeId};

#[uniffi::export]
impl MobileBrowser {
    /// The map of the tree on screen, or of its whole session.
    pub fn flow(&self, room: MapRoom) -> Result<Option<FlowMap>, BrowserError> {
        let layout = self.lock()?.flow(room.into())?;
        Ok(layout().map(Into::into))
    }
}

#[derive(uniffi::Record)]
pub struct MapRoom {
    pub width: f64,
    pub height: f64,
}

impl From<MapRoom> for map::Room {
    fn from(MapRoom { width, height }: MapRoom) -> Self {
        Self { width, height }
    }
}

#[derive(uniffi::Record)]
pub struct MapPoint {
    pub x: f64,
    pub y: f64,
}

impl From<map::Point> for MapPoint {
    fn from(map::Point { x, y }: map::Point) -> Self {
        Self { x, y }
    }
}

#[derive(uniffi::Record)]
pub struct MapRect {
    pub origin: MapPoint,
    pub width: f64,
    pub height: f64,
}

impl From<map::Rect> for MapRect {
    fn from(
        map::Rect {
            origin,
            width,
            height,
        }: map::Rect,
    ) -> Self {
        Self {
            origin: origin.into(),
            width,
            height,
        }
    }
}

#[derive(uniffi::Enum)]
pub enum MapDot {
    Queued { since: i64 },
    Kept { since: i64 },
}

impl From<Dot> for MapDot {
    fn from(dot: Dot) -> Self {
        match dot {
            Dot::Queued { since } => Self::Queued { since },
            Dot::Kept { since } => Self::Kept { since },
        }
    }
}

#[derive(uniffi::Record)]
pub struct FlowMap {
    pub tree: TreeId,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    pub origin: MapPoint,
    pub cards: Vec<FlowCard>,
    pub edges: Vec<FlowEdge>,
}

impl From<views::SessionMap> for FlowMap {
    fn from(views::SessionMap { map, tabs }: views::SessionMap) -> Self {
        let map::FlowMap {
            tree,
            width,
            height,
            scale,
            origin,
            cards,
            edges,
        } = map;
        Self {
            tree: tree.into(),
            width,
            height,
            scale,
            origin: origin.into(),
            cards: cards
                .into_iter()
                .map(|card| FlowCard {
                    open: tabs.contains(&card.visit),
                    ..card.into()
                })
                .collect(),
            edges: edges.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(uniffi::Record)]
pub struct FlowCard {
    pub visit: PageId,
    pub tree: TreeId,
    /// Whether the page is open as a tab.
    pub open: bool,
    pub parent: Option<PageId>,
    pub rect: MapRect,
    pub label: String,
    pub kind: super::TabKind,
    pub icon_site: String,
    pub dot: Option<MapDot>,
    pub here: bool,
    pub on_path: bool,
}

impl From<map::FlowCard> for FlowCard {
    fn from(
        map::FlowCard {
            visit,
            tree,
            parent,
            rect,
            label,
            kind,
            icon_site,
            dot,
            here,
            on_path,
        }: map::FlowCard,
    ) -> Self {
        Self {
            visit: visit.into(),
            tree: tree.into(),
            open: false,
            parent: parent.map(Into::into),
            rect: rect.into(),
            label,
            kind: kind.into(),
            icon_site,
            dot: dot.map(Into::into),
            here,
            on_path,
        }
    }
}

#[derive(uniffi::Record)]
pub struct FlowEdge {
    pub from: PageId,
    pub to: PageId,
    pub start: MapPoint,
    pub control_a: MapPoint,
    pub control_b: MapPoint,
    pub end: MapPoint,
    pub on_path: bool,
}

impl From<map::FlowEdge> for FlowEdge {
    fn from(
        map::FlowEdge {
            from,
            to,
            start,
            control_a,
            control_b,
            end,
            on_path,
        }: map::FlowEdge,
    ) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            start: start.into(),
            control_a: control_a.into(),
            control_b: control_b.into(),
            end: end.into(),
            on_path,
        }
    }
}
