use super::launcher_view::BookmarkDrag;
use super::*;
use canopy::browser::SessionId;
use std::{ops::Range, time::Duration};

const GAP: f32 = 6.;
const HEIGHT: f32 = 36.;
const MARGIN: f32 = 8.;

fn units(pin: &Pin) -> usize {
    match pin {
        Pin::Site(_) => 1,
        Pin::Scope(_) => 2,
    }
}

fn columns(width: Pixels) -> usize {
    (((f32::from(width) - 2. * MARGIN + GAP) / 62.) as usize).max(4)
}

fn grid(items: &[Pin], width: Pixels) -> Vec<Range<usize>> {
    let count = columns(width);
    let mut result = Vec::new();
    let mut start = 0;
    let mut used = 0;
    for (i, pin) in items.iter().enumerate() {
        let span = units(pin);
        if used + span > count {
            result.push(start..i);
            start = i;
            used = 0;
        }
        used += span;
    }
    if start < items.len() {
        result.push(start..items.len());
    }
    result
}

enum PinDrag {
    Tile(PinKey),
    Folder(SessionId),
}

struct DragLabel(String);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = colors(cx);
        c.panel(8.)
            .px(px(12.))
            .py(px(6.))
            .text_color(rgb(c.ink))
            .child(label(self.0.clone()).max_w(px(210.)))
    }
}

pub(in crate::app) struct PinPreview {
    scope: PinScope,
    focus: Option<VisitId>,
    scroll: gpui::ScrollHandle,
}

impl Shell {
    pub(in crate::app) fn reveal_pin(&self, index: usize) {
        let width = self.pin_scroll.bounds().size.width + px(MARGIN * 2.);
        if let Some(row) = grid(self.pins.items(), width)
            .iter()
            .position(|row| row.contains(&index))
        {
            self.pin_scroll.scroll_to_item(row);
        }
    }

    pub(super) fn pin_grid(&self, width: Pixels, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let items = self.pins.items();
        let rows = grid(items, width);
        let pitch = (f32::from(width) - 2. * MARGIN + GAP) / columns(width) as f32;
        let height = (rows.len() as f32 * (HEIGHT + GAP) - GAP)
            .min(f32::from(window.viewport_size().height) * 0.35);
        let tiles = stack()
            .id("pins")
            .mx(px(MARGIN))
            .flex_shrink_0()
            .h(px(height))
            .gap(px(GAP))
            .overflow_y_scroll()
            .track_scroll(&self.pin_scroll)
            .children(rows.into_iter().map(|range| {
                row()
                    .w_full()
                    .h(px(HEIGHT))
                    .flex_shrink_0()
                    .gap(px(GAP))
                    .children(range.map(|i| {
                        self.pin_tile(i, &items[i], cx)
                            .w(px(pitch * units(&items[i]) as f32 - GAP))
                    }))
            }))
            .on_drag_move(cx.listener(|s, e: &gpui::DragMoveEvent<PinDrag>, _, cx| {
                let p = e.event.position;
                if !e.bounds.contains(&p) {
                    return;
                }
                let delta = if p.y < e.bounds.top() + px(12.) {
                    7.
                } else if p.y > e.bounds.bottom() - px(12.) {
                    -7.
                } else {
                    return;
                };
                let mut offset = s.pin_scroll.offset();
                offset.y = (offset.y + px(delta)).clamp(-s.pin_scroll.max_offset().y, Pixels::ZERO);
                s.pin_scroll.set_offset(offset);
                cx.notify();
            }));
        stack().flex_shrink_0().child(tiles).child(
            div()
                .h(px(1.))
                .bg(rgb(c.border))
                .mx(px(12.))
                .mt(px(11.))
                .mb(px(9.)),
        )
    }

    fn pin_tile(&self, index: usize, pin: &Pin, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        let active = self.pin_active(pin);
        let key = pin.key();
        let keyboard = matches!(&self.mode, Mode::Pin(target) if target == &key);
        let menu = key.clone();
        let open = key.clone();
        let tile = clickable(("sidebar-pin", index), cx, move |s, cx| {
            s.open_pin(&open, false, cx)
        })
        .relative()
        .group("pin-tile")
        .justify_center()
        .flex_shrink_0()
        .h(px(HEIGHT))
        .rounded(px(8.))
        .gap(px(7.))
        .px(px(7.))
        .text_size(px(13.))
        .font_weight(FontWeight(550.))
        .bg(rgb(if active { c.here } else { c.tile }))
        .text_color(rgb(if active { c.ink } else { c.text }))
        .when(!active, |tile| tile.hover(|t| t.bg(rgb(c.border))))
        .when(active, |tile| {
            tile.shadow(c.rest())
                .border_1()
                .border_color(rgb(c.selection))
        })
        .when(keyboard, |tile| tile.border_2().border_color(rgb(c.green)))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                s.pin_menu(&menu, e.position, cx)
            }),
        );
        let (tile, title) = match pin {
            Pin::Site(site) => {
                let action = if active {
                    "Open saved address"
                } else {
                    &site.title
                };
                let tip = format!("{action}\n{}", site.home);
                let tile = tile
                    .child(self.site_icon(&site.home, 21., cx))
                    .when(active, |tile| {
                        tile.child(
                            div()
                                .absolute()
                                .right(px(4.))
                                .top(px(3.))
                                .rounded(px(4.))
                                .bg(rgb(c.here))
                                .p(px(1.))
                                .when(!keyboard, |d| {
                                    d.opacity(0.).group_hover("pin-tile", |d| d.opacity(1.))
                                })
                                .child(icon("home", 11., c.ink)),
                        )
                    })
                    .when(self.menu.is_none(), |t| {
                        t.tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
                    });
                (tile, site.title.clone())
            }
            Pin::Scope(scope) => {
                let scope = *scope;
                let name = scope.title(&self.forest, &self.organization.layout);
                let title = name.unwrap_or("Unavailable").to_owned();
                let symbol = match scope {
                    PinScope::Tree(_) => "branch",
                    PinScope::Session(_) => "folder",
                };
                let tile = tile
                    .when(name.is_none(), |t| t.opacity(0.5))
                    .child(icon(symbol, 16., if active { c.ink } else { c.muted }))
                    .child(label(title.clone()))
                    .on_hover(cx.listener(move |s, over: &bool, window, cx| {
                        if window.is_window_active() && !window.last_input_was_touch() {
                            s.hover_pin((*over).then_some(scope), cx);
                        }
                    }));
                (tile, title)
            }
        };
        let tile = self.pin_target(tile, Some(key.clone()), cx);
        self.draggable_pin(tile, PinDrag::Tile(key), title, cx)
    }

    pub(super) fn drag_session(
        &self,
        row: Stateful<Div>,
        session: SessionId,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(group) = self.organization.layout.session(session) else {
            return row;
        };
        self.draggable_pin(row, PinDrag::Folder(session), group.title.clone(), cx)
    }

    fn draggable_pin(
        &self,
        tile: Stateful<Div>,
        drag: PinDrag,
        title: String,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let shell = cx.entity();
        tile.on_drag(drag, move |_, _, _, cx| {
            let ghost = cx.new(|_| DragLabel(title.clone()));
            shell.update(cx, |s, cx| {
                s.hide_pin_preview();
                cx.observe_release(&ghost, |_, _, cx| cx.notify()).detach();
                cx.notify();
            });
            ghost
        })
    }

    pub(super) fn pin_drop_zone(&self, cx: &Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        let zone = row()
            .id("pin-target")
            .h(px(32.))
            .flex_1()
            .mr(px(4.))
            .gap(px(5.))
            .justify_center()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(c.border))
            .text_color(rgb(c.ink))
            .child(icon("pinned", 14., c.ink))
            .child("Pin");
        self.pin_target(zone, None, cx)
    }

    fn pin_target(
        &self,
        tile: Stateful<Div>,
        target: Option<PinKey>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let tile = self.tree_pin_target(tile, target.clone(), cx);
        tile.drag_over::<BookmarkDrag>(|t, _, _, cx| {
            t.border_2().border_color(rgb(colors(cx).green))
        })
        .on_drop(cx.listener(|s, drag: &BookmarkDrag, _, cx| {
            if let Some(bookmark) = s.bookmarks.iter().find(|b| b.url == drag.0) {
                let anchor = s
                    .focused_page()
                    .filter(|p| p.url == bookmark.url)
                    .map(|p| p.id);
                let site = Site::new(bookmark.url.clone(), bookmark.label().into(), anchor);
                s.edit_pin(PinEdit::Add(Pin::Site(site)), cx);
            }
        }))
        .drag_over::<PinDrag>(|t, _, _, cx| t.border_2().border_color(rgb(colors(cx).green)))
        .on_drop(cx.listener(move |s, drag: &PinDrag, _, cx| match drag {
            PinDrag::Tile(source) => {
                let to = target
                    .clone()
                    .or_else(|| s.pins.items().last().map(Pin::key));
                if let Some(to) = to
                    && source != &to
                {
                    s.edit_pin(PinEdit::Move(source.clone(), to), cx)
                }
            }
            PinDrag::Folder(id) if s.organization.layout.session(*id).is_some() => {
                s.edit_pin(PinEdit::Add(Pin::Scope(PinScope::Session(*id))), cx)
            }
            _ => {}
        }))
    }

    pub(in crate::app) fn pin_preview_blocked(&self, cx: &App) -> bool {
        self.collapsed
            || self.mode.overlay()
            || self.menu.is_some()
            || self.panes.menu.is_some()
            || self.popup.is_some()
            || self.auth.is_some()
            || self.form_question().is_some()
            || self.focused_dialog().is_some()
            || cx.has_active_drag()
            || self.pin_preview.as_ref().is_some_and(|p| {
                !self.pins.contains(p.scope)
                    || p.scope
                        .title(&self.forest, &self.organization.layout)
                        .is_none()
                    || (p.focus.is_some()
                        && !matches!(self.mode, Mode::Pin(Pin::Scope(scope)) if scope == p.scope))
            })
    }

    pub(in crate::app) fn hide_pin_preview(&mut self) {
        self.pin_timer = None;
        self.pin_preview = None;
    }

    fn hover_pin(&mut self, scope: Option<PinScope>, cx: &mut Context<Self>) {
        if self.pin_preview.as_ref().is_some_and(|p| p.focus.is_some()) {
            return;
        }
        self.pin_timer = None;
        if self.pin_preview_blocked(cx) || (scope.is_none() && self.pin_preview.is_none()) {
            return;
        }
        self.pin_timer = Some(cx.spawn(async move |this, cx| {
            async_io::Timer::after(Duration::from_millis(if scope.is_some() {
                550
            } else {
                190
            }))
            .await;
            let _ = this.update(cx, |s, cx| {
                s.pin_timer = None;
                if s.pin_preview_blocked(cx) {
                    return;
                }
                s.pin_preview = scope
                    .filter(|&target| {
                        s.pins.contains(target)
                            && target.title(&s.forest, &s.organization.layout).is_some()
                    })
                    .map(|scope| PinPreview {
                        scope,
                        focus: None,
                        scroll: gpui::ScrollHandle::new(),
                    });
                cx.notify();
            });
        }));
    }

    fn preview_pages(&self, scope: PinScope) -> Vec<VisitId> {
        scope.preview_pages(&self.forest, &self.organization.layout, |t| {
            self.main_visit(t)
        })
    }

    fn choose_preview_page(&mut self, id: VisitId, cx: &mut Context<Self>) {
        if self.pin_preview.as_ref().is_some_and(|p| {
            self.pins.contains(p.scope) && self.preview_pages(p.scope).contains(&id)
        }) {
            self.jump_to_pin_page(id, cx);
        } else {
            self.hide_pin_preview();
            cx.notify();
        }
    }

    pub(super) fn show_pin_preview(&mut self, key: PinKey, cx: &mut Context<Self>) {
        self.hide_pin_preview();
        let Pin::Scope(scope) = key else {
            return self.pin_menu(
                &key,
                gpui::point(px(MARGIN), self.pin_scroll.bounds().bottom()),
                cx,
            );
        };
        let pages = self.preview_pages(scope);
        if let Some(&first) = pages.first() {
            self.mode = Mode::Pin(key);
            self.pin_preview = Some(PinPreview {
                scope,
                focus: Some(first),
                scroll: gpui::ScrollHandle::new(),
            });
        } else {
            self.notice("This pin is no longer available.".into());
        }
        cx.notify();
    }

    pub(super) fn pin_popover(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let preview = self.pin_preview.as_ref()?;
        if !window.is_window_active() {
            return None;
        }
        let c = colors(cx);
        let title = preview
            .scope
            .title(&self.forest, &self.organization.layout)?;
        let pages = self.preview_pages(preview.scope);
        let count = pages.len();
        let unit = match preview.scope {
            PinScope::Tree(_) => "page",
            PinScope::Session(_) => "tree",
        };
        let suffix = if count == 1 { "" } else { "s" };
        let top = self.pin_scroll.bounds().bottom() + px(3.);
        let width = self.sidebar_width.effective(window.viewport_size().width);
        let height = (window.viewport_size().height - top - px(24.)).min(px(315.));
        let list = stack()
            .id("pin-preview-list")
            .overflow_y_scroll()
            .track_scroll(&preview.scroll)
            .children(pages.into_iter().enumerate().map(|(i, id)| {
                let page = self.forest.visit(id).unwrap();
                let page_name = self.page_label(id);
                let name = match preview.scope {
                    PinScope::Tree(_) => page_name.clone(),
                    PinScope::Session(_) => self
                        .forest
                        .tree_of(id)
                        .and_then(|tree| self.forest.tree(tree))
                        .unwrap()
                        .title
                        .clone(),
                };
                let detail = name != page_name;
                button(("preview-page", i), cx, move |s, cx| {
                    s.choose_preview_page(id, cx)
                })
                .h(px(if detail { 46. } else { 34. }))
                .flex_shrink_0()
                .gap(px(9.))
                .px(px(9.))
                .when(self.forest.current() == Some(id), |r| {
                    r.bg(rgb(c.here)).text_color(rgb(c.ink))
                })
                .when(preview.focus == Some(id), |r| {
                    r.border_1().border_color(rgb(c.green))
                })
                .child(self.visit_icon(page, 16., cx))
                .child(stack().flex_1().child(label(name)).when(detail, |s| {
                    s.child(label(page_name).text_color(rgb(c.muted)).text_size(px(11.)))
                }))
            }));
        Some(
            c.panel(12.)
                .id("pin-preview")
                .absolute()
                .left(px(MARGIN))
                .top(top)
                .w(width - px(2. * MARGIN))
                .max_h(height)
                .p(px(6.))
                .flex()
                .flex_col()
                .occlude()
                .on_hover(cx.listener(|s, over: &bool, _, cx| {
                    if *over {
                        s.pin_timer = None;
                    } else {
                        s.hover_pin(None, cx);
                    }
                }))
                .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                    s.hide_pin_preview();
                    cx.notify();
                }))
                .child(
                    row()
                        .h(px(32.))
                        .flex_shrink_0()
                        .pl(px(9.))
                        .gap(px(6.))
                        .child(
                            label(title.to_owned())
                                .flex_1()
                                .text_size(px(12.))
                                .text_color(rgb(c.muted)),
                        )
                        .child(
                            label(format!("{count} {unit}{suffix}"))
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .text_color(rgb(c.muted)),
                        )
                        .child(tool("close-preview", "close", "Dismiss", cx, |s, cx| {
                            s.hide_pin_preview();
                            cx.notify();
                        })),
                )
                .child(list),
        )
    }

    pub(in crate::app) fn pin_key(
        &mut self,
        key: &str,
        shift: bool,
        alt: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if key == "escape" {
            self.pin_timer = None;
            if self.pin_preview.take().is_some() {
                return true;
            }
        }
        if shift
            && !alt
            && key == "f6"
            && matches!(
                self.mode,
                Mode::Read | Mode::Row { .. } | Mode::Tab(_) | Mode::Pin(_) | Mode::Find(_)
            )
            && let Some(pin) = self.pins.items().first()
        {
            self.mode = Mode::Pin(pin.key());
            self.hide_pin_preview();
            self.collapsed = false;
            self.reveal_pin(0);
            return true;
        }
        let Mode::Pin(target) = &self.mode else {
            return false;
        };
        let target = target.clone();
        let Some(i) = self.pins.index(&target) else {
            self.mode = Mode::Read;
            return false;
        };
        if let Some(preview) = &self.pin_preview
            && let Some(id) = preview.focus
        {
            if matches!(key, "enter" | "space") {
                self.choose_preview_page(id, cx);
                return true;
            }
            if matches!(key, "up" | "down") {
                let pages = self.preview_pages(preview.scope);
                if let Some(j) = pages.iter().position(|&page| page == id) {
                    let j = step(j, key == "up", pages.len());
                    let preview = self.pin_preview.as_mut().unwrap();
                    preview.focus = Some(pages[j]);
                    preview.scroll.scroll_to_item(j);
                } else {
                    self.hide_pin_preview();
                }
                return true;
            }
        }
        self.hide_pin_preview();
        match key {
            "left" | "right" if alt => {
                if let Some(edit) = self
                    .pins
                    .movement(&target, if key == "left" { -1 } else { 1 })
                {
                    self.edit_pin(edit, cx);
                }
            }
            "left" | "right" | "home" | "end" => {
                let len = self.pins.items().len();
                let j = match key {
                    "home" => 0,
                    "end" => len - 1,
                    _ => step(i, key == "left", len),
                };
                self.mode = Mode::Pin(self.pins.items()[j].key());
                self.reveal_pin(j);
            }
            "down" => self.show_pin_preview(target, cx),
            "enter" | "space" => self.open_pin(&target, false, cx),
            "menu" | "f10" if key == "menu" || shift => self.pin_menu(
                &target,
                gpui::point(px(MARGIN), self.pin_scroll.bounds().bottom()),
                cx,
            ),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_rows_keep_order_at_the_minimum_default_and_wide_widths() {
        let site = Pin::Site(Site::new(
            "https://a.test/".parse().unwrap(),
            "Site".into(),
            None,
        ));
        let folder = Pin::Scope(PinScope::Session(SessionId::fresh()));
        let pins = [
            site.clone(),
            folder.clone(),
            folder.clone(),
            site.clone(),
            site.clone(),
            folder,
        ];
        for width in [240., 264.] {
            assert_eq!(grid(&pins, px(width)), [0..2, 2..5, 5..6]);
            assert_eq!(grid(&vec![site.clone(); 9], px(width)), [0..4, 4..8, 8..9]);
        }
        assert_eq!(grid(&pins, px(400.)), [0..4, 4..6]);
        assert!(grid(&[], px(264.)).is_empty());
    }
}
