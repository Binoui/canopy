use super::*;
use crate::app::{
    chrome::RailRow,
    column::{DropAt, Hide},
};
use canopy::layout::Anchor;
use gpui::{Entity, Stateful, WindowId, anchored, point, size};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct PageDrag {
    sidebar: bool,
    source: TreeId,
    visit: VisitId,
    current: VisitId,
    pair: Option<Pair>,
}

#[derive(Clone, Copy)]
pub(in crate::app) enum SidebarDrop {
    Row {
        row: VisitId,
        at: DropAt,
    },
    Place {
        anchor: Anchor,
        at: DropAt,
    },
    Join(TreeId),
    Transfer {
        tree: TreeId,
        beside: Option<(VisitId, DropAt)>,
    },
}

/// The places in the sidebar's footer that would accept the dragged page.
pub(in crate::app) struct Zones {
    pub(in crate::app) tree: bool,
    pub(in crate::app) session: bool,
    pub(in crate::app) hide: bool,
}

pub(in crate::app) struct DropHit {
    pub(in crate::app) action: SidebarDrop,
    pub(in crate::app) index: usize,
    pub(in crate::app) bounds: Bounds<Pixels>,
}

impl DropHit {
    pub(in crate::app) fn edge(&self, at: DropAt) -> (usize, Pixels) {
        match at {
            DropAt::Before => (self.index, self.bounds.top()),
            DropAt::After => (self.index + 1, self.bounds.bottom()),
        }
    }
}

pub(super) struct Preview {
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
        self.drag_source(source, visit, false, cx)
    }

    pub(in crate::app) fn draggable_row(
        &self,
        source: Stateful<Div>,
        visit: VisitId,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.drag_source(source, visit, true, cx)
    }

    fn drag_source(
        &self,
        source: Stateful<Div>,
        visit: VisitId,
        sidebar: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(drag) = self.page_drag(visit, sidebar) else {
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
                } else {
                    shell.update(cx, |s, cx| {
                        s.panes.rail_drag = Some(preview.downgrade());
                        cx.observe_release(&preview, |_, _, cx| cx.notify())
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
        if platform::pointer::defer_drop(cx) {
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
            let at = platform::pointer::destination(window, main, event.position)?;
            self.drop_area(main).side(at)
        }) {
            self.dock_at(drag, side, cx);
        }
    }

    fn dock_at(&mut self, drag: PageDrag, side: Placement, cx: &mut Context<Self>) {
        if let Some(pair) = self
            .page_drag(drag.visit, drag.sidebar)
            .and_then(|d| d.pair)
            && pair.detached
            && pair.slots[1] == Some(drag.visit)
            && Some(pair) == drag.pair
        {
            self.place(drag.visit, side, cx);
            self.focus_side(usize::from(side == Placement::Right), cx);
        }
    }

    fn page_drag(&self, visit: VisitId, sidebar: bool) -> Option<PageDrag> {
        if self.is_private()
            || (!self.panes.enabled && !sidebar)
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
            sidebar,
            source: self.forest.tree_of(visit)?,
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
        if self.panes.enabled
            && self.page_drag(drag.visit, drag.sidebar) == Some(*drag)
            && let Some(target) = self
                .drop_area(window)
                .target(window.mouse_position(), self.is_detached(window))
        {
            self.place(drag.visit, target, cx);
        }
    }

    pub(in crate::app) fn tree_pin_target(
        &self,
        tile: Stateful<Div>,
        target: Option<PinKey>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        tile.drag_over::<PageDrag>(|t, _, _, cx| {
            t.border_2().border_color(rgb(chrome::colors(cx).green))
        })
        .on_drop(cx.listener(move |s, drag: &PageDrag, window, cx| {
            if s.page_drag(drag.visit, drag.sidebar) != Some(*drag)
                || s.loading.is_some()
                || s.panes.returning.is_some()
            {
                return;
            }
            let tree = drag.source;
            if !s.forest.tree(tree).is_some_and(|t| t.place.is_tab())
                || (drag.sidebar && s.visible_page(drag.visit).is_none())
            {
                return;
            }
            if !drag.sidebar || !s.dragging_tree(*drag) {
                if let Some(page) = s.forest.visit(drag.visit) {
                    let site = Site::new(page.url.clone(), page.label().into(), Some(page.id));
                    s.edit_pin(PinEdit::Add(Pin::Site(site)), cx);
                }
                return;
            }
            let layout = &s.organization.layout;
            match &target {
                Some(Pin::Scope(PinScope::Session(id))) => {
                    if layout.group(tree).is_some() {
                        return;
                    }
                    if s.pins.contains(PinScope::Session(*id))
                        && let Some(group) = layout.session(*id)
                        && let Some(&member) =
                            group.trees.iter().find(|&&id| s.forest.tree(id).is_some())
                    {
                        s.move_tree(tree, Some(member), cx);
                    } else {
                        s.notice("This session is no longer available.".into());
                        cx.notify();
                    }
                    return;
                }
                Some(Pin::Scope(PinScope::Tree(id))) if tree != *id => {
                    return s.offer_pin_group(tree, *id, window.mouse_position(), cx);
                }
                _ => {}
            }
            s.edit_pin(PinEdit::Add(Pin::Scope(PinScope::Tree(tree))), cx);
        }))
    }

    pub(in crate::app) fn tab_list_target(
        &self,
        list: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        list.on_drop(cx.listener(|s, drag: &PageDrag, w, cx| {
            let Some(DropHit { action, .. }) =
                s.tab_drop(*drag, w.mouse_position(), &s.rail_rows())
            else {
                return;
            };
            match action {
                SidebarDrop::Row { row, at } => {
                    let mut next = s.organization.clone();
                    if next.move_row(&s.forest, drag.visit, row, at) {
                        s.save_organization(next, Some("Moved in sidebar"), cx);
                    }
                }
                SidebarDrop::Place { anchor, at } => {
                    s.organize(Some("Moved in sidebar"), cx, |o| {
                        o.layout.place(drag.source, anchor, at == DropAt::After);
                    });
                }
                SidebarDrop::Join(tree) => {
                    let message = if s.organization.layout.group(tree).is_some() {
                        "Moved to session"
                    } else {
                        "Session created"
                    };
                    s.organize(Some(message), cx, |o| o.layout.join(drag.source, tree));
                }
                SidebarDrop::Transfer { tree, beside } => {
                    s.move_branch(drag.visit, Some(tree), beside, cx);
                }
            }
        }))
        .on_drag_move(cx.listener(|s, e: &gpui::DragMoveEvent<PageDrag>, _, cx| {
            let pos = e.event.position;
            if !e.bounds.contains(&pos) || s.panes.returning.is_some() {
                return;
            }
            let dy = if pos.y < e.bounds.top() + px(20.) {
                6.
            } else if pos.y > e.bounds.bottom() - px(20.) {
                -6.
            } else {
                return;
            };
            let mut offset = s.sidebar_scroll.offset();
            offset.y = (offset.y + px(dy)).clamp(-s.sidebar_scroll.max_offset().y, Pixels::ZERO);
            s.sidebar_scroll.set_offset(offset);
            cx.notify();
        }))
    }

    pub(in crate::app) fn session_target(
        &self,
        row: Stateful<Div>,
        create: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let available = |s: &Self| s.loading.is_none() && s.panes.returning.is_none();
        if !available(self) {
            return row;
        }
        row.drag_over::<PageDrag>(|r, _, _, cx| {
            let c = chrome::colors(cx);
            r.bg(rgb(c.active)).text_color(rgb(c.ink))
        })
        .on_drop(cx.listener(move |s, drag: &PageDrag, _, cx| {
            if available(s)
                && s.page_drag(drag.visit, drag.sidebar) == Some(*drag)
                && (!drag.sidebar || s.visible_page(drag.visit).is_some())
            {
                if !s.dragging_tree(*drag) {
                    if !create {
                        s.move_branch(drag.visit, None, None, cx);
                    }
                    return;
                }
                let grouped = s.organization.layout.group(drag.source).is_some();
                if create && !grouped {
                    s.group_tree(drag.source, cx);
                } else if !create && grouped {
                    s.move_tree(drag.source, None, cx);
                }
            }
        }))
    }

    pub(in crate::app) fn hidden_target(
        &self,
        button: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        button
            .drag_over::<PageDrag>(|b, d, _, cx| {
                if d.sidebar {
                    b.bg(rgb(chrome::colors(cx).active))
                        .text_color(rgb(chrome::colors(cx).ink))
                } else {
                    b
                }
            })
            .on_drop(cx.listener(|s, drag: &PageDrag, _, cx| {
                if drag.sidebar
                    && s.page_drag(drag.visit, true) == Some(*drag)
                    && s.visible_page(drag.visit).is_some()
                {
                    s.hide_item(drag.visit, Hide::Page, cx);
                }
            }))
    }

    pub(in crate::app) fn drop_zones(&self, cx: &App) -> Option<Zones> {
        let preview = self.panes.rail_drag.as_ref()?.upgrade()?;
        let drag = preview.read(cx).drag;
        if self.loading.is_some() || self.page_drag(drag.visit, drag.sidebar) != Some(drag) {
            return None;
        }
        let whole = self.dragging_tree(drag);
        let grouped = self.organization.layout.group(drag.source).is_some();
        let zones = Zones {
            tree: if whole {
                grouped
            } else {
                self.organization
                    .branch_to_move(&self.forest, drag.visit, None)
                    .is_some()
            },
            session: whole && !grouped,
            hide: drag.sidebar && self.visible_page(drag.visit).is_some(),
        };
        (zones.tree || zones.session || zones.hide).then_some(zones)
    }

    fn dragging_tree(&self, drag: PageDrag) -> bool {
        !drag.sidebar
            || self.organization.folded(drag.source)
            || self.organization.visible_tabs(drag.source).next() == Some(drag.visit)
            || drag.visit == drag.source.root()
    }

    pub(in crate::app) fn sidebar_drag(
        &self,
        rows: &[RailRow],
        window: &Window,
        cx: &App,
    ) -> Option<(VisitId, bool, Option<DropHit>)> {
        let preview = self.panes.rail_drag.as_ref()?.upgrade()?;
        let preview = preview.read(cx);
        let drag = preview.drag;
        let pointer = window.mouse_position();
        if preview.window != window.window_handle().window_id()
            || !self.sidebar_scroll.bounds().contains(&pointer)
            || self.page_drag(drag.visit, true) != Some(drag)
        {
            return None;
        }
        Some((
            drag.visit,
            !self.dragging_tree(drag),
            self.tab_drop(drag, pointer, rows),
        ))
    }

    fn tab_drop(
        &self,
        drag: PageDrag,
        pointer: Point<Pixels>,
        rows: &[RailRow],
    ) -> Option<DropHit> {
        let scroll = &self.sidebar_scroll;
        if !drag.sidebar
            || !scroll.bounds().contains(&pointer)
            || self.page_drag(drag.visit, true) != Some(drag)
            || self.visible_page(drag.visit).is_none()
            || self.loading.is_some()
            || self.panes.returning.is_some()
        {
            return None;
        }
        let Some((index, mut bounds)) = self.sidebar_hit(pointer) else {
            let last = rows.len().checked_sub(1)?;
            let bounds = self.sidebar_bounds(last)?;
            if pointer.y < bounds.bottom() || !self.dragging_tree(drag) {
                return None;
            }
            let target = rows[last].tree();
            let anchor = if self.organization.layout.group(target).is_some() {
                Anchor::Session(target)
            } else if target != drag.source {
                Anchor::Tree(target)
            } else {
                return None;
            };
            return Some(DropHit {
                index: last,
                action: SidebarDrop::Place {
                    anchor,
                    at: DropAt::After,
                },
                bounds,
            });
        };
        let target = rows.get(index)?;
        let tree = target.tree();
        let delta = pointer.y - bounds.top();
        let edge = delta < px(7.) || delta > bounds.size.height - px(7.);
        let at = if delta < bounds.size.height * 0.5 {
            DropAt::Before
        } else {
            DropAt::After
        };
        let hit = |action| {
            Some(DropHit {
                action,
                index,
                bounds,
            })
        };
        if let RailRow::Page(page) = target
            && tree == drag.source
        {
            if drag.visit == page.id {
                return None;
            }
            return hit(SidebarDrop::Row { row: page.id, at });
        }
        if !self.dragging_tree(drag) {
            let beside = match target {
                RailRow::Group(_) | RailRow::Draft(_) => return None,
                RailRow::Page(page) if edge && !self.organization.folded(tree) => {
                    Some((page.id, at))
                }
                _ => None,
            };
            self.organization
                .branch_to_move(&self.forest, drag.visit, Some(tree))?;
            return hit(SidebarDrop::Transfer { tree, beside });
        }
        let group = self.organization.layout.group(tree);
        let same_group = group.is_some_and(|g| g.trees.contains(&drag.source));
        if !same_group && !edge {
            return hit(SidebarDrop::Join(tree));
        }
        let anchor = if matches!(target, RailRow::Group(_)) {
            if !edge {
                return None;
            }
            Anchor::Session(tree)
        } else {
            Anchor::Tree(tree)
        };
        let pinned = |id| self.forest.tree(id).is_some_and(|t| t.place.pinned());
        if (pinned(drag.source) && !pinned(tree) && at == DropAt::After)
            || (!pinned(drag.source) && pinned(tree) && at == DropAt::Before)
        {
            return None;
        }
        let within = |row: &RailRow| match anchor {
            Anchor::Session(_) => group.is_some_and(|g| g.trees.contains(&row.tree())),
            Anchor::Tree(_) => {
                matches!(row, RailRow::Page(_) | RailRow::Hidden(_)) && row.tree() == tree
            }
        };
        let boundary = match at {
            DropAt::Before => rows.iter().position(within)?,
            DropAt::After => rows.iter().rposition(within)?,
        };
        bounds = self.sidebar_bounds(boundary)?;
        Some(DropHit {
            index: boundary,
            action: SidebarDrop::Place { anchor, at },
            bounds,
        })
    }

    fn drop_area(&self, window: &Window) -> DropArea {
        let pair = self.pair();
        DropArea::new(
            self.page_bounds(window),
            pair.map(|p| p.split),
            pair.is_some_and(|p| !p.detached) && self.third_visible(),
        )
    }
}

struct DropArea {
    area: Bounds<Pixels>,
    layout: Layout,
    pop_out: Bounds<Pixels>,
}

impl DropArea {
    fn new(bounds: Bounds<Pixels>, split: Option<Split>, third: bool) -> Self {
        let mut layout = match (split, third) {
            (Some(split), true) => split::with_third(bounds, split).0,
            _ => split.unwrap_or_default().layout(bounds),
        };
        layout.panes = layout.panes.map(content_bounds);
        let area = layout.panes[0].union(&layout.panes[1]);
        let width = px(110.).min(area.size.width);
        let pop_out = Bounds::new(
            point(area.center().x - width / 2., area.top() + px(14.)),
            size(width, px(36.)),
        );
        Self {
            area,
            layout,
            pop_out,
        }
    }

    fn target(&self, pointer: Point<Pixels>, detached: bool) -> Option<Placement> {
        let side = self.side(pointer)?;
        if !detached && self.pop_out.contains(&pointer) {
            Some(Placement::Float)
        } else {
            Some(side)
        }
    }

    fn side(&self, pointer: Point<Pixels>) -> Option<Placement> {
        if !self.area.contains(&pointer) {
            None
        } else if pointer.x < self.layout.center {
            Some(Placement::Left)
        } else if pointer.y < self.layout.panes[1].bottom() {
            Some(Placement::Right)
        } else {
            None
        }
    }

    fn preview(&self, target: Placement) -> Bounds<Pixels> {
        let pane = match target {
            Placement::Left => self.layout.panes[0],
            Placement::Right => self.layout.panes[1],
            Placement::Float | Placement::Window => {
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
        if shell.page_drag(self.drag.visit, self.drag.sidebar) != Some(self.drag) {
            return div();
        }
        let Some(page) = shell.forest.visit(self.drag.visit) else {
            return div();
        };
        let c = chrome::colors(cx);
        let pointer = window.mouse_position();
        let area = shell.drop_area(window);
        let outline = |pane: Bounds<Pixels>| {
            div()
                .w(pane.size.width)
                .h(pane.size.height)
                .rounded(px(CARD))
                .bg(rgb(c.green).alpha(0.14))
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
                    let at = point(
                        pane.center().x - px(50.),
                        shell.page_bounds(window).top() + px((BAR - 30.) / 2.),
                    );
                    overlay = overlay
                        .child(anchored().position(pane.origin).child(outline(pane)))
                        .child(
                            anchored().position(at).child(
                                div()
                                    .w(px(100.))
                                    .h(px(30.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(9.))
                                    .shadow_md()
                                    .bg(rgb(c.active))
                                    .text_size(px(13.))
                                    .text_color(rgb(c.ink))
                                    .child(label),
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
        let rows = if self.drag.sidebar && shell.sidebar_scroll.bounds().contains(&pointer) {
            shell.rail_rows()
        } else {
            Vec::new()
        };
        let hit = shell.tab_drop(self.drag, pointer, &rows);
        if !rows.is_empty()
            && let Some(preview) = shell.branch_preview(
                &rows,
                page,
                !shell.dragging_tree(self.drag),
                hit.as_ref(),
                cx,
            )
        {
            return overlay.child(preview);
        }
        let hint = if let Some(hit) = hit {
            let DropHit { action, bounds, .. } = hit;
            let (at, text) = match action {
                SidebarDrop::Row { row, at } => (Some(at), shell.page_label(row)),
                SidebarDrop::Place { anchor, at } => {
                    let name = match anchor {
                        Anchor::Tree(tree) => shell.forest.tree(tree).unwrap().title.clone(),
                        Anchor::Session(tree) => {
                            shell.organization.layout.group(tree).unwrap().title.clone()
                        }
                    };
                    (Some(at), name)
                }
                SidebarDrop::Join(tree) => (
                    None,
                    shell.organization.layout.group(tree).map_or_else(
                        || "Create session".to_owned(),
                        |g| format!("Move tree to {}", g.title),
                    ),
                ),
                SidebarDrop::Transfer { tree, beside } => match beside {
                    Some((row, at)) => (Some(at), shell.page_label(row)),
                    None => (
                        None,
                        format!("Move branch to {}", shell.forest.tree(tree).unwrap().title),
                    ),
                },
            };
            if let Some(at) = at {
                let (_, y) = hit.edge(at);
                let verb = match at {
                    DropAt::Before => "Move before",
                    DropAt::After => "Move after",
                };
                if y >= shell.sidebar_scroll.bounds().top()
                    && y <= shell.sidebar_scroll.bounds().bottom()
                {
                    let mark = div().w(bounds.size.width).h(px(2.)).bg(rgb(c.green));
                    overlay =
                        overlay.child(anchored().position(point(bounds.left(), y)).child(mark));
                }
                Some(format!("{verb} {text}"))
            } else {
                let bounds = bounds.intersect(&shell.sidebar_scroll.bounds());
                overlay = overlay.child(
                    anchored()
                        .position(bounds.origin)
                        .child(outline(bounds).rounded(px(8.))),
                );
                Some(text)
            }
        } else {
            None
        };
        let target = area.target(pointer, detached).filter(|_| {
            shell.panes.enabled && Some(self.drag.source) == shell.forest.tree_of(self.drag.current)
        });
        if let Some(target) = target {
            let pane = area.preview(target);
            let pop = target == Placement::Float;
            overlay = overlay.child(anchored().position(pane.origin).child(outline(pane)));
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
                            .rounded(px(9.))
                            .shadow_md()
                            .bg(rgb(if pop { c.active } else { c.tile }))
                            .border_1()
                            .border_color(rgb(if pop { c.green } else { c.border }))
                            .text_size(px(13.))
                            .text_color(rgb(if pop { c.ink } else { c.text }))
                            .child(chrome::icon(
                                "float",
                                16.,
                                if pop { c.ink } else { c.muted },
                            ))
                            .child("Float"),
                    ),
                );
            }
        }
        let label = hint
            .as_deref()
            .or_else(|| shell.organization.label(page.id))
            .unwrap_or_else(|| {
                page.source
                    .as_ref()
                    .filter(|s| shell.forest.is_waiting(page.id) && !s.link_text.trim().is_empty())
                    .map_or_else(|| page.label(), |s| s.link_text.as_str())
            });
        overlay.child(
            anchored()
                .position(pointer + point(px(14.), px(18.)))
                .snap_to_window_with_margin(px(6.))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .rounded(px(9.))
                        .shadow(c.near())
                        .bg(rgb(c.tile))
                        .border_1()
                        .border_color(rgb(c.border))
                        .px_3()
                        .py_2()
                        .max_w(px(236.))
                        .text_size(px(13.))
                        .text_color(rgb(c.text))
                        .child(shell.site_icon(&page.url, 16., cx))
                        .child(div().min_w_0().truncate().child(label.to_owned())),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn narrow() -> Bounds<Pixels> {
        Bounds::new(point(px(264.), px(0.)), size(px(786.), px(740.)))
    }

    #[test]
    fn web_input_origins_follow_each_header_in_a_stacked_split() {
        let (pair, third) = split::with_third(narrow(), Split::default());
        let [left, right] = pair.panes.map(content_bounds);
        assert_eq!(left.origin, point(px(264.), px(44.)));
        assert_eq!(right.origin, point(px(662.), px(44.)));
        assert_eq!(right.bottom(), px(365.));
        assert_eq!(content_bounds(third).origin, point(px(662.), px(419.)));
        assert_eq!(content_bounds(third).bottom(), px(740.));
    }

    #[test]
    fn stacked_reference_and_its_header_are_outside_the_right_drop_target() {
        let area = DropArea::new(narrow(), Some(Split::default()), true);
        let target = |y| area.target(point(px(840.), px(y)), false);
        assert_eq!(target(43.), None);
        assert_eq!(target(44.), Some(Placement::Right));
        assert_eq!(target(364.), Some(Placement::Right));
        assert_eq!(target(365.), None);
        assert_eq!(target(375.), None);
        assert_eq!(target(550.), None);
        assert_eq!(area.preview(Placement::Right).top(), px(52.));
        assert_eq!(area.preview(Placement::Right).bottom(), px(357.));
        assert_eq!(area.preview(Placement::Left).bottom(), px(732.));
    }

    #[test]
    fn float_target_cannot_claim_the_reference_header_in_a_short_window() {
        let mut bounds = narrow();
        bounds.size.height = px(130.);
        let area = DropArea::new(bounds, Some(Split::default()), true);
        assert_eq!(
            area.target(point(px(680.), px(59.)), false),
            Some(Placement::Float)
        );
        assert_eq!(area.target(point(px(680.), px(60.)), false), None);
    }

    #[test]
    fn wide_reference_column_is_outside_the_pair() {
        let bounds = Bounds::new(point(px(264.), px(0.)), size(px(1204.), px(740.)));
        let area = DropArea::new(bounds, Some(Split::default()), true);
        let target = |x| area.target(point(px(x), px(550.)), false);
        assert_eq!(target(1063.), Some(Placement::Right));
        assert_eq!(target(1064.), None);
        assert_eq!(target(1074.), None);
        assert_eq!(area.preview(Placement::Right).right(), px(1056.));
        assert_eq!(area.preview(Placement::Right).bottom(), px(732.));
        assert_eq!(
            area.target(point(px(665.), px(75.)), false),
            Some(Placement::Float)
        );
    }

    #[test]
    fn resized_divider_separates_the_left_pane_from_both_right_panes() {
        let bounds = narrow();
        let split = Split::default().moved_to(bounds, px(565.));
        let area = DropArea::new(bounds, Some(split), true);
        let target = |x, y| area.target(point(px(x), px(y)), false);
        assert_eq!(target(564., 550.), Some(Placement::Left));
        assert_eq!(target(565., 200.), Some(Placement::Right));
        assert_eq!(target(565., 550.), None);
        assert_eq!(target(600., 550.), None);
        assert_eq!(area.preview(Placement::Right).left(), px(578.));
        assert_eq!(area.preview(Placement::Right).bottom(), px(357.));
    }

    #[test]
    fn single_page_excludes_its_header_from_both_drop_targets() {
        let area = DropArea::new(narrow(), None, false);
        assert_eq!(area.side(point(px(300.), px(43.))), None);
        assert_eq!(area.side(point(px(300.), px(44.))), Some(Placement::Left));
        assert_eq!(area.side(point(px(840.), px(739.))), Some(Placement::Right));
        assert_eq!(area.preview(Placement::Right).top(), px(52.));
    }

    #[test]
    fn sidebar_drops_follow_the_divider_but_pop_out_stays_centered() {
        let bounds = Bounds::new(point(px(264.), px(0.)), size(px(1002.), px(678.)));
        let split = Split::default().moved_to(bounds, px(565.));
        let area = DropArea::new(bounds, Some(split), false);
        let target = |x, y| area.target(point(px(x), px(y)), false);
        assert_eq!(target(840., 43.), None);
        assert_eq!(target(840., 550.), Some(Placement::Right));
        assert_eq!(target(564., 200.), Some(Placement::Left));
        assert_eq!(target(565., 200.), Some(Placement::Right));
        assert_eq!(area.preview(Placement::Left).right(), px(552.));
        assert_eq!(area.preview(Placement::Right).left(), px(578.));
        assert_eq!(target(765., 75.), Some(Placement::Float));
        assert_eq!(
            area.target(point(px(765.), px(75.)), true),
            Some(Placement::Right)
        );
        assert_eq!(area.side(point(px(100.), px(110.))), None);
    }
}
