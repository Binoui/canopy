use super::*;
use crate::app::column::{Hide, Line, Trail};
use gpui::ClickEvent;

pub(in crate::app) const ROW_HEIGHT: f32 = 32.;
const SESSION_HEIGHT: f32 = 36.;
const ACTION_WIDTH: f32 = 23.;
const ACTION_GAP: f32 = 3.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum SidebarItem {
    Session(TreeId),
    Page(VisitId),
}

fn branch_guides(line: &Line, trail: Trail, c: theme::Colors) -> Div {
    let depth = line.indent();
    let width = (10 * depth + 3) as f32;
    let mut branches = String::new();
    let mut highlight = String::new();
    for level in 1..=depth {
        let x = 10 * level - 5;
        if line.guides & (1 << level) != 0 {
            let path = if trail == Trail::Through(level)
                || (trail == Trail::Branch && level == Line::MAX_INDENT)
            {
                &mut highlight
            } else {
                &mut branches
            };
            path.push_str(&format!(r#"<path d="M{x} 0v{ROW_HEIGHT}"/>"#));
        }
        if level == depth {
            let path = if matches!(trail, Trail::Branch | Trail::End) {
                &mut highlight
            } else {
                &mut branches
            };
            let dash = if line.skipped.is_empty() {
                ""
            } else {
                r#" stroke-dasharray="3 2""#
            };
            path.push_str(&format!(r#"<path d="M{x} 0v11q0 5 5 5h2"{dash}/>"#));
        }
    }
    if trail == Trail::Branch && depth < Line::MAX_INDENT {
        let x = 10 * depth + 13;
        highlight.push_str(&format!(r#"<path d="M{x} 22q-8 0-8 8v2"/>"#));
    }
    div()
        .relative()
        .flex_shrink_0()
        .w(px(width))
        .h(px(ROW_HEIGHT))
        .when(!branches.is_empty(), |d| {
            d.child(
                drawing(&branches, width, ROW_HEIGHT)
                    .absolute()
                    .text_color(rgb(c.faint)),
            )
        })
        .when(!highlight.is_empty(), |d| {
            let path = format!(r#"<g stroke-width="1.7">{highlight}</g>"#);
            d.child(
                drawing(&path, width + 12., ROW_HEIGHT)
                    .absolute()
                    .text_color(rgb(c.green)),
            )
        })
}

impl Shell {
    pub(in crate::app) fn page_label(&self, id: VisitId) -> String {
        if let Some(name) = self.organization.label(id) {
            return name.to_owned();
        }
        let name = short_name(&self.forest, id);
        if self.forest.tree_of(id).is_some_and(|t| t.root() == id)
            && let Some(child) = self
                .forest
                .children(id)
                .first()
                .and_then(|v| self.forest.visit(*v))
        {
            return canopy::naming::distinct_name(&name, child.label());
        }
        name
    }

    pub(in crate::app) fn first_page_index(&self) -> Option<usize> {
        let tree = self.active()?.id;
        self.forest
            .tabs()
            .iter()
            .position(|t| t.id == tree)
            .map(|i| i + 1)
    }

    pub(in crate::app) fn scroll_to_page(&self, i: usize) {
        let Some(first) = self.first_page_index() else {
            return;
        };
        let scroll = &self.sidebar_scroll;
        let session_top = px(SESSION_HEIGHT * (first - 1) as f32);
        let through_page = px(SESSION_HEIGHT + ROW_HEIGHT * (i + 1) as f32);
        if -scroll.offset().y > session_top && through_page <= scroll.bounds().size.height {
            scroll.scroll_to_top_of_item(first - 1);
        } else {
            scroll.scroll_to_item(first + i);
        }
    }

    pub(in crate::app) fn scroll_to_session(&self, id: TreeId) {
        if let Some(i) = self.forest.tabs().iter().position(|t| t.id == id) {
            let below =
                !self.mode.overlay() && self.first_page_index().is_some_and(|first| i >= first);
            self.sidebar_scroll.scroll_to_item(if below {
                i + self.column.rows.len() + 1
            } else {
                i
            });
        }
    }

    pub(in crate::app) fn rename_sidebar(&mut self, item: SidebarItem, cx: &mut Context<Self>) {
        let name = match item {
            SidebarItem::Session(id) => {
                let Some(t) = self.forest.tree(id) else {
                    return;
                };
                self.scroll_to_session(id);
                t.title.clone()
            }
            SidebarItem::Page(id) => {
                let Some(index) = self.column.rows.iter().position(|r| r.id == id) else {
                    return self.notice("Show this page in the sidebar to rename it.".into());
                };
                self.scroll_to_page(index);
                self.page_label(id)
            }
        };
        self.pending_page = None;
        self.collapsed = false;
        self.mode = Mode::Rename(item, Address::selected(name));
        cx.notify();
    }

    pub(in crate::app) fn finish_rename(&mut self, cx: &mut Context<Self>) {
        let Mode::Rename(item, input) = &self.mode else {
            return;
        };
        let item = *item;
        let name = input.text().trim().to_owned();
        self.mode = Mode::Read;
        match item {
            SidebarItem::Session(id) => {
                if self.forest.tree(id).is_some_and(|t| t.title != name)
                    && let Err(e) = self
                        .tree
                        .browser
                        .rename_tree(id, &name)
                        .and_then(|_| self.refresh())
                {
                    self.notice(e.to_string());
                }
            }
            SidebarItem::Page(id) => {
                if self.forest.visit(id).is_some() && self.page_label(id) != name {
                    self.organize(None, cx, |o| o.rename(id, &name));
                }
            }
        }
        cx.notify();
    }

    fn apply_rename_suggestion(
        &mut self,
        item: SidebarItem,
        name: String,
        reset_to_auto: bool,
        cx: &mut Context<Self>,
    ) {
        self.mode = Mode::Read;
        let value = if reset_to_auto { "" } else { name.as_str() };
        match item {
            SidebarItem::Session(id) => {
                if let Err(e) = self
                    .tree
                    .browser
                    .rename_tree(id, value)
                    .and_then(|_| self.refresh())
                {
                    self.notice(e.to_string());
                }
            }
            SidebarItem::Page(id) => {
                if self.forest.visit(id).is_some() {
                    self.organize(None, cx, |o| o.rename(id, value));
                }
            }
        }
        cx.notify();
    }

    fn bookmark_title(&self, url: &Url) -> Option<&str> {
        self.bookmarks
            .iter()
            .find(|b| &b.url == url)
            .map(|b| b.title.trim())
            .filter(|t| !t.is_empty())
    }

    fn rename_suggestions(&self, item: SidebarItem) -> Vec<(String, bool)> {
        match item {
            SidebarItem::Session(id) => {
                let (Some(tree), Some(ctx)) =
                    (self.forest.tree(id), self.forest.tree_naming_context(id))
                else {
                    return Vec::new();
                };
                let bookmark = self
                    .bookmark_title(&ctx.root.url)
                    .or_else(|| self.bookmark_title(&ctx.last_visit.url));
                let mut chips = Vec::new();
                if tree.custom_name {
                    let auto = canopy::naming::name_tree(&ctx);
                    if !auto.is_empty() && !auto.eq_ignore_ascii_case(&tree.title) {
                        chips.push((auto, true));
                    }
                }
                for suggestion in canopy::naming::tree_name_suggestions(&ctx, bookmark, &tree.title)
                {
                    if chips.len() >= 4 {
                        break;
                    }
                    if !chips
                        .iter()
                        .any(|(existing, _)| existing.eq_ignore_ascii_case(&suggestion))
                    {
                        chips.push((suggestion, false));
                    }
                }
                chips
            }
            SidebarItem::Page(id) => {
                let Some(visit) = self.forest.visit(id) else {
                    return Vec::new();
                };
                let current = self.page_label(id);
                let bookmark = self.bookmark_title(&visit.url);
                let mut chips = Vec::new();
                if self.organization.label(id).is_some() {
                    let auto = short_name(&self.forest, id);
                    if !auto.is_empty() && !auto.eq_ignore_ascii_case(&current) {
                        chips.push((auto, true));
                    }
                }
                for suggestion in
                    canopy::naming::page_name_suggestions(&self.forest, id, bookmark, &current)
                {
                    if chips.len() >= 3 {
                        break;
                    }
                    if !chips
                        .iter()
                        .any(|(existing, _)| existing.eq_ignore_ascii_case(&suggestion))
                    {
                        chips.push((suggestion, false));
                    }
                }
                chips
            }
        }
    }

    fn rename_chips(
        &self,
        item: SidebarItem,
        left_pad: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let chips = self.rename_suggestions(item);
        if chips.is_empty() {
            return None;
        }
        let c = colors(cx);
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .pl(px(left_pad))
                .pr(px(6.))
                .pt(px(2.))
                .pb(px(6.))
                .children(chips.into_iter().enumerate().map(|(i, (name, reset))| {
                    let display = if reset {
                        format!("Auto: {name}")
                    } else {
                        name.clone()
                    };
                    let tip = if reset {
                        format!("Reset to automatic name ({name})")
                    } else {
                        name.clone()
                    };
                    div()
                        .id(("rename-chip", i))
                        .max_w(px(195.))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(5.))
                        .bg(rgb(c.tile))
                        .border_1()
                        .border_color(rgb(c.border))
                        .text_size(px(11.))
                        .text_color(rgb(c.muted))
                        .truncate()
                        .cursor_pointer()
                        .hover(|d| {
                            d.bg(rgb(c.hover))
                                .text_color(rgb(c.ink))
                                .border_color(rgb(c.green))
                        })
                        .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
                        .child(display)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            s.apply_rename_suggestion(item, name.clone(), reset, cx);
                        }))
                })),
        )
    }

    pub(in crate::app) fn organize(
        &mut self,
        undo: Option<&'static str>,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Organization),
    ) {
        let mut next = self.organization.clone();
        apply(&mut next);
        self.save_organization(next, undo, cx);
    }

    pub(in crate::app) fn save_organization(
        &mut self,
        mut next: Organization,
        undo: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        next.closed.clone_from(&self.organization.closed);
        if let Err(e) = next.save(&self.dir) {
            self.notice(format!("Could not save sidebar changes. {e}"));
        } else {
            let old = std::mem::replace(&mut self.organization, next);
            self.organization_notice(undo, old, cx);
            self.rebuild_column();
            if let Mode::Row { id, .. } = self.mode
                && !self.column.rows.iter().any(|r| r.id == id)
            {
                self.mode = Mode::Read;
            }
        }
        cx.notify();
    }

    pub(in crate::app) fn hide_item(&mut self, id: VisitId, how: Hide, cx: &mut Context<Self>) {
        let message = match how {
            Hide::Page => "Page hidden",
            Hide::Branch => "Branch hidden",
        };
        self.organize(Some(message), cx, |o| o.hide(id, how));
    }

    fn inline_name(&self, input: &Address, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        row()
            .id("rename")
            .h(px(28.))
            .flex_1()
            .min_w_0()
            .mx(px(3.))
            .px(px(6.))
            .rounded(px(5.))
            .bg(rgb(c.bg))
            .border_1()
            .border_color(rgb(c.green))
            .child(editor(input, "Use original name", cx))
    }

    fn close_item(&mut self, item: SidebarItem, cx: &mut Context<Self>) {
        self.pending_page = None;
        if matches!(self.mode, Mode::Tab(_) | Mode::Row { .. }) {
            self.mode = Mode::Read;
        }
        let change = match item {
            SidebarItem::Session(id) => Change::Close(id),
            SidebarItem::Page(id) => Change::ClosePage(id),
        };
        self.change(change, cx);
    }

    fn row_actions(
        &self,
        view: Stateful<Div>,
        item: SidebarItem,
        summary: Option<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, tip) = match item {
            SidebarItem::Session(id) => (format!("close-session-{}", id.root()), "Close session"),
            SidebarItem::Page(id) => (format!("close-page-{id}"), "Close page"),
        };
        let c = colors(cx);
        let close = button(id, cx, move |s, cx| s.close_item(item, cx))
            .group("close-item")
            .w(px(ACTION_WIDTH))
            .h(px(26.))
            .flex_shrink_0()
            .justify_center()
            .tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    cx.stop_propagation();
                    s.pending_page = None;
                }),
            )
            .child(
                icon("close", 15., c.muted)
                    .group_hover("close-item", |s| s.text_color(rgb(c.danger))),
            );
        let keyboard = match self.mode {
            Mode::Tab(id) => item == SidebarItem::Session(id),
            Mode::Row { id, .. } => item == SidebarItem::Page(id),
            _ => false,
        };
        let menu = !self.mode.overlay();
        let actions = row()
            .flex_shrink_0()
            .gap(px(ACTION_GAP))
            .child(close)
            .when(menu, |r| r.child(self.more(item, cx)));
        // Counts and pane labels share the space with the controls. Keep the hit
        // targets in place even when a click arrives in the same frame as hover.
        let end = match summary {
            Some(info) if !keyboard => row()
                .relative()
                .justify_end()
                .flex_shrink_0()
                .min_w(px(if menu {
                    2. * ACTION_WIDTH + ACTION_GAP
                } else {
                    ACTION_WIDTH
                }))
                .h(px(26.))
                .child(
                    info.pr(px(5.))
                        .group_hover("sidebar-row", |s| s.opacity(0.)),
                )
                .child(
                    actions
                        .absolute()
                        .right_0()
                        .opacity(0.)
                        .group_hover("sidebar-row", |s| s.opacity(1.)),
                ),
            Some(info) => row().flex_shrink_0().gap_1().child(info).child(actions),
            None => actions,
        };
        view.on_aux_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
            if e.is_middle_click() {
                cx.stop_propagation();
                s.close_item(item, cx);
            }
        }))
        .child(end)
    }

    fn more(&self, item: SidebarItem, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        let id = match item {
            SidebarItem::Session(id) => format!("session-menu-{}", id.root()),
            SidebarItem::Page(id) => format!("page-menu-{id}"),
        };
        row()
            .id(id)
            .w(px(ACTION_WIDTH))
            .h(px(26.))
            .rounded(px(5.))
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .hover(|d| d.bg(rgb(c.border)))
            .child(icon("more", 16., c.muted))
            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                cx.stop_propagation();
                match item {
                    SidebarItem::Session(id) => s.session_menu(id, e.position(), cx),
                    SidebarItem::Page(id) => s.sidebar_menu(id, e.position(), cx),
                }
            }))
    }

    fn favorites_row(&self, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let items = self.favorites.items();
        let overflow = items.len() > 4;
        let active = self.active().map(|tree| tree.id);
        let strip = row()
            .id("favorites")
            .flex_1()
            .min_w_0()
            .h(px(38.))
            .gap(px(6.))
            .overflow_x_scroll()
            .track_scroll(&self.favorites_scroll)
            .children(items.iter().enumerate().map(|(i, favorite)| {
                let selected = favorite
                    .session(&self.forest)
                    .is_some_and(|t| Some(t.id) == active);
                let home = favorite.home.clone();
                let menu_home = home.clone();
                button(("favorite", i), cx, move |s, cx| {
                    s.open_favorite(&home, FavoriteIntent::Resume, cx);
                })
                .w(px(56.))
                .h(px(38.))
                .flex_shrink_0()
                .justify_center()
                .rounded(px(9.))
                .bg(rgb(if selected { c.active } else { c.tile }))
                .border_1()
                .border_color(rgb(if selected { c.green } else { c.border }))
                .child(self.site_icon(&favorite.home, 20., cx))
                .when(self.menu.is_none(), |tile| {
                    let tip = format!("{}\n{}", favorite.title, favorite.home);
                    tile.tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
                })
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        s.favorite_menu(&menu_home, e.position, cx)
                    }),
                )
            }));
        let arrow = |id, icon_name, dx, cx: &mut Context<Self>| {
            button(id, cx, move |s, cx| {
                let mut offset = s.favorites_scroll.offset();
                offset.x += px(dx);
                s.favorites_scroll.set_offset(offset);
                cx.notify();
            })
            .w(px(25.))
            .h(px(38.))
            .justify_center()
            .child(icon(icon_name, 16., c.muted))
        };
        row()
            .flex_shrink_0()
            .mt(px(10.))
            .mx(px(10.))
            .gap(px(6.))
            .when(overflow, |r| {
                r.child(arrow("earlier-favorites", "back", 62., cx))
            })
            .child(strip)
            .when(overflow, |r| {
                r.child(arrow("later-favorites", "forward", -62., cx))
            })
    }

    pub(in crate::app) fn rail(&self, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let tabs = self.forest.tabs();
        let active = self.active().map(|t| t.id);
        let simple = self.mode.overlay();
        let mut list = div()
            .id("sessions")
            .flex_1()
            .min_h_0()
            .mx(px(8.))
            .overflow_y_scroll()
            .track_scroll(&self.sidebar_scroll);
        for session in tabs {
            let expanded = Some(session.id) == active && !simple;
            list = list.child(self.session_row(session, expanded, cx));
            if expanded {
                let tree = session.id;
                let focus = self
                    .map
                    .as_ref()
                    .filter(|m| !m.detached)
                    .and_then(|m| m.origin)
                    .or_else(|| self.focused_page().map(|p| p.id));
                let trail = self.column.trail(focus);
                list = list
                    .children(self.column.rows.iter().zip(trail).map(|(line, guide)| {
                        self.page_row(line, guide, Some(line.id) == focus, cx)
                    }))
                    .child(
                        button("branch", cx, move |s, cx| {
                            s.open(Scope::Branch(tree), false, cx)
                        })
                        .h(px(ROW_HEIGHT))
                        .rounded_none()
                        .border_b_1()
                        .border_color(rgb(c.border))
                        .pl(px(32.))
                        .gap(px(7.))
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child(icon("plus", 14., c.muted))
                        .child("New branch"),
                    );
            }
        }
        let hidden = active.map_or(0, |tree| self.organization.hidden(&self.forest, tree).len());
        stack()
            .h_full()
            .w(px(RAIL))
            .bg(rgb(c.chrome))
            .border_r_1()
            .border_color(rgb(c.border))
            .child(
                row()
                    .h(px(BAR))
                    .flex_shrink_0()
                    .pl(px(14.))
                    .pr(px(8.))
                    .border_b_1()
                    .border_color(rgb(c.border))
                    .gap(px(7.))
                    .child(icon("forest", 21., c.green))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Canopy"),
                    )
                    .child(
                        button("new", cx, |s, cx| {
                            s.open(Scope::Search(PaletteScope::NewTree), false, cx)
                        })
                        .h(px(28.))
                        .px(px(8.))
                        .bg(rgb(c.tile))
                        .border_1()
                        .border_color(rgb(c.border))
                        .text_size(px(12.))
                        .child(icon("plus", 15., c.ink))
                        .child("New session"),
                    )
                    .child(Self::collapse(cx)),
            )
            .when(!self.favorites.items().is_empty(), |rail| {
                rail.child(self.favorites_row(cx))
            })
            .child(
                row()
                    .h(px(34.))
                    .flex_shrink_0()
                    .px(px(14.))
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Sessions"))
                    .child(c.muted().flex_1().child(tabs.len().to_string()))
                    .child(
                        button("sessions-search", cx, |s, cx| {
                            s.open(Scope::Trees, false, cx)
                        })
                        .h(px(25.))
                        .px(px(4.))
                        .child(icon("search", 14., c.muted))
                        .child("Find"),
                    ),
            )
            .child(self.outline_target(list, cx))
            .child(
                row()
                    .h(px(46.))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(rgb(c.border))
                    .px(px(10.))
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .when(!simple && active.is_some(), |r| {
                        r.child(
                            self.hidden_target(
                                button("hidden", cx, Self::hidden_menu)
                                    .h(px(32.))
                                    .flex_1()
                                    .px(px(7.))
                                    .gap(px(7.))
                                    .child(icon("hide", 16., c.muted))
                                    .child("Hidden")
                                    .child(hidden.to_string()),
                                cx,
                            ),
                        )
                    })
                    .child(
                        button("history", cx, |s, cx| s.open(Scope::History, false, cx))
                            .h(px(32.))
                            .px(px(7.))
                            .gap(px(6.))
                            .child(icon("history", 15., c.muted))
                            .child("History"),
                    ),
            )
    }

    fn session_row(
        &self,
        t: &TreeSummary,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let id = t.id;
        let target = SidebarItem::Session(id);
        let active = self.active().is_some_and(|t| t.id == id);
        let page = self.main_visit(t);
        let image = self
            .forest
            .visit(id.root())
            .and_then(|root| self.site_image(&root.url, 20.));
        let tint = if active { c.ink } else { c.site(&t.root_host) };
        let mut head = row()
            .id(format!("session-{}", id.root()))
            .group("sidebar-row")
            .h(px(SESSION_HEIGHT))
            .rounded(px(8.))
            .pl(px(7.))
            .pr(px(3.))
            .gap(px(7.))
            .when(expanded, |r| {
                r.rounded_none().border_t_1().border_color(rgb(c.border))
            })
            .when(active, |r| r.text_color(rgb(c.ink)))
            .when(active && !expanded, |r| r.bg(rgb(c.active)))
            .when(matches!(self.mode,Mode::Tab(v) if v==id), |r| {
                r.border_1().border_color(rgb(c.green))
            })
            .child(
                row()
                    .size(px(22.))
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .justify_center()
                    .map(|tile| match image {
                        Some(image) => tile.child(image),
                        None => tile
                            .bg(if active {
                                rgb(c.green)
                            } else {
                                rgb(tint).alpha(theme::SITE_TINT)
                            })
                            .child(icon("session", 16., if active { c.bg } else { tint })),
                    }),
            );
        if let Mode::Rename(item, input) = &self.mode
            && *item == target
        {
            let mut box_view = stack()
                .id(format!("rename-session-{}", id.root()))
                .child(head.child(self.inline_name(input, cx)))
                .on_mouse_down_out(cx.listener(|s, _, _, cx| s.finish_rename(cx)));
            if let Some(chips) = self.rename_chips(target, 30., cx) {
                box_view = box_view.child(chips);
            }
            return box_view;
        }
        head = head
            .cursor_pointer()
            .hover(|r| r.bg(rgb(c.hover)))
            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                if e.click_count() == 2 && !s.mode.overlay() {
                    s.rename_sidebar(target, cx);
                } else if active && s.error.is_none() && s.document.is_some() {
                    if s.map_in(false) {
                        s.close_map(cx)
                    } else {
                        s.dismiss(cx)
                    }
                } else {
                    s.navigate(Act::Select(page), cx)
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| s.session_menu(id, e.position, cx)),
            )
            .child(
                label(t.title.clone())
                    .flex_1()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .when(
                self.tree
                    .audible
                    .iter()
                    .any(|v| self.forest.tree_of(*v) == Some(id)),
                |r| r.child(icon("speaker", 14., c.voice)),
            )
            .when(self.detached_main(id).is_some(), |r| {
                r.child(icon("pop-out", 14., c.ink))
            })
            .when(expanded && t.place.pinned(), |r| {
                r.child(icon("pinned", 13., c.muted))
            })
            .when(expanded && self.panes.enabled, |r| {
                r.child(Self::map_button(cx).text_size(px(11.5)))
            });
        let summary = (!expanded).then(|| {
            row()
                .gap_2()
                .when(t.place.pinned(), |r| r.child(icon("pinned", 13., c.muted)))
                .child(c.muted().child(t.page_count.to_string()))
        });
        self.row_actions(head, target, summary, cx)
    }

    // Give a second click on the same row time to start editing without opening the page.
    fn page_click(&mut self, id: VisitId, cx: &mut Context<Self>) {
        if let Some((first, _)) = self.pending_page.take()
            && first == id
        {
            return self.rename_sidebar(SidebarItem::Page(id), cx);
        }
        let task = cx.spawn(async move |this, cx| {
            async_io::Timer::after(std::time::Duration::from_millis(230)).await;
            let _ = this.update(cx, |s, cx| {
                s.pending_page = None;
                if !s.mode.overlay() && s.column.rows.iter().any(|r| r.id == id) {
                    s.select_page(id, false, cx);
                }
            });
        });
        self.pending_page = Some((id, task));
        cx.notify();
    }

    fn page_row(
        &self,
        line: &Line,
        trail: Trail,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let id = line.id;
        let item = SidebarItem::Page(id);
        let visit = self.forest.visit(id).unwrap();
        let adding = self.map.as_ref().is_some_and(|m| m.adding)
            || (self.map.is_none() && self.vacant_pane().is_some())
            || matches!(&self.mode, Mode::Find(p) if matches!(p.scope, Scope::Third(_)));
        let keyboard = matches!(self.mode, Mode::Row { id: v, .. } if v == id);
        let occupied = adding && self.pane_label(id).is_some();
        let row = row()
            .id(format!("page-{id}"))
            .group("sidebar-row")
            .h(px(ROW_HEIGHT))
            .pr(px(3.))
            .w_full()
            .gap(px(3.))
            .rounded(px(8.))
            .text_size(px(12.5))
            .when(
                self.pending_page.as_ref().is_some_and(|(v, _)| *v == id),
                |r| r.bg(rgb(c.hover)),
            )
            .when(active, |r| {
                r.bg(rgb(c.active))
                    .text_color(rgb(c.ink))
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(keyboard, |r| r.border_1().border_color(rgb(c.green)));
        if let Mode::Rename(target, input) = &self.mode
            && *target == item
        {
            let mut box_view = stack()
                .id(format!("rename-page-{id}"))
                .child(
                    row.pl(px(8.))
                        .child(self.site_icon(&visit.url, 16., cx))
                        .child(self.inline_name(input, cx)),
                )
                .on_mouse_down_out(cx.listener(|s, _, _, cx| s.finish_rename(cx)));
            if let Some(chips) = self.rename_chips(item, 26., cx) {
                box_view = box_view.child(chips);
            }
            return box_view;
        }
        let mut row = row
            .when(!occupied, |r| {
                r.cursor_pointer()
                    .hover(|r| r.bg(rgb(if active { c.active } else { c.hover })))
            })
            .when(occupied, |r| r.text_color(rgb(c.muted)))
            .when(
                self.pending_page.as_ref().is_some_and(|(v, _)| *v == id),
                |r| r.on_mouse_down_out(cx.listener(|s, _, _, _| s.pending_page = None)),
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                if !adding && s.map.is_none() {
                    s.page_click(id, cx);
                } else if !occupied {
                    s.select_page(id, false, cx)
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| s.sidebar_menu(id, e.position, cx)),
            )
            .child(
                icon("grip", 13., c.muted)
                    .opacity(0.)
                    .group_hover("sidebar-row", |s| s.opacity(1.)),
            )
            .child(branch_guides(line, trail, c))
            .child(if line.has_children {
                button(format!("fold-{id}"), cx, move |s, cx| {
                    s.organize(None, cx, |o| o.toggle_fold(id))
                })
                .w(px(16.))
                .h(px(25.))
                .flex_shrink_0()
                .justify_center()
                .child(icon(
                    if line.folded { "forward" } else { "chevron" },
                    14.,
                    if matches!(trail, Trail::Branch | Trail::End) {
                        c.green
                    } else {
                        c.muted
                    },
                ))
                .into_any_element()
            } else {
                div().w(px(16.)).flex_shrink_0().into_any_element()
            })
            .child(self.site_icon(&visit.url, 16., cx))
            .when(self.forest.is_waiting(id), |r| {
                r.child(div().rounded_full().bg(rgb(c.waiting)).size(px(5.)))
            })
            .child(label(self.page_label(id)).ml(px(3.)).flex_1())
            .when(!line.skipped.is_empty(), |r| {
                r.child(
                    button(format!("trail-{id}"), cx, move |s, cx| {
                        s.reveal_path(id, cx)
                    })
                    .px(px(3.))
                    .text_size(px(11.))
                    .text_color(rgb(c.muted))
                    .child(format!("+{}", line.skipped.len())),
                )
            });
        let summary = super::row()
            .gap(px(3.))
            .when_some(
                self.pane_label(id)
                    .or_else(|| (active && self.panes.enabled).then_some("1")),
                |r, side| {
                    r.when(occupied, |r| {
                        r.child(c.muted().text_size(px(11.)).child("Open"))
                    })
                    .child(if matches!(side, "1" | "2" | "3") {
                        pane_number(side, active, cx)
                    } else {
                        c.muted().child(side)
                    })
                },
            )
            .when(self.tree.audible.contains(&id), |r| {
                r.child(icon("speaker", 14., c.voice))
            })
            .when(self.forest.standing(id) == Some(Standing::Pinned), |r| {
                r.child(icon("pinned", 12., c.muted))
            })
            .when(line.folded, |r| {
                r.child(c.muted().child(line.descendants.to_string()))
            });
        row = self.row_actions(row, item, Some(summary), cx);
        if !adding {
            row = self.draggable_row(row, id, cx);
        }
        row
    }
}
