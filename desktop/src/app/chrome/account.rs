use super::*;
use canopy::secret::Secret;
use canopy::sync::{
    Account, DeviceId, Notice, PasswordReason, Request as SyncRequest, State, Status, SyncCode,
    SyncServer, Zeroizing,
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Server,
    Email,
    Password,
    Leave,
}

enum Access {
    Code,
    Email,
    Save(SyncCode),
}

#[derive(Clone, Copy)]
enum CodeAction {
    Pair,
    Replace,
}

enum Prompt {
    EnterCode(CodeAction),
    Preparing(Instant),
    Pair(qrcode::QrCode, Instant),
    Submitted(SyncCode),
    Replace {
        current: Box<SyncCode>,
        next: SyncCode,
    },
    Rename(Address),
    Remove(DeviceId),
    SignOut,
}

pub(crate) struct Form {
    server: Address,
    email: Address,
    access: Access,
    bound: bool,
    copied_tabs: Option<usize>,
    retry_unlock: bool,
    focus: Field,
    mask: Address,
    password: Zeroizing<String>,
    prompt: Option<Prompt>,
}

fn connected(status: &Status) -> Option<&Account> {
    match status.state {
        State::Off | State::Removed | State::NeedsPassword { .. } => None,
        _ => status.account.as_ref(),
    }
}

impl Form {
    pub(crate) fn new(
        status: &Status,
        bound: Option<(Url, String)>,
        copied_tabs: Option<usize>,
    ) -> Self {
        let identity = bound.or_else(|| {
            status
                .account
                .as_ref()
                .map(|a| (a.server.clone(), a.email.clone()))
        });
        let bound = identity.is_some();
        let (server, email) = identity
            .map(|(url, email)| (url.to_string(), email))
            .unwrap_or_else(|| {
                let preset = SyncServer::preset()
                    .map(|s| s.url().to_string())
                    .unwrap_or_default();
                (preset, String::new())
            });
        let access = if bound && !SyncCode::is_login(&email) {
            Access::Email
        } else {
            Access::Code
        };
        let empty_server = server.is_empty();
        Self {
            access,
            server: Address::selected(server),
            email: Address::selected(email),
            bound,
            copied_tabs,
            retry_unlock: false,
            focus: if !empty_server
                || bound
                || copied_tabs.is_some()
                || matches!(status.state, State::NeedsPassword { .. })
            {
                Field::Password
            } else {
                Field::Server
            },
            mask: Address::selected(String::new()),
            password: Zeroizing::default(),
            prompt: None,
        }
    }

    pub(crate) fn hide_pairing(&mut self) -> bool {
        self.prompt
            .take_if(|prompt| matches!(prompt, Prompt::Pair(..) | Prompt::Preparing(_)))
            .is_some()
    }

    pub(crate) fn finish_rotation(&mut self) {
        self.prompt
            .take_if(|prompt| matches!(prompt, Prompt::Submitted(_)));
    }

    pub(crate) fn update_tab_count(&mut self, count: usize) {
        if let Some(tabs) = &mut self.copied_tabs {
            *tabs = count;
        }
    }

    fn unlock(&self, status: &Status) -> bool {
        self.copied_tabs.is_none()
            && match status.state {
                State::NeedsPassword { reason } => reason != PasswordReason::CopiedProfile,
                State::Failed { .. } => self.retry_unlock,
                _ => false,
            }
    }

    fn fields(&self, status: &Status) -> &'static [Field] {
        use Field::*;
        if matches!(self.access, Access::Save(_)) {
            return &[Password];
        }
        match (self.bound || self.unlock(status), self.copied_tabs) {
            (false, None) if matches!(self.access, Access::Code) => &[Server, Password],
            (false, Some(_)) if matches!(self.access, Access::Code) => &[Server, Password, Leave],
            (false, None) => &[Server, Email, Password],
            (false, Some(_)) => &[Server, Email, Password, Leave],
            (true, Some(_)) => &[Password, Leave],
            (true, None) => &[Password],
        }
    }

    fn take_secret(&mut self) -> String {
        self.mask = Address::selected(String::new());
        std::mem::take(&mut self.password)
    }

    fn set_access(&mut self, access: Access) {
        self.mask = Address::selected(String::new());
        self.password = Zeroizing::default();
        self.focus = if matches!(access, Access::Save(_)) {
            Field::Password
        } else if self.server.text().is_empty() {
            Field::Server
        } else if matches!(access, Access::Email) {
            Field::Email
        } else {
            Field::Password
        };
        self.access = access;
    }

    fn credentials(&mut self, status: &Status) -> Result<SyncRequest, (Field, String)> {
        self.retry_unlock = self.unlock(status);
        if let Access::Save(code) = &self.access {
            let request = code.create(Some(std::mem::take(&mut self.password)));
            self.mask = Address::selected(String::new());
            return Ok(request);
        }
        if matches!(self.access, Access::Code) {
            let server = SyncServer::parse(self.server.text())
                .map_err(|e| (Field::Server, e.to_string()))?;
            let code = SyncCode::parse(server, &self.password)
                .map_err(|e| (Field::Password, e.to_string()))?;
            self.set_access(Access::Code);
            return if self.retry_unlock {
                code.unlock(self.email.text())
                    .map_err(|e| (Field::Password, e.to_string()))
            } else {
                Ok(code.join())
            };
        }
        if self.password.is_empty() {
            return Err((Field::Password, "Enter your sync password.".into()));
        }
        if self.retry_unlock {
            return Ok(SyncRequest::Unlock {
                password: Secret::new(self.take_secret()),
            });
        }
        let server = Url::parse(self.server.text().trim())
            .ok()
            .filter(|url| {
                matches!(url.scheme(), "https" | "http")
                    && url.has_host()
                    && url.username().is_empty()
                    && url.password().is_none()
            })
            .ok_or((
                Field::Server,
                "Enter a server URL such as https://sync.example.org.".into(),
            ))?;
        let email = self.email.text().trim().to_owned();
        if email.is_empty() {
            return Err((Field::Email, "Enter your email address.".into()));
        }
        Ok(SyncRequest::SignIn {
            server,
            email,
            password: Secret::new(self.take_secret()),
        })
    }
}

impl CodeAction {
    fn prepare(self, server: &Url, email: &str, input: &str) -> anyhow::Result<Prompt> {
        let current = SyncCode::parse(SyncServer::parse(server.as_str())?, input)?;
        current.check_login(email)?;
        Ok(match self {
            Self::Pair => {
                let payload = current.pairing_text();
                let qr = qrcode::QrCode::new(payload.expose().as_bytes()).map_err(|_| {
                    anyhow::anyhow!(
                        "The server address is too long for QR pairing. Enter the code manually."
                    )
                })?;
                Prompt::Pair(qr, Instant::now() + Duration::from_secs(60))
            }
            Self::Replace => Prompt::Replace {
                next: current.replacement()?,
                current: Box::new(current),
            },
        })
    }
}

impl Shell {
    pub(crate) fn account_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Mode::Sync(form) = &mut self.mode else {
            return;
        };
        let k = &event.keystroke;
        if k.modifiers.alt || matches!(self.sync_status.state, State::Working) {
            return;
        }
        cx.notify();
        let enter = k.key == "enter" && !event.is_held;
        if connected(&self.sync_status).is_some() {
            if matches!(form.prompt, Some(Prompt::EnterCode(_))) {
                if enter {
                    return self.confirm_prompt(cx);
                }
                edit(&mut form.mask, Some(&mut form.password), event, cx);
            } else if let Some(Prompt::Rename(name)) = &mut form.prompt {
                if enter {
                    return self.confirm_prompt(cx);
                }
                edit(name, None, event, cx);
            }
            return;
        }
        let fields = form.fields(&self.sync_status);
        if k.key == "tab" {
            let i = fields.iter().position(|f| *f == form.focus).unwrap_or(0);
            let step = if k.modifiers.shift {
                fields.len() - 1
            } else {
                1
            };
            form.focus = fields[(i + step) % fields.len()];
        } else if enter && !matches!(form.access, Access::Save(_)) {
            let transfer = form.copied_tabs.is_some() && form.focus != Field::Leave;
            self.authenticate(transfer, cx);
        } else if fields.contains(&form.focus) {
            match form.focus {
                Field::Server => edit(&mut form.server, None, event, cx),
                Field::Email => edit(&mut form.email, None, event, cx),
                Field::Password => edit(&mut form.mask, Some(&mut form.password), event, cx),
                Field::Leave => {}
            }
        }
    }

    fn sync_access(&mut self, access: Access, cx: &mut Context<Self>) {
        if let Mode::Sync(form) = &mut self.mode {
            form.set_access(access);
            self.sync_message = None;
            cx.notify();
        }
    }

    fn prepare_code(&mut self, cx: &mut Context<Self>) {
        let Mode::Sync(form) = &mut self.mode else {
            return;
        };
        match SyncServer::parse(form.server.text()).and_then(SyncCode::generate) {
            Ok(code) => self.sync_access(Access::Save(code), cx),
            Err(error) => {
                form.focus = Field::Server;
                self.sync_message = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn authenticate(&mut self, transfer: bool, cx: &mut Context<Self>) {
        let Mode::Sync(form) = &mut self.mode else {
            return;
        };
        if connected(&self.sync_status).is_some()
            || matches!(self.sync_status.state, State::Working)
        {
            return;
        }
        form.focus = Field::Password;
        match form.credentials(&self.sync_status) {
            Ok(request) => self.submit_sync(request, transfer, cx),
            Err((field, error)) => {
                if !form.bound {
                    form.focus = field;
                }
                self.sync_message = Some(error);
                cx.notify();
            }
        }
    }

    fn prompt(&mut self, prompt: Option<Prompt>, cx: &mut Context<Self>) {
        if let Mode::Sync(form) = &mut self.mode {
            form.password = Zeroizing::default();
            form.mask = Address::selected(String::new());
            if let Some(Prompt::Pair(_, until)) = &prompt {
                let deadline = *until;
                cx.spawn(async move |this, cx| {
                    async_io::Timer::at(deadline).await;
                    let _ = this.update(cx, |shell, cx| {
                        if let Mode::Sync(form) = &mut shell.mode
                            && matches!(form.prompt, Some(Prompt::Pair(_, end)) if end <= deadline)
                        {
                            form.hide_pairing();
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            form.prompt = prompt;
            self.sync_message = None;
            cx.notify();
        }
    }

    fn pair_email(&mut self, cx: &mut Context<Self>) {
        let started = Instant::now();
        self.prompt(Some(Prompt::Preparing(started)), cx);
        let (send, receive) = async_channel::bounded(1);
        self.replication.engine.request(SyncRequest::CreatePairing {
            done: Box::new(move |result| {
                let _ = send.try_send(result);
            }),
        });
        cx.spawn(async move |this, cx| {
            let result = receive.recv().await
                .unwrap_or_else(|_| Err("Pairing is unavailable.".into()))
                .and_then(|text| qrcode::QrCode::new(text.expose().as_bytes())
                    .map_err(|_| "The server address is too long for QR pairing.".to_owned()));
            let _ = this.update(cx, |shell, cx| {
                if !matches!(&shell.mode, Mode::Sync(form) if matches!(form.prompt, Some(Prompt::Preparing(t)) if t == started)) {
                    return;
                }
                let deadline = started + Duration::from_secs(60);
                match result {
                    Ok(qr) if deadline > Instant::now() => shell.prompt(Some(Prompt::Pair(qr, deadline)), cx),
                    other => {
                        shell.prompt(None, cx);
                        shell.sync_message = Some(other.err().unwrap_or_else(|| "Pairing timed out. Try again.".into()));
                    }
                }
            });
        }).detach();
    }

    fn confirm_prompt(&mut self, cx: &mut Context<Self>) {
        let Mode::Sync(form) = &mut self.mode else {
            return;
        };
        let Some(account) = connected(&self.sync_status) else {
            return;
        };
        if matches!(self.sync_status.state, State::Working) {
            return;
        }
        let request = match &form.prompt {
            Some(Prompt::EnterCode(action)) => {
                match action.prepare(&account.server, &account.email, &form.password) {
                    Ok(prompt) => self.prompt(Some(prompt), cx),
                    Err(error) => {
                        self.sync_message = Some(error.to_string());
                        cx.notify();
                    }
                }
                return;
            }
            Some(Prompt::Replace { current, next }) => match current.rotate(next, &account.email) {
                Ok(request) => request,
                Err(error) => {
                    self.sync_message = Some(error.to_string());
                    cx.notify();
                    return;
                }
            },
            Some(Prompt::Rename(name)) => {
                let name = name.text().trim();
                if name.is_empty() {
                    self.sync_message = Some("Enter a device name.".into());
                    cx.notify();
                    return;
                }
                SyncRequest::RenameDevice(name.to_owned())
            }
            Some(Prompt::Remove(id))
                if account.this_device != *id
                    && account.devices.iter().any(|d| d.id == *id && !d.retired) =>
            {
                SyncRequest::RemoveDevice(*id)
            }
            Some(Prompt::SignOut) => {
                form.copied_tabs = None;
                form.retry_unlock = false;
                SyncRequest::SignOut
            }
            _ => return self.prompt(None, cx),
        };
        form.prompt = match form.prompt.take() {
            Some(Prompt::Replace { next, .. }) => Some(Prompt::Submitted(next)),
            _ => None,
        };
        self.submit_sync(request, false, cx);
    }

    pub(crate) fn account_panel(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let status = &self.sync_status;
        let close = action("close-sync", "Close", cx, Self::dismiss);
        let title = label("Sync")
            .text_size(px(21.))
            .font_weight(FontWeight::SEMIBOLD);
        let color = if matches!(status.state, State::Failed { .. }) {
            c.danger
        } else {
            c.ink
        };
        let mut pane = stack()
            .w_full()
            .max_w(px(580.))
            .flex_shrink_0()
            .gap(px(14.))
            .py(px(26.))
            .child(row().justify_between().child(title).child(close))
            .child(div().text_color(rgb(color)).child(summary(status)));
        if let Some(notice) = &status.notice {
            let message = if matches!(notice, Notice::PasswordChanged)
                && status
                    .account
                    .as_ref()
                    .is_some_and(|a| SyncCode::is_login(&a.email))
            {
                "Sync code replaced. Reconnect your other devices with the new code.".into()
            } else {
                notice_text(notice)
            };
            pane = pane.child(div().text_color(rgb(c.muted)).child(message));
            if matches!(
                notice,
                Notice::CredentialsNotSaved(_) | Notice::PasswordChanged | Notice::RecoveryKey(_)
            ) {
                pane = pane.child(action("dismiss-notice", "Dismiss", cx, |s, cx| {
                    s.submit_sync(SyncRequest::DismissNotice, false, cx)
                }));
            }
        }
        if let Some(account) = connected(status) {
            pane = pane.child(label(identity(&account.email, account.server.as_str())));
            if !matches!(status.state, State::Working) {
                pane = pane.child(devices(account, form, cx));
            }
        } else if !matches!(status.state, State::Working) {
            pane = pane.child(sign_in(form, status, cx));
        }
        if let Some(message) = &self.sync_message {
            pane = pane.child(div().child(message.clone()));
        }
        stack().size_full().bg(rgb(c.bg)).child(
            stack()
                .id("sync-panel")
                .size_full()
                .overflow_y_scroll()
                .items_center()
                .px(px(24.))
                .child(pane),
        )
    }
}

fn action(
    id: impl Into<gpui::ElementId>,
    title: impl Into<gpui::SharedString>,
    cx: &mut Context<Shell>,
    run: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let c = colors(cx);
    button(id, cx, run)
        .px(px(12.))
        .h(px(34.))
        .bg(rgb(c.tile))
        .child(label(title))
}

fn field(
    text: &Address,
    title: &'static str,
    focus: Option<Field>,
    form: &Form,
    cx: &mut Context<Shell>,
) -> Div {
    let c = colors(cx);
    let focused = focus.is_none_or(|f| f == form.focus);
    stack().gap(px(5.)).child(c.muted().child(title)).child(
        button(title, cx, move |s, cx| {
            if let (Mode::Sync(form), Some(focus)) = (&mut s.mode, focus) {
                form.focus = focus;
                cx.notify();
            }
        })
        .cursor_text()
        .px(px(12.))
        .h(px(38.))
        .bg(rgb(c.tile))
        .border_1()
        .border_color(rgb(if focused { c.green } else { c.border }))
        .child(if focused {
            editor(text, "", cx)
        } else {
            label(text.text().to_owned())
        }),
    )
}

fn identity(email: &str, server: &str) -> String {
    if SyncCode::is_login(email) {
        server.to_owned()
    } else {
        format!("{email}  ·  {server}")
    }
}

fn code_card(form: &Form, code: &SyncCode, cx: &mut Context<Shell>) -> Div {
    let c = colors(cx);
    let details = stack()
        .gap(px(6.))
        .p(px(12.))
        .rounded(px(8.))
        .bg(rgb(c.tile))
        .child(div().child(form.server.text().to_owned()))
        .child(div().child(code.expose().replace('-', " ")));
    let copy = action("copy-code", "Copy code", cx, |s, cx| {
        if let Mode::Sync(form) = &s.mode {
            let code = match (&form.access, &form.prompt) {
                (Access::Save(code), _) => code,
                (_, Some(Prompt::Replace { next, .. } | Prompt::Submitted(next))) => next,
                _ => return,
            };
            super::vault::copy_secret(Secret::new(code.expose().to_owned()), cx);
            s.sync_message =
                Some("Code copied. Canopy clears the clipboard after 30 seconds.".into());
            cx.notify();
        }
    });
    stack().gap(px(12.)).child(details).child(copy)
}

fn save_code(form: &Form, code: &SyncCode, cx: &mut Context<Shell>) -> Div {
    let c = colors(cx);
    let confirm = action(
        "confirm-create",
        "I saved my code. Start sync",
        cx,
        |s, cx| s.authenticate(false, cx),
    );
    let cancel = action("cancel-create", "Cancel", cx, |s, cx| {
        s.sync_access(Access::Code, cx)
    });
    stack()
        .gap(px(12.))
        .child(label("Save your sync code").font_weight(FontWeight::SEMIBOLD))
        .child(div().child(concat!(
            "Save this server address and code in your password manager. ",
            "Anyone with both can access your synced data. ",
            "Canopy cannot show this code again."
        )))
        .child(code_card(form, code, cx))
        .child(field(
            &form.mask,
            "Invite code (if required)",
            Some(Field::Password),
            form,
            cx,
        ))
        .child(confirm.bg(rgb(c.active)))
        .child(cancel)
}

fn sign_in(form: &Form, status: &Status, cx: &mut Context<Shell>) -> Div {
    let c = colors(cx);
    use Field::*;
    let unlock = form.unlock(status);
    if let Access::Save(code) = &form.access {
        let mut pane = save_code(form, code, cx);
        if matches!(status.state, State::Failed { .. }) {
            pane = pane.child(div().child(
                "If setup was interrupted, choose Cancel and try connecting with your saved code.",
            ));
        }
        return pane;
    }
    let email_mode = matches!(form.access, Access::Email);
    let mut pane = stack().gap(px(12.));
    if form.bound {
        pane = pane.child(label(identity(form.email.text(), form.server.text())));
    } else if !unlock {
        pane = pane.child(field(&form.server, "Server URL", Some(Server), form, cx));
        if email_mode {
            pane = pane.child(field(&form.email, "Email", Some(Email), form, cx));
        }
    }
    let secret = if email_mode {
        "Password"
    } else {
        "Your sync code"
    };
    pane = pane.child(field(&form.mask, secret, Some(Password), form, cx));
    let choice = |id: &'static str, title: String, transfer, active, cx: &mut Context<Shell>| {
        action(id, title, cx, move |s, cx| s.authenticate(transfer, cx))
            .justify_between()
            .when(active, |s| {
                s.bg(rgb(c.active))
                    .text_color(rgb(c.ink))
                    .border_1()
                    .border_color(rgb(c.green))
                    .child(
                        c.shortcut("Enter")
                            .border_color(rgb(c.green))
                            .text_color(rgb(c.ink)),
                    )
            })
    };
    if let Some(n) = form.copied_tabs {
        let trees = if n == 1 { "tree" } else { "trees" };
        let here = format!("Sign in and move {n} open {trees} here");
        let leave = "Sign in and leave trees on the previous device";
        let hint = "Your previous browser stays signed in. Trees you move here will appear under Elsewhere there. You can also leave them open on the previous device.";
        pane.child(div().text_color(rgb(c.muted)).child(hint))
            .child(choice("move-trees", here, true, form.focus != Leave, cx))
            .child(choice(
                "leave-trees",
                leave.into(),
                false,
                form.focus == Leave,
                cx,
            ))
    } else {
        let title = if unlock {
            "Unlock sync"
        } else if email_mode {
            "Sign in"
        } else {
            "Connect this device"
        };
        pane = pane.child(choice("sign-in", title.into(), false, true, cx));
        if !form.bound && !unlock && !email_mode && form.copied_tabs.is_none() {
            pane = pane.child(action(
                "create-sync",
                "Create a new sync code",
                cx,
                Shell::prepare_code,
            ));
        }
        if !form.bound && !unlock {
            pane = pane.child(if email_mode {
                action("use-code", "Use a sync code", cx, |s, cx| {
                    s.sync_access(Access::Code, cx)
                })
            } else {
                action("use-email", "Sign in with email", cx, |s, cx| {
                    s.sync_access(Access::Email, cx)
                })
            });
        }
        pane
    }
}

fn devices(account: &Account, form: &Form, cx: &mut Context<Shell>) -> Div {
    let c = colors(cx);
    let mut pane = stack().gap(px(12.));
    if let Some(prompt) = &form.prompt {
        let (body, title) = match prompt {
            Prompt::EnterCode(action) => {
                let (hint, title) = match action {
                    CodeAction::Pair => ("Enter your saved sync code to show a QR code. Only scan it with your own device.", "Show QR code"),
                    CodeAction::Replace => ("Enter your current sync code. You’ll save a new one before the change takes effect.", "Generate replacement"),
                };
                (stack().gap(px(12.)).child(div().child(hint)).child(field(&form.mask, "Current sync code", None, form, cx)), title)
            }
            Prompt::Submitted(next) => {
                return pane
                    .child(div().child("Proposed replacement. Keep both codes until you confirm which one works."))
                    .child(code_card(form, next, cx))
                    .child(action("close-replacement", "Done", cx, |s, cx| s.prompt(None, cx)));
            }
            Prompt::Preparing(_) => return pane
                .child("Preparing a one-time QR code…")
                .child(action("cancel-pair", "Cancel", cx, |s,cx| s.prompt(None,cx))),
            Prompt::Pair(qr, _) => {
                let warning = if SyncCode::is_login(&account.email) {
                    "This QR hides after one minute. Anyone with a copy can read your synced data, including passwords, until you replace the code."
                } else {
                    "Only scan with your own device. This QR grants access to synced data, including passwords. It works once and expires in one minute."
                };
                return pane
                    .child(div().child("In Canopy on Android, open Settings → Sync → Join and scan this QR code."))
                    .child(row().justify_center().child(qr_image(qr.clone(), 288.)))
                    .child(div().child(warning))
                    .child(action("hide-qr", "Hide QR code", cx, |s,cx| s.prompt(None,cx)));
            }
            Prompt::Replace { next, .. } => (
                stack().gap(px(12.))
                    .child(label("Save your new sync code").font_weight(FontWeight::SEMIBOLD))
                    .child(div().child("Save this code and server outside Canopy. Keep the old code until the change succeeds."))
                    .child(code_card(form, next, cx))
                    .child(div().child("Replacing the code signs out all other devices. Your synced data stays intact. The old code and its QR will stop working.")),
                "I saved it. Replace code",
            ),
            Prompt::Rename(name) => (field(name, "Device name", None, form, cx), "Save"),
            Prompt::SignOut => (
                div().child("Sign out on this device? Your local trees will stay here."),
                "Sign out",
            ),
            Prompt::Remove(id) => {
                let device = account.devices.iter().find(|d| d.id == *id && !d.retired);
                let Some(device) = device else {
                    return pane.child("This device is no longer listed.").child(action(
                        "back",
                        "Back",
                        cx,
                        |s, cx| s.prompt(None, cx),
                    ));
                };
                let question = format!(
                    "Remove {} from sync? It will need to sign in again.",
                    device.name
                );
                (div().child(question), "Remove device")
            }
        };
        let confirm = action("confirm-sync", title, cx, Shell::confirm_prompt);
        let cancel = action("cancel-sync", "Cancel", cx, |s, cx| s.prompt(None, cx));
        return pane
            .child(body)
            .child(row().gap(px(8.)).child(confirm).child(cancel));
    }
    let sync = action("sync-now", "Sync now", cx, |s, cx| {
        s.submit_sync(SyncRequest::SyncNow, false, cx)
    })
    .bg(rgb(c.active))
    .text_color(rgb(c.ink));
    let out = action("sign-out", "Sign out", cx, |s, cx| {
        s.prompt(Some(Prompt::SignOut), cx)
    });
    pane = pane.child(row().gap(px(8.)).child(sync).child(out));
    if SyncCode::is_login(&account.email) {
        pane = pane.child(
            row()
                .gap(px(8.))
                .child(action("pair-device", "Pair with QR code", cx, |s, cx| {
                    s.prompt(Some(Prompt::EnterCode(CodeAction::Pair)), cx)
                }))
                .child(action("replace-code", "Replace sync code", cx, |s, cx| {
                    s.prompt(Some(Prompt::EnterCode(CodeAction::Replace)), cx)
                })),
        );
    } else {
        pane = pane.child(action(
            "pair-device",
            "Pair with QR code",
            cx,
            Shell::pair_email,
        ));
    }
    pane = pane.child(c.muted().child("Devices"));
    for (i, device) in account
        .devices
        .iter()
        .enumerate()
        .filter(|(_, d)| !d.retired)
    {
        let id = device.id;
        let name = device.name.clone();
        let mut line = row().gap(px(10.)).child(label(name.clone()).flex_1());
        if id == account.this_device {
            line = line.child(c.muted().child("This device")).child(action(
                "rename",
                "Rename",
                cx,
                move |s, cx| s.prompt(Some(Prompt::Rename(Address::selected(name.clone()))), cx),
            ));
        } else {
            line = line.child(action(("remove", i), "Remove", cx, move |s, cx| {
                s.prompt(Some(Prompt::Remove(id)), cx)
            }));
        }
        pane = pane.child(line);
    }
    pane
}

fn summary(status: &Status) -> String {
    match &status.state {
        State::Off => "Canopy encrypts your trees, bookmarks, saved passwords and saved page text before upload. Only use your own sync code.",
        State::Working => "Syncing…",
        State::UpToDate { .. } => "Up to date",
        State::Offline { pending, .. } => {
            return format!("Offline. Canopy will retry. {pending} changes pending.");
        }
        State::NeedsPassword { .. } if status.account.as_ref().is_some_and(|a| SyncCode::is_login(&a.email)) =>
            "Enter your saved sync code to reconnect.",
        State::NeedsPassword { reason } => match reason {
            PasswordReason::KeyringUnavailable => {
                "The system keyring is unavailable. Enter your sync password."
            }
            PasswordReason::PasswordChanged => "Your password changed. Enter the new password.",
            PasswordReason::AccountReset => "Your account was reset. Enter the new password.",
            PasswordReason::CopiedProfile => "Sign in to sync this copy as a new device.",
        },
        State::NeedsUpdate => "Update Canopy to continue syncing.",
        State::ClockAhead { device, .. } => {
            let name = status
                .account
                .as_ref()
                .and_then(|a| a.devices.iter().find(|d| d.id == *device))
                .map_or("another device", |d| d.name.as_str());
            return format!("Sync paused. Check the clock on {name}.");
        }
        State::Removed => "This device was removed from sync. Your local trees are still here.",
        State::Failed { message } => return message.clone(),
    }
    .into()
}

fn notice_text(notice: &Notice) -> String {
    match notice {
        Notice::RecoveryKey(_) => "A recovery key was generated.",
        Notice::PasswordChanged => "Your sync password changed.",
        Notice::SignedOut => "Signed out. Your local trees are still here.",
        Notice::SignedOutLocally => "Signed out locally. The server still lists this device until Canopy reconnects.",
        Notice::CredentialsNotSaved(why) => return format!("The keyring could not save your sign-in ({why}). Unlock sync again after restarting Canopy."),
        Notice::ClockSkew { .. } => "Another device's clock is ahead of this computer.",
        Notice::MoveUndone { .. } => "A conflicting move was saved in History.",
        Notice::NewDevice { .. } => "This copy now syncs as a new device.",
    }.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_and_replacement_require_a_saved_code_for_the_connected_group() {
        let server = SyncServer::parse("https://sync.example.test").unwrap();
        let code = SyncCode::generate(server.clone()).unwrap();
        let SyncRequest::SignIn { email, .. } = code.join() else {
            panic!()
        };
        let other = SyncCode::generate(server.clone()).unwrap();
        for action in [CodeAction::Pair, CodeAction::Replace] {
            assert!(
                action
                    .prepare(server.url(), &email, other.expose())
                    .is_err()
            );
            assert!(action.prepare(server.url(), &email, "").is_err());
        }
        assert!(matches!(
            CodeAction::Pair.prepare(server.url(), &email, code.expose()),
            Ok(Prompt::Pair(..))
        ));
        let Ok(Prompt::Replace { current, next }) =
            CodeAction::Replace.prepare(server.url(), &email, code.expose())
        else {
            panic!()
        };
        assert!(current.expose() == code.expose());
        assert!(matches!(
            current.rotate(&next, &email),
            Ok(SyncRequest::RotateCode { .. })
        ));
    }

    #[test]
    fn changing_method_discards_secrets_and_keeps_the_custom_destination() {
        let status = Status::default();
        let mut form = Form::new(&status, None, None);
        form.server = Address::selected("https://private.example".into());
        form.password.push_str("accidental paste");
        form.set_access(Access::Email);
        assert!(form.password.is_empty());
        form.email = Address::selected("old@example.org".into());
        form.password.push_str("email password");
        assert!(
            matches!(form.credentials(&status), Ok(SyncRequest::SignIn { email, server, .. })
            if email == "old@example.org" && server.host_str() == Some("private.example"))
        );
        form.set_access(Access::Code);
        assert!(form.credentials(&status).is_err());
    }

    #[test]
    fn copied_profile_joins_its_group_and_unlock_uses_the_bound_identity() {
        let server = SyncServer::parse("https://private.example").unwrap();
        let code = SyncCode::generate(server.clone()).unwrap();
        let SyncRequest::SignIn { email, .. } = code.join() else {
            panic!()
        };
        let bound = (server.url().clone(), email);
        let mut status = Status::default();
        let mut copy = Form::new(&status, Some(bound.clone()), Some(2));
        copy.password.push_str(code.expose());
        assert!(matches!(
            copy.credentials(&status),
            Ok(SyncRequest::SignIn { .. })
        ));

        status.state = State::NeedsPassword {
            reason: PasswordReason::KeyringUnavailable,
        };
        let mut locked = Form::new(&status, Some(bound), None);
        locked
            .password
            .push_str(SyncCode::generate(server).unwrap().expose());
        assert!(locked.credentials(&status).is_err());
        assert!(locked.password.is_empty());
        locked.password.push_str(code.expose());
        assert!(matches!(
            locked.credentials(&status),
            Ok(SyncRequest::Unlock { .. })
        ));
    }
}
