pub(crate) const HEADER_HEIGHT: i32 = 42;
pub(crate) const STRIP_HEIGHT: i32 = 52;

const RAIL_WIDTH: i32 = 44;
const COLUMN_WIDTH: i32 = 264;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColumnRest {
    Hidden,
    #[default]
    Rail,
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
pub(crate) enum ColumnPlacement {
    Unavailable,
    Fullscreen,
    Hidden,
    HiddenOverlay,
    Rail,
    RailOverlay,
    Docked,
}

impl ColumnPlacement {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Unavailable | Self::Fullscreen => "unavailable",
            Self::Hidden => "hidden",
            Self::HiddenOverlay => "hiddenOverlay",
            Self::Rail => "rail",
            Self::RailOverlay => "railOverlay",
            Self::Docked => "docked",
        }
    }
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
    content: Rect,
    column: Option<Rect>,
    placement: ColumnPlacement,
    rest: ColumnRest,
}

impl WindowLayout {
    pub(crate) fn new(size: Size, rest: ColumnRest, placement: ColumnPlacement) -> Self {
        use ColumnPlacement::*;
        let width = size.width.max(1);
        let height = size.height.max(1);
        let top = (HEADER_HEIGHT + STRIP_HEIGHT).min(height - 1);
        let inset = match placement {
            Unavailable => 0,
            _ => rest.at_width(width).inset().min(width - 1),
        };
        let column_width = match placement {
            Rail => RAIL_WIDTH,
            HiddenOverlay | RailOverlay | Docked => COLUMN_WIDTH,
            _ => 0,
        }
        .min(width - 1);
        Self {
            window: Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            band: Rect {
                x: 0,
                y: 0,
                width,
                height: if matches!(placement, Fullscreen) {
                    0
                } else {
                    top
                },
            },
            content: Rect {
                x: inset,
                y: top,
                width: width - inset,
                height: height - top,
            },
            column: (column_width > 0).then_some(Rect {
                x: 0,
                y: top,
                width: column_width,
                height: height - top,
            }),
            placement,
            rest,
        }
    }

    pub(crate) fn window(self) -> Rect {
        self.window
    }

    pub(crate) fn band(self) -> Rect {
        self.band
    }

    pub(crate) fn content(self) -> Rect {
        self.content
    }

    pub(crate) fn column(self) -> Option<Rect> {
        self.column
    }

    pub(crate) fn shows_column_button(self) -> bool {
        matches!(
            self.placement,
            ColumnPlacement::Hidden | ColumnPlacement::HiddenOverlay
        )
    }

    pub(crate) fn placement(self) -> ColumnPlacement {
        self.placement
    }

    pub(crate) fn rest(self) -> ColumnRest {
        self.rest
    }

    pub(crate) fn fullscreen(self) -> bool {
        matches!(self.placement, ColumnPlacement::Fullscreen)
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
    fn placement_sets_hit_width_and_page_inset_independently() {
        use ColumnPlacement::*;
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
                rest,
                placement,
            );
            assert_eq!(
                layout.band(),
                Rect {
                    x: 0,
                    y: 0,
                    width: 1240,
                    height: 94
                }
            );
            assert_eq!(
                layout.content(),
                Rect {
                    x: page_x,
                    y: 94,
                    width: 1240 - page_x,
                    height: 706
                }
            );
            assert_eq!(
                layout.column(),
                column_width.map(|width| Rect {
                    x: 0,
                    y: 94,
                    width,
                    height: 706
                })
            );
        }
    }

    #[test]
    fn fullscreen_hides_chrome_and_keeps_hidden_views_at_their_normal_size() {
        let size = Size {
            width: 1240,
            height: 800,
        };
        let layout = WindowLayout::new(size, ColumnRest::Open, ColumnPlacement::Fullscreen);
        assert_eq!(
            layout.window(),
            Rect {
                x: 0,
                y: 0,
                width: 1240,
                height: 800
            }
        );
        assert_eq!(layout.band().height, 0);
        assert_eq!(layout.column(), None);
        assert_eq!(
            layout.content(),
            WindowLayout::new(size, ColumnRest::Open, ColumnPlacement::Docked).content()
        );
    }

    #[test]
    fn even_a_tiny_window_leaves_room_for_the_page() {
        let layout = WindowLayout::new(
            Size {
                width: 12,
                height: 8,
            },
            ColumnRest::Open,
            ColumnPlacement::Rail,
        );
        assert_eq!(
            layout.content(),
            Rect {
                x: 11,
                y: 7,
                width: 1,
                height: 1
            }
        );
    }
}
