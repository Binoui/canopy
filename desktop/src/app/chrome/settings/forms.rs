use super::*;
use crate::app::forms::{Forms, Part};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    History,
    Clear,
    Add,
    Edit(usize),
    Delete(usize),
    Input(usize),
    Save,
    Confirm,
    Back,
}
use Action::*;

enum Page {
    List,
    Editor(Option<usize>, Vec<Address>),
    ClearHistory,
    DeleteContact(usize),
}

pub(super) struct Panel {
    page: Page,
    focus: Action,
    scroll: gpui::ScrollHandle,
}

impl Panel {
    pub(super) fn new() -> Self {
        Self {
            page: Page::List,
            focus: History,
            scroll: gpui::ScrollHandle::new(),
        }
    }

    pub(super) fn title(&self) -> &'static str {
        match self.page {
            Page::Editor(None, _) => "Add contact",
            Page::Editor(Some(_), _) => "Edit contact",
            _ => "Forms",
        }
    }

    fn focus(&mut self, action: Action) {
        self.focus = action;
        let row = match action {
            History => 0,
            Clear => 1,
            Add => 2,
            Edit(i) | Delete(i) => 3 + i,
            Input(i) => i,
            Save | Back if matches!(self.page, Page::Editor(..)) => Part::ALL.len(),
            _ => 0,
        };
        self.scroll.scroll_to_item(row);
    }

    pub(super) fn back(&mut self) -> bool {
        let focus = match self.page {
            Page::List => return false,
            Page::Editor(index, _) => index.map_or(Add, Edit),
            Page::ClearHistory => Clear,
            Page::DeleteContact(i) => Delete(i),
        };
        self.page = Page::List;
        self.focus(focus);
        true
    }

    pub(super) fn activate(&mut self, action: Action, forms: &mut Forms, dir: &Path) -> Result<()> {
        match action {
            History => {
                self.focus(History);
                forms.toggle(dir)?;
            }
            Clear => {
                self.page = Page::ClearHistory;
                self.focus(Back);
            }
            Delete(i) => {
                self.page = Page::DeleteContact(i);
                self.focus(Back);
            }
            Add | Edit(_) => {
                let index = if let Edit(i) = action { Some(i) } else { None };
                let contact = index.map(|i| &forms.contacts()[i]);
                let fields = Part::ALL.map(|(part, _, _)| {
                    Address::selected(contact.map_or("", |c| c.value(part)).to_owned())
                });
                self.page = Page::Editor(index, fields.into());
                self.focus(Input(0));
            }
            Input(_) => self.focus(action),
            Save => {
                if let Page::Editor(index, fields) = &self.page {
                    let values = Part::ALL
                        .into_iter()
                        .zip(fields)
                        .map(|((part, _, _), field)| (part, field.text().trim().to_owned()));
                    forms.save_contact(dir, *index, values)?;
                    self.back();
                }
            }
            Confirm => {
                match self.page {
                    Page::ClearHistory => forms.clear(dir)?,
                    Page::DeleteContact(i) => forms.delete_contact(dir, i)?,
                    _ => return Ok(()),
                }
                self.page = Page::List;
                self.focus(History);
            }
            Back => unreachable!(),
        }
        Ok(())
    }

    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        count: usize,
        cx: &mut App,
    ) -> Option<Action> {
        let k = &event.keystroke;
        let key = k.key.as_str();
        match key {
            "escape" => Some(Back),
            "up" | "down" | "tab" => {
                let controls = match self.page {
                    Page::List => {
                        let mut controls = vec![History, Clear, Add];
                        controls.extend((0..count).flat_map(|i| [Edit(i), Delete(i)]));
                        controls
                    }
                    Page::Editor(..) => (0..Part::ALL.len())
                        .map(Input)
                        .chain([Back, Save])
                        .collect(),
                    _ => vec![Back, Confirm],
                };
                let i = controls
                    .iter()
                    .position(|a| *a == self.focus)
                    .unwrap_or_default();
                let backwards = key == "up" || (key == "tab" && k.modifiers.shift);
                let step = if backwards { controls.len() - 1 } else { 1 };
                self.focus(controls[(i + step) % controls.len()]);
                None
            }
            "enter" if event.is_held => None,
            "enter" => Some(if matches!(self.focus, Input(_)) {
                Save
            } else {
                self.focus
            }),
            _ => {
                if let (Page::Editor(_, fields), Input(i)) = (&mut self.page, self.focus) {
                    edit(&mut fields[i], None, event, cx);
                    None
                } else {
                    (key == "space" && !event.is_held).then_some(self.focus)
                }
            }
        }
    }

    fn button(
        &self,
        action: Action,
        title: &'static str,
        cx: &mut Context<Shell>,
    ) -> Stateful<Div> {
        let index = match action {
            Edit(i) | Delete(i) => i,
            _ => 0,
        };
        labeled(
            (title, index),
            title,
            matches!(action, Add | Save),
            self.focus == action,
            cx,
            move |s, cx| s.choose_setting(Choice::Form(action), cx),
        )
        .when(matches!(action, Delete(_) | Confirm), |s| {
            s.text_color(rgb(colors(cx).danger))
        })
    }

    pub(super) fn render(
        &self,
        forms: &Forms,
        error: Option<&str>,
        cx: &mut Context<Shell>,
    ) -> Div {
        let c = colors(cx);
        let mut panel = stack()
            .id("forms-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .items_center()
            .px(px(24.))
            .py(px(12.))
            .text_size(px(13.));
        match &self.page {
            Page::List => {
                let history = match forms.history_len() {
                    0 => "No saved entries".into(),
                    1 => "1 saved entry".into(),
                    n => format!("{n} saved entries"),
                };
                let description = |title: &str, detail: &'static str| {
                    stack()
                        .flex_1()
                        .gap(px(3.))
                        .child(name(title))
                        .child(c.muted().child(detail))
                };
                panel = panel
                    .child(frame()
                        .when(self.focus == History, |s| s.border_color(rgb(c.green)))
                        .child(row().gap(px(16.))
                            .child(description("Remember form history",
                                "Suggest entries on the same site. Turning this off keeps past entries."))
                            .child(toggle(forms.enabled(), Choice::Form(History), cx))))
                    .child(frame().child(row().justify_between()
                        .child(c.muted().child(history))
                        .child(self.button(Clear, "Clear form history…", cx))))
                    .child(frame().child(row().gap(px(16.))
                        .child(description("Saved contacts",
                            "Choose a contact to fill matching fields on any site. Contacts stay on this device."))
                        .child(self.button(Add, "Add contact", cx))));
                for (i, contact) in forms.contacts().iter().enumerate() {
                    let detail = [Part::Email, Part::Tel, Part::AddressLevel2]
                        .map(|part| contact.value(part))
                        .into_iter()
                        .filter(|v| !v.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    let title = contact.title();
                    panel = panel.child(
                        frame().child(
                            row()
                                .gap(px(8.))
                                .child(
                                    stack()
                                        .flex_1()
                                        .gap(px(3.))
                                        .child(name(&title))
                                        .when(!detail.is_empty() && detail != title, |s| {
                                            s.child(label(detail).text_color(rgb(c.muted)))
                                        }),
                                )
                                .child(self.button(Edit(i), "Edit", cx))
                                .child(self.button(Delete(i), "Delete…", cx)),
                        ),
                    );
                }
            }
            Page::Editor(_, fields) => {
                for (i, ((_, _, title), field)) in Part::ALL.into_iter().zip(fields).enumerate() {
                    let focused = self.focus == Input(i);
                    let input = clickable(("contact-input", i), cx, move |s, cx| {
                        s.choose_setting(Choice::Form(Input(i)), cx);
                    })
                    .cursor_text()
                    .flex_1()
                    .min_w_0()
                    .h(px(34.))
                    .px(px(10.))
                    .bg(rgb(c.tile))
                    .border_1()
                    .border_color(rgb(if focused { c.green } else { c.border }))
                    .child(if focused {
                        editor(field, "", cx)
                    } else {
                        label(field.text().to_owned())
                    });
                    panel = panel.child(
                        frame().py(px(4.)).child(
                            row()
                                .gap(px(12.))
                                .child(name(title).w(px(150.)))
                                .child(input),
                        ),
                    );
                }
                panel = panel.child(
                    frame().child(
                        row()
                            .justify_end()
                            .gap(px(8.))
                            .child(self.button(Back, "Cancel", cx))
                            .child(self.button(Save, "Save contact", cx)),
                    ),
                );
            }
            Page::ClearHistory | Page::DeleteContact(_) => {
                let (title, detail, action) = if let Page::DeleteContact(i) = self.page {
                    (
                        "Delete contact?",
                        forms.contacts()[i].title(),
                        "Delete contact",
                    )
                } else {
                    (
                        "Clear form history?",
                        "Remove entries from all sites. Saved contacts and passwords stay.".into(),
                        "Clear history",
                    )
                };
                panel = panel.child(
                    frame().child(name(title)).child(label(detail)).child(
                        row()
                            .gap(px(8.))
                            .child(self.button(Back, "Cancel", cx))
                            .child(self.button(Confirm, action, cx)),
                    ),
                );
            }
        }
        stack()
            .size_full()
            .child(panel)
            .when_some(error, |s, message| {
                s.child(
                    div()
                        .px(px(38.))
                        .py(px(10.))
                        .text_size(px(13.))
                        .text_color(rgb(c.danger))
                        .child(message.to_owned()),
                )
            })
    }
}
