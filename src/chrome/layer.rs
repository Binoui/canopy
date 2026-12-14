use serde_json::Value;

use crate::window_layout::Rect;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum EscapeSurface {
    PageDrag,
    FormReturn,
    Shortcuts,
    Passwords,
    Reader,
    Palette,
    Popover,
    Overlay,
    PermissionPrompt,
    TabPreview,
    Sidebar,
    Start,
}

impl EscapeSurface {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::PageDrag => "pageDrag",
            Self::FormReturn => "formReturn",
            Self::Shortcuts => "shortcuts",
            Self::Passwords => "passwords",
            Self::Reader => "reader",
            Self::Palette => "palette",
            Self::Popover => "popover",
            Self::Overlay => "overlay",
            Self::PermissionPrompt => "permissionPrompt",
            Self::Sidebar => "sidebar",
            Self::TabPreview => "tabPreview",
            Self::Start => "start",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        [
            Self::PageDrag,
            Self::FormReturn,
            Self::Shortcuts,
            Self::Passwords,
            Self::Reader,
            Self::Palette,
            Self::Popover,
            Self::Overlay,
            Self::PermissionPrompt,
            Self::TabPreview,
            Self::Sidebar,
            Self::Start,
        ]
        .into_iter()
        .find(|surface| surface.name() == name)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum FocusScope {
    Column,
    #[default]
    Other,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Coverage {
    Window,
    Floating { input: Vec<Rect>, paint_bottom: i32 },
}

impl Default for Coverage {
    fn default() -> Self {
        Self::Floating {
            input: Vec::new(),
            paint_bottom: 0,
        }
    }
}

#[derive(Debug, Default, Eq, PartialEq)]
pub(super) struct LayerReport {
    pub(super) layout_id: u64,
    pub(super) coverage: Coverage,
    pub(super) escape: Option<EscapeSurface>,
    pub(super) focus: FocusScope,
    pub(super) preview_geometry: Option<u64>,
}

impl LayerReport {
    pub(super) fn parse(raw: &Value, window: Rect) -> Option<Self> {
        let layout_id = raw["layoutId"].as_str()?.parse().ok()?;
        let input = &raw["input"];
        let coverage = match input["kind"].as_str()? {
            "window" => Coverage::Window,
            "floating" => {
                let mut rects = Vec::new();
                for rect in input["rects"].as_array()? {
                    if let Some(rect) = clip_rect(rect.as_array()?.as_slice(), window)? {
                        rects.push(rect);
                    }
                }
                let paint_bottom = input["paintBottom"]
                    .as_f64()?
                    .ceil()
                    .clamp(0., f64::from(window.height)) as i32;
                Coverage::Floating {
                    input: rects,
                    paint_bottom,
                }
            }
            _ => return None,
        };
        let escape = match &raw["escape"] {
            Value::Null => None,
            name => Some(EscapeSurface::parse(name.as_str()?)?),
        };
        let focus = match raw["focus"].as_str()? {
            "column" => FocusScope::Column,
            "other" => FocusScope::Other,
            _ => return None,
        };
        let preview_geometry = match &raw["previewGeometry"] {
            Value::Null => None,
            serial => Some(serial.as_str()?.parse().ok()?),
        };
        Some(Self {
            layout_id,
            coverage,
            escape,
            focus,
            preview_geometry,
        })
    }
}

fn clip_rect(raw: &[Value], window: Rect) -> Option<Option<Rect>> {
    let [x, y, width, height] = raw else {
        return None;
    };
    let (x, y, width, height) = (x.as_f64()?, y.as_f64()?, width.as_f64()?, height.as_f64()?);
    if width < 0. || height < 0. {
        return None;
    }
    if width == 0. || height == 0. {
        return Some(None);
    }
    let max_x = f64::from(window.width);
    let max_y = f64::from(window.height);
    let left = x.floor().clamp(0., max_x) as i32;
    let top = y.floor().clamp(0., max_y) as i32;
    let right = (x + width).ceil().clamp(0., max_x) as i32;
    let bottom = (y + height).ceil().clamp(0., max_y) as i32;
    Some((right > left && bottom > top).then_some(Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const WINDOW: Rect = Rect {
        x: 0,
        y: 0,
        width: 300,
        height: 200,
    };

    #[test]
    fn floating_input_rounds_outwards_and_clips_to_the_window() {
        let report = LayerReport::parse(
            &json!({
                "layoutId": "12",
                "input": {"kind": "floating", "rects": [
                    [1.75, 2.25, 3.5, 10.], [298.2, -1., 10., 5.4],
                    [-10, -10, 2, 2], [1.5, 1.5, 0, 9]
                ], "paintBottom": 400.5},
                "escape": "popover",
                "focus": "column"
            }),
            WINDOW,
        )
        .unwrap();
        assert_eq!(report.layout_id, 12);
        assert_eq!(
            report.coverage,
            Coverage::Floating {
                input: vec![
                    Rect {
                        x: 1,
                        y: 2,
                        width: 5,
                        height: 11
                    },
                    Rect {
                        x: 298,
                        y: 0,
                        width: 2,
                        height: 5
                    },
                ],
                paint_bottom: 200
            }
        );
        assert_eq!(report.escape, Some(EscapeSurface::Popover));
        assert_eq!(report.focus, FocusScope::Column);
    }

    #[test]
    fn whole_window_needs_no_rects_and_unknown_input_is_rejected() {
        let mut raw = json!({ "layoutId": "3", "input": {"kind": "window"}, "escape": null, "focus": "other" });
        assert_eq!(
            LayerReport::parse(&raw, WINDOW).unwrap().coverage,
            Coverage::Window
        );
        raw["focus"] = json!("unknown");
        assert!(LayerReport::parse(&raw, WINDOW).is_none());
        raw["focus"] = json!("other");
        raw["input"] = json!({"kind": "floating", "rects": [[25, 25, -1, 10]], "paintBottom": 90});
        assert!(LayerReport::parse(&raw, WINDOW).is_none());
        raw["input"]["rects"] = json!([[0, null, 20, 10]]);
        assert!(LayerReport::parse(&raw, WINDOW).is_none());
    }
}
