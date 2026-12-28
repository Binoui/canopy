use super::*;
use canopy::palette::Group;
use gpui::{HighlightStyle, StyledText};

/// How wide a screen's column gets.
const WIDTH: f32 = 720.;
const ROW: f32 = 36.;
const HEADING: f32 = 30.;

/// Where the words of a search appear in a title.
fn matches(title: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let folded = title.to_lowercase();
    if folded.len() != title.len() {
        return Vec::new();
    }
    let mut found: Vec<std::ops::Range<usize>> = query
        .to_lowercase()
        .split_whitespace()
        .filter_map(|word| folded.find(word).map(|at| at..at + word.len()))
        .filter(|r| title.is_char_boundary(r.start) && title.is_char_boundary(r.end))
        .collect();
    found.sort_by_key(|r| r.start);
    let mut end = 0;
    found.retain(|r| {
        let clear = r.start >= end;
        end = end.max(r.end);
        clear
    });
    found
}

fn detail_color(selected: bool, c: theme::Colors) -> gpui::Rgba {
    if selected {
        rgb(c.active).blend(rgb(c.ink).alpha(0.76))
    } else {
        rgb(c.muted)
    }
}

/// A row in a list of results. The selected one keeps its colour under the pointer.
fn choice(
    id: impl Into<gpui::ElementId>,
    selected: bool,
    cx: &mut Context<Shell>,
    action: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let c = colors(cx);
    let row = if selected {
        clickable(id, cx, action)
            .bg(rgb(c.active))
            .text_color(rgb(c.ink))
    } else {
        button(id, cx, action).text_color(c.soft())
    };
    row.h(px(ROW)).gap(px(10.)).px(px(10.)).text_size(px(13.))
}

fn enter(c: theme::Colors) -> Div {
    div()
        .flex_shrink_0()
        .ml(px(4.))
        .text_size(px(11.))
        .text_color(rgb(c.active).blend(rgb(c.ink).alpha(0.8)))
        .child("Enter")
}

impl Shell {
    pub(crate) fn overlay(&self, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        if let Mode::Vault(form) = &self.mode {
            return self.vault_panel(form, cx);
        }
        if let Mode::Settings(form) = &self.mode {
            return self.settings_panel(form, cx);
        }
        if let Mode::Sync(form) = &self.mode {
            return self.account_panel(form, cx);
        }
        let container = stack().items_center().size_full().px(px(40.)).pt(px(28.));
        if let Mode::Edit {
            draft,
            address,
            error,
            ..
        } = &self.mode
        {
            let hint = match draft {
                Draft::Note(_) => "What do you want to remember?",
                Draft::Bookmark => "Enter a URL",
            };
            return container.child(
                stack()
                    .w_full()
                    .max_w(px(WIDTH))
                    .gap(px(14.))
                    .child(
                        c.field()
                            .h(px(44.))
                            .px(px(14.))
                            .text_size(px(15.))
                            .child(editor(address, hint, cx)),
                    )
                    .when_some(error.as_ref(), |s, e| {
                        s.child(div().text_color(rgb(c.danger)).child(e.clone()))
                    })
                    .child(
                        row()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                button("cancel", cx, Self::dismiss)
                                    .h(px(32.))
                                    .px(px(12.))
                                    .child("Cancel"),
                            )
                            .child(
                                clickable("save", cx, Self::save)
                                    .h(px(32.))
                                    .px(px(14.))
                                    .bg(rgb(c.active))
                                    .text_color(rgb(c.ink))
                                    .font_weight(FontWeight(550.))
                                    .child("Save"),
                            ),
                    ),
            );
        }
        if let Mode::Reader(capture) = &self.mode {
            let page = capture.visit;
            return container.child(
                stack()
                    .w_full()
                    .max_w(px(WIDTH))
                    .h_full()
                    .gap(px(14.))
                    .child(
                        label(capture.title.clone())
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        button("source", cx, move |s, cx| s.navigate(Act::Select(page), cx))
                            .h(px(28.))
                            .ml(px(-8.))
                            .px(px(8.))
                            .self_start()
                            .text_color(rgb(c.ink))
                            .child("Open source")
                            .child(icon("forward", 14., c.ink)),
                    )
                    .child(
                        div()
                            .id("reader")
                            .overflow_y_scroll()
                            .flex_1()
                            .text_size(px(16.))
                            .line_height(px(26.))
                            .pb(px(42.))
                            .child(capture.text.clone()),
                    ),
            );
        }
        let Mode::Find(p) = &self.mode else {
            return container;
        };
        self.palette_view(p, f32::from(self.main_page_bounds.size.width) as u32, cx)
    }

    pub(in crate::app) fn palette_view(
        &self,
        p: &Palette,
        width: u32,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = colors(cx);
        let padding = if width < 620 { 16 } else { 40 };
        // The field keeps its place when results replace the bookmarks.
        let above = if p.scope.directory() {
            div().h(px(28.))
        } else {
            div().h(gpui::relative(0.15)).min_h(px(16.))
        };
        let container = stack()
            .items_center()
            .size_full()
            .px(px(padding as f32))
            .child(above.flex_shrink_0());
        let mut pane = stack()
            .w_full()
            .max_w(px(WIDTH))
            .flex_1()
            .child(self.field(p, width, cx));
        if let Scope::Search(PaletteScope::From(id)) | Scope::Reference(id) = p.scope
            && let Some(v) = self.forest.visit(id)
        {
            pane = pane.child(
                row()
                    .h(px(36.))
                    .flex_shrink_0()
                    .justify_center()
                    .gap(px(7.))
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child("From")
                    .child(self.visit_icon(v, 14., cx))
                    .child(label(v.label().to_owned())),
            );
        }
        if p.scope == Scope::History && (p.deleted.is_some() || p.history_error.is_some()) {
            pane = pane.child(
                row()
                    .flex_shrink_0()
                    .mt(px(8.))
                    .h(px(44.))
                    .gap(px(12.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .rounded(px(10.))
                    .bg(rgb(c.tile))
                    .child(
                        label(
                            p.history_error
                                .or_else(|| p.deleted.as_ref().map(|(target, _)| target.feedback()))
                                .unwrap_or_default(),
                        )
                        .when(p.history_error.is_some(), |s| s.text_color(rgb(c.danger))),
                    )
                    .when_some(p.deleted.as_ref(), |s, (_, deleted)| {
                        let id = deleted.id();
                        s.child(
                            button("undo-delete", cx, move |s, cx| {
                                s.history_action(HistoryAction::Undo(id), cx)
                            })
                            .h(px(32.))
                            .px(px(12.))
                            .text_color(rgb(c.ink))
                            .font_weight(FontWeight(550.))
                            .child("Undo"),
                        )
                    }),
            );
        }
        if p.start() && self.is_private() {
            let message = stack()
                .items_center()
                .text_center()
                .gap(px(10.))
                .mt(px(40.))
                .child(icon("moon", 32., c.voice))
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Private browsing"),
                )
                .child(
                    c.muted()
                        .child("Close this window to discard its trees, history and site data."),
                )
                .child(c.muted().child("Files you download stay on this device."));
            return container.child(pane.child(message));
        }
        if p.start() {
            pane = pane.child(self.native_actions(p.scope, width, cx));
        }
        if let Some(layout) = &p.launcher {
            pane = pane.child(self.launcher_view(
                p,
                layout,
                width.saturating_sub(2 * padding).min(WIDTH as u32),
                cx,
            ));
        } else {
            pane = pane.child(self.results(p, cx));
        }
        container.child(pane)
    }

    pub(in crate::app) fn quick_open(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let Mode::Find(p) = &self.mode else {
            return None;
        };
        if !p.quick() {
            return None;
        }
        let c = colors(cx);
        let mut panel = stack()
            .id("quick-open")
            .w_full()
            .max_w(px(520.))
            .max_h_full()
            .rounded(px(14.))
            .bg(rgb(c.bg))
            .border_1()
            .border_color(rgb(c.border))
            .shadow(c.float())
            .occlude()
            .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(self.field(p, f32::from(self.main_page_bounds.size.width) as u32, cx));
        if p.start() && !self.is_private() {
            let all = p.bookmark_scroll().is_some();
            panel = panel.child(
                row()
                    .h(px(36.))
                    .flex_shrink_0()
                    .pt(px(6.))
                    .pl(px(16.))
                    .pr(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(
                        div()
                            .flex_1()
                            .child(if all { "All bookmarks" } else { "Bookmarks" }),
                    )
                    .when(self.bookmarks.len() > launcher::SLOTS, |r| {
                        r.child(
                            button("more-bookmarks", cx, move |s, cx| {
                                s.present(
                                    if all {
                                        Presentation::Quick
                                    } else {
                                        Presentation::AllBookmarks(
                                            gpui::UniformListScrollHandle::new(),
                                        )
                                    },
                                    cx,
                                );
                            })
                            .h(px(26.))
                            .px(px(8.))
                            .child(if all {
                                "Show fewer"
                            } else {
                                "Show all"
                            }),
                        )
                    }),
            );
        }
        if let Some(scroll) = p.bookmark_scroll().filter(|_| !p.items.is_empty()) {
            panel = panel.child(
                gpui::uniform_list(
                    "all-bookmarks",
                    p.items.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        let Mode::Find(p) = &s.mode else {
                            return vec![];
                        };
                        range
                            .map(|i| s.result(p, &p.items[i].1, i, cx).w_full())
                            .collect()
                    }),
                )
                .track_scroll(scroll)
                .px(px(6.))
                .pb(px(6.))
                .h(px(p.items.len().min(8) as f32 * ROW + 6.)),
            );
        } else {
            let headings = if p.start() {
                0
            } else {
                p.items.chunk_by(|a, b| a.0 == b.0).count()
            };
            let above = if p.start() { 0. } else { 6. };
            let height = p.items.len().max(1) as f32 * ROW + headings as f32 * HEADING + above + 6.;
            panel = panel.child(
                stack()
                    .h(px(height.min(372.)))
                    .child(self.results(p, cx).px(px(6.)).pt(px(above)).pb(px(6.))),
            );
        }
        Some(
            stack()
                .id("quick-backdrop")
                .absolute()
                .inset_0()
                .when(cx.has_active_drag() && !self.collapsed, |d| {
                    d.left(self.main_page_bounds.left())
                })
                .occlude()
                .items_center()
                .bg(c.veil())
                .px(px(12.))
                .pt(px(62.))
                .pb(px(12.))
                .on_click(cx.listener(|s, _, _, cx| s.dismiss(cx)))
                .child(panel),
        )
    }

    fn field(&self, p: &Palette, width: u32, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let value = p.address.text();
        let hint = match p.scope {
            Scope::History => "Search history",
            Scope::Trees => "Find tabs by title, address or session",
            Scope::Pane(_) if width < 310 => "Search or URL",
            _ => "Search everything or enter a URL",
        };
        let focused = matches!(self.mode, Mode::Find(_));
        let text = if focused {
            editor(&p.address, hint, cx)
        } else {
            label(if value.is_empty() {
                hint.to_owned()
            } else {
                value.to_owned()
            })
            .flex_1()
            .text_color(rgb(if value.is_empty() { c.muted } else { c.text }))
        };
        let quick = p.quick();
        let field = if quick {
            row()
                .h(px(52.))
                .pl(px(16.))
                .pr(px(10.))
                .border_b_1()
                .border_color(rgb(c.border))
        } else {
            c.field().h(px(44.)).pl(px(14.)).pr(px(8.))
        };
        let search = (!p.scope.directory() && !value.is_empty() && width >= 600).then(|| {
            button("google", cx, Self::google)
                .h(px(28.))
                .px(px(8.))
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(rgb(c.muted))
                .child("Shift Enter searches the web")
        });
        field
            .flex_shrink_0()
            .gap(px(11.))
            .text_size(px(15.))
            .cursor_text()
            .child(icon("search", 16., c.muted))
            .child(text)
            .children(search)
            .when(!value.is_empty(), |s| {
                s.child(
                    button("clear", cx, |s, cx| {
                        if let Mode::Find(p) = &s.mode {
                            s.present(
                                if p.quick() {
                                    Presentation::Quick
                                } else {
                                    Presentation::Page
                                },
                                cx,
                            );
                        }
                    })
                    .size(px(28.))
                    .flex_shrink_0()
                    .justify_center()
                    .child(icon("close", 15., c.muted)),
                )
            })
    }

    fn results(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        div()
            .id("results")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.result_scroll)
            .when(!p.quick(), |s| s.pt(px(8.)).pb(px(16.)))
            .when(p.items.is_empty(), |s| {
                s.child(row().h(px(ROW)).px(px(10.)).text_color(rgb(c.muted)).child(
                    if p.quick() && p.start() {
                        "Type a title or address to search."
                    } else if p.scope == Scope::History && self.forest.history().is_empty() {
                        "Closed trees appear here."
                    } else {
                        "No matching results"
                    },
                ))
            })
            .children(p.items.iter().enumerate().map(|(i, (g, item))| {
                let group = match g {
                    Group::Trees if p.scope.directory() => p.scope.title(),
                    Group::Trees => "Trees",
                    Group::Pending => "Waiting in this tree",
                    Group::Elsewhere if !p.scope.directory() => Group::Web.title(),
                    _ => g.title(),
                };
                // The bar already names a screen that shows one kind of thing.
                let heading = !p.start()
                    && (i == 0 || p.items[i - 1].0 != *g)
                    && (p.quick() || group != p.scope.title());
                let entry = if p.scope == Scope::History {
                    self.history_row(p, item, i, cx).into_any_element()
                } else if p.scope == Scope::Trees
                    && let PaletteItem::Tree(id) = item
                {
                    let id = *id;
                    let tree = self.forest.tree(id).unwrap();
                    row()
                        .gap(px(4.))
                        .child(self.result(p, item, i, cx).flex_1().min_w_0())
                        .child(
                            button(("note", i), cx, move |s, cx| s.edit(Draft::Note(id), cx))
                                .text_size(px(12.))
                                .text_color(rgb(c.muted))
                                .px(px(8.))
                                .h(px(ROW))
                                .max_w(gpui::relative(0.34))
                                .child(icon("note", 14., c.muted))
                                .child(label(
                                    tree.note.clone().unwrap_or_else(|| "Add a note".into()),
                                )),
                        )
                        .into_any_element()
                } else {
                    self.result(p, item, i, cx).into_any_element()
                };
                stack()
                    .when(heading, |s| {
                        s.child(
                            c.muted()
                                .h(px(HEADING))
                                .pt(px(8.))
                                .pl(px(10.))
                                .line_height(px(18.))
                                .child(group),
                        )
                    })
                    .child(entry)
            }))
    }

    fn history_row(
        &self,
        p: &Palette,
        item: &PaletteItem,
        i: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = colors(cx);
        let entry = row().group("history-row").gap(px(4.));
        let selected = p.index == i;
        let entry = match item {
            PaletteItem::Tree(id) => {
                let id = *id;
                let expanded = p.expanded == Some(id);
                let entry = if self.forest.tree(id).unwrap().page_count > 1 {
                    entry.child(
                        button(format!("disclose-{}", id.root()), cx, move |s, cx| {
                            s.disclose_history(id, !expanded, cx)
                        })
                        .size(px(24.))
                        .flex_shrink_0()
                        .justify_center()
                        .child(icon(
                            if expanded { "chevron" } else { "forward" },
                            14.,
                            c.muted,
                        )),
                    )
                } else {
                    entry.pl(px(28.))
                };
                entry.child(self.result(p, item, i, cx).flex_1().min_w_0())
            }
            PaletteItem::Page(id) => {
                let id = *id;
                let v = self.forest.visit(id).unwrap();
                let depth = std::iter::successors(Some(v), |v| self.forest.visit(v.parent?))
                    .take(7)
                    .count();
                let narrow = self.main_page_bounds.size.width < px(600.);
                let indent = if narrow {
                    12. * depth as f32
                } else {
                    28. + 16. * depth as f32
                };
                entry.pl(px(indent)).child(
                    choice(format!("history-page-{id}"), selected, cx, move |s, cx| {
                        s.navigate(Act::Select(id), cx)
                    })
                    .flex_1()
                    .min_w_0()
                    .when(!narrow, |s| s.child(self.visit_icon(v, 16., cx)))
                    .child(label(v.label().to_owned()).flex_1())
                    .child(
                        label(match tab_kind(&v.url) {
                            TabKind::Web => v.url.to_string(),
                            TabKind::Note => "Note".into(),
                            TabKind::Image => "Image".into(),
                        })
                        .max_w(gpui::relative(0.4))
                        .text_size(px(12.))
                        .text_color(detail_color(selected, c)),
                    )
                    .when(selected && !narrow, |s| s.child(enter(c))),
                )
            }
            _ => unreachable!("history contains only trees and pages"),
        };
        entry.when_some(HistoryTarget::for_item(&self.forest, item), |s, target| {
            let action = target.label();
            s.child(
                button(format!("{action}-{}", target.visit()), cx, move |s, cx| {
                    s.history_action(HistoryAction::Delete(target), cx)
                })
                .flex_shrink_0()
                .h(px(28.))
                .px(px(8.))
                .text_size(px(12.))
                .text_color(rgb(c.danger))
                .when(!selected, |b| {
                    b.invisible().group_hover("history-row", |b| b.visible())
                })
                .child(action),
            )
        })
    }

    fn result(
        &self,
        p: &Palette,
        item: &PaletteItem,
        i: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let selected = p.index == i;
        let (mark, title, detail) = match item {
            PaletteItem::Page(id) => {
                let v = self.forest.visit(*id).unwrap();
                let t = self.forest.tree(self.forest.tree_of(*id).unwrap()).unwrap();
                (
                    self.visit_icon(v, 16., cx),
                    self.page_label(*id),
                    t.title.clone(),
                )
            }
            PaletteItem::Tree(id) => {
                let t = self.forest.tree(*id).unwrap();
                (
                    icon("forest", 16., c.muted).into_any_element(),
                    t.title.clone(),
                    if t.place.open_elsewhere().is_some() {
                        "Continue here".to_owned()
                    } else if let Some(group) = self.organization.layout.group(t.id) {
                        format!("{} · {}", group.title, t.root_host)
                    } else {
                        format!("{} · {}", t.root_host, count(t.page_count))
                    },
                )
            }
            PaletteItem::Go(url) => (
                self.site_icon(url, 16., cx),
                url.to_string(),
                "Go to address".into(),
            ),
            PaletteItem::WebSearch { query, .. } => (
                icon("search", 16., c.muted).into_any_element(),
                format!("Search the web for “{query}”"),
                self.search_engine.get().label(),
            ),
            PaletteItem::Bookmark(b) => (
                self.site_icon(&b.url, 16., cx),
                b.label().to_owned(),
                site_key(&b.url).to_owned(),
            ),
            PaletteItem::Imported(p) => (
                self.site_icon(&p.url, 16., cx),
                p.title.clone(),
                site_key(&p.url).to_owned(),
            ),
            PaletteItem::Saved { title, excerpt, .. } => (
                icon("file", 16., c.muted).into_any_element(),
                title.clone(),
                excerpt.split_whitespace().collect::<Vec<_>>().join(" "),
            ),
            PaletteItem::Suggestion(_) => unreachable!("recommendations appear in the launcher"),
        };
        let strong = HighlightStyle {
            color: (!selected).then(|| rgb(c.text).into()),
            font_weight: Some(FontWeight(650.)),
            ..HighlightStyle::default()
        };
        let bold = matches(&title, p.address.text())
            .into_iter()
            .map(|range| (range, strong));
        let title = StyledText::new(title).with_highlights(bold.collect::<Vec<_>>());
        let result = choice(("result", i), selected, cx, move |s, cx| {
            s.choose(i, false, cx)
        })
        .child(mark)
        .child(div().flex_1().min_w_0().truncate().child(title))
        .child(
            label(detail)
                .max_w(gpui::relative(0.35))
                .text_size(px(12.))
                .text_color(detail_color(selected, c)),
        )
        .when(selected, |s| s.child(enter(c)));
        if let PaletteItem::Bookmark(b) = item {
            return self.bookmark_actions(result, b, cx);
        }
        result
    }
}
