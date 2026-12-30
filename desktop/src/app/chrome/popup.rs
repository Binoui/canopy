use super::*;
use canopy::address::{WebOrigin, web_url};

const RADIUS: f32 = 14.;
/// The frame around the page, like a floating page has.
const EDGE: f32 = 6.;

pub(crate) struct Popup {
    pub(in crate::app) document: u32,
    pub(in crate::app) hand: bool,
    pub(super) url: Option<Url>,
    width: f32,
    height: f32,
}

impl Shell {
    pub(crate) fn popup_changed(
        &mut self,
        document: u32,
        url: &str,
        width: u32,
        height: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_permission();
        self.reset_logins();
        self.menu = None;
        self.cancel_web_drag();
        if let Some(old) = &self.popup {
            self.panes.viewports.remove(&old.document);
        }
        if document == 0 {
            self.popup = None;
            if let Some(frame) = self.popup_frame.take() {
                let _ = window.drop_image(frame.image);
            }
            return;
        }
        if self.loading.is_some() || self.mode.overlay() || self.document.is_none() {
            self.page.send(format!("popup {document} close"));
            return;
        }
        self.exit_fullscreen(true, cx);
        self.mode = Mode::Read;
        self.popup = Some(Popup {
            document,
            hand: false,
            url: web_url(url).ok(),
            width: width as f32,
            height: height as f32,
        });
    }

    pub(crate) fn popup_input(&mut self, input: &str) {
        if let Some(p) = &self.popup
            && (input == "close" || !self.dialogs.contains_key(&p.document))
        {
            self.page.send(format!("popup {} {input}", p.document));
        }
    }

    pub(crate) fn popup_view(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.popup.as_ref()?;
        let size = window.viewport_size();
        let c = colors(cx);
        let width = f32::from(size.width);
        let height = f32::from(size.height);
        let w = p.width.min((width - 32.).max(1.));
        let h = p.height.min((height - BAR - 32.).max(1.));
        let left = (width - w) * 0.5;
        let top = (height - h - BAR - EDGE) * 0.5;
        self.panes.offset = (left, top + BAR);
        let target = (w as u32, h as u32);
        if let Some(command) = self.panes.viewport(
            p.document,
            target,
            window.scale_factor(),
            window.refresh_interval(cx),
            None,
        ) {
            self.page.send(command);
        }
        let (sx, sy) = (target.0 as f32 / w, target.1 as f32 / h);
        let local = move |point: Point<Pixels>| {
            (
                (f32::from(point.x) - left) * sx,
                (f32::from(point.y) - top - BAR) * sy,
            )
        };
        let origin = p
            .url
            .as_ref()
            .and_then(WebOrigin::of)
            .map_or_else(|| "Blank window".to_owned(), |o| o.as_str().to_owned());
        let title = row()
            .w_full()
            .h(px(BAR))
            .pl(px(12.))
            .pr(px(4.))
            .gap(px(8.))
            .child(
                label(origin)
                    .flex_1()
                    .text_size(px(13.))
                    .font_weight(FontWeight(550.)),
            )
            .when(self.is_private(), |bar| bar.child(Self::private_badge()))
            .children(self.login_button(true, cx))
            .child(tool("close-popup", "close", "Close window", cx, |s, _| {
                s.popup_input("close")
            }));
        let frame = self
            .popup_frame
            .as_ref()
            .filter(|f| f.document == Some(p.document));
        let content = div()
            .relative()
            .overflow_hidden()
            .w(px(w))
            .h(px(h))
            .when(frame.is_some() && p.hand, |view| view.cursor_pointer())
            .rounded(px(RADIUS - EDGE))
            .bg(rgb(c.bg))
            .children(frame.map(|f| page_image(f, ObjectFit::Fill, RADIUS - EDGE)))
            .children(self.widget_view(p.document, target))
            .children(self.page_dialog(p.document, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, window, cx| {
                    s.login_panel = None;
                    if let Some(popup) = &s.popup {
                        s.activate_print(popup.document, window);
                    }
                    let (x, y) = local(e.position);
                    s.popup_input(&format!("down {x} {y} {}", e.click_count));
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, _| {
                let (x, y) = local(e.position);
                s.popup_input(&format!("move {x} {y}"));
            }))
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, _| {
                let (x, y) = local(e.position);
                let delta = f32::from(e.delta.pixel_delta(px(40.)).y);
                s.popup_input(&format!("scroll {x} {y} {delta}"));
            }));
        Some(
            div()
                .absolute()
                .inset_0()
                .bg(c.veil())
                .occlude()
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseUpEvent, _, _| {
                        let (x, y) = local(e.position);
                        s.popup_input(&format!("up {x} {y} {}", e.click_count));
                    }),
                )
                .child(
                    c.panel(RADIUS)
                        .flex()
                        .flex_col()
                        .items_center()
                        .absolute()
                        .left(px(left - EDGE - 1.))
                        .top(px(top - 1.))
                        .w(px(w + 2. * EDGE + 2.))
                        .h(px(BAR + h + EDGE + 2.))
                        .bg(rgb(c.chrome))
                        .child(title)
                        .child(content),
                ),
        )
    }
}
