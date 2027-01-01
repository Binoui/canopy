use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Position {
    Floating,
    Third(TreeId),
    Window,
}

impl Position {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Floating => "Floating",
            Self::Third(_) => "3",
            Self::Window => "Window",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Inactive,
    Active,
    Parked,
}

pub(crate) struct Reference {
    pub(crate) page: Secondary,
    pub(super) position: Position,
    original: Option<(usize, Split)>,
    focus: Focus,
}

impl Reference {
    pub(super) fn docked(&self, tree: TreeId) -> Option<ThirdPane> {
        if self.position != Position::Third(tree) {
            return None;
        }
        Some(ThirdPane {
            visit: self.page.view.visit()?,
            focused: self.focus != Focus::Inactive,
        })
    }
}

impl Shell {
    pub(crate) fn reference_doc(&self) -> Option<u32> {
        self.panes.reference.as_ref()?.page.doc
    }

    pub(crate) fn reference_visit(&self) -> Option<VisitId> {
        self.panes.reference.as_ref()?.page.view.visit()
    }

    pub(crate) fn focused_reference(&self) -> Option<VisitId> {
        let r = self.panes.reference.as_ref()?;
        r.page
            .view
            .current()
            .filter(|_| r.focus == Focus::Active && self.reference_visible())
            .map(|doc| doc.visit)
    }

    pub(crate) fn reference_is_main(&self) -> bool {
        self.reference_visit()
            .is_some_and(|id| Some(id) == self.forest.current())
    }

    pub(in crate::app) fn reference_has_focus(&self) -> bool {
        self.panes
            .reference
            .as_ref()
            .is_some_and(|r| r.focus == Focus::Active && self.reference_visible())
    }

    pub(crate) fn reference_input(&self) -> Option<u32> {
        let r = self.panes.reference.as_ref()?;
        r.page
            .doc
            .filter(|_| r.focus == Focus::Active && self.reference_visible())
    }

    fn home(&self) -> Option<&TreeSummary> {
        let tree = match self.panes.reference.as_ref()?.position {
            Position::Third(tree) => tree,
            _ => self.forest.tree_of(self.reference_visit()?)?,
        };
        self.forest.tree(tree)
    }

    pub(crate) fn third_visible(&self) -> bool {
        matches!(self.panes.reference.as_ref().map(|r| r.position),
            Some(Position::Third(tree)) if self.active().is_some_and(|t| t.id == tree))
            && self.pair().is_some_and(Pair::complete)
    }

    pub(super) fn reference_visible(&self) -> bool {
        let Some(r) = &self.panes.reference else {
            return false;
        };
        match r.position {
            Position::Third(_) => {
                self.third_visible()
                    && self.pages_visible()
                    && !self.map_in(false)
                    && !self.mode.overlay()
            }
            Position::Floating => !self.panes.float_box.collapsed && !self.mode.overlay(),
            Position::Window => !self.map_in(true),
        }
    }

    pub(crate) fn has_window_reference(&self) -> bool {
        self.panes
            .reference
            .as_ref()
            .is_some_and(|r| r.position == Position::Window)
    }

    pub(crate) fn blur_reference(&mut self) {
        self.release_reference(Focus::Inactive);
    }

    pub(crate) fn leave_reference(&mut self, act: &Act) {
        let leaves_tree = match act {
            Act::Select(id) => self.forest.tree_of(*id) != self.active().map(|t| t.id),
            Act::Go(_, canopy::browser::NavigationTarget::Root) => true,
            _ => false,
        };
        if leaves_tree && self.third_visible() {
            self.release_reference(Focus::Parked);
        } else {
            self.blur_reference();
        }
    }

    pub(crate) fn resume_third_focus(&mut self, cx: &mut Context<Self>) {
        if self
            .panes
            .reference
            .as_ref()
            .is_some_and(|r| r.focus == Focus::Parked)
            && self.third_visible()
        {
            self.focus_float(cx);
        }
    }

    fn release_reference(&mut self, next: Focus) {
        if let Some(r) = &mut self.panes.reference
            && r.focus == Focus::Active
        {
            r.focus = next;
            self.page.send("refocus 0".into());
            if self
                .web_drag
                .as_ref()
                .is_some_and(|d| Some(d.document) == r.page.doc)
            {
                self.cancel_web_drag();
            }
        }
    }

    pub(crate) fn focus_float(&mut self, cx: &mut Context<Self>) {
        if self.reference_visible()
            && let Some(r) = &mut self.panes.reference
            && r.page.view.current().is_some()
            && r.focus != Focus::Active
        {
            r.focus = Focus::Active;
            self.mode = Mode::Read;
            self.panes.menu = None;
            self.menu = None;
            self.login_panel = None;
            if let Some(doc) = r.page.doc {
                self.page.send(format!("refocus {doc}"));
            }
            cx.notify();
        }
    }

    pub(crate) fn reference_press(&mut self) {
        if self.document == self.reference_doc() {
            self.tree.page_press();
        } else if let Some(r) = &mut self.panes.reference {
            r.page.view.page_press();
        }
    }

    pub(in crate::app) fn clear_reference(&mut self, cx: &mut Context<Self>) {
        if self.reference_doc().is_some() && self.reference_doc() == self.fullscreen_document() {
            self.exit_fullscreen(true, cx);
        }
        self.release_reference_page();
    }

    pub(super) fn release_reference_page(&mut self) {
        let Some(mut r) = self.panes.reference.take() else {
            return;
        };
        if matches!(r.position, Position::Third(_)) {
            self.restore_panes();
        }
        self.clear_reference_notice();
        self.panes.float_box.cancel();
        if r.focus == Focus::Active {
            self.page.send("refocus 0".into());
        }
        if let Some(load) = r.page.loading.take() {
            self.page.send(format!("stop {}", load.id));
        }
        r.page.view.flush_scroll(&mut self.tree.browser);
        self.page.send("reference 0".into());
        if let Some(doc) = r.page.doc {
            self.panes.viewports.remove(&doc);
            if self.web_drag.as_ref().is_some_and(|d| d.document == doc) {
                self.cancel_web_drag();
            }
        }
        self.rebuild();
    }

    pub(super) fn recover_third(&mut self, cx: &mut Context<Self>) {
        let Some(Position::Third(tree)) = self.panes.reference.as_ref().map(|r| r.position) else {
            return;
        };
        let Some(pair) = self.panes.pairs.get(&tree).copied() else {
            return;
        };
        if !pair.complete() || pair.valid(tree, &self.forest) {
            return;
        }
        let Some(visit) = self.reference_visit() else {
            return;
        };
        for side in 0..2 {
            let mut repaired = pair;
            repaired.slots[side] = Some(visit);
            if repaired.valid(tree, &self.forest) {
                self.panes.pairs.insert(tree, repaired);
                self.clear_reference(cx);
                break;
            }
        }
    }

    pub(super) fn prune_reference(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.panes.reference else {
            return;
        };
        let lost_pair = matches!(r.position, Position::Third(tree)
        if !self.panes.pairs.get(&tree).is_some_and(|pair| {
            pair.complete() && self.reference_visit().is_none_or(|id| {
                self.forest.tree_of(id) == Some(tree) && pair.side(id).is_none()
            })
        }));
        let closed = r.page.doc.is_some_and(|doc| {
            !self
                .live_pages
                .iter()
                .any(|p| p.document == doc && p.is_open(&self.forest))
        });
        let closed_native = r.page.view.native().is_some_and(|id| {
            self.forest.is_settled(id)
                || self.organization.closed.contains(&id)
                || self
                    .forest
                    .tree_of(id)
                    .and_then(|tree| self.forest.tree(tree))
                    .is_none_or(|t| !t.place.is_tab())
        });
        if lost_pair || closed || closed_native {
            self.clear_reference(cx);
        } else if !self.reference_visible() {
            self.blur_reference();
        }
    }

    pub(crate) fn close_float(&mut self, cx: &mut Context<Self>) {
        self.exit_fullscreen(true, cx);
        if self.has_window_reference()
            && let Some(tree) = self.home().map(|t| t.id)
            && let Some(pair) = self.panes.pairs.get_mut(&tree)
        {
            pair.detached = false;
        }
        self.clear_reference(cx);
        cx.notify();
    }

    pub(crate) fn collapse_float(&mut self, cx: &mut Context<Self>) {
        if !self
            .panes
            .reference
            .as_ref()
            .is_some_and(|r| r.position == Position::Floating)
        {
            return;
        }
        self.panes.float_box.collapsed = !self.panes.float_box.collapsed;
        if self.panes.float_box.collapsed {
            self.blur_reference();
        } else {
            self.focus_float(cx);
        }
        cx.notify();
    }

    pub(crate) fn toggle_float(&mut self, cx: &mut Context<Self>) {
        if self.parked_third() {
            return self.show_reference(cx);
        }
        if self.third_visible() {
            if let Some(visit) = self.reference_visit() {
                self.float_page(Act::Select(visit), cx);
            }
        } else if self.reference_visit().is_some() {
            self.dock_float(cx);
        } else if let Some(visit) = self.forest.current() {
            self.float_page(Act::Select(visit), cx);
        }
    }

    pub(crate) fn float_page(&mut self, act: Act, cx: &mut Context<Self>) {
        self.open_reference(act, Position::Floating, cx);
    }

    pub(crate) fn add_pane(&mut self, act: Act, cx: &mut Context<Self>) {
        if self.can_add_third()
            && let Some(tree) = self.active()
        {
            let tree = tree.id;
            self.mode = Mode::Read;
            self.open_reference(act, Position::Third(tree), cx);
        }
    }

    pub(super) fn lift_from_three(&mut self, visit: VisitId, cx: &mut Context<Self>) -> bool {
        if !self.third_visible() {
            return false;
        }
        let (Some(third), Some(home)) = (self.reference_visit(), self.active()) else {
            return false;
        };
        if self.reference_doc().is_none() && !self.is_native(third) {
            return false;
        }
        let doc = self.reference_doc().unwrap_or_default();
        let tree = home.id;
        let Some(side) = self.pair().and_then(|pair| pair.side(visit)) else {
            return false;
        };
        if self.forest.current() == Some(visit) {
            self.focus_peer(cx);
        }
        if self.other_visit() != Some(visit) {
            return false;
        }
        if self.panes.other.doc.is_none() {
            if !self.is_native(visit) {
                return false;
            }
            let Ok(page) = self.reference_page(visit) else {
                return false;
            };
            self.panes.other = page;
        }
        let lifted = self.panes.other.doc.unwrap_or_default();
        self.blur_reference();
        let pair = self.panes.pairs.get_mut(&tree).unwrap();
        pair.slots[side] = Some(third);
        let reference = self.panes.reference.as_mut().unwrap();
        std::mem::swap(&mut self.panes.other, &mut reference.page);
        reference.position = Position::Floating;
        reference.original = Some((side, pair.split));
        self.panes.float_box.collapsed = false;
        self.page.send(format!("reference {lifted}"));
        self.page.send(format!("companion {doc}"));
        self.rebuild();
        true
    }

    fn reference_page(&mut self, visit: VisitId) -> Result<Secondary> {
        if self.is_native(visit) {
            let mut page = Secondary::default();
            self.tree.restore_peer(&mut page.view, visit)?;
            page.view
                .select_native(&mut self.tree.browser, visit, Visibility::Unfocused)?;
            return Ok(page);
        }
        let doc = self.doc_for(visit).context("The page has closed.")?;
        self.page.send(format!("reference {doc}"));
        if self.panes.other.doc == Some(doc) {
            self.page.send("companion 0".into());
            return Ok(std::mem::take(&mut self.panes.other));
        }
        let live = self
            .live_pages
            .iter()
            .find(|p| p.document == doc)
            .context("The page has closed.")?;
        Ok(Secondary {
            doc: Some(doc),
            view: tree::View::from_document(live.committed.clone()),
            ..Default::default()
        })
    }

    fn open_reference(&mut self, act: Act, position: Position, cx: &mut Context<Self>) {
        self.exit_fullscreen(true, cx);
        self.restore_panes();
        self.panes.menu = None;
        self.map = None;
        cx.notify();
        if let Act::Select(visit) = act
            && position == Position::Floating
            && self.lift_from_three(visit, cx)
        {
            return self.focus_float(cx);
        }
        if self.panes.reference.is_some() {
            if let Act::Select(visit) = act
                && self.reference_visit() == Some(visit)
            {
                self.panes.float_box.collapsed = false;
                self.panes.reference.as_mut().unwrap().position = position;
                self.focus_float(cx);
            } else {
                self.reference_conflict();
            }
            return;
        }

        if self.pair().is_some_and(|p| p.detached)
            && !matches!(&act, Act::Select(v) if self.pane_label(*v).is_some())
        {
            return self.notice("Dock the separate window first.".into());
        }
        self.panes.float_box.collapsed = false;
        let mut original = None;
        let page = if let Act::Select(visit) = act
            && (self.doc_for(visit).is_some() || self.is_native(visit))
        {
            if self.forest.current() == Some(visit) && self.other_visit().is_some() {
                self.focus_peer(cx);
                if self.forest.current() == Some(visit) {
                    return;
                }
            }
            let page = match self.reference_page(visit) {
                Ok(page) => page,
                Err(e) => return self.notice(e.to_string()),
            };
            if let Some(tree) = self.forest.tree_of(visit)
                && let Some(pair) = self.panes.pairs.get(&tree)
                && let Some(side) = pair.side(visit)
            {
                original = Some((side, pair.split));
                self.panes.pairs.remove(&tree);
            }
            page
        } else {
            if let Act::Select(visit) = act
                && self.form_in_flight(visit)
            {
                return self.notice("Wait for the form to finish loading first.".into());
            }
            let mut page = Secondary::default();
            match page.view.request(
                &mut self.tree.browser,
                &self.tree.audible,
                &self.organization,
                act,
                &[],
            ) {
                Ok(Some((_, Target::Native(id)))) => {
                    if let Err(e) =
                        page.view
                            .select_native(&mut self.tree.browser, id, Visibility::Unfocused)
                    {
                        return self.notice(e.to_string());
                    }
                }
                Ok(Some((url, target))) => page.loading = Some(self.start_load(url, target)),
                Ok(None) => return,
                Err(error) => return self.notice(error.to_string()),
            }
            page
        };

        self.panes.reference = Some(Reference {
            focus: if page.doc.is_none() && matches!(position, Position::Third(_)) {
                Focus::Active
            } else {
                Focus::Inactive
            },
            page,
            position,
            original,
        });
        self.rebuild();
        self.focus_float(cx);
    }

    pub(crate) fn dock_float(&mut self, cx: &mut Context<Self>) {
        self.exit_fullscreen(true, cx);
        let (Some(visit), Some(home)) = (self.reference_visit(), self.home()) else {
            return;
        };
        let tree = home.id;
        let here = self.active().is_some_and(|a| a.id == tree);
        let anchor = if here {
            self.forest.current().unwrap()
        } else {
            home.last_visit
        };
        self.map = None;
        self.blur_reference();
        self.panes.float_box.cancel();
        if anchor == visit || self.has_window_reference() {
            self.close_float(cx);
        } else if self
            .panes
            .pairs
            .get(&tree)
            .is_some_and(|p| p.side(anchor).is_some() && p.slots.iter().all(Option::is_some))
        {
            self.restore_panes();
            self.panes.reference.as_mut().unwrap().position = Position::Third(tree);
        } else {
            let r = self.panes.reference.as_ref().unwrap();
            let (side, split) = r.original.unwrap_or((1, Split::default()));
            let mut pair = Pair::new(anchor);
            pair.slots[side] = Some(visit);
            pair.slots[1 - side] = Some(anchor);
            pair.split = split;
            self.panes.pairs.insert(tree, pair);
            if here {
                self.sync_peer();
                if let Some(r) = &mut self.panes.reference {
                    std::mem::swap(&mut self.panes.other, &mut r.page);
                }
            }
            self.clear_reference(cx);
        }
        if !here {
            self.navigate(Act::Select(anchor), cx);
        }
        cx.notify();
    }

    pub(crate) fn reference_navigation(&mut self, act: Act, cx: &mut Context<Self>) {
        self.exit_fullscreen(true, cx);
        if self.reference_is_main() {
            return self.navigate(act, cx);
        }
        let Some(r) = &mut self.panes.reference else {
            return;
        };
        if let Some(load) = r.page.loading.take() {
            self.page.send(format!("stop {}", load.id));
            r.page.view.failed();
        }
        let replace_tab = r
            .page
            .view
            .visit()
            .filter(|_| act.replaces_tab() && r.page.view.native().is_none());
        let request = r.page.view.request(
            &mut self.tree.browser,
            &self.tree.audible,
            &self.organization,
            act,
            &self.live_pages,
        );
        let (url, target) = match request {
            Ok(Some(request)) => request,
            Ok(None) => return,
            Err(error) => return self.notice(error.to_string()),
        };
        let target = match target {
            Target::Native(id) => {
                if Some(id) == self.forest.current() || Some(id) == self.other_visit() {
                    self.panes.reference.as_mut().unwrap().page.view.failed();
                    self.blur_reference();
                    if Some(id) == self.other_visit() {
                        self.focus_peer(cx);
                    }
                    return;
                }
                let page = &mut self.panes.reference.as_mut().unwrap().page;
                if let Err(e) =
                    page.view
                        .select_native(&mut self.tree.browser, id, Visibility::Unfocused)
                {
                    return self.notice(e.to_string());
                }
                page.doc = None;
                self.page.send("reference 0".into());
                if let Err(e) = self.refresh_tab(replace_tab, id) {
                    self.notice(e.to_string());
                }
                cx.notify();
                return;
            }
            Target::Select { document, .. }
                if Some(document) == self.document || Some(document) == self.panes.other.doc =>
            {
                r.page.view.failed();
                self.blur_reference();
                if Some(document) == self.panes.other.doc {
                    self.focus_peer(cx);
                }
                return;
            }
            Target::Traverse { document, post, .. } if post || Some(document) != r.page.doc => {
                r.page.view.failed();
                return self.notice("Dock the page to return to this history entry.".into());
            }
            Target::Reload {
                document,
                scroll,
                bypass_cache,
            } if !bypass_cache || Some(document) != r.page.doc => Target::Load { scroll },
            other => other,
        };
        let mut load = self.start_load(url, target);
        load.replace_tab = replace_tab;
        self.panes.reference.as_mut().unwrap().page.loading = Some(load);
        cx.notify();
    }

    pub(crate) fn observe_reference(&mut self, event: &Event, cx: &mut Context<Self>) -> bool {
        let Some(r) = &self.panes.reference else {
            return false;
        };
        if r.page.doc.is_some() && r.page.doc == self.document {
            return false;
        }
        match self.observe_secondary(event, true, cx) {
            Ok(handled) => handled,
            Err(error) => {
                self.clear_reference(cx);
                self.notice(error.to_string());
                true
            }
        }
    }

    pub(crate) fn parked_third(&self) -> bool {
        matches!(self.panes.reference.as_ref().map(|r| r.position), Some(Position::Third(tree)) if self.active().is_some_and(|t| t.id != tree))
    }

    pub(crate) fn reference_details(&self) -> Option<(String, String)> {
        let r = self.panes.reference.as_ref()?;
        let title = self
            .reference_visit()
            .and_then(|v| self.forest.visit(v))
            .map(|v| v.label().to_owned())
            .or_else(|| r.page.loading.as_ref().map(|load| load.url.to_string()))?;
        let owner = self
            .home()
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Opening page…".into());
        Some((title, owner))
    }

    pub(crate) fn show_reference(&mut self, cx: &mut Context<Self>) {
        self.clear_reference_notice();
        self.map = None;
        if self.parked_third()
            && let Some(home) = self.home()
        {
            return self.navigate(Act::Select(home.last_visit), cx);
        }
        if self.has_window_reference()
            && let Some(handle) = self.panes.window
        {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            });
        }
        self.panes.float_box.collapsed = false;
        self.focus_float(cx);
        cx.notify();
    }

    fn dock_label(&self) -> String {
        match self.home() {
            Some(home) if self.active().is_none_or(|t| t.id != home.id) => {
                format!("Dock in {}", home.title)
            }
            _ => "Dock".into(),
        }
    }

    pub(crate) fn reference_overlay(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let r = self.panes.reference.as_ref()?;
        if r.position != Position::Floating || self.mode.screen() {
            return None;
        }
        let (title, _) = self.reference_details()?;
        let dock = self.dock_label();
        Some(self.floating_view(bounds, window, title, dock, r.focus == Focus::Active, cx))
    }
}

impl Shell {
    pub(crate) fn viewing(&self, doc: u32) -> bool {
        [self.document, self.panes.other.doc, self.reference_doc()].contains(&Some(doc))
    }

    pub(crate) fn can_add_third(&self) -> bool {
        self.panes.reference.is_none() && self.pair().is_some_and(Pair::complete)
    }

    pub(crate) fn raise_reference(&mut self, visit: VisitId, cx: &mut Context<Self>) -> bool {
        if self.reference_visit() != Some(visit)
            || self.has_window_reference()
            || self.home().map(|t| t.id) != self.active().map(|t| t.id)
        {
            return false;
        }
        self.panes.float_box.collapsed = false;
        self.mode = Mode::Read;
        if !self.reference_visible() {
            return false;
        }
        self.focus_float(cx);
        cx.notify();
        true
    }

    pub(crate) fn transfer_reference(&mut self, previous: Option<VisitId>) {
        if let Some(tree) = previous.and_then(|id| self.forest.tree_of(id))
            && self.active().is_some_and(|t| t.id != tree)
            && self.panes.reference.is_none()
            && let Some(pair) = self.panes.pairs.get(&tree).copied().filter(|p| p.detached)
            && let Some(visit) = pair.slots[1]
            && let Ok(page) = self.reference_page(visit)
        {
            self.panes.reference = Some(Reference {
                page,
                position: Position::Window,
                original: Some((1, pair.split)),
                focus: Focus::Inactive,
            });
        }
    }

    pub(super) fn reference_pane(
        &mut self,
        rect: Bounds<Pixels>,
        origin: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = chrome::colors(cx);
        let pane = div()
            .absolute()
            .left(rect.left() - origin.x)
            .top(rect.top() - origin.y)
            .w(rect.size.width);
        let view = content_bounds(rect);
        let visit = self.reference_visit();
        let first = !self.has_window_reference() && self.panes.maximized.is_some();
        let content = if let Some(visit) = visit.filter(|v| self.is_native(*v)) {
            self.native_pane(visit, cx).size_full()
        } else if let Some(doc) = self.reference_doc() {
            self.web_view(doc, view, CARD, window, cx)
        } else {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(rgb(c.muted))
                .child("Opening page…")
                .child(
                    div()
                        .id("cancel-reference")
                        .cursor_pointer()
                        .rounded(px(8.))
                        .px_3()
                        .py_1()
                        .bg(rgb(c.tile))
                        .hover(|s| s.bg(rgb(c.border)))
                        .child("Cancel")
                        .on_click(cx.listener(|s, _, _, cx| s.close_float(cx))),
                )
        };
        let header = match visit {
            Some(visit) => self
                .pane_header(visit, self.reference_doc(), rect, first, cx)
                .into_any_element(),
            None => div().h(px(BAR)).into_any_element(),
        };
        let marked = visit.is_some_and(|visit| self.marked(Some(visit)));
        pane.child(header).child(
            card(content, marked, cx)
                .w(view.size.width)
                .h(view.size.height),
        )
    }
}
