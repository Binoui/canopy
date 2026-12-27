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
    Fill(VisitId),
    Dock,
    Map(bool),
}

impl PaneAction {
    pub(crate) fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Address(_) => ("search", "Edit address"),
            Self::Reload(_) => ("reload", "Reload"),
            Self::Add(_) => ("plus", "Add pane"),
            Self::Switch => ("cycle", "Focus next pane"),
            Self::Maximize(_) => ("expand", "Maximize pane"),
            Self::Restore => ("restore", "Restore panes"),
            Self::Dismiss(_) => ("close", "Dismiss pane and keep page"),
            Self::Float(_) => ("float", "Float in Canopy"),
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
        .w(px(26.))
        .h(px(29.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .when(enabled, |button| {
            button.cursor_pointer().hover(|s| s.bg(rgb(c.hover)))
        })
        .tooltip(move |_, cx| cx.new(|_| chrome::Tip(tip.into())).into())
}

fn action_button(doc: u32, action: PaneAction, wide: bool, cx: &Context<Shell>) -> Stateful<Div> {
    let c = chrome::colors(cx);
    let (name, title) = action.label();
    let labeled = matches!(action, PaneAction::Restore | PaneAction::Dock);
    let accent = labeled || matches!(action, PaneAction::Add(_));
    let color = if accent { c.ink } else { c.muted };
    control(doc, name, title, true, cx)
        .child(chrome::icon(name, 16., color))
        .when(wide && labeled, |button| {
            button
                .w_auto()
                .bg(rgb(c.active))
                .px_2()
                .gap_1()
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
            let color = if available { c.text } else { c.faint };
            control(doc.unwrap_or_default(), name, tip, available, cx)
                .child(chrome::icon(name, 16., color))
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

    pub(super) fn pane_identity(
        &self,
        visit: VisitId,
        doc: u32,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        use canopy::naming::{distinct_name, site_key};
        let c = chrome::colors(cx);
        let page = self.forest.visit(visit).unwrap();
        let (load, failure) = if self.document == Some(doc) {
            (self.loading.as_ref(), None)
        } else if let Some(r) = self
            .panes
            .reference
            .as_ref()
            .filter(|r| r.page.doc == Some(doc))
        {
            (r.page.loading.as_ref(), None)
        } else {
            (
                self.panes.other.loading.as_ref(),
                self.panes.other.failure.as_ref(),
            )
        };
        let url = self
            .live_pages
            .iter()
            .find(|p| p.document == doc)
            .map_or(&page.url, |p| &p.committed.page_url);
        let site = site_key(url).to_owned();
        let address = url.to_string();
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
        let status = if let Some(load) = load {
            format!("Opening {}", load.url)
        } else if let Some((_, message)) = failure {
            message.clone()
        } else {
            site
        };
        div()
            .id(("pane-address", doc as usize))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .justify_center()
            .rounded(px(7.))
            .cursor_text()
            .hover(|s| s.bg(rgb(c.hover)).text_color(rgb(c.ink)))
            .tooltip(move |_, cx| cx.new(|_| chrome::Tip(address.clone())).into())
            .child(
                div()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .line_height(px(16.))
                    .child(title),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(11.5))
                    .line_height(px(13.))
                    .text_color(rgb(c.muted))
                    .child(status),
            )
    }

    pub(super) fn pane_options(
        &self,
        visit: VisitId,
        doc: u32,
        rect: Bounds<Pixels>,
        menu: Vec<PaneAction>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        control(doc, "more", "More actions", true, cx)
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
        let c = chrome::colors(cx);
        let doc = document.unwrap_or_default();
        let reference = self.reference_visit() == Some(visit);
        let focused = self.mode.pane_launcher().is_none()
            && self.focused_page().is_some_and(|v| v.id == visit);
        let pair = self.pair();
        let detached = if reference {
            self.has_window_reference()
        } else {
            pair.is_some_and(|p| p.detached && p.slots[1] == Some(visit))
        };
        let bar = div()
            .flex()
            .items_center()
            .px(px(6.))
            .w_full()
            .h(px(BAR))
            .flex_shrink_0()
            .bg(rgb(if focused { c.tile } else { c.chrome }))
            .border_b(px(if focused { 2. } else { 1. }))
            .border_color(rgb(if focused { c.green } else { c.border }));
        let width = f32::from(rect.size.width);
        let (mut bar, width) = if first {
            self.toolbar_start(bar, width - 32., cx)
        } else {
            (bar, width)
        };
        let mut menu = Vec::new();
        if !reference {
            let grip = control(doc, "place", "Drag or click to move this page", true, cx)
                .child(chrome::icon(
                    "grip",
                    19.,
                    if focused { c.green } else { c.muted },
                ))
                .on_click(cx.listener(move |s, _, window, cx| {
                    s.choose_placement(PlacementSource::Page(visit), window, cx);
                }));
            bar = bar.child(self.draggable_page(grip, visit, cx));
        } else if !detached {
            bar = bar.child(chrome::pane_number("3", focused, cx).mx(px(4.)));
        }
        bar = bar.children(self.history_buttons(document, self.forest.visit(visit), cx));
        if let Some(doc) = document {
            bar = bar.child(
                self.pane_identity(visit, doc, cx)
                    .h(px(34.))
                    .mx(px(2.))
                    .px(px(if width >= 320. { 6. } else { 2. }))
                    .on_click(cx.listener(move |s, _, _, cx| Address(doc).run(s, cx))),
            );
            if width >= 320. {
                bar = bar.child(action_button(doc, Reload(doc), false, cx));
            } else {
                menu.push(Reload(doc));
            }
            if self.document == Some(doc) {
                bar = self.page_indicators(bar, width, cx);
            }
        } else {
            let title = self.page_label(visit);
            bar = bar.child(
                div()
                    .id("native-title")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |s, _, _, cx| s.focus_native(visit, cx)))
                    .child(self.visit_icon(self.forest.visit(visit).unwrap(), 16., cx))
                    .child(
                        div()
                            .truncate()
                            .min_w_0()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    ),
            );
        }
        if first {
            bar = bar.child(self.waiting_button(width < 320., cx));
        }
        let mut tools = Vec::new();
        if detached {
            if !reference {
                tools.push(Fill(visit));
            }
            tools.push(Dock);
            tools.push(Dismiss(visit));
        } else if self.panes.maximized.is_some() {
            bar = bar.child(action_button(doc, Switch, false, cx));
            tools.push(Restore);
        } else if !reference && pair.is_none() {
            tools.push(Add(visit));
        } else {
            if self.can_add_third() || (self.parked_third() && self.other_side().is_some()) {
                if width >= 440. {
                    bar = bar.child(action_button(doc, Add(visit), false, cx));
                } else {
                    menu.push(Add(visit));
                }
            }
            if pair.is_some_and(Pair::complete) {
                tools.push(Maximize(visit));
            }
            tools.push(Dismiss(visit));
        }
        if width < 200. {
            menu.append(&mut tools);
        }
        if !detached {
            menu.push(Float(visit));
        }
        if self.other_side().is_some() && !detached && self.panes.maximized.is_none() {
            menu.push(Switch);
        }
        menu.push(Map(detached));
        bar = bar.child(self.pane_options(visit, doc, rect, menu, cx));
        bar.children(
            tools
                .into_iter()
                .map(|action| action_button(doc, action, width >= 440., cx)),
        )
        .when(first, |bar| bar.child(self.profile_button(cx)))
        .id(visit.to_string())
    }
}
