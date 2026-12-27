use super::*;
use canopy::{
    browser::Standing,
    naming::{short_name, site_initial, site_key},
};
use gpui::{Div, FontWeight, Stateful, svg};

pub(crate) mod account;
pub(super) mod dialogs;
mod fields;
mod launcher_view;
pub(crate) mod menu;
pub(super) mod native;
pub(crate) mod passwords;
pub(crate) mod permissions;
pub(crate) mod popup;
pub(crate) mod reading;
mod sessions;
pub(crate) mod settings;
mod start;
pub(super) use sessions::{RailRow, SidebarItem};
mod theme;
pub(crate) mod vault;
pub(crate) mod waiting;
pub(crate) use fields::edit;
pub(super) use fields::editor;
pub(crate) use theme::{Themes, colors};

fn qr_image(code: qrcode::QrCode, side: f32) -> impl IntoElement {
    use gpui::{canvas, fill, point, size};
    use qrcode::Color;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = code.width();
            let scale = (f32::from(bounds.size.width) / (width + 8) as f32).floor();
            let pad = ((f32::from(bounds.size.width) - scale * width as f32) / 2.).floor();
            window.paint_quad(fill(bounds, rgb(0xffffff)));
            let origin = bounds.origin + point(px(pad), px(pad));
            for y in 0..width {
                for x in 0..width {
                    if code[(x, y)] == Color::Dark {
                        let at = origin + point(px(x as f32 * scale), px(y as f32 * scale));
                        window
                            .paint_quad(fill(Bounds::new(at, size(px(scale), px(scale))), rgb(0)));
                    }
                }
            }
        },
    )
    .size(px(side))
}

fn row() -> Div {
    div().flex().items_center()
}
fn stack() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
fn label(text: impl Into<gpui::SharedString>) -> Div {
    div().min_w_0().truncate().child(text.into())
}

fn button(
    id: impl Into<gpui::ElementId>,
    cx: &mut Context<Shell>,
    action: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let c = colors(cx);
    clickable(id, cx, action).hover(|s| s.bg(rgb(c.hover)).text_color(rgb(c.text)))
}

fn clickable(
    id: impl Into<gpui::ElementId>,
    cx: &mut Context<Shell>,
    action: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    row()
        .id(id)
        .rounded(px(7.))
        .cursor_pointer()
        .gap(px(5.))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            action(this, cx);
        }))
}

pub(super) fn canopy(width: f32, cx: &App) -> gpui::Svg {
    svg()
        .data(include_bytes!("chrome/canopy.svg").as_slice())
        .w(px(width))
        .h(px(width / 2.))
        .flex_shrink_0()
        .text_color(rgb(colors(cx).green))
}

pub(super) fn enter_address(id: &'static str, cx: &mut Context<Shell>) -> Stateful<Div> {
    let c = colors(cx);
    row()
        .id(id)
        .cursor_pointer()
        .rounded(px(9.))
        .on_click(cx.listener(|s, _, _, cx| s.search(false, cx)))
        .px_3()
        .h(px(38.))
        .gap_2()
        .bg(rgb(c.green))
        .text_color(rgb(c.bg))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(|s| s.bg(rgb(c.ink)).text_color(rgb(c.bg)))
        .child(icon("search", 16., c.bg))
        .child("Enter address")
        .child(
            c.shortcut("Ctrl L")
                .bg(rgb(c.bg).alpha(theme::KEY_TINT))
                .text_color(rgb(c.bg))
                .border_0(),
        )
}

pub(crate) fn pane_number(number: &'static str, focused: bool, cx: &gpui::App) -> Div {
    let c = colors(cx);
    row()
        .justify_center()
        .size(px(19.))
        .flex_shrink_0()
        .rounded(px(6.))
        .bg(rgb(if focused { c.green } else { c.hover }))
        .text_color(rgb(if focused { c.bg } else { c.text }))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(11.))
        .child(number)
}

pub(super) fn icon(name: &str, size: f32, color: u32) -> gpui::Svg {
    let path = match name {
        "paste" => {
            r#"<g stroke-width="1.7"><rect x="8" y="2" width="8" height="5" rx="1"/><path d="M8 4H5a1 1 0 0 0-1 1v15a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1V5a1 1 0 0 0-1-1h-3M8 12h8M8 16h6"/></g>"#
        }
        "task" => {
            r#"<g stroke-width="1.7"><rect x="3" y="3" width="18" height="18" rx="3"/><path d="m7 12 3.5 3.5 6.5-7"/></g>"#
        }
        "note" => {
            r#"<g stroke-width="1.7"><rect x="4" y="3" width="16" height="18" rx="2.5"/><path d="M8 8h8M8 12h8M8 16h4"/></g>"#
        }
        "image" => {
            r#"<g stroke-width="1.7"><rect x="2.5" y="4" width="19" height="16" rx="2.5"/><circle cx="8" cy="9" r="1.6"/><path d="m3 17 5-4 3 2 5-5 5 5"/></g>"#
        }
        "speaker" => {
            r#"<path d="M3 9h4l5-4v14l-5-4H3zM16 8a6 6 0 0 1 0 8M19 5a10 10 0 0 1 0 14" stroke-width="1.8"/>"#
        }
        "settings" => {
            r#"<path d="M3 6h3m5 0h10M3 12h10m5 0h3M3 18h3m5 0h10" stroke-width="1.7"/><g stroke-width="1.7"><circle cx="8.5" cy="6" r="2.4"/><circle cx="15.5" cy="12" r="2.4"/><circle cx="8.5" cy="18" r="2.4"/></g>"#
        }
        "moon" => {
            r#"<path d="M20.5 14.2A9 9 0 0 1 9.8 3.5a9 9 0 1 0 10.7 10.7Z" stroke-width="1.8"/>"#
        }
        "sun" => {
            r#"<g stroke-width="1.8"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/></g>"#
        }
        "monitor" => {
            r#"<g stroke-width="1.8"><rect x="2.5" y="4" width="19" height="13" rx="2"/><path d="M12 17v3m-4 0h8"/></g>"#
        }
        "key" => {
            r#"<path d="M13.5 10.5a5 5 0 1 0-3.1-3.1L2 15.8V21h5v-3h3v-3h2l2-2" stroke-width="1.8"/><circle cx="17" cy="6" r="1" fill="currentColor"/>"#
        }
        "favorite" => {
            r#"<path d="m12 3 2.8 5.7 6.3.9-4.55 4.45 1.07 6.25L12 17.35 6.38 20.3l1.07-6.25L2.9 9.6l6.3-.9Z" stroke-width="1.8"/>"#
        }
        "bookmark" => r#"<path d="M6 3h12v18l-6-4-6 4z" stroke-width="1.7"/>"#,
        "pinned" => r#"<path d="M9 3h6l-1 7 4 4v2H6v-2l4-4zM12 16v6" stroke-width="1.6"/>"#,
        "plus" => r#"<path d="M12 5v14M5 12h14" stroke-width="1.9"/>"#,
        "history" => {
            r#"<path d="M3 5v5h5M3.5 10a8.6 8.6 0 1 1 1 7M12 7v5l3 2" stroke-width="1.8"/>"#
        }
        "search" => {
            r#"<circle cx="11" cy="11" r="6.5" stroke-width="1.9"/><path d="M20 20l-4.2-4.2" stroke-width="1.9"/>"#
        }
        "spark" => {
            r#"<path d="M11 2.5l1.9 5.6 5.6 1.9-5.6 1.9L11 17.5l-1.9-5.6L3.5 10l5.6-1.9z" fill="currentColor" stroke="none"/><path d="M18.5 14l.9 2.6 2.6.9-2.6.9-.9 2.6-.9-2.6-2.6-.9 2.6-.9z" fill="currentColor" stroke="none" opacity=".7"/>"#
        }
        "more" => r#"<path d="M5 12h.1M12 12h.1M19 12h.1" stroke-width="3"/>"#,
        "hide" => {
            r#"<path d="M3 3l18 18M10 5q7-1 12 7l-3 4m-3 2Q8 21 2 12l4-5m3 2a4 4 0 0 0 6 6" stroke-width="1.7"/>"#
        }
        "grip" => {
            r#"<path d="M8 5h.1M16 5h.1M8 12h.1M16 12h.1M8 19h.1M16 19h.1" stroke-width="3.5"/>"#
        }
        "focus-left" => {
            r#"<rect x="2" y="4" width="20" height="16" rx="2" stroke-width="1.6"/><path d="M5 7h6v10H5z" fill="currentColor"/>"#
        }
        "focus-right" => {
            r#"<rect x="2" y="4" width="20" height="16" rx="2" stroke-width="1.6"/><path d="M13 7h6v10h-6z" fill="currentColor"/>"#
        }
        "cycle" => {
            r#"<path d="M3 11V9a3 3 0 0 1 3-3h14m-4-4 4 4-4 4M21 13v2a3 3 0 0 1-3 3H4m4-4-4 4 4 4" stroke-width="1.8"/>"#
        }
        "restore" => r#"<path d="M4 9h5V4m6 0v5h5M4 15h5v5m6 0v-5h5" stroke-width="1.8"/>"#,
        "expand" => r#"<path d="M9 4H4v5m11-5h5v5M4 15v5h5m6 0h5v-5" stroke-width="1.8"/>"#,
        "float" => {
            r#"<path d="M9 5H5a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h13a2 2 0 0 0 2-2v-3" stroke-width="1.7"/><rect x="11" y="3" width="11" height="9" rx="1.6" stroke-width="1.7"/>"#
        }
        "pop-out" => {
            r#"<path d="M10 5H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-5M10 14 21 3m-8 0h8v8" stroke-width="1.8"/>"#
        }
        "column" => {
            r#"<rect x="3" y="4" width="18" height="16" rx="2" stroke-width="1.8"/><path d="M10 4v16" stroke-width="1.8"/>"#
        }
        "folder" => {
            r#"<path d="M3 19V5a1 1 0 0 1 1-1h5l2 3h8a1 1 0 0 1 1 1v2M3 19l3-9h16l-3 9z" stroke-width="1.8"/>"#
        }
        "session" => {
            r#"<path d="m2 8 10-5 10 5-10 5zM2 12l10 5 10-5M2 16l10 5 10-5" stroke-width="1.7"/>"#
        }
        "sapling" => {
            r#"<path d="M12 21V9m0 9c0-5-7-2-7-8m7 6c0-5 7-2 7-8" stroke-width="2"/><g fill="currentColor" stroke="none"><circle cx="12" cy="5.5" r="3.5"/><path d="M7.5 12C3 12 1 9 1 5q6.5 0 6.5 7M16.5 11Q16.5 4 23 4q0 7-6.5 7"/></g>"#
        }
        "forest" => {
            r#"<path d="M5 12h14M7 12c5 0 4-8 10-8M7 12c5 0 4 8 10 8" stroke-width="2"/><g fill="currentColor" stroke="none"><circle cx="4" cy="12" r="3.3"/><circle cx="18" cy="4" r="3"/><circle cx="20" cy="12" r="3"/><circle cx="18" cy="20" r="3"/></g>"#
        }
        "chevron" => r#"<path d="M7 10l5 5 5-5" stroke-width="2"/>"#,
        "close" => r#"<path d="M6 6l12 12M18 6L6 18" stroke-width="1.9"/>"#,
        "file" => {
            r#"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z" stroke-width="1.7"/><path d="M14 3v5h5" stroke-width="1.7"/>"#
        }
        "back" => r#"<path d="M15 6l-6 6 6 6" stroke-width="1.9"/>"#,
        "forward" => r#"<path d="M9 6l6 6-6 6" stroke-width="1.9"/>"#,
        "capture" => {
            r#"<circle cx="12" cy="12" r="10" stroke-width="1.8"/><rect x="8" y="8" width="8" height="8" rx="1" fill="currentColor"/>"#
        }
        "location" => {
            r#"<path d="M19 10c0 5-7 12-7 12S5 15 5 10a7 7 0 1 1 14 0Z" stroke-width="2"/><circle cx="12" cy="10" r="2" stroke-width="2"/>"#
        }
        "reload" => r#"<path d="M20 5v6h-6m6 0a8 8 0 1 0-2 7" stroke-width="1.8"/>"#,
        _ => unreachable!("missing icon {name}"),
    };
    drawing(path, 24., 24.)
        .size(px(size))
        .text_color(rgb(color))
}

fn drawing(body: &str, w: f32, h: f32) -> gpui::Svg {
    let source = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    );
    svg()
        .data(source.as_bytes())
        .flex_shrink_0()
        .w(px(w))
        .h(px(h))
}

impl theme::Colors {
    pub(super) fn monogram(self, url: &Url, size: f32) -> Div {
        let site = site_key(url);
        let color = rgb(self.site(site));
        row()
            .justify_center()
            .size(px(size))
            .flex_shrink_0()
            .rounded(px(size * 0.26))
            .bg(color.alpha(theme::SITE_TINT))
            .text_size(px((size * 0.65).round()))
            .line_height(px(size))
            .font_weight(FontWeight::BOLD)
            .text_color(color)
            .child(site_initial(site))
    }
}

fn count(n: usize) -> String {
    format!("{n} page{}", if n == 1 { "" } else { "s" })
}

impl Shell {
    fn site_image(&self, url: &Url, size: f32) -> Option<gpui::Img> {
        Some(
            img(self.site_icons.get(url)?)
                .size(px(size))
                .flex_shrink_0()
                .object_fit(ObjectFit::Contain),
        )
    }

    pub(super) fn site_icon(&self, url: &Url, size: f32, cx: &App) -> gpui::AnyElement {
        if tab_kind(url) == TabKind::Note {
            return icon("note", size, colors(cx).ink).into_any_element();
        }
        if tab_kind(url) == TabKind::Image {
            return icon("image", size, colors(cx).ink).into_any_element();
        }
        if let Some(image) = self.site_image(url, size) {
            image.into_any_element()
        } else {
            colors(cx).monogram(url, size).into_any_element()
        }
    }

    pub(super) fn toolbar_start(&self, bar: Div, width: f32, cx: &mut Context<Self>) -> (Div, f32) {
        let c = colors(cx);
        let capture = self.capture.label(self.document);
        let location = self.location_label();
        let sharing = usize::from(capture.is_some()) + usize::from(location.is_some());
        let width = width - if self.collapsed { 26. } else { 0. };
        let available = (width - 320.) / sharing.max(1) as f32;
        let compact = available < 115.;
        let label_width = if compact { 16. } else { available.min(280.) };
        let service = |control: Stateful<Div>, label: String, symbol| {
            let caption = if label_width < 170. {
                label
                    .split_once(" · ")
                    .map_or(label.as_str(), |(action, _)| action)
            } else {
                &label
            };
            let control = control
                .px(px(if compact { 5. } else { 8. }))
                .h(px(28.))
                .flex_shrink_0()
                .text_color(rgb(c.danger));
            let control = if compact {
                control.child(icon(symbol, 16., c.danger))
            } else {
                control.child(
                    div()
                        .max_w(px(label_width))
                        .truncate()
                        .child(caption.to_owned()),
                )
            };
            control.tooltip(move |_, cx| cx.new(|_| Tip(label.clone())).into())
        };
        let bar = bar
            .when(self.collapsed, |s| {
                s.child(
                    Self::collapse(cx)
                        .flex_shrink_0()
                        .tooltip(|_, cx| cx.new(|_| Tip("Show sidebar".into())).into()),
                )
            })
            .when_some(capture, |s, label| {
                s.child(service(
                    button("stop-capture", cx, |s, cx| {
                        s.capture.stop();
                        s.page.send("capture-stop 0".into());
                        cx.notify();
                    }),
                    label,
                    "capture",
                ))
            })
            .when_some(location, |s, label| {
                s.child(service(
                    button("stop-location", cx, Self::stop_location),
                    label,
                    "location",
                ))
            });
        (
            bar,
            width - (label_width + if compact { 10. } else { 16. }) * sharing as f32,
        )
    }

    pub(super) fn toolbar(&self, side: f32, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let bar = row()
            .absolute()
            .left(px(side))
            .right_0()
            .top_0()
            .h(px(BAR))
            .bg(rgb(c.chrome))
            .px(px(8.))
            .border_b_1()
            .border_color(rgb(c.border));
        let (bar, width) = self.toolbar_start(bar, self.requested.0 as f32, cx);
        let narrow = width < 752.;
        let title = match &self.mode {
            Mode::Find(p) if p.quick() => Some(("Quick Open", "search")),
            Mode::Find(p) => Some((
                p.scope.title(),
                match p.scope {
                    Scope::History => "history",
                    Scope::Trees => "session",
                    Scope::Search(PaletteScope::NewTree)
                    | Scope::Branch(_)
                    | Scope::InSession(_)
                    | Scope::NewSession => "file",
                    _ => "search",
                },
            )),
            Mode::Reader(_) => Some(("Saved text", "file")),
            Mode::Sync(_) => Some(("Sync", "cycle")),
            Mode::Settings(_) => Some(("Settings", "settings")),
            Mode::Vault(_) => Some(("Passwords", "key")),
            Mode::Edit { draft, .. } => Some((
                draft.title(),
                match draft {
                    Draft::Note(_) => "file",
                    Draft::Bookmark => "bookmark",
                },
            )),
            _ => None,
        };
        if let Some((title, symbol)) = title {
            let mut heading = row().h(px(33.)).px(px(7.)).gap(px(5.));
            heading = heading
                .child(icon(symbol, 16., c.green))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title));
            if let Mode::Find(p) = &self.mode
                && p.launching()
            {
                let destination = match p.scope {
                    Scope::Branch(id) => self
                        .forest
                        .tree(id)
                        .map(|tree| format!("New branch in {}", tree.title)),
                    Scope::InSession(id) => self
                        .organization
                        .layout
                        .group(id)
                        .map(|g| format!("New tree in {}", g.title)),
                    Scope::NewSession => Some("New session".into()),
                    _ => Some("New tree".into()),
                };
                if let Some(text) = destination {
                    heading = heading.child(c.muted().child("·")).child(
                        c.muted()
                            .max_w(px(if narrow { 145. } else { 350. }))
                            .truncate()
                            .child(text),
                    );
                }
            }
            return bar
                .child(
                    heading.when(self.current().is_some() || title != "New page", |d| {
                        d.child(
                            button("dismiss", cx, Self::dismiss)
                                .size(px(20.))
                                .justify_center()
                                .child(icon("close", 15., c.muted)),
                        )
                    }),
                )
                .child(div().flex_1())
                .when(title != "Settings", |bar| {
                    bar.child(Self::settings_button(cx))
                })
                .when(title != "Sync", |bar| bar.child(self.sync_button(cx)))
                .when(side == 0. && title != "History", |s| {
                    s.child(
                        button("history", cx, |s, cx| s.open(Scope::History, false, cx))
                            .h(px(28.))
                            .px(px(10.))
                            .child(icon("history", 14., c.muted))
                            .child("History"),
                    )
                });
        }
        if self.map_in(false) {
            let adding = self.map.as_ref().is_some_and(|m| m.adding);
            return bar
                .gap_2()
                .child(
                    button("return-page", cx, Self::close_map)
                        .h(px(30.))
                        .px_2()
                        .child(icon("back", 16., c.ink))
                        .child(if adding { "Cancel" } else { "Back to page" }),
                )
                .child(c.shortcut("Esc"))
                .when(adding && narrow, |s| s.child(c.muted().child("Pane 3")))
                .child(div().flex_1())
                .child(
                    button("map-address", cx, |s, cx| s.search(false, cx))
                        .h(px(30.))
                        .px_2()
                        .child(icon("search", 14., c.muted))
                        .child("Enter address")
                        .child(c.shortcut("Ctrl L")),
                );
        }
        let reference = self.reference_input();
        let page = self.focused_page();
        let text = if reference.is_none()
            && let Some(load) = self.loading.as_ref().filter(|l| l.placement.is_some())
        {
            format!("Opening {}…", load.url)
        } else if reference.is_none()
            && (self.error.is_some() || (self.loading.is_some() && self.form_question().is_none()))
        {
            self.location().to_owned()
        } else {
            page.map(|v| match tab_kind(&v.url) {
                TabKind::Web => format!("{} · {}", site_key(&v.url), v.label()),
                TabKind::Note => format!("Note · {}", v.label()),
                TabKind::Image => format!("Image · {}", v.label()),
            })
            .unwrap_or_else(|| "Search or enter an address".into())
        };
        let mut bar = bar
            .children(
                self.history_buttons(None, page, cx)
                    .map(|button| button.w(px(32.)).h(px(28.))),
            )
            .child(
                button("reload", cx, |s, cx| s.page_command(Act::Reload, cx))
                    .size(px(30.))
                    .flex_shrink_0()
                    .justify_center()
                    .tooltip(|_, cx| cx.new(|_| Tip("Reload    Ctrl+R".into())).into())
                    .child(icon("reload", 15., c.muted)),
            )
            .when(
                self.collapsed && self.panes.enabled && self.document.is_some(),
                |bar| bar.child(Self::map_button(cx)),
            )
            .child(
                button("search", cx, Self::quick_address)
                    .flex_1()
                    .min_w_0()
                    .h(px(28.))
                    .bg(rgb(c.bg))
                    .border_1()
                    .border_color(rgb(c.border))
                    .px(px(8.))
                    .gap(px(8.))
                    .text_color(rgb(c.muted))
                    .child(icon("search", 14., c.muted))
                    .child(label(text).flex_1())
                    .when(!narrow, |s| s.child(c.shortcut("Ctrl K"))),
            )
            .child(div().w(px(6.)).flex_shrink_0())
            .when(self.reference_is_main(), |bar| {
                bar.child(
                    button("dock", cx, Self::dock_float)
                        .h(px(28.))
                        .px_2()
                        .child("Dock"),
                )
            })
            .child(self.waiting_button(false, cx))
            .children(self.playing_button(cx))
            .children(self.sound_button(cx))
            .children(self.scale_button(cx));
        if narrow {
            return bar.children(self.login_button(true, cx)).child(
                button("more", cx, Self::toolbar_menu)
                    .size(px(32.))
                    .justify_center()
                    .when(self.menu.is_none(), |s| {
                        s.tooltip(|_, cx| cx.new(|_| Tip("More actions".into())).into())
                    })
                    .child("•••"),
            );
        }
        if let Some(page) = page.filter(|p| tab_kind(&p.url) == TabKind::Web) {
            let id = page.id;
            let pinned = self.forest.standing(id) == Some(Standing::Pinned);
            let saved = self.bookmarks.iter().any(|b| b.url == page.url);
            let (title, edit) = self.favorites.toggle(page);
            let favorite = matches!(edit, FavoriteEdit::Remove(_));
            bar = bar
                .child(
                    button("pin", cx, move |s, cx| s.change(Change::PinPage(id), cx))
                        .h(px(28.))
                        .px(px(7.))
                        .child(icon("pinned", 16., if pinned { c.ink } else { c.text }))
                        .tooltip(move |_, cx| {
                            cx.new(|_| Tip(if pinned { "Unpin page" } else { "Pin page" }.into()))
                                .into()
                        }),
                )
                .child(
                    button("favorite", cx, move |s, cx| {
                        if s.loading.is_none() {
                            s.edit_favorite(edit.clone(), cx);
                        }
                    })
                    .size(px(30.))
                    .flex_shrink_0()
                    .justify_center()
                    .tooltip(move |_, cx| cx.new(|_| Tip(title.into())).into())
                    .child(icon(
                        "favorite",
                        17.,
                        if favorite { c.ink } else { c.muted },
                    )),
                )
                .child(
                    button("bookmark", cx, move |s, cx| {
                        s.change(Change::Bookmark(id), cx)
                    })
                    .size(px(30.))
                    .flex_shrink_0()
                    .justify_center()
                    .tooltip(move |_, cx| {
                        cx.new(|_| {
                            Tip(if saved {
                                "Remove bookmark"
                            } else {
                                "Bookmark page"
                            }
                            .into())
                        })
                        .into()
                    })
                    .child(icon(
                        "bookmark",
                        16.,
                        if saved { c.ink } else { c.muted },
                    )),
                );
        }
        bar.child(Self::settings_button(cx))
            .children(self.login_button(narrow, cx))
            .child(self.sync_button(cx))
    }

    pub(super) fn history_available(
        &self,
        focused: Option<u32>,
        page: Option<&Visit>,
    ) -> (bool, bool) {
        let live = self.live_pages.iter().find(|p| Some(p.document) == focused);
        let back = live.map_or_else(
            || {
                page.is_some_and(|v| {
                    !self.organization.starts_tab(v.id) && v.navigation_parent().is_some()
                })
            },
            |page| {
                page.history
                    .back(
                        &self.forest,
                        &page.committed,
                        self.organization.starts_tab(page.committed.visit),
                    )
                    .is_some()
            },
        );
        let forward = live.is_some_and(|page| {
            page.history
                .forward(&self.forest, page.committed.visit)
                .is_some()
        }) || page.is_some_and(|v| {
            !self.forest.is_settled(v.id)
                && self.forest.children(v.id).iter().any(|&id| {
                    self.forest.visit(id).is_some_and(|child| {
                        child.navigation_parent() == Some(v.id)
                            && !self.organization.starts_tab(id)
                            && !self.organization.closed.contains(&id)
                            && child.opened_at.is_some()
                            && child.dismissed_at.is_none()
                            && !self.forest.is_settled(id)
                    })
                })
        });
        (back, forward)
    }

    pub(super) fn page_indicators(&self, bar: Div, width: f32, cx: &mut Context<Self>) -> Div {
        bar.when(width >= 640., |bar| {
            bar.children(self.playing_button(cx))
                .children(self.sound_button(cx))
                .children(self.scale_button(cx))
        })
        .children(self.login_button(width < 820., cx))
    }

    fn map_button(cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        button("show-map", cx, |s, cx| s.toggle_map(false, cx))
            .h(px(24.))
            .px(px(6.))
            .gap(px(4.))
            .flex_shrink_0()
            .bg(rgb(c.active))
            .text_color(rgb(c.ink))
            .tooltip(|_, cx| cx.new(|_| Tip("Tree map    Ctrl+E".into())).into())
            .child(icon("forest", 13., c.ink))
            .child("Map")
    }

    fn settings_button(cx: &mut Context<Self>) -> Stateful<Div> {
        button("settings", cx, Self::open_settings)
            .size(px(30.))
            .justify_center()
            .flex_shrink_0()
            .child(icon("settings", 17., colors(cx).text))
            .tooltip(|_, cx| cx.new(|_| Tip("Settings    Ctrl+,".to_owned())).into())
    }

    fn sync_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        use canopy::sync::State;
        let color = match self.sync_status.state {
            State::Off => c.muted,
            State::Working => 0x7dbcf7,
            State::UpToDate { .. } => c.green,
            _ => 0xf2b56c,
        };
        button("sync", cx, Self::open_sync)
            .h(px(28.))
            .flex_shrink_0()
            .px(px(8.))
            .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
            .child("Sync")
    }

    fn collapse(cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        button("column", cx, |s, cx| {
            s.collapsed = !s.collapsed;
            if !s.mode.overlay() {
                s.mode = Mode::Read;
            }
            cx.notify();
        })
        .size(px(26.))
        .justify_center()
        .child(icon("column", 15., c.muted))
    }
}

pub(super) struct Tip(pub(super) String);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = colors(cx);
        div()
            .rounded_md()
            .px_2()
            .py_1()
            .bg(rgb(c.tile))
            .text_color(rgb(c.text))
            .border_1()
            .border_color(rgb(c.border))
            .child(self.0.clone())
    }
}

fn dialog_button(
    id: impl Into<gpui::ElementId>,
    name: &'static str,
    accept: bool,
    focused: bool,
    cx: &mut Context<Shell>,
    action: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let c = colors(cx);
    button(id, cx, action)
        .px_3()
        .h(px(32.))
        .bg(rgb(if accept { c.active } else { c.tile }))
        .border_1()
        .border_color(rgb(if focused { c.green } else { c.border }))
        .child(name)
}

fn dialog_card(title: impl Into<gpui::SharedString>, cx: &App) -> Div {
    stack()
        .w(px(380.))
        .max_w_full()
        .max_h_full()
        .p_4()
        .gap_3()
        .bg(rgb(colors(cx).chrome))
        .rounded_lg()
        .shadow_lg()
        .child(label(title).text_base().font_weight(FontWeight::SEMIBOLD))
}

impl Shell {
    pub(super) fn form_dialog(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (id, proceed) = self.form_question()?;
        let mut choice = |name: &'static str, accept| {
            dialog_button(name, name, accept, proceed == accept, cx, move |s, cx| {
                s.answer_form(id, accept);
                cx.notify();
            })
        };
        let buttons = row()
            .gap_2()
            .justify_end()
            .child(choice("Cancel", false))
            .child(choice("Continue", true));
        Some(
            row()
                .absolute()
                .inset_0()
                .occlude()
                .justify_center()
                .bg(gpui::rgba(0x00000066))
                .id("form-scrim")
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.answer_form(id, false);
                    cx.notify();
                }))
                .child(
                    dialog_card("Return to a form result?", cx)
                        .id("form-return")
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child("The site may receive your form again and repeat the action.")
                        .child(buttons),
                ),
        )
    }
}
