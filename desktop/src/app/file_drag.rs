use super::*;
use gpui::{
    CursorStyle::{self, DragCopy, OperationNotAllowed},
    DragMoveEvent, ExternalPaths, FileDropEvent, WindowId,
};

#[derive(Clone, Copy, PartialEq)]
struct Destination {
    window: WindowId,
    position: Point<Pixels>,
    generation: u64,
    documents: [Option<u32>; 3],
}

#[derive(Default)]
enum FileDrag {
    #[default]
    Idle,
    Entered(Destination),
    Moved(Destination),
    Released(Destination),
}

impl gpui::Global for FileDrag {}

impl FileDrag {
    fn moved(&mut self, cursor: Option<CursorStyle>, at: Destination) -> CursorStyle {
        *self = match (cursor, &*self) {
            (None, _) => Self::Entered(at),
            (Some(style @ OperationNotAllowed), Self::Entered(last))
            | (Some(style @ DragCopy), Self::Moved(last))
                if last.window == at.window =>
            {
                if last.position == at.position {
                    return style;
                }
                Self::Moved(at)
            }
            _ => Self::Idle,
        };
        if matches!(self, Self::Moved(_)) {
            DragCopy
        } else {
            OperationNotAllowed
        }
    }

    fn release(&mut self, cursor: Option<CursorStyle>, window: WindowId, event: &MouseUpEvent) {
        *self = match *self {
            Self::Moved(at)
                if cursor == Some(DragCopy)
                    && event.button == MouseButton::Left
                    && at.window == window
                    && at.position == event.position =>
            {
                Self::Released(at)
            }
            _ => Self::Idle,
        };
    }

    fn take(&mut self, at: Destination) -> bool {
        matches!(std::mem::take(self), Self::Released(target) if target == at)
    }
}

pub(super) fn watch_release() -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        |_, _, window, _| {
            window.on_mouse_event(|event: &MouseUpEvent, phase, window, cx| {
                if phase.capture() && cx.has_active_drag() {
                    let cursor = cx.active_drag_cursor_style();
                    let drag = cx.default_global::<FileDrag>();
                    drag.release(cursor, window.window_handle().window_id(), event);
                    if matches!(drag, FileDrag::Released(_)) {
                        cx.defer(|cx| {
                            let drag = cx.default_global::<FileDrag>();
                            if matches!(drag, FileDrag::Released(_)) {
                                *drag = FileDrag::Idle;
                            }
                        });
                    } else if matches!(cursor, Some(OperationNotAllowed | DragCopy)) {
                        cx.stop_active_drag(window);
                        cx.stop_propagation();
                    }
                }
            });
            window.on_mouse_event(|event: &FileDropEvent, phase, _, cx| {
                if phase.capture() && matches!(event, FileDropEvent::Exited | FileDropEvent::Ended)
                {
                    *cx.default_global::<FileDrag>() = FileDrag::Idle;
                }
            });
        },
    )
    .absolute()
}

impl Shell {
    fn file_destination(&self, window: &Window) -> Destination {
        Destination {
            window: window.window_handle().window_id(),
            position: window.mouse_position(),
            generation: self.page.generation,
            documents: [self.document, self.panes.other.doc, self.reference_doc()],
        }
    }

    pub(super) fn move_files(
        &mut self,
        drag: &DragMoveEvent<ExternalPaths>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.last_input_was_keyboard() {
            let mut movement = drag.event.clone();
            movement.modifiers = window.modifiers();
            window.dispatch_event(gpui::PlatformInput::MouseMove(movement), cx);
        }
        if cx.compositor_name() == "Wayland" {
            let cursor = cx.active_drag_cursor_style();
            let state = cx.default_global::<FileDrag>();
            let next = if drag.event.dragging() && !self.is_private() && !self.drop_blocked() {
                state.moved(cursor, self.file_destination(window))
            } else {
                *state = FileDrag::Idle;
                OperationNotAllowed
            };
            cx.set_active_drag_cursor_style(next, window);
        }
    }

    pub(super) fn take_file_drop(&self, window: &Window, cx: &mut App) -> bool {
        cx.compositor_name() != "Wayland"
            || cx
                .default_global::<FileDrag>()
                .take(self.file_destination(window))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn destination(x: f32) -> Destination {
        Destination {
            window: WindowId::from(1),
            position: gpui::point(px(x), px(180.)),
            generation: 1,
            documents: [Some(1), Some(2), None],
        }
    }

    fn submit(drag: &mut FileDrag, cursor: Option<CursorStyle>, at: Destination) {
        let event = MouseUpEvent {
            button: MouseButton::Left,
            position: at.position,
            ..Default::default()
        };
        drag.release(cursor, at.window, &event);
    }

    #[test]
    fn late_list_cannot_drop_at_entry_and_a_retry_uses_the_last_motion_once() {
        let mut drag = FileDrag::default();
        let entry = destination(1040.);
        let left = destination(550.);
        let cursor = drag.moved(None, entry);
        let cursor = drag.moved(Some(cursor), entry);
        submit(&mut drag, Some(cursor), entry);
        assert!(!drag.take(entry));

        let cursor = drag.moved(None, entry);
        let cursor = drag.moved(Some(cursor), destination(900.));
        let cursor = drag.moved(Some(cursor), left);
        submit(&mut drag, Some(cursor), left);
        assert!(drag.take(left));
        assert!(!drag.take(left));
    }

    #[test]
    fn reentry_does_not_inherit_motion_from_a_cancelled_offer() {
        let mut drag = FileDrag::default();
        let entry = destination(1040.);
        let cursor = drag.moved(None, entry);
        drag.moved(Some(cursor), destination(550.));
        let cursor = drag.moved(None, entry);
        submit(&mut drag, Some(cursor), entry);
        assert!(!drag.take(entry));
    }

    #[test]
    fn movement_in_another_window_cannot_confirm_the_drop() {
        let mut drag = FileDrag::default();
        let entry = destination(1040.);
        let other = Destination {
            window: WindowId::from(2),
            ..destination(550.)
        };
        let cursor = drag.moved(None, entry);
        let cursor = drag.moved(Some(cursor), other);
        submit(&mut drag, Some(cursor), other);
        assert!(!drag.take(other));

        let cursor = drag.moved(None, other);
        let sidebar = Destination {
            position: gpui::point(px(100.), px(180.)),
            ..other
        };
        let cursor = drag.moved(Some(cursor), sidebar);
        submit(&mut drag, Some(cursor), sidebar);
        assert!(drag.take(sidebar));
    }

    #[test]
    fn duplicate_motion_cannot_retarget_a_replaced_document() {
        let mut drag = FileDrag::default();
        let at = destination(550.);
        let replaced = Destination {
            documents: [Some(3), Some(2), None],
            ..at
        };
        let cursor = drag.moved(None, destination(1040.));
        let cursor = drag.moved(Some(cursor), at);
        let cursor = drag.moved(Some(cursor), replaced);
        submit(&mut drag, Some(cursor), replaced);
        assert!(!drag.take(replaced));
    }

    #[test]
    fn changed_or_unobserved_destination_cannot_receive_files() {
        let at = destination(550.);
        for other in [
            destination(1040.),
            Destination {
                window: WindowId::from(2),
                ..at
            },
            Destination {
                generation: 2,
                ..at
            },
            Destination {
                documents: [Some(3), Some(2), None],
                ..at
            },
        ] {
            let mut drag = FileDrag::default();
            let cursor = drag.moved(None, destination(1040.));
            let cursor = drag.moved(Some(cursor), at);
            submit(&mut drag, Some(cursor), other);
            assert!(!drag.take(other));
            assert!(!drag.take(at));
        }

        let mut drag = FileDrag::default();
        let cursor = drag.moved(None, destination(1040.));
        drag.moved(Some(cursor), at);
        submit(&mut drag, None, at);
        assert!(!drag.take(at));
    }
}
