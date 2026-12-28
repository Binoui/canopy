use super::*;
use gpui::{HighlightStyle, InputHandler, ScrollHandle, StyledText, TextLayout, UTF16Selection};
use std::ops::Range;
use std::time::Duration;

#[derive(Clone, Default)]
struct Buffer {
    text: String,
    anchor: usize,
    caret: usize,
}

impl Buffer {
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn move_to(&mut self, offset: usize, extend: bool) {
        self.caret = self.text.floor_char_boundary(offset.min(self.text.len()));
        if !extend {
            self.anchor = self.caret;
        }
    }

    fn replace(&mut self, range: Range<usize>, text: &str) {
        let end = range.start + text.len();
        self.text.replace_range(range, text);
        self.move_to(end, false);
    }

    fn utf16(&self, range: Range<usize>) -> Range<usize> {
        let start = self.text[..range.start].encode_utf16().count();
        start..start + self.text[range].encode_utf16().count()
    }

    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        let offset = |end: usize| {
            let mut units = 0;
            for (index, c) in self.text.char_indices() {
                if units >= end {
                    return index;
                }
                units += c.len_utf16();
            }
            self.text.len()
        };
        offset(range.start)..offset(range.end)
    }
}

enum Review {
    Conflicts,
    History(Vec<String>),
}

pub(super) struct Note {
    base: String,
    buffer: Buffer,
    marked: Option<Range<usize>>,
    versions: Vec<NoteVersion>,
    review: Option<Review>,
    layout: Option<TextLayout>,
    scroll: ScrollHandle,
    reveal: bool,
    pending: Option<gpui::Task<()>>,
    error: Option<String>,
    undo: Vec<Buffer>,
    redo: Vec<Buffer>,
}

impl Note {
    fn new(versions: Vec<NoteVersion>) -> Result<Self> {
        let current = versions.first().context("Note unavailable")?;
        Ok(Self {
            base: current.revision.clone(),
            buffer: Buffer {
                text: current.text.clone(),
                ..Default::default()
            },
            versions,
            review: None,
            marked: None,
            layout: None,
            scroll: ScrollHandle::new(),
            reveal: false,
            pending: None,
            error: None,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    fn dirty(&self) -> bool {
        self.pending.is_some() || self.error.is_some() || self.marked.is_some()
    }

    fn update(&mut self, versions: Vec<NoteVersion>) {
        if let Some(first) = versions.first()
            && !self.dirty()
            && !versions.iter().any(|v| v.revision == self.base)
        {
            self.base.clone_from(&first.revision);
            if self.buffer.text != first.text {
                self.buffer.text.clone_from(&first.text);
                self.buffer.move_to(self.buffer.caret, false);
                self.undo.clear();
                self.redo.clear();
            }
        }
        if versions.len() < 2 && matches!(self.review, Some(Review::Conflicts)) {
            self.review = None;
        }
        self.versions = versions;
    }

    fn insert(&mut self, range: Option<Range<usize>>, text: &str) {
        if self.marked.is_none() {
            if self.undo.len() >= 64 {
                self.undo.remove(0);
            }
            self.undo.push(self.buffer.clone());
            self.redo.clear();
        }
        let range = range
            .or_else(|| self.marked.take())
            .unwrap_or_else(|| self.buffer.selection());
        self.marked = None;
        self.buffer.replace(range, text);
        self.reveal = true;
    }

    fn move_to(&mut self, at: usize, extend: bool) {
        self.buffer.move_to(at, extend);
        self.reveal = true;
    }

    fn add_task(&mut self) {
        let end = self.buffer.text.len();
        let marker = if end == 0 || self.buffer.text.ends_with('\n') {
            "- [ ] "
        } else {
            "\n- [ ] "
        };
        self.insert(Some(end..end), marker);
    }

    fn toggle_task(&mut self, index: usize) -> bool {
        let text = &self.buffer.text;
        let start = text[..index].rfind('\n').map_or(0, |i| i + 1);
        if !(start + 2..=start + 5).contains(&index) {
            return false;
        }
        let mark = match text[start..].get(..5) {
            Some("- [ ]") => "x",
            Some("- [x]" | "- [X]") => " ",
            _ => return false,
        };
        let cursor = self.buffer.caret;
        self.insert(Some(start + 3..start + 4), mark);
        self.move_to(cursor, false);
        true
    }

    fn index(&self, position: Point<Pixels>) -> usize {
        self.layout
            .as_ref()
            .map_or(0, |layout| {
                layout.index_for_position(position).unwrap_or_else(|i| i)
            })
            .min(self.buffer.text.len())
    }
}

impl Shell {
    pub(in crate::app) fn focused_note(&self) -> Option<VisitId> {
        if !matches!(self.mode, Mode::Read)
            || self.menu.is_some()
            || self.panes.menu.is_some()
            || self.popup.is_some()
            || self.loading.is_some()
            || self.error.is_some()
            || (self.map.is_some() && self.focused_reference().is_none())
        {
            return None;
        }
        let id = self.focused_page()?.id;
        self.native
            .notes
            .get(&id)
            .filter(|n| n.review.is_none())
            .map(|_| id)
    }

    pub(in crate::app) fn refresh_native(&mut self) {
        let visible = [
            self.forest.current(),
            self.other_visit(),
            self.reference_visit(),
        ];
        self.native
            .previews
            .get_mut()
            .retain(|id, _| self.forest.visit(*id).is_some());
        self.native
            .zoom
            .retain(|id, _| visible.contains(&Some(*id)));
        self.native
            .requested
            .retain(|id| visible.contains(&Some(*id)));
        self.native.notes.retain(|id, note| {
            if note.dirty() {
                return true;
            }
            if !visible.contains(&Some(*id)) {
                return false;
            }
            if let Ok(versions) = self.tree.browser.note_versions(*id) {
                note.update(versions);
            }
            true
        });
    }

    fn save_note(&mut self, id: VisitId) -> Result<()> {
        let Some(note) = self.native.notes.get_mut(&id) else {
            return Ok(());
        };
        note.pending = None;
        note.marked = None;
        match self
            .tree
            .browser
            .save_note(id, &note.base, &note.buffer.text)
        {
            Ok(saved) => {
                note.base = saved.revision;
                note.error = None;
                self.refresh()?;
            }
            Err(error) => {
                note.error = Some(error.to_string());
                return Err(error);
            }
        }
        Ok(())
    }

    pub(in crate::app) fn flush_notes(&mut self) {
        let dirty = self
            .native
            .notes
            .iter()
            .filter(|(_, n)| n.dirty())
            .map(|(&id, _)| id)
            .collect::<Vec<_>>();
        for id in dirty {
            if let Err(e) = self.save_note(id) {
                self.notice(format!("Note not saved. {e}"));
            }
        }
    }

    fn schedule_note_save(&mut self, id: VisitId, cx: &mut Context<Self>) {
        let note = self.native.notes.get_mut(&id).unwrap();
        note.error = None;
        note.pending = Some(cx.spawn(async move |this, cx| {
            async_io::Timer::after(Duration::from_millis(400)).await;
            let _ = this.update(cx, |s, cx| {
                if let Err(e) = s.save_note(id) {
                    s.notice(format!("Note not saved. {e}"));
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::app) fn note_key(
        &mut self,
        id: VisitId,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let k = &event.keystroke;
        let ctrl = k.modifiers.control || k.modifiers.platform;
        let shift = k.modifiers.shift;
        let note = self.native.notes.get_mut(&id).unwrap();
        let selection = note.buffer.selection();
        let at = note.buffer.caret;
        let text = &note.buffer.text;
        let left = text.floor_char_boundary(at.saturating_sub(1));
        let right = text.ceil_char_boundary(at + 1);
        let key = k.key.as_str();
        match (ctrl, key) {
            (true, "s") => return self.flush_notes(),
            (true, "a") => {
                note.buffer.anchor = 0;
                note.move_to(text.len(), true);
                return;
            }
            (true, "c" | "x") => {
                if selection.is_empty() {
                    return;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(text[selection].to_owned()));
                if key == "c" {
                    return;
                }
                note.insert(None, "");
            }
            (true, "v") => {
                let Some(item) = cx.read_from_clipboard() else {
                    return;
                };
                if let Some(text) = item.text() {
                    note.insert(None, &text);
                } else if let Some(bytes) = image_bytes(&item) {
                    let scope = self.focused_scope();
                    return self.import_image(scope, "Pasted image", bytes, cx);
                } else {
                    return;
                }
            }
            (true, "z" | "y") => {
                let (from, to) = if shift || key == "y" {
                    (&mut note.redo, &mut note.undo)
                } else {
                    (&mut note.undo, &mut note.redo)
                };
                let Some(previous) = from.pop() else { return };
                to.push(std::mem::replace(&mut note.buffer, previous));
                note.reveal = true;
                note.marked = None;
            }
            (false, "enter") => note.insert(None, "\n"),
            (false, "tab") => note.insert(None, "    "),
            (false, "backspace" | "delete") => {
                let range = if !selection.is_empty() {
                    selection
                } else if key == "delete" {
                    at..right
                } else {
                    left..at
                };
                if range.is_empty() {
                    return;
                }
                note.insert(Some(range), "");
            }
            (_, "left" | "right" | "home" | "end" | "up" | "down") => {
                let target = match key {
                    "left" if !shift && !selection.is_empty() => selection.start,
                    "right" if !shift && !selection.is_empty() => selection.end,
                    "left" => left,
                    "right" => right,
                    "home" if ctrl => 0,
                    "end" if ctrl => text.len(),
                    "home" => text[..at].rfind('\n').map_or(0, |i| i + 1),
                    "end" => text[at..].find('\n').map_or(text.len(), |i| at + i),
                    _ => {
                        let Some(layout) = &note.layout else { return };
                        let Some(mut point) = layout.position_for_index(at) else {
                            return;
                        };
                        point.y += layout.line_height() * if key == "up" { -0.5 } else { 1.5 };
                        note.index(point)
                    }
                };
                return note.move_to(target, shift);
            }
            _ => return cx.propagate(),
        }
        self.schedule_note_save(id, cx);
    }

    pub(super) fn note_pane(&mut self, id: VisitId, cx: &mut Context<Self>) -> Result<Div> {
        if let std::collections::hash_map::Entry::Vacant(slot) = self.native.notes.entry(id) {
            slot.insert(Note::new(self.tree.browser.note_versions(id)?)?);
        }
        let c = colors(cx);
        let focused = self.focused_note() == Some(id);
        let note = self.native.notes.get_mut(&id).unwrap();
        let mut pane = stack().flex_1().overflow_hidden();
        if let Some(mode) = &note.review {
            return Ok(review(id, note, mode, cx));
        }
        let mut paper = stack()
            .w_full()
            .max_w(px(680.))
            .px_5()
            .py_5()
            .gap_3()
            .child(
                row()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .child(icon("note", 16., c.ink))
                    .child("Note"),
            );
        paper = paper.child(editor(id, note, focused, self.focus.clone(), cx));
        for (i, url) in links(&note.buffer.text).enumerate() {
            let display = url.as_str().to_owned();
            paper = paper.child(
                button(("note-link", i), cx, move |s, cx| {
                    let action = Act::Go(url.clone(), NavigationTarget::ChildOf(id));
                    if s.focused_reference() == Some(id) {
                        s.reference_navigation(action, cx);
                    } else {
                        s.navigate(action, cx);
                    }
                })
                .h(px(28.))
                .text_color(rgb(c.ink))
                .child(icon("forward", 15., c.ink))
                .child(label(display)),
            );
        }
        let status = if let Some(e) = &note.error {
            format!("Not saved. {e}")
        } else if note.dirty() {
            "Saving…".into()
        } else {
            "Saved".into()
        };
        let mut tools = row()
            .w_full()
            .h(px(40.))
            .px(px(8.))
            .gap(px(2.))
            .border_t_1()
            .border_color(rgb(c.border))
            .flex_shrink_0()
            .child(
                button("add-task", cx, move |s, cx| {
                    if let Some(n) = s.native.notes.get_mut(&id) {
                        n.add_task();
                        s.schedule_note_save(id, cx);
                    }
                })
                .size(px(28.))
                .justify_center()
                .child(icon("task", 16., c.muted))
                .tooltip(|_, cx| cx.new(|_| Tip("Add checklist item".into())).into()),
            )
            .child(
                button("add-image", cx, move |s, cx| {
                    let scope = if s.reference_visit() == Some(id) {
                        Scope::Reference(id)
                    } else {
                        Scope::Search(PaletteScope::From(id))
                    };
                    s.create_native(scope, Create::Image, cx);
                })
                .size(px(28.))
                .justify_center()
                .child(icon("image", 16., c.muted))
                .tooltip(|_, cx| cx.new(|_| Tip("Add image to note".into())).into()),
            );
        if note.versions.len() > 1 {
            tools = tools.child(
                button("review", cx, move |s, cx| {
                    s.flush_notes();
                    if let Some(n) = s.native.notes.get_mut(&id)
                        && !n.dirty()
                    {
                        n.review = Some(Review::Conflicts);
                    }
                    cx.notify();
                })
                .px_2()
                .h(px(28.))
                .text_color(rgb(c.ink))
                .bg(rgb(c.active))
                .child(format!("Review {} versions", note.versions.len())),
            );
        }
        tools = tools
            .child(
                button("note-history", cx, move |s, cx| {
                    s.flush_notes();
                    match s.tree.browser.note_history(id) {
                        Ok(history) => {
                            if let Some(n) = s.native.notes.get_mut(&id)
                                && !n.dirty()
                            {
                                n.review = Some(Review::History(history));
                            }
                        }
                        Err(e) => s.notice(e.to_string()),
                    }
                    cx.notify();
                })
                .size(px(28.))
                .justify_center()
                .child(icon("history", 16., c.muted))
                .tooltip(|_, cx| cx.new(|_| Tip("Edits on this device".into())).into()),
            )
            .child(div().flex_1())
            .child(
                label(status)
                    .text_size(px(12.))
                    .text_color(rgb(if note.error.is_some() {
                        c.danger
                    } else {
                        c.muted
                    })),
            );
        pane = pane
            .child(
                stack()
                    .id("paper")
                    .flex_1()
                    .items_center()
                    .overflow_y_scroll()
                    .track_scroll(&note.scroll)
                    .cursor_text()
                    .child(paper.flex_shrink_0()),
            )
            .child(tools);
        Ok(pane)
    }
}

fn links(text: &str) -> impl Iterator<Item = Url> + '_ {
    text.split_whitespace().filter_map(|token| {
        let token = token
            .trim_start_matches(['(', '[', '<', '"'])
            .trim_end_matches(['.', ',', ';', ':', ')', ']', '>', '"', '!']);
        let url = canopy::address::web_url(token).ok()?;
        (url.username().is_empty() && url.password().is_none()).then_some(url)
    })
}

fn review(id: VisitId, note: &Note, mode: &Review, cx: &mut Context<Shell>) -> Div {
    let c = colors(cx);
    let mut list = stack()
        .id("versions")
        .overflow_y_scroll()
        .flex_1()
        .p_4()
        .gap_3();
    let (heading, entries) = match mode {
        Review::History(history) => (
            "Edits on this device",
            history
                .iter()
                .map(|text| (text, "Restore this edit"))
                .collect::<Vec<_>>(),
        ),
        Review::Conflicts => (
            "Choose which version to keep",
            note.versions
                .iter()
                .map(|v| {
                    let label = if v.revision == note.base {
                        "Keep editor version"
                    } else {
                        "Keep this version"
                    };
                    (&v.text, label)
                })
                .collect(),
        ),
    };
    if entries.is_empty() {
        list = list.child("No previous edits.");
    }
    let revisions = matches!(mode, Review::Conflicts).then(|| {
        note.versions
            .iter()
            .map(|v| v.revision.clone())
            .collect::<Vec<_>>()
    });
    for (i, (text, title)) in entries.into_iter().enumerate() {
        let ids = revisions.clone();
        let base = note.base.clone();
        let text = text.clone();
        list = list.child(
            stack()
                .gap_2()
                .flex_shrink_0()
                .pb_3()
                .border_b_1()
                .border_color(rgb(c.border))
                .child(if text.is_empty() {
                    "Empty note".to_owned()
                } else {
                    text.clone()
                })
                .child(
                    button(("keep-version", i), cx, move |s, cx| {
                        let result = match &ids {
                            Some(ids) => s.tree.browser.resolve_note(id, ids, &text),
                            None => s.tree.browser.save_note(id, &base, &text),
                        };
                        match result {
                            Ok(_) => {
                                s.native.notes.remove(&id);
                                if let Err(e) = s.refresh() {
                                    s.notice(e.to_string());
                                }
                            }
                            Err(e) => s.notice(e.to_string()),
                        }
                        cx.notify();
                    })
                    .self_start()
                    .px(px(10.))
                    .h(px(30.))
                    .bg(rgb(c.active))
                    .text_color(rgb(c.ink))
                    .child(title),
                ),
        );
    }
    stack()
        .flex_1()
        .child(
            row().p_3().gap_3().child(label(heading).flex_1()).child(
                button("cancel-review", cx, move |s, cx| {
                    if let Some(n) = s.native.notes.get_mut(&id) {
                        n.review = None;
                    }
                    cx.notify();
                })
                .child("Cancel"),
            ),
        )
        .child(list)
}

fn editor(
    id: VisitId,
    note: &mut Note,
    focused: bool,
    focus: FocusHandle,
    cx: &mut Context<Shell>,
) -> Div {
    let c = colors(cx);
    let text = &note.buffer.text;
    let selection = note.buffer.selection();
    let mut highlights = Vec::new();
    if !selection.is_empty() {
        highlights.push((
            selection,
            HighlightStyle {
                background_color: Some(rgb(c.selection).into()),
                ..Default::default()
            },
        ));
    } else if let Some(first) = text.lines().next().filter(|s| !s.is_empty()) {
        highlights.push((
            0..first.len(),
            HighlightStyle {
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            },
        ));
    }
    let display = if text.is_empty() {
        "Write a note…".to_owned()
    } else {
        format!("{text}\u{200b}")
    };
    let styled = StyledText::new(display).with_highlights(highlights);
    let layout = styled.layout().clone();
    note.layout = Some(layout.clone());
    let caret = note.buffer.caret;
    let reveal = std::mem::take(&mut note.reveal);
    let scroll = note.scroll.clone();
    let shell = cx.entity();
    div()
        .relative()
        .w_full()
        .text_size(px(16.))
        .line_height(px(26.))
        .text_color(rgb(if text.is_empty() { c.muted } else { c.text }))
        .child(styled)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                if let Some(n) = s.native.notes.get_mut(&id) {
                    let index = n.index(e.position);
                    if !e.modifiers.shift && n.toggle_task(index) {
                        s.schedule_note_save(id, cx);
                    } else {
                        n.move_to(index, e.modifiers.shift);
                        cx.notify();
                    }
                }
            }),
        )
        .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
            if e.pressed_button == Some(MouseButton::Left)
                && s.focused_note() == Some(id)
                && let Some(n) = s.native.notes.get_mut(&id)
            {
                n.move_to(n.index(e.position), true);
                cx.notify();
            }
        }))
        .when(focused, |div| {
            div.child(
                gpui::canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        if !window.is_window_active() {
                            return;
                        }
                        window.handle_input(&focus, NoteInput { shell, id }, cx);
                        if let Some(origin) = layout.position_for_index(caret) {
                            let height = layout.line_height();
                            window.paint_quad(gpui::fill(
                                Bounds::new(origin, gpui::size(px(1.5), height)),
                                rgb(c.green),
                            ));
                            if reveal {
                                let bounds = scroll.bounds();
                                let delta = if origin.y < bounds.top() {
                                    bounds.top() - origin.y
                                } else if origin.y + height > bounds.bottom() {
                                    bounds.bottom() - origin.y - height
                                } else {
                                    px(0.)
                                };
                                if delta != px(0.) {
                                    let mut offset = scroll.offset();
                                    offset.y += delta;
                                    scroll.set_offset(offset);
                                    window.request_animation_frame();
                                }
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
        })
}

struct NoteInput {
    shell: gpui::Entity<Shell>,
    id: VisitId,
}

impl NoteInput {
    fn note<'a>(&self, cx: &'a App) -> Option<&'a Note> {
        let shell = self.shell.read(cx);
        if shell.focused_note() != Some(self.id) {
            return None;
        }
        shell.native.notes.get(&self.id)
    }
}

impl InputHandler for NoteInput {
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut App,
    ) {
        self.shell.update(cx, |s, cx| {
            if s.focused_note() != Some(self.id) {
                return;
            }
            let note = s.native.notes.get_mut(&self.id).unwrap();
            note.insert(range.map(|r| note.buffer.bytes(r)), text);
            s.schedule_note_save(self.id, cx);
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut App,
    ) {
        self.shell.update(cx, |s, cx| {
            if s.focused_note() != Some(self.id) {
                return;
            }
            let note = s.native.notes.get_mut(&self.id).unwrap();
            note.insert(range.map(|r| note.buffer.bytes(r)), text);
            if text.is_empty() {
                return s.schedule_note_save(self.id, cx);
            }
            note.pending = None;
            let end = note.buffer.caret;
            let start = end - text.len();
            note.marked = Some(start..end);
            if let Some(selection) = selected {
                let offset = note.buffer.utf16(0..start).end;
                let range = note
                    .buffer
                    .bytes(offset + selection.start..offset + selection.end);
                note.buffer.anchor = range.start;
                note.buffer.caret = range.end;
            }
            cx.notify();
        });
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut App) {
        self.shell.update(cx, |s, cx| {
            if let Some(note) = s.native.notes.get_mut(&self.id)
                && note.marked.take().is_some()
            {
                s.schedule_note_save(self.id, cx);
            }
        });
    }

    fn marked_text_range(&mut self, _: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        let note = self.note(cx)?;
        Some(note.buffer.utf16(note.marked.clone()?))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        let buffer = &self.note(cx)?.buffer;
        Some(UTF16Selection {
            range: buffer.utf16(buffer.selection()),
            reversed: buffer.caret < buffer.anchor,
        })
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        let buffer = &self.note(cx)?.buffer;
        let range = buffer.bytes(range);
        *actual = Some(buffer.utf16(range.clone()));
        Some(buffer.text[range].to_owned())
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        let note = self.note(cx)?;
        let layout = note.layout.as_ref()?;
        let point = layout.position_for_index(note.buffer.bytes(range).start)?;
        Some(Bounds::new(point, gpui::size(px(1.), layout.line_height())))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        let note = self.note(cx)?;
        Some(note.buffer.utf16(0..note.index(point)).end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(revision: &str, text: &str) -> NoteVersion {
        NoteVersion {
            revision: revision.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn checklist_items_are_plain_text_and_toggle_only_at_the_marker() -> Result<()> {
        let mut note = Note::new(vec![version("one", "Kitchen 🪴")])?;
        note.add_task();
        note.insert(None, "measure");
        let index = note.buffer.text.find('[').unwrap();
        assert!(!note.toggle_task(index + 6));
        assert!(note.toggle_task(index));
        assert_eq!(note.buffer.text, "Kitchen 🪴\n- [x] measure");
        assert!(note.toggle_task(index + 2));
        assert_eq!(note.buffer.text, "Kitchen 🪴\n- [ ] measure");
        Ok(())
    }

    #[test]
    fn multiline_unicode_selections_round_trip_through_platform_offsets() -> Result<()> {
        let mut note = Note::new(vec![version("one", "day 🍏\né")])?;
        note.move_to(4, false);
        note.move_to(9, true);
        let selected = note.buffer.utf16(note.buffer.selection());
        assert_eq!(selected, 4..7);
        note.insert(Some(note.buffer.bytes(selected)), "one\n\ntwo ");
        assert_eq!(note.buffer.text, "day one\n\ntwo é");
        assert_eq!(note.buffer.selection(), 13..13);
        Ok(())
    }

    #[test]
    fn remote_edits_preserve_a_divergent_editor_and_replace_a_superseded_version() -> Result<()> {
        let mine = version("mine", "école");
        let remote = version("other", "🏡");
        let mut note = Note::new(vec![mine.clone()])?;
        note.move_to(2, false);
        note.update(vec![remote.clone(), mine]);
        assert_eq!(note.buffer.text, "école");
        assert_eq!(note.base, "mine");
        note.update(vec![remote]);
        assert_eq!(note.buffer.text, "🏡");
        assert_eq!(note.buffer.selection(), 0..0);
        note.insert(None, "At ");
        note.error = Some("disk full".into());
        note.update(vec![version("elsewhere", "Away")]);
        assert_eq!(note.buffer.text, "At 🏡");
        assert_eq!(note.base, "other");
        Ok(())
    }

    #[test]
    fn note_links_only_offer_web_destinations() {
        let text = "See https://example.test/a?b=1.\n(http://local.test/b) file:///tmp/a canopy:note/123 https://u:p@bad.test/";
        assert_eq!(
            links(text).map(String::from).collect::<Vec<_>>(),
            ["https://example.test/a?b=1", "http://local.test/b"]
        );
    }
}
