use super::*;
use canopy::{
    palette::Group,
    suggest::Suggestion,
    views::{Continuation, PageBadge},
};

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
        let container = stack().items_center().size_full().px(px(32.)).pt(px(44.));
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
                    .max_w(px(680.))
                    .gap(px(16.))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(draft.title()),
                    )
                    .child(
                        row()
                            .h(px(52.))
                            .px(px(18.))
                            .rounded(px(12.))
                            .bg(rgb(c.tile))
                            .border_1()
                            .border_color(rgb(c.green))
                            .text_size(px(15.))
                            .child(editor(address, hint, cx)),
                    )
                    .when_some(error.as_ref(), |s, e| {
                        s.child(div().text_color(rgb(c.danger)).child(e.clone()))
                    })
                    .child(
                        row()
                            .gap(px(14.))
                            .child(
                                button("save", cx, Self::save)
                                    .h(px(34.))
                                    .px(px(14.))
                                    .bg(rgb(c.ink))
                                    .text_color(rgb(c.bg))
                                    .child("Save"),
                            )
                            .child(
                                button("cancel", cx, Self::dismiss)
                                    .h(px(34.))
                                    .px(px(14.))
                                    .child("Cancel"),
                            ),
                    ),
            );
        }
        if let Mode::Reader(capture) = &self.mode {
            let page = capture.visit;
            return container.child(
                stack()
                    .w_full()
                    .max_w(px(720.))
                    .h_full()
                    .gap(px(20.))
                    .child(label(capture.title.clone()).text_size(px(23.)))
                    .child(
                        button("source", cx, move |s, cx| s.navigate(Act::Select(page), cx))
                            .text_color(rgb(c.ink))
                            .child("Open source")
                            .child(icon("forward", 15., c.ink)),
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
        let mut pane = stack()
            .w_full()
            .max_w(px(820.))
            .h_full()
            .child(self.field(p, cx));
        if let Scope::Search(PaletteScope::From(id)) | Scope::Reference(id) = p.scope
            && let Some(v) = self.forest.visit(id)
        {
            pane = pane.child(
                row()
                    .h(px(44.))
                    .flex_shrink_0()
                    .gap(px(7.))
                    .text_color(rgb(c.muted))
                    .child("From")
                    .child(monogram(&v.url, 12.))
                    .child(label(v.label().to_owned())),
            );
        }
        if p.scope == Scope::History && (p.deleted.is_some() || p.history_error.is_some()) {
            pane = pane.child(
                row()
                    .flex_shrink_0()
                    .h(px(50.))
                    .gap(px(12.))
                    .px(px(12.))
                    .border_b_1()
                    .border_color(rgb(c.border))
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
                            .bg(rgb(c.active))
                            .text_color(rgb(c.ink))
                            .child("Undo"),
                        )
                    }),
            );
        }
        if p.start() {
            pane = pane.child(self.start(p, cx));
        } else {
            pane = pane.child(self.results(p, cx));
        }
        container.child(pane)
    }

    fn field(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let value = p.address.text();
        let hint = match p.scope {
            Scope::History => "Search history",
            Scope::Trees => "Search sessions and renamed pages",
            _ => "Search everything or enter a URL",
        };
        let text = editor(&p.address, hint, cx);
        row()
            .h(px(54.))
            .flex_shrink_0()
            .border_1()
            .border_color(rgb(c.green))
            .rounded(px(15.))
            .bg(rgb(c.tile))
            .pl(px(17.))
            .pr(px(10.))
            .gap(px(12.))
            .text_size(px(15.))
            .cursor_text()
            .child(icon("search", 19., c.muted))
            .child(text)
            .when(value.is_empty(), |s| s.child(c.shortcut("Ctrl K")))
            .when(!value.is_empty(), |s| {
                s.child(
                    button("clear", cx, |s, cx| {
                        if let Mode::Find(p) = &s.mode {
                            s.open(p.scope, false, cx);
                        }
                    })
                    .size(px(24.))
                    .justify_center()
                    .child(icon("close", 16., c.muted)),
                )
            })
            .when(
                !p.scope.directory() && !value.is_empty() && self.requested.0 >= 600,
                |s| {
                    s.child(
                        button("google", cx, Self::google)
                            .h(px(32.))
                            .px(px(12.))
                            .text_size(px(12.5))
                            .bg(rgb(c.active))
                            .text_color(rgb(c.ink))
                            .child("Google  Shift ↵"),
                    )
                },
            )
    }

    fn results(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        div()
            .id("results")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.result_scroll)
            .when(p.items.is_empty(), |s| {
                s.child(c.muted().mt(px(24.)).child(
                    if p.scope == Scope::History && self.forest.history().is_empty() {
                        "Sessions you close will appear here."
                    } else {
                        "No matching results"
                    },
                ))
            })
            .children(p.items.iter().enumerate().map(|(i, (g, item))| {
                let group = match g {
                    Group::Trees if p.scope.directory() => p.scope.title(),
                    Group::Trees => "Sessions",
                    Group::Pending => "Waiting in this session",
                    _ => g.title(),
                };
                let heading =
                    (*g != Group::Elsewhere || i == 0) && (i == 0 || p.items[i - 1].0 != *g);
                let entry = if p.scope == Scope::History {
                    self.history_row(p, item, i, cx).into_any_element()
                } else {
                    self.result(item, i, p.index == i, cx).into_any_element()
                };
                stack()
                    .when(heading, |s| {
                        s.child(
                            div()
                                .mt(px(18.))
                                .mb(px(6.))
                                .pl(px(12.))
                                .text_color(rgb(c.muted))
                                .font_weight(FontWeight::SEMIBOLD)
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
        let entry = row().gap(px(6.));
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
                        .size(px(32.))
                        .flex_shrink_0()
                        .justify_center()
                        .child(icon(
                            if expanded { "chevron" } else { "forward" },
                            18.,
                            c.ink,
                        )),
                    )
                } else {
                    entry.pl(px(38.))
                };
                entry.child(self.result(item, i, selected, cx).flex_1().min_w_0())
            }
            PaletteItem::Page(id) => {
                let id = *id;
                let v = self.forest.visit(id).unwrap();
                let depth = std::iter::successors(Some(v), |v| self.forest.visit(v.parent?))
                    .take(7)
                    .count();
                let narrow = self.requested.0 < 600;
                let indent = if narrow {
                    12. * depth as f32
                } else {
                    38. + 16. * depth as f32
                };
                entry.pl(px(indent)).child(
                    button(format!("history-page-{id}"), cx, move |s, cx| {
                        s.navigate(Act::Select(id), cx)
                    })
                    .flex_1()
                    .min_w_0()
                    .h(px(46.))
                    .gap(px(12.))
                    .px(px(12.))
                    .when(selected, |s| s.bg(rgb(c.active)))
                    .when(!narrow, |s| s.child(monogram(&v.url, 16.)))
                    .child(
                        stack()
                            .flex_1()
                            .child(
                                label(v.label().to_owned())
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(label(v.url.to_string()).text_color(rgb(c.muted))),
                    )
                    .when(selected && !narrow, |s| {
                        s.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.ink))
                                .child("Enter ↵"),
                        )
                    }),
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
                .h(px(32.))
                .px(px(12.))
                .text_color(rgb(c.danger))
                .child(action),
            )
        })
    }

    fn result(
        &self,
        item: &PaletteItem,
        i: usize,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let (mark, title, detail) = match item {
            PaletteItem::Page(id) => {
                let v = self.forest.visit(*id).unwrap();
                let t = self.forest.tree(self.forest.tree_of(*id).unwrap()).unwrap();
                (
                    monogram(&v.url, 16.).into_any_element(),
                    self.organization
                        .label(*id)
                        .unwrap_or_else(|| v.label())
                        .to_owned(),
                    t.title.clone(),
                )
            }
            PaletteItem::Tree(id) => {
                let t = self.forest.tree(*id).unwrap();
                (
                    icon("forest", 16., c.muted).into_any_element(),
                    t.title.clone(),
                    format!("{} · {}", t.root_host, count(t.page_count)),
                )
            }
            PaletteItem::Go(url) => (
                monogram(url, 16.).into_any_element(),
                url.to_string(),
                "Go to address".into(),
            ),
            PaletteItem::WebSearch { query, .. } => (
                icon("search", 16., c.muted).into_any_element(),
                format!("Search the web for “{query}”"),
                self.search_engine.get().label(),
            ),
            PaletteItem::Bookmark(b) => (
                monogram(&b.url, 16.).into_any_element(),
                b.title.clone(),
                site_key(&b.url).to_owned(),
            ),
            PaletteItem::Imported(p) => (
                monogram(&p.url, 16.).into_any_element(),
                p.title.clone(),
                site_key(&p.url).to_owned(),
            ),
            PaletteItem::Saved { title, excerpt, .. } => (
                icon("file", 16., c.muted).into_any_element(),
                title.clone(),
                excerpt.split_whitespace().collect::<Vec<_>>().join(" "),
            ),
            PaletteItem::Suggestion(_) => unreachable!("suggestions use start cards"),
        };
        button(("result", i), cx, move |s, cx| s.choose(i, false, cx))
            .h(px(40.))
            .gap(px(12.))
            .px(px(12.))
            .when(selected, |s| s.bg(rgb(c.active)))
            .child(mark)
            .child(
                label(title)
                    .max_w(gpui::relative(0.65))
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(label(detail).flex_1().text_color(rgb(c.muted)))
            .when(selected, |s| {
                s.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(c.ink))
                        .child("Enter ↵"),
                )
            })
    }
    fn start(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        let heading = |name: &'static str, title: &'static str| {
            row()
                .gap(px(8.))
                .mt(px(24.))
                .mb(px(12.))
                .child(icon(name, 16., c.ink))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_1()
                        .child(title),
                )
        };
        let help = "A session keeps your pages and their branches together. Click a session to pick up where you left off. Drag a page beside another to read both. Use the row menu to rename or hide it. Ctrl+T starts a new session.";
        let mut start = div()
            .id("start")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb(px(32.))
            .child(
                button("help", cx, |s, cx| {
                    s.help = !s.help;
                    cx.notify();
                })
                .mt(px(12.))
                .h(px(32.))
                .gap(px(8.))
                .text_color(rgb(c.muted))
                .child(icon(
                    if self.help { "chevron" } else { "forward" },
                    13.,
                    c.muted,
                ))
                .child("How sessions work"),
            )
            .when(self.help, |s| {
                s.child(
                    div()
                        .bg(rgb(c.tile))
                        .rounded(px(9.))
                        .p(px(18.))
                        .line_height(px(22.))
                        .child(help),
                )
            });
        if !p.cards.is_empty() {
            start = start.child(
                heading("forest", "Continue").child(
                    button("hide", cx, |s, cx| {
                        s.hide_cards = !s.hide_cards;
                        cx.notify();
                    })
                    .text_color(rgb(c.muted))
                    .child(if self.hide_cards { "Show" } else { "Hide" })
                    .child(icon("chevron", 14., c.muted)),
                ),
            );
            if !self.hide_cards {
                start = start.children(p.cards.iter().map(|card| self.card(card, cx)));
            }
        }
        if !p.items.is_empty() {
            start = start
                .child(heading("forest", "Waiting in this session"))
                .children(
                    p.items
                        .iter()
                        .enumerate()
                        .map(|(i, (_, item))| self.result(item, i, p.index == i, cx)),
                );
        }
        start = start.child(
            heading("bookmark", "Bookmarks").child(
                button("add-bookmark", cx, |s, cx| s.edit(Draft::Bookmark, cx))
                    .h(px(28.))
                    .px(px(9.))
                    .bg(rgb(c.active))
                    .text_color(rgb(c.ink))
                    .child(icon("plus", 14., c.ink))
                    .child("Add"),
            ),
        );
        let scope = p.scope;
        let shortcut_target = scope.shortcut_target();
        if self.bookmarks.is_empty() {
            start = start.child(
                c.muted()
                    .text_size(px(12.5))
                    .child("Ctrl+D bookmarks the page you are on."),
            );
        } else {
            start = start.child(row().flex_wrap().gap(px(10.)).children(
                self.bookmarks.iter().enumerate().map(|(i, b)| {
                    let url = b.url.clone();
                    let home = url.clone();
                    let title = b.title.clone();
                    tile(
                        ("bookmark", i),
                        &b.url,
                        &b.title,
                        site_key(&b.url),
                        cx,
                        move |s, cx| s.choose_in(scope, Act::Go(url.clone(), shortcut_target), cx),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            s.bookmark_menu(&home, &title, e.position, cx)
                        }),
                    )
                }),
            ));
        }
        if !p.suggested.is_empty() {
            start = start
                .child(heading("spark", "Suggested").child(c.muted().child("From your history")))
                .child(row().flex_wrap().gap(px(10.)).children(
                    p.suggested.iter().enumerate().filter_map(|(i, item)| {
                        let why = item.why();
                        match item {
                            Suggestion::Page { url, title, .. } => {
                                let target = url.clone();
                                Some(tile(
                                    ("suggestion", i),
                                    url,
                                    title,
                                    &why,
                                    cx,
                                    move |s, cx| {
                                        s.choose_in(
                                            scope,
                                            Act::Go(target.clone(), shortcut_target),
                                            cx,
                                        )
                                    },
                                ))
                            }
                            Suggestion::Tree { tree, .. } => {
                                let t = self.forest.tree(*tree)?;
                                let v = self.forest.visit(t.last_visit)?;
                                let id = v.id;
                                Some(tile(
                                    ("suggestion", i),
                                    &v.url,
                                    &t.title,
                                    &why,
                                    cx,
                                    move |s, cx| s.choose_in(scope, Act::Select(id), cx),
                                ))
                            }
                            Suggestion::Path { .. } => None,
                        }
                    }),
                ));
        }
        start
    }

    fn card(&self, card: &Continuation, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = colors(cx);
        let id = card.resume.id;
        let tree = card.tree.id;
        let link = |page: &PageBadge, resume: bool, cx: &mut Context<Shell>| {
            let id = page.id;
            button(id.to_string(), cx, move |s, cx| {
                s.navigate(Act::Select(id), cx)
            })
            .h(px(35.))
            .px(px(8.))
            .gap(px(8.))
            .when(resume, |s| {
                s.ml(px(24.)).text_color(rgb(c.ink)).bg(rgb(c.active))
            })
            .child(monogram(&page.url, 16.))
            .child(
                label(page.name.clone())
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM),
            )
            .when(resume, |s| {
                s.child(div().text_size(px(11.)).child("Last open"))
            })
            .child(icon("forward", 13., c.muted))
        };
        let narrow = self.requested.0 < 660;
        row()
            .id(format!("continue-{id}"))
            .bg(rgb(c.tile))
            .mb(px(10.))
            .rounded(px(14.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(c.border))
            .items_stretch()
            .when(narrow, |s| s.flex_col())
            .child(
                stack()
                    .when(!narrow, |s| s.w(gpui::relative(0.37)))
                    .justify_center()
                    .items_start()
                    .gap(px(10.))
                    .p(px(18.))
                    .bg(rgb(c.active))
                    .child(
                        c.muted()
                            .child(match &card.device {
                                Some(name) => format!("On {name} · {}", card.when),
                                None => card.when.clone(),
                            })
                            .truncate(),
                    )
                    .child(
                        label(card.tree.name.clone())
                            .max_w_full()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        button("note", cx, move |s, cx| s.edit(Draft::Note(tree), cx))
                            .w_full()
                            .h(px(26.))
                            .text_color(rgb(c.muted))
                            .child(icon("file", 14., c.ink))
                            .child(label(
                                card.note.clone().unwrap_or_else(|| "Add a note".into()),
                            )),
                    )
                    .child(
                        button("resume", cx, move |s, cx| {
                            if s.forest
                                .tree(tree)
                                .is_some_and(|t| t.place.open_elsewhere().is_some())
                                && let Err(error) = s
                                    .tree
                                    .browser
                                    .place_tree(tree, canopy::browser::Move::Continue)
                                    .and_then(|_| s.refresh())
                            {
                                s.failure(error.to_string());
                                cx.notify();
                                return;
                            }
                            s.navigate(Act::Select(id), cx);
                        })
                        .px(px(13.))
                        .h(px(34.))
                        .bg(rgb(c.ink))
                        .text_color(rgb(c.bg))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if card.device.is_some() {
                            "Continue here"
                        } else {
                            "Resume"
                        })
                        .child(icon("forward", 15., c.bg)),
                    ),
            )
            .child(
                stack()
                    .when(!narrow, |s| s.flex_1())
                    .justify_center()
                    .p(px(13.))
                    .gap(px(6.))
                    .when_some(card.source.as_ref(), |s, p| s.child(link(p, false, cx)))
                    .when_some(card.excerpt.as_ref(), |s, text| {
                        s.child(c.muted().ml(px(32.)).truncate().child(format!("“{text}”")))
                    })
                    .child(link(&card.resume, true, cx))
                    .children(card.related.iter().take(2).map(|p| link(p, false, cx))),
            )
    }
}

fn tile(
    id: (&'static str, usize),
    url: &Url,
    title: &str,
    detail: &str,
    cx: &mut Context<Shell>,
    action: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let c = colors(cx);
    button(id, cx, action)
        .bg(rgb(c.tile))
        .border_1()
        .border_color(rgb(c.border))
        .w(px(265.))
        .max_w_full()
        .gap(px(12.))
        .px(px(15.))
        .h(px(50.))
        .child(monogram(url, 18.))
        .child(
            stack()
                .flex_1()
                .child(label(title.to_owned()).font_weight(FontWeight::MEDIUM))
                .child(c.muted().truncate().child(detail.to_owned())),
        )
}
