use super::*;

#[derive(Clone, Copy)]
pub(super) struct Resize {
    tree: TreeId,
    grab: Pixels,
    original: Split,
}

impl Shell {
    pub(super) fn cancel_hidden_resize(&mut self) {
        if let Some(resize) = self.panes.resize
            && (self.active().is_none_or(|t| t.id != resize.tree)
                || self.pair().is_none_or(|pair| pair.detached)
                || self.map.is_some()
                || self.mode.overlay()
                || !self.pages_visible())
        {
            self.cancel_resize();
        }
    }

    pub(crate) fn cancel_resize(&mut self) -> bool {
        let Some(resize) = self.panes.resize.take() else {
            return false;
        };
        if let Some(pair) = self.panes.pairs.get_mut(&resize.tree) {
            pair.split = resize.original;
        }
        true
    }

    fn move_divider(&mut self, x: Pixels, window: &Window, cx: &mut Context<Self>) {
        let Some(resize) = self.panes.resize else {
            return;
        };
        let bounds = split::pair_bounds(self.page_bounds(window), self.third_visible());
        if self.active().is_some_and(|t| t.id == resize.tree)
            && let Some(pair) = self.panes.pairs.get_mut(&resize.tree)
            && !pair.detached
        {
            let split = resize.original.moved_to(bounds, x - resize.grab);
            if split != pair.split {
                pair.split = split;
                cx.notify();
            }
        }
        cx.stop_propagation();
    }

    pub(super) fn divider(
        &self,
        bounds: Bounds<Pixels>,
        center: Pixels,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let c = chrome::colors(cx);
        let half = split::GAP / 2.;
        let resizing = self.panes.resize.is_some();
        let drag = cx.listener(|s, e: &MouseMoveEvent, window, cx| {
            s.move_divider(e.position.x, window, cx);
        });
        let release =
            |s: &mut Shell, e: &MouseUpEvent, window: &mut Window, cx: &mut Context<Shell>| {
                if s.panes.resize.is_some() {
                    s.move_divider(e.position.x, window, cx);
                    s.panes.resize = None;
                    cx.notify();
                }
            };
        div()
            .id("pane-divider")
            .absolute()
            .top_0()
            .bottom_0()
            .left(center - bounds.left() - half)
            .w(half * 2.)
            .flex()
            .justify_center()
            .occlude()
            .cursor_col_resize()
            .group("divider")
            .child(
                div()
                    .mt(px(BAR))
                    .w(px(2.))
                    .rounded_full()
                    .when(resizing, |line| line.bg(rgb(c.green)))
                    .group_hover("divider", |s| s.bg(rgb(c.green))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if let Some(tree) = s.active().map(|t| t.id)
                        && let Some(pair) = s.panes.pairs.get_mut(&tree)
                    {
                        if e.click_count == 2 {
                            pair.split = Split::default();
                        } else {
                            s.panes.resize = Some(Resize {
                                tree,
                                grab: e.position.x - center,
                                original: pair.split,
                            });
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
            .on_drop(cx.listener(Self::drop_page))
            .child(gpui::canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    if resizing {
                        window.set_window_cursor_style(gpui::CursorStyle::ResizeColumn);
                    }
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                        if phase.capture() && e.dragging() {
                            drag(e, window, cx);
                        }
                    });
                },
            ))
    }
}
