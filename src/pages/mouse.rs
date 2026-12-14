// Adapted from wry 0.57.2. Copyright Tauri Programme within The Commons Conservancy.
// SPDX-License-Identifier: Apache-2.0 OR MIT
// WebKitGTK does not deliver back/forward mouse buttons to page JavaScript.
use std::{cell::RefCell, rc::Rc};

use gtk::{
    gdk::{EventButton, EventMask, ModifierType},
    prelude::*,
};

use crate::{
    browser::VisitId,
    pages::{
        engine::{EngineView, World},
        PageEvent, Pages, PaneTarget,
    },
};
use url::Url;

// GTK can route a page drag to the chrome even over its transparent content area.
pub(super) fn link_drag(
    pages: &Pages,
    view: &gtk::Widget,
    drag: &gdk::DragContext,
    parent: VisitId,
    link: Option<Url>,
) {
    let Some(chrome) = pages.chrome.borrow().as_ref().and_then(|w| w.upgrade()) else {
        return;
    };
    let source = view.downgrade();
    let target_at = move |chrome: &gtk::Widget, context: &gdk::DragContext, x, y| {
        let view = source.upgrade()?;
        if context.drag_get_source_widget().as_ref() != Some(&view) {
            return None;
        }
        let target = chrome
            .translate_coordinates(&view, x, y)
            .and_then(|(x, y)| PaneTarget::at_edge(&view, x, y));
        Some(target)
    };
    let motion_target = target_at.clone();
    let has_link = link.is_some();
    let motion = chrome.connect_drag_motion(move |chrome, context, x, y, time| {
        let Some(target) = motion_target(chrome, context, x, y) else {
            return false;
        };
        let action = if has_link && target.is_some() {
            gdk::DragAction::COPY
        } else {
            gdk::DragAction::empty()
        };
        context.drag_status(action, time);
        true
    });
    let owner = pages.me.clone();
    let drop = chrome.connect_drag_drop(move |chrome, context, x, y, time| {
        let Some(target) = target_at(chrome, context, x, y) else {
            return false;
        };
        if let (Some(pages), Some(target), Some(url)) = (owner.upgrade(), target, &link) {
            context.drag_finish(true, false, time);
            if let Err(error) = pages.open_link_beside(parent, url.clone(), target) {
                pages.receive(PageEvent::Error(error.to_string()));
            }
        } else {
            context.drag_finish(false, false, time);
        }
        true
    });
    let chrome = chrome.downgrade();
    drag.add_weak_ref_notify_local(move || {
        if let Some(chrome) = chrome.upgrade() {
            chrome.disconnect(motion);
            chrome.disconnect(drop);
        }
    });
}

/// `webview` is `view`'s widget, whose GTK button events this hears.
pub(super) fn setup(
    webview: &gtk::Widget,
    view: std::rc::Weak<dyn EngineView>,
    pages: std::rc::Weak<super::super::Pages>,
) -> Vec<glib::SignalHandlerId> {
    webview.add_events(EventMask::BUTTON1_MOTION_MASK | EventMask::BUTTON_PRESS_MASK);

    let bf_state = BackForwardState(Rc::new(RefCell::new(0)));

    let bf_state_c = bf_state.clone();
    let press_view = view.clone();
    let press = webview.connect_button_press_event(move |_, event| {
        let mut inhibit = false;
        let webview = press_view.upgrade();
        match event.button() {
            8 => {
                inhibit = true;
                bf_state_c.set(BACK);
                if let Some(webview) = webview {
                    webview.evaluate(
                        &create_js_mouse_event(&*webview, event, true, &bf_state_c),
                        World::Page,
                        None,
                        None,
                    );
                }
            }
            9 => {
                inhibit = true;
                bf_state_c.set(FORWARD);
                if let Some(webview) = webview {
                    webview.evaluate(
                        &create_js_mouse_event(&*webview, event, true, &bf_state_c),
                        World::Page,
                        None,
                        None,
                    );
                }
            }
            _ => {}
        }

        if inhibit {
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });

    let bf_state_c = bf_state.clone();
    let release = webview.connect_button_release_event(move |_, event| {
        let mut inhibit = false;
        let webview = view.upgrade();
        match event.button() {
            8 => {
                inhibit = true;
                bf_state_c.remove(BACK);
                let pages = pages.clone();
                let Some(webview) = webview else {
                    return gtk::glib::Propagation::Stop;
                };
                webview.evaluate(
                    &create_js_mouse_event(&*webview, event, false, &bf_state_c),
                    World::Page,
                    None,
                    Some(Box::new(move |result| {
                        if result.is_ok_and(|value| value.as_str() == "true") {
                            if let Some(pages) = pages.upgrade() {
                                if let Err(error) = pages.go(super::super::Go::Parent) {
                                    pages
                                        .receive(super::super::PageEvent::Error(error.to_string()));
                                }
                            }
                        }
                    })),
                );
            }
            9 => {
                inhibit = true;
                bf_state_c.remove(FORWARD);
                let pages = pages.clone();
                let Some(webview) = webview else {
                    return gtk::glib::Propagation::Stop;
                };
                webview.evaluate(
                    &create_js_mouse_event(&*webview, event, false, &bf_state_c),
                    World::Page,
                    None,
                    Some(Box::new(move |result| {
                        if result.is_ok_and(|value| value.as_str() == "true") {
                            if let Some(pages) = pages.upgrade() {
                                if let Err(error) = pages.go(super::super::Go::Forward) {
                                    pages
                                        .receive(super::super::PageEvent::Error(error.to_string()));
                                }
                            }
                        }
                    })),
                );
            }
            _ => {}
        }
        if inhibit {
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });
    vec![press, release]
}

fn create_js_mouse_event(
    webview: &dyn EngineView,
    event: &EventButton,
    pressed: bool,
    state: &BackForwardState,
) -> String {
    let event_name = if pressed { "mousedown" } else { "mouseup" };
    let button = if event.button() == 8 { 3 } else { 4 };
    // The page's own coordinates: CSS pixels. A page zoom scales CSS pixels
    // against the widget's, so a point read off the widget alone can stand
    // past the page's edge, where `elementFromPoint` finds nothing. Canopy's zoom always
    // scales the whole page, never the text alone.
    let zoom = match webview.zoom() {
        zoom if zoom > 0.0 => zoom,
        _ => 1.0,
    };
    let (x, y) = event.position();
    let (x, y) = (x / zoom, y / zoom);
    let modifers_state = event.state();
    let mut buttons = 0;
    if modifers_state.contains(ModifierType::BUTTON1_MASK) {
        buttons += 1;
    }
    if modifers_state.contains(ModifierType::BUTTON3_MASK) {
        buttons += 2;
    }
    if modifers_state.contains(ModifierType::BUTTON2_MASK) {
        buttons += 4;
    }
    if state.has(BACK) {
        buttons += 8;
    }
    if state.has(FORWARD) {
        buttons += 16;
    }
    format!(
        r#"(() => {{
        const el = document.elementFromPoint({x},{y}) ?? document.documentElement;
        const ev = new MouseEvent('{event_name}', {{
          view: window,
          button: {button},
          buttons: {buttons},
          x: {x},
          y: {y},
          bubbles: true,
          detail: {detail},
          cancelBubble: false,
          cancelable: true,
          clientX: {x},
          clientY: {y},
          composed: true,
          layerX: {x},
          layerY: {y},
          pageX: {x},
          pageY: {y},
          screenX: window.screenX + {x},
          screenY: window.screenY + {y},
          ctrlKey: {ctrl_key},
          metaKey: {meta_key},
          shiftKey: {shift_key},
          altKey: {alt_key},
        }});
        el.dispatchEvent(ev)
        return !ev.defaultPrevented;
      }})()"#,
        event_name = event_name,
        x = x,
        y = y,
        detail = event.click_count().unwrap_or(1),
        ctrl_key = modifers_state.contains(ModifierType::CONTROL_MASK),
        alt_key = modifers_state.contains(ModifierType::MOD1_MASK),
        shift_key = modifers_state.contains(ModifierType::SHIFT_MASK),
        meta_key = modifers_state.contains(ModifierType::SUPER_MASK),
        button = button,
        buttons = buttons,
    )
}

const BACK: u8 = 0b01;
const FORWARD: u8 = 0b10;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct BackForwardState(Rc<RefCell<u8>>);

impl BackForwardState {
    fn set(&self, button: u8) {
        *self.0.borrow_mut() |= button
    }

    fn remove(&self, button: u8) {
        *self.0.borrow_mut() &= !button
    }

    fn has(&self, button: u8) -> bool {
        let state = *self.0.borrow();
        state & !button != state
    }
}
