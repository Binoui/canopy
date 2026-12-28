use super::*;
use gpui::{CursorStyle, ResizeEdge, ResizeEdge::*, Size, point, size};

const MIN_WIDTH: Pixels = px(320.);
const MIN_HEIGHT: Pixels = px(200.);
const EDGE: Pixels = px(6.);
const BUTTON: Pixels = px(28.);
const GAP: Pixels = px(4.);
const RADIUS: f32 = 14.;
/// What is left of the panel's corner at the page, one edge further in.
const PAGE_RADIUS: f32 = 8.;

#[derive(Default)]
pub(crate) struct FloatBox {
    pub(crate) collapsed: bool,
    preferred: Option<Bounds<Pixels>>,
    drag: Option<Drag>,
}

#[derive(Clone, Copy)]
struct Drag {
    gesture: Gesture,
    start: Bounds<Pixels>,
    grab: Point<Pixels>,
}

#[derive(Clone, Copy)]
enum Gesture {
    Title(u32),
    Move,
    Resize(ResizeEdge),
}

impl Gesture {
    fn cursor(self) -> CursorStyle {
        match self {
            Self::Title(_) | Self::Move => CursorStyle::ClosedHand,
            Self::Resize(Top | Bottom) => CursorStyle::ResizeUpDown,
            Self::Resize(Left | Right) => CursorStyle::ResizeLeftRight,
            Self::Resize(TopLeft | BottomRight) => CursorStyle::ResizeUpLeftDownRight,
            Self::Resize(TopRight | BottomLeft) => CursorStyle::ResizeUpRightDownLeft,
        }
    }
}

fn fit(mut rect: Bounds<Pixels>, area: Size<Pixels>, collapsed: bool) -> Bounds<Pixels> {
    rect.size = rect.size.min(&area);
    if collapsed {
        rect.size.height = (BUTTON + EDGE * 2.).min(area.height);
    }
    let limit = point(area.width - rect.size.width, area.height - rect.size.height);
    rect.origin = rect.origin.clamp(&Point::default(), &limit);
    rect
}

fn web_bounds(rect: Bounds<Pixels>, page_origin: Point<Pixels>) -> Bounds<Pixels> {
    let mut content = rect.inset(EDGE);
    content.origin += page_origin + point(px(0.), BUTTON + GAP);
    content.size.height -= BUTTON + GAP;
    content
}

impl FloatBox {
    fn layout(&mut self, area: Size<Pixels>) -> Bounds<Pixels> {
        let rect = self.preferred.get_or_insert_with(|| {
            let width = (area.width * 0.45).round().clamp(MIN_WIDTH, px(520.));
            let height = (area.height * 0.6).round().clamp(MIN_HEIGHT, px(520.));
            Bounds::new(
                point(area.width - width - px(16.), px(16.)),
                size(width, height),
            )
        });
        fit(*rect, area, self.collapsed)
    }

    fn begin(&mut self, gesture: Gesture, grab: Point<Pixels>) {
        self.drag = self.preferred.map(|start| Drag {
            gesture,
            start,
            grab,
        });
    }

    pub(crate) fn cancel(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        self.preferred = Some(drag.start);
        true
    }

    fn drag_to(&mut self, position: Point<Pixels>, area: Size<Pixels>) -> bool {
        let Some(drag) = &mut self.drag else {
            return false;
        };
        let delta = position - drag.grab;
        if matches!(drag.gesture, Gesture::Title(_)) && delta.magnitude() > 2. {
            drag.gesture = Gesture::Move;
        }
        let delta = delta.map(|p| p.round());
        let collapsed = self.collapsed && matches!(drag.gesture, Gesture::Move);
        let rect = fit(drag.start, area, collapsed);
        let mut next = match drag.gesture {
            Gesture::Title(_) => return true,
            Gesture::Move => fit(Bounds::new(rect.origin + delta, rect.size), area, collapsed),
            Gesture::Resize(edge) => {
                let mut a = rect.origin;
                let mut b = rect.bottom_right();
                let width = MIN_WIDTH.min(area.width);
                let height = MIN_HEIGHT.min(area.height);
                if matches!(edge, Left | TopLeft | BottomLeft) {
                    a.x = (a.x + delta.x).clamp(px(0.), b.x - width);
                }
                if matches!(edge, Right | TopRight | BottomRight) {
                    b.x = (b.x + delta.x).clamp(a.x + width, area.width);
                }
                if matches!(edge, Top | TopLeft | TopRight) {
                    a.y = (a.y + delta.y).clamp(px(0.), b.y - height);
                }
                if matches!(edge, Bottom | BottomLeft | BottomRight) {
                    b.y = (b.y + delta.y).clamp(a.y + height, area.height);
                }
                Bounds::from_corners(a, b)
            }
        };
        if next.size.width == rect.size.width {
            next.size.width = drag.start.size.width;
            if next.left() == rect.left() {
                next.origin.x = drag.start.origin.x;
            }
        }
        if next.size.height == rect.size.height {
            next.size.height = drag.start.size.height;
            if next.top() == rect.top() {
                next.origin.y = drag.start.origin.y;
            }
        }
        self.preferred = Some(next);
        true
    }
}

impl Shell {
    pub(crate) fn floating_view(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &Window,
        title: String,
        dock_label: String,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = chrome::colors(cx);
        let doc = self.reference_doc();
        let float = &mut self.panes.float_box;
        let rect = float.layout(bounds.size);
        let collapsed = float.collapsed;
        let cursor = float.drag.map(|drag| drag.gesture.cursor());
        let content = web_bounds(rect, bounds.origin);
        let view = (!collapsed && !content.is_empty()).then(|| match doc {
            Some(doc) => self
                .web_view(doc, content, PAGE_RADIUS, window, cx)
                .capture_any_mouse_down(cx.listener(|s, _, _, cx| s.focus_float(cx))),
            None if let Some(visit) = self.reference_visit().filter(|v| self.is_native(*v)) => {
                self.native_pane(visit, cx)
            }
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child("Opening page…"),
        });
        let begin = |gesture| {
            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                s.panes.float_box.begin(gesture, e.position);
                s.focus_float(cx);
                cx.stop_propagation();
                cx.notify();
            })
        };
        let button = |id: &'static str, tip: &'static str| {
            div()
                .id(id)
                .h(BUTTON)
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .rounded(px(6.))
                .hover(|s| s.bg(rgb(c.hover)))
                .tooltip(move |_, cx| cx.new(|_| chrome::Tip(tip.into())).into())
        };
        let (icon, tip) = if collapsed {
            ("expand", "Restore page")
        } else {
            ("chevron", "Collapse page")
        };
        let bar = div()
            .flex()
            .items_center()
            .gap(GAP)
            .w_full()
            .h(BUTTON)
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(GAP)
                    .cursor_grab()
                    .child(
                        if let (Some(visit), Some(doc)) = (self.reference_visit(), doc) {
                            let width = f32::from(rect.size.width);
                            self.pane_identity(visit, Some(doc), width, focused, cx)
                                .on_mouse_down(MouseButton::Left, begin(Gesture::Title(doc)))
                                .into_any_element()
                        } else {
                            div().min_w_0().truncate().child(title).into_any_element()
                        },
                    )
                    .on_mouse_down(MouseButton::Left, begin(Gesture::Move)),
            )
            .when_some(doc.filter(|_| !collapsed), |bar, doc| {
                let frame = Bounds::new(rect.origin + bounds.origin, rect.size);
                let page = self.reference_visit().and_then(|id| self.forest.visit(id));
                let menu = vec![PaneAction::Address(doc), PaneAction::Reload(doc)];
                bar.children(self.history_buttons(Some(doc), page, cx))
                    .child(self.pane_options(self.reference_visit().unwrap(), doc, frame, menu, cx))
            })
            .child(
                button("float-collapse", tip)
                    .w(BUTTON)
                    .child(chrome::icon(icon, 16., c.muted))
                    .on_click(cx.listener(|s, _, _, cx| s.collapse_float(cx))),
            )
            .when(self.reference_visit().is_some(), |bar| {
                bar.child(
                    button("float-dock", "Dock this page")
                        .px(px(8.))
                        .max_w(gpui::relative(0.5))
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child(div().min_w_0().truncate().child(dock_label))
                        .on_click(cx.listener(|s, _, _, cx| s.dock_float(cx))),
                )
            })
            .child(
                button("float-close", "Close floating page")
                    .w(BUTTON)
                    .child(chrome::icon("close", 16., c.muted))
                    .on_click(cx.listener(|s, _, _, cx| s.close_float(cx))),
            );
        let mut panel = div()
            .absolute()
            .left(rect.left())
            .top(rect.top())
            .w(rect.size.width)
            .h(rect.size.height)
            .occlude()
            .shadow(if collapsed { c.near() } else { c.float() })
            .rounded(px(RADIUS))
            .overflow_hidden()
            .bg(rgb(c.chrome))
            .text_color(rgb(if focused { c.text } else { c.muted }))
            .text_size(px(13.))
            .flex()
            .flex_col()
            .gap(GAP)
            .p(EDGE)
            .child(bar)
            .children(view);
        if !collapsed {
            let horizontal = || div().left_0().right_0().h(EDGE);
            let vertical = || div().top_0().bottom_0().w(EDGE);
            let corner = || div().size(EDGE * 2.);
            for (edge, handle) in [
                (Top, horizontal().top_0()),
                (Bottom, horizontal().bottom_0()),
                (Left, vertical().left_0()),
                (Right, vertical().right_0()),
                (TopLeft, corner().top_0().left_0()),
                (TopRight, corner().top_0().right_0()),
                (BottomLeft, corner().bottom_0().left_0()),
                (BottomRight, corner().bottom_0().right_0()),
            ] {
                let gesture = Gesture::Resize(edge);
                panel = panel.child(
                    handle
                        .absolute()
                        .occlude()
                        .cursor(gesture.cursor())
                        .on_mouse_down(MouseButton::Left, begin(gesture)),
                );
            }
        }
        let drag = cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
            if s.panes.float_box.drag_to(e.position, bounds.size) {
                cx.stop_propagation();
                cx.notify();
            }
        });
        let release = cx.listener(move |s, e: &MouseUpEvent, _, cx| {
            if s.panes.float_box.drag_to(e.position, bounds.size) {
                let float = &mut s.panes.float_box;
                if let Some(Gesture::Title(doc)) = float.drag.take().map(|d| d.gesture) {
                    float.collapsed = false;
                    PaneAction::Address(doc).run(s, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
        });
        let edge = || div().absolute().inset_0().rounded(px(RADIUS));
        panel
            .child(edge().border_1().border_color(rgb(c.border)))
            .when(focused, |panel| {
                panel.child(edge().border_t_2().border_color(rgb(c.green)))
            })
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        if let Some(cursor) = cursor {
                            window.set_window_cursor_style(cursor);
                        }
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                            if phase.capture() && e.dragging() {
                                drag(e, window, cx);
                            }
                        });
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                            if phase.capture() && e.button == MouseButton::Left {
                                release(e, window, cx);
                            }
                        });
                    },
                )
                .absolute(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn web_input_uses_the_global_content_origin_below_the_title() {
        let page = rect(264., 42., 1000., 800.);
        let frame = FloatBox::default().layout(page.size);
        assert_eq!(web_bounds(frame, page.origin), rect(804., 96., 438., 436.));
    }

    #[test]
    fn shrinking_the_page_does_not_forget_the_preferred_rectangle() {
        let area = size(px(1000.), px(800.));
        let mut float = FloatBox::default();
        assert_eq!(float.layout(area), rect(534., 16., 450., 480.));
        assert_eq!(
            float.layout(size(px(180.), px(90.))),
            rect(0., 0., 180., 90.)
        );
        assert_eq!(float.layout(area), rect(534., 16., 450., 480.));
    }

    #[test]
    fn moving_uses_the_original_grab_and_escape_restores_the_start() {
        let area = size(px(1000.), px(800.));
        let mut float = FloatBox::default();
        let start = float.layout(area);
        float.begin(Gesture::Move, point(px(800.), px(75.)));
        float.drag_to(point(px(0.), px(1000.)), area);
        assert_eq!(float.layout(area), rect(0., 320., 450., 480.));
        float.drag_to(point(px(700.), px(125.)), area);
        assert_eq!(float.layout(area), rect(434., 66., 450., 480.));
        assert!(float.cancel());
        assert_eq!(float.layout(area), start);
        assert!(!float.cancel());
    }

    #[test]
    fn each_handle_moves_only_its_edges() {
        let area = size(px(1000.), px(800.));
        let mut float = FloatBox::default();
        let start = float.layout(area);
        for (edge, expected) in [
            (Left, rect(544., 16., 440., 480.)),
            (Right, rect(534., 16., 460., 480.)),
            (Top, rect(534., 36., 450., 460.)),
            (Bottom, rect(534., 16., 450., 500.)),
            (TopLeft, rect(544., 36., 440., 460.)),
            (TopRight, rect(534., 36., 460., 460.)),
            (BottomLeft, rect(544., 16., 440., 500.)),
            (BottomRight, rect(534., 16., 460., 500.)),
        ] {
            float.begin(Gesture::Resize(edge), start.origin);
            float.drag_to(start.origin + point(px(10.), px(20.)), area);
            assert_eq!(float.layout(area), expected, "{edge:?}");
            assert!(float.cancel());
            assert_eq!(float.layout(area), start);
        }
    }

    #[test]
    fn resizing_stops_at_the_minimum_and_page_edges() {
        let area = size(px(1000.), px(800.));
        let mut float = FloatBox::default();
        let start = float.layout(area);
        float.begin(Gesture::Resize(TopLeft), start.origin);
        float.drag_to(point(px(2000.), px(1000.)), area);
        assert_eq!(float.layout(area), rect(664., 296., 320., 200.));
        float.drag_to(point(px(-100.), px(-100.)), area);
        assert_eq!(float.layout(area), rect(0., 0., 984., 496.));
        let tiny = size(px(90.), px(160.));
        float.drag_to(point(px(400.), px(400.)), tiny);
        assert_eq!(float.layout(tiny), rect(0., 0., 90., 160.));
        assert_eq!(float.layout(area), start);
        float.begin(Gesture::Resize(BottomRight), start.bottom_right());
        float.drag_to(point(px(1100.), px(1000.)), area);
        assert_eq!(float.layout(area), rect(534., 16., 466., 784.));
    }

    #[test]
    fn a_collapsed_bar_can_move_to_the_bottom_and_restore_its_height() {
        let area = size(px(1000.), px(800.));
        let mut float = FloatBox {
            collapsed: true,
            ..Default::default()
        };
        let start = float.layout(area);
        float.begin(Gesture::Move, start.origin);
        float.drag_to(point(px(100.), px(800.)), area);
        assert_eq!(float.layout(area), rect(100., 760., 450., 40.));
        float.collapsed = false;
        assert_eq!(float.layout(area), rect(100., 320., 450., 480.));
    }
}
