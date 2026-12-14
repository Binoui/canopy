use super::*;
use canopy::{
    palette::Group,
    suggest::Suggestion,
    views::{Continuation, PageBadge},
};

impl Shell {
    pub(crate) fn overlay(&self, cx: &mut Context<Self>) -> Div {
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
                            .bg(rgb(TILE))
                            .border_1()
                            .border_color(rgb(GREEN))
                            .text_size(px(15.))
                            .child(input(address, hint)),
                    )
                    .when_some(error.as_ref(), |s, e| {
                        s.child(div().text_color(rgb(0xffaaaa)).child(e.clone()))
                    })
                    .child(
                        row()
                            .gap(px(14.))
                            .child(
                                button("save", cx, Self::save)
                                    .h(px(34.))
                                    .px(px(14.))
                                    .bg(rgb(INK))
                                    .text_color(rgb(BG))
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
        if let Mode::Reader(c) = &self.mode {
            let page = c.visit;
            return container.child(
                stack()
                    .w_full()
                    .max_w(px(720.))
                    .h_full()
                    .gap(px(20.))
                    .child(label(c.title.clone()).text_size(px(23.)))
                    .child(
                        button("source", cx, move |s, cx| s.navigate(Act::Select(page), cx))
                            .text_color(rgb(INK))
                            .child("Open source")
                            .child(icon("forward", 15., INK)),
                    )
                    .child(
                        div()
                            .id("reader")
                            .overflow_y_scroll()
                            .flex_1()
                            .text_size(px(16.))
                            .line_height(px(26.))
                            .pb(px(42.))
                            .child(c.text.clone()),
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
        if let Scope::Search(PaletteScope::From(id)) = p.scope
            && let Some(v) = self.forest.visit(id)
        {
            pane = pane.child(
                row()
                    .h(px(44.))
                    .flex_shrink_0()
                    .gap(px(7.))
                    .text_color(rgb(MUTED))
                    .child("From")
                    .child(monogram(&v.url, 12.))
                    .child(label(v.label().to_owned())),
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
        let value = p.address.text();
        let hint = match p.scope {
            Scope::History => "Search history",
            Scope::Trees => "Search open trees",
            _ => "Search everything or enter a URL",
        };
        let text = input(&p.address, hint);
        row()
            .h(px(54.))
            .flex_shrink_0()
            .border_1()
            .border_color(rgb(GREEN))
            .rounded(px(15.))
            .bg(rgb(TILE))
            .pl(px(17.))
            .pr(px(10.))
            .gap(px(12.))
            .text_size(px(15.))
            .cursor_text()
            .child(icon("search", 19., MUTED))
            .child(text)
            .when(value.is_empty(), |s| s.child(shortcut("Ctrl K")))
            .when(!value.is_empty(), |s| {
                s.child(
                    button("clear", cx, |s, cx| {
                        if let Mode::Find(p) = &s.mode {
                            s.open(p.scope, false, cx);
                        }
                    })
                    .size(px(24.))
                    .justify_center()
                    .child(icon("close", 16., MUTED)),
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
                            .bg(rgb(ACTIVE))
                            .text_color(rgb(INK))
                            .child("Google  Shift ↵"),
                    )
                },
            )
    }

    fn results(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("results")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.result_scroll)
            .when(p.items.is_empty(), |s| {
                s.child(muted().mt(px(24.)).child(
                    if p.scope == Scope::History && self.forest.history().is_empty() {
                        "Trees you close will appear here."
                    } else {
                        "No matching results"
                    },
                ))
            })
            .children(p.items.iter().enumerate().map(|(i, (g, item))| {
                let group = if p.scope.directory() {
                    p.scope.title()
                } else {
                    g.title()
                };
                let heading =
                    (*g != Group::Elsewhere || i == 0) && (i == 0 || p.items[i - 1].0 != *g);
                stack()
                    .when(heading, |s| {
                        s.child(
                            div()
                                .mt(px(18.))
                                .mb(px(6.))
                                .pl(px(12.))
                                .text_color(rgb(MUTED))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(group),
                        )
                    })
                    .child(self.result(item, i, p.index == i, cx))
            }))
    }

    fn result(
        &self,
        item: &PaletteItem,
        i: usize,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (mark, title, detail) = match item {
            PaletteItem::Page(id) => {
                let v = self.forest.visit(*id).unwrap();
                let t = self.forest.tree(self.forest.tree_of(*id).unwrap()).unwrap();
                (
                    monogram(&v.url, 16.).into_any_element(),
                    v.label().to_owned(),
                    t.title.clone(),
                )
            }
            PaletteItem::Tree(id) => {
                let t = self.forest.tree(*id).unwrap();
                (
                    icon("forest", 16., MUTED).into_any_element(),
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
                icon("search", 16., MUTED).into_any_element(),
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
                icon("file", 16., MUTED).into_any_element(),
                title.clone(),
                excerpt.split_whitespace().collect::<Vec<_>>().join(" "),
            ),
            PaletteItem::Suggestion(_) => unreachable!("suggestions use start cards"),
        };
        button(("result", i), cx, move |s, cx| s.choose(i, false, cx))
            .h(px(40.))
            .gap(px(12.))
            .px(px(12.))
            .when(selected, |s| s.bg(rgb(ACTIVE)))
            .child(mark)
            .child(
                label(title)
                    .max_w(gpui::relative(0.65))
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(label(detail).flex_1().text_color(rgb(MUTED)))
            .when(selected, |s| {
                s.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(INK))
                        .child("Enter ↵"),
                )
            })
    }
    fn start(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let heading = |name: &'static str, title: &'static str| {
            row()
                .gap(px(8.))
                .mt(px(24.))
                .mb(px(12.))
                .child(icon(name, 16., INK))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_1()
                        .child(title),
                )
        };
        let help = "Each link grows a branch. Go Back and follow another link to make a fork. Choose Show whole tree to return to either page. Ctrl+K searches from your page. Ctrl+T starts a separate tree.";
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
                .text_color(rgb(MUTED))
                .child(icon(
                    if self.help { "chevron" } else { "forward" },
                    13.,
                    MUTED,
                ))
                .child("How trees work"),
            )
            .when(self.help, |s| {
                s.child(
                    div()
                        .bg(rgb(TILE))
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
                    .text_color(rgb(MUTED))
                    .child(if self.hide_cards { "Show" } else { "Hide" })
                    .child(icon("chevron", 14., MUTED)),
                ),
            );
            if !self.hide_cards {
                start = start.children(p.cards.iter().map(|card| self.card(card, cx)));
            }
        }
        if !p.items.is_empty() {
            start = start
                .child(heading("forest", Group::Pending.title()))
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
                    .bg(rgb(ACTIVE))
                    .text_color(rgb(INK))
                    .child(icon("plus", 14., INK))
                    .child("Add"),
            ),
        );
        let shortcut_target = p.scope.shortcut_target();
        if self.bookmarks.is_empty() {
            start = start.child(
                muted()
                    .text_size(px(12.5))
                    .child("Ctrl+D bookmarks the page you are on."),
            );
        } else {
            start = start.child(row().flex_wrap().gap(px(10.)).children(
                self.bookmarks.iter().enumerate().map(|(i, b)| {
                    let url = b.url.clone();
                    tile(
                        ("bookmark", i),
                        &b.url,
                        &b.title,
                        site_key(&b.url),
                        cx,
                        move |s, cx| s.navigate(Act::Go(url.clone(), shortcut_target), cx),
                    )
                }),
            ));
        }
        if !p.suggested.is_empty() {
            start = start
                .child(heading("spark", "Suggested").child(muted().child("From your history")))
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
                                        s.navigate(Act::Go(target.clone(), shortcut_target), cx)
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
                                    move |s, cx| s.navigate(Act::Select(id), cx),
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
                s.ml(px(24.)).text_color(rgb(INK)).bg(rgb(ACTIVE))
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
            .child(icon("forward", 13., MUTED))
        };
        let narrow = self.requested.0 < 660;
        row()
            .id(format!("continue-{id}"))
            .bg(rgb(TILE))
            .mb(px(10.))
            .rounded(px(14.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(BORDER))
            .items_stretch()
            .when(narrow, |s| s.flex_col())
            .child(
                stack()
                    .when(!narrow, |s| s.w(gpui::relative(0.37)))
                    .justify_center()
                    .items_start()
                    .gap(px(10.))
                    .p(px(18.))
                    .bg(rgb(0x1d231f))
                    .child(
                        muted()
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
                            .text_color(rgb(MUTED))
                            .child(icon("file", 14., INK))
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
                        .bg(rgb(INK))
                        .text_color(rgb(BG))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if card.device.is_some() {
                            "Continue here"
                        } else {
                            "Resume"
                        })
                        .child(icon("forward", 15., BG)),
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
                        s.child(muted().ml(px(32.)).truncate().child(format!("“{text}”")))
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
    button(id, cx, action)
        .bg(rgb(TILE))
        .border_1()
        .border_color(rgb(BORDER))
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
                .child(muted().truncate().child(detail.to_owned())),
        )
}

fn input(address: &Address, hint: &'static str) -> Div {
    let value = address.text();
    let selection = address.selection();
    row()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(
            row().min_w_0().overflow_hidden().justify_end().child(
                div()
                    .flex_shrink_0()
                    .child(value[..selection.start].to_owned()),
            ),
        )
        .child(
            div()
                .flex_shrink_0()
                .bg(rgb(0x325940))
                .when(selection.is_empty(), |s| {
                    s.w(px(1.)).h(px(21.)).bg(rgb(GREEN))
                })
                .child(value[selection.clone()].to_owned()),
        )
        .when(value.is_empty(), |s| {
            s.child(label(hint).text_color(rgb(MUTED)))
        })
        .child(
            div()
                .flex_shrink_0()
                .child(value[selection.end..].to_owned()),
        )
}
