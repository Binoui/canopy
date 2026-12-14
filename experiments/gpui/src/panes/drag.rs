use super::*;
use gpui::{Entity, Stateful, WindowId, anchored, point, size};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct PageDrag {
    visit: VisitId,
    current: VisitId,
    pair: Option<Pair>,
}

struct Preview {
    shell: Entity<Shell>,
    window: WindowId,
    drag: PageDrag,
}

impl Shell {
    pub(crate) fn draggable_page(
        &self,
        source: Stateful<Div>,
        visit: VisitId,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(drag) = self.page_drag(visit) else {
            return source;
        };
        let shell = cx.entity();
        source
            .cursor_grab()
            .on_drag(drag, move |drag, _, window, cx| {
                window.defer(cx, |window, cx| {
                    cx.set_active_drag_cursor_style(gpui::CursorStyle::ClosedHand, window);
                });
                let preview = cx.new(|_| Preview {
                    shell: shell.clone(),
                    window: window.window_handle().window_id(),
                    drag: *drag,
                });
                if shell.read(cx).is_detached(window) {
                    shell.update(cx, |s, cx| {
                        s.panes.returning = Some(*drag);
                        cx.observe_release(&preview, |s, _, cx| {
                            s.panes.returning = None;
                            cx.notify();
                        })
                        .detach();
                        cx.notify();
                    });
                }
                preview
            })
    }

    pub(super) fn release_popout(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.panes.returning else {
            return;
        };
        if !cx.has_active_drag() || self.page_bounds(window).contains(&event.position) {
            return;
        }
        let main = self.main_window;
        if cx.compositor_name() == "Wayland" {
            // Wayland sends the destination's pointer enter just after releasing the grab.
            cx.spawn(async move |this, cx| {
                let _ = main.update(cx, |_, main, cx| {
                    if main.is_window_hovered() {
                        let _ = this.update(cx, |s, cx| {
                            if let Some(side) = s.drop_area(main).side(main.mouse_position()) {
                                s.dock_at(drag, side, cx);
                            }
                        });
                    }
                });
            })
            .detach();
        } else if let Ok(Some(side)) = main.update(cx, |_, main, _| {
            let at = x11_destination(window, main, event.position)?;
            self.drop_area(main).side(at)
        }) {
            self.dock_at(drag, side, cx);
        }
    }

    fn dock_at(&mut self, drag: PageDrag, side: Placement, cx: &mut Context<Self>) {
        if let Some(pair) = self.page_drag(drag.visit).and_then(|d| d.pair)
            && pair.detached
            && pair.slots[1] == Some(drag.visit)
            && Some(pair) == drag.pair
        {
            self.place(drag.visit, side, cx);
            self.focus_side(usize::from(side == Placement::Right), cx);
        }
    }

    fn page_drag(&self, visit: VisitId) -> Option<PageDrag> {
        if !self.panes.enabled
            || !self.pages_visible()
            || self.mode.overlay()
            || self.map.is_some()
            || self.popup.is_some()
            || self.form_question().is_some()
            || self.panes.menu.is_some()
        {
            return None;
        }
        let current = self.forest.current()?;
        Some(PageDrag {
            visit,
            current,
            pair: self.pair(),
        })
    }

    pub(super) fn drop_page(
        &mut self,
        drag: &PageDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page_drag(drag.visit) == Some(*drag)
            && let Some(target) = self
                .drop_area(window)
                .target(window.mouse_position(), self.is_detached(window))
        {
            self.place(drag.visit, target, cx);
        }
    }

    fn drop_area(&self, window: &Window) -> DropArea {
        let pair = self.pair();
        let area = content_bounds(self.page_bounds(window), pair.is_some());
        DropArea::new(area, pair.map(|p| p.split).unwrap_or_default())
    }
}

fn x11_destination(source: &Window, main: &Window, at: Point<Pixels>) -> Option<Point<Pixels>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};

    let xid = |win: &Window| match HasWindowHandle::window_handle(win).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    };
    let from = xid(source)?;
    let to = xid(main)?;
    let (conn, screen) = x11rb::connect(None).ok()?;
    let mut target = conn.setup().roots[screen].root;
    let device = |x: Pixels| (f32::from(x) * source.scale_factor()).round() as i16;
    // Follow the topmost child through window manager frames. A covered window is not a target.
    while target != 0 {
        let reply = conn
            .translate_coordinates(from, target, device(at.x), device(at.y))
            .ok()?
            .reply()
            .ok()?;
        if target == to {
            let logical = |x: i16| px(f32::from(x) / main.scale_factor());
            return Some(point(logical(reply.dst_x), logical(reply.dst_y)));
        }
        target = reply.child;
    }
    None
}

struct DropArea {
    area: Bounds<Pixels>,
    layout: Layout,
    pop_out: Bounds<Pixels>,
}

impl DropArea {
    fn new(area: Bounds<Pixels>, split: Split) -> Self {
        let width = px(110.).min(area.size.width);
        let pop_out = Bounds::new(
            point(area.center().x - width / 2., area.top() + px(14.)),
            size(width, px(36.)),
        );
        Self {
            area,
            layout: split.layout(area),
            pop_out,
        }
    }

    fn target(&self, pointer: Point<Pixels>, detached: bool) -> Option<Placement> {
        if !detached && self.area.contains(&pointer) && self.pop_out.contains(&pointer) {
            Some(Placement::Window)
        } else {
            self.side(pointer)
        }
    }

    fn side(&self, pointer: Point<Pixels>) -> Option<Placement> {
        if !self.area.contains(&pointer) {
            None
        } else if pointer.x < self.layout.center {
            Some(Placement::Left)
        } else {
            Some(Placement::Right)
        }
    }

    fn preview(&self, target: Placement) -> Bounds<Pixels> {
        let pane = match target {
            Placement::Left => self.layout.panes[0],
            Placement::Right => self.layout.panes[1],
            Placement::Window => {
                let size = self.area.size;
                return self.area.inset(size.height.min(size.width) * 0.1);
            }
        };
        pane.inset(px(8.).min(pane.size.width.min(pane.size.height) / 4.))
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = self.shell.read(cx);
        if shell.page_drag(self.drag.visit) != Some(self.drag) {
            return div();
        }
        let Some(page) = shell.forest.visit(self.drag.visit) else {
            return div();
        };
        let c = chrome::colors(cx);
        let pointer = window.mouse_position();
        let area = shell.drop_area(window);
        let outline = |target| {
            let pane = area.preview(target);
            div()
                .w(pane.size.width)
                .h(pane.size.height)
                .rounded_xl()
                .bg(gpui::rgba((c.green << 8) | 0x24))
                .border_2()
                .border_color(rgb(c.green))
        };
        let mut overlay = div();
        if window.window_handle().window_id() != self.window {
            if shell.panes.returning == Some(self.drag)
                && window.window_handle() == shell.main_window
            {
                for (target, label) in [
                    (Placement::Left, "Dock left"),
                    (Placement::Right, "Dock right"),
                ] {
                    let pane = area.preview(target);
                    overlay = overlay.child(
                        anchored().position(pane.origin).child(
                            outline(target)
                                .flex()
                                .items_start()
                                .when(target == Placement::Right, |d| d.justify_end())
                                .p_3()
                                .child(
                                    div()
                                        .rounded_lg()
                                        .shadow_md()
                                        .bg(rgb(c.tile))
                                        .px_3()
                                        .py_2()
                                        .text_size(px(13.))
                                        .text_color(rgb(c.text))
                                        .child(label),
                                ),
                        ),
                    );
                }
            }
            return overlay;
        }
        let detached = shell.is_detached(window);
        if detached && !shell.page_bounds(window).contains(&pointer) {
            return overlay;
        }
        let target = area.target(pointer, detached);
        if let Some(target) = target {
            let pane = area.preview(target);
            let pop = target == Placement::Window;
            overlay = overlay.child(anchored().position(pane.origin).child(outline(target)));
            if !detached {
                overlay = overlay.child(
                    anchored().position(area.pop_out.origin).child(
                        div()
                            .w(area.pop_out.size.width)
                            .h(area.pop_out.size.height)
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .rounded_lg()
                            .shadow_md()
                            .bg(rgb(if pop { c.active } else { c.tile }))
                            .border_1()
                            .border_color(rgb(if pop { c.green } else { c.border }))
                            .text_size(px(13.))
                            .text_color(rgb(if pop { c.ink } else { c.text }))
                            .child(chrome::icon(
                                "pop-out",
                                16.,
                                if pop { c.ink } else { c.muted },
                            ))
                            .child("Pop out"),
                    ),
                );
            }
        }
        let label = page
            .source
            .as_ref()
            .filter(|s| shell.forest.is_waiting(page.id) && !s.link_text.trim().is_empty())
            .map_or_else(|| page.label(), |s| s.link_text.as_str());
        overlay.child(
            anchored()
                .position(pointer + point(px(14.), px(18.)))
                .snap_to_window_with_margin(px(6.))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .rounded_lg()
                        .shadow_lg()
                        .bg(rgb(c.tile))
                        .border_1()
                        .border_color(rgb(c.border))
                        .px_3()
                        .py_2()
                        .max_w(px(236.))
                        .text_size(px(13.))
                        .text_color(rgb(c.text))
                        .child(chrome::monogram(&page.url, 16.))
                        .child(div().min_w_0().truncate().child(label.to_owned())),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_drops_follow_the_divider_but_pop_out_stays_centered() {
        let bounds = Bounds::new(point(px(264.), px(78.)), size(px(1002.), px(600.)));
        let area = DropArea::new(bounds, Split::default().moved_to(bounds, px(565.)));
        let target = |x, y| area.target(point(px(x), px(y)), false);
        assert_eq!(target(564., 200.), Some(Placement::Left));
        assert_eq!(target(565., 200.), Some(Placement::Right));
        assert_eq!(area.preview(Placement::Left).right(), px(556.));
        assert_eq!(area.preview(Placement::Right).left(), px(574.));
        assert_eq!(target(765., 110.), Some(Placement::Window));
        assert_eq!(
            area.target(point(px(765.), px(110.)), true),
            Some(Placement::Right)
        );
        assert_eq!(area.side(point(px(100.), px(110.))), None);
    }
}
