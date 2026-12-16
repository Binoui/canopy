use super::*;
use theme::{Pair, Recipe, Selection, Themes, parse_hex};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Presets,
    Preview,
    Canvas,
    Accent,
    Auto,
    Reset,
    Copy,
    Paste,
    Cancel,
    Apply,
}

use Control::*;

struct Swatch {
    choice: Selection,
    dark: Pair,
    light: Pair,
}

pub(super) struct Editor {
    swatches: Vec<Swatch>,
    source: Selection,
    recipe: Recipe,
    dark: bool,
    canvas: Address,
    accent: Address,
    focus: Control,
    feedback: Option<String>,
    scroll: gpui::ScrollHandle,
    drag: Option<(Control, u32, Bounds<Pixels>)>,
}

impl Form {
    pub(in crate::app::chrome) fn preview(&self) -> Option<(Recipe, bool)> {
        self.themes
            .as_ref()
            .map(|editor| (editor.recipe, editor.dark))
    }
}

fn hex(color: u32) -> Address {
    Address::selected(format!("#{color:06X}"))
}

impl Editor {
    pub(super) fn new(themes: &Themes, dark: bool) -> Self {
        let source = themes.active();
        let swatches = themes
            .choices()
            .map(|choice| Swatch {
                choice,
                dark: choice.recipe().swatch(true),
                light: choice.recipe().swatch(false),
            })
            .collect();
        let recipe = source.recipe();
        let pair = recipe.pair(dark);
        Self {
            swatches,
            source,
            recipe,
            dark,
            canvas: hex(pair.canvas),
            accent: hex(pair.accent),
            focus: Presets,
            feedback: None,
            scroll: gpui::ScrollHandle::new(),
            drag: None,
        }
    }

    fn choice(&self) -> Selection {
        if self.recipe == self.source.recipe() {
            self.source
        } else {
            Selection::Custom(self.recipe)
        }
    }

    fn refresh(&mut self) {
        let pair = self.recipe.pair(self.dark);
        self.canvas = hex(pair.canvas);
        self.accent = hex(pair.accent);
        self.feedback = None;
    }

    fn inputs(&self) -> Option<Pair> {
        Some(Pair {
            canvas: parse_hex(self.canvas.text())?,
            accent: parse_hex(self.accent.text())?,
        })
    }

    fn focus(&mut self, control: Control) {
        self.focus = control;
        match control {
            Canvas => self.canvas.key("select-all", false),
            Accent => self.accent.key("select-all", false),
            _ => false,
        };
        self.scroll.scroll_to_item(match control {
            Preview | Auto => 0,
            Presets => 1,
            Canvas | Accent => 2,
            _ => 3,
        });
    }

    fn cycle(&mut self, backwards: bool) {
        let mut controls = vec![
            Presets, Preview, Canvas, Accent, Reset, Copy, Paste, Cancel, Apply,
        ];
        if !self.dark && self.recipe.light.is_some() {
            controls.insert(4, Auto);
        }
        let i = controls
            .iter()
            .position(|v| *v == self.focus)
            .unwrap_or_default();
        let n = controls.len();
        self.focus(
            controls[if backwards {
                (i + n - 1) % n
            } else {
                (i + 1) % n
            }],
        );
    }
}

#[derive(Clone, Copy)]
enum Action {
    Select(Selection),
    Show(bool),
    Activate(Control),
}

impl Shell {
    fn theme_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let Mode::Settings(form) = &mut self.mode else {
            return;
        };
        let Some(e) = form.themes.as_mut() else {
            return;
        };
        e.feedback = None;
        match action {
            Action::Select(choice) => {
                e.source = choice;
                e.recipe = choice.recipe();
                e.refresh();
                e.focus = Presets;
            }
            Action::Show(dark) => {
                e.dark = dark;
                e.refresh();
                e.focus(Preview);
            }
            Action::Activate(control) => match control {
                Preview => {
                    e.dark = !e.dark;
                    e.refresh();
                }
                Canvas | Accent => e.focus(control),
                Cancel => form.themes = None,
                Reset => {
                    e.recipe = e.source.recipe();
                    e.refresh();
                    e.focus = Reset;
                }
                Auto => {
                    e.recipe.light = None;
                    e.refresh();
                    e.focus(Preview);
                }
                Paste => {
                    let text = cx
                        .read_from_clipboard()
                        .and_then(|i| i.text())
                        .unwrap_or_default();
                    match Recipe::parse(&text) {
                        Ok(recipe) => {
                            e.recipe = recipe;
                            e.refresh();
                            e.feedback =
                                Some("Theme pasted. Review the colors before saving.".into());
                        }
                        Err(err) => e.feedback = Some(err.to_string()),
                    }
                }
                Presets | Apply | Copy if e.inputs().is_none() => {
                    e.focus(if parse_hex(e.canvas.text()).is_none() {
                        Canvas
                    } else {
                        Accent
                    });
                }
                Copy => match e.recipe.json(e.choice().label()) {
                    Ok(json) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(json));
                        e.feedback = Some("Theme JSON copied.".into());
                    }
                    Err(err) => e.feedback = Some(err.to_string()),
                },
                Presets | Apply => match self.themes.save(&self.dir, e.choice()) {
                    Ok(()) => form.themes = None,
                    Err(err) => e.feedback = Some(err.to_string()),
                },
            },
        }
        cx.notify();
    }

    pub(super) fn theme_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Mode::Settings(form) = &mut self.mode else {
            return;
        };
        let Some(e) = form.themes.as_mut() else {
            return;
        };
        let k = &event.keystroke;
        let key = k.key.as_str();
        let ctrl = k.modifiers.control || k.modifiers.platform;
        let action = match key {
            "enter" | "space" if event.is_held => return,
            "escape" => Action::Activate(Cancel),
            "tab" | "up" | "down" => {
                return e.cycle(key == "up" || (key == "tab" && k.modifiers.shift));
            }
            "enter" if ctrl => Action::Activate(Apply),
            "left" | "right" if e.focus == Presets => {
                let choices = &e.swatches;
                let i = choices.iter().position(|p| p.choice == e.source).unwrap();
                let n = choices.len();
                Action::Select(
                    choices[if key == "left" {
                        (i + n - 1) % n
                    } else {
                        (i + 1) % n
                    }]
                    .choice,
                )
            }
            "left" | "right" if e.focus == Preview => Action::Show(!e.dark),
            "enter" if matches!(e.focus, Canvas | Accent) => Action::Activate(Apply),
            _ if matches!(e.focus, Canvas | Accent) => {
                let input = if e.focus == Canvas {
                    &mut e.canvas
                } else {
                    &mut e.accent
                };
                edit(input, None, event, cx);
                if let Some(pair) = e.inputs() {
                    e.recipe.set(e.dark, pair);
                }
                e.feedback = None;
                return;
            }
            "enter" | "space" => Action::Activate(e.focus),
            _ => return,
        };
        self.theme_action(action, cx);
    }
}

fn control(
    name: &'static str,
    focused: bool,
    action: Action,
    cx: &mut Context<Shell>,
) -> Stateful<Div> {
    let c = colors(cx);
    button(name, cx, move |s, cx| s.theme_action(action, cx))
        .h(px(32.))
        .px_3()
        .border_1()
        .border_color(rgb(if focused { c.green } else { c.border }))
        .bg(rgb(c.tile))
        .child(name)
}

impl Editor {
    pub(super) fn panel(&self, cx: &mut Context<Shell>) -> Div {
        let c = colors(cx);
        let valid = self.inputs().is_some();
        let apply = if self.choice() != self.source {
            "Save custom"
        } else {
            "Apply"
        };
        let heading = frame().mb_4().child(
            row()
                .gap_2()
                .flex_wrap()
                .child(
                    label("Themes")
                        .text_size(px(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_1(),
                )
                .child(control(
                    "Cancel",
                    self.focus == Cancel,
                    Action::Activate(Cancel),
                    cx,
                ))
                .child(
                    control(apply, self.focus == Apply, Action::Activate(Apply), cx)
                        .bg(rgb(if valid { c.green } else { c.tile }))
                        .text_color(rgb(if valid { c.bg } else { c.muted }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(self.focus == Apply, |b| {
                            b.border_2().border_color(rgb(c.text))
                        }),
                ),
        );
        let mut preview = row()
            .gap_1()
            .flex_wrap()
            .child(label("Preview").font_weight(FontWeight::SEMIBOLD).mr_2());
        for (dark, title, mark) in [(true, "Dark", "moon"), (false, "Light", "sun")] {
            let on = self.dark == dark;
            preview = preview.child(
                button(title, cx, move |s, cx| {
                    s.theme_action(Action::Show(dark), cx)
                })
                .px_3()
                .h(px(31.))
                .border_1()
                .bg(rgb(if on { c.active } else { c.tile }))
                .border_color(rgb(if on && self.focus == Preview {
                    c.green
                } else {
                    c.border
                }))
                .text_color(rgb(if on { c.ink } else { c.muted }))
                .child(icon(mark, 16., if on { c.ink } else { c.muted }))
                .child(title),
            );
        }
        if !self.dark {
            preview = preview.child(if self.recipe.light.is_some() {
                control(
                    "Use automatic light",
                    self.focus == Auto,
                    Action::Activate(Auto),
                    cx,
                )
                .into_any_element()
            } else {
                c.muted().ml_2().child("Automatic light").into_any_element()
            });
        }
        let mut swatches = row().w_full().flex_wrap().gap_2();
        for swatch in &self.swatches {
            let choice = swatch.choice;
            let selected = choice == self.source;
            let name = choice.label();
            let pair = if self.dark { swatch.dark } else { swatch.light };
            swatches = swatches.child(
                clickable(name, cx, move |s, cx| {
                    s.theme_action(Action::Select(choice), cx)
                })
                .flex_col()
                .items_start()
                .justify_between()
                .flex_1()
                .min_w(px(88.))
                .h(px(76.))
                .p_2()
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(if selected { c.green } else { c.border }))
                .when(selected && self.focus == Presets, |s| s.border_2())
                .bg(rgb(pair.canvas))
                .hover(move |b| b.bg(rgb(pair.canvas)).border_color(rgb(pair.accent)))
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .child(
                            svg()
                                .data(include_bytes!("../canopy.svg").as_slice())
                                .w(px(42.))
                                .h(px(21.))
                                .text_color(rgb(pair.accent)),
                        )
                        .when(selected, |s| {
                            s.child(div().rounded_full().size(px(9.)).bg(rgb(pair.accent)))
                        }),
                )
                .child(
                    label(name)
                        .text_color(rgb(pair.accent))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
            );
        }
        let inputs = row()
            .w_full()
            .gap_3()
            .flex_wrap()
            .child(self.color_input(Canvas, cx))
            .child(self.color_input(Accent, cx));
        let mut actions = row().gap_2().flex_wrap();
        for (item, title) in [(Reset, "Reset"), (Copy, "Copy JSON"), (Paste, "Paste JSON")] {
            actions = actions.child(control(
                title,
                self.focus == item,
                Action::Activate(item),
                cx,
            ));
        }
        let note = if let Some(message) = &self.feedback {
            message.clone()
        } else if let Some(pair) = self.inputs() {
            if pair.canvas != c.bg || pair.accent != c.green {
                format!(
                    "For contrast, Canopy shows #{:06X} and #{:06X}. Canopy saves the values you enter.",
                    c.bg, c.green
                )
            } else if self.choice() != self.source {
                if self
                    .swatches
                    .iter()
                    .any(|s| matches!(s.choice, Selection::Custom(_)))
                {
                    "Saving replaces your previous custom theme.".into()
                } else {
                    "Your preset stays available alongside Custom.".into()
                }
            } else {
                "Choose a theme or edit its colors to make your own.".into()
            }
        } else {
            "Enter six hex digits, for example #5CDEAE.".into()
        };
        let end_drag = |s: &mut Shell, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Shell>| {
            if let Some(e) = s.theme_editor() {
                e.drag = None;
            }
        };
        stack()
            .size_full()
            .p(px(24.))
            .items_center()
            .child(heading)
            .on_mouse_move(cx.listener(|s, event: &MouseMoveEvent, _, cx| {
                if event.dragging()
                    && let Some(e) = s.theme_editor()
                    && e.drag.is_some()
                {
                    e.slide(event.position.x);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(end_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(end_drag))
            .child(
                stack()
                    .id("theme-editor")
                    .w_full()
                    .max_w(px(620.))
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .gap_4()
                    .child(frame().child(preview))
                    .child(frame().child(swatches))
                    .child(frame().child(inputs))
                    .child(
                        frame()
                            .gap_3()
                            .child(
                                c.muted()
                                    .when(!valid, |s| s.text_color(rgb(c.danger)))
                                    .child(note),
                            )
                            .child(actions),
                    ),
            )
    }

    fn color_input(&self, field: Control, cx: &mut Context<Shell>) -> Div {
        let c = colors(cx);
        let pair = self.recipe.pair(self.dark);
        let (name, value, input) = if field == Canvas {
            ("Canvas", pair.canvas, &self.canvas)
        } else {
            ("Accent", pair.accent, &self.accent)
        };
        let focused = self.focus == field;
        let border = if parse_hex(input.text()).is_none() {
            c.danger
        } else if focused {
            c.green
        } else {
            c.border
        };
        let entry = button(name, cx, move |s, cx| {
            s.theme_action(Action::Activate(field), cx)
        })
        .w_full()
        .h(px(40.))
        .gap_2()
        .px_2()
        .cursor_text()
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(c.bg))
        .child(
            div()
                .size(px(23.))
                .flex_shrink_0()
                .bg(rgb(value))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(c.border)),
        )
        .child(if focused {
            editor(input, "#RRGGBB", cx)
        } else {
            label(input.text().to_owned())
        });
        let mut panel = stack()
            .flex_1()
            .min_w(px(170.))
            .gap_2()
            .p_3()
            .rounded(px(12.))
            .bg(rgb(c.chrome))
            .child(label(name).font_weight(FontWeight::SEMIBOLD))
            .child(entry);
        for (label, shift) in [("R", 16), ("G", 8), ("B", 0)] {
            panel = panel.child(Self::slider(field, value, label, shift, cx));
        }
        panel
    }

    fn slider(
        field: Control,
        value: u32,
        name: &'static str,
        shift: u32,
        cx: &mut Context<Shell>,
    ) -> Div {
        use gpui::{linear_color_stop, linear_gradient, relative};
        let c = colors(cx);
        let level = (value >> shift) & 255;
        let low = value & !(255 << shift);
        let high = low | (255 << shift);
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let measured = bounds.clone();
        let track = div()
            .relative()
            .flex_1()
            .h(px(22.))
            .cursor_pointer()
            .on_children_prepainted(move |children, _, _| measured.set(children[0]))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, event: &MouseDownEvent, _, cx| {
                    if let Some(e) = s.theme_editor() {
                        let rail = bounds.get();
                        e.drag = Some((field, shift, rail));
                        e.slide(event.position.x);
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(7.))
                    .h(px(8.))
                    .w_full()
                    .rounded_full()
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(rgb(low), 0.),
                        linear_color_stop(rgb(high), 1.),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(level as f32 / 255.))
                    .ml(px(-7.))
                    .top(px(4.))
                    .size(px(14.))
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(c.text))
                    .bg(rgb(value)),
            );
        row()
            .gap_2()
            .w_full()
            .child(c.muted().w(px(12.)).child(name))
            .child(track)
            .child(c.muted().w(px(24.)).text_right().child(level.to_string()))
    }

    fn slide(&mut self, x: Pixels) {
        let Some((field, shift, rail)) = self.drag else {
            return;
        };
        let channel = (((x - rail.left()) / rail.size.width).clamp(0., 1.) * 255.).round() as u32;
        let mut pair = self.recipe.pair(self.dark);
        let (color, input) = if field == Canvas {
            (&mut pair.canvas, &mut self.canvas)
        } else {
            (&mut pair.accent, &mut self.accent)
        };
        *color = (*color & !(255 << shift)) | (channel << shift);
        *input = hex(*color);
        self.recipe.set(self.dark, pair);
        self.focus = field;
        self.feedback = None;
    }
}

impl Shell {
    fn theme_editor(&mut self) -> Option<&mut Editor> {
        match &mut self.mode {
            Mode::Settings(form) => form.themes.as_mut(),
            _ => None,
        }
    }
}
