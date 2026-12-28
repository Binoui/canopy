use gpui::{Bounds, Pixels, point, px, size};

/// Wide enough to grab between two pages.
pub(super) const GAP: Pixels = px(10.);
pub(super) const MIN_WIDTH: Pixels = px(200.);

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "f32")]
pub(super) struct Split(f32);

impl TryFrom<f32> for Split {
    type Error = &'static str;

    fn try_from(fraction: f32) -> Result<Self, Self::Error> {
        if fraction > 0. && fraction < 1. {
            Ok(Self(fraction))
        } else {
            Err("Split fraction must be strictly between zero and one")
        }
    }
}

impl Default for Split {
    fn default() -> Self {
        Self(0.5)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) panes: [Bounds<Pixels>; 2],
    pub(super) center: Pixels,
}

fn available(bounds: Bounds<Pixels>) -> Pixels {
    (bounds.size.width - GAP).max(Pixels::ZERO)
}

fn left_width(available: Pixels, requested: Pixels) -> Pixels {
    let half = available / 2.;
    if half <= MIN_WIDTH || requested == half {
        return half.floor();
    }
    requested
        .round()
        .clamp(MIN_WIDTH, (available - MIN_WIDTH).floor())
}

impl Split {
    pub(super) fn moved_to(self, bounds: Bounds<Pixels>, center: Pixels) -> Self {
        let available = available(bounds);
        let left = left_width(available, center - bounds.left() - GAP / 2.);
        if left == left_width(available, available * self.0) {
            self
        } else {
            Self(left / available)
        }
    }

    pub(super) fn layout(self, bounds: Bounds<Pixels>) -> Layout {
        let available = available(bounds);
        let width = left_width(available, available * self.0);
        let remainder = available - width;
        let height = bounds.size.height;
        let left = Bounds::new(bounds.origin, size(width, height));
        let right = Bounds::new(
            point(bounds.right() - remainder, bounds.top()),
            size(remainder, height),
        );
        Layout {
            panes: [left, right],
            center: (left.right() + right.left()) / 2.,
        }
    }
}

pub(super) fn pair_bounds(mut bounds: Bounds<Pixels>, third: bool) -> Bounds<Pixels> {
    if third && bounds.size.width >= px(960.) {
        bounds.size.width -= ((bounds.size.width - GAP * 2.) / 3.).floor() + GAP;
    }
    bounds
}

pub(super) fn with_third(bounds: Bounds<Pixels>, split: Split) -> (Layout, Bounds<Pixels>) {
    let area = pair_bounds(bounds, true);
    let mut pair = split.layout(area);
    let third = if area != bounds {
        Bounds::from_corners(point(area.right() + GAP, area.top()), bounds.bottom_right())
    } else {
        let right = &mut pair.panes[1];
        right.size.height = ((bounds.size.height - GAP).max(Pixels::ZERO) / 2.).floor();
        let top = (right.bottom() + GAP).min(bounds.bottom());
        Bounds::from_corners(point(right.left(), top), bounds.bottom_right())
    };
    (pair, third)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(width: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(264.), px(44.)), size(px(width), px(600.)))
    }

    #[test]
    fn new_pairs_give_the_odd_pixel_to_the_right() {
        let [left, right] = Split::default().layout(area(811.)).panes;
        assert_eq!(left.size.width, px(400.));
        assert_eq!(right.size.width, px(401.));
    }

    #[test]
    fn dragged_center_is_absolute_and_scales_with_the_available_width() {
        let split = Split::default().moved_to(area(1002.), px(564.8));
        let layout = split.layout(area(1002.));
        assert_eq!(layout.center, px(565.));
        assert_eq!(layout.panes[0], area(296.));
        assert_eq!(
            layout.panes[1],
            Bounds::new(point(px(570.), px(44.)), size(px(696.), px(600.)))
        );
        assert_eq!(split.layout(area(1502.)).center, px(714.));
    }

    #[test]
    fn dragging_past_either_edge_preserves_both_minimum_widths() {
        let bounds = area(802.);
        let left = Split::default().moved_to(bounds, px(0.)).layout(bounds);
        let right = Split::default().moved_to(bounds, px(1200.)).layout(bounds);
        assert_eq!(left.panes[0].size.width, px(200.));
        assert_eq!(right.panes[1].size.width, px(200.));
    }

    #[test]
    fn narrow_windows_share_the_space_and_keep_the_remainder_on_the_right() {
        let split = Split::default().moved_to(area(802.), px(465.));
        let [left, right] = split.layout(area(301.)).panes;
        assert_eq!(left.size.width, px(145.));
        assert_eq!(right.size.width, px(146.));
        assert_eq!(right.left() - left.right(), GAP);
        assert_eq!(right.right(), area(301.).right());
    }

    #[test]
    fn pressing_a_clamped_divider_keeps_the_preferred_split() {
        let split = Split::default().moved_to(area(1002.), px(965.));
        let narrow = area(476.);
        let center = split.layout(narrow).center;
        assert_eq!(split.moved_to(narrow, center), split);
        assert_eq!(split.moved_to(narrow, center + px(1.)), split);
    }

    #[test]
    fn dragging_without_space_for_pages_keeps_a_usable_split() {
        for width in [0., 2., 10.] {
            let bounds = area(width);
            let split = Split::default().moved_to(bounds, px(300.));
            assert_eq!(
                split.layout(bounds).panes.map(|p| p.size.width),
                [px(0.); 2]
            );
            assert_eq!(split.layout(area(802.)).center, px(665.));
        }
    }

    #[test]
    fn third_is_a_column_or_shares_the_right_side() {
        let wide = area(1016.);
        let (pair, third) = with_third(wide, Split::default());
        assert_eq!(third.left(), pair.panes[1].right() + GAP);
        assert_eq!(third.top(), wide.top());
        assert_eq!(third.bottom_right(), wide.bottom_right());
        assert_eq!(
            pair.center,
            Split::default().layout(pair_bounds(wide, true)).center
        );
        let narrow = area(740.);
        let (pair, third) = with_third(narrow, Split::default());
        assert_eq!(third.left(), pair.panes[1].left());
        assert_eq!(third.top(), pair.panes[1].bottom() + GAP);
        assert_eq!(third.bottom_right(), narrow.bottom_right());
        assert_eq!(pair.panes[0].size.height, narrow.size.height);
    }
}
