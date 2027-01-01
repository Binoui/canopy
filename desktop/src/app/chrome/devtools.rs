use super::*;
use crate::app::devtools::{InspectAt, Inspection, Reply};

#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) struct InspectTarget {
    window: gpui::AnyWindowHandle,
    generation: u64,
    document: u32,
    visit: VisitId,
}

pub(in crate::app) struct Inspector {
    target: InspectTarget,
    connection: Inspection,
    frame: Option<Update>,
    timeout: Option<gpui::Task<()>>,
}

impl Shell {
    pub(super) fn inspect_target(&self) -> Option<InspectTarget> {
        if self.is_private()
            || self.shutting_down
            || !matches!(self.mode, Mode::Read)
            || self.popup.is_some()
            || self.widget.is_some()
            || self.fullscreen_document().is_some()
            || self.auth.is_some()
            || self.focused_dialog().is_some()
            || self.permissions.prompting()
            || self.passkey.is_some()
            || self.shares.pending().is_some()
            || self.login_panel.is_some()
            || self.form_question().is_some()
            || self.find_focused()
        {
            return None;
        }
        let document = self.page_input()?;
        let visit = if self.reference_has_focus() {
            let reference = &self.panes.reference.as_ref()?.page;
            if reference.loading.is_some()
                || reference.view.pending()
                || reference.doc != Some(document)
            {
                return None;
            }
            reference.view.current()?.visit
        } else {
            let visit = self.tree.current()?.visit;
            if self.tree.pending() || visit != self.forest.current()? {
                return None;
            }
            visit
        };
        let page = self.live_pages.iter().find(|p| p.document == document)?;
        (page.committed.visit == visit && page.is_open(&self.forest) && !self.is_native(visit))
            .then_some(InspectTarget {
                window: self.document_window(document),
                generation: self.page.generation,
                document,
                visit,
            })
    }

    pub(in crate::app) fn inspector_input(&self) -> Option<u32> {
        let tools = self.inspector.as_ref()?;
        let painted = tools.frame.as_ref()?.document;
        let focused = self
            .inspect_target()
            .filter(|target| *target == tools.target);
        tools
            .connection
            .input(focused.map(|target| target.document), painted)
    }

    pub(super) fn open_inspector(
        &mut self,
        target: InspectTarget,
        at: InspectAt,
        cx: &mut Context<Self>,
    ) {
        if self.inspector.is_some()
            || self.inspect_target() != Some(target)
            || cx.active_window() != Some(target.window)
        {
            return;
        }
        self.cancel_web_drag();
        self.blur_keyboard();
        self.menu = None;
        let request = self.next_load_id();
        let connection = Inspection::new(request, target.document);
        self.page.send(connection.open(at));
        self.inspector = Some(Inspector {
            target,
            connection,
            frame: None,
            timeout: None,
        });
        cx.notify();
    }

    pub(in crate::app) fn paint_inspector(&mut self, doc: u32, frame: Update) -> Option<Update> {
        let focused = self.inspect_target();
        let Some(tools) = self.inspector.as_mut() else {
            return Some(frame);
        };
        if focused != Some(tools.target) || !tools.connection.accepts(doc, frame.size) {
            return Some(frame);
        }
        tools.timeout = None;
        tools.frame.replace(frame)
    }

    pub(in crate::app) fn close_inspector(&mut self, cx: &mut Context<Self>) {
        let Some(tools) = self.inspector.take() else {
            return;
        };
        self.blur_keyboard();
        let connection = tools.connection;
        if let Some(frame) = tools.frame {
            cx.drop_image(frame.image, None);
        }
        self.page.send(format!(
            "devtools {} {} close",
            connection.request, connection.target
        ));
        cx.notify();
    }

    pub(in crate::app) fn inspector_changed(
        &mut self,
        request: u32,
        target: u32,
        frontend: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(tools) = &mut self.inspector else {
            return;
        };
        if self.live_pages.iter().any(|page| page.document == frontend) {
            return;
        }
        if tools.connection.receive(request, target, frontend) == Reply::Closed {
            if tools.frame.is_none() {
                self.notice("Developer tools are unavailable.".into());
            }
            self.close_inspector(cx);
        }
    }

    pub(in crate::app) fn check_inspector(&mut self, cx: &mut Context<Self>) {
        if let Some(tools) = &self.inspector
            && (self.inspect_target() != Some(tools.target)
                || self.menu.is_some()
                || cx.active_window() != Some(tools.target.window))
        {
            self.close_inspector(cx);
        }
    }

    pub(in crate::app) fn inspector_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &event.keystroke;
        let key = k.key.as_str();
        if self.inspector_keys.contains(key) {
            return true;
        }
        let ctrl = k.modifiers.control || k.modifiers.platform;
        let alt = k.modifiers.alt;
        let toggle = !alt
            && ((!ctrl && !k.modifiers.shift && key == "f12")
                || (ctrl && k.modifiers.shift && key == "i"));
        if toggle {
            self.inspector_keys.insert(key.to_owned());
            if !event.is_held {
                if self.inspector.is_some() {
                    self.close_inspector(cx);
                } else if self.menu.is_none()
                    && let Some(target) = self.inspect_target()
                    && target.window == window.window_handle()
                {
                    self.open_inspector(target, InspectAt::Page, cx);
                }
            }
            return true;
        }
        let Some(tools) = &self.inspector else {
            return false;
        };
        if tools.target.window != window.window_handle() || !window.is_window_active() {
            return true;
        }
        if ctrl
            && ((!alt && matches!(key, "w" | "q" | "tab"))
                || (alt && matches!(key, "left" | "right")))
        {
            self.close_inspector(cx);
            if key == "w" {
                self.inspector_keys.insert(key.to_owned());
                return true;
            }
            return false;
        }
        if tools.frame.is_some() {
            self.page_key(event, window, cx);
        } else {
            self.inspector_keys.insert(key.to_owned());
        }
        true
    }

    pub(in crate::app) fn inspector_view(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let tools = self.inspector.as_ref()?;
        if tools.target.window != window.window_handle() {
            return None;
        }
        let visit = self.forest.visit(tools.target.visit)?;
        let pane = self
            .pane_label(visit.id)
            .map(|name| format!(" · {name}"))
            .unwrap_or_default();
        let page = self
            .live_pages
            .iter()
            .find(|p| p.document == tools.target.document)?;
        let origin = page.committed.page_url.origin().ascii_serialization();
        let c = colors(cx);
        let size = window.viewport_size();
        let top = (f32::from(size.height) * 0.25).round();
        let y = top + BAR;
        let width = f32::from(size.width).max(1.) as u32;
        let height = (f32::from(size.height) - y).max(1.) as u32;
        let tools = self.inspector.as_mut()?;
        if let Some(viewport) = tools.connection.set_screencast_viewport((width, height)) {
            if let Some(frame) = tools.frame.take() {
                cx.drop_image(frame.image, None);
            }
            self.page.send(viewport);
        }
        if tools.frame.is_none() && tools.timeout.is_none() {
            let request = tools.connection.request;
            tools.timeout = Some(cx.spawn(async move |this, cx| {
                async_io::Timer::after(std::time::Duration::from_secs(15)).await;
                let _ = this.update(cx, |shell, cx| {
                    if shell.inspector.as_ref().is_some_and(|tools| {
                        tools.connection.request == request && tools.frame.is_none()
                    }) {
                        shell.close_inspector(cx);
                        shell.notice("Developer tools did not respond.".into());
                    }
                });
            }));
        }
        let frontend = tools.frame.as_ref().and_then(|frame| frame.document);
        let send = move |shell: &mut Shell,
                         action: &str,
                         position: Point<Pixels>,
                         value: i32,
                         flags: u32| {
            if let Some(id) = frontend
                && shell.inspector_input() == Some(id)
            {
                let x = f32::from(position.x).round() as i32;
                let local_y = (f32::from(position.y) - y).round() as i32;
                shell.page.send(format!(
                    "devtools-input {id} {action} {x} {local_y} {value} {flags}"
                ));
            }
        };
        let bar = row()
            .h(px(BAR))
            .w_full()
            .px(px(12.))
            .gap(px(12.))
            .child(label(format!("Developer tools{pane}")).font_weight(FontWeight(550.)))
            .child(
                label(format!("{origin} · {}", visit.label()))
                    .flex_1()
                    .text_color(rgb(c.muted)),
            )
            .child(label("F12").text_color(rgb(c.muted)))
            .child(tool(
                "close-devtools",
                "close",
                "Close developer tools",
                cx,
                Self::close_inspector,
            ));
        let content = div()
            .w_full()
            .h(px(height as f32))
            .bg(rgb(c.bg))
            .children(
                tools
                    .frame
                    .as_ref()
                    .map(|frame| page_image(frame, ObjectFit::Fill, 0.)),
            )
            .when(tools.frame.is_none(), |view| {
                view.flex()
                    .items_center()
                    .justify_center()
                    .child("Waiting for developer tools…")
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, win, cx| {
                    cx.stop_propagation();
                    send(
                        s,
                        "down",
                        e.position,
                        e.click_count as i32,
                        keyboard::flags(win, e.modifiers),
                    );
                }),
            )
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, win, cx| {
                cx.stop_propagation();
                let delta = f32::from(e.delta.pixel_delta(px(40.)).y).round() as i32;
                send(
                    s,
                    "scroll",
                    e.position,
                    delta,
                    keyboard::flags(win, e.modifiers),
                );
            }));
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(c.veil())
                .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, win, _| {
                    send(s, "move", e.position, 0, keyboard::flags(win, e.modifiers));
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseUpEvent, win, _| {
                        send(
                            s,
                            "up",
                            e.position,
                            e.click_count as i32,
                            keyboard::flags(win, e.modifiers),
                        );
                    }),
                )
                .child(
                    stack()
                        .absolute()
                        .top(px(top))
                        .w_full()
                        .bg(rgb(c.chrome))
                        .child(bar)
                        .child(content),
                ),
        )
    }
}
