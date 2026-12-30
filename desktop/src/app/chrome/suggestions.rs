use super::*;
use crate::app::forms::Suggestion;
use canopy_desktop::page::FormAction;

enum Rows {
    Form(Vec<Suggestion>),
    Passwords,
}

#[derive(Clone, Copy, PartialEq)]
struct Selection {
    index: usize,
    offer: Option<u64>,
}

pub(in crate::app) struct Menu {
    document: u32,
    origin: String,
    ticket: String,
    rect: [f32; 4],
    rows: Rows,
    selected: Option<Selection>,
    scroll: gpui::ScrollHandle,
}

impl Menu {
    // External helpers can finish looking up accounts after the click.
    fn choices(&self, shell: &Shell) -> Option<(usize, Option<u64>)> {
        match &self.rows {
            Rows::Form(rows) => Some((rows.len(), None)),
            Rows::Passwords => {
                let (offer, names) = shell.logins.accounts.as_ref()?;
                Some((names.len(), Some(*offer)))
            }
        }
    }

    fn step(&mut self, down: bool, n: usize, offer: Option<u64>) {
        let current = self.selected.filter(|s| s.offer == offer).map(|s| s.index);
        let index = match (current, down) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        self.selected = Some(Selection { index, offer });
        self.scroll.scroll_to_item(index);
    }
}

impl Shell {
    pub(in crate::app) fn has_suggestions(&self) -> bool {
        self.suggestions
            .as_ref()
            .is_some_and(|menu| menu.choices(self).is_some())
    }

    fn form_target(&self, document: u32, origin: &str) -> bool {
        self.document == Some(document)
            && self.accepts_suggestions(document)
            && self.widget.is_none()
            && self.login_panel.is_none()
            && self
                .secure_form_page()
                .is_some_and(|url| url.origin().ascii_serialization() == origin)
    }

    pub(in crate::app) fn form_event(&mut self, document: u32, origin: String, action: FormAction) {
        let Some(dir) = &self.dir else { return };
        if self.document != Some(document) {
            return;
        }
        self.suggestions = None;
        if !self.form_target(document, &origin) {
            return;
        }
        let (ticket, rect, rows) = match action {
            FormAction::Password { ticket, rect } if self.provider_enabled() => {
                (ticket, rect, Rows::Passwords)
            }
            FormAction::Query {
                ticket,
                key,
                prefix,
                rect,
                parts,
            } => {
                let rows = self.forms.suggest(&origin, &key, &prefix, &parts);
                if rows.is_empty() {
                    return;
                }
                (ticket, rect, Rows::Form(rows))
            }
            FormAction::Remember { entries } => {
                if self.forms.remember(dir, &origin, entries).is_err() {
                    self.notice("Could not save form history.".into());
                }
                return;
            }
            _ => return,
        };
        if !ticket.is_empty() {
            self.suggestions = Some(Menu {
                document,
                origin,
                ticket,
                rect,
                rows,
                selected: None,
                scroll: gpui::ScrollHandle::new(),
            });
        }
    }

    fn pick_suggestion(&mut self, menu: Menu, selection: Selection, cx: &mut Context<Self>) {
        if !self.form_target(menu.document, &menu.origin) {
            return;
        }
        let Selection { index, offer } = selection;
        if let (Rows::Passwords, Some(offer)) = (&menu.rows, offer) {
            self.fill_login(offer, index, Some(&menu.ticket), cx);
        } else if let Rows::Form(rows) = &menu.rows
            && let Some(row) = rows.get(index)
        {
            let fill = serde_json::json!({
                "document": menu.document,
                "origin": menu.origin,
                "ticket": menu.ticket,
                "values": row.values,
            });
            self.page.send(format!("form-fill {fill}"));
        }
    }

    pub(in crate::app) fn suggestion_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mut menu) = self.suggestions.take() else {
            return false;
        };
        let k = &event.keystroke;
        if !self.form_target(menu.document, &menu.origin) || k.modifiers.modified() {
            return false;
        }
        let Some((count, offer)) = menu.choices(self) else {
            return false;
        };
        match (k.key.as_str(), menu.selected) {
            ("up" | "down", _) => {
                menu.step(k.key == "down", count, offer);
                self.suggestions = Some(menu);
            }
            ("enter", Some(selection)) => self.pick_suggestion(menu, selection, cx),
            ("escape", _) => {}
            _ => return false,
        }
        true
    }

    pub(in crate::app) fn suggestion_menu(
        &self,
        document: u32,
        w: f32,
        h: f32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let menu = self.suggestions.as_ref()?;
        if menu.document != document || !self.form_target(document, &menu.origin) {
            return None;
        }
        let (count, offer) = menu.choices(self)?;
        let [left, top, right, bottom] = menu.rect;
        let width = ((right - left) * w).clamp(280., 440.).min(w);
        let x = (left * w).clamp(0., w - width);
        let height = (count.min(5) as f32 * 46. + 12.).min(h);
        let y = if bottom * h + 4. + height > h && top > 1. - bottom {
            top * h - height - 4.
        } else {
            bottom * h + 4.
        }
        .clamp(0., h - height);
        let c = colors(cx);
        Some(
            c.panel(10.)
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(width))
                .h(px(height))
                .flex()
                .flex_col()
                .p(px(5.))
                .occlude()
                .id("form-suggestions")
                .overflow_y_scroll()
                .track_scroll(&menu.scroll)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .children((0..count).filter_map(|i| {
                    let ticket = menu.ticket.clone();
                    let selection = Selection { index: i, offer };
                    let selected = menu.selected == Some(selection);
                    let (title, detail) = match &menu.rows {
                        Rows::Form(rows) => (rows[i].title.clone(), rows[i].detail.clone()),
                        Rows::Passwords => {
                            let name = &self.logins.accounts.as_ref()?.1[i];
                            let title = if name.is_empty() {
                                "Saved password".into()
                            } else {
                                name.clone()
                            };
                            (title, menu.origin.clone())
                        }
                    };
                    Some(
                        button(("form-suggestion", i), cx, move |s, cx| {
                            if let Some(menu) = s.suggestions.take_if(|m| m.ticket == ticket) {
                                s.pick_suggestion(menu, selection, cx);
                                cx.notify();
                            }
                        })
                        .w_full()
                        .h(px(46.))
                        .flex_shrink_0()
                        .px(px(10.))
                        .when(selected, |b| b.bg(rgb(c.active)).text_color(rgb(c.ink)))
                        .when(offer.is_some(), |b| b.child(icon("key", 16., c.muted)))
                        .child(
                            stack()
                                .flex_1()
                                .child(label(title).text_size(px(13.)))
                                .child(
                                    label(detail)
                                        .text_size(px(11.))
                                        .text_color(rgb(if selected { c.ink } else { c.muted })),
                                ),
                        ),
                    )
                })),
        )
    }
}
