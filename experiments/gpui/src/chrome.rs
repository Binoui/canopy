use super::*;
use canopy::{
    browser::Standing,
    forest::{RestLine, rest},
    naming::{short_name, site_key},
};
use gpui::{Div, FontWeight, Stateful, svg};

pub(crate) mod account;
pub(crate) mod passwords;
mod start;

pub const BG: u32 = 0x0f0f0f;
pub const TEXT: u32 = 0xececec;
pub const MUTED: u32 = 0x959595;
const CHROME: u32 = 0x141414;
const BORDER: u32 = 0x292929;
const TILE: u32 = 0x1c1c1c;
const HOVER: u32 = 0x242424;
const GREEN: u32 = 0x3fcf7d;
const INK: u32 = 0x7fe3a9;
const ACTIVE: u32 = 0x1a3024;

fn row() -> Div {
    div().flex().items_center()
}
fn stack() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
fn muted() -> Div {
    div().text_color(rgb(MUTED)).text_size(px(11.5))
}
fn label(text: impl Into<gpui::SharedString>) -> Div {
    div().min_w_0().truncate().child(text.into())
}

fn button(
    id: impl Into<gpui::ElementId>,
    cx: &mut Context<Shell>,
    action: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    row()
        .id(id)
        .rounded(px(6.))
        .cursor_pointer()
        .gap(px(5.))
        .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            action(this, cx);
        }))
}

fn icon(name: &str, size: f32, color: u32) -> gpui::Svg {
    let path = match name {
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

fn monogram(url: &Url, size: f32) -> Div {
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
    button("close", cx, move |s, cx| s.change(Change::Close(id), cx))
        .size(px(22.))
        .flex_shrink_0()
        .justify_center()
        .child(icon("close", 13., MUTED))
}

impl Shell {
    pub(super) fn toolbar(&self, side: f32, cx: &mut Context<Self>) -> Div {
        let bar = row()
            .absolute()
            .left(px(side))
            .right_0()
            .top_0()
            .h(px(BAR))
            .bg(rgb(CHROME))
            .px(px(8.))
            .border_b_1()
            .border_color(rgb(BORDER))
            .when(self.collapsed, |s| s.child(Self::collapse(cx)));
        let title = match &self.mode {
            Mode::Find(p) => Some(p.scope.title()),
            Mode::Reader(_) => Some("Saved text"),
            Mode::Sync(_) => Some("Sync"),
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
                        .bg(rgb(BG))
                        .border_t_2()
                        .border_color(rgb(GREEN))
                        .child(icon("forest", 14., TEXT))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .when(self.current().is_some() || title != "New tree", |d| {
                            d.child(
                                button("dismiss", cx, Self::dismiss)
                                    .size(px(20.))
                                    .justify_center()
                                    .child(icon("close", 15., TEXT)),
                            )
                        }),
                )
                .child(div().flex_1())
                .when(title != "Sync", |bar| bar.child(self.sync_button(cx)))
                .when(side == 0. && title != "History", |s| {
                    s.child(
                        button("history", cx, |s, cx| s.open(Scope::History, false, cx))
                            .h(px(28.))
                            .px(px(10.))
                            .child(icon("history", 14., MUTED))
                            .child("History"),
                    )
                });
        }
        let text = if self.error.is_some() || self.loading.is_some() {
            self.location().to_owned()
        } else {
            self.current()
                .map(|v| format!("{} · {}", site_key(&v.url), v.label()))
                .unwrap_or_else(|| "Search or enter an address".into())
        };
        let narrow = side > 0. && self.requested.0 < 650;
        let mut bar = bar
            .child(
                button("back", cx, |s, cx| s.navigate(Act::Back, cx))
                    .w(px(32.))
                    .flex_shrink_0()
                    .h(px(28.))
                    .justify_center()
                    .child(icon(
                        "back",
                        16.,
                        if self.current().and_then(|v| v.navigation_parent()).is_some() {
                            MUTED
                        } else {
                            0x5c5c5c
                        },
                    )),
            )
            .child(
                button("forward", cx, |s, cx| s.navigate(Act::Forward, cx))
                    .w(px(32.))
                    .flex_shrink_0()
                    .h(px(28.))
                    .justify_center()
                    .child(icon(
                        "forward",
                        16.,
                        if self
                            .current()
                            .is_some_and(|v| !self.forest.children(v.id).is_empty())
                        {
                            MUTED
                        } else {
                            0x5c5c5c
                        },
                    )),
            )
            .child(
                button("search", cx, |s, cx| s.search(false, cx))
                    .w(px(680.))
                    .min_w_0()
                    .h(px(28.))
                    .bg(rgb(BG))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .px(px(8.))
                    .gap(px(8.))
                    .text_color(rgb(MUTED))
                    .child(icon("search", 14., MUTED))
                    .child(label(text).flex_1())
                    .when(!narrow, |s| s.child(shortcut("Ctrl K"))),
            )
            .child(div().flex_grow(1.).min_w(px(6.)))
            .child(
                button("reload", cx, |s, cx| s.navigate(Act::Reload, cx))
                    .size(px(30.))
                    .flex_shrink_0()
                    .justify_center()
                    .child(icon("reload", 15., MUTED)),
            );
        if let Some(page) = self.current() {
            let id = page.id;
            let pinned = self.forest.standing(id) == Some(Standing::Pinned);
            let saved = self.bookmarks.iter().any(|b| b.url == page.url);
            bar = bar
                .child(
                    button("pin", cx, move |s, cx| s.change(Change::PinPage(id), cx))
                        .h(px(28.))
                        .px(px(7.))
                        .child(icon("pinned", 16., if pinned { INK } else { TEXT }))
                        .when(!narrow, |s| {
                            s.child(if pinned { "Unpin page" } else { "Pin page" })
                        }),
                )
                .child(
                    button("bookmark", cx, |s, cx| s.change(Change::Bookmark, cx))
                        .size(px(30.))
                        .flex_shrink_0()
                        .justify_center()
                        .child(icon("bookmark", 16., if saved { INK } else { MUTED })),
                );
        }
        bar.children(self.login_button(narrow, cx))
            .child(self.sync_button(cx))
    }

    fn sync_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        use canopy::sync::State;
        let color = match self.sync_status.state {
            State::Off => MUTED,
            State::Working => 0x7dbcf7,
            State::UpToDate { .. } => GREEN,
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
        button("column", cx, |s, cx| {
            s.collapsed = !s.collapsed;
            if !s.mode.overlay() {
                s.mode = Mode::Read;
            }
            cx.notify();
        })
        .size(px(26.))
        .justify_center()
        .child(icon("column", 15., MUTED))
    }

    pub(super) fn rail(&self, height: f32, cx: &mut Context<Self>) -> Div {
        let tabs = self.forest.tabs();
        let simple = self.mode.overlay();
        let mut rail = stack()
            .h_full()
            .w(px(RAIL))
            .bg(rgb(CHROME))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                row()
                    .h(px(BAR))
                    .flex_shrink_0()
                    .pl(px(16.))
                    .pr(px(8.))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .gap(px(7.))
                    .child(icon("forest", 16., INK))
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
                        .child(icon("plus", 15., TEXT))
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
                        .border_color(rgb(0x393939))
                })
                .when(simple, |s| s.flex_1())
                .child(
                    row()
                        .px(px(8.))
                        .h(px(if simple { 30. } else { 36. }))
                        .flex_shrink_0()
                        .gap(px(6.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("Open trees"))
                        .child(muted().flex_1().child(tabs.len().to_string()))
                        .when(!simple, |d| {
                            d.child(
                                button("trees", cx, |s, cx| s.open(Scope::Trees, false, cx))
                                    .size(px(22.))
                                    .justify_center()
                                    .child(icon("search", 13., MUTED)),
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
                .child(icon("history", 14., MUTED))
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
        let id = t.id;
        let page = t.last_visit;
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
                s.dismiss(cx)
            } else {
                s.navigate(Act::Select(page), cx)
            }
        })
        .h(px(if simple { 28. } else { 42. }))
        .pl(px(8.))
        .pr(px(4.))
        .gap(px(6.))
        .when(active, |s| s.bg(rgb(ACTIVE)).text_color(rgb(INK)))
        .when(matches!(self.mode,Mode::Tab(v) if v==id), |s| {
            s.border_1().border_color(rgb(GREEN))
        })
        .child(images)
        .child(
            stack()
                .flex_1()
                .child(label(t.title.clone()).font_weight(FontWeight::MEDIUM))
                .when(!simple, |s| {
                    s.child(muted().truncate().child(tab.line.clone()))
                }),
        )
        .when(t.place.pinned(), |s| s.child(icon("pinned", 13., MUTED)))
        .child(close_tree(id, cx))
    }
    fn pages(&self, t: &TreeSummary, cx: &mut Context<Self>) -> Div {
        let tree = t.id;
        let heading = row()
            .h(px(72.))
            .flex_shrink_0()
            .px(px(6.))
            .gap(px(8.))
            .child(icon("forest", 23., GREEN))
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
                    .child(muted().child(count(t.page_count))),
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
                    if t.place.pinned() { INK } else { MUTED },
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
                    let active = Some(id) == self.forest.current();
                    let pinned = self.forest.standing(id) == Some(Standing::Pinned);
                    let x = 14 + 15 * line.depth;
                    let mut path = String::new();
                    for i in 0..line.depth {
                        if line.guides & (1 << i) != 0 {
                            path.push_str(&format!(r#"<path d="M{} 0v34"/>"#, 14 + 15 * i));
                        }
                    }
                    let dash = if line.skip > 0 {
                        r#" stroke-dasharray="3 2""#
                    } else {
                        ""
                    };
                    path.push_str(&format!(r#"<path d="M{x} 0v11q0 6 6 6h7"{dash}/>"#));
                    let guide = drawing(&path, (x + 13) as f32, 34.)
                        .text_color(rgb(if line.path { INK } else { 0x545454 }));
                    button(format!("page-{id}"), cx, move |s, cx| {
                        s.navigate(Act::Select(id), cx)
                    })
                    .w_full()
                    .h(px(34.))
                    .pr(px(10.))
                    .gap(px(5.))
                    .when(active, |s| {
                        s.bg(rgb(ACTIVE))
                            .text_color(rgb(INK))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(matches!(self.mode,Mode::Row(v) if v==id), |s| {
                        s.border_1().border_color(rgb(GREEN))
                    })
                    .child(guide)
                    .child(monogram(&v.url, 16.))
                    .when(self.forest.is_waiting(id), |s| {
                        s.child(div().rounded_full().bg(rgb(GREEN)).size(px(5.)))
                    })
                    .child(label(short_name(&self.forest, id)).flex_1())
                    .when(pinned, |s| s.child(icon("pinned", 13., MUTED)))
                    .when(line.skip > 0, |s| {
                        s.child(
                            button("trail", cx, Self::toggle_whole)
                                .px(px(4.))
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(format!("+{}", line.skip)),
                        )
                    })
                }))
                .child(
                    button("branch", cx, move |s, cx| {
                        s.open(Scope::Branch(tree), false, cx)
                    })
                    .h(px(34.))
                    .pl(px(34.))
                    .text_color(rgb(MUTED))
                    .child(icon("plus", 14., MUTED))
                    .child("New branch"),
                )
                .when(self.whole || self.column.hidden > 0, |s| {
                    s.child(
                        button("whole", cx, Self::toggle_whole)
                            .h(px(30.))
                            .mt(px(8.))
                            .px(px(8.))
                            .gap(px(7.))
                            .bg(rgb(0x222222))
                            .text_size(px(12.))
                            .child(icon("forest", 14., TEXT))
                            .child(div().flex_1().child(if self.whole {
                                "Show open pages"
                            } else {
                                "Show whole tree"
                            }))
                            .child(icon(
                                if self.whole { "chevron" } else { "forward" },
                                13.,
                                TEXT,
                            )),
                    )
                });
        stack().px(px(8.)).child(heading).child(list)
    }
}

fn shortcut(text: &'static str) -> Div {
    muted()
        .border_1()
        .border_color(rgb(BORDER))
        .rounded(px(4.))
        .px(px(5.))
        .child(text)
}
