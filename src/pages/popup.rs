//! Windows that pages open with `window.open`.
//!
//! A sign-in or payment popup only works when it shares the opener's web process: the site
//! reads `window.opener`, posts its answer back, and closes the popup. So every `window.open`
//! gets a related view. A window the page gave its own size stays a small window above Canopy
//! and is never stored in a tree. Any other `window.open` of a web address is handed to the
//! opener as a waiting child page, the way a middle-clicked link is.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gtk::prelude::*;
use url::Url;

use super::login_fields;
use crate::{
    address::{web_url, WebOrigin},
    logins::autofill::{Answer, SaveOffer},
    pages::{
        context::{PageContext, PopupLogins},
        engine::{EngineView, LoadEvent, NewWindow, Observer, ViewConfig, ViewEvent},
        LoginEvent,
    },
    secret::Secret,
    ui::{LoginBar, LoginDriver},
};

const DEFAULT_SIZE: (i32, i32) = (520, 680);
const MIN_SIZE: (i32, i32) = (320, 240);
const MAX_SIZE: (i32, i32) = (1400, 1000);

/// What the opener does with a `window.open` that asked for an ordinary window.
pub(super) type AsPage = Rc<dyn Fn(Url)>;

/// Answers a page's request for a new window. `opener` is the page's widget. Without
/// `as_page`, every window opens as a popup.
pub(super) fn open(
    opener: &gtk::Widget,
    request: &dyn NewWindow,
    context: &Rc<PageContext>,
    as_page: Option<AsPage>,
) {
    let target = request.uri().and_then(|uri| web_url(&uri).ok());
    let popup_logins = context.popup_logins();
    let mut config = ViewConfig::default();
    if popup_logins.is_some() {
        login_fields::configure(&mut config);
    }
    let Ok(popup) = request.open(&config) else {
        return;
    };
    let parent = opener
        .toplevel()
        .and_then(|widget| widget.downcast::<gtk::Window>().ok())
        .map(|window| window.downgrade());
    let blocking = context.blocking.follow(&popup);
    let session = popup_logins.map(|logins| PopupSession::new(Rc::downgrade(&popup), logins));
    // The widget keeps the view while it lives; the view's observer reaches it only weakly.
    let keep = RefCell::new(Some(popup.clone()));
    let session_on_destroy = session.clone();
    popup.widget().connect_destroy(move |_| {
        if let Some(session) = &session_on_destroy {
            session.shutdown();
        }
        if let Some(view) = keep.take() {
            view.set_observer(None);
        }
    });
    let view = Rc::downgrade(&popup);
    let context = Rc::downgrade(context);
    let shown: RefCell<Option<Shown>> = RefCell::default();
    let observer: Observer = Rc::new(move |event| {
        let Some(view) = view.upgrade() else {
            return false;
        };
        match event {
            ViewEvent::Load(event) => {
                if let Some(follow) = &blocking {
                    follow(event);
                }
                if let Some(session) = &session {
                    session.on_load(&*view, event);
                }
            }
            ViewEvent::LoadFailed(_) | ViewEvent::LoadFailedWithTlsErrors => {
                if let Some(session) = &session {
                    session.on_load_failed();
                }
            }
            ViewEvent::WebProcessTerminated => {
                if let Some(session) = &session {
                    session.on_process_terminated();
                }
            }
            ViewEvent::ScriptMessage { name, body } => {
                if let Some(session) = &session {
                    session.on_script_message(&*view, &name, body.as_deref().map(String::as_str));
                }
            }
            ViewEvent::Create(request) => {
                if let Some(context) = context.upgrade() {
                    open(view.widget(), &*request, &context, None);
                }
            }
            ViewEvent::ReadyToShow { size } => {
                if size.is_none() {
                    if let (Some(url), Some(as_page)) = (target.clone(), as_page.as_ref()) {
                        if let Some(session) = &session {
                            session.shutdown();
                        }
                        view.stop_loading();
                        // SAFETY: the view was never placed in a container, and only the
                        // engine and this module hold it; neither uses it once destroyed.
                        unsafe { view.widget().destroy() };
                        as_page(url);
                        return false;
                    }
                }
                let parent = parent.as_ref().and_then(|parent| parent.upgrade());
                let next = show(&*view, parent.as_ref(), size, session.clone());
                if let Some(session) = &session {
                    session.attach_shown(&next);
                }
                *shown.borrow_mut() = Some(next);
            }
            ViewEvent::UriChanged | ViewEvent::TitleChanged => {
                if let Some(shown) = shown.borrow().as_ref() {
                    shown.describe(&*view);
                }
            }
            ViewEvent::PermissionRequest(request) => {
                request.refuse();
                return true;
            }
            ViewEvent::ShowNotification(notification) => {
                notification.close();
                return true;
            }
            ViewEvent::Close => {
                if let Some(session) = &session {
                    session.on_script_close();
                }
                let window = shown
                    .borrow()
                    .as_ref()
                    .and_then(|shown| shown.window.upgrade());
                if let Some(window) = window {
                    window.close();
                }
            }
            _ => {}
        }
        false
    });
    popup.set_observer(Some(observer));
}

#[derive(Default)]
struct BarState {
    offer_id: u64,
    usernames: Vec<String>,
    locked: Option<String>,
    save: Option<SaveOffer>,
}

struct ShownBar {
    window: glib::WeakRef<gtk::Window>,
    revealer: glib::WeakRef<gtk::Revealer>,
    content: glib::WeakRef<gtk::Box>,
    menu_button: RefCell<Option<glib::WeakRef<gtk::MenuButton>>>,
}

struct PopupSession {
    view: Weak<dyn EngineView>,
    logins: Rc<PopupLogins>,
    driver: RefCell<Option<Rc<LoginDriver>>>,
    committed_url: RefCell<Option<Url>>,
    provisional: Cell<bool>,
    generation: Cell<u64>,
    bar: RefCell<Option<ShownBar>>,
    state: RefCell<BarState>,
}

impl PopupSession {
    fn new(view: Weak<dyn EngineView>, logins: Rc<PopupLogins>) -> Rc<Self> {
        Rc::new_cyclic(|weak: &Weak<Self>| {
            let bar: Weak<dyn LoginBar> = weak.clone();
            let driver = LoginDriver::new(logins.sources.clone(), bar);
            Self {
                view,
                logins,
                driver: RefCell::new(Some(driver)),
                committed_url: RefCell::new(None),
                provisional: Cell::new(false),
                generation: Cell::new(0),
                bar: RefCell::new(None),
                state: RefCell::new(BarState::default()),
            }
        })
    }

    fn bump_generation(&self) -> u64 {
        let next = self.generation.get().wrapping_add(1);
        self.generation.set(next);
        next
    }

    fn attach_shown(self: &Rc<Self>, shown: &Shown) {
        *self.bar.borrow_mut() = Some(ShownBar {
            window: shown.window.clone(),
            revealer: shown.revealer.clone(),
            content: shown.bar_content.clone(),
            menu_button: RefCell::new(None),
        });
        self.render_bar();
    }

    fn on_load(self: &Rc<Self>, view: &dyn EngineView, event: LoadEvent) {
        match event {
            LoadEvent::Started => {
                self.provisional.set(true);
                self.bump_generation();
            }
            LoadEvent::Committed => {
                self.provisional.set(false);
                self.bump_generation();
                *self.committed_url.borrow_mut() = view.uri().and_then(|uri| web_url(&uri).ok());
                let driver = self.driver.borrow().clone();
                if let Some(driver) = driver {
                    driver.on_event(LoginEvent::NewDocument);
                }
            }
            LoadEvent::Finished => {
                self.provisional.set(false);
                self.look(view);
            }
            LoadEvent::Redirected => {}
        }
    }

    fn on_load_failed(&self) {
        self.provisional.set(false);
    }

    fn on_process_terminated(&self) {
        self.provisional.set(false);
        self.bump_generation();
        *self.committed_url.borrow_mut() = None;
    }

    fn on_script_message(self: &Rc<Self>, view: &dyn EngineView, name: &str, body: Option<&str>) {
        match name {
            login_fields::CHANGED => self.look(view),
            login_fields::SENT => {
                let Some(message) = body else { return };
                let origin = self.committed_url.borrow().as_ref().and_then(WebOrigin::of);
                let driver = self.driver.borrow().clone();
                if let (Some(login), Some(driver)) = (
                    origin.and_then(|origin| login_fields::sent(message, origin)),
                    driver,
                ) {
                    driver.on_event(LoginEvent::Sent(login));
                }
            }
            _ => {}
        }
    }

    fn look(self: &Rc<Self>, view: &dyn EngineView) {
        if self.provisional.get() {
            return;
        }
        let Some(page) = self.committed_url.borrow().clone() else {
            return;
        };
        let expected = self.generation.get();
        let weak = Rc::downgrade(self);
        login_fields::look(view, page, move |event| {
            let Some(session) = weak.upgrade() else {
                return;
            };
            if session.generation.get() != expected || session.provisional.get() {
                return;
            }
            let driver = session.driver.borrow().clone();
            if let (Some(event), Some(driver)) = (event, driver) {
                driver.on_event(event);
            }
        });
    }

    fn on_script_close(&self) {
        self.provisional.set(false);
        self.bump_generation();
        *self.committed_url.borrow_mut() = None;
        if let Some(driver) = self.driver.borrow_mut().take() {
            if let Some(login) = driver.script_closed() {
                (self.logins.handoff_save)(login);
            }
        }
    }

    fn shutdown(&self) {
        self.provisional.set(false);
        self.bump_generation();
        *self.committed_url.borrow_mut() = None;
        self.driver.borrow_mut().take();
        *self.bar.borrow_mut() = None;
    }

    fn is_visible(&self) -> bool {
        self.bar
            .borrow()
            .as_ref()
            .and_then(|bar| bar.window.upgrade())
            .is_some_and(|window| window.is_visible())
    }

    fn trigger_fill_shortcut(&self) {
        if !self.is_visible() {
            return;
        }
        let Some(driver) = self.driver.borrow().clone() else {
            return;
        };
        let (locked, offer_id, count) = {
            let state = self.state.borrow();
            (
                state.locked.is_some(),
                state.offer_id,
                state.usernames.len(),
            )
        };
        if locked {
            driver.unlock();
        } else if count == 1 {
            if let Err(error) = driver.fill(offer_id, 0) {
                (self.logins.notify_error)(error.to_string());
            }
        } else if count > 1 {
            let button = self
                .bar
                .borrow()
                .as_ref()
                .and_then(|bar| bar.menu_button.borrow().as_ref().and_then(|b| b.upgrade()));
            if let Some(button) = button {
                button.clicked();
            }
        }
    }

    fn render_bar(&self) {
        let bar_ref = self.bar.borrow();
        let Some(bar) = bar_ref.as_ref() else {
            return;
        };
        let (Some(revealer), Some(content)) = (bar.revealer.upgrade(), bar.content.upgrade())
        else {
            return;
        };
        for child in content.children() {
            content.remove(&child);
        }
        *bar.menu_button.borrow_mut() = None;

        let Some(driver) = self.driver.borrow().clone() else {
            revealer.set_reveal_child(false);
            revealer.hide();
            return;
        };
        let state = self.state.borrow();

        if let Some(save) = &state.save {
            let prompt = if save.update {
                "Update password?".to_owned()
            } else {
                format!("Save to {}?", save.keeper)
            };
            let text = if save.username.is_empty() {
                prompt
            } else {
                format!("{prompt} ({})", save.username)
            };
            let label = gtk::Label::new(Some(&text));
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            content.pack_start(&label, true, true, 0);

            let offer_id = save.id;
            let add_action = |caption: &str, name: &str, answer: Answer| {
                let button = gtk::Button::with_label(caption);
                button.set_widget_name(name);
                let driver = driver.clone();
                let notify_error = self.logins.notify_error.clone();
                button.connect_clicked(move |_| {
                    if let Err(error) = driver.answer_save(offer_id, answer) {
                        notify_error(error.to_string());
                    }
                });
                content.pack_start(&button, false, false, 0);
            };
            add_action("Save", "popup-login-save", Answer::Save);
            add_action("Never for this site", "popup-login-never", Answer::Never);
            add_action("Not now", "popup-login-not-now", Answer::NotNow);
        } else if let Some(keeper) = &state.locked {
            let button = gtk::Button::with_label(&format!("Unlock {keeper}"));
            button.set_widget_name("popup-login-unlock");
            let driver = driver.clone();
            button.connect_clicked(move |_| driver.unlock());
            content.pack_start(&button, false, false, 0);
        } else if state.usernames.len() == 1 {
            let offer_id = state.offer_id;
            let button = gtk::Button::with_label(&format!("Fill {}", state.usernames[0]));
            button.set_widget_name("popup-login-fill");
            if let Some(label) = button
                .child()
                .and_then(|widget| widget.downcast::<gtk::Label>().ok())
            {
                label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                label.set_max_width_chars(32);
            }
            let driver = driver.clone();
            let notify_error = self.logins.notify_error.clone();
            button.connect_clicked(move |_| {
                if let Err(error) = driver.fill(offer_id, 0) {
                    notify_error(error.to_string());
                }
            });
            content.pack_start(&button, false, false, 0);
        } else if state.usernames.len() > 1 {
            let offer_id = state.offer_id;
            let menu_button = gtk::MenuButton::new();
            menu_button.set_label("Fill ▾");
            menu_button.set_widget_name("popup-login-fill");
            let popover = gtk::Popover::new(Some(&menu_button));
            let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
            list.set_margin_top(4);
            list.set_margin_bottom(4);
            list.set_margin_start(4);
            list.set_margin_end(4);
            for (index, username) in state.usernames.iter().enumerate() {
                let item = gtk::Button::with_label(username);
                item.set_relief(gtk::ReliefStyle::None);
                let driver = driver.clone();
                let notify_error = self.logins.notify_error.clone();
                let popover_weak = popover.downgrade();
                item.connect_clicked(move |_| {
                    if let Some(popover) = popover_weak.upgrade() {
                        popover.popdown();
                    }
                    if let Err(error) = driver.fill(offer_id, index) {
                        notify_error(error.to_string());
                    }
                });
                list.pack_start(&item, false, false, 0);
            }
            list.show_all();
            popover.add(&list);
            menu_button.set_popover(Some(&popover));
            *bar.menu_button.borrow_mut() = Some(menu_button.downgrade());
            content.pack_start(&menu_button, false, false, 0);
        } else {
            revealer.set_reveal_child(false);
            revealer.hide();
            return;
        }

        content.show_all();
        revealer.show();
        revealer.set_reveal_child(true);
    }
}

impl LoginBar for PopupSession {
    fn offer_logins(&self, offer: u64, usernames: &[String]) {
        {
            let mut state = self.state.borrow_mut();
            state.offer_id = offer;
            state.usernames = usernames.to_vec();
        }
        self.render_bar();
    }

    fn logins_locked(&self, keeper: Option<&str>) {
        self.state.borrow_mut().locked = keeper.map(str::to_owned);
        self.render_bar();
    }

    fn offer_save(&self, offer: Option<&SaveOffer>) {
        self.state.borrow_mut().save = offer.cloned();
        self.render_bar();
    }

    fn toast_info(&self, message: String) {
        (self.logins.notify_info)(message);
    }

    fn report_error(&self, message: &str) {
        (self.logins.notify_error)(message.to_owned());
    }

    fn fill(
        &self,
        origin: &WebOrigin,
        username: &str,
        password: &Secret,
        on_error: Box<dyn FnOnce(String)>,
    ) {
        if !self.is_visible() || self.provisional.get() {
            on_error("The page changed before the login could be filled.".into());
            return;
        }
        let Some(view) = self.view.upgrade() else {
            on_error("The window closed.".into());
            return;
        };
        let live_matches = view
            .uri()
            .and_then(|uri| web_url(&uri).ok())
            .and_then(|url| WebOrigin::of(&url))
            .as_ref()
            == Some(origin);
        if !live_matches {
            on_error("The page changed before the login could be filled.".into());
            return;
        }
        let current_url = self.committed_url.borrow().clone();
        let view_weak = Rc::downgrade(&view);
        login_fields::fill(
            &*view,
            current_url.as_ref(),
            origin,
            username,
            password,
            move |result| match result {
                Ok(()) => {
                    if let Some(view) = view_weak.upgrade() {
                        view.widget().grab_focus();
                    }
                }
                Err(error) => on_error(error.to_string()),
            },
        );
    }

    fn on_never_saved(&self) {
        (self.logins.on_never_saved)();
    }
}

/// The window around a shown popup.
struct Shown {
    window: glib::WeakRef<gtk::Window>,
    address: glib::WeakRef<gtk::Label>,
    revealer: glib::WeakRef<gtk::Revealer>,
    bar_content: glib::WeakRef<gtk::Box>,
}

impl Shown {
    /// Shows the popup's origin above it and names the window after its page.
    fn describe(&self, popup: &dyn EngineView) {
        let (Some(window), Some(address)) = (self.window.upgrade(), self.address.upgrade()) else {
            return;
        };
        let origin = popup
            .uri()
            .and_then(|uri| web_url(&uri).ok())
            .map(|url| url.origin().ascii_serialization())
            .unwrap_or_default();
        address.set_text(&origin);
        let title = popup.title().unwrap_or_default();
        window.set_title(match (title.trim().is_empty(), origin.is_empty()) {
            (false, _) => title.trim(),
            (true, false) => &origin,
            (true, true) => "Canopy",
        });
    }
}

fn show(
    popup: &dyn EngineView,
    parent: Option<&gtk::Window>,
    size: Option<(i32, i32)>,
    session: Option<Rc<PopupSession>>,
) -> Shown {
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    if let Some(parent) = parent {
        window.set_transient_for(Some(parent));
        window.set_destroy_with_parent(true);
        window.set_position(gtk::WindowPosition::CenterOnParent);
    }
    window.set_type_hint(gdk::WindowTypeHint::Dialog);

    // Popups hide the address bar on purpose; the site must still be readable before a
    // password goes into it.
    let address = gtk::Label::new(Some(" "));
    address.set_xalign(0.0);
    address.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    address.set_margin_start(10);
    address.set_margin_end(10);
    address.set_margin_top(5);
    address.set_margin_bottom(5);
    address.style_context().add_class("dim-label");

    let revealer = gtk::Revealer::new();
    revealer.set_transition_type(gtk::RevealerTransitionType::None);
    revealer.set_reveal_child(false);
    revealer.set_no_show_all(true);
    let bar_content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bar_content.set_widget_name("popup-login-bar");
    bar_content.set_margin_start(10);
    bar_content.set_margin_end(10);
    bar_content.set_margin_bottom(5);
    revealer.add(&bar_content);

    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.pack_start(&address, false, false, 0);
    column.pack_start(&revealer, false, false, 0);
    column.pack_start(popup.widget(), true, true, 0);
    window.add(&column);
    column.show_all();
    // The page asked for the size of its own area, so the address line comes on top of it.
    let (width, height) = size.unwrap_or(DEFAULT_SIZE);
    window.set_default_size(
        width.clamp(MIN_SIZE.0, MAX_SIZE.0),
        height.clamp(MIN_SIZE.1, MAX_SIZE.1) + address.preferred_height().1,
    );

    let shown = Shown {
        window: window.downgrade(),
        address: address.downgrade(),
        revealer: revealer.downgrade(),
        bar_content: bar_content.downgrade(),
    };
    shown.describe(popup);
    window.connect_key_press_event(move |window, event| {
        let ctrl = event.state().contains(gdk::ModifierType::CONTROL_MASK);
        if ctrl
            && matches!(
                event.keyval(),
                gdk::keys::constants::w | gdk::keys::constants::W
            )
        {
            window.close();
            return glib::Propagation::Stop;
        }
        if let Some(session) = &session {
            if (session.logins.is_fill_shortcut)(window, event) {
                session.trigger_fill_shortcut();
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    });
    window.show_all();
    popup.widget().grab_focus();
    shown
}
