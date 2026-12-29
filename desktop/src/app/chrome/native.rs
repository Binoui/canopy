use super::*;
use canopy::browser::{NavigationTarget, NoteVersion};
use gpui::{ClipboardEntry, PathPromptOptions};
use std::collections::{HashMap, HashSet};

mod editor;
use editor::Note;

#[derive(Default)]
pub(in crate::app) struct Native {
    notes: HashMap<VisitId, Note>,
    requested: HashSet<VisitId>,
    zoom: HashMap<VisitId, i32>,
    previews: std::cell::RefCell<HashMap<VisitId, PathBuf>>,
}

#[derive(Clone, Copy)]
pub(super) enum Create {
    Note,
    Image,
    Paste,
}

enum Source {
    File(PathBuf),
    Clipboard(Vec<u8>),
}

impl Shell {
    pub(in crate::app) fn is_native(&self, id: VisitId) -> bool {
        self.forest
            .visit(id)
            .is_some_and(|v| tab_kind(&v.url) != TabKind::Web)
    }

    pub(in crate::app) fn visit_thumbnail(&self, visit: &Visit) -> Option<PathBuf> {
        if tab_kind(&visit.url) != TabKind::Image {
            return None;
        }
        let mut previews = self.native.previews.borrow_mut();
        if let std::collections::hash_map::Entry::Vacant(slot) = previews.entry(visit.id)
            && let Ok(image) = self.tree.browser.image_tab(visit.id)
            && let Some(path) = image.preview
        {
            slot.insert(path);
        }
        previews.get(&visit.id).cloned()
    }

    pub(in crate::app) fn visit_icon(
        &self,
        visit: &Visit,
        size: f32,
        cx: &App,
    ) -> gpui::AnyElement {
        if let Some(path) = self.visit_thumbnail(visit) {
            return img(path)
                .size(px(size))
                .rounded(px(3.))
                .object_fit(ObjectFit::Cover)
                .flex_shrink_0()
                .into_any_element();
        }
        self.site_icon(&visit.url, size, cx)
    }

    pub(super) fn native_actions(&self, scope: Scope, width: u32, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let mut bar = row()
            .w_full()
            .h(px(44.))
            .flex_shrink_0()
            .justify_center()
            .gap(px(2.))
            .text_size(px(12.))
            .text_color(rgb(c.muted));
        for (name, title, action) in [
            ("note", "Note", Create::Note),
            ("image", "Image…", Create::Image),
            ("paste", "Paste image", Create::Paste),
        ] {
            bar = bar.child(
                button(name, cx, move |s, cx| s.create_native(scope, action, cx))
                    .h(px(28.))
                    .px(px(8.))
                    .gap(px(7.))
                    .child(icon(name, 15., c.muted))
                    .when(width >= 300, |b| b.child(title))
                    .tooltip(move |_, cx| cx.new(|_| Tip(title.into())).into()),
            );
        }
        bar
    }

    pub(super) fn create_native(&mut self, scope: Scope, action: Create, cx: &mut Context<Self>) {
        match action {
            Create::Note => {
                let id = self.tree.browser.create_note(scope.target(), "");
                self.open_created(scope, id, cx);
            }
            Create::Paste => {
                if !self.paste_image(scope, cx) {
                    self.notice("Copy an image first.".into());
                    cx.notify();
                }
            }
            Create::Image => {
                let selection = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Add image".into()),
                });
                cx.spawn(async move |this, cx| {
                    let result = selection.await;
                    let _ = this.update(cx, |s, cx| match result {
                        Ok(Ok(Some(paths))) => s.import_files(scope, paths, cx),
                        Ok(Ok(None)) => (),
                        Ok(Err(e)) => {
                            s.notice(format!("Could not open image. {e}"));
                            cx.notify();
                        }
                        Err(_) => (),
                    });
                })
                .detach();
            }
        }
    }

    pub(in crate::app) fn paste_image(&mut self, scope: Scope, cx: &mut Context<Self>) -> bool {
        if self.is_private() {
            return false;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let Some(bytes) = image_bytes(&item) else {
            return false;
        };
        self.import_image(scope, "Pasted image", bytes, cx);
        true
    }

    pub(in crate::app) fn drop_images(
        &mut self,
        paths: &gpui::ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.take_file_drop(window, cx) || self.is_private() || self.drop_blocked() {
            return;
        }
        self.import_dropped_images(paths, cx);
    }

    pub(in crate::app) fn import_dropped_images(
        &mut self,
        paths: &gpui::ExternalPaths,
        cx: &mut Context<Self>,
    ) {
        self.cancel_web_drag();
        let scope = self
            .mode
            .launch_scope()
            .unwrap_or_else(|| self.focused_scope());
        self.import_files(scope, paths.paths().to_vec(), cx);
    }

    pub(in crate::app) fn import_files(
        &mut self,
        scope: Scope,
        paths: impl IntoIterator<Item = PathBuf, IntoIter: 'static>,
        cx: &mut Context<Self>,
    ) {
        let images = paths.into_iter().map(|path| {
            let title = path
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("Image")
                .to_owned();
            (title, Source::File(path))
        });
        self.prepare_images(scope, images, cx);
    }

    fn import_image(&mut self, scope: Scope, title: &str, bytes: &[u8], cx: &mut Context<Self>) {
        self.prepare_images(
            scope,
            std::iter::once((title.to_owned(), Source::Clipboard(bytes.to_vec()))),
            cx,
        );
    }

    fn prepare_images(
        &mut self,
        scope: Scope,
        images: impl Iterator<Item = (String, Source)> + 'static,
        cx: &mut Context<Self>,
    ) {
        let importer = match self.tree.browser.image_importer() {
            Ok(importer) => importer,
            Err(error) => {
                self.notice(error.to_string());
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            for (title, source) in images {
                let importer = importer.clone();
                let prepared = cx
                    .background_spawn(async move {
                        match source {
                            Source::File(path) => importer.from_file(&path),
                            Source::Clipboard(bytes) => importer.prepare(&bytes),
                        }
                    })
                    .await;
                if this
                    .update(cx, |s, cx| {
                        let result = prepared.and_then(|image| {
                            s.tree.browser.insert_image(scope.target(), &title, image)
                        });
                        s.open_created(scope, result, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn open_created(&mut self, scope: Scope, id: Result<VisitId>, cx: &mut Context<Self>) {
        let id = match id.and_then(|id| self.refresh().map(|_| id)) {
            Ok(id) => id,
            Err(error) => {
                self.notice(error.to_string());
                cx.notify();
                return;
            }
        };
        let session = match scope {
            Scope::NewSession => Some(SessionTarget::Create),
            Scope::InSession(tree) => Some(SessionTarget::Join(tree)),
            Scope::Pane(_) | Scope::Third(_) | Scope::Reference(_) => {
                return self.choose_in(scope, Act::Select(id), cx);
            }
            _ => None,
        };
        self.navigate_to(Act::Select(id), None, session, cx);
    }

    pub(in crate::app) fn native_pane(&mut self, id: VisitId, cx: &mut Context<Self>) -> Div {
        let pane = stack()
            .flex_1()
            .overflow_hidden()
            .capture_any_mouse_down(cx.listener(move |s, _, _, cx| s.focus_native(id, cx)));
        let content = match tab_kind(&self.forest.visit(id).unwrap().url) {
            TabKind::Note => self.note_pane(id, cx),
            TabKind::Image => self.image_pane(id, cx),
            TabKind::Web => unreachable!(),
        };
        pane.child(
            content
                .unwrap_or_else(|e| stack().p_4().child(e.to_string()))
                .id(format!("local-{id}")),
        )
    }

    fn image_pane(&mut self, id: VisitId, cx: &mut Context<Self>) -> Result<Div> {
        let c = colors(cx);
        let mut image = self.tree.browser.image_tab(id)?;
        if image.original.is_none() && self.native.requested.insert(id) {
            self.request_original(id);
            image = self.tree.browser.image_tab(id)?;
        }
        let keep = image.keep;
        let zoom = self.native.zoom.get(&id).copied().unwrap_or_default();
        let mut view = stack().id("photo").flex_1().overflow_scroll();
        if let Some(path) = image.original.as_ref().or(image.preview.as_ref()) {
            let scale = gpui::relative(1.5_f32.powi(zoom));
            view = view
                .when(zoom <= 0, |v| v.items_center().justify_center())
                .child(
                    img(path.clone())
                        .w(scale)
                        .h(scale)
                        .flex_shrink_0()
                        .object_fit(ObjectFit::Contain),
                );
        } else {
            view = view
                .items_center()
                .justify_center()
                .gap_2()
                .child(icon("image", 46., c.muted))
                .child("No preview available");
        }
        let tools = row()
            .w_full()
            .flex_shrink_0()
            .flex_wrap()
            .gap_2()
            .p_2()
            .border_t_1()
            .border_color(rgb(c.border))
            .text_color(rgb(c.muted))
            .children(
                [
                    ("−", (zoom - 1).max(-2)),
                    ("Fit", 0),
                    ("+", (zoom + 1).min(5)),
                ]
                .map(|(name, level)| {
                    button(name, cx, move |s, cx| {
                        s.native.zoom.insert(id, level);
                        cx.notify();
                    })
                    .h(px(28.))
                    .px_2()
                    .child(name)
                }),
            )
            .child(
                button("keep", cx, move |s, cx| {
                    match s.tree.browser.keep_image(id, !keep) {
                        Err(e) => s.notice(e.to_string()),
                        Ok(()) if !keep => s.request_original(id),
                        Ok(()) => s.replication.poke(),
                    }
                    cx.notify();
                })
                .h(px(28.))
                .px_2()
                .when(keep, |b| b.bg(rgb(c.active)).text_color(rgb(c.ink)))
                .child(icon("pinned", 15., if keep { c.ink } else { c.muted }))
                .child(if keep { "Kept offline" } else { "Keep offline" }),
            )
            .when(image.original.is_none(), |t| {
                t.child(
                    button("get-original", cx, move |s, cx| {
                        s.request_original(id);
                        cx.notify();
                    })
                    .px_2()
                    .h(px(28.))
                    .text_color(rgb(c.ink))
                    .child("Get original"),
                )
            })
            .child(label(image.status).text_size(px(12.)));
        Ok(stack().flex_1().child(view).child(tools))
    }

    fn request_original(&mut self, id: VisitId) {
        if let Err(e) = self.tree.browser.request_image(id) {
            self.notice(e.to_string());
        } else {
            self.replication.poke();
        }
    }
}

fn image_bytes(item: &ClipboardItem) -> Option<&[u8]> {
    item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(image.bytes.as_slice()),
        _ => None,
    })
}
