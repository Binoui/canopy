use super::*;
use canopy::{address::WebOrigin, browser::PageScale};

#[derive(Default)]
pub(crate) struct Tools {
    find: Option<Find>,
    scale: PageScale,
    wheel: f32,
    notice: Option<Notice>,
}

struct SidebarUndo {
    previous: Organization,
    branch: Option<tree::BranchUndo>,
    pins: Option<Vec<Pin>>,
}

enum Notice {
    Message(String),
    Passkey(&'static str),
    Organized(std::time::Instant, &'static str, Box<SidebarUndo>),
    Reference,
    PanesFull,
}

struct Find {
    query: Address,
    focused: bool,
    matches: Option<(u32, u32)>,
}

impl Shell {
    pub(crate) fn notice(&mut self, message: String) {
        self.tools.notice = Some(Notice::Message(message));
    }

    pub(in crate::app) fn passkey_notice(&mut self, message: &'static str) {
        self.close_find();
        self.tools.notice = Some(Notice::Passkey(message));
    }

    pub(in crate::app) fn clear_organization_notice(&mut self) {
        if matches!(self.tools.notice, Some(Notice::Organized(..))) {
            self.tools.notice = None;
        }
    }

    pub(in crate::app) fn organization_notice(
        &mut self,
        message: Option<&'static str>,
        previous: Organization,
        branch: Option<tree::BranchUndo>,
        pins: Option<Vec<Pin>>,
        cx: &mut Context<Self>,
    ) {
        let Some(message) = message else {
            self.clear_organization_notice();
            return;
        };
        let now = std::time::Instant::now();
        let undo = SidebarUndo {
            previous,
            branch,
            pins,
        };
        self.tools.notice = Some(Notice::Organized(now, message, Box::new(undo)));
        cx.spawn(async move |this, cx| {
            async_io::Timer::after(std::time::Duration::from_secs(6)).await;
            let _ = this.update(cx, |s, cx| {
                if matches!(s.tools.notice,Some(Notice::Organized(start,..)) if start == now) {
                    s.tools.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn undo_sidebar(&mut self, mut undo: SidebarUndo, cx: &mut Context<Self>) -> Result<()> {
        if let Some(branch) = undo.branch {
            ensure!(
                self.tree.undo_branch(branch, &mut self.panes)?,
                "The branch changed. Can’t undo the move."
            );
            self.apply_refresh(cx)?;
            undo.previous.reconcile(&self.forest);
            self.restore_panes_after_load(cx);
        }
        self.save_sidebar_edit(undo.previous, None, undo.pins, cx);
        Ok(())
    }

    pub(crate) fn reference_conflict(&mut self) {
        self.close_find();
        self.tools.notice = Some(Notice::Reference);
    }

    pub(crate) fn panes_full(&mut self, cx: &mut Context<Self>) {
        if self.tools.notice.is_some() {
            return;
        }
        self.tools.notice = Some(Notice::PanesFull);
        cx.spawn(async move |this, cx| {
            async_io::Timer::after(std::time::Duration::from_secs(2)).await;
            let _ = this.update(cx, |shell, cx| {
                if matches!(shell.tools.notice, Some(Notice::PanesFull)) {
                    shell.tools.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn clear_reference_notice(&mut self) {
        if matches!(
            self.tools.notice,
            Some(Notice::Reference | Notice::PanesFull)
        ) {
            self.tools.notice = None;
        }
    }

    pub(crate) fn end_reading(&mut self) {
        self.clear_reference_notice();
        if matches!(self.tools.notice, Some(Notice::Passkey(_))) {
            self.tools.notice = None;
        }
        self.menu = None;
        self.close_find();
        self.tools.wheel = 0.;
        self.tools.scale = PageScale::default();
    }

    pub(crate) fn apply_scale(&mut self, document: u32) {
        let scale = self
            .tree
            .location()
            .and_then(WebOrigin::of)
            .and_then(|origin| self.tree.browser.page_scale(&origin).ok())
            .unwrap_or_default();
        self.tools.scale = scale;
        self.page
            .send(format!("zoom {document} {}", scale.percent()));
    }

    pub(super) fn zoom(&mut self, step: i32, cx: &mut Context<Self>) {
        let (Some(document), Some(origin)) =
            (self.document, self.tree.location().and_then(WebOrigin::of))
        else {
            return;
        };
        let mut scale = self.tools.scale;
        if step == 0 {
            scale = PageScale::default();
        }
        for _ in 0..step.unsigned_abs().min(20) {
            scale = if step > 0 {
                scale.larger()
            } else {
                scale.smaller()
            };
        }
        match self.tree.browser.set_page_scale(&origin, scale) {
            Ok(()) => self.apply_scale(document),
            Err(e) => self.notice(e.to_string()),
        }
        cx.notify();
    }

    pub(crate) fn zoom_wheel(&mut self, delta: gpui::ScrollDelta, cx: &mut Context<Self>) {
        self.tools.wheel += match delta {
            gpui::ScrollDelta::Lines(lines) => lines.y.clamp(-1., 1.),
            gpui::ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 40.,
        };
        let steps = self.tools.wheel.trunc() as i32;
        if steps != 0 {
            self.tools.wheel -= steps as f32;
            self.zoom(steps, cx);
        }
    }

    pub(super) fn scale_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        (self.tools.scale != PageScale::default()).then(|| {
            button("reset-size", cx, |s, cx| s.zoom(0, cx))
                .h(px(26.))
                .px_2()
                .text_color(rgb(colors(cx).ink))
                .child(format!("{}%", self.tools.scale.percent()))
        })
    }

    pub(super) fn open_find(&mut self, cx: &mut Context<Self>) {
        self.exit_fullscreen(true, cx);
        self.mode = Mode::Read;
        self.login_panel = None;
        let f = self.tools.find.get_or_insert_with(|| Find {
            query: Address::selected(String::new()),
            focused: true,
            matches: None,
        });
        f.query.key("select-all", false);
        f.focused = true;
        cx.notify();
    }

    fn close_find(&mut self) {
        if self.tools.find.take().is_some()
            && let Some(document) = self.document
        {
            self.page.send(format!("find {document} 0"));
        }
    }

    pub(crate) fn find_focused(&self) -> bool {
        self.tools.find.as_ref().is_some_and(|f| f.focused)
    }

    pub(crate) fn focus_page(&mut self) {
        if let Some(f) = &mut self.tools.find {
            f.focused = false;
        }
        self.tools.notice = None;
    }

    pub(crate) fn found(&mut self, active: u32, count: u32) {
        if let Some(f) = &mut self.tools.find
            && !f.query.text().is_empty()
        {
            f.matches = Some((active, count));
        }
    }

    fn find(&mut self, direction: i32) {
        if let (Some(f), Some(document)) = (&mut self.tools.find, self.document) {
            if direction == 0 {
                f.matches = None;
            }
            self.page
                .send(format!("find {document} {direction} {}", f.query.text()));
        }
    }

    pub(crate) fn reading_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = &event.keystroke;
        let ctrl = k.modifiers.control || k.modifiers.platform;
        let shift = k.modifiers.shift;
        let key = k.key.as_str();
        if k.modifiers.alt {
            return false;
        }
        match (ctrl, key) {
            (true, "m") => self.toggle_mute(shift, cx),
            (true, "f") => self.open_find(cx),
            (true, "+" | "=" | "plus" | "equal" | "add" | "kp_add") => self.zoom(1, cx),
            (true, "-" | "minus" | "subtract" | "kp_subtract") => self.zoom(-1, cx),
            (true, "0" | "à" | "kp_0") => self.zoom(0, cx),
            (false, "escape") if self.tools.find.is_some() => self.close_find(),
            (false, "f3") | (true, "g") if self.tools.find.is_some() => {
                self.find(if shift { -1 } else { 1 })
            }
            _ => {
                let Some(f) = &mut self.tools.find else {
                    return false;
                };
                if !f.focused {
                    return false;
                }
                match key {
                    "enter" => self.find(if shift { -1 } else { 1 }),
                    "f6" => self.focus_page(),
                    _ if ctrl && !matches!(key, "a" | "c" | "v" | "x") => return false,
                    _ => {
                        let before = f.query.text().to_owned();
                        edit(&mut f.query, None, event, cx);
                        if f.query.text() != before {
                            self.find(0);
                        }
                    }
                }
            }
        }
        true
    }

    /// Whether the find bar or a message has the corner under the toolbar.
    pub(super) fn panel_at_top(&self) -> bool {
        self.tools.find.is_some()
            || (matches!(self.tools.notice, Some(Notice::Message(_))) && !self.map_in(false))
    }

    pub(crate) fn reading_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.mode.overlay()
            && !(matches!(self.mode, Mode::Find(_))
                && self.tools.find.is_none()
                && matches!(self.tools.notice, Some(Notice::Message(_))))
        {
            return None;
        }
        let c = colors(cx);
        let panel = c
            .panel(12.)
            .flex()
            .items_center()
            .absolute()
            .gap(px(4.))
            .min_h(px(44.))
            .pl(px(14.))
            .pr(px(8.))
            .py(px(6.))
            .text_size(px(13.))
            .occlude();
        let Some(f) = &self.tools.find else {
            let (right, bottom) = if self.map_in(false) {
                // Above the map's own buttons and in line with them.
                (GUTTER + 14., GUTTER + map::DOCK + 2.)
            } else {
                (CORNER, CORNER)
            };
            let panel = panel.right(px(right));
            let close = tool("close-notice", "close", "Dismiss", cx, |s, cx| {
                s.tools.notice = None;
                cx.notify();
            });
            return match self.tools.notice.as_ref()? {
                Notice::Organized(_, message, _) => Some(
                    panel
                        .bottom(px(bottom))
                        .child(*message)
                        .child(
                            button("undo-sidebar", cx, |s, cx| {
                                if let Some(Notice::Organized(_, _, undo)) = s.tools.notice.take()
                                    && let Err(error) = s.undo_sidebar(*undo, cx)
                                {
                                    s.notice(error.to_string());
                                    cx.notify();
                                }
                            })
                            .ml(px(6.))
                            .px(px(10.))
                            .h(px(28.))
                            .text_color(rgb(c.ink))
                            .font_weight(FontWeight(550.))
                            .child("Undo"),
                        )
                        .child(close),
                ),
                Notice::Passkey(message) => Some(
                    panel
                        .bottom(px(bottom))
                        .max_w(gpui::relative(0.9))
                        .child(div().min_w_0().child(*message))
                        .child(close),
                ),
                Notice::PanesFull => Some(
                    panel
                        .bottom(px(bottom))
                        .pr(px(14.))
                        .child("All three panes are open."),
                ),
                Notice::Message(message) => Some(
                    panel
                        .map(|s| {
                            if self.mode.overlay() || self.map_in(false) {
                                s.bottom(px(bottom))
                            } else {
                                s.top(px(BAR + 6.)).right(px(HANG))
                            }
                        })
                        .max_w(px(450.))
                        .child(label(message.clone()))
                        .child(close),
                ),
                Notice::Reference => {
                    let (page, tree) = self.reference_details()?;
                    Some(
                        panel
                            .bottom(px(bottom))
                            .w(px(380.))
                            .py(px(12.))
                            .items_start()
                            .child(
                                stack()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        label(format!("Reference open in {tree}"))
                                            .font_weight(FontWeight(550.)),
                                    )
                                    .child(label(page).text_color(rgb(c.muted)))
                                    .child(
                                        row()
                                            .gap(px(8.))
                                            .mt(px(6.))
                                            .child(labeled(
                                                "show-reference",
                                                "Show reference",
                                                true,
                                                false,
                                                cx,
                                                Self::show_reference,
                                            ))
                                            .child(labeled(
                                                "dismiss-reference",
                                                "Dismiss reference",
                                                false,
                                                false,
                                                cx,
                                                Self::close_float,
                                            )),
                                    ),
                            )
                            .child(close),
                    )
                }
            };
        };
        let count = match f.matches {
            None => String::new(),
            Some((_, 0)) => "No matches".into(),
            Some((active, total)) => format!("{active} of {total}"),
        };
        Some(
            panel
                .top(px(BAR + 6.))
                .right(px(HANG))
                .w(px(340.))
                .max_w_full()
                .pl(px(4.))
                .when(f.focused, |s| s.border_color(rgb(c.green)))
                .child(
                    clickable("query", cx, Self::open_find)
                        .flex_1()
                        .min_w_0()
                        .h(px(32.))
                        .px(px(9.))
                        .gap(px(9.))
                        .cursor_text()
                        .child(icon("search", 15., c.muted))
                        .child(editor(&f.query, "Find in page", cx))
                        .child(c.muted().flex_shrink_0().child(count)),
                )
                .child(tool(
                    "previous-match",
                    "back",
                    "Previous match",
                    cx,
                    |s, _| s.find(-1),
                ))
                .child(tool(
                    "next-match",
                    "forward",
                    "Next match    Enter",
                    cx,
                    |s, _| s.find(1),
                ))
                .child(tool("close-find", "close", "Close    Esc", cx, |s, cx| {
                    s.close_find();
                    cx.notify();
                })),
        )
    }
}
