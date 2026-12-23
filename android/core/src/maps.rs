use canopy::{forest::Dot, map};

use super::{BrowserError, MobileBrowser, PageId, TreeId};

#[uniffi::export]
impl MobileBrowser {
    pub fn flow(
        &self,
        room: MapRoom,
        tree: Option<TreeId>,
    ) -> Result<Option<FlowMap>, BrowserError> {
        let room = room.into();
        let layout = match tree {
            Some(tree) => {
                let tree = tree.parse()?;
                let layout = self.lock()?.flow_for(room, tree)?;
                layout()
            }
            None => {
                let layout = self.lock()?.flow(room)?;
                layout()
            }
        };
        Ok(layout.map(Into::into))
    }

    pub fn islands(&self, room: MapRoom) -> Result<Islands, BrowserError> {
        let layout = self.lock()?.islands(room.into())?;
        Ok(layout().into())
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

impl From<map::FlowMap> for FlowMap {
    fn from(
        map::FlowMap {
            tree,
            width,
            height,
            scale,
            origin,
            cards,
            edges,
        }: map::FlowMap,
    ) -> Self {
        Self {
            tree: tree.into(),
            width,
            height,
            scale,
            origin: origin.into(),
            cards: cards.into_iter().map(Into::into).collect(),
            edges: edges.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(uniffi::Record)]
pub struct FlowCard {
    pub visit: PageId,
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

#[derive(uniffi::Record)]
pub struct Islands {
    pub height: f64,
    pub islands: Vec<Island>,
}

impl From<map::Islands> for Islands {
    fn from(map::Islands { height, islands }: map::Islands) -> Self {
        Self {
            height,
            islands: islands.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(uniffi::Record)]
pub struct Island {
    pub tree: TreeId,
    pub resting_page: PageId,
    pub title: String,
    pub kind: super::TabKind,
    pub icon_site: String,
    pub center: MapPoint,
    pub page_count: u32,
    pub waiting_count: u32,
    pub here: bool,
    pub pages: Vec<IslandPage>,
}

impl From<map::Island> for Island {
    fn from(
        map::Island {
            tree,
            resting_page,
            title,
            kind,
            icon_site,
            center,
            page_count,
            waiting_count,
            here,
            pages,
        }: map::Island,
    ) -> Self {
        Self {
            tree: tree.into(),
            resting_page: resting_page.into(),
            title,
            kind: kind.into(),
            icon_site,
            center: center.into(),
            page_count: u32::try_from(page_count).unwrap_or(u32::MAX),
            waiting_count: u32::try_from(waiting_count).unwrap_or(u32::MAX),
            here,
            pages: pages.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(uniffi::Record)]
pub struct IslandPage {
    pub kind: super::TabKind,
    pub icon_site: String,
    pub offset: MapPoint,
    pub dot: Option<MapDot>,
}

impl From<map::IslandPage> for IslandPage {
    fn from(
        map::IslandPage {
            kind,
            icon_site,
            offset,
            dot,
        }: map::IslandPage,
    ) -> Self {
        Self {
            kind: kind.into(),
            icon_site,
            offset: offset.into(),
            dot: dot.map(Into::into),
        }
    }
}
