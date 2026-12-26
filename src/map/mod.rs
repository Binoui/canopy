//! Map geometry in density-independent pixels.

mod flow;

pub use flow::{flow_trees, FlowCard, FlowEdge, FlowMap, COLUMN_STRIDE, ROW_STRIDE, TOP_PAD};

/// Measured map viewport below the header and above the bottom controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub width: f64,
    pub height: f64,
}

impl Room {
    fn is_measured(self) -> bool {
        self.width.is_finite() && self.height.is_finite() && self.width > 0.0 && self.height > 0.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub width: f64,
    pub height: f64,
}

#[cfg(test)]
mod tests;
