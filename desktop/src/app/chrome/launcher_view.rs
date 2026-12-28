use super::*;
use canopy::{browser::BookmarkDraft, suggest::SuggestionKey};
use launcher::{Layout, Recommendation, SLOTS};

const TILE: f32 = 88.;
const LINE: f32 = 36.;

#[derive(Clone)]
pub(super) struct BookmarkDrag(pub(super) Url, String);

impl Render for BookmarkDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = colors(cx);
        row()
            .gap(px(8.))
            .h(px(32.))
            .px(px(10.))
            .rounded(px(8.))
            .shadow(c.near())
            .bg(rgb(c.active))
            .text_color(rgb(c.ink))
            .child(c.monogram(&self.0, 16.))
            .child(label(self.1.clone()).max_w(px(220.)))
    }
}

impl Shell {
    pub(super) fn bookmark_actions(
        &self,
        entry: Stateful<Div>,
        b: &Bookmark,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let home = b.url.clone();
        let title = b.label().to_owned();
        let drag = BookmarkDrag(home.clone(), title.clone());
        let shell = cx.entity();
        entry
            .on_drag(drag, move |drag, _, _, cx| {
                let ghost = cx.new(|_| drag.clone());
                shell.update(cx, |_, cx| {
                    cx.observe_release(&ghost, |_, _, cx| cx.notify()).detach();
                    cx.notify();
                });
                ghost
            })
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
        let Some(dir) = &self.dir else { return };
        if let Err(e) = self.shortcuts.place(dir, url, slot) {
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
                s.choose_in(scope, Act::Go(target.clone(), scope.target()), cx);
            }
        })
        .relative()
        .group("bookmark-entry")
        .min_w_0()
        .flex_1()
        .text_color(c.soft())
        .when(selected, |d| d.bg(rgb(c.active)).text_color(rgb(c.ink)));
        let entry = if let Some(slot) = slot {
            entry
                .flex_col()
                .justify_center()
                .gap(px(9.))
                .h(px(TILE))
                .px(px(6.))
                .rounded(px(10.))
                .when(editing, |d| {
                    d.border_1()
                        .border_color(rgb(if selected { c.green } else { c.border }))
                })
                .drag_over::<BookmarkDrag>(|d, _, _, cx| d.bg(rgb(colors(cx).active)))
                .on_drop(cx.listener(move |s, drag: &BookmarkDrag, _, cx| {
                    s.set_shortcut(&drag.0, Some(slot), cx)
                }))
                .child(self.site_icon(&b.url, 40., cx))
                .child(label(b.label().to_owned()).max_w_full().text_size(px(12.)))
        } else {
            entry
                .h(px(LINE))
                .gap(px(10.))
                .pl(px(8.))
                .pr(px(30.))
                .child(self.site_icon(&b.url, 16., cx))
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
        .right(px(4.))
        .top(px(4.))
        .size(px(24.))
        .rounded(px(6.))
        .justify_center()
        .when(!editing, |b| {
            b.opacity(0.)
                .group_hover("bookmark-entry", |s| s.opacity(1.))
        })
        .child(icon("pinned", 13., if editing { c.ink } else { c.faint }))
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
    ) -> Stateful<Div> {
        let c = colors(cx);
        let scope = p.scope;
        let url = page.url.clone();
        let save = page.clone();
        let decline = SuggestionKey::Page(url.clone());
        let tool = |id, symbol: &'static str, tip: &'static str| {
            row()
                .id((id, i))
                .size(px(24.))
                .rounded(px(6.))
                .justify_center()
                .cursor_pointer()
                .hover(|b| b.bg(rgb(c.border)))
                .child(icon(symbol, 14., c.muted))
                .tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into())
        };
        let tip = page.url.to_string();
        button(("often", i), cx, move |s, cx| {
            s.choose_in(scope, Act::Go(url.clone(), scope.target()), cx)
        })
        .group("often-entry")
        .relative()
        .h(px(48.))
        .gap(px(10.))
        .px(px(8.))
        .text_color(c.soft())
        .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
        .child(self.site_icon(&page.url, 16., cx))
        .child(
            stack()
                .flex_1()
                .child(label(page.title.clone()).text_size(px(13.)))
                .child(
                    label(page.reason.clone())
                        .text_size(px(12.))
                        .text_color(rgb(c.muted)),
                ),
        )
        .child(
            row()
                .absolute()
                .right(px(4.))
                .gap(px(2.))
                .rounded(px(6.))
                .bg(rgb(c.hover))
                .opacity(0.)
                .group_hover("often-entry", |s| s.opacity(1.))
                .child(
                    tool("keep", "bookmark", "Save bookmark").on_click(cx.listener(
                        move |s, _, _, cx| {
                            cx.stop_propagation();
                            let result = (|| -> Result<()> {
                                let draft = BookmarkDraft::from_input(
                                    save.url.as_str(),
                                    &save.title,
                                    None,
                                )?;
                                s.tree.browser.add_bookmark(draft)?;
                                s.apply_refresh(cx)
                            })();
                            if let Err(e) = result {
                                s.notice(format!("Could not save bookmark. {e}"))
                            }
                            cx.notify();
                        },
                    )),
                )
                .child(
                    tool("decline", "close", "Dismiss suggestion").on_click(cx.listener(
                        move |s, _, _, cx| {
                            cx.stop_propagation();
                            if let Err(e) = s
                                .tree
                                .browser
                                .decline(&decline)
                                .and_then(|_| s.update_results())
                            {
                                s.notice(format!("Could not dismiss page. {e}"))
                            }
                            cx.notify();
                        },
                    )),
                ),
        )
    }

    pub(super) fn launcher_view(
        &self,
        p: &Palette,
        layout: &Layout,
        width: u32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = colors(cx);
        let narrow = width < 570;
        let compact = width < 260;
        let editing = matches!(p.presentation, Presentation::Arrange(_));
        let heading = |text: &'static str| {
            row().h(px(28.)).flex_shrink_0().gap(px(2.)).child(
                label(text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.)),
            )
        };
        let quiet = |entry: Stateful<Div>| {
            entry
                .h(px(28.))
                .px(px(8.))
                .gap(px(6.))
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(rgb(c.muted))
        };
        let mut start = stack()
            .id("launcher")
            .flex_1()
            .pt(px(18.))
            .pb(px(16.))
            .overflow_y_scroll();
        let mut header = heading(if compact && !self.bookmarks.is_empty() {
            ""
        } else {
            "Bookmarks"
        })
        .child(div().flex_1());
        if !self.bookmarks.is_empty() {
            header = header.child(
                quiet(button("arrange", cx, move |s, cx| {
                    s.present(
                        if editing {
                            Presentation::Page
                        } else {
                            Presentation::Arrange(None)
                        },
                        cx,
                    );
                }))
                .when(editing, |b| b.text_color(rgb(c.ink)))
                .child(if editing { "Done" } else { "Arrange" }),
            );
        }
        start = start.child(
            header.child(
                quiet(button("add-bookmark", cx, |s, cx| {
                    s.edit(Draft::Bookmark, cx)
                }))
                .child(icon("plus", 14., c.muted))
                .child("Add"),
            ),
        );
        if self.bookmarks.is_empty() {
            let hint = c.muted().text_center().child(if compact {
                "Ctrl+D adds a bookmark."
            } else {
                "Press Ctrl+D on a page to bookmark it."
            });
            if layout.suggestions.is_empty() {
                return start.child(
                    stack()
                        .items_center()
                        .gap(px(6.))
                        .py(px(40.))
                        .child(canopy(128_f32.min(width as f32), cx).mb(px(14.)))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_center()
                                .child("Your bookmarks will appear here"),
                        )
                        .child(hint),
                );
            }
            start = start.child(row().h(px(28.)).child(hint));
        } else {
            let per_row = if compact {
                2
            } else if narrow {
                3
            } else {
                SLOTS
            };
            for (r, slots) in layout.shortcuts.chunks(per_row).enumerate() {
                if !editing && slots.iter().all(Option::is_none) {
                    continue;
                }
                let mut strip = row().w_full().gap(px(4.)).mt(px(8.)).flex_shrink_0();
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
                            .h(px(TILE))
                            .rounded(px(10.))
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
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .mt(px(8.)),
                );
            }
        }
        let often = !layout.suggestions.is_empty();
        let mut lower = div()
            .flex()
            .min_w_0()
            .mt(px(22.))
            .gap(px(24.))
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
                    let Some(p) = s.launcher_palette() else {
                        return vec![];
                    };
                    let Some(layout) = &p.launcher else {
                        return vec![];
                    };
                    range
                        .map(|n| {
                            let mut line = row().w_full().gap(px(4.)).h(px(LINE));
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
            .mt(px(4.))
            .h(px(rows as f32 * LINE))
            .max_h(px((f32::from(self.main_page_bounds.size.height)
                - if narrow { 430. } else { 306. })
            .max(120.)));
            lower = lower.child(
                stack()
                    .when(!narrow, |d| d.flex_1())
                    .child(
                        heading(if compact { "More" } else { "More bookmarks" })
                            .child(
                                c.muted()
                                    .ml(px(6.))
                                    .child(layout.remaining.len().to_string()),
                            )
                            .child(div().flex_1())
                            .child(
                                quiet(button("order", cx, |s, cx| {
                                    if let Some(dir) = &s.dir
                                        && let Err(e) = s
                                            .shortcuts
                                            .toggle_order(dir)
                                            .and_then(|_| s.update_results())
                                    {
                                        s.notice(format!("Could not save bookmark order. {e}"))
                                    }
                                    cx.notify();
                                }))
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
                        d.w(gpui::relative(0.36))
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
