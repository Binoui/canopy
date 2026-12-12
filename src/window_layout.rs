pub(crate) const BAR_HEIGHT: i32 = 42;
pub(crate) const SESSION_ROW_HEIGHT: i32 = 40;
pub(crate) const TOP_BAND_HEIGHT: i32 = BAR_HEIGHT + SESSION_ROW_HEIGHT;

const RAIL_WIDTH: i32 = 44;
const COLUMN_WIDTH: i32 = 264;
pub(crate) const OPEN_MIN_WIDTH: i32 = 900;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ChromeMode {
    #[default]
    Left,
    Top,
}

impl ChromeMode {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "left" => Some(Self::Left),
            "top" => Some(Self::Top),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Top => "top",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColumnRest {
    Hidden,
    Rail,
    #[default]
    Open,
}

impl ColumnRest {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "hidden" => Some(Self::Hidden),
            "rail" => Some(Self::Rail),
            "open" => Some(Self::Open),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Rail => "rail",
            Self::Open => "open",
        }
    }

    pub(crate) fn at_width(self, width: i32) -> Self {
        match self {
            Self::Open if width < OPEN_MIN_WIDTH => Self::Rail,
            rest => rest,
        }
    }

    fn inset(self) -> i32 {
        match self {
            Self::Hidden => 0,
            Self::Rail => RAIL_WIDTH,
            Self::Open => COLUMN_WIDTH,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SidePlacement {
    Unavailable,
    Hidden,
    HiddenOverlay,
    Rail,
    RailOverlay,
    Docked,
}

impl SidePlacement {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Hidden => "hidden",
            Self::HiddenOverlay => "hiddenOverlay",
            Self::Rail => "rail",
            Self::RailOverlay => "railOverlay",
            Self::Docked => "docked",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Arrangement {
    Fullscreen {
        mode: ChromeMode,
        rest: ColumnRest,
    },
    Left {
        rest: ColumnRest,
        placement: SidePlacement,
    },
    Top {
        rest: ColumnRest,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Rows {
    None,
    One(Rect),
    Two(Rect, Rect),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Size {
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub(crate) fn size(self) -> Size {
        Size {
            width: self.width,
            height: self.height,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct WindowLayout {
    window: Rect,
    band: Rect,
    rows: Rows,
    content: Rect,
    column: Option<Rect>,
    arrangement: Arrangement,
}

impl WindowLayout {
    pub(crate) fn new(size: Size, arrangement: Arrangement) -> Self {
        let width = size.width.max(1);
        let height = size.height.max(1);
        let window = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        match arrangement {
            Arrangement::Left { rest, placement } => {
                let bar_h = BAR_HEIGHT.min(height - 1);
                let inset = if matches!(placement, SidePlacement::Unavailable) {
                    0
                } else {
                    rest.at_width(width).inset().min(width - 1)
                };
                let column_width = match placement {
                    SidePlacement::Rail => RAIL_WIDTH,
                    SidePlacement::RailOverlay => RAIL_WIDTH + COLUMN_WIDTH,
                    SidePlacement::HiddenOverlay | SidePlacement::Docked => COLUMN_WIDTH,
                    SidePlacement::Unavailable | SidePlacement::Hidden => 0,
                }
                .min(width - 1);
                let docked = placement == SidePlacement::Docked;
                let band_x = if docked { column_width } else { 0 };
                let column_y = if docked { 0 } else { bar_h };
                let column_h = if docked { height } else { height - bar_h };
                let band = Rect {
                    x: band_x,
                    y: 0,
                    width: width - band_x,
                    height: bar_h,
                };
                Self {
                    window,
                    band,
                    rows: Rows::One(band),
                    content: Rect {
                        x: inset,
                        y: bar_h,
                        width: width - inset,
                        height: height - bar_h,
                    },
                    column: (column_width > 0).then_some(Rect {
                        x: 0,
                        y: column_y,
                        width: column_width,
                        height: column_h,
                    }),
                    arrangement,
                }
            }
            Arrangement::Top { .. } => {
                let row1_h = BAR_HEIGHT.min(height - 1);
                let row2_h = SESSION_ROW_HEIGHT.min((height - 1).saturating_sub(row1_h));
                let band_h = row1_h + row2_h;
                let row1 = Rect {
                    x: 0,
                    y: 0,
                    width,
                    height: row1_h,
                };
                let row2 = Rect {
                    x: 0,
                    y: row1_h,
                    width,
                    height: row2_h,
                };
                Self {
                    window,
                    band: Rect {
                        x: 0,
                        y: 0,
                        width,
                        height: band_h,
                    },
                    rows: Rows::Two(row1, row2),
                    content: Rect {
                        x: 0,
                        y: band_h,
                        width,
                        height: height - band_h,
                    },
                    column: None,
                    arrangement,
                }
            }
            Arrangement::Fullscreen { mode, rest } => {
                let content = match mode {
                    ChromeMode::Left => {
                        let bar_h = BAR_HEIGHT.min(height - 1);
                        let inset = rest.at_width(width).inset().min(width - 1);
                        Rect {
                            x: inset,
                            y: bar_h,
                            width: width - inset,
                            height: height - bar_h,
                        }
                    }
                    ChromeMode::Top => {
                        let band_h = TOP_BAND_HEIGHT.min(height - 1);
                        Rect {
                            x: 0,
                            y: band_h,
                            width,
                            height: height - band_h,
                        }
                    }
                };
                Self {
                    window,
                    band: Rect {
                        x: 0,
                        y: 0,
                        width,
                        height: 0,
                    },
                    rows: Rows::None,
                    content,
                    column: None,
                    arrangement,
                }
            }
        }
    }

    pub(crate) fn window(self) -> Rect {
        self.window
    }

    pub(crate) fn band(self) -> Rect {
        self.band
    }

    pub(crate) fn rows(self) -> Rows {
        self.rows
    }

    pub(crate) fn content(self) -> Rect {
        self.content
    }

    pub(crate) fn column(self) -> Option<Rect> {
        self.column
    }

    pub(crate) fn mode(self) -> ChromeMode {
        match self.arrangement {
            Arrangement::Left { .. } => ChromeMode::Left,
            Arrangement::Top { .. } => ChromeMode::Top,
            Arrangement::Fullscreen { mode, .. } => mode,
        }
    }

    pub(crate) fn shows_column_button(self) -> bool {
        matches!(
            self.arrangement,
            Arrangement::Left {
                placement: SidePlacement::Hidden | SidePlacement::HiddenOverlay,
                ..
            }
        )
    }

    pub(crate) fn placement(self) -> SidePlacement {
        match self.arrangement {
            Arrangement::Left { placement, .. } => placement,
            Arrangement::Top { .. } | Arrangement::Fullscreen { .. } => SidePlacement::Unavailable,
        }
    }

    pub(crate) fn rest(self) -> ColumnRest {
        match self.arrangement {
            Arrangement::Left { rest, .. }
            | Arrangement::Top { rest }
            | Arrangement::Fullscreen { rest, .. } => rest,
        }
    }

    pub(crate) fn rest_shown(self) -> ColumnRest {
        self.rest().at_width(self.window.width)
    }

    pub(crate) fn width_forced_rail(self) -> bool {
        self.mode() == ChromeMode::Left
            && self.rest() == ColumnRest::Open
            && self.rest_shown() == ColumnRest::Rail
    }

    pub(crate) fn fullscreen(self) -> bool {
        matches!(self.arrangement, Arrangement::Fullscreen { .. })
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(crate) struct LayoutStamp {
    pub id: u64,
    pub rail_session: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_placement_sets_hit_width_and_page_inset_independently() {
        use SidePlacement::*;
        for (rest, placement, column_width, page_x) in [
            (ColumnRest::Hidden, Hidden, None, 0),
            (ColumnRest::Hidden, HiddenOverlay, Some(264), 0),
            (ColumnRest::Rail, Rail, Some(44), 44),
            (ColumnRest::Rail, RailOverlay, Some(308), 44),
            (ColumnRest::Open, Docked, Some(264), 264),
            (ColumnRest::Rail, Unavailable, None, 0),
        ] {
            let layout = WindowLayout::new(
                Size {
                    width: 1240,
                    height: 800,
                },
                Arrangement::Left { rest, placement },
            );
            let docked = placement == Docked;
            let expected_band = Rect {
                x: if docked { page_x } else { 0 },
                y: 0,
                width: if docked { 1240 - page_x } else { 1240 },
                height: 42,
            };
            assert_eq!(layout.mode(), ChromeMode::Left);
            assert_eq!(layout.band(), expected_band);
            assert_eq!(layout.rows(), Rows::One(expected_band));
            assert_eq!(
                layout.content(),
                Rect {
                    x: page_x,
                    y: 42,
                    width: 1240 - page_x,
                    height: 758,
                }
            );
            assert_eq!(
                layout.column(),
                column_width.map(|width| Rect {
                    x: 0,
                    y: if docked { 0 } else { 42 },
                    width,
                    height: if docked { 800 } else { 758 },
                })
            );
        }
    }

    #[test]
    fn top_mode_uses_two_row_band_and_full_width_content() {
        let layout = WindowLayout::new(
            Size {
                width: 1240,
                height: 800,
            },
            Arrangement::Top {
                rest: ColumnRest::Rail,
            },
        );
        assert_eq!(layout.mode(), ChromeMode::Top);
        assert_eq!(layout.rest(), ColumnRest::Rail);
        assert_eq!(
            layout.band(),
            Rect {
                x: 0,
                y: 0,
                width: 1240,
                height: 82,
            }
        );
        assert_eq!(
            layout.rows(),
            Rows::Two(
                Rect {
                    x: 0,
                    y: 0,
                    width: 1240,
                    height: 42,
                },
                Rect {
                    x: 0,
                    y: 42,
                    width: 1240,
                    height: 40,
                },
            )
        );
        assert_eq!(layout.column(), None);
        assert_eq!(
            layout.content(),
            Rect {
                x: 0,
                y: 82,
                width: 1240,
                height: 718,
            }
        );
    }

    #[test]
    fn fullscreen_hides_chrome_and_keeps_hidden_views_at_their_normal_size() {
        let size = Size {
            width: 1240,
            height: 800,
        };
        let left_fs = WindowLayout::new(
            size,
            Arrangement::Fullscreen {
                mode: ChromeMode::Left,
                rest: ColumnRest::Open,
            },
        );
        assert_eq!(
            left_fs.window(),
            Rect {
                x: 0,
                y: 0,
                width: 1240,
                height: 800,
            }
        );
        assert_eq!(left_fs.band().height, 0);
        assert_eq!(left_fs.rows(), Rows::None);
        assert_eq!(left_fs.column(), None);
        assert!(left_fs.fullscreen());
        assert_eq!(
            left_fs.content(),
            WindowLayout::new(
                size,
                Arrangement::Left {
                    rest: ColumnRest::Open,
                    placement: SidePlacement::Docked,
                },
            )
            .content()
        );

        let top_fs = WindowLayout::new(
            size,
            Arrangement::Fullscreen {
                mode: ChromeMode::Top,
                rest: ColumnRest::Open,
            },
        );
        assert_eq!(top_fs.band().height, 0);
        assert_eq!(top_fs.rows(), Rows::None);
        assert_eq!(top_fs.column(), None);
        assert_eq!(
            top_fs.content(),
            WindowLayout::new(
                size,
                Arrangement::Top {
                    rest: ColumnRest::Open
                }
            )
            .content()
        );
    }

    #[test]
    fn even_a_tiny_window_leaves_room_for_the_page() {
        let left = WindowLayout::new(
            Size {
                width: 12,
                height: 8,
            },
            Arrangement::Left {
                rest: ColumnRest::Open,
                placement: SidePlacement::Rail,
            },
        );
        assert_eq!(
            left.content(),
            Rect {
                x: 11,
                y: 7,
                width: 1,
                height: 1,
            }
        );

        let top = WindowLayout::new(
            Size {
                width: 12,
                height: 8,
            },
            Arrangement::Top {
                rest: ColumnRest::Open,
            },
        );
        assert_eq!(
            top.content(),
            Rect {
                x: 0,
                y: 7,
                width: 12,
                height: 1,
            }
        );
    }

    fn rects_overlap(a: Rect, b: Rect) -> bool {
        a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
    }

    fn covers_window(window: Rect, rects: &[Rect]) -> bool {
        for &r in rects {
            if r.width < 0
                || r.height < 0
                || r.x < window.x
                || r.y < window.y
                || r.x + r.width > window.x + window.width
                || r.y + r.height > window.y + window.height
            {
                return false;
            }
        }
        let mut xs = vec![window.x, window.x + window.width];
        let mut ys = vec![window.y, window.y + window.height];
        for &r in rects {
            xs.push(r.x);
            xs.push(r.x + r.width);
            ys.push(r.y);
            ys.push(r.y + r.height);
        }
        xs.sort_unstable();
        xs.dedup();
        ys.sort_unstable();
        ys.dedup();
        for xw in xs.windows(2) {
            for yw in ys.windows(2) {
                let (x, y) = (xw[0], yw[0]);
                let hit = rects
                    .iter()
                    .any(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height);
                if !hit {
                    return false;
                }
            }
        }
        true
    }

    #[test]
    fn left_geometry_keeps_band_disjoint_from_column_and_covers_window() {
        use SidePlacement::*;
        let rests = [ColumnRest::Hidden, ColumnRest::Rail, ColumnRest::Open];
        let placements = [
            Unavailable,
            Hidden,
            HiddenOverlay,
            Rail,
            RailOverlay,
            Docked,
        ];
        for width in [12, 320, 640, 899, 900, 1240] {
            for height in [8, 600, 800] {
                let size = Size { width, height };
                for rest in rests {
                    for placement in placements {
                        let layout = WindowLayout::new(size, Arrangement::Left { rest, placement });
                        if let Some(column) = layout.column() {
                            assert!(
                                !rects_overlap(layout.band(), column),
                                "band {:?} and column {:?} overlapped for {:?}/{:?} at {}x{}",
                                layout.band(),
                                column,
                                rest,
                                placement,
                                width,
                                height
                            );
                        }
                        if placement != Docked {
                            assert_eq!(layout.band().x, 0);
                            assert_eq!(layout.band().y, 0);
                            assert_eq!(layout.band().width, width);
                            if let Some(column) = layout.column() {
                                assert_eq!(column.y, layout.band().height);
                                assert_eq!(column.height, height - layout.band().height);
                            }
                        }
                        let consistent = match placement {
                            Unavailable => true,
                            Hidden | HiddenOverlay => rest.at_width(width) == ColumnRest::Hidden,
                            Rail | RailOverlay => rest.at_width(width) == ColumnRest::Rail,
                            Docked => rest.at_width(width) == ColumnRest::Open,
                        };
                        if consistent {
                            let mut parts = vec![layout.band(), layout.content()];
                            if let Some(column) = layout.column() {
                                parts.push(column);
                            }
                            assert!(
                                covers_window(layout.window(), &parts),
                                "rects {:?} did not cover window {:?} for {:?}/{:?}",
                                parts,
                                layout.window(),
                                rest,
                                placement
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn top_preserves_saved_rest_and_width_forced_rail_matches_threshold() {
        for rest in [ColumnRest::Hidden, ColumnRest::Rail, ColumnRest::Open] {
            for width in [12, 320, 640, 899, 900, 1240] {
                let size = Size { width, height: 800 };
                let top = WindowLayout::new(size, Arrangement::Top { rest });
                assert_eq!(top.rest(), rest);
                assert!(!top.width_forced_rail());
                assert!(covers_window(top.window(), &[top.band(), top.content()]));

                let left = WindowLayout::new(
                    size,
                    Arrangement::Left {
                        rest,
                        placement: SidePlacement::Rail,
                    },
                );
                let expected_forced = rest == ColumnRest::Open && width < OPEN_MIN_WIDTH;
                assert_eq!(left.width_forced_rail(), expected_forced);
                assert_eq!(
                    left.rest_shown(),
                    if expected_forced {
                        ColumnRest::Rail
                    } else {
                        rest
                    }
                );
            }
        }
    }

    #[test]
    fn chrome_mode_round_trips_and_defaults_to_left() {
        assert_eq!(ChromeMode::default(), ChromeMode::Left);
        for (mode, raw) in [(ChromeMode::Left, "left"), (ChromeMode::Top, "top")] {
            assert_eq!(mode.as_str(), raw);
            assert_eq!(ChromeMode::parse(raw), Some(mode));
        }
        assert_eq!(ChromeMode::parse("right"), None);
        assert_eq!(ChromeMode::parse(""), None);
    }
}
