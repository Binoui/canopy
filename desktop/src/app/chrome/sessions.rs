use super::*;
use crate::app::column::Hide;
use branches::Routes;
use canopy::layout::{Entry, Group};
use gpui::{
    AnimationExt, AnimationPhase, ClickEvent, SpringAnimation, SpringConfig, Transformation,
    radians,
};

mod branches;

const ROW_HEIGHT: f32 = 32.;
const ACTION_WIDTH: f32 = 23.;
const ACTION_GAP: f32 = 3.;

pub(super) fn spring(target: impl Into<AnimationPhase>) -> SpringAnimation<AnimationPhase> {
    SpringAnimation::new(SpringConfig::new(900., 60., 1.)).to(target.into())
}

fn control_opacity(t: AnimationPhase) -> f32 {
    t.interpolate_between_clamped(0.42..=0.94, 0., 1.)
}

fn disclosure(folded: bool, size: f32, color: u32) -> impl IntoElement {
    icon("forward", size, color).with_spring("disclosure", spring(!folded), |icon, phase| {
        icon.with_transformation(Transformation::rotate(radians(
            phase.0 * std::f32::consts::FRAC_PI_2,
        )))
    })
}

#[derive(gpui::IntoElement)]
struct RailBody(gpui::Entity<Shell>);

impl RenderOnce for RailBody {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.0.update(cx, |shell, cx| shell.rail(window, cx))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum SidebarItem {
    Tree(TreeId),
    Page(VisitId),
}

pub(in crate::app) enum RailRow {
    Group(Group),
    Page(PageRow),
    Hidden(TreeId),
    AddBranch(TreeId),
    Draft(TreeId),
}

impl RailRow {
    pub(in crate::app) fn tree(&self) -> TreeId {
        match self {
            Self::Group(group) => group.trees[0],
            Self::Page(page) => page.tree,
            Self::Hidden(tree) | Self::AddBranch(tree) | Self::Draft(tree) => *tree,
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::app) struct PageRow {
    pub(in crate::app) tree: TreeId,
    pub(in crate::app) id: VisitId,
    index: usize,
    count: usize,
    folded: bool,
    grouped: bool,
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

    pub(super) fn tab_title(&self, tree: &TreeSummary, id: VisitId) -> String {
        if let Some(name) = self.organization.label(id) {
            return name.to_owned();
        }
        if tree.custom_name {
            return tree.title.clone();
        }
        let visit = self.forest.visit(id).unwrap();
        canopy::naming::page_name(&visit.title, &visit.url)
    }

    pub(in crate::app) fn ordered_trees(&self) -> Vec<TreeId> {
        self.organization
            .layout
            .rows(&self.forest)
            .into_iter()
            .flat_map(|entry| match entry {
                Entry::Tree(tree) => vec![tree],
                Entry::Group(group) => group.trees,
            })
            .collect()
    }

    fn group_destination(&self, group: &Group) -> TreeId {
        let active = self.active().map(|t| t.id);
        group
            .trees
            .iter()
            .filter_map(|&id| self.forest.tree(id))
            .max_by_key(|t| (Some(t.id) == active, t.last_event_at))
            .unwrap()
            .id
    }

    pub(in crate::app) fn rail_rows(&self) -> Vec<RailRow> {
        let mut rows = vec![];
        let launch = self.mode.launch_scope();
        for entry in self.organization.layout.rows(&self.forest) {
            let mut destination = None;
            let trees = match entry {
                Entry::Tree(id) => vec![id],
                Entry::Group(mut group) => {
                    if matches!(launch, Some(Scope::Branch(id) | Scope::InSession(id)) if group.trees.contains(&id))
                    {
                        group.folded = false;
                    }
                    let folded = group.folded;
                    let trees = group.trees.clone();
                    destination = Some(self.group_destination(&group));
                    rows.push(RailRow::Group(group));
                    if folded {
                        continue;
                    }
                    trees
                }
            };
            for tree in trees {
                let count = self.organization.visible_tabs(tree).count();
                if count == 0 {
                    rows.push(RailRow::Hidden(tree));
                    continue;
                }
                let folded = count > 1 && self.organization.folded(tree);
                let limit = if folded { 1 } else { count };
                for (index, id) in self.organization.visible_tabs(tree).take(limit).enumerate() {
                    let id = if folded {
                        self.folded_page(tree).unwrap_or(id)
                    } else {
                        id
                    };
                    rows.push(RailRow::Page(PageRow {
                        tree,
                        id,
                        index,
                        count,
                        folded,
                        grouped: destination.is_some(),
                    }));
                }
                if launch == Some(Scope::Branch(tree)) {
                    rows.push(RailRow::Draft(tree));
                }
            }
            if let Some(tree) = destination {
                if let Some(Scope::InSession(id)) = launch
                    && self
                        .organization
                        .layout
                        .group(tree)
                        .is_some_and(|g| g.trees.contains(&id))
                {
                    rows.push(RailRow::Draft(tree));
                }
                rows.push(RailRow::AddBranch(tree));
            }
        }
        rows
    }

    fn folded_page(&self, tree: TreeId) -> Option<VisitId> {
        let resume = self.main_visit(self.forest.tree(tree)?);
        self.organization
            .visible_tabs(tree)
            .find(|&id| id == resume)
            .or_else(|| self.organization.visible_tabs(tree).next())
    }

    pub(in crate::app) fn visible_page(&self, id: VisitId) -> Option<(TreeId, usize)> {
        let tree = self.forest.tree_of(id)?;
        let index = self.organization.visible_tabs(tree).position(|v| v == id)?;
        if self
            .organization
            .layout
            .group(tree)
            .is_some_and(|g| g.folded)
            || (self.organization.folded(tree) && self.folded_page(tree) != Some(id))
        {
            return None;
        }
        Some((tree, index))
    }

    pub(in crate::app) fn scroll_to_page(&self, tree: TreeId, i: usize) {
        if let Some(position) = self.rail_rows().iter().position(|row| match row {
            RailRow::Group(group) => group.folded && group.trees.contains(&tree),
            RailRow::Page(page) => page.tree == tree && (page.index == i || page.folded),
            RailRow::Hidden(id) => *id == tree,
            RailRow::AddBranch(_) | RailRow::Draft(_) => false,
        }) {
            self.sidebar_scroll.scroll_to_item(position);
        }
    }

    pub(in crate::app) fn scroll_to_tree(&self, tree: TreeId) {
        self.scroll_to_page(tree, 0);
    }

    pub(in crate::app) fn rename_sidebar(&mut self, item: SidebarItem, cx: &mut Context<Self>) {
        let name = match item {
            SidebarItem::Tree(id) => {
                if self.organization.layout.group(id).is_some_and(|g| g.folded) {
                    self.organization.layout.reveal(id);
                    self.save_sidebar();
                }
                let Some(t) = self.forest.tree(id) else {
                    return;
                };
                self.scroll_to_tree(id);
                t.title.clone()
            }
            SidebarItem::Page(id) => {
                let Some((tree, index)) = self.visible_page(id) else {
                    return self.notice("Show this page in the sidebar to rename it.".into());
                };
                self.scroll_to_page(tree, index);
                self.page_label(id)
            }
        };
        self.pending_page = None;
        self.collapsed = false;
        self.mode = Mode::Rename(item, Address::selected(name));
        cx.notify();
    }

    pub(in crate::app) fn move_tree(
        &mut self,
        tree: TreeId,
        destination: Option<TreeId>,
        cx: &mut Context<Self>,
    ) {
        self.organize(
            Some(if destination.is_some() {
                "Moved to session"
            } else {
                "Removed from session"
            }),
            cx,
            |o| {
                o.layout.move_to(tree, destination);
                o.layout.reveal(tree);
            },
        );
    }

    pub(in crate::app) fn group_tree(&mut self, tree: TreeId, cx: &mut Context<Self>) {
        self.organize(Some("Session created"), cx, |o| {
            o.layout.create(&[tree], o.layout.new_title());
        });
        self.rename_group(tree, cx);
    }

    pub(super) fn rename_group(&mut self, member: TreeId, cx: &mut Context<Self>) {
        let Some(group) = self.organization.layout.group(member) else {
            return;
        };
        self.pending_page = None;
        self.map = None;
        self.mode = Mode::RenameSession(member, Address::selected(group.title.clone()));
        if let Some(index) = self
            .rail_rows()
            .iter()
            .position(|row| matches!(row, RailRow::Group(g) if g.trees.contains(&member)))
        {
            self.sidebar_scroll.scroll_to_item(index);
        }
        cx.notify();
    }

    pub(in crate::app) fn finish_rename(&mut self, cx: &mut Context<Self>) {
        if let Mode::RenameSession(id, input) = &self.mode {
            let id = *id;
            let name = input.text().trim().to_owned();
            self.mode = Mode::Read;
            if !name.is_empty()
                && self
                    .organization
                    .layout
                    .group(id)
                    .is_some_and(|g| g.title != name)
            {
                self.organize(Some("Session renamed"), cx, |o| o.layout.rename(id, name));
            }
            cx.notify();
            return;
        }
        let Mode::Rename(item, input) = &self.mode else {
            return;
        };
        let item = *item;
        let name = input.text().trim().to_owned();
        self.mode = Mode::Read;
        match item {
            SidebarItem::Tree(id) => {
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
            SidebarItem::Tree(id) => {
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
            SidebarItem::Tree(id) => {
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

    pub(in crate::app) fn move_branch(
        &mut self,
        page: VisitId,
        to: Option<TreeId>,
        beside: Option<(VisitId, column::DropAt)>,
        cx: &mut Context<Self>,
    ) {
        let previous = self.organization.clone();
        let result =
            self.tree
                .move_branch(&self.forest, &mut self.organization, &self.panes, page, to);
        match result {
            Ok(Some(moved)) => {
                if let Err(error) = self.apply_refresh(cx) {
                    self.failure(error.to_string(), cx);
                    return;
                }
                if let (Some(tree), Some((row, at))) = (to, beside) {
                    self.organization.position_branch(
                        tree,
                        previous.tabs(moved.receipt.source()),
                        row,
                        at,
                    );
                    self.save_sidebar();
                    self.rebuild_column();
                }
                let message = if to.is_some() {
                    "Branch moved"
                } else {
                    "Branch detached"
                };
                self.organization_notice(Some(message), previous, Some(moved), cx);
            }
            Ok(None) => return,
            Err(error) => self.notice(error.to_string()),
        }
        cx.notify();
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
        if let Err(e) = next
            .save(&self.dir)
            .and_then(|()| self.update_sessions(&next.layout))
        {
            self.notice(format!("Could not save sidebar changes. {e}"));
        } else {
            let old = std::mem::replace(&mut self.organization, next);
            self.organization_notice(undo, old, None, cx);
            self.rebuild_column();
            if let Mode::Row { id, .. } = self.mode
                && !self.column.rows.contains(&id)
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

    pub(super) fn close_item(&mut self, item: SidebarItem, cx: &mut Context<Self>) {
        self.pending_page = None;
        if matches!(self.mode, Mode::Tab(_) | Mode::Row { .. }) {
            self.mode = Mode::Read;
        }
        let change = match item {
            SidebarItem::Tree(id) => Change::Close(id),
            SidebarItem::Page(id) => Change::ClosePage(id),
        };
        self.change(change, cx);
    }

    fn row_actions(
        &self,
        view: Stateful<Div>,
        item: SidebarItem,
        summary: Div,
        hovered: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, tip) = match item {
            SidebarItem::Tree(id) => (format!("close-tree-{}", id.root()), "Close tree"),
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
            Mode::Tab(id) => item == SidebarItem::Tree(id),
            Mode::Row { id, .. } => item == SidebarItem::Page(id),
            _ => false,
        };
        let menu = !self.mode.overlay();
        let actions = row()
            .flex_shrink_0()
            .gap(px(ACTION_GAP))
            .when(menu, |r| r.child(self.more(item, cx)))
            .child(close);
        // Counts and pane labels share the space with the controls. Keep the hit
        // targets in place even when a click arrives in the same frame as hover.
        let end = if keyboard {
            row()
                .flex_shrink_0()
                .gap_1()
                .child(summary)
                .child(actions)
                .into_any_element()
        } else {
            row()
                .relative()
                .justify_end()
                .flex_shrink_0()
                .min_w(px(2. * ACTION_WIDTH + ACTION_GAP))
                .h(px(26.))
                .with_spring("actions", spring(hovered), move |d, t| {
                    let opacity = control_opacity(t);
                    d.child(summary.pr(px(5.)).opacity(1. - opacity))
                        .child(actions.absolute().right_0().opacity(opacity))
                })
                .into_any_element()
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
            SidebarItem::Tree(id) => format!("tree-menu-{}", id.root()),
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
                    SidebarItem::Tree(id) => s.tree_menu(id, e.position(), cx),
                    SidebarItem::Page(id) => s.sidebar_menu(id, e.position(), cx),
                }
            }))
    }

    fn favorites_row(&self, active: Option<TreeId>, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let items = self.favorites.items();
        let overflow = items.len() > 4;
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

    pub(in crate::app) fn sidebar_bounds(&self, index: usize) -> Option<Bounds<Pixels>> {
        let mut bounds = self.sidebar_scroll.bounds_for_item(index)?;
        bounds.origin += self.sidebar_scroll.offset();
        Some(bounds)
    }

    pub(in crate::app) fn sidebar_hit(
        &self,
        pointer: Point<Pixels>,
    ) -> Option<(usize, Bounds<Pixels>)> {
        let scroll = &self.sidebar_scroll;
        if !scroll.bounds().contains(&pointer) {
            return None;
        }
        (scroll.top_item()..=scroll.bottom_item()).find_map(|i| {
            let bounds = self.sidebar_bounds(i)?;
            bounds.contains(&pointer).then_some((i, bounds))
        })
    }

    pub(in crate::app) fn rail_panel(visible: bool, cx: &Context<Self>) -> impl IntoElement {
        let shell = cx.entity();
        let slide = SpringAnimation::new(SpringConfig::new(1600., 80., 1.)).to(visible);
        div()
            .absolute()
            .top_0()
            .h_full()
            .with_spring("rail-panel", slide, move |panel, phase| {
                panel.when(phase.0 > 0., |panel| {
                    panel
                        .left(px((phase.0 - 1.) * RAIL))
                        .w(px(RAIL))
                        .occlude()
                        .child(RailBody(shell))
                })
            })
    }

    fn rail(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let active = self.active().map(|t| t.id);
        let focus = self
            .map
            .as_ref()
            .filter(|m| !m.detached)
            .and_then(|m| m.origin)
            .or_else(|| self.focused_page().map(|p| p.id));
        let launch = self.mode.launch_scope();
        let rows = self.rail_rows();
        let (cue, cut) = self.rail_feedback(&rows, window, cx);
        let show_selection = !matches!(
            launch,
            Some(Scope::Branch(_) | Scope::InSession(_) | Scope::NewSession)
        );
        let routes = self.routes(&rows, focus.filter(|_| show_selection), cue, window, cx);
        let draft = |indent: f32, cx: &mut Context<Self>| {
            row()
                .id("draft-page")
                .rounded(px(8.))
                .h(px(ROW_HEIGHT))
                .pl(px(indent))
                .pr(px(6.))
                .gap(px(7.))
                .bg(rgb(c.active))
                .text_color(rgb(c.ink))
                .child(icon("file", 15., c.ink))
                .child(div().flex_1().child("New page"))
                .child(
                    button("close-draft", cx, Self::dismiss)
                        .size(px(22.))
                        .justify_center()
                        .child(icon("close", 14., c.muted)),
                )
        };
        let list = div()
            .id("sessions")
            .flex_1()
            .min_h_0()
            .mx(px(8.))
            .overflow_y_scroll()
            .track_scroll(&self.sidebar_scroll)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, e: &MouseDownEvent, _, cx| {
                    s.rail_menu(e.position, cx);
                }),
            )
            .children(rows.into_iter().enumerate().map(|(index, entry)| {
                let add_branch = matches!(entry, RailRow::AddBranch(_));
                let page = match &entry {
                    RailRow::Page(page) => Some(*page),
                    _ => None,
                };
                let row = match entry {
                    RailRow::Group(group) => self.group_row(group, active, cx),
                    RailRow::Draft(tree) => draft(
                        if matches!(launch, Some(Scope::InSession(_))) {
                            40.
                        } else if self.organization.layout.group(tree).is_some() {
                            60.
                        } else {
                            42.
                        },
                        cx,
                    ),
                    RailRow::AddBranch(tree) => {
                        let tip =
                            format!("New branch in {}", self.forest.tree(tree).unwrap().title);
                        button(format!("branch-in-{}", tree.root()), cx, move |s, cx| {
                            s.open(Scope::Branch(tree), false, cx);
                        })
                        .h(px(ROW_HEIGHT))
                        .pl(px(24.))
                        .bg(rgb(c.tile))
                        .rounded_t_none()
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child(icon("plus", 15., c.muted))
                        .child("New branch")
                        .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
                    }
                    RailRow::Hidden(tree) => {
                        let t = self.forest.tree(tree).unwrap();
                        let page = self.main_visit(t);
                        button(format!("hidden-{}", tree.root()), cx, move |s, cx| {
                            if active == Some(tree) {
                                s.hidden_menu(cx)
                            } else {
                                s.navigate(Act::Select(page), cx)
                            }
                        })
                        .h(px(ROW_HEIGHT))
                        .pl(px(10.))
                        .text_color(rgb(c.muted))
                        .child(icon("hide", 15., c.muted))
                        .child(label(t.title.clone()))
                    }
                    RailRow::Page(page) => {
                        let page = cue.project_page(index, page);
                        let selected = show_selection
                            && (Some(page.id) == focus
                                || (page.folded && active == Some(page.tree)));
                        self.page_row(page, routes, selected, cx)
                            .when(cut == Some(page.id), |r| {
                                r.child(branches::cut_branch(page, selected, c))
                            })
                    }
                };
                cue.slot(index, row, page, c)
                    .when(add_branch, |r| r.mb(px(5.)))
            }))
            .when(launch == Some(Scope::NewSession), |list| {
                list.child(
                    stack()
                        .bg(rgb(c.tile))
                        .rounded(px(8.))
                        .child(
                            row()
                                .h(px(36.))
                                .pl(px(8.))
                                .gap(px(5.))
                                .child(icon("folder", 17., c.green))
                                .child(self.organization.layout.new_title()),
                        )
                        .child(draft(40., cx)),
                )
            });
        let new_tree = button("new", cx, |s, cx| {
            s.open(Scope::Search(PaletteScope::NewTree), false, cx)
        })
        .h(px(36.))
        .px(px(11.))
        .gap(px(8.))
        .bg(rgb(c.tile))
        .when(launch == Some(Scope::Search(PaletteScope::NewTree)), |r| {
            r.bg(rgb(c.active))
        })
        .text_color(rgb(c.ink))
        .child(icon("plus", 16., c.green))
        .child(
            div()
                .flex_1()
                .font_weight(FontWeight::MEDIUM)
                .child("New tree"),
        )
        .child(c.shortcut("Ctrl N"));
        let new_session = button("new-session", cx, |s, cx| {
            s.open(Scope::NewSession, false, cx)
        })
        .h(px(32.))
        .flex_1()
        .px(px(6.))
        .gap(px(6.))
        .when(launch == Some(Scope::NewSession), |r| {
            r.bg(rgb(c.active)).text_color(rgb(c.ink))
        })
        .child(icon("folder", 16., c.muted))
        .child("New session");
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
                    .gap(px(7.))
                    .child(icon("sapling", 22., c.green))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Canopy"),
                    )
                    .child(
                        button("sessions-search", cx, |s, cx| {
                            s.open(Scope::Trees, false, cx)
                        })
                        .h(px(25.))
                        .px(px(5.))
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child(icon("search", 14., c.muted))
                        .child("Find"),
                    )
                    .child(Self::collapse(cx)),
            )
            .when(!self.favorites.items().is_empty(), |r| {
                r.child(self.favorites_row(active, cx))
            })
            .child(
                div()
                    .px(px(9.))
                    .pt(px(4.))
                    .pb(px(10.))
                    .flex_shrink_0()
                    .child(self.session_target(new_tree, false, cx)),
            )
            .child(self.tab_list_target(list, cx))
            .when(!self.mode.overlay() && active.is_some(), |r| {
                r.child(
                    row()
                        .mx(px(10.))
                        .h(px(36.))
                        .flex_shrink_0()
                        .gap(px(5.))
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child(
                            self.hidden_target(
                                button("hidden", cx, Self::hidden_menu)
                                    .h(px(30.))
                                    .flex_1()
                                    .px(px(6.))
                                    .child(icon("hide", 15., c.muted))
                                    .child("Hidden")
                                    .child(hidden.to_string()),
                                cx,
                            ),
                        )
                        .child(Self::map_button(cx)),
                )
            })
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
                    .child(self.session_target(new_session, true, cx))
                    .child(
                        button("history", cx, |s, cx| s.open(Scope::History, false, cx))
                            .h(px(32.))
                            .px(px(7.))
                            .child(icon("history", 15., c.muted))
                            .child("History"),
                    ),
            )
    }

    fn group_row(
        &self,
        group: Group,
        active: Option<TreeId>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let member = group.trees[0];
        let selected = active.is_some_and(|id| group.trees.contains(&id));
        let folded = group.folded;
        if let Mode::RenameSession(id, input) = &self.mode
            && group.trees.contains(id)
        {
            return row()
                .id(format!("edit-group-{}", member.root()))
                .h(px(36.))
                .pl(px(8.))
                .child(icon("folder", 17., c.green))
                .child(self.inline_name(input, cx))
                .on_mouse_down_out(cx.listener(|s, _, _, cx| s.finish_rename(cx)));
        }
        let destination = self.group_destination(&group);
        let resume = self.main_visit(self.forest.tree(destination).unwrap());
        let peek = self.peek(
            group
                .trees
                .iter()
                .map(|&id| self.main_visit(self.forest.tree(id).unwrap())),
        );
        row()
            .id(format!("group-{}", member.root()))
            .h(px(36.))
            .gap(px(4.))
            .pl(px(2.))
            .pr(px(3.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|r| r.bg(rgb(c.hover)))
            .when(selected && folded, |r| r.bg(rgb(c.active)))
            .when(
                folded && matches!(self.mode,Mode::Tab(id) if group.trees.contains(&id)),
                |r| r.border_1().border_color(rgb(c.green)),
            )
            .when(!folded, |r| r.bg(rgb(c.tile)).rounded_b_none())
            .child(
                button(format!("fold-group-{}", member.root()), cx, move |s, cx| {
                    s.organize(None, cx, |o| o.layout.toggle(member));
                })
                .pl(px(5.))
                .pr(px(2.))
                .h(px(28.))
                .min_w_0()
                .child(icon("folder", 17., c.green))
                .child(
                    label(group.title)
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(disclosure(folded, 14., c.muted)),
            )
            .child(div().flex_1())
            .when(folded, |r| {
                r.child(c.muted().child(group.trees.len().to_string()))
                    .tooltip(move |_, cx| cx.new(|_| Tip(peek.clone())).into())
            })
            .when(folded, |r| {
                r.child(
                    button(format!("add-{}", member.root()), cx, move |s, cx| {
                        s.open(Scope::Branch(destination), false, cx);
                    })
                    .size(px(ACTION_WIDTH))
                    .justify_center()
                    .flex_shrink_0()
                    .child(icon("plus", 15., c.green))
                    .tooltip(|_, cx| cx.new(|_| Tip("New branch".into())).into()),
                )
            })
            .child(
                row()
                    .id(format!("group-menu-{}", member.root()))
                    .size(px(23.))
                    .rounded(px(6.))
                    .justify_center()
                    .hover(|r| r.bg(rgb(c.border)))
                    .child(icon("more", 15., c.muted))
                    .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        s.group_menu(destination, e.position(), cx);
                    })),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    s.group_menu(destination, e.position, cx)
                }),
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                if folded {
                    s.organize(None, cx, |o| o.layout.reveal(member));
                }
                if !selected {
                    s.select_page(resume, false, cx)
                } else if s.map_in(false) {
                    s.close_map(cx)
                } else {
                    s.dismiss(cx)
                }
            }))
    }

    fn peek(&self, tabs: impl Iterator<Item = VisitId>) -> String {
        tabs.take(10)
            .map(|id| self.page_label(id))
            .collect::<Vec<_>>()
            .join("\n")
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
                if !s.mode.overlay() && s.visible_page(id).is_some() {
                    s.select_page(id, false, cx);
                }
            });
        });
        self.pending_page = Some((id, task));
        cx.notify();
    }

    fn page_row(
        &self,
        page: PageRow,
        routes: Routes,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let PageRow {
            tree,
            id,
            index,
            count,
            folded,
            grouped,
        } = page;
        let t = self.forest.tree(tree).unwrap();
        let first = index == 0;
        let item = SidebarItem::Page(id);
        let visit = self.forest.visit(id).unwrap();
        let adding = self.map.as_ref().is_some_and(|m| m.adding)
            || (self.map.is_none() && self.vacant_pane().is_some())
            || matches!(&self.mode, Mode::Find(p) if matches!(p.scope, Scope::Third(_)));
        let keyboard = matches!(self.mode, Mode::Row { id: v, .. } if v == id)
            || (first && matches!(self.mode, Mode::Tab(v) if v==tree));
        let occupied = adding && self.pane_label(id).is_some();
        let hovered = routes.hovered(id);
        let fill = if active {
            1.
        } else if hovered && !occupied {
            0.5
        } else {
            0.
        };
        let row = row()
            .id(if first {
                format!("tree-{}", tree.root())
            } else {
                format!("page-{id}")
            })
            .on_hover(|_, window, _| window.refresh())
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
            .when(grouped, |r| r.bg(rgb(c.tile)).rounded_none())
            .when(active, |r| {
                r.rounded(px(8.))
                    .text_color(rgb(c.ink))
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(keyboard, |r| r.border_1().border_color(rgb(c.green)))
            .child(div().absolute().inset_0().rounded(px(8.)).with_spring(
                "fill",
                spring(fill),
                move |d, phase| {
                    if phase.0 == 0. {
                        return d;
                    }
                    if phase.0 == 1. {
                        return d.bg(rgb(c.active));
                    }
                    let hover = rgb(c.hover);
                    let accent = hover.blend(rgb(c.green).alpha(0.09));
                    let tint = |color: gpui::Rgba| {
                        if phase.0 < 0.5 {
                            color.alpha(phase.0 * 2.)
                        } else {
                            phase.interpolate_between(0.5..=1., color, rgb(c.active))
                        }
                    };
                    d.bg(branches::fade(tint(accent), tint(hover)))
                },
            ));
        if let Mode::Rename(target, input) = &self.mode
            && (*target == item || (first && *target == SidebarItem::Tree(tree)))
        {
            let mut box_view = stack()
                .id(format!("rename-page-{id}"))
                .child(
                    row.pl(px(8.))
                        .child(self.visit_icon(visit, 16., cx))
                        .child(self.inline_name(input, cx)),
                )
                .on_mouse_down_out(cx.listener(|s, _, _, cx| s.finish_rename(cx)));
            if let Some(chips) = self.rename_chips(*target, 26., cx) {
                box_view = box_view.child(chips);
            }
            return box_view;
        }
        let mut row = row
            .when(!occupied, |r| r.cursor_pointer())
            .children(
                page.guide(routes)
                    .map(|guide| guide.draw(page.indent(), keyboard, c)),
            )
            .when(occupied, |r| r.text_color(rgb(c.muted)))
            .when(
                self.pending_page.as_ref().is_some_and(|(v, _)| *v == id),
                |r| r.on_mouse_down_out(cx.listener(|s, _, _, _| s.pending_page = None)),
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                if !adding && s.map.is_none() && !s.mode.overlay() {
                    s.page_click(id, cx);
                } else if !occupied {
                    s.select_page(id, false, cx)
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    s.sidebar_menu(id, e.position, cx)
                }),
            )
            .pl(px(2. + page.indent() + if first { 0. } else { 20. }))
            .when(first && count > 1, |r| {
                r.child(
                    button(format!("fold-{}", tree.root()), cx, move |s, cx| {
                        s.pending_page = None;
                        s.organize(None, cx, |o| o.toggle_fold(tree));
                    })
                    .w(px(18.))
                    .h(px(26.))
                    .justify_center()
                    .child(disclosure(folded, 15., c.muted)),
                )
            })
            .when(!first || count == 1, |r| {
                r.child(
                    super::row().w(px(18.)).justify_center().child(
                        icon("grip", 12., c.muted)
                            .when(!first, |i| i.relative().left(px(4.)))
                            .with_spring("grip", spring(hovered), |icon, t| {
                                icon.opacity(control_opacity(t))
                            }),
                    ),
                )
            })
            .when(folded, |r| {
                let peek = self.peek(self.organization.visible_tabs(tree));
                r.tooltip(move |_, cx| cx.new(|_| Tip(peek.clone())).into())
            })
            .child(self.visit_icon(visit, 16., cx))
            .when(self.forest.is_waiting(id), |r| {
                r.child(div().rounded_full().bg(rgb(c.waiting)).size(px(5.)))
            })
            .child(
                label(if first {
                    self.tab_title(t, id)
                } else {
                    self.page_label(id)
                })
                .ml(px(3.))
                .flex_1(),
            );
        let summary = super::row()
            .gap(px(3.))
            .when(folded, |r| r.child(c.muted().child(count.to_string())))
            .when(first && t.place.pinned(), |r| {
                r.child(icon("pinned", 12., c.muted))
            })
            .when(first && self.detached_main(tree).is_some(), |r| {
                r.child(icon("pop-out", 14., c.ink))
            })
            .when_some(self.pane_label(id), |r, side| {
                r.when(occupied, |r| {
                    r.child(c.muted().text_size(px(11.)).child("Open"))
                })
                .child(if matches!(side, "1" | "2" | "3") {
                    pane_number(side, active, cx)
                } else {
                    c.muted().child(side)
                })
            })
            .when(self.tree.audible.contains(&id), |r| {
                r.child(icon("speaker", 14., c.voice))
            })
            .when(self.forest.standing(id) == Some(Standing::Pinned), |r| {
                r.child(icon("pinned", 12., c.muted))
            });
        if first {
            let adding_branch = self.mode.launch_scope() == Some(Scope::Branch(tree));
            let quiet = !adding_branch && !keyboard && self.active().is_none_or(|t| t.id != tree);
            row = row.child(
                button(format!("branch-{}", tree.root()), cx, move |s, cx| {
                    s.open(Scope::Branch(tree), false, cx);
                })
                .size(px(ACTION_WIDTH))
                .flex_shrink_0()
                .justify_center()
                .when(adding_branch, |b| b.bg(rgb(c.active)))
                .child(icon("plus", 15., c.muted).with_spring(
                    "plus",
                    spring(!quiet || hovered),
                    |icon, t| icon.opacity(control_opacity(t)),
                ))
                .tooltip(|_, cx| cx.new(|_| Tip("New branch    Ctrl+T".into())).into()),
            );
        }
        row = self.row_actions(row, item, summary, hovered, cx);
        if !adding {
            row = self.draggable_row(row, id, cx);
        }
        row
    }
}
