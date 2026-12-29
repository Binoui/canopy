use super::*;
use crate::app::{column::Hide, panes::Zones};
use branches::{INDENT, Routes};
use canopy::layout::{Entry, Group};
use gpui::{
    AnimationExt, AnimationPhase, ClickEvent, SpringAnimation, SpringConfig, Transformation,
    radians,
};

mod branches;

const ROW_HEIGHT: f32 = 32.;
const ACTION: f32 = 24.;
/// Where a tree's first page has its icon, and where the pages below it have theirs.
const HEAD: f32 = 23.;
const CHILD: f32 = 37.;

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

/// A button inside a row. Rows are drawn over the shell, so its hover is a step further out.
fn action(
    id: String,
    cx: &mut Context<Shell>,
    run: impl Fn(&mut Shell, Point<Pixels>, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let c = colors(cx);
    row()
        .id(id)
        .size(px(ACTION))
        .flex_shrink_0()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|b| b.bg(rgb(c.border)))
        .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
            cx.stop_propagation();
            run(s, e.position(), cx);
        }))
}

#[derive(gpui::IntoElement)]
struct RailBody(gpui::Entity<Shell>, Pixels);

impl RenderOnce for RailBody {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.0
            .update(cx, |shell, cx| shell.rail(self.1, window, cx))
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
    Draft(TreeId),
}

impl RailRow {
    pub(in crate::app) fn tree(&self) -> TreeId {
        match self {
            Self::Group(group) => group.trees[0],
            Self::Page(page) => page.tree,
            Self::Hidden(tree) | Self::Draft(tree) => *tree,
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
        let reveal = match self.mode {
            Mode::Rename(SidebarItem::Tree(id), _) | Mode::RenameSession(id, _) | Mode::Tab(id) => {
                Some(id)
            }
            _ => match launch {
                Some(Scope::Branch(id) | Scope::InSession(id)) => Some(id),
                _ => None,
            },
        };
        let active = self.active().map(|tree| tree.id);
        for entry in self
            .pins
            .entries(&self.forest, &self.organization.layout, active, reveal)
        {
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
            if let Some(tree) = destination
                && let Some(Scope::InSession(id)) = launch
                && self
                    .organization
                    .layout
                    .group(tree)
                    .is_some_and(|g| g.trees.contains(&id))
            {
                rows.push(RailRow::Draft(tree));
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
            .is_some_and(|g| g.folded && !self.pins.contains(PinScope::Session(g.id)))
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
            RailRow::Draft(_) => false,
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
        if let SidebarItem::Tree(id) = item {
            self.scroll_to_tree(id);
        }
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
                        .rounded(px(6.))
                        .bg(rgb(c.tile))
                        .border_1()
                        .border_color(rgb(c.border))
                        .text_size(px(11.))
                        .text_color(rgb(c.muted))
                        .truncate()
                        .cursor_pointer()
                        .hover(|d| d.text_color(rgb(c.ink)).border_color(rgb(c.green)))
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
                self.organization_notice(Some(message), previous, Some(moved), None, cx);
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

    pub(super) fn group_pinned_trees(
        &mut self,
        source: TreeId,
        target: TreeId,
        cx: &mut Context<Self>,
    ) {
        if self.is_private() {
            return;
        }
        let mut next = self.organization.clone();
        let Some(pins) = self
            .pins
            .group(&self.forest, &mut next.layout, source, target)
        else {
            self.notice(
                "These trees can no longer be grouped. Both must be open and outside a session."
                    .into(),
            );
            cx.notify();
            return;
        };
        self.save_sidebar_edit(next, Some("Session created"), Some(pins), cx);
    }

    pub(in crate::app) fn save_organization(
        &mut self,
        next: Organization,
        undo: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        let pins = self
            .pins
            .after_layout(&self.organization.layout, &next.layout);
        self.save_sidebar_edit(next, undo, pins, cx);
    }

    pub(super) fn save_sidebar_edit(
        &mut self,
        mut next: Organization,
        undo: Option<&'static str>,
        pins: Option<Vec<Pin>>,
        cx: &mut Context<Self>,
    ) {
        let mut previous = None;
        if let (Some(pins), Some(dir)) = (pins, &self.dir) {
            previous = Some(self.pins.items().to_vec());
            if let Err(error) = self.pins.save(dir, pins) {
                self.notice(format!("Could not save pins. {error}"));
                cx.notify();
                return;
            }
        }
        next.closed.clone_from(&self.organization.closed);
        let saved = self.dir.as_ref().map_or(Ok(()), |dir| next.save(dir));
        let wrote_layout = saved.is_ok();
        if let Err(e) = saved.and_then(|()| self.update_sessions(&next.layout)) {
            let mut message = format!("Could not save sidebar changes. {e}");
            if wrote_layout
                && let Some(dir) = &self.dir
                && let Err(error) = self.organization.save(dir)
            {
                message.push_str(&format!(" Could not restore the layout. {error}"));
            }
            if let (Some(pins), Some(dir)) = (previous, &self.dir)
                && let Err(error) = self.pins.save(dir, pins)
            {
                message.push_str(&format!(" Could not restore pins. {error}"));
            }
            self.notice(message);
        } else {
            let old = std::mem::replace(&mut self.organization, next);
            self.organization_notice(undo, old, None, previous, cx);
            self.rebuild_column();
            if matches!(self.mode, Mode::Row { id, .. } if !self.column.rows.contains(&id))
                || matches!(&self.mode, Mode::Pin(key) if self.pins.index(key).is_none())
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
            .h(px(26.))
            .flex_1()
            .min_w_0()
            .ml(px(-1.))
            .mr(px(-5.))
            .px(px(6.))
            .rounded(px(6.))
            .text_color(rgb(c.text))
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

    /// What a row offers under the pointer, over the end of its name. The buttons stay in
    /// place while they are hidden, so a click that arrives with the pointer still lands.
    /// A finger has no pointer to show them first, so it does not get them.
    fn row_actions(
        &self,
        view: Stateful<Div>,
        summary: Div,
        actions: Div,
        shown: bool,
        touch: bool,
        fill: u32,
    ) -> Stateful<Div> {
        const FADE: f32 = 22.;
        let fill = rgb(fill);
        view.child(
            row()
                .flex_shrink_0()
                .with_spring("actions", spring(shown), move |d, t| {
                    let opacity = control_opacity(t);
                    d.child(summary.opacity(1. - opacity)).when(!touch, |d| {
                        d.child(
                            row()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .right_0()
                                .rounded_r(px(8.))
                                .opacity(opacity)
                                .child(
                                    div()
                                        .h_full()
                                        .w(px(FADE))
                                        .bg(branches::fade(fill.alpha(0.), fill)),
                                )
                                .child(actions.h_full().pr(px(5.)).rounded_r(px(8.)).bg(fill)),
                        )
                    })
                }),
        )
    }

    fn close_action(&self, item: SidebarItem, cx: &mut Context<Self>) -> Stateful<Div> {
        let (id, tip) = match item {
            SidebarItem::Tree(id) => (format!("close-tree-{}", id.root()), "Close tree"),
            SidebarItem::Page(id) => (format!("close-page-{id}"), "Close page"),
        };
        let c = colors(cx);
        action(id, cx, move |s, _, cx| s.close_item(item, cx))
            .group("close-item")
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
            )
    }

    fn more(&self, item: SidebarItem, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        let id = match item {
            SidebarItem::Tree(id) => format!("tree-menu-{}", id.root()),
            SidebarItem::Page(id) => format!("page-menu-{id}"),
        };
        action(id, cx, move |s, at, cx| match item {
            SidebarItem::Tree(id) => s.tree_menu(id, at, cx),
            SidebarItem::Page(id) => s.sidebar_menu(id, at, cx),
        })
        .child(icon("more", 16., c.muted))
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

    pub(in crate::app) fn rail_panel(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let width = self.sidebar_width.effective(window.viewport_size().width);
        let visible = !self.collapsed;
        let divider = (visible && !cx.has_active_drag()).then(|| self.sidebar_divider(cx));
        let drop_images = cx.listener(Self::drop_images);
        let shell = cx.entity();
        let slide = SpringAnimation::new(SpringConfig::new(1600., 80., 1.)).to(visible);
        div()
            .absolute()
            .top_0()
            .h_full()
            .with_spring("rail-panel", slide, move |panel, phase| {
                panel.when(phase.0 > 0., |panel| {
                    panel
                        .left(width * (phase.0 - 1.))
                        .w(width)
                        .occlude()
                        .on_drop(drop_images)
                        .child(RailBody(shell, width))
                        .when(phase.0 >= 1., |panel| panel.children(divider))
                })
            })
    }

    fn rail(&self, width: Pixels, window: &Window, cx: &mut Context<Self>) -> Div {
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
                .pr(px(5.))
                .gap(px(8.))
                .bg(rgb(c.here))
                .shadow(c.rest())
                .text_color(rgb(c.ink))
                .font_weight(FontWeight(550.))
                .child(icon("file", 16., c.ink))
                .child(div().flex_1().child("New page"))
                .child(
                    action("close-draft".to_owned(), cx, |s, _, cx| s.dismiss(cx))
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
                let page = match &entry {
                    RailRow::Page(page) => Some(*page),
                    _ => None,
                };
                let row = match entry {
                    RailRow::Group(group) => {
                        self.group_row(group, routes.over(index), routes.touch, active, cx)
                    }
                    RailRow::Draft(tree) => {
                        let grouped = self.organization.layout.group(tree).is_some();
                        let indent = if grouped { INDENT } else { 0. };
                        let within = matches!(launch, Some(Scope::Branch(_)));
                        draft(indent + if within { CHILD } else { HEAD }, cx)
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
                        .pl(px(HEAD))
                        .pr(px(9.))
                        .gap(px(8.))
                        .rounded(px(8.))
                        .text_color(rgb(c.muted))
                        .child(icon("hide", 16., c.faint))
                        .child(label(t.title.clone()))
                    }
                    RailRow::Page(page) => {
                        let page = cue.project_page(index, page);
                        let selected = show_selection
                            && (Some(page.id) == focus
                                || (page.folded && active == Some(page.tree)));
                        self.page_row(page, routes, selected, active == Some(page.tree), cx)
                            .when(cut == Some(page.id), |r| {
                                r.child(branches::cut_branch(page, selected, c))
                            })
                    }
                };
                cue.slot(index, row, page)
            }))
            .when(launch == Some(Scope::NewSession), |list| {
                list.child(
                    row()
                        .h(px(ROW_HEIGHT))
                        .pl(px(24.))
                        .text_size(px(12.))
                        .font_weight(FontWeight(550.))
                        .text_color(rgb(c.muted))
                        .child(self.organization.layout.new_title()),
                )
                .child(draft(INDENT + HEAD, cx))
            });
        let new_tree = tool("new", "plus", "New tree    Ctrl+N", cx, |s, cx| {
            s.open(Scope::Search(PaletteScope::NewTree), false, cx)
        })
        .when(launch == Some(Scope::Search(PaletteScope::NewTree)), |r| {
            r.bg(rgb(c.active))
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|s, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                s.rail_menu(e.position, cx);
            }),
        );
        let hidden = active.map_or(0, |tree| self.organization.hidden(&self.forest, tree).len());
        stack()
            .h_full()
            .w_full()
            .text_size(px(13.))
            .child(
                row()
                    .h(px(BAR))
                    .flex_shrink_0()
                    .px(px(15.))
                    .gap(px(2.))
                    .when_else(cx.has_active_drag() && !self.is_private(),
                        |r| r.child(self.pin_drop_zone(cx)),
                        |r| r.child(mark(20., c)).child(div().flex_1()))
                    .when(!self.is_private(), |r| r.child(tool("pin-bookmarks", "bookmark", "Bookmarks", cx, |s, cx| {
                        s.open_palette(Scope::Search(PaletteScope::NewTree), false, Presentation::AllBookmarks(gpui::UniformListScrollHandle::new()), cx);
                    })))
                    .child(tool(
                        "sessions-search",
                        "search",
                        "Find tabs",
                        cx,
                        |s, cx| s.open(Scope::Trees, false, cx),
                    ))
                    .child(self.session_target(new_tree, false, cx))
                    .child(Self::collapse(cx)),
            )
            .when(!self.pins.items().is_empty(), |r| {
                r.child(self.pin_grid(width, window, cx))
            })
            .child(self.tab_list_target(list, cx))
            .when(!self.mode.overlay() && hidden > 0, |r| {
                r.child(
                    button("hidden", cx, Self::hidden_menu)
                        .mx(px(8.))
                        .h(px(28.))
                        .flex_shrink_0()
                        .pl(px(HEAD))
                        .gap(px(8.))
                        .rounded(px(8.))
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child(icon("hide", 16., c.faint))
                        .child(format!("{hidden} hidden")),
                )
            })
            .child(match self.drop_zones(cx) {
                Some(zones) => self.rail_zones(zones, cx),
                None => self.rail_foot(active, cx),
            })
            .children(self.pin_popover(window, cx))
    }

    fn rail_foot(&self, active: Option<TreeId>, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let link =
            |id, symbol, name, lit: bool, open: fn(&mut Self, &mut Context<Self>), cx: &mut _| {
                let color = if lit { c.ink } else { c.muted };
                clickable(id, cx, open)
                    .h(px(28.))
                    .px(px(8.))
                    .gap(px(7.))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(color))
                    .map(|b| {
                        if lit {
                            b.bg(rgb(c.here)).shadow(c.rest())
                        } else {
                            b.hover(|b| b.bg(rgb(c.hover)).text_color(rgb(c.text)))
                        }
                    })
                    .child(icon(symbol, 15., color))
                    .child(name)
            };
        let history = matches!(&self.mode, Mode::Find(p) if p.scope == Scope::History);
        let map = self.map_in(false);
        row()
            .h(px(BAR))
            .flex_shrink_0()
            .px(px(8.))
            .gap(px(2.))
            .child(
                link(
                    "show-map",
                    "forest",
                    "Map",
                    map,
                    |s, cx| s.toggle_map(false, cx),
                    cx,
                )
                .tooltip(|_, cx| cx.new(|_| Tip("Tree map    Ctrl+E".into())).into())
                .when(active.is_none(), |b| b.opacity(0.4).cursor_default()),
            )
            .child(
                link(
                    "history",
                    "history",
                    "History",
                    history,
                    Self::toggle_history,
                    cx,
                )
                .tooltip(|_, cx| cx.new(|_| Tip("History    Ctrl+H".into())).into()),
            )
            .child(div().flex_1())
            .when(!self.is_private(), |bar| {
                bar.child(
                    tool(
                        "settings",
                        "settings",
                        "Settings    Ctrl+,",
                        cx,
                        Self::open_settings,
                    )
                    .when(matches!(self.mode, Mode::Settings(_)), |b| {
                        b.bg(rgb(c.here)).shadow(c.rest())
                    }),
                )
                .child(self.profile_button(cx).ml(px(6.)))
            })
    }

    fn toggle_history(&mut self, cx: &mut Context<Self>) {
        if matches!(&self.mode, Mode::Find(p) if p.scope == Scope::History) {
            self.dismiss(cx);
        } else {
            self.open(Scope::History, false, cx);
        }
    }

    /// Takes the footer's place while a page is dragged.
    fn rail_zones(&self, zones: Zones, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let zone = |id: &'static str, symbol, name| {
            row()
                .id(id)
                .h(px(32.))
                .flex_1()
                .justify_center()
                .gap(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_dashed()
                .border_color(rgb(c.border))
                .text_size(px(12.))
                .text_color(rgb(c.muted))
                .child(icon(symbol, 14., c.muted))
                .child(name)
        };
        row()
            .h(px(BAR))
            .flex_shrink_0()
            .px(px(8.))
            .gap(px(6.))
            .when(zones.tree, |r| {
                r.child(self.session_target(zone("drop-tree", "plus", "New tree"), false, cx))
            })
            .when(zones.session, |r| {
                r.child(self.session_target(
                    zone("drop-session", "folder", "New session"),
                    true,
                    cx,
                ))
            })
            .when(zones.hide, |r| {
                r.child(self.hidden_target(zone("drop-hidden", "hide", "Hide"), cx))
            })
    }

    fn group_row(
        &self,
        group: Group,
        hovered: bool,
        touch: bool,
        active: Option<TreeId>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let member = group.trees[0];
        let session = group.id;
        let selected = active.is_some_and(|id| group.trees.contains(&id));
        let folded = group.folded;
        if let Mode::RenameSession(id, input) = &self.mode
            && group.trees.contains(id)
        {
            return row()
                .id(format!("edit-group-{}", member.root()))
                .h(px(ROW_HEIGHT))
                .pl(px(18.))
                .pr(px(9.))
                .text_size(px(12.))
                .font_weight(FontWeight(550.))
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
        let here = selected && folded;
        let tip = format!(
            "New branch in {}",
            self.forest.tree(destination).unwrap().title
        );
        let actions = row()
            .child(
                action(format!("add-{}", member.root()), cx, move |s, _, cx| {
                    s.open(Scope::Branch(destination), false, cx);
                })
                .child(icon("plus", 15., c.muted))
                .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into()),
            )
            .child(
                action(
                    format!("group-menu-{}", member.root()),
                    cx,
                    move |s, at, cx| {
                        s.group_menu(destination, at, cx);
                    },
                )
                .child(icon("more", 16., c.muted)),
            );
        let summary = row().when(folded, |r| {
            r.child(
                c.muted()
                    .text_size(px(11.))
                    .child(group.trees.len().to_string()),
            )
        });
        let head = row()
            .id(format!("group-{}", member.root()))
            .h(px(ROW_HEIGHT))
            .pl(px(2.))
            .pr(px(9.))
            .rounded(px(8.))
            .cursor_pointer()
            .on_hover(|_, window, _| window.refresh())
            .text_color(rgb(if here { c.ink } else { c.muted }))
            .when(hovered, |r| r.bg(rgb(c.hover)))
            .when(here, |r| r.bg(rgb(c.here)).shadow(c.rest()))
            .when(
                folded && matches!(self.mode,Mode::Tab(id) if group.trees.contains(&id)),
                |r| r.border_1().border_color(rgb(c.green)),
            )
            .child(
                clickable(format!("fold-group-{}", member.root()), cx, move |s, cx| {
                    s.organize(None, cx, |o| o.layout.toggle(member));
                })
                .h(px(28.))
                .min_w_0()
                .gap(px(4.))
                .child(
                    row()
                        .w(px(18.))
                        .flex_shrink_0()
                        .justify_center()
                        .child(disclosure(folded, 14., c.faint)),
                )
                .child(
                    label(group.title)
                        .text_size(px(12.))
                        .font_weight(FontWeight(550.)),
                ),
            )
            .child(div().flex_1())
            .when(folded, |r| {
                r.tooltip(move |_, cx| cx.new(|_| Tip(peek.clone())).into())
            });
        let fill = if here { c.here } else { c.hover };
        self.row_actions(head, summary, actions, hovered, touch, fill)
            .when(!self.is_private(), |row| {
                self.drag_session(row, session, cx)
            })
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
        own: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let PageRow {
            tree,
            id,
            index,
            count,
            folded,
            ..
        } = page;
        let t = self.forest.tree(tree).unwrap();
        let first = index == 0;
        let branches = first && count > 1;
        let item = SidebarItem::Page(id);
        let visit = self.forest.visit(id).unwrap();
        let adding = self.map.as_ref().is_some_and(|m| m.adding)
            || (self.map.is_none() && self.vacant_pane().is_some())
            || matches!(&self.mode, Mode::Find(p) if matches!(p.scope, Scope::Third(_)));
        let keyboard = matches!(self.mode, Mode::Row { id: v, .. } if v == id)
            || (first && matches!(self.mode, Mode::Tab(v) if v==tree));
        let pane = self.pane_label(id);
        let occupied = adding && pane.is_some();
        let hovered = routes.hovered(id);
        let pending = self.pending_page.as_ref().is_some_and(|(v, _)| *v == id);
        let lit = !occupied && (hovered || keyboard || pending);
        let color = if active {
            c.ink
        } else if !occupied && (own || lit) {
            c.text
        } else {
            c.muted
        };
        let row = row()
            .id(if first {
                format!("tree-{}", tree.root())
            } else {
                format!("page-{id}")
            })
            .on_hover(|_, window, _| window.refresh())
            .h(px(ROW_HEIGHT))
            .w_full()
            .pr(px(9.))
            .gap(px(8.))
            .rounded(px(8.))
            .text_color(rgb(color))
            .when(lit, |r| r.bg(rgb(c.hover)))
            .when(active, |r| {
                r.bg(rgb(c.here))
                    .shadow(c.rest())
                    .font_weight(FontWeight(550.))
            });
        let start = page.indent() + if first { HEAD } else { CHILD };
        if let Mode::Rename(target, input) = &self.mode
            && (*target == item || (first && *target == SidebarItem::Tree(tree)))
        {
            let mut box_view = stack()
                .id(format!("rename-page-{id}"))
                .child(
                    row.pl(px(start))
                        .child(self.visit_icon(visit, 16., cx))
                        .child(self.inline_name(input, cx)),
                )
                .on_mouse_down_out(cx.listener(|s, _, _, cx| s.finish_rename(cx)));
            if let Some(chips) = self.rename_chips(*target, start + 24., cx) {
                box_view = box_view.child(chips);
            }
            return box_view;
        }
        let mut row = row
            .when(!occupied, |r| r.cursor_pointer())
            .children(page.guide(routes).map(|guide| guide.draw(page.indent(), c)))
            .when(pending, |r| {
                r.on_mouse_down_out(cx.listener(|s, _, _, _| s.pending_page = None))
            })
            .on_click(cx.listener(move |s, _, _, cx| {
                if !adding && s.map.is_none() && !s.mode.overlay() {
                    s.page_click(id, cx);
                } else if !occupied {
                    s.select_page(id, false, cx)
                }
            }))
            .on_aux_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                if e.is_middle_click() {
                    cx.stop_propagation();
                    s.close_item(item, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    s.sidebar_menu(id, e.position, cx)
                }),
            )
            .pl(px(if branches { start - 21. } else { start }))
            .when(branches, |r| {
                r.child(
                    clickable(format!("fold-{}", tree.root()), cx, move |s, cx| {
                        s.pending_page = None;
                        s.organize(None, cx, |o| o.toggle_fold(tree));
                    })
                    .w(px(18.))
                    .h(px(28.))
                    .mr(px(-5.))
                    .flex_shrink_0()
                    .justify_center()
                    .child(disclosure(
                        folded,
                        14.,
                        if active { c.ink } else { c.faint },
                    )),
                )
            })
            .when(folded, |r| {
                let peek = self.peek(self.organization.visible_tabs(tree));
                r.tooltip(move |_, cx| cx.new(|_| Tip(peek.clone())).into())
            })
            .child(self.visit_icon(visit, 16., cx))
            .child(
                label(if first {
                    self.tab_title(t, id)
                } else {
                    self.page_label(id)
                })
                .flex_1(),
            );
        let pinned =
            (first && t.place.pinned()) || self.forest.standing(id) == Some(Standing::Pinned);
        let place = if first && self.detached_main(tree).is_some() {
            Some("Window")
        } else {
            pane
        };
        let summary =
            super::row()
                .gap(px(6.))
                .when(folded, |r| {
                    r.child(c.muted().text_size(px(11.)).child(count.to_string()))
                })
                .when(self.tree.audible.contains(&id), |r| {
                    r.child(icon("speaker", 14., c.voice))
                })
                .when(pinned, |r| r.child(icon("pinned", 12., c.faint)))
                .when(occupied, |r| {
                    r.child(c.muted().text_size(px(11.)).child("Open"))
                })
                .children(place.and_then(|place| {
                    pane_mark(place, 14., if active { c.green } else { c.faint })
                }))
                .when(self.forest.is_waiting(id), |r| {
                    r.child(
                        super::row()
                            .size(px(14.))
                            .justify_center()
                            .child(div().size(px(6.)).rounded_full().bg(rgb(c.waiting))),
                    )
                });
        if occupied {
            row = row.child(summary);
        } else {
            let actions = super::row()
                .gap(px(2.))
                .when(first, |r| {
                    r.child(
                        action(format!("branch-{}", tree.root()), cx, move |s, _, cx| {
                            s.open(Scope::Branch(tree), false, cx);
                        })
                        .child(icon("plus", 15., c.muted))
                        .tooltip(|_, cx| cx.new(|_| Tip("New branch    Ctrl+T".into())).into()),
                    )
                })
                .child(self.more(item, cx))
                .child(self.close_action(item, cx));
            let fill = if active { c.here } else { c.hover };
            row = self.row_actions(
                row,
                summary,
                actions,
                hovered || keyboard,
                routes.touch,
                fill,
            );
        }
        if keyboard {
            row = row.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(c.green)),
            );
        }
        if !adding {
            row = self.draggable_row(row, id, cx);
        }
        row
    }
}
