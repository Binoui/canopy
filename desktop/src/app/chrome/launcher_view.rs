use super::*;
use canopy::{browser::BookmarkDraft, suggest::SuggestionKey};
use launcher::{Layout, Recommendation, SLOTS};

#[derive(Clone)]
struct BookmarkDrag(Url, String);

impl Render for BookmarkDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        row()
            .gap_2()
            .px_3()
            .py_2()
            .rounded_md()
            .shadow_lg()
            .bg(rgb(colors(cx).active))
            .text_color(rgb(colors(cx).text))
            .child(monogram(&self.0, 16.))
            .child(label(self.1.clone()).max_w(px(220.)))
    }
}

impl Shell {
    pub(super) fn bookmark_icon(&self, url: &Url, size: f32) -> gpui::AnyElement {
        if let Some(image) = self.bookmark_icons.get(url).or_else(|| {
            self.favorites
                .items()
                .iter()
                .find(|f| f.home.origin() == url.origin() && f.image.is_some())
                .and_then(|f| f.image.clone())
        }) {
            img(image)
                .size(px(size))
                .flex_shrink_0()
                .object_fit(ObjectFit::Contain)
                .into_any_element()
        } else {
            monogram(url, size)
                .rounded(px(size * 0.22))
                .into_any_element()
        }
    }

    pub(super) fn bookmark_actions(
        &self,
        entry: Stateful<Div>,
        b: &Bookmark,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let home = b.url.clone();
        let title = b.label().to_owned();
        entry
            .when(self.menu.is_none(), |entry| {
                let tip = format!("{title}\n{home}");
                entry.tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.bookmark_menu(&home, &title, e.position, cx)
                }),
            )
    }

    fn set_shortcut(&mut self, url: &Url, slot: Option<usize>, cx: &mut Context<Self>) {
        if !self.bookmarks.iter().any(|b| b.url == *url) {
            return;
        }
        if let Err(e) = self.shortcuts.place(&self.dir, url, slot) {
            self.notice(format!("Could not save shortcut. {e}"));
            cx.notify();
            return;
        }
        let editing = matches!(&self.mode, Mode::Find(p) if matches!(p.presentation, Presentation::Arrange(_)));
        self.present(
            if editing {
                Presentation::Arrange(None)
            } else {
                Presentation::Page
            },
            cx,
        );
    }

    fn bookmark_entry(
        &self,
        p: &Palette,
        index: usize,
        slot: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let b = &self.bookmarks[index];
        let c = colors(cx);
        let scope = p.scope;
        let home = b.url.clone();
        let selected = matches!(&p.presentation, Presentation::Arrange(Some(url)) if *url == home);
        let editing = matches!(p.presentation, Presentation::Arrange(_));
        let pinned = self.shortcuts.pinned(&home);
        let drag = BookmarkDrag(home.clone(), b.label().to_owned());
        let target = home.clone();
        let entry = button(("bookmark", index), cx, move |s, cx| {
            if let Mode::Find(p) = &mut s.mode
                && let Presentation::Arrange(source) = &mut p.presentation
            {
                if let (Some(url), Some(slot)) = (source.take(), slot) {
                    s.set_shortcut(&url, Some(slot), cx);
                } else {
                    *source = (!selected).then(|| target.clone());
                    cx.notify();
                }
            } else {
                s.choose_in(scope, Act::Go(target.clone(), scope.shortcut_target()), cx);
            }
        })
        .relative()
        .group("bookmark-entry")
        .min_w_0()
        .flex_1()
        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
        .when(selected, |d| d.bg(rgb(c.active)));
        let entry = if let Some(slot) = slot {
            entry
                .flex_col()
                .justify_center()
                .gap_2()
                .h(px(92.))
                .px_1()
                .when(editing, |d| {
                    d.border_1()
                        .border_color(rgb(if selected { c.green } else { c.border }))
                })
                .drag_over::<BookmarkDrag>(|d, _, _, cx| d.bg(rgb(colors(cx).active)))
                .on_drop(cx.listener(move |s, drag: &BookmarkDrag, _, cx| {
                    s.set_shortcut(&drag.0, Some(slot), cx)
                }))
                .child(
                    row()
                        .justify_center()
                        .size(px(49.))
                        .rounded(px(14.))
                        .bg(rgb(c.tile))
                        .border_1()
                        .border_color(rgb(c.border))
                        .child(self.bookmark_icon(&b.url, 27.)),
                )
                .child(label(b.label().to_owned()).max_w_full().text_size(px(12.5)))
        } else {
            entry
                .h(px(39.))
                .gap(px(10.))
                .pl_1()
                .pr(px(24.))
                .child(self.bookmark_icon(&b.url, 17.))
                .child(label(b.label().to_owned()).text_size(px(13.)))
        };
        let pin = button(("shortcut-pin", index), cx, move |s, cx| {
            if pinned {
                s.set_shortcut(&home, None, cx)
            } else if slot.is_some() {
                s.set_shortcut(&home, slot, cx)
            } else {
                s.present(Presentation::Arrange(Some(home.clone())), cx)
            }
        })
        .absolute()
        .right_0()
        .top(px(if slot.is_some() { 1. } else { 8. }))
        .size(px(23.))
        .justify_center()
        .when(!pinned && !editing, |b| {
            b.opacity(0.)
                .group_hover("bookmark-entry", |s| s.opacity(1.))
        })
        .child(icon("pinned", 14., if pinned { c.ink } else { c.muted }))
        .tooltip(move |_, cx| {
            cx.new(|_| {
                Tip(if pinned {
                    "Unpin shortcut"
                } else {
                    "Pin shortcut"
                }
                .into())
            })
            .into()
        });
        self.bookmark_actions(entry.child(pin), b, cx)
    }

    fn suggestion(
        &self,
        p: &Palette,
        i: usize,
        page: &Recommendation,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = colors(cx);
        let scope = p.scope;
        let url = page.url.clone();
        let save = page.clone();
        let decline = SuggestionKey::Page(url.clone());
        stack()
            .py_2()
            .border_b_1()
            .border_color(rgb(c.border))
            .child(
                button(("often", i), cx, move |s, cx| {
                    s.choose_in(scope, Act::Go(url.clone(), scope.shortcut_target()), cx)
                })
                .h(px(28.))
                .gap_2()
                .px_1()
                .child(self.bookmark_icon(&page.url, 17.))
                .child(label(page.title.clone()).text_size(px(13.)))
                .tooltip({
                    let tip = page.url.to_string();
                    move |_, cx| cx.new(|_| Tip(tip.clone())).into()
                }),
            )
            .child(
                row()
                    .pl_1()
                    .child(
                        label(page.reason.clone())
                            .text_size(px(11.5))
                            .text_color(rgb(c.muted))
                            .flex_1(),
                    )
                    .child(
                        button(("keep", i), cx, move |s, cx| {
                            let result = (|| -> Result<()> {
                                let draft = BookmarkDraft::from_input(
                                    save.url.as_str(),
                                    &save.title,
                                    None,
                                )?;
                                s.tree.browser.add_bookmark(draft)?;
                                s.apply_refresh()
                            })();
                            if let Err(e) = result {
                                s.notice(format!("Could not save bookmark. {e}"))
                            }
                            cx.notify();
                        })
                        .size(px(26.))
                        .justify_center()
                        .child(icon("bookmark", 15., c.muted))
                        .tooltip(|_, cx| cx.new(|_| Tip("Save bookmark".into())).into()),
                    )
                    .child(
                        button(("decline", i), cx, move |s, cx| {
                            if let Err(e) = s
                                .tree
                                .browser
                                .decline(&decline)
                                .and_then(|_| s.update_results())
                            {
                                s.notice(format!("Could not dismiss page. {e}"))
                            }
                            cx.notify();
                        })
                        .size(px(26.))
                        .justify_center()
                        .child(icon("close", 15., c.muted))
                        .tooltip(|_, cx| cx.new(|_| Tip("Dismiss suggestion".into())).into()),
                    ),
            )
    }

    pub(super) fn launcher_view(
        &self,
        p: &Palette,
        layout: &Layout,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let width = (self
            .requested
            .0
            .saturating_sub(if self.requested.0 < 620 { 32 } else { 64 }))
        .min(1056);
        let narrow = width < 570;
        let editing = matches!(p.presentation, Presentation::Arrange(_));
        let heading = |text: &'static str| {
            row().h(px(34.)).flex_shrink_0().gap_2().child(
                label(text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.)),
            )
        };
        let mut start = stack()
            .id("launcher")
            .flex_1()
            .pt(px(14.))
            .pb(px(16.))
            .overflow_y_scroll();
        let mut header = heading(if self.bookmarks.is_empty() {
            "Bookmarks"
        } else {
            "Shortcuts"
        })
        .child(div().flex_1());
        if !self.bookmarks.is_empty() {
            header = header.child(
                button("arrange", cx, move |s, cx| {
                    s.present(
                        if editing {
                            Presentation::Page
                        } else {
                            Presentation::Arrange(None)
                        },
                        cx,
                    );
                })
                .px_2()
                .h(px(28.))
                .text_color(rgb(if editing { c.ink } else { c.muted }))
                .child(if editing { "Done" } else { "Arrange" }),
            );
        }
        start = start.child(
            header.child(
                button("add-bookmark", cx, |s, cx| s.edit(Draft::Bookmark, cx))
                    .px_2()
                    .h(px(28.))
                    .text_color(rgb(c.ink))
                    .child(icon("plus", 14., c.ink))
                    .child("Add"),
            ),
        );
        if self.bookmarks.is_empty() {
            start = start.child(
                c.muted()
                    .mt_2()
                    .child("Press Ctrl+D on a page to bookmark it."),
            );
        } else {
            let per_row = if narrow { 3 } else { SLOTS };
            for (r, slots) in layout.shortcuts.chunks(per_row).enumerate() {
                if !editing && slots.iter().all(Option::is_none) {
                    continue;
                }
                let mut strip = row().w_full().gap_1().flex_shrink_0();
                for (col, index) in slots.iter().enumerate() {
                    let slot = r * per_row + col;
                    strip = if let Some(i) = index {
                        strip.child(self.bookmark_entry(p, *i, Some(slot), cx))
                    } else if let Presentation::Arrange(source) = &p.presentation {
                        let source = source.clone();
                        strip.child(
                            button(("empty-slot", slot), cx, move |s, cx| {
                                if let Some(url) = &source {
                                    s.set_shortcut(url, Some(slot), cx)
                                }
                            })
                            .flex_1()
                            .h(px(92.))
                            .justify_center()
                            .border_1()
                            .border_color(rgb(c.border))
                            .drag_over::<BookmarkDrag>(|d, _, _, cx| d.bg(rgb(colors(cx).active)))
                            .on_drop(cx.listener(move |s, drag: &BookmarkDrag, _, cx| {
                                s.set_shortcut(&drag.0, Some(slot), cx)
                            }))
                            .child(icon("plus", 16., c.muted)),
                        )
                    } else {
                        strip.child(div().flex_1())
                    };
                }
                start = start.child(strip);
            }
            if let Presentation::Arrange(selected) = &p.presentation {
                start = start.child(
                    label(selected.as_ref().map_or_else(
                        || "Drag a bookmark onto a shortcut, or select one to move it.".to_owned(),
                        |url| format!("Choose a position for {}.", site_key(url)),
                    ))
                    .text_color(rgb(c.ink))
                    .mt_1(),
                );
            }
        }
        let often = !layout.suggestions.is_empty();
        let mut lower = div()
            .flex()
            .min_w_0()
            .mt_4()
            .pt_3()
            .gap_4()
            .border_t_1()
            .border_color(rgb(c.border))
            .when(narrow, |d| d.flex_col());
        if !layout.remaining.is_empty() {
            let available = if often && !narrow {
                width * 2 / 3
            } else {
                width
            };
            let cols = (available / 165).clamp(1, 4) as usize;
            let rows = layout.remaining.len().div_ceil(cols);
            let grid = gpui::uniform_list(
                "other-bookmarks",
                rows,
                cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                    let Mode::Find(p) = &s.mode else {
                        return vec![];
                    };
                    let Some(layout) = &p.launcher else {
                        return vec![];
                    };
                    range
                        .map(|n| {
                            let mut line = row().w_full().gap_2().h(px(39.));
                            for col in 0..cols {
                                line = if let Some(index) = layout.remaining.get(n * cols + col) {
                                    line.child(s.bookmark_entry(p, *index, None, cx))
                                } else {
                                    line.child(div().flex_1())
                                };
                            }
                            line
                        })
                        .collect()
                }),
            )
            .w_full()
            .h(px(rows as f32 * 39.))
            .max_h(px((self.requested.1 as f32
                - if narrow { 430. } else { 306. })
            .max(120.)));
            lower = lower.child(
                stack()
                    .when(!narrow, |d| d.flex_1())
                    .child(
                        heading("More bookmarks")
                            .child(c.muted().child(layout.remaining.len().to_string()))
                            .child(div().flex_1())
                            .child(
                                button("order", cx, |s, cx| {
                                    if let Err(e) = s
                                        .shortcuts
                                        .toggle_order(&s.dir)
                                        .and_then(|_| s.update_results())
                                    {
                                        s.notice(format!("Could not save bookmark order. {e}"))
                                    }
                                    cx.notify();
                                })
                                .px_2()
                                .h(px(28.))
                                .text_color(rgb(c.muted))
                                .child(if self.shortcuts.alphabetical() {
                                    "A to Z"
                                } else {
                                    "Newest"
                                })
                                .child(icon("chevron", 14., c.muted)),
                            ),
                    )
                    .child(grid),
            );
        }
        if often {
            lower = lower.child(
                stack()
                    .when(!narrow && !layout.remaining.is_empty(), |d| {
                        d.w(gpui::relative(0.33))
                            .pl_4()
                            .border_l_1()
                            .border_color(rgb(c.border))
                    })
                    .when(narrow || layout.remaining.is_empty(), |d| d.w_full())
                    .child(heading("Often visited"))
                    .children(
                        layout
                            .suggestions
                            .iter()
                            .enumerate()
                            .map(|(i, page)| self.suggestion(p, i, page, cx)),
                    ),
            );
        }
        start.when(often || !layout.remaining.is_empty(), |d| d.child(lower))
    }
}
