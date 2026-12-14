use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Position {
    Floating,
    Third,
    Window,
}

impl Position {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Floating => "Floating",
            Self::Third => "Third",
            Self::Window => "Window",
        }
    }
}

pub(crate) struct Reference {
    pub(crate) page: Secondary,
    pub(super) position: Position,
    original: Option<(usize, Split)>,
    focused: bool,
}

impl Shell {
    pub(crate) fn reference_doc(&self) -> Option<u32> {
        self.panes.reference.as_ref()?.page.doc
    }

    pub(crate) fn reference_visit(&self) -> Option<VisitId> {
        let view = &self.panes.reference.as_ref()?.page.view;
        view.current()
            .map(|d| d.visit)
            .or_else(|| view.restoring(&self.tree.browser))
    }

    pub(crate) fn reference_input(&self) -> Option<u32> {
        self.panes
            .reference
            .as_ref()
            .filter(|r| r.focused)?
            .page
            .doc
    }

    fn home(&self) -> Option<&TreeSummary> {
        self.forest
            .tree(self.forest.tree_of(self.reference_visit()?)?)
    }

    pub(crate) fn third_visible(&self) -> bool {
        self.panes
            .reference
            .as_ref()
            .is_some_and(|r| r.position == Position::Third)
            && self
                .home()
                .is_some_and(|t| self.active().is_some_and(|a| a.id == t.id))
    }

    pub(crate) fn has_window_reference(&self) -> bool {
        self.panes
            .reference
            .as_ref()
            .is_some_and(|r| r.position == Position::Window)
    }

    pub(crate) fn blur_reference(&mut self) {
        if let Some(r) = &mut self.panes.reference
            && r.focused
        {
            r.focused = false;
            self.page.send("refocus 0".into());
            if self.pressed == r.page.doc {
                self.pressed = None;
            }
        }
    }

    pub(crate) fn focus_float(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.panes.reference
            && let Some(doc) = r.page.doc
            && !r.focused
            && !(r.position == Position::Floating && self.panes.float_box.collapsed)
        {
            r.focused = true;
            self.mode = Mode::Read;
            self.panes.menu = None;
            self.menu = None;
            self.login_panel = None;
            self.page.send(format!("refocus {doc}"));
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

    pub(super) fn clear_reference(&mut self) {
        let Some(mut r) = self.panes.reference.take() else {
            return;
        };
        self.panes.float_box.cancel();
        if let Some(load) = r.page.loading.take() {
            self.page.send(format!("stop {}", load.id));
        }
        self.panes.retired = r.page.frame.take();
        r.page.view.flush_scroll(&mut self.tree.browser);
        self.page.send("reference 0".into());
        if let Some(doc) = r.page.doc {
            self.panes.sizes.remove(&doc);
            if self.pressed == Some(doc) {
                self.pressed = None;
            }
        }
        self.rebuild();
    }

    pub(super) fn prune_reference(&mut self) {
        if let Some(doc) = self.reference_doc()
            && !self
                .live_pages
                .iter()
                .any(|p| p.document == doc && p.is_open(&self.forest))
        {
            self.clear_reference();
        }
    }

    pub(crate) fn close_float(&mut self, cx: &mut Context<Self>) {
        if self.has_window_reference()
            && let Some(tree) = self.home().map(|t| t.id)
            && let Some(pair) = self.panes.pairs.get_mut(&tree)
        {
            pair.detached = false;
        }
        self.clear_reference();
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
        if self.third_visible()
            && let Some(visit) = self.reference_visit()
        {
            self.float_page(Act::Select(visit), cx);
        } else if self.reference_doc().is_some() {
            self.dock_float(cx);
        } else if let Some(visit) = self.forest.current() {
            self.float_page(Act::Select(visit), cx);
        }
    }

    pub(crate) fn float_page(&mut self, act: Act, cx: &mut Context<Self>) {
        self.open_reference(act, Position::Floating, cx);
    }

    pub(crate) fn add_pane(&mut self, act: Act, cx: &mut Context<Self>) {
        self.open_reference(act, Position::Third, cx);
    }

    pub(super) fn lift_from_three(&mut self, visit: VisitId, cx: &mut Context<Self>) -> bool {
        if !self.third_visible() {
            return false;
        }
        let (Some(third), Some(doc), Some(home)) =
            (self.reference_visit(), self.reference_doc(), self.active())
        else {
            return false;
        };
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
        let Some(lifted) = self.panes.other.doc else {
            return false;
        };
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

    fn open_reference(&mut self, act: Act, position: Position, cx: &mut Context<Self>) {
        self.panes.menu = None;
        self.map = None;
        cx.notify();
        if let Act::Select(visit) = act
            && position == Position::Floating
            && self.lift_from_three(visit, cx)
        {
            return self.focus_float(cx);
        }
        if let Some(r) = &self.panes.reference {
            if let Act::Select(visit) = act
                && self.reference_visit() == Some(visit)
            {
                self.panes.float_box.collapsed = false;
                self.panes.reference.as_mut().unwrap().position = position;
                self.focus_float(cx);
            } else {
                self.notice(format!(
                    "Close the {} page first.",
                    r.position.label().to_lowercase()
                ));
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
            && let Some(doc) = self.doc_for(visit)
        {
            if self.document == Some(doc) && self.panes.other.doc.is_some() {
                self.focus_peer(cx);
                if self.document == Some(doc) {
                    return;
                }
            }
            self.page.send(format!("reference {doc}"));
            let page = if self.panes.other.doc == Some(doc) {
                let page = std::mem::take(&mut self.panes.other);
                self.page.send("companion 0".into());
                page
            } else {
                let Some(live) = self.live_pages.iter().find(|p| p.document == doc) else {
                    return;
                };
                Secondary {
                    doc: Some(doc),
                    view: tree::View::from_document(live.committed.clone()),
                    ..Default::default()
                }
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
            let mut page = Secondary::default();
            match page
                .view
                .request(&mut self.tree.browser, &self.tree.audible, act, &[])
            {
                Ok(Some((url, target))) => page.loading = Some(self.start_load(url, target)),
                Ok(None) => return,
                Err(error) => return self.notice(error.to_string()),
            }
            page
        };

        self.panes.reference = Some(Reference {
            page,
            position,
            original,
            focused: false,
        });
        self.rebuild();
        self.focus_float(cx);
    }

    pub(crate) fn dock_float(&mut self, cx: &mut Context<Self>) {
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
            self.panes.reference.as_mut().unwrap().position = Position::Third;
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
            self.clear_reference();
        }
        if !here {
            self.navigate(Act::Select(anchor), cx);
        }
        cx.notify();
    }

    pub(crate) fn reference_navigation(&mut self, act: Act, cx: &mut Context<Self>) {
        if self.reference_input() == self.document {
            return self.navigate(act, cx);
        }
        let Some(r) = &mut self.panes.reference else {
            return;
        };
        if let Some(load) = r.page.loading.take() {
            self.page.send(format!("stop {}", load.id));
            r.page.view.failed();
        }
        let request = r.page.view.request(
            &mut self.tree.browser,
            &self.tree.audible,
            act,
            &self.live_pages,
        );
        let (url, target) = match request {
            Ok(Some(request)) => request,
            Ok(None) => return,
            Err(error) => return self.notice(error.to_string()),
        };
        let target = match target {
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
            Target::Reload { scroll, .. } => Target::Load { scroll },
            other => other,
        };
        let load = self.start_load(url, target);
        self.panes.reference.as_mut().unwrap().page.loading = Some(load);
        cx.notify();
    }

    pub(crate) fn observe_reference(&mut self, event: &Event) -> bool {
        let Some(r) = &self.panes.reference else {
            return false;
        };
        if r.page.doc.is_some() && r.page.doc == self.document {
            return false;
        }
        match self.observe_secondary(event, true) {
            Ok(handled) => handled,
            Err(error) => {
                self.clear_reference();
                self.notice(error.to_string());
                true
            }
        }
    }

    pub(crate) fn reference_overlay(
        &mut self,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let r = self.panes.reference.as_ref()?;
        if r.position != Position::Floating || self.mode.overlay() {
            return None;
        }
        let title = self
            .reference_visit()
            .and_then(|visit| self.forest.visit(visit))
            .map(|page| page.label().to_owned())
            .or_else(|| r.page.loading.as_ref().map(|load| load.url.to_string()))?;
        let dock = match self.home() {
            Some(home) if self.active().is_none_or(|t| t.id != home.id) => {
                format!("Dock in {}", home.title)
            }
            _ => "Dock".into(),
        };
        Some(self.floating_view(bounds, r.page.doc, title, dock, r.focused, cx))
    }
}

impl Shell {
    pub(crate) fn viewing(&self, doc: u32) -> bool {
        [self.document, self.panes.other.doc, self.reference_doc()].contains(&Some(doc))
    }

    pub(crate) fn can_add_third(&self) -> bool {
        self.panes.reference.is_none()
            && self
                .pair()
                .is_some_and(|p| !p.detached && p.slots.iter().all(Option::is_some))
    }

    pub(crate) fn raise_reference(&mut self, visit: VisitId, cx: &mut Context<Self>) -> bool {
        if self.reference_visit() != Some(visit)
            || self.has_window_reference()
            || self.home().map(|t| t.id) != self.active().map(|t| t.id)
        {
            return false;
        }
        self.panes.float_box.collapsed = false;
        self.focus_float(cx);
        cx.notify();
        true
    }

    pub(crate) fn transfer_reference(&mut self, next: u32, previous: Option<VisitId>) {
        if let Some(tree) = previous.and_then(|id| self.forest.tree_of(id))
            && self.active().is_some_and(|t| t.id != tree)
            && self.panes.reference.is_none()
            && let Some(pair) = self.panes.pairs.get(&tree).filter(|p| p.detached)
            && let Some(visit) = pair.slots[1]
            && let Some(doc) = self.doc_for(visit)
            && let Some(page) = self.live_pages.iter().find(|p| p.document == doc)
        {
            self.page.send(format!("reference {doc}"));
            let page = if self.panes.other.doc == Some(doc) {
                std::mem::take(&mut self.panes.other)
            } else {
                Secondary {
                    doc: Some(doc),
                    view: tree::View::from_document(page.committed.clone()),
                    ..Default::default()
                }
            };
            self.panes.reference = Some(Reference {
                page,
                position: Position::Window,
                original: Some((1, pair.split)),
                focused: false,
            });
        }
        if let Some(r) = &mut self.panes.reference
            && r.page.doc == self.document
            && self.document.is_some()
            && self.document != Some(next)
        {
            r.page.frame = self.frame.take();
        }
    }

    pub(super) fn reference_pane(
        &mut self,
        rect: Bounds<Pixels>,
        origin: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = chrome::colors(cx);
        let mut pane = div()
            .absolute()
            .left(rect.left() - origin.x)
            .top(rect.top() - origin.y)
            .w(rect.size.width)
            .h(rect.size.height)
            .bg(rgb(c.bg))
            .flex()
            .flex_col()
            .overflow_hidden();
        let Some(doc) = self.reference_doc() else {
            return pane.items_center().justify_center().child("Opening page…");
        };
        let external = self.has_window_reference();
        let title = self
            .reference_visit()
            .and_then(|v| self.forest.visit(v))
            .map(|v| v.label().to_owned())
            .unwrap_or_default();
        let focused = self.reference_input().is_some();
        let button = |id: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .rounded_md()
                .hover(|s| s.bg(rgb(c.hover)))
        };
        let bar = div()
            .w_full()
            .h(px(PANE_BAR))
            .flex_shrink_0()
            .bg(rgb(c.chrome))
            .px(px(7.))
            .flex()
            .gap_1()
            .items_center()
            .border_b(px(if focused { 2. } else { 1. }))
            .border_color(rgb(if focused { c.green } else { c.border }))
            .child(div().min_w_0().flex_1().truncate().child(title))
            .child(
                button("move-reference")
                    .px_2()
                    .text_color(rgb(c.ink))
                    .child(if external { "Dock" } else { "Float" })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if external {
                            s.dock_float(cx);
                        } else if let Some(v) = s.reference_visit() {
                            s.float_page(Act::Select(v), cx);
                        }
                    })),
            )
            .child(
                button("close-reference")
                    .w(px(28.))
                    .child(chrome::icon("close", 16., c.muted))
                    .on_click(cx.listener(|s, _, _, cx| s.close_float(cx))),
            );
        pane = pane.child(bar);
        pane.child(self.web_view(doc, content_bounds(rect, true), cx))
    }
}
