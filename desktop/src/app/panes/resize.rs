use super::*;

#[derive(Clone, Copy)]
pub(super) enum Resize {
    Sidebar {
        grab: Pixels,
        original: SidebarWidth,
    },
    Split {
        tree: TreeId,
        grab: Pixels,
        original: Split,
    },
}

fn handle(id: &'static str, resizing: bool, cx: &App) -> gpui::Stateful<Div> {
    let c = chrome::colors(cx);
    div()
        .id(id)
        .absolute()
        .top_0()
        .bottom_0()
        .flex()
        .justify_center()
        .occlude()
        .cursor_col_resize()
        .group(id)
        .child(
            div()
                .mt(px(BAR))
                .w(px(2.))
                .rounded_full()
                .when(resizing, |line| line.bg(rgb(c.green)))
                .group_hover(id, |s| s.bg(rgb(c.green))),
        )
}

impl Shell {
    pub(super) fn cancel_hidden_resize(&mut self) {
        let hidden = match self.panes.resize {
            Some(Resize::Sidebar { .. }) => self.collapsed,
            Some(Resize::Split { tree, .. }) => {
                self.active().is_none_or(|t| t.id != tree)
                    || self.pair().is_none_or(|pair| pair.detached)
                    || self.map.is_some()
                    || self.mode.overlay()
                    || !self.pages_visible()
            }
            None => false,
        };
        if hidden {
            self.cancel_resize();
        }
    }

    pub(crate) fn cancel_resize(&mut self) -> bool {
        match self.panes.resize.take() {
            Some(Resize::Sidebar { original, .. }) => self.sidebar_width = original,
            Some(Resize::Split { tree, original, .. }) => {
                if let Some(pair) = self.panes.pairs.get_mut(&tree) {
                    pair.split = original;
                }
            }
            None => return false,
        }
        true
    }

    fn save_sidebar_width(&mut self, original: SidebarWidth) {
        if self.sidebar_width != original
            && let Some(dir) = &self.dir
            && let Err(error) = self.sidebar_width.save(dir)
        {
            self.notice(format!("Could not save sidebar width. {error}"));
        }
    }

    fn move_divider(&mut self, x: Pixels, window: &Window, cx: &mut Context<Self>) {
        match self.panes.resize {
            Some(Resize::Sidebar { grab, original }) => {
                let width = original.moved_to(window.viewport_size().width, x - grab);
                if self.sidebar_width != width {
                    self.sidebar_width = width;
                    cx.notify();
                }
            }
            Some(Resize::Split {
                tree,
                grab,
                original,
            }) => {
                let bounds = split::pair_bounds(self.page_bounds(window), self.third_visible());
                if self.active().is_some_and(|t| t.id == tree)
                    && let Some(pair) = self.panes.pairs.get_mut(&tree)
                    && !pair.detached
                {
                    let split = original.moved_to(bounds, x - grab);
                    if split != pair.split {
                        pair.split = split;
                        cx.notify();
                    }
                }
            }
            None => return,
        }
        cx.stop_propagation();
    }

    pub(in crate::app) fn resize_events(&self, cx: &Context<Self>) -> impl IntoElement {
        let resizing = self.panes.resize.is_some();
        let drag = cx.listener(|s, e: &MouseMoveEvent, window, cx| {
            s.move_divider(e.position.x, window, cx);
        });
        let release = cx.listener(|s, e: &MouseUpEvent, window, cx| {
            if s.panes.resize.is_some() {
                s.move_divider(e.position.x, window, cx);
                if let Some(Resize::Sidebar { original, .. }) = s.panes.resize.take() {
                    s.save_sidebar_width(original);
                }
                cx.notify();
            }
        });
        gpui::canvas(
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
                window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                    if phase.capture() && e.button == MouseButton::Left {
                        release(e, window, cx);
                    }
                });
            },
        )
        .absolute()
    }

    pub(in crate::app) fn sidebar_divider(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let resizing = matches!(self.panes.resize, Some(Resize::Sidebar { .. }));
        handle("sidebar-divider", resizing, cx)
            .right(px(-1.))
            .w(px(8.))
            .pb(px(GUTTER))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, _, cx| {
                    let original = s.sidebar_width;
                    if e.click_count == 2 {
                        s.sidebar_width.reset();
                        s.save_sidebar_width(original);
                    } else {
                        s.panes.resize = Some(Resize::Sidebar {
                            grab: e.position.x - s.main_page_bounds.left(),
                            original,
                        });
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    pub(super) fn divider(
        &self,
        bounds: Bounds<Pixels>,
        center: Pixels,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let resizing = matches!(self.panes.resize, Some(Resize::Split { .. }));
        handle("pane-divider", resizing, cx)
            .left(center - bounds.left() - split::GAP / 2.)
            .w(split::GAP)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if let Some(tree) = s.active().map(|t| t.id)
                        && let Some(pair) = s.panes.pairs.get_mut(&tree)
                    {
                        if e.click_count == 2 {
                            pair.split = Split::default();
                        } else {
                            s.panes.resize = Some(Resize::Split {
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
            .on_drop(cx.listener(Self::drop_page))
    }
}
