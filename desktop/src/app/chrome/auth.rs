use super::*;
use canopy::sync::Zeroizing;
use canopy_desktop::page::AuthOwner;

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Username,
    Password,
    Cancel,
    Accept,
}

pub(in crate::app) struct SignIn {
    pub(in crate::app) id: u32,
    pub(in crate::app) owner: AuthOwner,
    title: &'static str,
    server: String,
    username: Address,
    mask: Address,
    password: Zeroizing<String>,
    focus: Focus,
}

impl SignIn {
    pub(in crate::app) fn new(
        id: u32,
        owner: AuthOwner,
        host: String,
        port: u16,
        proxy: bool,
    ) -> Self {
        let server = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        Self {
            id,
            owner,
            title: if proxy {
                "Proxy sign-in"
            } else {
                "Site sign-in"
            },
            server,
            username: Address::default(),
            mask: Address::default(),
            password: Zeroizing::default(),
            focus: Focus::Username,
        }
    }

    fn credentials(&self) -> (&str, &str) {
        (self.username.text(), &self.password)
    }
}

impl Shell {
    pub(in crate::app) fn check_auth(&mut self) {
        if let Some(form) = &self.auth
            && self.auth_window(form.owner).is_none()
        {
            self.answer_auth(form.id, false);
        }
    }

    pub(in crate::app) fn answer_auth(&mut self, id: u32, accept: bool) {
        let Some(form) = self.auth.take_if(|form| form.id == id) else {
            return;
        };
        let submit = accept && self.auth_window(form.owner).is_some();
        if let Some(run) = self.page.run()
            && run
                .page
                .authenticate(id, submit.then(|| form.credentials()))
                .is_err()
        {
            self.notice("Could not answer the sign-in request.".into());
        }
    }

    pub(in crate::app) fn auth_key(&mut self, event: &KeyDownEvent, cx: &mut App) {
        use Focus::*;
        let Some(form) = &mut self.auth else { return };
        let k = &event.keystroke;
        let id = form.id;
        match (k.key.as_str(), form.focus) {
            ("escape", _) => self.answer_auth(id, false),
            ("enter", focus) => self.answer_auth(id, focus != Cancel),
            ("tab", focus) => {
                form.focus = match (focus, k.modifiers.shift) {
                    (Username, false) | (Cancel, true) => Password,
                    (Password, false) | (Accept, true) => Cancel,
                    (Cancel, false) | (Username, true) => Accept,
                    (Accept, false) | (Password, true) => Username,
                };
            }
            (_, Username) => edit(&mut form.username, None, event, cx),
            (_, Password) => edit(&mut form.mask, Some(&mut form.password), event, cx),
            _ => {}
        }
    }

    pub(in crate::app) fn auth_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let form = self.auth.as_ref()?;
        if self.auth_window(form.owner)? != window.window_handle() {
            return None;
        }
        let id = form.id;
        let c = colors(cx);
        let mut field = |name: &'static str, focus, input: &Address| {
            let focused = form.focus == focus;
            let control = clickable((name, id), cx, move |s, cx| {
                if let Some(form) = s.auth.as_mut().filter(|f| f.id == id) {
                    form.focus = focus;
                    cx.notify();
                }
            })
            .cursor_text()
            .h(px(36.))
            .px(px(10.))
            .bg(rgb(c.tile))
            .border_1()
            .border_color(rgb(if focused { c.green } else { c.border }))
            .child(if focused {
                editor(input, "", cx)
            } else {
                label(input.text().to_owned())
            });
            stack()
                .gap(px(4.))
                .flex_shrink_0()
                .child(c.muted().child(name))
                .child(control)
        };
        let username = field("Username", Focus::Username, &form.username);
        let password = field("Password", Focus::Password, &form.mask);
        let mut choice = |name: &'static str, focus| {
            let accept = focus == Focus::Accept;
            let focused = form.focus == focus;
            labeled((name, id), name, accept, focused, cx, move |s, cx| {
                s.answer_auth(id, accept);
                cx.notify();
            })
        };
        let buttons = row()
            .flex_shrink_0()
            .gap(px(8.))
            .justify_end()
            .child(choice("Cancel", Focus::Cancel))
            .child(choice("Sign in", Focus::Accept));
        Some(
            row()
                .id(("auth", id))
                .absolute()
                .inset_0()
                .occlude()
                .justify_center()
                .p(px(12.))
                .bg(c.veil())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    dialog_card(form.title, cx)
                        .id(("auth-card", id))
                        .overflow_y_scroll()
                        .child(div().flex_shrink_0().child(form.server.clone()))
                        .child(username)
                        .child(password)
                        .child(buttons),
                ),
        )
    }
}
