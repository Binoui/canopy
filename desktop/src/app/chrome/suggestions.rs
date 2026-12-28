use super::*;
use crate::app::forms::Suggestion;
use canopy_desktop::page::FormAction;

pub(in crate::app) struct Menu {
    document: u32,
    origin: String,
    ticket: String,
    rect: [f32; 4],
    rows: Vec<Suggestion>,
    selected: Option<usize>,
    scroll: gpui::ScrollHandle,
}

impl Menu {
    fn step(&mut self, down: bool) {
        let n = self.rows.len();
        let index = match (self.selected, down) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        self.selected = Some(index);
        self.scroll.scroll_to_item(index);
    }
}

impl Shell {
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
        match action {
            FormAction::Query {
                ticket,
                key,
                prefix,
                rect,
                parts,
            } if !ticket.is_empty() => {
                let rows = self.forms.suggest(&origin, &key, &prefix, &parts);
                if !rows.is_empty() {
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
            FormAction::Remember { entries } => {
                if self.forms.remember(dir, &origin, entries).is_err() {
                    self.notice("Could not save form history.".into());
                }
            }
            _ => {}
        }
    }

    fn pick_suggestion(&mut self, menu: Menu, index: usize) {
        if self.form_target(menu.document, &menu.origin)
            && let Some(row) = menu.rows.get(index)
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

    pub(in crate::app) fn suggestion_key(&mut self, event: &KeyDownEvent) -> bool {
        let Some(mut menu) = self.suggestions.take() else {
            return false;
        };
        let k = &event.keystroke;
        if !self.form_target(menu.document, &menu.origin) || k.modifiers.modified() {
            return false;
        }
        match (k.key.as_str(), menu.selected) {
            ("up" | "down", _) => {
                menu.step(k.key == "down");
                self.suggestions = Some(menu);
            }
            ("enter", Some(index)) => self.pick_suggestion(menu, index),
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
        let [left, top, right, bottom] = menu.rect;
        let width = ((right - left) * w).clamp(280., 440.).min(w);
        let x = (left * w).clamp(0., w - width);
        let height = (menu.rows.len().min(5) as f32 * 46. + 12.).min(h);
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
                .children(menu.rows.iter().enumerate().map(|(i, item)| {
                    let ticket = menu.ticket.clone();
                    let selected = menu.selected == Some(i);
                    button(("form-suggestion", i), cx, move |s, cx| {
                        if let Some(menu) = s.suggestions.take_if(|m| m.ticket == ticket) {
                            s.pick_suggestion(menu, i);
                            cx.notify();
                        }
                    })
                    .w_full()
                    .h(px(46.))
                    .flex_shrink_0()
                    .px(px(10.))
                    .when(selected, |b| b.bg(rgb(c.active)).text_color(rgb(c.ink)))
                    .child(
                        stack()
                            .flex_1()
                            .child(label(item.title.clone()).text_size(px(13.)))
                            .child(
                                label(item.detail.clone())
                                    .text_size(px(11.))
                                    .text_color(rgb(if selected { c.ink } else { c.muted })),
                            ),
                    )
                })),
        )
    }
}
