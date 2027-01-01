use super::*;
use gpui::{
    Div, Entity, InputHandler, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent,
    UTF16Selection,
};
use std::ops::Range;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum InputTarget {
    Active(u32),
    Reference(u32),
    Popup(u32),
    DevTools(u32),
}

impl InputTarget {
    fn document(self) -> u32 {
        match self {
            Self::Active(id) | Self::Reference(id) | Self::Popup(id) | Self::DevTools(id) => id,
        }
    }
}

enum Input<'a> {
    Layout(&'a str),
    Down(&'a str, u32, u32),
    Up(&'a str, u32, u32),
    Text(&'a str, u32),
    Mark(&'a str, Range<usize>),
    Finish,
    Cancel,
    Blur,
    Select,
    Undo,
    Redo,
    Paste(String),
    Copy(u32),
    Cut(u32),
}

#[derive(Default)]
pub(super) struct Keyboard {
    focus: Option<InputTarget>,
    layout: String,
    modifiers: Modifiers,
    marked: Option<usize>,
    selection: Range<usize>,
    bounds: Vec<[i32; 4]>,
    copy: Option<CopyRequest>,
    activated: Option<Instant>,
    print_release: bool,
}

/// How long a click or key press lets a page copy. Matches Chromium's transient activation.
const ACTIVATION: Duration = Duration::from_secs(5);

struct CopyRequest {
    id: u32,
    cut: bool,
}

fn scalar(stroke: &Keystroke) -> u32 {
    stroke
        .key_char
        .as_deref()
        .or_else(|| (stroke.key.len() == 1).then_some(stroke.key.as_str()))
        .and_then(|text| text.chars().next())
        .map_or(0, u32::from)
}

// CEF's portable keyboard flags. GPUI omits Shift from shifted punctuation.
pub(super) fn flags(window: &Window, mods: Modifiers) -> u32 {
    u32::from(window.capslock().on)
        | (u32::from(mods.shift || window.modifiers().shift) << 1)
        | (u32::from(mods.control) << 2)
        | (u32::from(mods.alt) << 3)
        | (u32::from(mods.platform) << 7)
}

impl Shell {
    fn keyboard_target(&self) -> Option<InputTarget> {
        if !matches!(self.mode, Mode::Read) || self.menu.is_some() || self.panes.menu.is_some() {
            return None;
        }
        if self.auth.is_some() || self.focused_dialog().is_some() {
            return None;
        }
        if self.inspector.is_some() {
            return self.inspector_input().map(InputTarget::DevTools);
        }
        if let Some(popup) = &self.popup {
            return Some(InputTarget::Popup(popup.document));
        }
        if self.find_focused() {
            return None;
        }
        let doc = self.page_input()?;
        if self.reference_input() == Some(doc) {
            Some(InputTarget::Reference(doc))
        } else {
            Some(InputTarget::Active(doc))
        }
    }

    pub(super) fn print_target(&self) -> Option<u32> {
        if self.inspector.is_some()
            || self.widget.is_some()
            || self.has_suggestions()
            || self.login_panel.is_some()
            || self.passkey.is_some()
            || self.permissions.prompting()
            || self.shares.pending().is_some()
            || self.form_question().is_some()
            || self.focused_note().is_some()
            || self.find_focused()
        {
            return None;
        }
        self.keyboard_target().map(InputTarget::document)
    }

    fn send_input(&mut self, target: InputTarget, input: Input<'_>) {
        let operation = match input {
            Input::Down(key, ..) | Input::Up(key, ..) if key.contains(char::is_whitespace) => {
                return;
            }
            Input::Layout(name) => format!("layout {}", serde_json::json!(name)),
            Input::Down(key, scalar, flags) => format!("down {flags} {scalar} {key}"),
            Input::Up(key, scalar, flags) => format!("up {flags} {scalar} {key}"),
            Input::Text(text, flags) => format!("text {flags} {}", serde_json::json!(text)),
            Input::Mark(text, range) => format!(
                "mark {} {} {}",
                range.start,
                range.end,
                serde_json::json!(text)
            ),
            Input::Finish => "finish".into(),
            Input::Cancel => "cancel".into(),
            Input::Blur => "blur".into(),
            Input::Select => "select".into(),
            Input::Undo => "undo".into(),
            Input::Redo => "redo".into(),
            Input::Paste(text) => format!("paste {}", serde_json::Value::String(text)),
            Input::Copy(request) => format!("copy {request}"),
            Input::Cut(revision) => format!("cut {revision}"),
        };
        let command = format!("edit {} {operation}", target.document());
        self.page.send(match target {
            InputTarget::Active(_) => command,
            InputTarget::Reference(doc) => format!("refinput {doc} {command}"),
            InputTarget::Popup(doc) => format!("popup {doc} {command}"),
            InputTarget::DevTools(doc) => format!("devtools-input {doc} edit {operation}"),
        });
    }

    pub(super) fn accepts_suggestions(&self, document: u32) -> bool {
        self.keyboard.marked.is_none()
            && self.keyboard_target() == Some(InputTarget::Active(document))
    }

    pub(super) fn blur_keyboard(&mut self) {
        self.suggestions = None;
        if let Some(target) = self.keyboard.focus.take() {
            self.send_input(target, Input::Blur);
        }
        self.keyboard = Keyboard::default();
    }

    fn sync_keyboard(&mut self) -> Option<InputTarget> {
        let target = self.keyboard_target();
        if self.keyboard.focus != target {
            self.blur_keyboard();
            self.keyboard.focus = target;
        }
        target
    }

    pub(super) fn keyboard_root(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let root = div()
            .track_focus(&self.focus)
            .on_drag_move(cx.listener(Self::move_files))
            .when(cx.compositor_name() == "Wayland", |root| {
                root.child(file_drag::watch_release())
            })
            .on_key_up(cx.listener(Self::key_up))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed));
        if !window.is_window_active() {
            return root;
        }
        let previous = self.keyboard.focus;
        let Some(target) = self.sync_keyboard() else {
            return root;
        };
        if previous != Some(target) {
            window.invalidate_character_coordinates();
        }
        let focus = self.focus.clone();
        let shell = cx.entity();
        root.child(
            gpui::canvas(
                |_, _, _| (),
                move |_, _, window, cx| {
                    window.handle_input(&focus, TextInput { shell, target }, cx);
                },
            )
            .absolute()
            .size_full(),
        )
    }

    fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        let mods = event.modifiers;
        if !mods.shift {
            self.history_delete_held = false;
        }
        if !mods.control {
            self.dialog_keys.remove("p");
        }
        let Some(target) = self.sync_keyboard() else {
            return;
        };
        let old = std::mem::replace(&mut self.keyboard.modifiers, mods);
        let flags = flags(window, mods);
        for (key, before, down) in [
            ("shift", old.shift, mods.shift),
            ("control", old.control, mods.control),
            ("alt", old.alt, mods.alt),
            ("meta", old.platform, mods.platform),
        ] {
            if before != down {
                self.send_input(
                    target,
                    if down {
                        Input::Down(key, 0, flags)
                    } else {
                        Input::Up(key, 0, flags)
                    },
                );
            }
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent, window: &mut Window, _: &mut Context<Self>) {
        self.dialog_keys.remove(event.keystroke.key.as_str());
        if self.inspector_keys.remove(event.keystroke.key.as_str()) {
            return;
        }
        if event.keystroke.key == "p" && std::mem::take(&mut self.keyboard.print_release) {
            return;
        }
        if self.prompt_keys.remove(event.keystroke.key.as_str()) {
            return;
        }
        if let Some(target) = self.sync_keyboard() {
            let k = &event.keystroke;
            self.send_input(
                target,
                Input::Up(&k.key, scalar(k), flags(window, k.modifiers)),
            );
        }
    }

    pub(super) fn page_key(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.sync_keyboard() else {
            return;
        };
        let layout = cx.keyboard_layout().name();
        if self.keyboard.layout != layout {
            self.send_input(target, Input::Layout(layout));
            layout.clone_into(&mut self.keyboard.layout);
        }
        let Keystroke { key, modifiers, .. } = &event.keystroke;
        let inspector = matches!(target, InputTarget::DevTools(_));
        if !inspector && key == "p" {
            self.keyboard.print_release = *modifiers == Modifiers::control();
            if self.keyboard.print_release {
                if !event.is_held
                    && self.dialog_keys.insert(key.to_owned())
                    && self.activate_print(target.document(), window)
                {
                    self.page.send(format!("print {}", target.document()));
                }
                return;
            }
        }
        if (modifiers.control || modifiers.platform)
            && !modifiers.alt
            && matches!(key.as_str(), "a" | "c" | "x" | "v" | "z" | "y")
        {
            if !inspector {
                return self.edit_page(key, modifiers.shift, cx);
            }
            if matches!(key.as_str(), "c" | "x" | "v") {
                return;
            }
        }
        cx.propagate();
        if self.keyboard.marked.is_some() {
            return;
        }
        if !inspector && !event.is_held {
            self.allow_page_copy(target.document());
            if !modifiers.control && !modifiers.platform && !modifiers.alt && key != "escape" {
                self.activate_print(target.document(), window);
                self.activate_site_prompt(target.document(), window);
            }
        }
        if key == "enter" {
            match target {
                InputTarget::Active(_) => self.tree.page_press(),
                InputTarget::Reference(_) => self.reference_press(),
                InputTarget::Popup(_) | InputTarget::DevTools(_) => {}
            }
        }
        let flags = flags(window, *modifiers) | (u32::from(event.is_held) << 13);
        self.send_input(target, Input::Down(key, scalar(&event.keystroke), flags));
    }

    pub(super) fn edit_page(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) {
        let Some(target) = self.sync_keyboard() else {
            return;
        };
        if matches!(target, InputTarget::DevTools(_)) {
            return;
        }
        let operation = match key {
            "a" => Input::Select,
            "z" if !shift => Input::Undo,
            "z" | "y" => Input::Redo,
            "c" | "x" => {
                self.next_request += 1;
                self.keyboard.copy = Some(CopyRequest {
                    id: self.next_request,
                    cut: key == "x",
                });
                Input::Copy(self.next_request)
            }
            "v" => {
                let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else {
                    return;
                };
                Input::Paste(text)
            }
            _ => return,
        };
        self.send_input(target, operation);
    }

    pub(super) fn composition_bounds(
        &mut self,
        document: u32,
        bounds: Vec<[i32; 4]>,
        window: &Window,
    ) {
        if self.keyboard.focus.map(InputTarget::document) == Some(document)
            && self.keyboard.marked == Some(bounds.len())
        {
            self.keyboard.bounds = bounds;
            window.invalidate_character_coordinates();
        }
    }

    pub(super) fn allow_page_copy(&mut self, document: u32) {
        if self.sync_keyboard().map(InputTarget::document) == Some(document) {
            self.keyboard.activated = Some(Instant::now());
        }
    }

    pub(super) fn copy_from_page(
        &mut self,
        document: u32,
        origin: &str,
        text: String,
        cx: &mut Context<Self>,
    ) {
        // Only accept one write for a recent click or key press in the same focused document.
        if self.keyboard.focus.map(InputTarget::document) == Some(document)
            && self.keyboard_target() == self.keyboard.focus
            && self.desktop_origin(document, origin).is_some()
            && self
                .keyboard
                .activated
                .take()
                .is_some_and(|at| at.elapsed() < ACTIVATION)
            && !text.is_empty()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn copy_selection(
        &mut self,
        document: u32,
        request: u32,
        revision: u32,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.keyboard.focus else {
            return;
        };
        let Some(pending) = &self.keyboard.copy else {
            return;
        };
        if document != target.document()
            || self.keyboard_target() != Some(target)
            || pending.id != request
        {
            return;
        }
        let cut = pending.cut;
        self.keyboard.copy = None;
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            if cut {
                self.send_input(target, Input::Cut(revision));
            }
        }
    }
}

struct TextInput {
    shell: Entity<Shell>,
    target: InputTarget,
}

impl TextInput {
    fn send(&self, input: Input<'_>, marked: Option<usize>, window: &Window, cx: &mut App) {
        self.shell.update(cx, |shell, _| {
            if window.is_window_active() && shell.sync_keyboard() == Some(self.target) {
                shell.keyboard.bounds.clear();
                if let Input::Mark(_, range) = &input {
                    shell.keyboard.selection = range.clone();
                }
                shell.keyboard.marked = marked;
                shell.send_input(self.target, input);
            }
        });
    }
}

impl InputHandler for TextInput {
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = if text.is_empty() {
            Input::Cancel
        } else {
            Input::Text(text, flags(window, window.modifiers()))
        };
        self.send(input, None, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let len = text.encode_utf16().count();
        if len == 0 {
            self.send(Input::Cancel, None, window, cx);
        } else {
            self.send(
                Input::Mark(text, selected.unwrap_or(len..len)),
                Some(len),
                window,
                cx,
            );
        }
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) {
        self.send(Input::Finish, None, window, cx);
    }

    fn marked_text_range(&mut self, _: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.shell.read(cx).keyboard.marked.map(|len| 0..len)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        let shell = self.shell.read(cx);
        let range = match shell.keyboard.marked {
            Some(_) => shell.keyboard.selection.clone(),
            None if shell
                .panes
                .editor
                .is_some_and(|(doc, _)| doc == self.target.document()) =>
            {
                0..0
            }
            None => return None,
        };
        Some(UTF16Selection {
            range,
            reversed: false,
        })
    }

    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<String> {
        None
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        let shell = self.shell.read(cx);
        if shell.keyboard.focus != Some(self.target) {
            return None;
        }
        let boxes = &shell.keyboard.bounds;
        let index = range.start.min(boxes.len().saturating_sub(1));
        let [x, y, w, h] = boxes.get(index).copied().or_else(|| {
            shell
                .panes
                .editor
                .filter(|(doc, _)| *doc == self.target.document())
                .map(|(_, rect)| rect)
        })?;
        let (left, top) = shell.panes.offset;
        let x = x as f32 + if range.start > index { w as f32 } else { 0. };
        Some(Bounds::new(
            gpui::point(px(left + x), px(top + y as f32)),
            gpui::size(px(1.), px(h as f32)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<usize> {
        None
    }
}
