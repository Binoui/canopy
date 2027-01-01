use super::*;
use crate::app::platform::downloads::Progress;
use gpui::{Animation, AnimationExt, Task, canvas, relative};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(in crate::app) struct Popover {
    pub(in crate::app) open: bool,
    button: Rc<Cell<Option<Bounds<Pixels>>>>,
    expiry: Option<(Instant, Task<()>)>,
}

fn meter(fraction: f32, c: Colors) -> Div {
    div()
        .w_full()
        .h(px(3.))
        .rounded_full()
        .bg(rgb(c.border))
        .child(
            div()
                .h_full()
                .w(relative(fraction))
                .rounded_full()
                .bg(rgb(c.green)),
        )
}

fn details(progress: Progress<'_>, now: Instant, c: Colors) -> Div {
    let fraction = progress.fraction();
    stack()
        .p(px(10.))
        .gap(px(5.))
        .child(
            row()
                .gap(px(8.))
                .child(
                    label(progress.name.to_owned())
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .children(fraction.map(|f| c.muted().child(format!("{}%", (f * 100.) as u32)))),
        )
        .children(fraction.map(|f| meter(f, c)))
        .child(
            row()
                .justify_between()
                .gap(px(6.))
                .flex_wrap()
                .text_size(px(11.))
                .text_color(rgb(c.muted))
                .child(progress.amount())
                .child(progress.status(now)),
        )
}

impl Shell {
    pub(crate) fn close_download_progress(&mut self) {
        self.download_progress.open = false;
        self.download_progress.expiry = None;
    }

    pub(in crate::app) fn toggle_download_progress(&mut self, cx: &mut Context<Self>) {
        if self.download_progress.open {
            self.close_download_progress();
        } else if self.page.downloading() {
            self.download_progress.open = true;
        }
        cx.notify();
    }

    pub(in crate::app) fn download_button(
        &self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (count, fraction, progress) = self.page.transfers()?.summary();
        let text = match (count, width < 440.) {
            (1, true) => None,
            (1, false) => Some(progress),
            (_, true) => Some(count.to_string()),
            (_, false) => Some(format!("{count} · {progress}")),
        };
        let c = colors(cx);
        let anchor = self.download_progress.button.clone();
        let previous = anchor.get();
        let open = self.download_progress.open;
        let place = canvas(
            move |bounds, window, _| {
                anchor.set(Some(bounds));
                if open && previous != Some(bounds) {
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        Some(
            button("active-downloads", cx, Self::toggle_download_progress)
                .relative()
                .flex_shrink_0()
                .h(px(28.))
                .mx(px(3.))
                .px(px(6.))
                .bg(rgb(if open { c.active } else { c.tile }))
                .text_color(rgb(c.ink))
                .child(place.left_0().top_0())
                .child(icon("download", 16., c.green))
                .children(text)
                .children(fraction.map(|f| {
                    div()
                        .absolute()
                        .bottom(px(1.))
                        .left(px(5.))
                        .right(px(5.))
                        .child(meter(f, c))
                }))
                .tooltip(|_, cx| {
                    cx.new(|_| Tip("Download progress    Ctrl+Shift+J".into()))
                        .into()
                }),
        )
    }

    pub(in crate::app) fn download_window(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let anchor = self.download_progress.button.take();
        if !self.download_progress.open {
            return None;
        }
        if anchor.is_none()
            || self.mode.overlay()
            || self.map_in(false)
            || self.menu.is_some()
            || self.panes.menu.is_some()
            || cx.has_active_drag()
        {
            self.close_download_progress();
            return None;
        }
        let anchor = anchor?;
        let view = window.viewport_size();
        let width = px(324.).min(view.width - px(24.));
        let left = (anchor.right() - width)
            .max(self.page_bounds(window).left() + px(8.))
            .min(view.width - width - px(HANG));
        let top = anchor.bottom() + px(if self.panel_at_top() { 66. } else { 14. });
        let c = colors(cx);
        let now = Instant::now();
        let mut next = None;
        let rows = self.page.transfers()?.progress().map(|p| {
            let at = p.expires();
            if at > now && next.is_none_or(|old| at < old) {
                next = Some(at);
            }
            details(p, now, c)
        });
        let list = div()
            .id("transfer-list")
            .overflow_y_scroll()
            .max_h(px(320.).min(view.height - top - px(64.)))
            .children(rows);
        if self.download_progress.expiry.as_ref().map(|(at, _)| *at) != next {
            self.download_progress.expiry = next.map(|at| {
                let task = cx.spawn(async move |this, cx| {
                    async_io::Timer::at(at).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                });
                (at, task)
            });
        }
        let manage = button("manage-downloads", cx, |s, cx| {
            s.close_download_progress();
            s.open_downloads(cx);
        })
        .h(px(30.))
        .px(px(10.))
        .justify_between()
        .child("Manage downloads")
        .child(c.muted().child("Ctrl+J"));
        Some(
            c.panel(12.)
                .absolute()
                .left(left)
                .w(width)
                .p(px(4.))
                .occlude()
                .on_mouse_down_out(cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if !anchor.contains(&e.position) {
                        s.close_download_progress();
                        cx.notify();
                    }
                }))
                .child(list)
                .child(manage)
                .with_animation(
                    "download-progress",
                    Animation::new(Duration::from_millis(150)),
                    move |panel, t| {
                        let eased = 1. - (1. - t).powi(3);
                        panel.top(top - px(8. * (1. - eased))).opacity(eased)
                    },
                )
                .into_any_element(),
        )
    }
}
