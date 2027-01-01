use super::*;
use canopy::{
    browser::Standing,
    naming::{short_name, site_initial, site_key},
};
use gpui::{Div, FontWeight, Stateful, svg};

pub(crate) mod account;
pub(super) mod auth;
pub(super) mod devtools;
pub(super) mod dialogs;
pub(super) mod downloads;
mod fields;
mod launcher_view;
pub(crate) mod menu;
pub(super) mod native;
mod passkeys;
pub(crate) mod passwords;
pub(crate) mod permissions;
mod pins;
pub(crate) mod popup;
pub(crate) mod reading;
mod screen_share;
mod sessions;
pub(crate) mod settings;
mod start;
pub(super) mod suggestions;
pub(super) use pins::PinPreview;
pub(super) use sessions::{RailRow, SidebarItem};
mod theme;
pub(crate) mod vault;
pub(crate) mod waiting;
pub(crate) use fields::edit;
pub(super) use fields::editor;
pub(crate) use theme::{Colors, Themes, colors};

/// How far a panel under the bar stays from the window's edge, so it hangs inside the page card.
const HANG: f32 = GUTTER + 6.;
/// The same for a message in the bottom corner.
const CORNER: f32 = GUTTER + 12.;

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

/// The bar above a page. Its sides share the free space, so the middle stays centered.
pub(super) fn header_bar(start: Div, middle: impl IntoElement, end: Div) -> Div {
    let side = |side: Div| side.flex().flex_1().flex_shrink_0().items_center();
    row()
        .w_full()
        .h(px(BAR))
        .flex_shrink_0()
        .child(side(start).pl(px(4.)))
        .child(middle)
        .child(side(end).justify_end())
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

/// A square button with a symbol, for bars and rows.
pub(super) fn tool(
    id: impl Into<gpui::ElementId>,
    symbol: &str,
    tip: &'static str,
    cx: &mut Context<Shell>,
    action: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let color = colors(cx).muted;
    button(id, cx, action)
        .size(px(28.))
        .flex_shrink_0()
        .justify_center()
        .rounded(px(6.))
        .child(icon(symbol, 16., color))
        .when(!tip.is_empty(), |button| {
            button.tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into())
        })
}

pub(super) fn canopy(width: f32, cx: &App) -> gpui::Svg {
    svg()
        .data(include_bytes!("chrome/canopy.svg").as_slice())
        .w(px(width))
        .h(px(width / 2.))
        .flex_shrink_0()
        .text_color(rgb(colors(cx).green))
}

/// The logo without its tile.
fn mark(size: f32, c: theme::Colors) -> Div {
    let green = rgb(c.green);
    let layer = |shape: gpui::Svg, color| shape.absolute().size(px(size)).text_color(color);
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(layer(
            svg().data(include_bytes!("chrome/mark.svg").as_slice()),
            rgb(0x0b0c0b).blend(green.alpha(0.74)),
        ))
        .child(layer(
            drawing(
                r#"<g fill="currentColor" stroke="none"><circle cx="314" cy="150" r="52"/><circle cx="62" cy="252" r="52"/></g>"#,
                384.,
                394.,
            ),
            green,
        ))
        .child(layer(
            drawing(
                r#"<circle cx="128" cy="68" r="58" fill="currentColor" stroke="none"/>"#,
                384.,
                394.,
            ),
            rgb(c.ink),
        ))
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
            div()
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.))
                .child("Ctrl L"),
        )
}

/// Where a page is open, drawn like the button that puts it there.
pub(crate) fn pane_mark(place: &str, size: f32, color: u32) -> Option<gpui::Svg> {
    let symbol = match place {
        "1" => "focus-left",
        "2" => "focus-right",
        "3" => "focus-third",
        "Floating" => "float",
        "Window" => "pop-out",
        _ => return None,
    };
    Some(icon(symbol, size, color))
}

pub(super) fn icon(name: &str, size: f32, color: u32) -> gpui::Svg {
    let path = match name {
        "download" => r#"<path d="M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5" stroke-width="2"/>"#,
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
        "home" => r#"<path d="M3 10l9-7 9 7v11h-7v-7h-4v7H3z" stroke-width="2"/>"#,
        "branch" => {
            r#"<g stroke-width="1.8"><circle cx="6" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="6" r="2.5"/><path d="M6 8.5v7M6 15.5C6 10 18 15 18 8.5"/></g>"#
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
        "focus-left" => {
            r#"<rect x="2" y="4" width="20" height="16" rx="2" stroke-width="1.6"/><path d="M5 7h6v10H5z" fill="currentColor"/>"#
        }
        "focus-right" => {
            r#"<rect x="2" y="4" width="20" height="16" rx="2" stroke-width="1.6"/><path d="M13 7h6v10h-6z" fill="currentColor"/>"#
        }
        "focus-third" => {
            r#"<rect x="2" y="4" width="20" height="16" rx="2" stroke-width="1.6"/><path d="M13 12.5h6V17h-6z" fill="currentColor"/>"#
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
        row()
            .justify_center()
            .size(px(size))
            .flex_shrink_0()
            .rounded(px(size * 0.26))
            .bg(rgb(self.tile))
            .border_1()
            .border_color(rgb(self.border))
            .text_size(px((size * 0.62).round()))
            .line_height(px(size))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(self.muted))
            .child(site_initial(site_key(url)))
    }
}

pub(super) fn count(n: usize) -> String {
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

    pub(super) fn private_badge() -> Div {
        row()
            .h(px(24.))
            .px(px(9.))
            .rounded(px(7.))
            .flex_shrink_0()
            .bg(rgb(0x482963))
            .text_color(rgb(0xf5eaff))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .child("Private")
    }

    pub(super) fn toolbar_start(&self, bar: Div, width: f32, cx: &mut Context<Self>) -> (Div, f32) {
        let c = colors(cx);
        let capture = self.capture.label(self.document);
        let location = self.location_label();
        let sharing = usize::from(capture.is_some()) + usize::from(location.is_some());
        let width = width
            - if self.collapsed { 28. } else { 0. }
            - if self.is_private() { 68. } else { 0. };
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
            .when(self.is_private(), |s| s.child(Self::private_badge()))
            .when(self.collapsed, |s| {
                s.child(tool("column", "column", "Show sidebar", cx, |s, cx| {
                    s.collapsed = false;
                    if !s.mode.overlay() {
                        s.mode = Mode::Read;
                    }
                    cx.notify();
                }))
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

    /// The bar above anything that is not a pane: a screen, the map or a page still on its way.
    pub(super) fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let (mut start, width) =
            self.toolbar_start(div(), f32::from(self.main_page_bounds.size.width), cx);
        if self.mode.screen() || self.map_in(false) {
            return self.screen_bar(start, cx);
        }
        let title = |text: String| label(text).text_size(px(13.)).font_weight(FontWeight(550.));
        let reference = self.reference_input();
        let page = self.focused_page();
        let waiting = self.error.is_some()
            || self
                .loading
                .as_ref()
                .is_some_and(|load| load.placement.is_some() || self.form_question().is_none());
        let (site, name, detail) = if reference.is_none() && waiting {
            let address = self.location().to_owned();
            let url = Url::parse(&address).ok();
            let name = url.as_ref().map_or(address, |url| site_key(url).to_owned());
            let detail = self.error.is_none().then(|| "Opening…".to_owned());
            (url, name, detail)
        } else if let Some(page) = page {
            match tab_kind(&page.url) {
                TabKind::Web => (
                    Some(page.url.clone()),
                    site_key(&page.url).to_owned(),
                    (width >= 620.).then(|| page.label().to_owned()),
                ),
                _ => (Some(page.url.clone()), page.label().to_owned(), None),
            }
        } else {
            (None, "Search or enter an address".into(), None)
        };
        start = start
            .children(self.history_buttons(None, page, cx))
            .child(tool("reload", "reload", "Reload    Ctrl+R", cx, |s, cx| {
                s.page_command(Act::Reload, cx)
            }));
        let middle = button("search", cx, Self::quick_address)
            .min_w_0()
            .h(px(28.))
            .px(px(10.))
            .gap(px(8.))
            .rounded(px(6.))
            .child(match &site {
                Some(url) => self.site_icon(url, 16., cx),
                None => icon("search", 16., c.muted).into_any_element(),
            })
            .child(title(name))
            .children(
                detail.map(|detail| label(detail).text_size(px(12.)).text_color(rgb(c.muted))),
            );
        let end = div()
            .children(self.playing_button(cx))
            .children(self.sound_button(cx))
            .children(self.scale_button(cx))
            .children(self.login_button(width < 820., cx))
            .children(self.download_button(width, cx))
            .child(self.waiting_button(width < 340., cx))
            .when(self.reference_is_main(), |bar| {
                bar.child(
                    button("dock", cx, Self::dock_float)
                        .h(px(28.))
                        .px(px(9.))
                        .rounded(px(6.))
                        .child("Dock"),
                )
            })
            .child(tool(
                "more",
                "more",
                self.more_tip(),
                cx,
                Self::toolbar_menu,
            ))
            .when(self.collapsed && !self.is_private(), |end| {
                end.child(self.profile_button(cx))
            });
        header_bar(start, middle, end)
    }

    /// Nothing while a menu is open, so the tooltip cannot cover it.
    pub(super) fn more_tip(&self) -> &'static str {
        if self.menu.is_none() {
            "More actions"
        } else {
            ""
        }
    }

    /// The bar above a screen or the map, which cover the pages in either window.
    pub(super) fn screen_bar(&self, start: Div, cx: &mut Context<Self>) -> Div {
        if !self.mode.screen() {
            return self.map_bar(start, cx);
        }
        let start = start.when(self.current().is_some() || !self.mode.launching(), |s| {
            s.child(tool("leave", "back", "Back    Esc", cx, Self::leave_screen))
        });
        let title = label(self.screen_title())
            .px(px(10.))
            .text_size(px(13.))
            .font_weight(FontWeight(550.));
        let c = colors(cx);
        let end = div().when(!self.is_private() && self.mode.launching(), |end| {
            end.child(
                button("private-window", cx, Self::open_private)
                    .h(px(28.))
                    .px(px(9.))
                    .gap(px(6.))
                    .child(icon("moon", 15., c.muted))
                    .child("Private window")
                    .tooltip(|_, cx| {
                        cx.new(|_| Tip("Private window    Ctrl+Shift+N".into()))
                            .into()
                    }),
            )
        });
        header_bar(start, title, end)
    }

    /// Goes back one step, like Escape.
    fn leave_screen(&mut self, cx: &mut Context<Self>) {
        if let Mode::Settings(form) = &mut self.mode
            && form.leave_part()
        {
            cx.notify();
        } else if matches!(self.mode, Mode::Vault(_)) {
            self.leave_vault(cx);
        } else {
            self.dismiss(cx);
        }
    }

    /// What the bar calls the screen that covers the pages.
    fn screen_title(&self) -> String {
        let title = match &self.mode {
            Mode::Find(p) if p.launching() => match p.scope {
                Scope::Branch(id) => {
                    let tree = self.forest.tree(id);
                    return tree.map_or("New branch".into(), |t| {
                        format!("New branch in {}", t.title)
                    });
                }
                Scope::InSession(id) => {
                    let group = self.organization.layout.group(id);
                    return group.map_or("New tree".into(), |g| format!("New tree in {}", g.title));
                }
                Scope::NewSession => "New session",
                _ => "New tree",
            },
            Mode::Find(p) => p.scope.title(),
            Mode::Reader(_) => "Saved text",
            Mode::Sync(_) => "Sync",
            Mode::Settings(form) => form.title(),
            Mode::Vault(form) => form.title(),
            Mode::Edit { draft, .. } => draft.title(),
            _ => "",
        };
        title.into()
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

    fn collapse(cx: &mut Context<Self>) -> Stateful<Div> {
        tool("column", "column", "Hide sidebar", cx, |s, cx| {
            s.collapsed = true;
            if !s.mode.overlay() {
                s.mode = Mode::Read;
            }
            cx.notify();
        })
    }
}

pub(super) struct Tip(pub(super) String);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = colors(cx);
        div()
            .rounded(px(7.))
            .px(px(8.))
            .py(px(5.))
            .bg(rgb(c.tile))
            .text_size(px(12.))
            .text_color(rgb(c.text))
            .border_1()
            .border_color(rgb(c.border))
            .shadow_md()
            .child(self.0.clone())
    }
}

/// A panel's name and the button that closes it.
fn panel_head(
    title: impl Into<gpui::SharedString>,
    id: &'static str,
    cx: &mut Context<Shell>,
    close: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Div {
    row()
        .child(
            label(title)
                .flex_1()
                .text_size(px(13.))
                .font_weight(FontWeight(550.)),
        )
        .child(tool(id, "close", "Close", cx, close).size(px(24.)))
}

/// A button with a name, for dialogs and forms. `accept` marks the answer to expect.
fn labeled(
    id: impl Into<gpui::ElementId>,
    name: impl Into<gpui::SharedString>,
    accept: bool,
    focused: bool,
    cx: &mut Context<Shell>,
    action: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let c = colors(cx);
    let (fill, over, text) = if accept {
        let over = rgb(c.active).blend(rgb(c.green).alpha(0.16));
        (rgb(c.active), over, c.ink)
    } else {
        (rgb(c.tile), rgb(c.border), c.text)
    };
    clickable(id, cx, action)
        .flex_shrink_0()
        .px(px(12.))
        .h(px(32.))
        .rounded(px(8.))
        .bg(fill)
        .hover(move |s| s.bg(over))
        .border_1()
        .border_color(if focused { rgb(c.green) } else { fill })
        .text_size(px(13.))
        .text_color(rgb(text))
        .font_weight(FontWeight(550.))
        .child(label(name))
}

/// The knob of a setting that is on or off.
pub(super) fn switch(on: bool, cx: &App) -> Div {
    let c = colors(cx);
    let (track, knob) = if on {
        (c.green, c.bg)
    } else {
        (c.border, c.muted)
    };
    row()
        .flex_shrink_0()
        .w(px(32.))
        .h(px(19.))
        .px(px(3.))
        .rounded_full()
        .bg(rgb(track))
        .when(on, |s| s.justify_end())
        .child(div().size(px(13.)).rounded_full().bg(rgb(knob)))
}

fn dialog_card(title: impl Into<gpui::SharedString>, cx: &App) -> Div {
    colors(cx)
        .panel(14.)
        .flex()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .w(px(380.))
        .max_w_full()
        .max_h_full()
        .p(px(18.))
        .gap(px(12.))
        .text_size(px(13.))
        .line_height(px(20.))
        .child(
            label(title)
                .flex_shrink_0()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

impl Shell {
    pub(super) fn form_dialog(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (id, proceed) = self.form_question()?;
        let mut choice = |name: &'static str, accept| {
            labeled(name, name, accept, proceed == accept, cx, move |s, cx| {
                s.answer_form(id, accept);
                cx.notify();
            })
        };
        let buttons = row()
            .gap(px(8.))
            .justify_end()
            .child(choice("Cancel", false))
            .child(choice("Continue", true));
        Some(
            row()
                .absolute()
                .inset_0()
                .occlude()
                .justify_center()
                .bg(colors(cx).veil())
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
