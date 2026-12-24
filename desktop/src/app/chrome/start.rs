use super::*;
use canopy::palette::Group;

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
        if p.quick() {
            return self.quick_open(p, cx);
        }
        self.palette_view(p, self.requested.0, cx)
    }

    pub(in crate::app) fn palette_view(
        &self,
        p: &Palette,
        width: u32,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = colors(cx);
        let padding = if !p.scope.directory() && width < 620 {
            16
        } else {
            32
        };
        let container = stack()
            .items_center()
            .size_full()
            .px(px(padding as f32))
            .pt(px(if p.scope.directory() { 44. } else { 28. }));
        let mut pane = stack()
            .w_full()
            .max_w(px(if p.scope.directory() { 820. } else { 1056. }))
            .h_full()
            .child(self.field(p, width, cx));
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
                    .child(self.visit_icon(v, 12., cx))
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
            pane = pane.child(self.native_actions(p.scope, width, cx));
        }
        if let Some(layout) = &p.launcher {
            pane = pane.child(self.launcher_view(
                p,
                layout,
                width.saturating_sub(2 * padding).min(1056),
                cx,
            ));
        } else {
            pane = pane.child(self.results(p, cx));
        }
        container.child(pane)
    }

    fn quick_open(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let document = match p.scope {
            Scope::Reference(_) => self.reference_doc(),
            _ => self.document,
        };
        let mut panel = stack()
            .id("quick-open")
            .w_full()
            .max_w(px(560.))
            .max_h_full()
            .rounded(px(16.))
            .bg(rgb(c.tile))
            .shadow_lg()
            .p(px(10.))
            .occlude()
            .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(self.field(p, self.requested.0, cx));
        if p.start() {
            let all = p.bookmark_scroll().is_some();
            panel = panel.child(
                row()
                    .h(px(36.))
                    .flex_shrink_0()
                    .px_2()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(
                        div()
                            .flex_1()
                            .child(if all { "All bookmarks" } else { "Shortcuts" }),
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
                            .px_2()
                            .text_color(rgb(c.ink))
                            .child(if all { "Shortcuts" } else { "All bookmarks" })
                            .child(icon(
                                if all { "back" } else { "forward" },
                                13.,
                                c.ink,
                            )),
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
                            .map(|i| s.result(&p.items[i].1, i, p.index == i, cx).w_full())
                            .collect()
                    }),
                )
                .track_scroll(scroll)
                .w_full()
                .h(px(p.items.len().min(8) as f32 * 40.)),
            );
        } else {
            let headings = if p.start() {
                0
            } else {
                p.items.chunk_by(|a, b| a.0 == b.0).count()
            };
            let height = (p.items.len().max(1) as f32 * 40. + headings as f32 * 44.).min(356.);
            panel = panel.child(stack().h(px(height)).child(self.results(p, cx)));
        }
        div()
            .relative()
            .size_full()
            .when_some(document.and_then(|doc| self.frame_for(doc)), |d, frame| {
                d.child(page_image(frame, ObjectFit::Contain))
            })
            .child(
                stack()
                    .id("quick-backdrop")
                    .absolute()
                    .inset_0()
                    .items_center()
                    .bg(rgb(c.bg).alpha(0.84))
                    .px(px(12.))
                    .pt(gpui::relative(0.10))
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
        row()
            .h(px(if p.scope.directory() { 54. } else { 46. }))
            .flex_shrink_0()
            .border_1()
            .border_color(rgb(if focused { c.green } else { c.border }))
            .rounded(px(11.))
            .bg(rgb(if p.quick() { c.bg } else { c.tile }))
            .pl(px(17.))
            .pr(px(10.))
            .gap(px(12.))
            .text_size(px(15.))
            .cursor_text()
            .child(icon("search", 19., c.green))
            .child(text)
            .when(p.quick() && value.is_empty(), |s| {
                s.child(c.shortcut("Esc"))
            })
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
                    .size(px(24.))
                    .justify_center()
                    .child(icon("close", 16., c.muted)),
                )
            })
            .when(
                !p.scope.directory() && !value.is_empty() && width >= 600,
                |s| {
                    s.child(
                        button("google", cx, Self::google)
                            .h(px(32.))
                            .px(px(12.))
                            .text_size(px(12.5))
                            .bg(rgb(c.active))
                            .text_color(rgb(c.ink))
                            .child("Google")
                            .child(c.shortcut("Shift Enter")),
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
                s.child(
                    c.muted()
                        .mt(px(10.))
                        .pl_3()
                        .child(if p.quick() && p.start() {
                            "Type a title or address to search."
                        } else if p.scope == Scope::History && self.forest.history().is_empty() {
                            "Closed trees appear here."
                        } else {
                            "No matching results"
                        }),
                )
            })
            .children(p.items.iter().enumerate().map(|(i, (g, item))| {
                let group = match g {
                    Group::Trees if p.scope.directory() => p.scope.title(),
                    Group::Trees => "Trees",
                    Group::Pending => "Waiting in this tree",
                    Group::Elsewhere if !p.scope.directory() => Group::Web.title(),
                    _ => g.title(),
                };
                let heading = !p.start() && (i == 0 || p.items[i - 1].0 != *g);
                let entry = if p.scope == Scope::History {
                    self.history_row(p, item, i, cx).into_any_element()
                } else if p.scope == Scope::Trees
                    && let PaletteItem::Tree(id) = item
                {
                    let id = *id;
                    let tree = self.forest.tree(id).unwrap();
                    row()
                        .gap_1()
                        .child(self.result(item, i, p.index == i, cx).flex_1().min_w_0())
                        .child(
                            button(("note", i), cx, move |s, cx| s.edit(Draft::Note(id), cx))
                                .text_color(rgb(c.muted))
                                .px_2()
                                .h(px(30.))
                                .max_w(gpui::relative(0.34))
                                .child(icon("file", 14., c.ink))
                                .child(label(
                                    tree.note.clone().unwrap_or_else(|| "Add a note".into()),
                                )),
                        )
                        .into_any_element()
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
                    .when(!narrow, |s| s.child(self.visit_icon(v, 16., cx)))
                    .child(
                        stack()
                            .flex_1()
                            .child(
                                label(v.label().to_owned())
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(
                                label(match tab_kind(&v.url) {
                                    TabKind::Web => v.url.to_string(),
                                    TabKind::Note => "Note".into(),
                                    TabKind::Image => "Image".into(),
                                })
                                .text_color(rgb(c.muted)),
                            ),
                    )
                    .when(selected && !narrow, |s| s.child(c.shortcut("Enter"))),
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
        let result = button(("result", i), cx, move |s, cx| s.choose(i, false, cx))
            .h(px(40.))
            .gap(px(12.))
            .px(px(12.))
            .when(selected, |s| s.bg(rgb(c.active)))
            .child(mark)
            .child(
                label(title)
                    .flex_1()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .when(selected, |s| s.text_color(rgb(c.ink))),
            )
            .child(
                label(detail)
                    .max_w(gpui::relative(0.35))
                    .text_size(px(12.))
                    .text_color(rgb(c.muted)),
            )
            .child(c.shortcut("Enter").when(!selected, |s| s.invisible()));
        if let PaletteItem::Bookmark(b) = item {
            return self.bookmark_actions(result, b, cx);
        }
        result
    }
}
