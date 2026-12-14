use std::{cell::RefCell, rc::Rc};

use gtk::{gdk, prelude::*};
use url::Url;
use webkit2gtk::{ContextMenuExt, ContextMenuItem, HitTestResultExt, WebView, WebViewExt};

use super::{emit, ObserverCell, ViewEvent};
use crate::{address::web_url, pages::PaneTarget};

#[derive(Default)]
struct Links {
    hovered: Option<Url>,
    pressed: Option<Url>,
    menu: Option<Url>,
}

pub(super) fn connect(
    view: &WebView,
    observer: &ObserverCell,
    mut register: impl FnMut(glib::SignalHandlerId),
) {
    let links = Rc::new(RefCell::new(Links::default()));
    let targets = links.clone();
    register(view.connect_uri_notify(move |_| {
        targets.take();
    }));
    let targets = links.clone();
    let cell = observer.clone();
    register(view.connect_context_menu(move |_, menu, _, hit| {
        let Some(url) = hit.link_uri().and_then(|uri| web_url(&uri).ok()) else {
            return false;
        };
        if !emit(&cell, ViewEvent::PageWindowsEnabled) {
            return false;
        }
        targets.borrow_mut().menu = Some(url);
        for (name, label, target) in [
            ("open-beside", "Open beside", PaneTarget::Beside),
            ("open-in-pop-out", "Open in pop-out", PaneTarget::Window),
        ] {
            let action = gio::SimpleAction::new(name, None);
            let targets = targets.clone();
            let cell = cell.clone();
            action.connect_activate(move |_, _| {
                let url = targets.borrow_mut().menu.take();
                if let Some(url) = url {
                    emit(&cell, ViewEvent::OpenLinkBeside { url, target });
                }
            });
            menu.append(&ContextMenuItem::from_gaction(&action, label, None));
        }
        false
    }));

    let targets = links.clone();
    register(view.connect_mouse_target_changed(move |_, hit, _| {
        targets.borrow_mut().hovered = hit
            .link_uri()
            .filter(|_| {
                !hit.context_is_image() && !hit.context_is_selection() && !hit.context_is_editable()
            })
            .and_then(|uri| web_url(&uri).ok());
    }));
    let targets = links.clone();
    register(view.connect_button_press_event(move |_, event| {
        let mut targets = targets.borrow_mut();
        targets.pressed = if event.button() == 1 && !event.is_send_event() {
            targets.hovered.clone()
        } else {
            None
        };
        glib::Propagation::Proceed
    }));

    let targets = links.clone();
    let cell = observer.clone();
    register(view.connect_drag_begin(move |_, drag| {
        if emit(&cell, ViewEvent::PageWindowsEnabled)
            && drag
                .list_targets()
                .contains(&gdk::Atom::intern("text/uri-list"))
        {
            let url = targets.borrow().pressed.clone();
            emit(
                &cell,
                ViewEvent::LinkDrag {
                    drag: drag.clone(),
                    url,
                },
            );
        }
    }));
    let cell = observer.clone();
    register(view.connect_drag_failed(move |view, drag, result| {
        let Some(url) = links.borrow_mut().pressed.take() else {
            return glib::Propagation::Proceed;
        };
        if result != gtk::DragResult::NoTarget
            || !emit(&cell, ViewEvent::PageWindowsEnabled)
            || !drag
                .list_targets()
                .contains(&gdk::Atom::intern("text/uri-list"))
        {
            return glib::Propagation::Proceed;
        }
        let Some(target) = drop_target(view, drag) else {
            return glib::Propagation::Proceed;
        };
        emit(&cell, ViewEvent::OpenLinkBeside { url, target }).into()
    }));
}

fn drop_target(view: &WebView, drag: &gdk::DragContext) -> Option<PaneTarget> {
    let top = view.toplevel()?;
    let window = top.window()?;
    let (_, x, y, _) = window.device_position(&drag.device());
    if !(0..window.width()).contains(&x) || !(0..window.height()).contains(&y) {
        return Some(PaneTarget::Window);
    }
    let (x, y) = top.translate_coordinates(view, x, y)?;
    PaneTarget::at_edge(view.upcast_ref(), x, y)
}
