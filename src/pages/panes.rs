use super::{Command, Hidden, LivePage, PageEvent, Pages};
use crate::{
    browser::{ForestScope, SourceContext, Step, TreeId, ViewId, VisitId},
    forest::ForestProjection,
    window_layout::Rect,
};
use anyhow::Result;
use gtk::prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use url::Url;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanePair {
    pub left: VisitId,
    pub right: VisitId,
    pub detached: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaneTarget {
    #[serde(skip)]
    Beside,
    Left,
    Right,
    Window,
}

impl PaneTarget {
    pub(super) fn at_edge(view: &gtk::Widget, x: i32, y: i32) -> Option<Self> {
        let width = view.allocated_width();
        const EDGE: i32 = 40;
        if !(0..width).contains(&x) || !(0..view.allocated_height()).contains(&y) {
            None
        } else if x < EDGE {
            Some(Self::Left)
        } else if x >= width - EDGE {
            Some(Self::Right)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
}

impl Side {
    fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

struct Layout {
    tree: TreeId,
    focus: Side,
    other: Option<Rc<LivePage>>,
    window: Option<gtk::Window>,
}

impl Layout {
    fn positions(&self, selected: VisitId) -> Option<PanePair> {
        let other = self.other.as_ref()?.current_visit()?;
        let (left, right) = match self.focus {
            Side::Left => (selected, other),
            Side::Right => (other, selected),
        };
        Some(PanePair {
            left,
            right,
            detached: self.window.is_some(),
        })
    }
}

#[derive(Clone, Copy)]
struct Opening {
    tree: TreeId,
    source: VisitId,
    incoming: ViewId,
    target: PaneTarget,
}

#[derive(Default)]
pub(super) struct Panes {
    setting: std::path::PathBuf,
    enabled: Cell<bool>,
    pair: RefCell<Option<Layout>>,
    opening: Cell<Option<Opening>>,
    parked: RefCell<HashMap<TreeId, PanePair>>,
}

impl Panes {
    pub(super) fn load(directory: &std::path::Path) -> Self {
        let setting = directory.join("experimental-page-windows");
        let enabled = std::fs::read_to_string(&setting).is_ok_and(|s| s.trim() == "on");
        Self {
            setting,
            enabled: Cell::new(enabled),
            ..Self::default()
        }
    }
}

pub(crate) fn split_content(area: Rect) -> [Rect; 2] {
    let bar = 36.min((area.height - 1).max(0));
    let width = ((area.width - 3) / 2).max(1);
    let left = Rect {
        width,
        y: area.y + bar,
        height: area.height - bar,
        ..area
    };
    let right = Rect {
        x: area.x + width + 3,
        width: (area.width - width - 3).max(1),
        ..left
    };
    [left, right]
}

impl Pages {
    pub(crate) fn page_windows(&self) -> bool {
        self.panes.enabled.get()
    }

    pub(crate) fn set_page_windows(&self, enabled: bool) -> Result<()> {
        crate::atomic_file::write(&self.panes.setting, if enabled { "on\n" } else { "off\n" })?;
        self.panes.enabled.set(enabled);
        if !enabled {
            self.panes.parked.borrow_mut().clear();
            if self.panes.opening.get().is_some() {
                self.cancel_candidate();
            }
            self.close_pair();
        }
        Ok(())
    }

    pub(crate) fn unpaired_position(&self) -> Option<PaneTarget> {
        let layout = self.panes.pair.borrow();
        let layout = layout.as_ref()?;
        if layout.other.is_some() {
            return None;
        }
        Some(match (layout.window.is_some(), layout.focus) {
            (true, _) => PaneTarget::Window,
            (_, Side::Left) => PaneTarget::Left,
            (_, Side::Right) => PaneTarget::Right,
        })
    }

    pub(crate) fn place_page(
        &self,
        source: VisitId,
        page: VisitId,
        target: PaneTarget,
    ) -> Result<()> {
        if !self.page_windows() {
            return Ok(());
        }
        if self.busy()
            || self.retired_selected()
            || self
                .branches
                .live
                .borrow()
                .as_ref()
                .and_then(|p| p.current_visit())
                != Some(source)
        {
            return Ok(());
        }
        let peer = self.companion().and_then(|p| p.current_visit());
        if page != source && peer != Some(page) {
            return self.show_beside(source, page, target);
        }
        let destination = match target {
            PaneTarget::Left => Side::Left,
            PaneTarget::Right | PaneTarget::Window => Side::Right,
            PaneTarget::Beside => return Ok(()),
        };
        let focus = if source == page {
            destination
        } else {
            destination.opposite()
        };
        self.cancel_candidate();
        if self.panes.pair.borrow().is_none() {
            let Some(tree) = self.read(|b| b.forest(ForestScope::All))?.tree_of(source) else {
                return Ok(());
            };
            *self.panes.pair.borrow_mut() = Some(Layout {
                tree,
                focus,
                other: None,
                window: None,
            });
        }
        let window = {
            let mut slot = self.panes.pair.borrow_mut();
            let layout = slot.as_mut().unwrap();
            let reattach = layout.focus != focus || target != PaneTarget::Window;
            layout.focus = focus;
            if reattach {
                layout.window.take()
            } else {
                None
            }
        };
        self.return_window(window);
        if target == PaneTarget::Window {
            self.set_detached(true);
        }
        self.place_views();
        self.receive(PageEvent::Changed);
        Ok(())
    }

    fn pane_pair(&self) -> Option<PanePair> {
        self.panes
            .pair
            .borrow()
            .as_ref()?
            .positions(self.branches.live.borrow().as_ref()?.current_visit()?)
    }

    pub(super) fn companion(&self) -> Option<Rc<LivePage>> {
        self.panes.pair.borrow().as_ref()?.other.clone()
    }

    pub(super) fn cancel_opening(&self) {
        self.panes.opening.set(None);
    }

    pub(crate) fn open_link_beside(
        &self,
        parent: VisitId,
        url: Url,
        target: PaneTarget,
    ) -> Result<()> {
        if !self.page_windows() {
            return Ok(());
        }
        let Some(document) = self
            .branches
            .live
            .borrow()
            .as_ref()
            .and_then(|p| p.document())
            .filter(|doc| doc.visit == parent)
        else {
            return Ok(());
        };
        let source = SourceContext {
            page_url: document.page_url,
            citation_url: None,
            link_text: String::new(),
            excerpt: String::new(),
        };
        let visit = self.browser.borrow_mut().queue_link(parent, url, source)?;
        self.receive(PageEvent::Changed);
        self.show_beside(parent, visit, target)
    }

    pub(crate) fn show_beside(
        &self,
        source: VisitId,
        visit: VisitId,
        target: PaneTarget,
    ) -> Result<()> {
        if !self.page_windows() {
            return Ok(());
        }
        if self.busy() {
            self.commands.borrow_mut().push_back(Command::ShowBeside {
                source,
                visit,
                target,
            });
            self.end_hold();
            return Ok(());
        }
        let forest = self.read(|b| b.forest(ForestScope::All))?;
        let Some(tree) = forest.tree_of(source) else {
            return Ok(());
        };
        if source == visit
            || forest.current() != Some(source)
            || forest.tree_of(visit) != Some(tree)
            || !forest.is_drawn(visit)
            || self.retired_selected()
        {
            return Ok(());
        }
        if self
            .companion()
            .is_some_and(|p| p.current_visit() == Some(visit))
        {
            self.focus_other(Step::Switch)?;
            self.set_detached(target == PaneTarget::Window);
            return Ok(());
        }
        self.cancel_continuation();
        self.cancel_candidate();
        self.branches
            .queued
            .borrow_mut()
            .retain(|(_, id)| *id != visit);
        let prepare = |page: &LivePage| {
            self.panes.opening.set(Some(Opening {
                tree,
                source,
                incoming: page.view(),
                target,
            }));
        };
        let retained = self
            .branches
            .hidden
            .borrow()
            .iter()
            .rposition(|h| h.page.current_visit() == Some(visit));
        let waiting = self
            .branches
            .background
            .borrow()
            .iter()
            .position(|h| h.page.background_visit() == Some(visit));
        let page = if let Some(i) = retained {
            self.branches.hidden.borrow_mut().remove(i).page
        } else if let Some(i) = waiting {
            let page = self.branches.background.borrow_mut().remove(i).page;
            page.adopt();
            page
        } else {
            let page = self.prepare_candidate(Some(visit))?;
            prepare(&page);
            if let Err(error) = page.restore_revived(visit) {
                self.cancel_candidate();
                return Err(error);
            }
            return Ok(());
        };
        if page.current_visit().is_none() {
            prepare(&page);
            *self.branches.candidate.borrow_mut() = Some(page);
        } else {
            page.select()?;
            prepare(&page);
            self.promote_live(page);
        }
        self.start_background();
        Ok(())
    }

    pub(super) fn changing_panes(&self, incoming: &LivePage) -> bool {
        self.panes.opening.get().is_some()
            || self.panes.pair.borrow().is_some()
            || incoming.current_visit().is_some_and(|visit| {
                self.panes
                    .parked
                    .borrow()
                    .values()
                    .any(|pair| pair.left == visit || pair.right == visit)
            })
    }

    fn retain_pane(&self, page: Rc<LivePage>) {
        page.native.widget().set_child_visible(false);
        let last_shown = page.last_shown.get();
        self.branches
            .hidden
            .borrow_mut()
            .push(Hidden { page, last_shown });
    }

    pub(super) fn close_pair(&self) {
        let pair = self.panes.pair.borrow_mut().take();
        if let Some(pair) = pair {
            self.return_window(pair.window);
            if let Some(other) = pair.other {
                self.retain_pane(other);
            }
            self.place_views();
        }
    }

    pub(crate) fn single_pane(&self) {
        self.cancel_candidate();
        self.close_pair();
        self.focus();
        self.receive(PageEvent::Changed);
    }

    pub(crate) fn reconcile_panes(&self, forest: &ForestProjection) -> Option<PanePair> {
        let valid = |tree: TreeId, pair: PanePair| {
            pair.left != pair.right
                && [pair.left, pair.right]
                    .into_iter()
                    .all(|id| forest.is_drawn(id) && forest.tree_of(id) == Some(tree))
        };
        self.panes
            .parked
            .borrow_mut()
            .retain(|tree, pair| valid(*tree, *pair));
        let (tree, window) = self
            .panes
            .pair
            .borrow()
            .as_ref()
            .map(|p| (p.tree, p.window.clone()))?;
        let pair = self.pane_pair();
        let selected = forest.current()?;
        if !forest.is_drawn(selected)
            || forest.tree_of(selected) != Some(tree)
            || pair.is_some_and(|p| !valid(tree, p))
        {
            self.close_pair();
            return None;
        }
        if let Some(window) = window {
            if let Some(visit) = forest.visit(pair.map_or(selected, |p| p.right)) {
                let label = visit.label();
                window.set_title(&format!("{label} · Canopy"));
                if let Some(header) = window.titlebar().and_downcast::<gtk::HeaderBar>() {
                    header.set_title(Some(label));
                    header.set_subtitle(Some(visit.url.as_str()));
                }
            }
        }
        pair
    }

    pub(super) fn cancel_stale_opening(&self, selected: VisitId) {
        if self
            .panes
            .opening
            .get()
            .is_some_and(|o| o.source != selected)
        {
            self.cancel_candidate();
        }
    }

    pub(super) fn place_selection(
        &self,
        incoming: &Rc<LivePage>,
        old: Option<Rc<LivePage>>,
    ) -> Option<Rc<LivePage>> {
        if !self.changing_panes(incoming) {
            return old;
        }
        let opening = self.panes.opening.take();
        let Some(id) = incoming.current_visit() else {
            self.close_pair();
            return old;
        };
        if let (Some(request), Some(source)) = (opening, &old) {
            if request.incoming == incoming.view()
                && source.current_visit() == Some(request.source)
                && !source.retired()
            {
                let focus = match request.target {
                    PaneTarget::Left => Side::Left,
                    PaneTarget::Right | PaneTarget::Window => Side::Right,
                    PaneTarget::Beside => self
                        .panes
                        .pair
                        .borrow()
                        .as_ref()
                        .map_or(Side::Right, |p| p.focus.opposite()),
                };
                let replaces_selected = self
                    .panes
                    .pair
                    .borrow()
                    .as_ref()
                    .is_some_and(|layout| layout.focus == focus && layout.other.is_some());
                if replaces_selected {
                    if request.target == PaneTarget::Window {
                        self.set_detached(true);
                        self.sync_window();
                    } else {
                        let window = self
                            .panes
                            .pair
                            .borrow_mut()
                            .as_mut()
                            .and_then(|p| p.window.take());
                        self.return_window(window);
                        self.place_views();
                    }
                    return old;
                }
                let detached =
                    self.unpaired_position() == Some(PaneTarget::Window) && focus == Side::Left;
                if detached {
                    let mut layout = self.panes.pair.borrow_mut();
                    let layout = layout.as_mut().unwrap();
                    layout.focus = focus;
                    layout.other = Some(source.clone());
                } else {
                    self.close_pair();
                    self.install_pair(
                        request.tree,
                        source.clone(),
                        focus,
                        request.target == PaneTarget::Window,
                    );
                }
                return None;
            }
        }
        let Ok(forest) = self.read(|b| b.forest(ForestScope::All)) else {
            self.close_pair();
            return old;
        };
        let current_tree = forest.tree_of(id);
        let last_tree = self.panes.pair.borrow().as_ref().map(|p| p.tree);
        if let Some(tree) = last_tree {
            if Some(tree) == current_tree {
                self.sync_window();
                return old;
            }
            if let Some(positions) = old
                .as_ref()
                .and_then(|p| p.current_visit())
                .and_then(|v| self.panes.pair.borrow().as_ref()?.positions(v))
            {
                self.panes.parked.borrow_mut().insert(tree, positions);
            }
            self.close_pair();
        }
        if let Some(tree) = current_tree {
            let parked = self.panes.parked.borrow_mut().remove(&tree);
            if let Some(pair) = parked {
                let (peer, side) = if id == pair.left {
                    (pair.right, Side::Left)
                } else if id == pair.right {
                    (pair.left, Side::Right)
                } else {
                    return old;
                };
                if forest.tree_of(peer) == Some(tree) && forest.is_drawn(peer) {
                    let mut hidden = self.branches.hidden.borrow_mut();
                    if let Some(i) = hidden
                        .iter()
                        .rposition(|h| h.page.current_visit() == Some(peer))
                    {
                        let other = hidden.remove(i).page;
                        drop(hidden);
                        self.install_pair(tree, other, side, pair.detached);
                    }
                }
            }
        }
        old
    }

    fn install_pair(&self, tree: TreeId, other: Rc<LivePage>, focus: Side, detached: bool) {
        *self.panes.pair.borrow_mut() = Some(Layout {
            tree,
            focus,
            other: Some(other.clone()),
            window: None,
        });
        other.show();
        if detached {
            self.set_detached(true);
        }
        self.place_views();
    }

    pub(super) fn focus_other(&self, step: Step) -> Result<()> {
        if self.retired_selected() {
            return Ok(());
        }
        let Some(next) = self.companion() else {
            return Ok(());
        };
        self.cancel_candidate();
        self.cancel_continuation();
        self.answer_form_return(false);
        next.select_with_step(step)?;
        let Some(old) = self.replace_selected_view(&next) else {
            return Ok(());
        };
        let stamp = self.branches.clock.get() + 1;
        self.branches.clock.set(stamp);
        next.last_shown.set(stamp);
        {
            let mut pair = self.panes.pair.borrow_mut();
            let Some(pair) = pair.as_mut() else {
                return Ok(());
            };
            pair.other = Some(old.clone());
            pair.focus = pair.focus.opposite();
        }
        old.close_find();
        self.receive(PageEvent::Login(super::LoginEvent::NewDocument));
        self.selected_changed();
        next.refresh_login();
        Ok(())
    }

    pub(super) fn pane_rect(&self, view: &gtk::Widget, area: Rect) -> Rect {
        let layout = self.panes.pair.borrow();
        let Some(layout) = layout.as_ref().filter(|l| l.window.is_none()) else {
            return area;
        };
        let side = if layout
            .other
            .as_ref()
            .is_some_and(|p| view == p.native.widget())
        {
            layout.focus.opposite()
        } else if self.is_selected_page_target(view) {
            layout.focus
        } else {
            return area;
        };
        let [left, right] = split_content(area);
        match side {
            Side::Left => left,
            Side::Right => right,
        }
    }

    fn right_pane(&self) -> Option<Rc<LivePage>> {
        let pair = self.panes.pair.borrow();
        let p = pair.as_ref()?;
        match p.focus {
            Side::Left => p.other.clone(),
            Side::Right => self.branches.live.borrow().clone(),
        }
    }

    pub(crate) fn focus_pop_out(&self) -> Result<()> {
        let other = self
            .panes
            .pair
            .borrow()
            .as_ref()
            .is_some_and(|p| p.window.is_some() && p.focus == Side::Left);
        if other {
            self.focus_other(Step::Switch)?;
        }
        Ok(())
    }

    pub(crate) fn destroy_pop_out(&self) {
        let pair = self.panes.pair.borrow_mut().take();
        if let Some(window) = pair.and_then(|p| p.window) {
            window.close();
        }
    }

    fn move_to_main(&self, window: &gtk::Window, visible: bool) {
        if let Some(widget) = window.child() {
            // GtkFixed maps visible children before their x/y properties exist.
            widget.hide();
            window.remove(&widget);
            self.container.put(&widget, 0, 0);
            widget.set_child_visible(visible);
            widget.show();
        }
    }

    fn return_window(&self, window: Option<gtk::Window>) {
        if let Some(window) = window {
            self.move_to_main(&window, true);
            window.close();
        }
    }

    fn sync_window(&self) {
        let window = self
            .panes
            .pair
            .borrow()
            .as_ref()
            .and_then(|p| p.window.clone());
        let (Some(window), Some(right)) = (window, self.right_pane()) else {
            return;
        };
        let view = right.native.widget();
        if window.child().as_ref() == Some(view) {
            return;
        }
        self.move_to_main(&window, false);
        self.container.remove(view);
        view.set_size_request(-1, -1);
        window.add(view);
        view.show();
        window.show_all();
        right.focus();
    }

    pub(crate) fn set_detached(&self, detached: bool) {
        let showing = self
            .panes
            .pair
            .borrow()
            .as_ref()
            .map(|layout| layout.window.is_some());
        if showing != Some(!detached) {
            return;
        }
        if detached {
            let window = gtk::Window::new(gtk::WindowType::Toplevel);
            window.connect_realize(|window| {
                if let Some(surface) = window.window() {
                    if surface.display().type_().name() == "GdkWaylandDisplay" {
                        // Starting EGL during the first Cairo paint can submit a buffer without
                        // an acquire timeline. Wayland then disconnects the entire application.
                        let _ = surface.create_gl_context();
                    }
                }
            });
            let area = self.layout.get().content();
            window.set_default_size((area.width / 2).max(360), area.height.clamp(300, 800));
            window.set_focus_on_map(
                self.panes
                    .pair
                    .borrow()
                    .as_ref()
                    .is_some_and(|p| p.focus == Side::Right),
            );
            let title = gtk::HeaderBar::new();
            title.set_show_close_button(true);
            title.set_title(Some("Canopy"));
            self.pop_out_grip(&window, &title);
            let dock = gtk::Button::with_label("Dock");
            title.pack_start(&dock);
            window.set_titlebar(Some(&title));
            let weak = self.me.clone();
            dock.connect_clicked(move |_| {
                if let Some(pages) = weak.upgrade() {
                    pages.set_detached(false);
                }
            });
            let weak = self.me.clone();
            window.connect_delete_event(move |window, _| {
                if let Some(pages) = weak.upgrade() {
                    pages.dock_window(window);
                }
                glib::Propagation::Proceed
            });
            if let Some(pair) = self.panes.pair.borrow_mut().as_mut() {
                pair.window = Some(window.clone());
            }
            self.receive(PageEvent::PaneWindow(window));
            self.sync_window();
        } else {
            let window = self
                .panes
                .pair
                .borrow()
                .as_ref()
                .and_then(|p| p.window.clone());
            if let Some(window) = window {
                window.close();
            }
            return;
        }
        self.place_views();
        self.receive(PageEvent::Changed);
    }

    fn pop_out_grip(&self, window: &gtk::Window, header: &gtk::HeaderBar) {
        use gtk::gdk::keys::constants::Escape;
        let grip = gtk::EventBox::new();
        grip.set_tooltip_text(Some("Drag to dock this page on the left or right"));
        let dots = gtk::Label::new(None);
        dots.set_markup("<big>⠿</big>");
        grip.add(&dots);
        grip.set_size_request(30, 30);
        header.pack_start(&grip);
        let drag = gtk::GestureDrag::new(&grip);
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);

        let targets = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        for label in ["Left", "Right"] {
            let button = gtk::Button::with_label(label);
            button.set_size_request(68, 32);
            targets.add(&button);
        }
        targets.show_all();
        let held = Rc::new(Cell::new(None));
        let press = held.clone();
        let choices = targets.clone();
        let weak = self.me.clone();
        let title = header.downgrade();
        drag.connect_drag_begin(move |gesture, x, y| {
            let id = weak
                .upgrade()
                .and_then(|pages| pages.right_pane()?.current_visit());
            if let (Some(id), Some(header)) = (id, title.upgrade()) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                press.set(Some((id, x, y)));
                header.set_custom_title(Some(&choices));
            }
        });
        let position = held.clone();
        let hit = move |gesture: &gtk::GestureDrag, dx: f64, dy: f64| {
            let (_, x, y) = position.get()?;
            let grip = gesture.widget()?;
            let mut selected = None;
            for (button, target) in targets
                .children()
                .iter()
                .zip([PaneTarget::Left, PaneTarget::Right])
            {
                let inside = grip
                    .translate_coordinates(button, (x + dx) as i32, (y + dy) as i32)
                    .is_some_and(|(x, y)| {
                        (0..button.allocated_width()).contains(&x)
                            && (0..button.allocated_height()).contains(&y)
                    });
                if inside {
                    selected = Some(target);
                    button.style_context().add_class("suggested-action");
                } else {
                    button.style_context().remove_class("suggested-action");
                }
            }
            selected
        };
        let hover = hit.clone();
        drag.connect_drag_update(move |gesture, dx, dy| {
            hover(gesture, dx, dy);
        });
        let title = header.downgrade();
        let finish = move || {
            let (page, _, _) = held.take()?;
            title.upgrade()?.set_custom_title(None::<&gtk::Widget>);
            Some(page)
        };
        let cancel = finish.clone();
        drag.connect_cancel(move |_, _| {
            cancel();
        });
        let cancel = finish.clone();
        let weak = self.me.clone();
        drag.connect_drag_end(move |gesture, dx, dy| {
            let target = hit(gesture, dx, dy);
            if let (Some(page), Some(target), Some(pages)) = (finish(), target, weak.upgrade()) {
                let selected = pages
                    .branches
                    .live
                    .borrow()
                    .as_ref()
                    .and_then(|p| p.current_visit());
                if let Some(source) = selected
                    .filter(|_| pages.right_pane().and_then(|p| p.current_visit()) == Some(page))
                {
                    if let Err(error) = pages.place_page(source, page, target) {
                        pages.receive(PageEvent::Error(error.to_string()));
                    }
                }
            }
        });
        window.connect_key_press_event(move |_, event| {
            if event.keyval() == Escape && cancel().is_some() {
                drag.reset();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }

    fn dock_window(&self, window: &gtk::Window) {
        let current = self
            .panes
            .pair
            .borrow_mut()
            .as_mut()
            .and_then(|p| p.window.take_if(|w| w == window));
        if current.is_some() {
            if self.companion().is_none() {
                self.panes.pair.borrow_mut().take();
            }
            self.move_to_main(window, true);
            self.place_views();
            self.focus();
            self.receive(PageEvent::Changed);
        }
    }
}
