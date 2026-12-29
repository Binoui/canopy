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
}

impl WebDrag {
    pub(super) fn held(&self, document: u32) -> bool {
        self.document == document && matches!(self.phase, Phase::Pressed | Phase::Dragging(_))
    }

    pub(super) fn link(&self, document: u32) -> bool {
        self.document == document && matches!(self.phase, Phase::Dragging(Some(_)))
    }

    fn matches(&self, document: u32, id: u32) -> bool {
        self.document == document && self.id == id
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
        let Some(drag) = self.web_drag.take_if(|d| d.matches(document, id)) else {
            return;
        };
        if outcome != DragOutcome::Rejected || self.page_input() != Some(document) {
            return;
        }
        if let Phase::Released {
            link: Some(url),
            edge,
        } = drag.phase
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

    pub(super) fn watch_web_drag(doc: u32, cx: &Context<Self>) -> gpui::Canvas<gpui::Hitbox> {
        let leave = cx.listener(move |s, _: &(), _, _| {
            if s.web_drag.as_ref().is_some_and(|d| d.held(doc)) && s.pointer.take().is_some() {
                s.page.send(format!("pointer {doc} leave"));
            }
        });
        gpui::canvas(
            |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                    if phase.capture() && !hitbox.is_hovered(window) {
                        leave(&(), window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}
