use super::*;
use gpui::Stateful;

#[derive(Clone, Copy)]
pub(crate) enum PaneAction {
    Address(u32),
    Reload(u32),
    Add(VisitId),
    Switch,
    Maximize(VisitId),
    Restore,
    Dismiss(VisitId),
    Float(VisitId),
    Move(VisitId),
    Fill(VisitId),
    Dock,
    Map(bool),
}

impl PaneAction {
    pub(crate) fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Address(_) => ("search", "Edit address"),
            Self::Reload(_) => ("reload", "Reload"),
            Self::Add(_) => ("focus-right", "Add pane"),
            Self::Switch => ("cycle", "Focus next pane"),
            Self::Maximize(_) => ("expand", "Maximize pane"),
            Self::Restore => ("restore", "Restore panes"),
            Self::Dismiss(_) => ("close", "Dismiss pane and keep page"),
            Self::Float(_) => ("float", "Float in Canopy"),
            Self::Move(_) => ("restore", "Move page…"),
            Self::Fill(_) => ("expand", "Fill the main window with this page"),
            Self::Dock => ("column", "Dock"),
            Self::Map(_) => ("forest", "Tree map"),
        }
    }

    pub(crate) fn run(self, shell: &mut Shell, cx: &mut Context<Shell>) {
        match self {
            Self::Address(doc) => {
                if shell.focus_document(doc, cx) {
                    shell.quick_address(cx);
                }
            }
            Self::Reload(doc) => shell.history_for(doc, Act::Reload, cx),
            Self::Add(visit) => {
                if shell.is_native(visit) {
                    shell.focus_native(visit, cx);
                } else if !shell
                    .doc_for(visit)
                    .is_some_and(|doc| shell.focus_document(doc, cx))
                {
                    return;
                }
                shell.begin_add(cx);
            }
            Self::Switch => shell.switch_pane(cx),
            Self::Maximize(visit) => shell.toggle_maximize(visit, cx),
            Self::Restore => {
                shell.restore_panes();
                cx.notify();
            }
            Self::Dismiss(visit) => shell.dismiss_pane(visit, cx),
            Self::Float(visit) => shell.float_page(Act::Select(visit), cx),
            Self::Move(visit) => {
                let owner = shell
                    .panes
                    .window
                    .filter(|_| shell.detached_focused())
                    .unwrap_or(shell.main_window);
                shell.choose_placement(PlacementSource::Page(visit), owner.window_id(), cx);
            }
            Self::Fill(visit) => shell.show_only(visit, cx),
            Self::Dock => shell.dock(cx),
            Self::Map(detached) => shell.toggle_map(detached, cx),
        }
    }
}

fn control(
    doc: u32,
    name: &'static str,
    tip: &'static str,
    enabled: bool,
    cx: &Context<Shell>,
) -> Stateful<Div> {
    let c = chrome::colors(cx);
    div()
        .id((name, doc as usize))
        .size(px(28.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .when(enabled, |button| {
            button.cursor_pointer().hover(|s| s.bg(rgb(c.hover)))
        })
        .when(!tip.is_empty(), |button| {
            button.tooltip(move |_, cx| cx.new(|_| chrome::Tip(tip.into())).into())
        })
}

fn action_button(doc: u32, action: PaneAction, wide: bool, cx: &Context<Shell>) -> Stateful<Div> {
    let c = chrome::colors(cx);
    let (name, title) = action.label();
    let labeled = matches!(action, PaneAction::Restore | PaneAction::Dock);
    let color = if labeled { c.ink } else { c.muted };
    control(doc, name, title, true, cx)
        .child(chrome::icon(name, 16., color))
        .when(wide && labeled, |button| {
            button
                .w_auto()
                .ml(px(4.))
                .px(px(9.))
                .gap(px(6.))
                .bg(rgb(c.active))
                .text_size(px(12.))
                .text_color(rgb(color))
                .child(title)
        })
        .on_click(cx.listener(move |s, _, _, cx| action.run(s, cx)))
}

impl Shell {
    pub(in crate::app) fn history_buttons(
        &self,
        pane: Option<u32>,
        page: Option<&Visit>,
        cx: &Context<Self>,
    ) -> [Stateful<Div>; 2] {
        let c = chrome::colors(cx);
        let native = page
            .filter(|p| tab_kind(&p.url) != TabKind::Web)
            .map(|p| p.id);
        let doc = pane
            .or_else(|| self.reference_input())
            .or(self.document)
            .filter(|_| native.is_none());
        let (back, forward) = self.history_available(doc, page);
        let arrow = |name, tip, available, action: fn() -> Act| {
            let color = if available { c.muted } else { c.faint };
            control(doc.unwrap_or_default(), name, tip, available, cx)
                .child(chrome::icon(name, 16., color).when(!available, |icon| icon.opacity(0.6)))
                .when(available, |button| {
                    button.on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(id) = native {
                            s.focus_native(id, cx);
                            s.page_command(action(), cx);
                        } else if let Some(doc) = pane {
                            s.history_for(doc, action(), cx);
                        } else {
                            s.page_command(action(), cx);
                        }
                    }))
                })
        };
        [
            arrow("back", "Back", back, || Act::Back),
            arrow("forward", "Forward", forward, || Act::Forward),
        ]
    }

    /// The page's site, with its title where the pane has room for both.
    pub(super) fn pane_identity(
        &self,
        visit: VisitId,
        document: Option<u32>,
        width: f32,
        focused: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        use canopy::naming::{distinct_name, site_key};
        let c = chrome::colors(cx);
        let page = self.forest.visit(visit).unwrap();
        let mut title = self.page_label(visit);
        if self.organization.label(visit).is_none()
            && let Some(pair) = self.pair()
        {
            for other in pair.slots.into_iter().flatten().filter(|v| *v != visit) {
                if let Some(other) = self.forest.visit(other) {
                    title = distinct_name(&title, other.label());
                }
            }
        }
        let url = self
            .live_pages
            .iter()
            .find(|p| Some(p.document) == document)
            .map_or(&page.url, |p| &p.committed.page_url);
        let reference = self.reference_visit() == Some(visit);
        let (load, failure) = if document.is_some() && self.document == document {
            (self.loading.as_ref(), None)
        } else if reference {
            let page = self.panes.reference.as_ref().map(|r| &r.page);
            (page.and_then(|page| page.loading.as_ref()), None)
        } else {
            let other = &self.panes.other;
            (other.loading.as_ref(), other.failure.as_ref())
        };
        let mut address = url.to_string();
        let mut name = site_key(url).to_owned();
        let mut detail = (width >= 620.).then(|| title.clone());
        let mut color = c.muted;
        if self.is_native(visit) {
            address = title.clone();
            name = title;
            detail = None;
        } else if let Some(load) = load {
            address = load.url.to_string();
            name = site_key(&load.url).to_owned();
            detail = Some("Opening…".into());
        } else if let Some((_, message)) = failure {
            detail = Some(message.clone());
            color = c.danger;
        }
        div()
            .id(("pane-address", document.unwrap_or_default() as usize))
            .min_w_0()
            .h(px(28.))
            .px(px(if width >= 340. { 10. } else { 4. }))
            .gap(px(8.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(c.hover)))
            .tooltip(move |_, cx| cx.new(|_| chrome::Tip(address.clone())).into())
            .child(self.visit_icon(page, 16., cx))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight(550.))
                    .text_color(rgb(if focused { c.text } else { c.muted }))
                    .child(name),
            )
            .when_some(detail, |d, detail| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(rgb(color))
                        .child(detail),
                )
            })
    }

    pub(super) fn pane_options(
        &self,
        visit: VisitId,
        doc: u32,
        rect: Bounds<Pixels>,
        menu: Vec<PaneAction>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        control(doc, "more", self.more_tip(), true, cx)
            .child(chrome::icon("more", 16., chrome::colors(cx).muted))
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.is_native(visit) {
                    s.focus_native(visit, cx);
                    s.pane_menu(rect, &menu, cx);
                } else if s.focus_document(doc, cx) {
                    s.pane_menu(rect, &menu, cx);
                }
            }))
    }

    pub(super) fn pane_header(
        &self,
        visit: VisitId,
        document: Option<u32>,
        rect: Bounds<Pixels>,
        first: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        use PaneAction::*;
        let doc = document.unwrap_or_default();
        let native = self.is_native(visit);
        let reference = self.reference_visit() == Some(visit);
        let focused = self.mode.pane_launcher().is_none()
            && self.focused_page().is_some_and(|v| v.id == visit);
        let pair = self.pair();
        let detached = if reference {
            self.has_window_reference()
        } else {
            pair.is_some_and(|p| p.detached && p.slots[1] == Some(visit))
        };
        let mut width = f32::from(rect.size.width);
        let mut start = div();
        if first {
            (start, width) = self.toolbar_start(start, width, cx);
            if self.page.downloading() {
                width -= 52.;
            }
        }
        let mut menu = Vec::new();
        let mut identity = self.pane_identity(visit, document, width, focused, cx);
        // A page that is still opening, or could not, can only be closed.
        let ready = native || document.is_some();
        if ready {
            start = start.children(self.history_buttons(document, self.forest.visit(visit), cx));
        }
        if document.is_some() {
            if width >= 340. {
                start = start.child(action_button(doc, Reload(doc), false, cx));
            } else {
                menu.push(Reload(doc));
            }
        }
        identity = identity.on_click(cx.listener(move |s, _, _, cx| {
            if native {
                s.focus_native(visit, cx);
            } else if document.is_some() {
                Address(doc).run(s, cx);
            }
        }));
        if !reference {
            identity = self.draggable_page(identity, visit, cx).cursor_pointer();
        }
        let mut end = div();
        if document.is_some() && self.document == document {
            end = self.page_indicators(end, width, cx);
        }
        if first {
            end = end
                .children(self.download_button(width, cx))
                .child(self.waiting_button(width < 340., cx));
        }
        let mut tools = Vec::new();
        if detached {
            if !reference {
                menu.push(Fill(visit));
            }
            tools.extend([Dock, Dismiss(visit)]);
        } else if self.panes.maximized.is_some() {
            tools.extend([Switch, Restore]);
        } else if !reference && pair.is_none() {
            tools.push(Add(visit));
        } else {
            if self.can_add_third() || (self.parked_third() && self.other_side().is_some()) {
                menu.push(Add(visit));
            }
            if pair.is_some_and(Pair::complete) {
                menu.push(Maximize(visit));
            }
            if self.other_side().is_some() {
                menu.push(Switch);
            }
            tools.push(Dismiss(visit));
        }
        if !detached {
            menu.push(Float(visit));
        }
        if !reference {
            menu.push(Move(visit));
        }
        menu.push(Map(detached));
        if ready {
            if width < 200. {
                menu.append(&mut tools);
            }
            end = end.child(self.pane_options(visit, doc, rect, menu, cx));
        } else {
            tools.retain(|action| matches!(action, Dismiss(_) | Restore | Dock));
        }
        let end = end
            .children(
                tools
                    .into_iter()
                    .map(|action| action_button(doc, action, width >= 440., cx)),
            )
            .when(first && self.collapsed, |end| {
                end.child(self.profile_button(cx))
            });
        chrome::header_bar(start, identity, end).id(visit.to_string())
    }

    /// The header of a pane that is still choosing its page.
    pub(super) fn launcher_header(&self, first: bool, cx: &mut Context<Self>) -> Div {
        let focused = self.mode.pane_launcher().is_some();
        let c = chrome::colors(cx);
        let mut start = div();
        if first {
            (start, _) = self.toolbar_start(start, 0., cx);
        }
        let title = div()
            .text_size(px(13.))
            .font_weight(gpui::FontWeight(550.))
            .text_color(rgb(if focused { c.text } else { c.muted }))
            .child("New pane");
        let close = self
            .vacant_pane()
            .map(|visit| action_button(0, PaneAction::Dismiss(visit), false, cx));
        chrome::header_bar(start, title, div().children(close))
    }
}
