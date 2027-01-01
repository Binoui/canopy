use super::*;
use gpui::WindowId;

#[derive(Default)]
pub(in crate::app) struct FullscreenState {
    active: Option<ActiveFullscreen>,
    // X11 and Wayland acknowledge enter and exit asynchronously. Toggling before
    // acknowledgement can send the wrong Wayland request or drop a rapid re-enter.
    pending: HashMap<WindowId, Pending>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    Unfullscreen,
    Exiting { reenter: bool },
}

struct ActiveFullscreen {
    document: u32,
    window: WindowId,
    window_owned: bool,
    window_observed: bool,
}

#[derive(Debug, PartialEq)]
enum Action {
    None,
    Toggle,
    ExitPage(u32),
}

impl FullscreenState {
    fn enter(&mut self, document: u32, window: WindowId, already: bool) -> Action {
        let (window_owned, window_observed, action) = match self.pending.get_mut(&window) {
            Some(Pending::Unfullscreen) => {
                self.pending.remove(&window);
                (true, already, Action::None)
            }
            Some(Pending::Exiting { reenter }) => {
                if already {
                    *reenter = true;
                    (true, false, Action::None)
                } else {
                    self.pending.remove(&window);
                    (true, false, Action::Toggle)
                }
            }
            None => (
                !already,
                already,
                if already {
                    Action::None
                } else {
                    Action::Toggle
                },
            ),
        };
        self.active = Some(ActiveFullscreen {
            document,
            window,
            window_owned,
            window_observed,
        });
        action
    }

    fn leave(&mut self) -> Option<ActiveFullscreen> {
        let active = self.active.take()?;
        if active.window_owned {
            match self.pending.get_mut(&active.window) {
                Some(Pending::Exiting { reenter }) => *reenter = false,
                _ => {
                    self.pending.insert(active.window, Pending::Unfullscreen);
                }
            }
        }
        Some(active)
    }

    fn observe(&mut self, window: WindowId, fullscreen: bool) -> Action {
        if let Some(pending) = self.pending.get(&window).copied() {
            match (pending, fullscreen) {
                (Pending::Unfullscreen, true) => {
                    self.pending
                        .insert(window, Pending::Exiting { reenter: false });
                    return Action::Toggle;
                }
                (Pending::Exiting { reenter }, false) => {
                    self.pending.remove(&window);
                    if reenter && self.active.as_ref().is_some_and(|a| a.window == window) {
                        return Action::Toggle;
                    }
                    return Action::None;
                }
                (Pending::Exiting { .. }, true) => return Action::None,
                (Pending::Unfullscreen, false) => {}
            }
        }
        if let Some(active) = self.active.as_mut().filter(|a| a.window == window) {
            if fullscreen {
                active.window_observed = true;
            } else if active.window_observed {
                let document = active.document;
                self.active = None;
                return Action::ExitPage(document);
            }
        }
        Action::None
    }

    fn restore(&mut self, old: &ActiveFullscreen, fullscreen: bool) -> Action {
        if self.pending.get(&old.window) != Some(&Pending::Unfullscreen) {
            return Action::None;
        }
        if old.window_observed && !fullscreen {
            self.pending.remove(&old.window);
            return Action::None;
        }
        self.observe(old.window, fullscreen)
    }

    fn closed(&mut self, window: WindowId) -> Option<u32> {
        self.pending.remove(&window);
        self.active
            .take_if(|a| a.window == window)
            .map(|a| a.document)
    }
}

impl Shell {
    pub(in crate::app) fn fullscreen_document(&self) -> Option<u32> {
        self.fullscreen.active.as_ref().map(|a| a.document)
    }

    pub(in crate::app) fn fullscreen_in(&self, window: &Window) -> Option<u32> {
        self.fullscreen
            .active
            .as_ref()
            .filter(|a| a.window == window.window_handle().window_id())
            .map(|a| a.document)
    }

    pub(in crate::app) fn document_window(&self, document: u32) -> AnyWindowHandle {
        let detached = (self.has_window_reference() && self.reference_doc() == Some(document))
            || self.pair().is_some_and(|p| {
                p.detached && p.slots[1].and_then(|v| self.doc_for(v)) == Some(document)
            });
        self.panes
            .window
            .filter(|_| detached)
            .unwrap_or(self.main_window)
    }

    fn exit_page(&mut self, document: u32) {
        self.page.send(format!("exit-fullscreen {document}"));
    }

    pub(in crate::app) fn fullscreen_changed(
        &mut self,
        document: u32,
        fullscreen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !fullscreen {
            if self.fullscreen_document() == Some(document) {
                self.exit_fullscreen(false, cx);
            }
            return;
        }
        let target = self.document_window(document);
        if target == window.window_handle() {
            self.enter_fullscreen(document, window, cx);
        } else {
            // Helper events arrive on the main window, even for detached pages.
            let shell = cx.entity();
            cx.defer(move |cx| {
                let _ = target.update(cx, |_, win, cx| {
                    shell.update(cx, |s, cx| s.enter_fullscreen(document, win, cx));
                });
            });
        }
    }

    fn enter_fullscreen(&mut self, document: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.auth.is_some()
            || self.shares.pending().is_some()
            || self.passkey.is_some()
            || !self.viewing(document)
            || self.mode.overlay()
            || self.is_private()
            || self.map_covers(document)
            || self.popup.is_some()
            || self.document_window(document) != window.window_handle()
        {
            return self.exit_page(document);
        }
        if self.fullscreen_in(window) == Some(document) {
            return;
        }
        self.exit_fullscreen(true, cx);
        if self.reference_doc() == Some(document) {
            self.panes.float_box.collapsed = false;
        }
        if !self.focus_document(document, cx) {
            return self.exit_page(document);
        }
        self.mode = Mode::Read;
        self.map = None;
        self.menu = None;
        self.panes.menu = None;
        self.cancel_web_drag();
        self.login_panel = None;
        self.pending_page = None;
        self.end_reading();
        self.cancel_resize();
        self.panes.float_box.cancel();
        cx.stop_active_drag(window);
        let id = window.window_handle().window_id();
        if self.fullscreen.enter(document, id, window.is_fullscreen()) == Action::Toggle {
            window.toggle_fullscreen();
        }
        cx.notify();
    }

    pub(in crate::app) fn exit_fullscreen(&mut self, notify_cef: bool, cx: &mut Context<Self>) {
        let Some(old) = self.fullscreen.leave() else {
            return;
        };
        if notify_cef {
            self.exit_page(old.document);
        }
        self.menu = None;
        cx.notify();
        if !old.window_owned {
            return;
        }
        let handle = if self.main_window.window_id() == old.window {
            self.main_window
        } else if let Some(handle) = self.panes.window.filter(|w| w.window_id() == old.window) {
            handle
        } else {
            self.fullscreen.closed(old.window);
            return;
        };
        let shell = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                shell.update(cx, |s, _| {
                    if s.fullscreen.restore(&old, window.is_fullscreen()) == Action::Toggle {
                        window.toggle_fullscreen();
                    }
                });
            });
        });
    }

    pub(in crate::app) fn fullscreen_bounds(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = window.window_handle().window_id();
        match self.fullscreen.observe(id, window.is_fullscreen()) {
            Action::None => {}
            Action::Toggle => window.toggle_fullscreen(),
            Action::ExitPage(document) => {
                self.exit_page(document);
                self.menu = None;
                cx.notify();
            }
        }
    }

    pub(super) fn fullscreen_closed(&mut self, id: WindowId) {
        if let Some(document) = self.fullscreen.closed(id) {
            self.exit_page(document);
            self.menu = None;
        }
    }

    pub(in crate::app) fn fullscreen_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let doc = self.fullscreen_in(window)?;
        if !self.viewing(doc) || self.document_window(doc) != window.window_handle() {
            self.exit_fullscreen(true, cx);
            return None;
        }
        let full = self.page_bounds(window);
        let c = chrome::colors(cx);
        Some(
            self.keyboard_root(window, cx)
                .relative()
                .size_full()
                .font_family(FONT)
                .text_size(px(12.5))
                .text_color(rgb(c.text))
                .bg(rgb(0x000000))
                .on_key_down(cx.listener(Self::key))
                .child(self.web_view(doc, full, 0., window, cx))
                .children(self.context_menu(window, cx))
                .children(self.share_indicator(8., cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_only_the_window_we_fullscreened() {
        let mut state = FullscreenState::default();
        let main = WindowId::from(1);
        assert_eq!(state.enter(7, main, false), Action::Toggle);
        assert_eq!(state.observe(main, true), Action::None);
        let old = state.leave().unwrap();
        assert!(old.window_owned && old.window_observed);
        assert_eq!(state.restore(&old, true), Action::Toggle);
        assert_eq!(state.observe(main, false), Action::None);
        assert!(state.pending.is_empty());
        assert!(state.active.is_none());
    }

    #[test]
    fn preserves_existing_os_fullscreen() {
        let mut state = FullscreenState::default();
        let main = WindowId::from(1);
        assert_eq!(state.enter(7, main, true), Action::None);
        let old = state.leave().unwrap();
        assert!(!old.window_owned && old.window_observed);
        assert_eq!(state.restore(&old, true), Action::None);
        assert!(state.pending.is_empty());
    }

    #[test]
    fn external_exit_only_affects_the_observed_owner() {
        let mut state = FullscreenState::default();
        let detached = WindowId::from(2);
        state.enter(7, detached, false);
        state.observe(detached, true);
        assert_eq!(state.observe(WindowId::from(1), false), Action::None);
        assert_eq!(state.observe(detached, false), Action::ExitPage(7));
        assert!(state.leave().is_none());
        assert_eq!(state.observe(detached, false), Action::None);
    }

    #[test]
    fn no_window_manager_resizes_keep_page_fullscreen() {
        let mut state = FullscreenState::default();
        let main = WindowId::from(1);
        state.enter(7, main, false);
        assert_eq!(state.observe(main, false), Action::None);
        let old = state.leave().unwrap();
        assert!(!old.window_observed);
        assert_eq!(state.restore(&old, false), Action::None);
        assert_eq!(state.observe(main, false), Action::None);
        assert_eq!(state.pending.get(&main), Some(&Pending::Unfullscreen));
        state.closed(main);
        assert!(state.pending.is_empty());
    }

    #[test]
    fn late_acknowledgement_undoes_enter_once() {
        let mut state = FullscreenState::default();
        let main = WindowId::from(1);
        state.enter(7, main, false);
        let old = state.leave().unwrap();
        assert_eq!(state.restore(&old, false), Action::None);
        assert_eq!(state.observe(main, true), Action::Toggle);
        assert_eq!(state.observe(main, true), Action::None);
        assert_eq!(state.observe(main, false), Action::None);
        assert!(state.pending.is_empty());
    }

    #[test]
    fn reenter_inherits_in_flight_request_even_if_acknowledged_before_observer() {
        for already in [false, true] {
            let mut state = FullscreenState::default();
            let main = WindowId::from(1);
            state.enter(7, main, false);
            let old = state.leave().unwrap();
            assert_eq!(state.enter(8, main, already), Action::None);
            assert_eq!(state.restore(&old, true), Action::None);
            let active = state.active.as_ref().unwrap();
            assert_eq!(active.document, 8);
            assert!(active.window_owned);
            assert_eq!(active.window_observed, already);
            assert!(state.pending.is_empty());
            state.observe(main, true);
            let old = state.leave().unwrap();
            assert_eq!(state.restore(&old, true), Action::Toggle);
        }
    }

    #[test]
    fn reenter_during_in_flight_exit_waits_for_false_then_toggles_back_on() {
        let mut state = FullscreenState::default();
        let main = WindowId::from(1);
        assert_eq!(state.enter(7, main, false), Action::Toggle);
        assert_eq!(state.observe(main, true), Action::None);
        let old = state.leave().unwrap();
        assert_eq!(state.restore(&old, true), Action::Toggle);
        // Re-enter while WM still reports stale fullscreen == true.
        assert_eq!(state.enter(7, main, true), Action::None);
        // A spurious resize while still fullscreen must not mark the new enter observed.
        assert_eq!(state.observe(main, true), Action::None);
        // When the in-flight exit finishes, toggle back into fullscreen instead of exiting the page.
        assert_eq!(state.observe(main, false), Action::Toggle);
        assert!(state.active.is_some());
        assert_eq!(state.observe(main, true), Action::None);
        let old = state.leave().unwrap();
        assert_eq!(state.restore(&old, true), Action::Toggle);
    }

    #[test]
    fn leaving_again_during_in_flight_exit_cancels_reenter() {
        let mut state = FullscreenState::default();
        let main = WindowId::from(1);
        state.enter(7, main, false);
        state.observe(main, true);
        let old = state.leave().unwrap();
        assert_eq!(state.restore(&old, true), Action::Toggle);
        assert_eq!(state.enter(8, main, true), Action::None);
        let second = state.leave().unwrap();
        assert_eq!(state.restore(&second, true), Action::None);
        assert_eq!(state.observe(main, false), Action::None);
        assert!(state.pending.is_empty());
    }

    #[test]
    fn switching_windows_keeps_previous_restore_separate() {
        let mut state = FullscreenState::default();
        let main = WindowId::from(1);
        let detached = WindowId::from(2);
        state.enter(7, main, false);
        let old = state.leave().unwrap();
        assert_eq!(state.enter(8, detached, false), Action::Toggle);
        let old_detached = state.leave().unwrap();
        assert_eq!(state.restore(&old, true), Action::Toggle);
        assert_eq!(state.restore(&old_detached, true), Action::Toggle);
        assert_eq!(state.observe(main, false), Action::None);
        assert_eq!(state.observe(detached, false), Action::None);
        assert!(state.active.is_none());
        assert!(state.pending.is_empty());
    }

    #[test]
    fn external_exit_before_deferred_restore_needs_no_toggle() {
        let mut state = FullscreenState::default();
        let main = WindowId::from(1);
        state.enter(7, main, false);
        state.observe(main, true);
        let old = state.leave().unwrap();
        assert_eq!(state.restore(&old, false), Action::None);
        assert!(state.pending.is_empty());
    }
}
