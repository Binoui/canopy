use super::*;
use canopy::{
    browser::Standing,
    forest::{RestLine, rest},
    naming::{short_name, site_key},
};
use gpui::{Div, FontWeight, Stateful, svg};

pub(crate) mod account;
mod fields;
pub(crate) mod menu;
pub(crate) mod passwords;
pub(crate) mod permissions;
pub(crate) mod popup;
pub(crate) mod reading;
pub(crate) mod settings;
mod start;
mod theme;
pub(crate) mod vault;
pub(crate) use fields::edit;
pub(super) use fields::editor;
pub(crate) use theme::colors;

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
    row()
        .id(id)
        .rounded(px(6.))
        .cursor_pointer()
        .gap(px(5.))
        .hover(|s| s.bg(rgb(c.hover)).text_color(rgb(c.text)))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            action(this, cx);
        }))
}

pub(crate) fn pane_number(number: &'static str, focused: bool, cx: &gpui::App) -> Div {
    let c = colors(cx);
    row()
        .justify_center()
        .size(px(18.))
        .flex_shrink_0()
        .rounded(px(5.))
        .bg(rgb(if focused { c.active } else { c.hover }))
        .text_color(rgb(if focused { c.ink } else { c.muted }))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(11.))
        .child(number)
}

const VOICE: u32 = 0xa579f5;

pub(super) fn icon(name: &str, size: f32, color: u32) -> gpui::Svg {
    let path = match name {
        "speaker" => {
            r#"<path d="M3 9h4l5-4v14l-5-4H3zM16 8a6 6 0 0 1 0 8M19 5a10 10 0 0 1 0 14" stroke-width="1.8"/>"#
        }
        "settings" => {
            r#"<path d="M3 6h3m5 0h10M3 12h10m5 0h3M3 18h3m5 0h10" stroke-width="1.7"/><g stroke-width="1.7"><circle cx="8.5" cy="6" r="2.4"/><circle cx="15.5" cy="12" r="2.4"/><circle cx="8.5" cy="18" r="2.4"/></g>"#
        }
        "key" => {
            r#"<path d="M13.5 10.5a5 5 0 1 0-3.1-3.1L2 15.8V21h5v-3h3v-3h2l2-2" stroke-width="1.8"/><circle cx="17" cy="6" r="1" fill="currentColor"/>"#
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
        "forest" => {
            r#"<circle cx="4.5" cy="12" r="2" stroke-width="1.8"/><circle cx="19.5" cy="5.5" r="2" stroke-width="1.8"/><circle cx="19.5" cy="12" r="2" stroke-width="1.8"/><circle cx="19.5" cy="18.5" r="2" stroke-width="1.8"/><path d="M6.5 12h11M10 12c2.5 0 3-6.5 7.5-6.5M10 12c2.5 0 3 6.5 7.5 6.5" stroke-width="1.8"/>"#
        }
        "chevron" => r#"<path d="M7 10l5 5 5-5" stroke-width="2"/>"#,
        "close" => r#"<path d="M6 6l12 12M18 6L6 18" stroke-width="1.9"/>"#,
        "file" => {
            r#"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z" stroke-width="1.7"/><path d="M14 3v5h5" stroke-width="1.7"/>"#
        }
        "back" => r#"<path d="M15 6l-6 6 6 6" stroke-width="1.9"/>"#,
        "forward" => r#"<path d="M9 6l6 6-6 6" stroke-width="1.9"/>"#,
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

pub(super) struct Tab {
    sites: Vec<Url>,
    line: String,
}

impl Tab {
    pub(super) fn all(forest: &ForestProjection) -> Vec<Self> {
        forest
            .tabs()
            .iter()
            .map(|tree| {
                let info = rest(forest, tree);
                let (RestLine::Page(line) | RestLine::Site(line)) = info.line;
                Self {
                    sites: info
                        .sites
                        .iter()
                        .filter_map(|s| Url::parse(s).ok())
                        .collect(),
                    line,
                }
            })
            .collect()
    }
}

pub(super) fn monogram(url: &Url, size: f32) -> Div {
    let site = site_key(url);
    let hash = site
        .bytes()
        .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let color = [
        0xd95c42, 0x3b7ad6, 0x2e9e5e, 0x9c6bde, 0xd9962e, 0x3b99ad, 0xd1547a, 0x6b7380,
    ][hash as usize % 8];
    row()
        .justify_center()
        .size(px(size))
        .flex_shrink_0()
        .rounded(px(3.))
        .bg(rgb(color))
        .text_size(px((size * 0.62).round()))
        .line_height(px(size))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(0xffffff))
        .child(
            site.chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string(),
        )
}

fn count(n: usize) -> String {
    format!("{n} page{}", if n == 1 { "" } else { "s" })
}

fn close_tree(id: TreeId, cx: &mut Context<Shell>) -> Stateful<Div> {
    let c = colors(cx);
    button("close", cx, move |s, cx| s.change(Change::Close(id), cx))
        .size(px(22.))
        .flex_shrink_0()
        .justify_center()
        .child(icon("close", 13., c.muted))
}

impl Shell {
    pub(super) fn toolbar(&self, side: f32, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let capture = self.capture.label(self.document);
        let location = self.location_label();
        let sharing = usize::from(capture.is_some()) + usize::from(location.is_some());
        let available = self.requested.0 as f32 - 400.;
        let label_width = (available / sharing.max(1) as f32).clamp(120., 280.);
        let service_caption = |label: &str| {
            if label_width < 170. {
                label
                    .split_once(" · ")
                    .map_or(label, |(action, _)| action)
                    .to_owned()
            } else {
                label.to_owned()
            }
        };
        let narrow = self.requested.0 as f32 - label_width * (sharing as f32) < 720.;
        let bar = row()
            .absolute()
            .left(px(side))
            .right_0()
            .top_0()
            .h(px(BAR))
            .bg(rgb(c.chrome))
            .px(px(8.))
            .border_b_1()
            .border_color(rgb(c.border))
            .when(self.collapsed, |s| s.child(Self::collapse(cx)))
            .when_some(capture, |s, label| {
                let caption = service_caption(&label);
                s.child(
                    button("stop-capture", cx, |s, cx| {
                        s.capture.stop();
                        s.page.send("capture-stop 0".into());
                        cx.notify();
                    })
                    .px_2()
                    .h(px(28.))
                    .flex_shrink_0()
                    .text_color(rgb(c.danger))
                    .tooltip(move |_, cx| cx.new(|_| Tip(label.clone())).into())
                    .child(div().max_w(px(label_width)).truncate().child(caption)),
                )
            })
            .when_some(location, |s, label| {
                let caption = service_caption(&label);
                s.child(
                    button("stop-location", cx, Self::stop_location)
                        .px_2()
                        .h(px(28.))
                        .flex_shrink_0()
                        .text_color(rgb(c.danger))
                        .tooltip(move |_, cx| cx.new(|_| Tip(label.clone())).into())
                        .child(div().max_w(px(label_width)).truncate().child(caption)),
                )
            });
        let title = match &self.mode {
            Mode::Find(p) => Some(p.scope.title()),
            Mode::Reader(_) => Some("Saved text"),
            Mode::Sync(_) => Some("Sync"),
            Mode::Settings(_) => Some("Settings"),
            Mode::Vault(_) => Some("Passwords"),
            Mode::Edit { draft, .. } => Some(draft.title()),
            _ => None,
        };
        if let Some(title) = title {
            return bar
                .child(
                    row()
                        .h(px(33.))
                        .px(px(7.))
                        .gap(px(5.))
                        .rounded_t(px(8.))
                        .bg(rgb(c.bg))
                        .border_t_2()
                        .border_color(rgb(c.green))
                        .child(icon("forest", 14., c.text))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .when(self.current().is_some() || title != "New tree", |d| {
                            d.child(
                                button("dismiss", cx, Self::dismiss)
                                    .size(px(20.))
                                    .justify_center()
                                    .child(icon("close", 15., c.text)),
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
        let focused = reference.or(self.document);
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
            page.map(|v| format!("{} · {}", site_key(&v.url), v.label()))
                .unwrap_or_else(|| "Search or enter an address".into())
        };
        let live = self.live_pages.iter().find(|p| Some(p.document) == focused);
        let back = live.map_or_else(
            || page.and_then(|v| v.navigation_parent()).is_some(),
            |page| page.history.back(&self.forest, &page.committed).is_some(),
        );
        let forward = live.is_some_and(|page| {
            page.history
                .forward(&self.forest, page.committed.visit)
                .is_some()
        }) || page.is_some_and(|v| !self.forest.children(v.id).is_empty());
        let visit = self
            .forest
            .current()
            .filter(|_| self.panes.enabled && self.document.is_some());
        let split = visit.is_some_and(|v| self.pane_label(v).is_some());
        let mut bar = bar
            .child(
                button("back", cx, |s, cx| s.page_command(Act::Back, cx))
                    .w(px(32.))
                    .flex_shrink_0()
                    .h(px(28.))
                    .justify_center()
                    .child(icon("back", 16., if back { c.muted } else { c.faint })),
            )
            .child(
                button("forward", cx, |s, cx| s.page_command(Act::Forward, cx))
                    .w(px(32.))
                    .flex_shrink_0()
                    .h(px(28.))
                    .justify_center()
                    .child(icon(
                        "forward",
                        16.,
                        if forward { c.muted } else { c.faint },
                    )),
            )
            .child(
                button("reload", cx, |s, cx| s.page_command(Act::Reload, cx))
                    .size(px(30.))
                    .flex_shrink_0()
                    .justify_center()
                    .tooltip(|_, cx| cx.new(|_| Tip("Reload    Ctrl+R".into())).into())
                    .child(icon("reload", 15., c.muted)),
            )
            .when(self.collapsed && visit.is_some(), |bar| {
                bar.child(Self::map_button(cx))
            })
            .child(
                button("search", cx, |s, cx| s.search(false, cx))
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
            .when(visit.is_some(), |bar| {
                bar.when_some(self.other_side(), |bar, other| {
                    let number = if self.third_visible() && self.reference_input().is_some() {
                        "3"
                    } else if other == 1 {
                        "1"
                    } else {
                        "2"
                    };
                    bar.child(
                        button("switch-pane", cx, Self::switch_pane)
                            .tooltip(|_, cx| cx.new(|_| Tip("Focus next pane".into())).into())
                            .flex_shrink_0()
                            .h(px(28.))
                            .px(px(6.))
                            .justify_center()
                            .child(pane_number(number, true, cx))
                            .child(icon("cycle", 16., c.ink)),
                    )
                })
                .when(
                    (!split && self.document != self.reference_doc())
                        || self.can_add_third()
                        || (self.parked_third() && self.other_side().is_some()),
                    |bar| {
                        bar.child(
                            button("add-pane", cx, Self::begin_add)
                                .h(px(28.))
                                .px_2()
                                .flex_shrink_0()
                                .bg(rgb(c.active))
                                .text_color(rgb(c.ink))
                                .font_weight(FontWeight::MEDIUM)
                                .child(icon("plus", 14., c.ink))
                                .child("Add pane")
                                .tooltip(|_, cx| {
                                    cx.new(|_| Tip("Add pane    Ctrl+Alt+S".into())).into()
                                }),
                        )
                    },
                )
                .when(split, |bar| {
                    let button = if self.document == self.reference_doc() {
                        button("dock", cx, Self::dock_float).child("Dock")
                    } else {
                        button("end-split", cx, Self::end_split)
                            .child("End split")
                            .tooltip(|_, cx| {
                                cx.new(|_| {
                                    Tip("Keep only this page in view    Ctrl+Alt+Shift+S".into())
                                })
                                .into()
                            })
                    };
                    bar.child(button.h(px(28.)).px_2().flex_shrink_0())
                })
                .when_some(
                    visit.filter(|_| !split && self.document != self.reference_doc()),
                    |bar, v| bar.child(self.grip(v, cx)),
                )
            })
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
        if let Some(page) = page {
            let id = page.id;
            let pinned = self.forest.standing(id) == Some(Standing::Pinned);
            let saved = self.bookmarks.iter().any(|b| b.url == page.url);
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

    fn map_button(cx: &mut Context<Self>) -> Stateful<Div> {
        button("show-map", cx, |s, cx| s.toggle_map(false, cx))
            .h(px(24.))
            .px(px(5.))
            .flex_shrink_0()
            .text_color(rgb(colors(cx).ink))
            .tooltip(|_, cx| cx.new(|_| Tip("Tree map    Ctrl+E".into())).into())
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

    pub(super) fn rail(&self, height: f32, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let tabs = self.forest.tabs();
        let simple = self.mode.overlay();
        let mut rail = stack()
            .h_full()
            .w(px(RAIL))
            .bg(rgb(c.chrome))
            .border_r_1()
            .border_color(rgb(c.border))
            .child(
                row()
                    .h(px(BAR))
                    .flex_shrink_0()
                    .pl(px(16.))
                    .pr(px(8.))
                    .border_b_1()
                    .border_color(rgb(c.border))
                    .gap(px(7.))
                    .child(icon("forest", 16., c.ink))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Canopy"),
                    )
                    .child(
                        button("new", cx, |s, cx| {
                            s.open(Scope::Search(PaletteScope::NewTree), false, cx)
                        })
                        .h(px(28.))
                        .px(px(4.))
                        .child(icon("plus", 15., c.text))
                        .child("New tree"),
                    )
                    .child(Self::collapse(cx)),
            );
        if simple || tabs.len() > 1 || matches!(self.mode, Mode::Tab(_)) {
            let list = stack()
                .mx(px(8.))
                .flex_shrink_0()
                .when(!simple, |s| {
                    s.max_h(px((height * 0.41).floor()))
                        .pb(px(8.))
                        .border_b_1()
                        .border_color(rgb(c.border))
                })
                .when(simple, |s| s.flex_1())
                .child(
                    row()
                        .px(px(8.))
                        .h(px(if simple { 30. } else { 36. }))
                        .flex_shrink_0()
                        .gap(px(6.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("Open trees"))
                        .child(c.muted().flex_1().child(tabs.len().to_string()))
                        .when(!simple, |d| {
                            d.child(
                                button("trees", cx, |s, cx| s.open(Scope::Trees, false, cx))
                                    .size(px(22.))
                                    .justify_center()
                                    .child(icon("search", 13., c.muted)),
                            )
                        }),
                )
                .child(
                    div()
                        .id("trees-scroll")
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.tab_scroll)
                        .children(
                            tabs.iter()
                                .zip(&self.tabs)
                                .map(|(t, tab)| self.tab(t, tab, simple, cx)),
                        ),
                );
            rail = rail.child(list);
        }
        if !simple && let Some(t) = self.active() {
            rail = rail.child(self.pages(t, cx));
        }
        rail.when(!simple, |s| s.child(div().flex_grow(1.))).child(
            button("history", cx, |s, cx| s.open(Scope::History, false, cx))
                .mx(px(8.))
                .my(px(6.))
                .h(px(32.))
                .flex_shrink_0()
                .px(px(8.))
                .gap(px(8.))
                .child(icon("history", 14., c.muted))
                .child("History"),
        )
    }

    fn tab(
        &self,
        t: &TreeSummary,
        tab: &Tab,
        simple: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let id = t.id;
        let page = self.main_visit(t);
        let active = self.active().is_some_and(|t| t.id == id);
        let primary = &self.forest.visit(page).unwrap().url;
        let others = tab.sites.iter().skip(1).take(2);
        let images = row()
            .flex_shrink_0()
            .justify_center()
            .w(px(41.))
            .gap(px(2.))
            .child(monogram(primary, if simple { 15. } else { 18. }))
            .child(
                stack()
                    .when(simple, |s| s.flex_row())
                    .gap(px(2.))
                    .children(others.map(|site| monogram(site, if simple { 11. } else { 13. }))),
            );
        button(format!("tab-{}", id.root()), cx, move |s, cx| {
            if active && s.error.is_none() && s.document.is_some() {
                if s.map_in(false) {
                    s.close_map(cx);
                } else {
                    s.dismiss(cx);
                }
            } else {
                s.navigate(Act::Select(page), cx)
            }
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, e: &MouseDownEvent, _, cx| s.sidebar_menu(page, e.position, cx)),
        )
        .h(px(if simple { 28. } else { 42. }))
        .pl(px(8.))
        .pr(px(4.))
        .gap(px(6.))
        .when(active, |s| s.bg(rgb(c.active)).text_color(rgb(c.ink)))
        .when(matches!(self.mode,Mode::Tab(v) if v==id), |s| {
            s.border_1().border_color(rgb(c.green))
        })
        .child(images)
        .child(
            stack()
                .flex_1()
                .child(label(t.title.clone()).font_weight(FontWeight::MEDIUM))
                .when(!simple, |s| {
                    let resume =
                        active && self.focused_page().is_some_and(|visit| visit.id != page);
                    s.child(c.muted().truncate().child(if resume {
                        format!("Resume · {}", tab.line)
                    } else {
                        tab.line.clone()
                    }))
                }),
        )
        .when(
            self.tree
                .audible
                .iter()
                .any(|v| self.forest.tree_of(*v) == Some(id)),
            |s| s.child(icon("speaker", 15., VOICE)),
        )
        .when(self.detached_main(id).is_some(), |s| {
            s.child(icon("pop-out", 14., c.ink))
        })
        .when(t.place.pinned(), |s| s.child(icon("pinned", 13., c.muted)))
        .child(close_tree(id, cx))
    }
    fn pages(&self, t: &TreeSummary, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let tree = t.id;
        let full = self.outlines.get(&tree).is_some_and(|o| o.full);
        let adding = self.map.as_ref().is_some_and(|m| m.adding)
            || matches!(&self.mode, Mode::Find(p) if matches!(p.scope, Scope::Third(_)));
        let focused = self
            .map
            .as_ref()
            .filter(|m| !m.detached)
            .and_then(|m| m.origin)
            .or_else(|| self.focused_page().map(|p| p.id));
        let heading = row()
            .h(px(72.))
            .flex_shrink_0()
            .px(px(6.))
            .gap(px(8.))
            .child(icon("forest", 23., c.green))
            .child(
                stack()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(17.))
                            .max_h(px(34.))
                            .overflow_hidden()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t.title.clone()),
                    )
                    .child(
                        row()
                            .gap(px(3.))
                            .when(full || self.column.hidden > 0, |row| {
                                row.child(
                                    button("whole", cx, Self::toggle_whole)
                                        .h(px(24.))
                                        .px(px(4.))
                                        .text_size(px(11.5))
                                        .child(if full {
                                            "Compact".into()
                                        } else {
                                            format!("All {} pages", t.page_count)
                                        }),
                                )
                            })
                            .when(!full && self.column.hidden == 0, |r| {
                                r.child(c.muted().child(count(t.page_count)))
                            })
                            .when(self.panes.enabled, |r| r.child(Self::map_button(cx))),
                    ),
            )
            .child(
                button("pin-tree", cx, move |s, cx| {
                    s.change(Change::PinTree(tree), cx)
                })
                .size(px(22.))
                .justify_center()
                .child(icon(
                    "pinned",
                    14.,
                    if t.place.pinned() { c.ink } else { c.muted },
                )),
            )
            .child(close_tree(tree, cx));
        let list =
            div()
                .min_h_0()
                .id("pages")
                .overflow_y_scroll()
                .track_scroll(&self.page_scroll)
                .children(self.column.rows.iter().map(|line| {
                    let id = line.id;
                    let v = self.forest.visit(id).unwrap();
                    let active = Some(id) == focused;
                    let occupied = adding && self.pane_label(id).is_some();
                    let pinned = self.forest.standing(id) == Some(Standing::Pinned);
                    let x = 14 + 15 * line.depth;
                    let mut path = String::new();
                    for i in 0..line.depth {
                        if line.guides & (1 << i) != 0 {
                            path.push_str(&format!(r#"<path d="M{} 0v34"/>"#, 14 + 15 * i));
                        }
                    }
                    let dash = if !line.skipped.is_empty() {
                        r#" stroke-dasharray="3 2""#
                    } else {
                        ""
                    };
                    path.push_str(&format!(r#"<path d="M{x} 0v11q0 6 6 6h7"{dash}/>"#));
                    let guide = drawing(&path, (x + 13) as f32, 34.)
                        .text_color(rgb(if line.path { c.ink } else { c.faint }));
                    button(format!("page-{id}"), cx, move |s, cx| {
                        if !occupied {
                            s.select_page(id, false, cx);
                        }
                    })
                    .when(!adding, |row| self.draggable_page(row, id, cx))
                    .when(occupied, |row| {
                        row.cursor_default().text_color(rgb(c.muted))
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            s.sidebar_menu(id, e.position, cx)
                        }),
                    )
                    .w_full()
                    .h(px(34.))
                    .pr(px(10.))
                    .gap(px(5.))
                    .when(active, |s| {
                        s.bg(rgb(c.active))
                            .text_color(rgb(c.ink))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(
                        matches!(self.mode, Mode::Row { id: v, .. } if v == id),
                        |s| s.border_1().border_color(rgb(c.green)),
                    )
                    .child(guide)
                    .child(monogram(&v.url, 16.))
                    .when(self.forest.is_waiting(id), |s| {
                        s.child(div().rounded_full().bg(rgb(c.green)).size(px(5.)))
                    })
                    .child(label(short_name(&self.forest, id)).flex_1())
                    .when_some(self.pane_label(id), |s, side| {
                        s.when(occupied, |s| {
                            s.child(c.muted().text_size(px(11.)).child("Open"))
                        })
                        .child(if matches!(side, "1" | "2" | "3") {
                            pane_number(side, active, cx)
                        } else {
                            c.muted().child(side)
                        })
                    })
                    .when(self.tree.audible.contains(&id), |s| {
                        s.child(icon("speaker", 15., VOICE))
                    })
                    .when(pinned, |s| s.child(icon("pinned", 13., c.muted)))
                    .when(!line.skipped.is_empty(), |s| {
                        s.child(
                            button(format!("trail-{id}"), cx, move |s, cx| {
                                s.reveal_path(id, cx)
                            })
                            .px(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(c.muted))
                            .tooltip(|_, cx| {
                                cx.new(|_| Tip("Reveal the pages on this path".into()))
                                    .into()
                            })
                            .child(format!("+{}", line.skipped.len())),
                        )
                    })
                }))
                .child(
                    button("branch", cx, move |s, cx| {
                        s.open(Scope::Branch(tree), false, cx)
                    })
                    .h(px(34.))
                    .pl(px(34.))
                    .text_color(rgb(c.muted))
                    .child(icon("plus", 14., c.muted))
                    .child("New branch"),
                );
        stack().px(px(8.)).child(heading).child(list)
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

impl Shell {
    pub(super) fn form_dialog(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (id, proceed) = self.form_question()?;
        let c = colors(cx);
        let mut choice = |name: &'static str, accept| {
            button(name, cx, move |s, cx| {
                s.answer_form(id, accept);
                cx.notify();
            })
            .px_3()
            .h(px(32.))
            .bg(rgb(if accept { c.active } else { c.tile }))
            .border_1()
            .border_color(rgb(if proceed == accept { c.green } else { c.border }))
            .child(name)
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
                    stack()
                        .id("form-return")
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .w(px(380.))
                        .p_4()
                        .gap_3()
                        .bg(rgb(c.chrome))
                        .rounded_lg()
                        .shadow_lg()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Return to a form result?"),
                        )
                        .child("The site may receive your form again and repeat the action.")
                        .child(buttons),
                ),
        )
    }
}
