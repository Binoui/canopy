use super::*;
use canopy_desktop::page::DragOutcome;

#[derive(Clone, Default)]
pub(super) struct WebTarget {
    owner: gpui::WindowId,
    bounds: Bounds<Pixels>,
    scale: f32,
    window_size: gpui::Size<Pixels>,
    hitbox: std::rc::Rc<std::cell::RefCell<Option<gpui::Hitbox>>>,
}

impl WebTarget {
    fn contains(&self, position: Point<Pixels>, window: &Window) -> bool {
        self.owner == window.window_handle().window_id()
            && self.scale == window.scale_factor()
            && self.window_size == window.viewport_size()
            && self.bounds.contains(&position)
            && self
                .hitbox
                .borrow()
                .as_ref()
                .is_some_and(|h| h.is_hovered_at(position, window))
    }
}

pub(in crate::app) struct WebDrag {
    pub(in crate::app) document: u32,
    id: u32,
    target: WebTarget,
    generation: u64,
    phase: Phase,
}

enum Phase {
    Pressed,
    Dragging(Option<Url>),
    Released {
        link: Option<Url>,
        edge: Option<Placement>,
        position: Point<Pixels>,
    },
    Preparing(Point<Pixels>),
    Files {
        position: Point<Pixels>,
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

    fn start(&mut self, url: Option<Url>) {
        match &mut self.phase {
            Phase::Pressed => self.phase = Phase::Dragging(url),
            Phase::Released { link, .. } if link.is_none() => *link = url,
            _ => {}
        }
    }

    fn edge(&self) -> bool {
        matches!(
            self.phase,
            Phase::Released {
                link: Some(_),
                edge: Some(_),
                ..
            }
        )
    }

    pub(in crate::app) fn files_for(&self, document: u32) -> bool {
        self.document == document && matches!(self.phase, Phase::Preparing(_) | Phase::Files { .. })
    }

    fn matches(&self, document: u32, id: u32) -> bool {
        self.document == document && self.id == id
    }

    fn finish(
        active: &mut Option<Self>,
        document: u32,
        id: u32,
        outcome: DragOutcome,
    ) -> Option<Self> {
        let drag = active.take_if(|d| d.matches(document, id))?;
        (outcome == DragOutcome::Rejected).then_some(drag)
    }
}

impl Shell {
    pub(in crate::app) fn cancel_web_drag(&mut self) -> bool {
        let Some(drag) = self.web_drag.take() else {
            return false;
        };
        if !matches!(drag.phase, Phase::Preparing(_)) && drag.generation == self.page.generation {
            self.page
                .send(format!("pointer {} cancel {}", drag.document, drag.id));
        }
        true
    }

    pub(super) fn press_web_page(&mut self, document: u32, target: WebTarget) -> u32 {
        self.cancel_web_drag();
        self.next_request += 1;
        self.web_drag = Some(WebDrag {
            document,
            id: self.next_request,
            generation: self.page.generation,
            target,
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
        {
            drag.start(link);
        }
    }

    pub(super) fn release_web_page(
        &mut self,
        document: u32,
        edge: Option<Placement>,
        position: Point<Pixels>,
        window: &mut Window,
    ) -> Option<(u32, bool)> {
        self.check_web_drag();
        let mut drag = self.web_drag.take_if(|d| d.held(document))?;
        let id = drag.id;
        let link = match drag.phase {
            Phase::Dragging(link) => link,
            _ => None,
        };
        drag.phase = Phase::Released {
            link,
            edge,
            position,
        };
        let reserved = drag.edge() && drag.target.contains(position, window);
        self.web_drag = Some(drag);
        Some((id, reserved))
    }

    fn visible_drop(&self, drag: &WebDrag, window: &Window, cx: &mut Context<Self>) -> bool {
        let position = match drag.phase {
            Phase::Preparing(position)
            | Phase::Released { position, .. }
            | Phase::Files { position, .. } => position,
            _ => return false,
        };
        let owner = self.document_window(drag.document);
        if self.page.generation != drag.generation
            || self.page_input() != Some(drag.document)
            || !self.web_target(drag.document, owner)
        {
            return false;
        }
        if owner == window.window_handle() {
            drag.target.contains(position, window)
        } else {
            owner
                .update(cx, |_, w, _| drag.target.contains(position, w))
                .unwrap_or(false)
        }
    }

    pub(in crate::app) fn confirm_web_drag(
        &mut self,
        document: u32,
        id: u32,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.web_drag.as_ref().filter(|d| d.matches(document, id)) else {
            return;
        };
        if !self.visible_drop(drag, window, cx) {
            self.cancel_web_drag();
            return;
        }
        let action = if drag.edge() { "edge" } else { "commit" };
        self.page.send(format!("pointer {document} {action} {id}"));
    }

    pub(in crate::app) fn end_web_drag(
        &mut self,
        document: u32,
        id: u32,
        outcome: DragOutcome,
        files: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let unused_files =
            files && matches!(outcome, DragOutcome::Rejected | DragOutcome::Cancelled);
        let fallback = WebDrag::finish(&mut self.web_drag, document, id, outcome)
            .filter(|drag| drag.files_for(document) == files && self.visible_drop(drag, window, cx))
            .map(|drag| drag.phase);
        if unused_files {
            let Some(uploads) = self.page.run().and_then(|run| run.uploads.as_ref()) else {
                return;
            };
            let Some(Phase::Files { copies, .. }) = fallback else {
                return uploads.discard_drop(document, id);
            };
            match uploads.withdraw_drop(document, id, copies) {
                Ok(snapshot) => self.import_files(self.focused_scope(), snapshot, cx),
                Err(error) => {
                    uploads.discard_drop(document, id);
                    self.notice(format!("Could not open files. {error}"));
                }
            }
            return;
        }
        let Some(fallback) = fallback else { return };
        if let Phase::Released {
            link: Some(url),
            edge,
            ..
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

    pub(in crate::app) fn drop_blocked(&self) -> bool {
        self.shutting_down
            || (self.mode.overlay() && self.mode.launch_scope().is_none())
            || self.popup.is_some()
            || self.auth.is_some()
            || self.menu.is_some()
            || self.panes.menu.is_some()
            || self.widget.is_some()
            || self.login_panel.is_some()
            || self.permissions.prompting()
            || self.shares.asking().is_some()
            || self.form_question().is_some()
            || !self.dialogs.is_empty()
    }

    pub(in crate::app) fn check_web_drag(&mut self) {
        let Some(drag) = &self.web_drag else { return };
        let pressed = matches!(drag.phase, Phase::Pressed);
        let blocked = if pressed {
            self.popup.is_some()
        } else {
            self.drop_blocked()
        };
        if blocked
            || self.page.generation != drag.generation
            || self.input_document(pressed) != Some(drag.document)
        {
            self.cancel_web_drag();
        }
    }

    fn web_target(&self, document: u32, owner: AnyWindowHandle) -> bool {
        matches!(self.mode, Mode::Read)
            && !self.drop_blocked()
            && self.frame_for(document).is_some()
            && self.auth_window(AuthOwner::Document(document)) == Some(owner)
    }

    pub(super) fn drop_on_page(
        &mut self,
        document: u32,
        target: WebTarget,
        local: (f32, f32),
        files: &gpui::ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = window.window_handle();
        let position = window.mouse_position();
        if !self.take_file_drop(window, cx)
            || self.is_private()
            || files.paths().is_empty()
            || self.drop_blocked()
            || !self.viewing(document)
            || self.map_covers(document)
            || self.document_window(document) != owner
            || self.frame_for(document).is_none()
            || !target.contains(position, window)
        {
            return;
        }
        if !self.web_target(document, owner)
            || !self.focus_document(document, cx)
            || self.page_input() != Some(document)
        {
            self.import_dropped_images(files, cx);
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
            target,
            generation,
            phase: Phase::Preparing(position),
        });
        cx.spawn_in(window, async move |this, cx| {
            let selection = selection.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                let Some(drag) = shell
                    .web_drag
                    .as_ref()
                    .filter(|d| d.matches(document, id) && matches!(d.phase, Phase::Preparing(_)))
                else {
                    return;
                };
                if !shell.visible_drop(drag, window, cx) {
                    shell.cancel_web_drag();
                    return;
                }
                let Some(uploads) = shell.page.run().and_then(|run| run.uploads.as_ref()) else {
                    shell.web_drag = None;
                    return;
                };
                match selection.and_then(|files| uploads.publish_drop(document, id, files)) {
                    Ok((json, copies)) => {
                        let (x, y) = local;
                        if let Some(drag) = &mut shell.web_drag {
                            drag.phase = Phase::Files { position, copies };
                        }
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

    pub(super) fn web_drag_target(
        &mut self,
        document: u32,
        bounds: Bounds<Pixels>,
        window: &Window,
    ) -> WebTarget {
        let owner = window.window_handle().window_id();
        let scale = window.scale_factor();
        let window_size = window.viewport_size();
        if let Some(drag) = &self.web_drag
            && drag.document == document
        {
            if drag.target.owner == owner
                && drag.target.bounds == bounds
                && drag.target.scale == scale
                && drag.target.window_size == window_size
            {
                return drag.target.clone();
            }
            self.cancel_web_drag();
        }
        WebTarget {
            owner,
            bounds,
            scale,
            window_size,
            ..Default::default()
        }
    }

    pub(super) fn watch_web_drag(
        &self,
        doc: u32,
        target: WebTarget,
        cx: &Context<Self>,
    ) -> gpui::Canvas<gpui::Hitbox> {
        let held = self.web_drag.as_ref().is_some_and(|d| d.held(doc));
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
                target.hitbox.replace(Some(hitbox.clone()));
                if !held {
                    return;
                }
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase.capture() && (e.pressed_button.is_none() || !hitbox.is_hovered(window))
                    {
                        leave(e, window, cx);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_before_start_still_reserves_only_link_edges() {
        let mut drag = WebDrag {
            document: 9,
            id: 21,
            generation: 1,
            target: WebTarget::default(),
            phase: Phase::Released {
                link: None,
                edge: Some(Placement::Left),
                position: Point::default(),
            },
        };
        assert!(!drag.edge());
        drag.start(Some(Url::parse("https://example.org/").unwrap()));
        assert!(drag.edge());
        assert!(!drag.held(9));
    }

    #[test]
    fn only_a_matching_rejection_allows_one_shell_action() {
        let released = || {
            Some(WebDrag {
                document: 9,
                id: 21,
                target: WebTarget::default(),
                generation: 1,
                phase: Phase::Released {
                    link: Some(Url::parse("https://example.org/").unwrap()),
                    edge: Some(Placement::Right),
                    position: Point::default(),
                },
            })
        };
        let mut active = released();
        assert!(WebDrag::finish(&mut active, 8, 21, DragOutcome::Rejected).is_none());
        assert!(WebDrag::finish(&mut active, 9, 20, DragOutcome::Rejected).is_none());
        assert!(matches!(
            WebDrag::finish(&mut active, 9, 21, DragOutcome::Rejected).map(|d| d.phase),
            Some(Phase::Released {
                link: Some(_),
                edge: Some(Placement::Right),
                ..
            })
        ));
        assert!(WebDrag::finish(&mut active, 9, 21, DragOutcome::Rejected).is_none());
        for outcome in [
            DragOutcome::Dropped,
            DragOutcome::Unconfirmed,
            DragOutcome::Cancelled,
        ] {
            let mut active = released();
            assert!(WebDrag::finish(&mut active, 9, 21, outcome).is_none());
            assert!(WebDrag::finish(&mut active, 9, 21, DragOutcome::Rejected).is_none());
        }
    }
}
