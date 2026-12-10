pub(crate) const BAR_HEIGHT: i32 = 42;
pub(crate) const SESSION_ROW_HEIGHT: i32 = 40;
pub(crate) const TOP_BAND_HEIGHT: i32 = BAR_HEIGHT + SESSION_ROW_HEIGHT;

const RAIL_WIDTH: i32 = 44;
const COLUMN_WIDTH: i32 = 264;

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
            Self::Open if width < 900 => Self::Rail,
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
    Top,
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
                    SidePlacement::HiddenOverlay
                    | SidePlacement::RailOverlay
                    | SidePlacement::Docked => COLUMN_WIDTH,
                    SidePlacement::Unavailable | SidePlacement::Hidden => 0,
                }
                .min(width - 1);
                let band = Rect {
                    x: inset,
                    y: 0,
                    width: width - inset,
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
                        y: 0,
                        width: column_width,
                        height,
                    }),
                    arrangement,
                }
            }
            Arrangement::Top => {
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
            Arrangement::Top => ChromeMode::Top,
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
            Arrangement::Top | Arrangement::Fullscreen { .. } => SidePlacement::Unavailable,
        }
    }

    pub(crate) fn rest(self) -> ColumnRest {
        match self.arrangement {
            Arrangement::Left { rest, .. } | Arrangement::Fullscreen { rest, .. } => rest,
            Arrangement::Top => ColumnRest::default(),
        }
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
            (ColumnRest::Rail, RailOverlay, Some(264), 44),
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
            let expected_band = Rect {
                x: page_x,
                y: 0,
                width: 1240 - page_x,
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
                    y: 0,
                    width,
                    height: 800,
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
            Arrangement::Top,
        );
        assert_eq!(layout.mode(), ChromeMode::Top);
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
            WindowLayout::new(size, Arrangement::Top).content()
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
            Arrangement::Top,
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
