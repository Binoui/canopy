use super::*;
use canopy_desktop::page::{DialogKind, Leaving};

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Input,
    Cancel,
    Accept,
}

pub(in crate::app) struct Dialog {
    pub(in crate::app) id: u32,
    title: String,
    message: String,
    input: Option<Address>,
    cancel: Option<&'static str>,
    accept: &'static str,
    focus: Focus,
    pub(in crate::app) leaving: bool,
}

impl Dialog {
    pub(in crate::app) fn new(id: u32, origin: &str, message: String, kind: DialogKind) -> Self {
        let title = Url::parse(origin)
            .ok()
            .and_then(|url| url.host_str().map(|host| format!("{host} says")))
            .unwrap_or_else(|| "This page says".into());
        let mut dialog = Self {
            id,
            title,
            message,
            input: None,
            cancel: Some("Cancel"),
            accept: "OK",
            focus: Focus::Accept,
            leaving: matches!(kind, DialogKind::Leave { .. }),
        };
        match kind {
            DialogKind::Alert => dialog.cancel = None,
            DialogKind::Confirm => {}
            DialogKind::Prompt { default } => {
                dialog.focus = Focus::Input;
                dialog.input = Some(Address::selected(default));
            }
            DialogKind::Leave { action } => {
                (dialog.title, dialog.accept) = match action {
                    Leaving::Leave => ("Leave this page?".into(), "Leave"),
                    Leaving::Reload => ("Leave this page?".into(), "Reload"),
                    Leaving::Close => ("Close this page?".into(), "Close"),
                };
                dialog.message = "Changes you made may not be saved.".into();
                dialog.cancel = Some("Stay");
            }
        }
        dialog
    }

    fn tab(&mut self, reverse: bool) {
        use Focus::*;
        self.focus = match (self.focus, reverse) {
            (Input, false) | (Accept, true) if self.cancel.is_some() => Cancel,
            (Cancel, true) | (Accept, false) if self.input.is_some() => Input,
            (Accept, false) if self.cancel.is_some() => Cancel,
            _ => Accept,
        };
    }
}

impl Shell {
    pub(in crate::app) fn focused_dialog(&self) -> Option<u32> {
        if !matches!(self.mode, Mode::Read) || self.find_focused() {
            return None;
        }
        self.popup
            .as_ref()
            .map(|p| p.document)
            .or_else(|| self.reference_input())
            .or_else(|| self.document.filter(|doc| !self.map_covers(*doc)))
            .filter(|doc| self.dialogs.contains_key(doc))
    }

    fn answer_dialog(&mut self, doc: u32, id: u32, accept: bool) {
        let Some(dialog) = self.dialogs.get(&doc).filter(|d| d.id == id) else {
            return;
        };
        let text = dialog.input.as_ref().map_or("", Address::text);
        let action = if accept { "accept" } else { "dismiss" };
        let input = if accept {
            &text[..text.floor_char_boundary(8192)]
        } else {
            ""
        };
        self.page.send(format!(
            "dialog {doc} {id} {action} {}",
            serde_json::json!(input)
        ));
        self.dialogs.remove(&doc);
        if !accept {
            self.keep_open(doc);
        }
    }

    pub(in crate::app) fn dialog_key(&mut self, event: &KeyDownEvent, cx: &mut App) -> bool {
        let Some(doc) = self.focused_dialog() else {
            return false;
        };
        let k = &event.keystroke;
        let key = k.key.as_str();
        let d = self.dialogs.get_mut(&doc).unwrap();
        let id = d.id;
        let editing = d.focus == Focus::Input;
        if k.modifiers.alt
            || ((k.modifiers.control || k.modifiers.platform)
                && !(editing && matches!(key, "a" | "x" | "c" | "v")))
        {
            return false;
        }
        match key {
            "enter" | "escape" if event.is_held => {}
            "escape" => self.answer_dialog(doc, id, false),
            "enter" => {
                let accept = d.focus != Focus::Cancel;
                self.answer_dialog(doc, id, accept);
            }
            "tab" => d.tab(k.modifiers.shift),
            _ if editing => edit(d.input.as_mut().unwrap(), None, event, cx),
            _ => {}
        }
        true
    }

    pub(in crate::app) fn page_dialog(
        &self,
        doc: u32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let d = self.dialogs.get(&doc)?;
        let c = colors(cx);
        let id = d.id;
        let field = d.input.as_ref().map(|input| {
            row()
                .id(("prompt", id))
                .h(px(36.))
                .flex_shrink_0()
                .px(px(10.))
                .rounded(px(8.))
                .bg(rgb(c.tile))
                .border_1()
                .border_color(rgb(if d.focus == Focus::Input {
                    c.green
                } else {
                    c.border
                }))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(dialog) = s.dialogs.get_mut(&doc).filter(|d| d.id == id) {
                        dialog.focus = Focus::Input;
                        cx.notify();
                    }
                }))
                .child(editor(input, "", cx))
        });
        let mut choice = |name: &'static str, accept| {
            let focus = if accept { Focus::Accept } else { Focus::Cancel };
            labeled(
                (name, id),
                name,
                accept,
                d.focus == focus,
                cx,
                move |s, cx| {
                    s.answer_dialog(doc, id, accept);
                    cx.notify();
                },
            )
        };
        let buttons = row()
            .flex_shrink_0()
            .gap(px(8.))
            .justify_end()
            .children(d.cancel.map(|name| choice(name, false)))
            .child(choice(d.accept, true));
        Some(
            row()
                .id(("dialog", id))
                .absolute()
                .inset_0()
                .occlude()
                .justify_center()
                .p(px(12.))
                .rounded(px(CARD - 1.))
                .bg(c.veil())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, _, _, cx| {
                        if s.popup.is_none() {
                            s.focus_document(doc, cx);
                        }
                        cx.stop_propagation();
                    }),
                )
                .child(
                    dialog_card(d.title.clone(), cx)
                        .child(
                            div()
                                .id(("message", id))
                                .min_h_0()
                                .max_h(px(200.))
                                .overflow_y_scroll()
                                .child(d.message.clone()),
                        )
                        .children(field)
                        .child(buttons),
                ),
        )
    }
}
