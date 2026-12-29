use super::*;
use canopy_desktop::page::DragOutcome;

pub(in crate::app) struct WebDrag {
    pub(in crate::app) document: u32,
    id: u32,
    phase: Phase,
}

enum Phase {
    Pressed,
    Dragging(Option<Url>),
    Released {
        link: Option<Url>,
        edge: Option<Placement>,
    },
    Files {
        bounds: Bounds<Pixels>,
        copies: Vec<PathBuf>,
    },
}

impl WebDrag {
    pub(super) fn held(&self, document: u32) -> bool {
        self.document == document && matches!(self.phase, Phase::Pressed | Phase::Dragging(_))
    }

    pub(super) fn link(&self, document: u32) -> bool {
        self.document == document && matches!(self.phase, Phase::Dragging(Some(_)))
    }

    pub(super) fn moved_target(&self, document: u32, current: Bounds<Pixels>) -> bool {
        self.document == document
            && matches!(self.phase, Phase::Files { bounds, .. } if bounds != current)
    }

    pub(in crate::app) fn files_for(&self, document: u32) -> bool {
        self.document == document && matches!(self.phase, Phase::Files { .. })
    }

    fn matches(&self, document: u32, id: u32) -> bool {
        self.document == document && self.id == id
    }

    fn finish(
        active: &mut Option<Self>,
        document: u32,
        id: u32,
        outcome: DragOutcome,
    ) -> Option<Phase> {
        let drag = active.take_if(|d| d.matches(document, id))?;
        (outcome == DragOutcome::Rejected).then_some(drag.phase)
    }
}

impl Shell {
    pub(in crate::app) fn cancel_web_drag(&mut self) -> bool {
        let Some(drag) = self.web_drag.take() else {
            return false;
        };
        self.page
            .send(format!("pointer {} cancel {}", drag.document, drag.id));
        true
    }

    pub(super) fn press_web_page(&mut self, document: u32) -> u32 {
        self.cancel_web_drag();
        self.next_request += 1;
        self.web_drag = Some(WebDrag {
            document,
            id: self.next_request,
            phase: Phase::Pressed,
        });
        self.next_request
    }

    pub(in crate::app) fn start_web_drag(&mut self, document: u32, id: u32, url: Option<String>) {
        let link = url
            .filter(|_| self.panes.enabled && self.fullscreen_document().is_none())
            .and_then(|url| canopy::address::web_url(&url).ok());
        if let Some(drag) = &mut self.web_drag
            && drag.matches(document, id)
            && matches!(drag.phase, Phase::Pressed)
        {
            drag.phase = Phase::Dragging(link);
        }
    }

    pub(super) fn release_web_page(
        &mut self,
        document: u32,
        edge: Option<Placement>,
    ) -> Option<u32> {
        let mut drag = self.web_drag.take_if(|d| d.held(document))?;
        let id = drag.id;
        if self.page_input() != Some(document) || self.popup.is_some() {
            self.page.send(format!("pointer {document} cancel {id}"));
            return None;
        }
        if let Phase::Dragging(link) = drag.phase {
            drag.phase = Phase::Released { link, edge };
            self.web_drag = Some(drag);
        }
        Some(id)
    }

    pub(in crate::app) fn end_web_drag(
        &mut self,
        document: u32,
        id: u32,
        outcome: DragOutcome,
        cx: &mut Context<Self>,
    ) {
        let Some(fallback) = WebDrag::finish(&mut self.web_drag, document, id, outcome) else {
            return;
        };
        if self.page_input() != Some(document) {
            return;
        }
        if let Phase::Files { copies, .. } = fallback {
            if self.file_target(document, self.document_window(document)) {
                self.import_files(self.focused_scope(), copies, cx);
            }
            return;
        }
        if let Phase::Released {
            link: Some(url),
            edge,
        } = fallback
            && self.panes.enabled
            && self.fullscreen_document().is_none()
            && let Some(parent) = self.focused_page().map(|v| v.id)
        {
            if let Some(side) = edge {
                self.place_link(parent, url, side, cx);
            } else {
                let owner = self.document_window(document).window_id();
                self.choose_placement(PlacementSource::Link { parent, url }, owner, cx);
            }
        }
    }

    fn file_target(&self, document: u32, owner: AnyWindowHandle) -> bool {
        !self.is_private()
            && matches!(self.mode, Mode::Read)
            && self.popup.is_none()
            && self.auth.is_none()
            && self.menu.is_none()
            && self.panes.menu.is_none()
            && self.widget.is_none()
            && self.form_question().is_none()
            && !self.dialogs.contains_key(&document)
            && self.frame_for(document).is_some()
            && self.auth_window(AuthOwner::Document(document)) == Some(owner)
    }

    pub(super) fn drop_on_page(
        &mut self,
        document: u32,
        bounds: Bounds<Pixels>,
        position: (f32, f32),
        files: &gpui::ExternalPaths,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let owner = window.window_handle();
        if files.paths().is_empty()
            || !bounds.contains(&window.mouse_position())
            || !self.file_target(document, owner)
            || !self.focus_document(document, cx)
            || self.page_input() != Some(document)
        {
            return;
        }
        self.cancel_web_drag();
        let generation = self.page.generation;
        let Some(uploads) = self.page.run().and_then(|run| run.uploads.as_ref()) else {
            return;
        };
        let selection = cx.background_spawn(uploads.prepare_drop(files.paths().to_vec()));
        self.next_request += 1;
        let id = self.next_request;
        self.web_drag = Some(WebDrag {
            document,
            id,
            phase: Phase::Files {
                bounds,
                copies: Vec::new(),
            },
        });
        cx.spawn(async move |this, cx| {
            let selection = selection.await;
            let _ = this.update(cx, |shell, cx| {
                if shell.page.generation != generation
                    || !shell
                        .web_drag
                        .as_ref()
                        .is_some_and(|d| d.matches(document, id))
                {
                    return;
                }
                if !shell.file_target(document, owner) || shell.page_input() != Some(document) {
                    shell.cancel_web_drag();
                    return;
                }
                let Some(uploads) = shell.page.run().and_then(|run| run.uploads.as_ref()) else {
                    return;
                };
                match selection.and_then(|files| uploads.publish_drop(document, id, files)) {
                    Ok((json, copies)) => {
                        let (x, y) = position;
                        shell.web_drag = Some(WebDrag {
                            document,
                            id,
                            phase: Phase::Files { bounds, copies },
                        });
                        shell
                            .page
                            .send(format!("drop {document} {id} {x:.0} {y:.0} {json}"));
                    }
                    Err(error) => {
                        shell.web_drag = None;
                        shell.notice(format!("Could not open files. {error}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn watch_web_drag(doc: u32, cx: &Context<Self>) -> gpui::Canvas<gpui::Hitbox> {
        let leave = cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
            if s.web_drag.as_ref().is_some_and(|d| d.held(doc)) {
                if e.pressed_button.is_none() {
                    s.cancel_web_drag();
                    cx.notify();
                } else if s.pointer.take().is_some() {
                    s.page.send(format!("pointer {doc} leave"));
                }
            }
        });
        gpui::canvas(
            |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase.capture() && (e.pressed_button.is_none() || !hitbox.is_hovered(window))
                    {
                        leave(e, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_matching_rejection_allows_one_shell_action() {
        let released = || {
            Some(WebDrag {
                document: 9,
                id: 21,
                phase: Phase::Released {
                    link: Some(Url::parse("https://example.org/").unwrap()),
                    edge: Some(Placement::Right),
                },
            })
        };
        let mut active = released();
        assert!(WebDrag::finish(&mut active, 8, 21, DragOutcome::Rejected).is_none());
        assert!(WebDrag::finish(&mut active, 9, 20, DragOutcome::Rejected).is_none());
        assert!(matches!(
            WebDrag::finish(&mut active, 9, 21, DragOutcome::Rejected),
            Some(Phase::Released {
                link: Some(_),
                edge: Some(Placement::Right)
            })
        ));
        assert!(WebDrag::finish(&mut active, 9, 21, DragOutcome::Rejected).is_none());
        for outcome in [DragOutcome::Dropped, DragOutcome::Cancelled] {
            let mut active = released();
            assert!(WebDrag::finish(&mut active, 9, 21, outcome).is_none());
            assert!(WebDrag::finish(&mut active, 9, 21, DragOutcome::Rejected).is_none());
        }
    }
}
