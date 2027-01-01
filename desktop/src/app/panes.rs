use super::*;
use canopy_desktop::page::{AuthOwner, MAX_FRAME_HEIGHT, MAX_FRAME_WIDTH, Source};
use gpui::{AnyWindowHandle, Div};
use split::{Layout, Split};
use std::collections::HashMap;
use std::time::Duration;

mod drag;
pub(super) use drag::{DropHit, SidebarDrop, Zones};
mod floating;
pub(super) mod fullscreen;
mod header;
pub(crate) use header::PaneAction;
mod reference;
use reference::Reference;
mod resize;
mod saved;
mod sidebar;
pub(super) use sidebar::SidebarWidth;
mod split;
mod web_drag;
pub(super) use web_drag::WebDrag;

const LINK_EDGE: f32 = 44.;

/// A page on the shell. The ring sits just outside it, so it covers none of the page.
/// `active` draws the line that marks the pane in use along its top edge.
pub(super) fn card(content: impl IntoElement, active: bool, cx: &App) -> Div {
    let c = chrome::colors(cx);
    let edge = || {
        div()
            .absolute()
            .inset(px(-1.))
            .rounded(px(CARD + 1.))
            .border_color(rgb(c.border))
    };
    div()
        .relative()
        .rounded(px(CARD))
        .bg(rgb(c.bg))
        .shadow(c.lift())
        .child(content)
        .child(edge().border_1())
        .when(active, |card| {
            card.child(edge().border_t_2().border_color(rgb(c.green)))
        })
}

pub(super) fn content_bounds(mut bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    bounds.origin.y += px(BAR);
    bounds.size.height = (bounds.size.height - px(BAR)).max(Pixels::ZERO);
    bounds
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Placement {
    Left,
    Right,
    Float,
    Window,
}

const PLACEMENTS: [(Placement, &str, &str); 4] = [
    (Placement::Left, "Left", "focus-left"),
    (Placement::Right, "Right", "focus-right"),
    (Placement::Float, "Float", "float"),
    (Placement::Window, "Window", "pop-out"),
];

enum PlacementSource {
    Page(VisitId),
    Link { parent: VisitId, url: Url },
}

pub(super) struct PlacementMenu {
    source: PlacementSource,
    owner: gpui::WindowId,
    selected: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Pair {
    slots: [Option<VisitId>; 2],
    #[serde(skip)]
    detached: bool,
    split: Split,
}

#[derive(Clone, Copy)]
pub(super) struct ClosedPanes {
    pair: Pair,
    third: Option<ThirdPane>,
}

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct ThirdPane {
    pub visit: VisitId,
    pub focused: bool,
}

impl Pair {
    fn new(visit: VisitId) -> Self {
        Self {
            slots: [Some(visit), None],
            detached: false,
            split: Split::default(),
        }
    }

    fn complete(self) -> bool {
        !self.detached && self.slots.iter().all(Option::is_some)
    }

    fn side(self, visit: VisitId) -> Option<usize> {
        self.slots.iter().position(|v| *v == Some(visit))
    }

    fn place(mut self, visit: VisitId, target: Placement) -> Self {
        let side = usize::from(target != Placement::Left);
        if self.side(visit) == Some(1 - side) {
            self.slots.swap(0, 1);
        }
        self.slots[side] = Some(visit);
        self.detached = target == Placement::Window;
        self
    }
}

#[derive(Default)]
pub(super) struct Secondary {
    pub doc: Option<u32>,
    pub view: tree::View,
    pub(super) loading: Option<Load>,
    failure: Option<(VisitId, String)>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Viewport {
    size: (u32, u32),
    scale: f32,
    fps: u16,
}

#[derive(Default)]
pub(crate) struct Panes {
    pub enabled: bool,
    pairs: HashMap<TreeId, Pair>,
    pub(super) inactive_launcher: Option<Box<Palette>>,
    pending_third: Option<(TreeId, ThirdPane)>,
    maximized: Option<TreeId>,
    resize: Option<resize::Resize>,
    pub(super) other: Secondary,
    pub(super) reference: Option<Reference>,
    pub(super) float_box: floating::FloatBox,
    pub(super) viewports: HashMap<u32, Viewport>,
    window: Option<AnyWindowHandle>,
    returning: Option<drag::PageDrag>,
    rail_drag: Option<gpui::WeakEntity<drag::Preview>>,
    opening: bool,
    pub(super) menu: Option<PlacementMenu>,
    pub offset: (f32, f32),
    pub editor: Option<(u32, [i32; 4])>,
}

impl Panes {
    pub(super) fn viewport(
        &mut self,
        doc: u32,
        size: (u32, u32),
        scale: f32,
        interval: Option<Duration>,
        source: Option<Source>,
    ) -> Option<String> {
        let limit = if source == Some(Source::CefTexture) {
            240
        } else {
            60
        };
        let fps = interval
            .filter(|interval| !interval.is_zero())
            .map_or(60, |interval| interval.as_secs_f64().recip().round() as u16)
            .clamp(1, limit);
        let target = Viewport { size, scale, fps };
        (self.viewports.insert(doc, target) != Some(target))
            .then(|| format!("viewport {doc} {} {} {fps} {scale}", size.0, size.1))
    }

    pub(super) fn capture(&self, tree: TreeId) -> Option<ClosedPanes> {
        let pair = *self.pairs.get(&tree)?;
        if !pair.complete() {
            return None;
        }
        let third = match &self.reference {
            Some(reference) => reference.docked(tree),
            None => self
                .pending_third
                .filter(|(id, _)| *id == tree)
                .map(|(_, third)| third),
        };
        Some(ClosedPanes { pair, third })
    }

    pub(super) fn restore(&mut self, tree: TreeId, layout: ClosedPanes) {
        if self.enabled {
            self.pairs.insert(tree, layout.pair);
            self.pending_third = layout.third.map(|third| (tree, third));
        }
    }

    pub(super) fn peer(&self, tree: TreeId, page: VisitId) -> Option<VisitId> {
        let pair = self.pairs.get(&tree)?;
        pair.slots[1 - pair.side(page)?]
    }

    pub(super) fn close_page(&mut self, tree: TreeId, page: VisitId) -> Option<ClosedPanes> {
        let layout = self.capture(tree);
        if let Some(pair) = self.pairs.get_mut(&tree)
            && let Some(side) = pair.side(page)
        {
            if let Some(third) = layout.and_then(|l| l.third) {
                pair.slots[side] = Some(third.visit);
                self.pending_third = None;
            } else {
                self.pairs.remove(&tree);
            }
            return layout;
        }
        self.pending_third.take_if(|(_, third)| third.visit == page);
        layout.filter(|l| l.third.is_some_and(|third| third.visit == page))
    }

    fn prune(&mut self, forest: &ForestProjection) {
        self.pairs.retain(|tree, pair| pair.valid(*tree, forest));
        self.maximized.take_if(|tree| {
            !self.pairs.get(tree).is_some_and(|pair| {
                pair.complete() && forest.current().is_some_and(|v| pair.side(v).is_some())
            })
        });
        self.pending_third.take_if(|(tree, third)| {
            self.reference.is_some()
                || !self.pairs.contains_key(tree)
                || forest.tree_of(third.visit) != Some(*tree)
        });
    }

    pub(super) fn take_third(&mut self, forest: &ForestProjection) -> Option<ThirdPane> {
        let current = forest.current()?;
        let (tree, third) = self.pending_third?;
        let pair = self.pairs.get(&tree)?;
        pair.side(current)?;
        self.pending_third = None;
        (self.reference.is_none()
            && pair.complete()
            && pair.side(third.visit).is_none()
            && Pair::new(third.visit).valid(tree, forest))
        .then_some(third)
    }
}

impl Shell {
    pub(crate) fn set_page_windows(&mut self, enabled: bool, cx: &mut Context<Self>) -> Result<()> {
        let dir = self.dir.clone().context("Page windows need a profile")?;
        std::fs::write(
            dir.join("experimental-page-windows"),
            if enabled { "on" } else { "off" },
        )?;
        self.clear_reference(cx);
        self.panes.enabled = enabled;
        self.panes.pairs.clear();
        self.panes.maximized = None;
        self.panes.pending_third = None;
        self.panes.menu = None;
        self.cancel_web_drag();
        self.map = None;
        self.sync_peer();
        self.panes.save_splits(&dir)
    }

    fn pair(&self) -> Option<Pair> {
        let visit = self.forest.current()?;
        let pair = *self.panes.pairs.get(&self.forest.tree_of(visit)?)?;
        pair.side(visit)?;
        Some(pair)
    }

    pub(super) fn vacant_pane(&self) -> Option<VisitId> {
        match self.pair()?.slots {
            [Some(parent), None] | [None, Some(parent)] => Some(parent),
            _ => None,
        }
    }

    /// The list of pages in an empty pane, or on the New page screen.
    pub(super) fn launcher_palette(&self) -> Option<&Palette> {
        match &self.mode {
            Mode::Find(p) if !p.quick() => Some(p),
            _ => self.panes.inactive_launcher.as_deref(),
        }
    }

    pub(super) fn sync_pane_launcher(&mut self, cx: &mut Context<Self>) {
        let scope = self.vacant_pane().map(Scope::Pane);
        self.panes
            .inactive_launcher
            .take_if(|p| Some(p.scope) != scope);
        if self
            .mode
            .pane_launcher()
            .is_some_and(|p| Some(p.scope) != scope)
        {
            self.mode = Mode::Read;
        }
        if let Some(scope) = scope
            && !self.mode.overlay()
            && self.mode.pane_launcher().is_none()
            && self.panes.inactive_launcher.is_none()
            && self.loading.is_none()
            && self.has_page()
            && !self.reference_is_main()
            && self.map.is_none()
            && self.popup.is_none()
        {
            self.panes.inactive_launcher = Some(Box::new(Palette::new(scope, String::new())));
            if matches!(self.mode, Mode::Read) && self.focused_reference().is_none() {
                self.focus_pane_launcher(cx);
            }
            if let Err(e) = self.update_results() {
                self.notice(e.to_string());
            }
        }
    }

    pub(super) fn focus_pane_launcher(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.panes.inactive_launcher.take() {
            self.blur_reference();
            self.mode = Mode::Find(p);
            cx.notify();
        }
    }

    pub(super) fn blur_pane_launcher(&mut self) {
        if self.mode.pane_launcher().is_some()
            && let Mode::Find(p) = std::mem::replace(&mut self.mode, Mode::Read)
        {
            self.panes.inactive_launcher = Some(p);
        }
    }

    pub(crate) fn pane_label(&self, visit: VisitId) -> Option<&'static str> {
        if self.reference_visit() == Some(visit) {
            return self.panes.reference.as_ref().map(|r| r.position.label());
        }
        let pair = self.pair()?;
        Some(match (pair.detached, pair.side(visit)?) {
            (false, 0) => "1",
            (false, _) => "2",
            (true, 0) => "Main",
            (true, _) => "Window",
        })
    }

    pub(super) fn doc_for(&self, visit: VisitId) -> Option<u32> {
        self.live_pages
            .iter()
            .find(|p| p.committed.visit == visit)
            .map(|p| p.document)
    }

    pub(super) fn detached_main(&self, tree: TreeId) -> Option<VisitId> {
        self.panes.pairs.get(&tree).filter(|p| p.detached)?.slots[0]
    }

    pub(super) fn main_visit(&self, tree: &TreeSummary) -> VisitId {
        let tabs = self.organization.tabs(tree.id);
        self.detached_main(tree.id)
            .or_else(|| tabs.contains(&tree.last_visit).then_some(tree.last_visit))
            .or_else(|| tabs.first().copied())
            .unwrap_or(tree.last_visit)
    }

    pub(super) fn other_visit(&self) -> Option<VisitId> {
        let visit = self.forest.current()?;
        self.panes.peer(self.forest.tree_of(visit)?, visit)
    }

    pub(super) fn sync_peer(&mut self) {
        let peer = self
            .has_page()
            .then(|| self.other_visit())
            .flatten()
            .and_then(|v| self.doc_for(v));
        if peer != self.panes.other.doc {
            self.page
                .send(format!("companion {}", peer.unwrap_or_default()));
            self.panes.viewports.clear();
        }
        self.bind_peer(peer);
    }

    pub(super) fn prune_pairs(&mut self, cx: &mut Context<Self>) {
        self.recover_third(cx);
        self.panes.prune(&self.forest);
        self.prune_reference(cx);
        self.sync_peer();
    }

    pub(super) fn commit_pane(
        &mut self,
        previous: Option<VisitId>,
        placement: Option<PaneTarget>,
    ) -> Option<u32> {
        if !self.panes.enabled {
            return None;
        }
        let visit = self.forest.current()?;
        let tree = self.forest.tree_of(visit)?;
        // A link in a floating or detached page can belong to a different tree.
        let anchor = previous
            .filter(|v| self.forest.tree_of(*v) == Some(tree))
            .or_else(|| {
                placement
                    .and(self.current()?.parent)
                    .filter(|v| self.forest.tree_of(*v) == Some(tree))
            });
        if let Some(old) = anchor {
            if let Some(PaneTarget::Place(target)) = placement {
                let pair = self.panes.pairs.entry(tree).or_insert(Pair::new(old));
                let side = usize::from(target != Placement::Left);
                if pair.side(visit).is_none()
                    && (pair.slots[1 - side].is_none()
                        || (target == Placement::Window && pair.slots[1] == Some(old)))
                {
                    pair.slots.swap(0, 1);
                }
                *pair = pair.place(visit, target);
            } else if let Some(pair) = self.panes.pairs.get_mut(&tree)
                && pair.side(visit).is_none()
                && let Some(side) = pair.side(old)
            {
                let replace = if pair.slots[1 - side].is_none() {
                    1 - side
                } else {
                    side
                };
                pair.slots[replace] = Some(visit);
            }
        }
        self.other_visit().and_then(|visit| self.doc_for(visit))
    }

    pub(crate) fn beside_target(&self) -> Placement {
        if self.forest.current().and_then(|v| self.pair()?.side(v)) == Some(1) {
            Placement::Left
        } else {
            Placement::Right
        }
    }

    pub(crate) fn navigate_placed(&mut self, act: Act, target: Placement, cx: &mut Context<Self>) {
        self.panes.maximized = None;
        let side = usize::from(target != Placement::Left);
        if let Act::Go(_, canopy::browser::NavigationTarget::ChildOf(parent)) = &act
            && self.focused_reference().is_some()
            && (self.reference_doc() == self.document
                || self.forest.tree_of(*parent) != self.active().map(|t| t.id))
        {
            self.close_float(cx);
        } else if target != Placement::Window && self.other_side() == Some(side) {
            self.focus_peer(cx);
        }
        self.navigate_to(act, Some(PaneTarget::Place(target)), None, cx);
    }

    pub(crate) fn place_link(
        &mut self,
        parent: VisitId,
        url: Url,
        target: Placement,
        cx: &mut Context<Self>,
    ) {
        if !self.panes.enabled || self.focused_page().is_none_or(|v| v.id != parent) {
            return;
        }
        let act = Act::Go(url, canopy::browser::NavigationTarget::ChildOf(parent));
        if target == Placement::Float {
            return self.float_page(act, cx);
        }
        if target == Placement::Window && self.panes.reference.is_some() {
            return self.reference_conflict();
        }
        self.navigate_placed(act, target, cx);
    }

    pub(crate) fn place(&mut self, visit: VisitId, target: Placement, cx: &mut Context<Self>) {
        self.exit_fullscreen(true, cx);
        self.map = None;
        self.panes.menu = None;
        let Some(tree) = self.forest.tree_of(visit) else {
            return;
        };
        if self.active().is_none_or(|t| t.id != tree) {
            return;
        }
        if target == Placement::Float {
            return self.float_page(Act::Select(visit), cx);
        }
        if target == Placement::Window
            && self.panes.reference.is_some()
            && self.reference_visit() != Some(visit)
        {
            self.reference_conflict();
            cx.notify();
            return;
        }
        if self.reference_visit() == Some(visit) {
            self.clear_reference(cx);
        }
        if self.forest.current() != Some(visit)
            && self.pair().is_none_or(|p| p.side(visit).is_none())
        {
            return self.navigate_placed(Act::Select(visit), target, cx);
        }
        self.panes.maximized = None;
        let pair = self.panes.pairs.entry(tree).or_insert(Pair::new(visit));
        *pair = pair.place(visit, target);
        self.sync_peer();
        self.sync_pane_launcher(cx);
        cx.notify();
    }

    pub(crate) fn begin_add(&mut self, cx: &mut Context<Self>) {
        let Some(visit) = self.forest.current() else {
            return;
        };
        if !self.has_page() || self.reference_is_main() {
            return;
        }
        if self.vacant_pane().is_some() {
            return self.focus_pane_launcher(cx);
        }
        if self.pair().is_none() {
            self.blur_reference();
            return self.place(visit, Placement::Left, cx);
        }
        if self.third_visible() {
            self.panes_full(cx);
        } else if self.parked_third() {
            self.reference_conflict();
        } else if self.can_add_third() {
            if self.active().is_some_and(|tree| tree.page_count <= 2) {
                return self.open(Scope::Third(visit), false, cx);
            }
            self.toggle_map(false, cx);
            if let Some(map) = &mut self.map {
                map.adding = true;
            }
        }
        cx.notify();
    }

    pub(crate) fn end_split(&mut self, cx: &mut Context<Self>) {
        self.exit_fullscreen(true, cx);
        let (Some(tree), Some(_)) = (self.active().map(|t| t.id), self.pair()) else {
            return;
        };
        self.panes.maximized = None;
        self.panes.menu = None;
        let focus = if self.third_visible() {
            let visit = self.focused_reference();
            self.clear_reference(cx);
            visit
        } else {
            None
        };
        self.panes.pairs.remove(&tree);
        self.panes.inactive_launcher = None;
        if self.mode.pane_launcher().is_some() {
            self.mode = Mode::Read;
        }
        self.sync_peer();
        if let Some(visit) = focus {
            return self.navigate(Act::Select(visit), cx);
        }
        cx.notify();
    }

    pub(super) fn restore_panes(&mut self) -> bool {
        self.panes.maximized.take().is_some()
    }

    pub(super) fn toggle_maximize(&mut self, visit: VisitId, cx: &mut Context<Self>) {
        if self.restore_panes() {
            cx.notify();
            return;
        }
        let Some(pair) = self.pair().filter(|p| p.complete()) else {
            return;
        };
        self.cancel_resize();
        if let Some(side) = pair.side(visit) {
            self.focus_side(side, cx);
        } else if self.third_visible() && self.reference_visit() == Some(visit) {
            self.focus_float(cx);
        } else {
            return;
        }
        if self.focused_page().is_some_and(|p| p.id == visit) {
            self.panes.maximized = self.forest.tree_of(visit);
            cx.notify();
        }
    }

    fn dismiss_pane(&mut self, visit: VisitId, cx: &mut Context<Self>) {
        if self.reference_visit() == Some(visit) || self.lift_from_three(visit, cx) {
            self.close_float(cx);
        } else if let Some(pair) = self.pair()
            && let Some(side) = pair.side(visit)
        {
            self.show_only(pair.slots[1 - side].unwrap_or(visit), cx);
        }
    }

    fn show_only(&mut self, visit: VisitId, cx: &mut Context<Self>) {
        self.blur_reference();
        if self.other_visit() == Some(visit) {
            if self.panes.other.doc.is_none() && !self.is_native(visit) {
                self.notice("The other page isn't ready yet.".into());
                cx.notify();
                return;
            }
            self.focus_peer(cx);
        }
        if self.forest.current() == Some(visit) && self.pair().is_some() {
            self.end_split(cx);
        }
    }

    pub(super) fn dock(&mut self, cx: &mut Context<Self>) {
        self.exit_fullscreen(true, cx);
        self.map = None;
        if self.has_window_reference() {
            return self.close_float(cx);
        }
        if let Some(tree) = self.active().map(|t| t.id)
            && let Some(pair) = self.panes.pairs.get_mut(&tree)
        {
            pair.detached = false;
        }
        cx.notify();
    }

    pub(crate) fn other_side(&self) -> Option<usize> {
        let pair = self.pair()?;
        let side = 1 - pair.side(self.forest.current()?)?;
        pair.slots[side].map(|_| side)
    }

    pub(crate) fn switch_pane(&mut self, cx: &mut Context<Self>) {
        let Some(other) = self.other_side() else {
            return;
        };
        if self.third_visible() && self.reference_visit().is_some() {
            if self.focused_reference().is_some() {
                return self.focus_side(0, cx);
            }
            if other == 0 {
                return self.focus_float(cx);
            }
        }
        self.focus_side(other, cx);
    }

    pub(crate) fn focus_side(&mut self, side: usize, cx: &mut Context<Self>) {
        self.blur_reference();
        cx.notify();
        if let Some(parent) = self.vacant_pane() {
            if self.pair().and_then(|p| p.slots[side]) == Some(parent) {
                self.blur_pane_launcher();
            } else {
                self.focus_pane_launcher(cx);
            }
            return;
        }
        if let Some(visit) = self.pair().and_then(|p| p.slots[side])
            && self.forest.current() != Some(visit)
        {
            if self.panes.other.doc.is_some() && self.doc_for(visit) == self.panes.other.doc {
                self.focus_peer(cx);
            } else {
                self.navigate(Act::Select(visit), cx);
            }
        }
    }

    pub(super) fn window_activated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replication.foreground(window.is_window_active());
        self.check_inspector(cx);
        if window.is_window_active() {
            if self.fullscreen_document().is_some() && self.fullscreen_in(window).is_none() {
                self.exit_fullscreen(true, cx);
            }
            window.invalidate_character_coordinates();
            cx.notify();
        }
        if window.is_window_active()
            && self.has_window_reference()
            && !self.map_in(self.is_detached(window))
        {
            if self.is_detached(window) {
                self.focus_float(cx);
            } else {
                self.blur_reference();
            }
            cx.notify();
        }
        if !window.is_window_active() {
            if self
                .web_drag
                .as_ref()
                .is_some_and(|d| self.document_window(d.document) == window.window_handle())
                && self.cancel_web_drag()
            {
                cx.notify();
            }
            let had_preview = self.pin_preview.is_some();
            self.hide_pin_preview();
            if let Mode::Sync(form) = &mut self.mode
                && form.hide_pairing()
            {
                cx.notify();
            }
            self.blur_keyboard();
            self.dialog_keys.remove("p");
            self.prompt_keys.clear();
            self.inspector_keys.clear();
            self.prints.blur(window.window_handle().window_id());
            let id = window.window_handle().window_id();
            self.shares.blur(id);
            if self
                .passkey
                .as_ref()
                .is_some_and(|r| r.job.owner.window == id)
            {
                self.cancel_passkey();
                cx.notify();
            }
            if self
                .shares
                .asking()
                .is_some_and(|(job, _)| job.owner.window == id)
            {
                self.cancel_share();
                cx.notify();
            }
            cx.stop_active_drag(window);
            let resized = self.cancel_resize() | self.panes.float_box.cancel();
            let dismissed = self.panes.menu.take().is_some() | self.menu.take().is_some();
            if dismissed || resized || had_preview {
                cx.notify();
            }
            return;
        }
        if self.fullscreen_in(window).is_none()
            && self.pair().is_some_and(|p| p.detached)
            && !self.mode.overlay()
            && self.popup.is_none()
        {
            self.focus_side(usize::from(self.is_detached(window)), cx);
        }
    }

    pub(crate) fn toggle_window(&mut self, cx: &mut Context<Self>) {
        if self.pair().is_some_and(|p| p.detached) || self.has_window_reference() {
            self.dock(cx);
        } else if let Some(v) = self.forest.current() {
            self.place(v, Placement::Window, cx);
        }
    }

    pub(super) fn map_covers(&self, doc: u32) -> bool {
        if Some(doc) == self.reference_doc() {
            return self.has_window_reference() && self.map_in(true);
        }
        let detached = self
            .pair()
            .is_some_and(|p| p.detached && p.slots[1].and_then(|v| self.doc_for(v)) == Some(doc));
        self.map_in(detached)
    }

    pub(super) fn is_detached(&self, window: &Window) -> bool {
        self.panes
            .window
            .is_some_and(|handle| handle.window_id() == window.window_handle().window_id())
    }

    pub(super) fn closed_window(&mut self, id: gpui::WindowId, cx: &mut Context<Self>) {
        if self
            .passkey
            .as_ref()
            .is_some_and(|r| r.job.owner.window == id)
        {
            self.cancel_passkey();
        }
        self.print_window_closed(id);
        self.fullscreen_closed(id);
        if id == self.main_window.window_id() {
            self.close_detached(cx);
        } else if self
            .panes
            .window
            .is_some_and(|handle| handle.window_id() == id)
        {
            self.panes.window = None;
            self.dock(cx);
        }
    }

    fn close_detached(&mut self, cx: &mut Context<Self>) {
        if self.map_in(true) {
            self.map = None;
        }
        if let Some(handle) = self.panes.window.take() {
            let main = self.main_window;
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    if window.is_window_active() {
                        let _ = main.update(cx, |_, main, _| main.activate_window());
                    }
                    window.remove_window();
                });
            });
        }
    }

    pub(super) fn sync_windows(&mut self, cx: &mut Context<Self>) {
        self.cancel_hidden_resize();
        let detached = self.pair().is_some_and(|p| p.detached);
        if detached && self.has_window_reference() {
            if let Some(r) = &mut self.panes.reference
                && r.page.doc == self.panes.other.doc
                && r.page.doc.is_some()
            {
                std::mem::swap(&mut r.page, &mut self.panes.other);
            }
            self.clear_reference(cx);
        }
        if !detached && !self.has_window_reference() {
            self.close_detached(cx);
        } else if self.panes.window.is_none() && !self.panes.opening {
            self.panes.opening = true;
            let shell = cx.entity();
            let bounds = Bounds::centered(None, gpui::size(px(740.), px(640.)), cx);
            let open = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    app_id: Some(APP_ID.into()),
                    ..Default::default()
                },
                move |window, cx| {
                    window.set_window_title("Canopy · Page window");
                    window
                        .observe_window_display(|window, _| window.refresh())
                        .detach();
                    shell.update(cx, |s, cx| {
                        s.panes.window = Some(window.window_handle());
                        s.panes.opening = false;
                        cx.observe_window_bounds(window, Shell::fullscreen_bounds)
                            .detach();
                        cx.observe_window_activation(window, |s, win, cx| {
                            s.window_activated(win, cx)
                        })
                        .detach();
                        s.focus.focus(window, cx);
                        cx.notify();
                    });
                    shell
                },
            );
            cx.spawn(async move |this, cx| {
                if let Err(e) = open.await {
                    let _ = this.update(cx, |s, cx| {
                        s.panes.opening = false;
                        s.dock(cx);
                        s.notice(format!("Could not open page window: {e}"));
                    });
                }
            })
            .detach();
        }
    }

    pub(super) fn detached_focused(&self) -> bool {
        if self.has_window_reference() {
            return matches!(&self.mode, Mode::Find(p) if matches!(p.scope, Scope::Reference(_)));
        }
        self.pair()
            .is_some_and(|p| p.detached && p.slots[1] == self.forest.current())
    }

    pub(super) fn detached_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // A final paint can arrive after docking, before the deferred window close.
        if !self.is_detached(window)
            || !(self.has_window_reference() || self.pair().is_some_and(|p| p.detached))
        {
            return div();
        }
        let c = chrome::colors(cx);
        self.keyboard_root(window, cx)
            .size_full()
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release_popout))
            .bg(rgb(c.chrome))
            .text_color(rgb(c.text))
            .text_size(px(13.))
            .on_key_down(cx.listener(|s, event: &KeyDownEvent, win, cx| {
                if s.inspector.is_none()
                    && !s.inspector_keys.contains(&event.keystroke.key)
                    && event.keystroke.modifiers.control
                    && (event.keystroke.key == "q"
                        || (event.keystroke.key == "w"
                            && s.panes.menu.is_none()
                            && !s.mode.overlay()))
                {
                    s.dock(cx);
                } else if s.inspector.is_some()
                    || s.auth.is_some()
                    || s.map_in(true)
                    || s.panes.menu.is_some()
                    || s.has_window_reference()
                    || s.pair().is_some_and(|p| p.slots[1] == s.forest.current())
                    || event.keystroke.modifiers.alt
                {
                    s.key(event, win, cx);
                }
            }))
            .child({
                let bounds = self.page_bounds(window);
                let screen = self.detached_focused() && self.mode.screen();
                if self.map_in(true) || screen {
                    let mut frame = bounds;
                    frame.origin.y += px(BAR);
                    frame.size.height = (frame.size.height - px(BAR)).max(px(1.));
                    let content = if screen {
                        self.overlay(cx)
                    } else {
                        self.map_view(frame, cx)
                    };
                    div()
                        .absolute()
                        .left(bounds.left())
                        .w(bounds.size.width)
                        .child(self.screen_bar(div(), cx))
                        .child(
                            card(
                                div().size_full().overflow_hidden().child(content),
                                false,
                                cx,
                            )
                            .h(frame.size.height),
                        )
                } else if self.has_window_reference() {
                    self.reference_pane(bounds, Point::default(), window, cx)
                } else {
                    self.page_area(bounds, window, cx)
                        .absolute()
                        .left(bounds.left())
                        .w(bounds.size.width)
                }
            })
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .border_1()
                    .border_color(rgb(c.border)),
            )
            .children(self.placement_menu(window, cx))
            .when(self.detached_focused(), |root| {
                root.children(self.quick_open(cx))
            })
            .when(
                self.pair()
                    .is_some_and(|p| p.slots[1] == self.forest.current()),
                |root| {
                    root.children(self.reading_panel(cx))
                        .children(self.site_prompt(cx).or_else(|| self.login_popup(cx)))
                        .children(self.form_dialog(cx))
                },
            )
            .children(self.context_menu(window, cx))
            .children(self.inspector_view(window, cx))
            .children(self.auth_dialog(window, cx))
            .children(self.share_indicator(BAR + 6., cx))
    }

    pub(super) fn auth_window(&self, owner: AuthOwner) -> Option<AnyWindowHandle> {
        if self.shutting_down
            || self.mode.overlay()
            || self
                .fullscreen_document()
                .is_some_and(|doc| owner != AuthOwner::Document(doc))
        {
            return None;
        }
        let third = self.third_visible() && self.panes.maximized.is_some();
        let main_visible = !third || self.focused_reference().is_none();
        let reference_visible = self.reference_visible() && !(third && main_visible);
        let peer_visible = self.panes.maximized.is_none() && self.pair().is_some();
        let detached = match owner {
            AuthOwner::Request(request) => {
                let pending = |load: &Option<Load>| {
                    load.as_ref()
                        .is_some_and(|l| l.id == request && l.attempt == Attempt::Issued)
                };
                if main_visible && pending(&self.loading) {
                    self.detached_focused()
                } else if peer_visible && pending(&self.panes.other.loading) {
                    self.pair().is_some_and(|p| p.detached) && !self.detached_focused()
                } else if reference_visible && pending(&self.panes.reference.as_ref()?.page.loading)
                {
                    self.has_window_reference()
                } else {
                    return None;
                }
            }
            AuthOwner::Document(doc) => {
                if let Some(popup) = &self.popup {
                    return (popup.document == doc).then_some(self.main_window);
                }
                let visible = if Some(doc) == self.reference_doc() {
                    reference_visible
                } else {
                    self.pages_visible()
                        && ((main_visible && self.document == Some(doc) && self.loading.is_none())
                            || (peer_visible && self.panes.other.doc == Some(doc)))
                };
                return (visible && !self.map_covers(doc)).then(|| self.document_window(doc));
            }
        };
        (!self.map_in(detached)).then(|| {
            self.panes
                .window
                .filter(|_| detached)
                .unwrap_or(self.main_window)
        })
    }

    pub(super) fn page_input(&self) -> Option<u32> {
        self.input_document(false)
    }

    fn input_document(&self, allow_loading: bool) -> Option<u32> {
        if let Some(doc) = self.fullscreen_document() {
            return Some(doc).filter(|d| self.surfaces.live(*d).is_some());
        }
        if self.panes.menu.is_some() || self.mode.overlay() || self.mode.pane_launcher().is_some() {
            return None;
        }
        if self.focused_reference().is_some() && self.reference_doc().is_none() {
            return None;
        }
        self.reference_input()
            .or_else(|| {
                self.document.filter(|doc| {
                    !self.map_covers(*doc)
                        && self.pages_visible()
                        && (allow_loading || self.loading.is_none())
                        && Some(*doc) != self.reference_doc()
                })
            })
            .filter(|doc| self.surfaces.live(*doc).is_some())
    }

    pub(super) fn page_command(&mut self, act: Act, cx: &mut Context<Self>) {
        if self.focused_reference().is_some() {
            self.reference_navigation(act, cx);
        } else if self.document.is_none() || self.document != self.reference_doc() {
            self.navigate(act, cx);
        }
    }

    pub(in crate::app) fn focus_native(&mut self, visit: VisitId, cx: &mut Context<Self>) {
        self.blur_pane_launcher();
        if self.reference_visit() == Some(visit) {
            self.focus_float(cx);
        } else {
            self.blur_reference();
            if self.forest.current() != Some(visit) {
                self.navigate(Act::Select(visit), cx);
            }
        }
        cx.notify();
    }

    pub(super) fn focus_document(&mut self, doc: u32, cx: &mut Context<Self>) -> bool {
        self.blur_pane_launcher();
        if self.reference_doc() == Some(doc) {
            self.focus_float(cx);
            return self.reference_input() == Some(doc);
        }
        self.blur_reference();
        if self.panes.other.doc == Some(doc) {
            self.focus_peer(cx);
        }
        self.document == Some(doc)
    }

    fn history_for(&mut self, doc: u32, act: Act, cx: &mut Context<Self>) {
        if self.focus_document(doc, cx) {
            self.page_command(act, cx);
        }
    }

    fn input_for(&mut self, doc: u32, command: String, cx: &mut Context<Self>) {
        if self.inspector.is_some() || self.popup.is_some() || self.mode.overlay() {
            return;
        }
        if self.reference_doc() == Some(doc) {
            self.focus_float(cx);
            if self.reference_input() != Some(doc) {
                return;
            }
            if command.starts_with("down ") {
                self.reference_press();
            }
            return self.page.send(format!("refinput {doc} {command}"));
        }
        if self.map_covers(doc) {
            return;
        }
        self.blur_reference();
        if self.panes.other.doc == Some(doc) {
            self.focus_peer(cx);
        }
        if self.document == Some(doc) {
            if command.starts_with("down ") {
                self.tree.page_press();
            }
            self.page.send(command);
        }
    }

    pub(super) fn frame_for(&self, doc: u32) -> Option<&Update> {
        self.surfaces.live(doc)
    }

    fn web_view(
        &mut self,
        doc: u32,
        bounds: Bounds<Pixels>,
        radius: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.reference_input().or(self.document) == Some(doc) {
            self.panes.offset = (bounds.left().into(), bounds.top().into());
        }
        let w = f32::from(bounds.size.width).max(1.);
        let h = f32::from(bounds.size.height).max(1.);
        let target = (
            (w as u32).min(MAX_FRAME_WIDTH),
            (h as u32).min(MAX_FRAME_HEIGHT),
        );
        let page_target = self.web_drag_target(doc, bounds, window);
        let frame = self.surfaces.live(doc);
        if let Some(command) = self.panes.viewport(
            doc,
            target,
            window.scale_factor(),
            window.refresh_interval(cx),
            frame.map(|f| f.source),
        ) {
            self.page.send(command);
        }
        let view = div()
            .relative()
            .flex_shrink_0()
            .w(px(w))
            .h(px(h))
            .overflow_hidden();
        let image = |f: &Update| page_image(f, ObjectFit::Fill, radius);
        if let Some(dialog) = self.page_dialog(doc, cx) {
            return view
                .children(frame.map(image))
                .child(dialog.rounded(px(radius)));
        }
        let Some(frame) = frame else {
            return view.occlude().children(
                self.surfaces
                    .held(doc, std::time::Instant::now())
                    .map(image),
            );
        };
        // CEF processes the viewport request before input. The bitmap can still be one resize behind.
        let local = move |p: Point<Pixels>| {
            (
                f32::from(p.x - bounds.origin.x) * target.0 as f32 / w,
                f32::from(p.y - bounds.origin.y) * target.1 as f32 / h,
            )
        };
        let release = move |inside: bool| {
            move |s: &mut Shell, e: &MouseUpEvent, window: &mut Window, cx: &mut Context<Shell>| {
                if matches!(e.button, MouseButton::Right | MouseButton::Middle) {
                    if s.page_input() == Some(doc) {
                        let button = if e.button == MouseButton::Right {
                            "right"
                        } else {
                            "middle"
                        };
                        let (x, y) = local(e.position);
                        let flags = keyboard::flags(window, e.modifiers);
                        s.input_for(doc, format!("{button} {doc} {x:.0} {y:.0} up {flags}"), cx);
                    }
                    return;
                }
                let offset = f32::from(e.position.x - bounds.left());
                let edge = if offset < LINK_EDGE {
                    Some(Placement::Left)
                } else if offset > w - LINK_EDGE {
                    Some(Placement::Right)
                } else {
                    None
                };
                if let Some((id, reserved)) = s.release_web_page(doc, edge, e.position, window) {
                    let (x, y) = local(e.position);
                    let flags = keyboard::flags(window, e.modifiers);
                    let clicks = e.click_count;
                    let inside = if !inside || !bounds.contains(&e.position) {
                        0
                    } else if reserved {
                        2
                    } else {
                        1
                    };
                    s.allow_page_copy(doc);
                    s.input_for(
                        doc,
                        format!("up {x} {y} {clicks} {flags} {doc} {id} {inside}"),
                        cx,
                    );
                    cx.notify();
                }
            }
        };
        let hand = self.live_pages.iter().any(|p| p.document == doc && p.hand);
        let file_target = page_target.clone();
        let press_target = page_target.clone();
        view.when(hand, |view| view.cursor_pointer())
            .child(image(frame))
            .child(self.watch_web_drag(doc, page_target, cx))
            .on_drop(
                cx.listener(move |s, paths: &gpui::ExternalPaths, window, cx| {
                    s.drop_on_page(
                        doc,
                        file_target.clone(),
                        local(window.mouse_position()),
                        paths,
                        window,
                        cx,
                    );
                }),
            )
            .children(self.widget_view(doc, target))
            .children(self.suggestion_menu(doc, w, h, cx))
            .when(
                self.web_drag.as_ref().is_some_and(|d| d.link(doc)),
                |view| {
                    let c = chrome::colors(cx);
                    let edge = || {
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .w(px(LINK_EDGE))
                            .bg(rgb(c.green).alpha(0.4))
                    };
                    let radius = px(radius);
                    view.child(edge().left_0().rounded_l(radius))
                        .child(edge().right_0().rounded_r(radius))
                        .child(
                            div()
                                .absolute()
                                .bottom(px(18.))
                                .left(px(LINK_EDGE))
                                .right(px(LINK_EDGE))
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .rounded(px(CARD))
                                        .shadow(c.near())
                                        .border_1()
                                        .border_color(rgb(c.border))
                                        .px_3()
                                        .py_2()
                                        .bg(rgb(c.bg))
                                        .text_color(rgb(c.text))
                                        .text_size(px(13.))
                                        .child("Drop to choose where to open"),
                                ),
                        )
                },
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, window, cx| {
                    if !s.viewing(doc) || s.frame_for(doc).is_none() {
                        return;
                    }
                    s.blur_pane_launcher();
                    s.mode = Mode::Read;
                    s.login_panel = None;
                    s.suggestions = None;
                    s.focus_page();
                    if let Some(request) = &mut s.passkey
                        && let platform::passkeys::Phase::Asking { focus, .. } = &mut request.phase
                    {
                        *focus = None;
                    }
                    let id = s.press_web_page(doc, press_target.clone());
                    s.pointer = Some(e.position);
                    let (x, y) = local(e.position);
                    let flags = keyboard::flags(window, e.modifiers);
                    let clicks = e.click_count;
                    s.input_for(doc, format!("down {x} {y} {clicks} {flags} {doc} {id}"), cx);
                    s.activate_print(doc, window);
                    s.activate_site_prompt(doc, window);
                    cx.notify();
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(release(true)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release(false)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, window, cx| {
                    let (x, y) = local(e.position);
                    s.blur_pane_launcher();
                    if e.modifiers.shift && s.document == Some(doc) {
                        s.focus_document(doc, cx);
                        s.show_menu(x, y, Default::default(), devtools::InspectAt::Page);
                    } else {
                        let flags = keyboard::flags(window, e.modifiers);
                        s.input_for(doc, format!("right {doc} {x:.0} {y:.0} down {flags}"), cx);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(MouseButton::Right, cx.listener(release(true)))
            .on_mouse_up_out(MouseButton::Right, cx.listener(release(true)))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(move |s, _, _, cx| s.history_for(doc, Act::Back, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(move |s, _, _, cx| s.history_for(doc, Act::Forward, cx)),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |s, e: &MouseDownEvent, window, cx| {
                    let (x, y) = local(e.position);
                    let flags = keyboard::flags(window, e.modifiers);
                    s.input_for(doc, format!("middle {doc} {x:.0} {y:.0} down {flags}"), cx);
                }),
            )
            .on_mouse_up(MouseButton::Middle, cx.listener(release(true)))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(release(true)))
            .on_mouse_exit(cx.listener(move |s, _, _, _| {
                if s.web_drag.as_ref().is_some_and(|d| d.held(doc)) {
                    s.pointer = None;
                    s.page.send(format!("pointer {doc} leave"));
                }
            }))
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, window, cx| {
                if !cx.has_active_drag() && s.pointer != Some(e.position) {
                    s.pointer = Some(e.position);
                    let offset = f32::from(e.position.x - bounds.left());
                    if (offset < LINK_EDGE || offset > w - LINK_EDGE)
                        && s.web_drag.as_ref().is_some_and(|d| d.link(doc))
                    {
                        s.page.send(format!("pointer {doc} leave"));
                        return;
                    }
                    let (x, y) = local(e.position);
                    let flags = keyboard::flags(window, e.modifiers);
                    s.page.send(format!("pointer {doc} move {x} {y} 0 {flags}"));
                }
            }))
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
                if s.suggestions.take().is_some() {
                    cx.notify();
                }
                let (x, y) = local(e.position);
                if e.modifiers.control {
                    if s.document == Some(doc) {
                        s.zoom_wheel(e.delta, cx);
                    }
                } else {
                    let delta = f32::from(e.delta.pixel_delta(px(40.)).y);
                    s.page.send(format!("pointer {doc} scroll {x} {y} {delta}"));
                }
            }))
    }

    pub(super) fn has_page(&self) -> bool {
        self.document.is_some() || self.tree.view.native().is_some()
    }

    pub(super) fn pages_visible(&self) -> bool {
        self.has_page()
            && (self
                .loading
                .as_ref()
                .is_none_or(|load| load.placement.is_some())
                || self.form_question().is_some()
                || self
                    .document
                    .is_some_and(|doc| self.dialogs.contains_key(&doc))
                || self.panes.other.doc.is_some()
                || self.selecting_other_page())
    }

    pub(super) fn page_bounds(&self, window: &Window) -> Bounds<Pixels> {
        let size = window.viewport_size();
        if self.fullscreen_in(window).is_some() {
            return Bounds::new(Point::default(), size);
        }
        let detached = self.is_detached(window);
        let side = if self.collapsed || detached {
            px(GUTTER)
        } else {
            self.sidebar_width.effective(size.width)
        };
        let local = self.panes.enabled
            && self.pages_visible()
            && !self.reference_is_main()
            && !self.map_in(false)
            && !self.mode.screen()
            && !self.pair().is_some_and(|p| {
                p.detached
                    && p.slots[0].is_none_or(|v| !self.is_native(v) && self.doc_for(v).is_none())
            });
        let top = if detached || local { 0. } else { BAR };
        Bounds::new(
            gpui::point(side, px(top)),
            gpui::size(
                (size.width - side - px(GUTTER)).max(px(1.)),
                (size.height - px(top + GUTTER)).max(px(1.)),
            ),
        )
    }

    /// Whether to mark this pane as the one in use. `None` is the pane still choosing its page.
    fn marked(&self, visit: Option<VisitId>) -> bool {
        let several = self.panes.maximized.is_none() && self.pair().is_some_and(|p| !p.detached);
        let choosing = self.mode.pane_launcher().is_some();
        several
            && match visit {
                Some(id) => !choosing && self.focused_page().is_some_and(|v| v.id == id),
                None => choosing,
            }
    }

    pub(super) fn page_area(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = chrome::colors(cx);
        let detached = self.is_detached(window);
        let headed = bounds.top() == Pixels::ZERO;
        let pair = self.pair();
        let mut area = div().relative().size_full();
        let maximized = self
            .panes
            .maximized
            .and_then(|_| pair?.side(self.forest.current()?));
        if maximized.is_some() && self.third_visible() && self.focused_reference().is_some() {
            return area.child(self.reference_pane(bounds, bounds.origin, window, cx));
        }
        let mut third = None;
        let layout = pair
            .filter(|p| !p.detached && maximized.is_none())
            .map(|p| {
                if self.third_visible() {
                    let (layout, rect) = split::with_third(bounds, p.split);
                    third = Some(rect);
                    layout
                } else {
                    p.split.layout(bounds)
                }
            });
        let rects = layout
            .as_ref()
            .map_or(std::slice::from_ref(&bounds), |layout| &layout.panes);
        for (i, &rect) in rects.iter().enumerate() {
            let slot = maximized.unwrap_or(if detached { 1 } else { i });
            let visit = match pair {
                Some(p) => p.slots[slot],
                None => self.forest.current(),
            };
            let doc = visit
                .and_then(|v| self.doc_for(v))
                .or_else(|| if pair.is_none() { self.document } else { None });
            let first = i == 0 && !detached;
            let view = if headed { content_bounds(rect) } else { rect };
            let message = || {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p_3()
                    .gap_3()
                    .text_color(rgb(c.muted))
            };
            let (header, content) = if let Some(v) = visit {
                let native = self.is_native(v);
                let doc = doc.filter(|_| !native);
                let header = headed.then(|| self.pane_header(v, doc, rect, first, cx));
                let content = if native {
                    self.native_pane(v, cx).size_full()
                } else if let Some(doc) = doc {
                    self.web_view(doc, view, CARD, window, cx)
                } else if self.panes.other.loading.is_some()
                    || self.tree.view.restoring(&self.tree.browser) == Some(v)
                {
                    message().child("Opening page…")
                } else {
                    let failure = self.panes.other.failure.as_ref();
                    let reason = failure.map_or("Loading stopped.", |(_, m)| m.as_str());
                    message().child(reason.to_owned()).child(
                        div()
                            .id("retry-pane")
                            .cursor_pointer()
                            .rounded(px(8.))
                            .bg(rgb(c.active))
                            .text_color(rgb(c.ink))
                            .px_3()
                            .py_2()
                            .child("Try again")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if s.other_visit() == Some(v) {
                                    s.restore_other_page();
                                    cx.notify();
                                }
                            })),
                    )
                };
                (header.map(IntoElement::into_any_element), content)
            } else {
                let header = headed.then(|| self.launcher_header(first, cx).into_any_element());
                let content = if let Some(p) = self
                    .launcher_palette()
                    .filter(|p| matches!(p.scope, Scope::Pane(_)))
                {
                    self.palette_view(p, f32::from(rect.size.width) as u32, cx)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|s, _, _, cx| s.focus_pane_launcher(cx)),
                        )
                } else {
                    message().when(self.loading.is_some(), |d| d.child("Opening page…"))
                };
                (header, content)
            };
            area = area.child(
                div()
                    .absolute()
                    .left(rect.left() - bounds.left())
                    .top_0()
                    .w(rect.size.width)
                    .children(header)
                    .child(
                        card(content, self.marked(visit), cx)
                            .w(view.size.width)
                            .h(view.size.height),
                    ),
            );
        }
        if let Some(rect) = third {
            area = area.child(self.reference_pane(rect, bounds.origin, window, cx));
        }
        if let Some(layout) = layout {
            area = area.child(self.divider(bounds, layout.center, cx));
        }
        area.on_drop(cx.listener(Self::drop_page))
    }
}

impl Shell {
    fn choose_placement(
        &mut self,
        source: PlacementSource,
        owner: gpui::WindowId,
        cx: &mut Context<Self>,
    ) {
        self.panes.menu = Some(PlacementMenu {
            source,
            owner,
            selected: 0,
        });
        cx.notify();
    }

    fn apply_placement(&mut self, target: Placement, cx: &mut Context<Self>) {
        let Some(menu) = self.panes.menu.take() else {
            return;
        };
        match menu.source {
            PlacementSource::Page(visit) => self.place(visit, target, cx),
            PlacementSource::Link { parent, url } => self.place_link(parent, url, target, cx),
        }
        cx.notify();
    }

    pub(super) fn placement_key(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.panes.menu else {
            return;
        };
        if menu.owner != window.window_handle().window_id() {
            return;
        }
        let key = &event.keystroke;
        let len = PLACEMENTS.len();
        match key.key.as_str() {
            "escape" => self.panes.menu = None,
            "enter" | "space" if !event.is_held => {
                let target = PLACEMENTS[menu.selected].0;
                self.apply_placement(target, cx);
            }
            "left" | "up" | "right" | "down" | "tab" => {
                let back = matches!(key.key.as_str(), "left" | "up")
                    || (key.key == "tab" && key.modifiers.shift);
                menu.selected = (menu.selected + if back { len - 1 } else { 1 }) % len;
            }
            _ => {}
        }
    }

    pub(super) fn placement_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let placement = self.panes.menu.as_ref()?;
        if placement.owner != window.window_handle().window_id() {
            return None;
        }
        let bounds = self.page_bounds(window);
        let c = chrome::colors(cx);
        let mut menu = c
            .panel(12.)
            .flex()
            .flex_col()
            .w(px(400.))
            .max_w_full()
            .gap(px(6.))
            .p(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if let PlacementSource::Link { url, .. } = &placement.source {
            let address = url.to_string();
            menu = menu.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .child(self.site_icon(url, 16., cx))
                    .child(
                        div()
                            .id("link-destination")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(c.muted))
                            .child(address.clone())
                            .tooltip(move |_, cx| cx.new(|_| chrome::Tip(address.clone())).into()),
                    ),
            );
        }
        let mut choices = div().flex().w_full().gap(px(6.));
        for (index, (target, title, icon)) in PLACEMENTS.into_iter().enumerate() {
            choices = choices.child(
                div()
                    .id(icon)
                    .flex_1()
                    .min_w_0()
                    .h(px(76.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .rounded(px(9.))
                    .bg(rgb(c.tile))
                    .when(placement.selected == index, |s| {
                        s.bg(rgb(c.active)).text_color(rgb(c.ink))
                    })
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight(550.))
                    .cursor_pointer()
                    .when(placement.selected != index, |s| {
                        s.hover(|s| s.bg(rgb(c.border)))
                    })
                    .child(chrome::icon(
                        icon,
                        22.,
                        if placement.selected == index {
                            c.ink
                        } else {
                            c.muted
                        },
                    ))
                    .child(title)
                    .on_click(cx.listener(move |s, _, _, cx| s.apply_placement(target, cx))),
            );
        }
        Some(
            div()
                .absolute()
                .left(bounds.left())
                .top(bounds.top())
                .w(bounds.size.width)
                .h(bounds.size.height)
                .px(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, _, cx| {
                        s.panes.menu = None;
                        cx.notify();
                    }),
                )
                .child(menu.child(choices)),
        )
    }
}

impl Shell {
    pub(super) fn selecting_other_page(&self) -> bool {
        self.tree
            .view
            .restoring(&self.tree.browser)
            .is_some_and(|visit| self.other_visit() == Some(visit))
    }

    pub(super) fn take_peer_restore(&mut self) -> Option<Load> {
        let visit = self.tree.view.restoring(&self.tree.browser)?;
        if self.panes.other.doc.is_some()
            || self.panes.other.view.restoring(&self.tree.browser) != Some(visit)
        {
            return None;
        }
        let load = self.panes.other.loading.take()?;
        self.panes.other.view.failed();
        Some(load)
    }

    fn restore_target(&self) -> Option<VisitId> {
        self.has_page().then_some(())?;
        let tree = self.active()?.id;
        let pair = self.panes.pairs.get(&tree)?;
        if !pair.valid(tree, &self.forest) {
            return None;
        }
        self.other_visit()
    }

    pub(super) fn restore_other_page(&mut self) {
        if self.panes.other.doc.is_some() || self.panes.other.loading.is_some() {
            return;
        }
        let Some(visit) = self.restore_target() else {
            return;
        };
        self.panes.other.failure = None;
        match self.tree.restore_peer(&mut self.panes.other.view, visit) {
            Ok((_, Target::Native(id))) => {
                if let Err(e) = self.panes.other.view.select_native(
                    &mut self.tree.browser,
                    id,
                    Visibility::Unfocused,
                ) {
                    self.peer_failure(e.to_string());
                }
            }
            Ok((url, target)) => self.panes.other.loading = Some(self.start_load(url, target)),
            Err(error) => self.peer_failure(error.to_string()),
        }
    }

    pub(super) fn bind_peer(&mut self, peer: Option<u32>) {
        if self.panes.other.doc == peer {
            if peer.is_some()
                || (self.panes.other.loading.is_none() && self.panes.other.failure.is_none())
            {
                return;
            }
            let restoring = self.panes.other.view.restoring(&self.tree.browser);
            let failed = self.panes.other.failure.as_ref().map(|(visit, _)| *visit);
            if let Some(visit) = restoring.or(failed)
                && self.restore_target() == Some(visit)
            {
                return;
            }
        }
        if let Some(load) = self.panes.other.loading.take() {
            self.page.send(format!("stop {}", load.id));
        }
        self.panes.other.view.flush_scroll(&mut self.tree.browser);
        self.panes.other.view = self
            .live_pages
            .iter()
            .find(|p| Some(p.document) == peer)
            .map(|p| tree::View::from_document(p.committed.clone()))
            .unwrap_or_default();
        self.panes.other.doc = peer;
        self.panes.other.failure = None;
        self.rebuild();
    }

    pub(super) fn focus_peer(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.panes.other.doc else {
            if let Some(visit) = self.other_visit().filter(|v| self.is_native(*v)) {
                self.navigate(Act::Select(visit), cx);
            }
            return;
        };
        let old = self.document.unwrap_or_default();
        self.blur_reference();
        if let Err(error) = self.panes.other.view.focus(&mut self.tree.browser) {
            self.notice(error.to_string());
            return;
        }
        if self.form_question().is_some() {
            self.cancel();
        }
        self.cancel_permission();
        self.reset_logins();
        self.end_reading();
        self.login_panel = None;
        self.mode = Mode::Read;
        self.error = None;
        std::mem::swap(&mut self.tree.view, &mut self.panes.other.view);
        std::mem::swap(&mut self.loading, &mut self.panes.other.loading);
        std::mem::swap(&mut self.document, &mut self.panes.other.doc);
        self.page.send(format!("show {next} {old}"));
        self.apply_scale(next);
        if let Some((_, message)) = self.panes.other.failure.take() {
            self.notice(message);
        }
        if let Err(error) = self.refresh() {
            self.notice(error.to_string());
        }
        cx.notify();
    }

    pub(super) fn peer_failure(&mut self, message: String) {
        if let Some(load) = self.panes.other.loading.take() {
            self.page.send(format!("stop {}", load.id));
        }
        self.panes.other.view.failed();
        self.panes.other.failure = self.other_visit().map(|visit| (visit, message));
    }

    pub(super) fn observe_peer(&mut self, event: &Event, cx: &mut Context<Self>) -> Result<bool> {
        if self.panes.other.doc.is_none() {
            self.bind_peer(None);
            if self.panes.other.loading.is_none() {
                return Ok(false);
            }
        }
        self.observe_secondary(event, false, cx)
    }

    fn observe_secondary(
        &mut self,
        event: &Event,
        reference: bool,
        cx: &mut Context<Self>,
    ) -> Result<bool> {
        use canopy::address::web_url;
        use canopy::browser::Visibility::Unfocused;
        let side = if reference {
            &mut self.panes.reference.as_mut().unwrap().page
        } else {
            &mut self.panes.other
        };
        let old = side.doc.unwrap_or_default();
        let expected = side.loading.as_ref().map_or(0, |l| l.id);
        let matches_request =
            |request: u32, source: u32| request == expected && (request != 0 || source == old);
        let view = &mut side.view;
        let prior = view.current().map(|d| d.visit);
        let (doc, present) = match event {
            Event::Title { document, title } if *document == old && expected == 0 => {
                view.title(&mut self.tree.browser, title)?;
                self.refresh()?;
                return Ok(true);
            }
            Event::Commit {
                request,
                previous,
                document,
                url,
                history,
            } if matches_request(*request, *previous) => {
                let owner = self.live_pages.iter().find(|p| p.document == *previous);
                let target = side.loading.as_ref().map(|l| l.target);
                view.arrive(
                    &mut self.tree.browser,
                    Unfocused,
                    tree::Arrival {
                        owner,
                        document: *document,
                        target,
                        url: web_url(url)?,
                        snapshot: history,
                    },
                )?;
                (*document, *previous == 0 || target.is_some())
            }
            Event::Selected {
                request,
                document,
                url,
            } if *request == expected
                && let Some(Target::Select {
                    document: wanted,
                    step,
                }) = side.loading.as_ref().map(|l| l.target)
                && *document == wanted =>
            {
                let page = self
                    .live_pages
                    .iter()
                    .find(|p| p.document == wanted)
                    .context("The requested page has closed.")?;
                view.select(
                    &mut self.tree.browser,
                    &page.committed,
                    step,
                    web_url(url)?,
                    Unfocused,
                )?;
                (wanted, true)
            }
            Event::Failed {
                request,
                document,
                code,
            } if matches_request(*request, *document) => {
                if *code == -3 && side.doc.is_some() {
                    view.failed();
                    side.loading = None;
                } else {
                    bail!("Chromium couldn't load this page ({code}).");
                }
                return Ok(true);
            }
            _ => return Ok(false),
        };
        let page = view.current().cloned().context("The other page closed.")?;
        if let Some(prior) = prior
            && let Some(tree) = self.forest.tree_of(prior)
            && let Some(pair) = self.panes.pairs.get_mut(&tree)
            && let Some(side) = pair.side(prior)
        {
            pair.slots[side] = Some(page.visit);
        }
        let (source, history) = match event {
            Event::Commit {
                previous, history, ..
            } => (*previous, Some(history)),
            _ => (doc, None),
        };
        let from = side.loading.take().map_or(prior, |load| load.replace_tab);
        side.failure = None;
        side.doc = Some(doc);
        if present {
            self.page.send(if reference {
                format!("reference {doc}")
            } else {
                format!("present {doc} {old}")
            });
        }
        if reference && self.reference_input() == Some(doc) && present {
            self.page.send(format!("refocus {doc}"));
        }
        self.panes.viewports.remove(&old);
        self.refresh_tab(from, page.visit)?;
        self.remember_document(doc, page, Some(old), source, history, cx);
        self.apply_mute();
        Ok(true)
    }
}

impl Shell {
    /// Starts non-blocking teardown as soon as the main window closes so sync and the
    /// CEF helper shut down in parallel while the compositor finishes unmapping the window.
    pub(super) fn begin_shutdown(&mut self) {
        if self.shutting_down {
            return;
        }
        self.flush_notes();
        self.shutting_down = true;
        self.prints.clear();
        self.text_reads.cancel(None);
        self.cancel_resize();
        if let Some(dir) = &self.dir
            && let Err(error) = self.panes.save_splits(dir)
        {
            eprintln!("Could not save page splits: {error}");
        }
        self.release_reference_page();
        self.panes.other.view.flush_scroll(&mut self.tree.browser);
        self.tree.flush_scroll();
        self.capture.stop();
        self.shares.clear();
        self.passkey = None;
        self.permissions.shutdown();
        self.replication.begin_stop();
        self.page.begin_close();
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.begin_shutdown();
    }
}

#[cfg(test)]
mod viewport_tests {
    use super::*;

    #[test]
    fn same_size_pages_follow_their_own_display_and_paint_source() {
        let mut panes = Panes::default();
        let fast = Some(Duration::from_micros(6944));
        let faster = Some(Duration::from_micros(6061));
        let gpu = Some(Source::CefTexture);
        for (doc, interval, source, expected) in [
            (1, fast, None, Some(60)),
            (1, fast, gpu, Some(144)),
            (2, None, gpu, Some(60)),
            (1, fast, gpu, None),
            (1, faster, gpu, Some(165)),
            (1, fast, Some(Source::CefPaint), Some(60)),
        ] {
            assert_eq!(
                panes.viewport(doc, (800, 600), 1., interval, source),
                expected.map(|fps| format!("viewport {doc} 800 600 {fps} 1"))
            );
        }
    }

    #[test]
    fn moving_one_window_changes_only_its_pages_scale() {
        let mut panes = Panes::default();
        for (doc, scale, changed) in [
            (1, 1., true),
            (2, 2., true),
            (1, 1.5, true),
            (2, 2., false),
            (1, 2., true),
        ] {
            assert_eq!(
                panes.viewport(doc, (900, 600), scale, None, None),
                changed.then(|| format!("viewport {doc} 900 600 60 {scale}"))
            );
        }
    }

    #[test]
    fn viewport_rates_round_to_hz_and_stay_within_limits() {
        for (interval, expected) in [
            (Duration::ZERO, 60),
            (Duration::from_micros(16683), 60),
            (Duration::from_micros(20000), 50),
            (Duration::from_micros(2778), 240),
        ] {
            let command = Panes::default().viewport(
                3,
                (640, 480),
                1.5,
                Some(interval),
                Some(Source::CefTexture),
            );
            assert_eq!(command, Some(format!("viewport 3 640 480 {expected} 1.5")));
        }
    }
}

#[cfg(test)]
mod undo_tests {
    use super::*;
    use canopy::browser::NavigationTarget;

    #[test]
    fn closing_and_reopening_a_native_branch_restores_its_split() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let root = tree.browser.create_note(NavigationTarget::Root, "")?;
        let tab = tree.forest()?.tree_of(root).unwrap();
        let branch = tree
            .browser
            .create_note(NavigationTarget::Branch(tab), "")?;
        tree.act(Act::Select(branch))?;
        tree.view
            .select_native(&mut tree.browser, branch, Visibility::Selected)?;
        let mut panes = Panes {
            enabled: true,
            ..Default::default()
        };
        panes
            .pairs
            .insert(tab, Pair::new(root).place(branch, Placement::Right));
        let mut org = Organization::default();
        org.arrive(tab, None, root);
        org.arrive(tab, None, branch);
        assert_eq!(
            tree.change_with_panes(
                &tree.forest()?,
                Change::ClosePage(branch),
                &mut panes,
                &mut org
            )?,
            Landing::Restore(root)
        );
        assert_eq!(org.tabs(tab), &[root]);
        assert_eq!(panes.peer(tab, root), None);
        tree.act(Act::Select(root))?;
        tree.view
            .select_native(&mut tree.browser, root, Visibility::Selected)?;
        assert_eq!(
            tree.change_with_panes(&tree.forest()?, Change::Undo, &mut panes, &mut org)?,
            Landing::Restore(branch)
        );
        assert_eq!(org.tabs(tab), &[root, branch]);
        assert_eq!(panes.peer(tab, root), Some(branch));
        assert_eq!(
            tree.request(Act::Select(branch), &[])?.unwrap().1,
            Target::Native(branch)
        );
        Ok(())
    }

    #[test]
    fn closing_a_seatless_peer_and_undoing_it_preserves_focus() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let url = Url::parse("https://example.test/")?;
        tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
        tree.commit(true, url.clone())?;
        let tab = tree.forest()?.tabs()[0].id;
        tree.commit(false, url.join("child")?)?;
        let child = tree.current().unwrap().visit;
        assert!(tree.forest()?.visit(tab.root()).unwrap().seat.is_none());
        let pair = Pair::new(tab.root()).place(child, Placement::Right);
        let mut panes = Panes {
            enabled: true,
            ..Default::default()
        };
        panes.pairs.insert(tab, pair);
        let mut org = Organization::default();
        org.arrive(tab, None, tab.root());
        org.arrive(tab, None, child);
        assert_eq!(
            tree.change_with_panes(
                &tree.forest()?,
                Change::ClosePage(tab.root()),
                &mut panes,
                &mut org
            )?,
            Landing::Unchanged
        );
        assert!(panes.pairs.is_empty());
        let rows = org.column(tab).rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0], child);
        assert_eq!(
            tree.change_with_panes(&tree.forest()?, Change::Undo, &mut panes, &mut org)?,
            Landing::Unchanged
        );
        assert_eq!(panes.pairs[&tab], pair);
        assert_eq!(tree.current().unwrap().visit, child);
        assert_eq!(org.column(tab).rows.len(), 2);
        Ok(())
    }

    #[test]
    fn undo_close_restores_split_and_focus_and_drops_a_deleted_peer() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut closed = Organization::default();
        let url = Url::parse("https://example.test/")?;
        tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
        tree.commit(true, url.clone())?;
        let id = tree.forest()?.tabs()[0].id;
        tree.commit(false, url.join("child")?)?;
        let child = tree.current().unwrap().visit;
        let pair = Pair {
            slots: [Some(child), Some(id.root())],
            split: Split::try_from(0.35).unwrap(),
            detached: false,
        };
        let mut panes = Panes {
            enabled: true,
            ..Default::default()
        };
        panes.pairs.insert(id, pair);
        panes.maximized = Some(id);
        panes.prune(&tree.forest()?);
        assert_eq!(panes.maximized, Some(id));
        tree.change_with_panes(&tree.forest()?, Change::Close(id), &mut panes, &mut closed)?;
        panes.prune(&tree.forest()?);
        assert!(panes.pairs.is_empty());
        assert_eq!(panes.maximized, None);
        assert_eq!(
            tree.change_with_panes(&tree.forest()?, Change::Undo, &mut panes, &mut closed)?,
            Landing::Restore(child)
        );
        panes.prune(&tree.forest()?);
        assert_eq!(panes.pairs[&id], pair);
        assert_eq!(panes.maximized, None);

        tree.act(Act::Select(id.root()))?;
        tree.commit(true, url)?;
        tree.change_with_panes(&tree.forest()?, Change::Close(id), &mut panes, &mut closed)?;
        panes.prune(&tree.forest()?);
        tree.delete_history(HistoryTarget::Page(id, child))?;
        assert_eq!(
            tree.change_with_panes(&tree.forest()?, Change::Undo, &mut panes, &mut closed)?,
            Landing::Restore(id.root())
        );
        panes.prune(&tree.forest()?);
        assert!(panes.pairs.is_empty());
        Ok(())
    }

    #[test]
    fn a_restored_third_waits_for_its_pair_and_skips_a_missing_page() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut closed = Organization::default();
        let url = Url::parse("https://example.test/")?;
        tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
        tree.commit(true, url.clone())?;
        let id = tree.forest()?.tabs()[0].id;
        tree.commit(false, url.join("right")?)?;
        let right = tree.current().unwrap().visit;
        tree.commit(false, url.join("third")?)?;
        let third = tree.current().unwrap().visit;
        let layout = ClosedPanes {
            pair: Pair::new(id.root()).place(right, Placement::Right),
            third: Some(ThirdPane {
                visit: third,
                focused: true,
            }),
        };
        let mut panes = Panes {
            enabled: true,
            ..Default::default()
        };
        panes.restore(id, layout);
        tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
        tree.commit(true, url.clone())?;
        let foreground = tree.forest()?.current();
        tree.change_with_panes(&tree.forest()?, Change::Close(id), &mut panes, &mut closed)?;
        panes.prune(&tree.forest()?);
        assert_eq!(
            tree.change_with_panes(&tree.forest()?, Change::Undo, &mut panes, &mut closed)?,
            Landing::Unchanged
        );
        assert_eq!(tree.forest()?.current(), foreground);
        assert_eq!(panes.take_third(&tree.forest()?), None);
        tree.act(Act::Select(right))?;
        tree.commit(true, url.join("right")?)?;
        assert_eq!(panes.take_third(&tree.forest()?), layout.third);
        assert_eq!(panes.take_third(&tree.forest()?), None);
        tree.browser.delete_branch(third)?;
        panes.restore(id, layout);
        panes.prune(&tree.forest()?);
        assert_eq!(panes.take_third(&tree.forest()?), None);
        assert_eq!(panes.pairs[&id], layout.pair);
        Ok(())
    }
}
