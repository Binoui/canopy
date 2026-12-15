use super::*;
use canopy::secret::Secret;
use canopy::sync::{
    Account, DeviceId, Notice, PasswordReason, Request as SyncRequest, State, Status, Zeroizing,
};

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Server,
    Email,
    Password,
    Leave,
}

enum Prompt {
    Rename(Address),
    Remove(DeviceId),
    SignOut,
}

pub(crate) struct Form {
    server: Address,
    email: Address,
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
            .unwrap_or_default();
        Self {
            server: Address::selected(server),
            email: Address::selected(email),
            bound,
            copied_tabs,
            retry_unlock: false,
            focus: if bound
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
        match (self.bound || self.unlock(status), self.copied_tabs) {
            (false, None) => &[Server, Email, Password],
            (false, Some(_)) => &[Server, Email, Password, Leave],
            (true, Some(_)) => &[Password, Leave],
            (true, None) => &[Password],
        }
    }

    fn credentials(&mut self, status: &Status) -> Result<SyncRequest, (Field, &'static str)> {
        self.retry_unlock = self.unlock(status);
        let target = if self.retry_unlock {
            None
        } else {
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
                    "Enter a server URL such as https://sync.example.org.",
                ))?;
            let email = self.email.text().trim();
            if email.is_empty() {
                return Err((Field::Email, "Enter your email address."));
            }
            Some((server, email.to_owned()))
        };
        if self.password.is_empty() {
            return Err((Field::Password, "Enter your sync password."));
        }
        let password = Secret::new(std::mem::take(&mut self.password));
        self.mask = Address::selected(String::new());
        Ok(match target {
            Some((server, email)) => SyncRequest::SignIn {
                server,
                email,
                password,
            },
            None => SyncRequest::Unlock { password },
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
            if let Some(Prompt::Rename(name)) = &mut form.prompt {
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
        } else if enter {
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
                self.sync_message = Some(error.into());
                cx.notify();
            }
        }
    }

    fn prompt(&mut self, prompt: Option<Prompt>, cx: &mut Context<Self>) {
        if let Mode::Sync(form) = &mut self.mode {
            form.prompt = prompt;
            cx.notify();
        }
    }

    fn confirm_prompt(&mut self, cx: &mut Context<Self>) {
        let Mode::Sync(form) = &mut self.mode else {
            return;
        };
        let Some(account) = connected(&self.sync_status) else {
            return;
        };
        let request = match &form.prompt {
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
        form.prompt = None;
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
            .child(div().text_color(rgb(color)).child(summary(status)))
            .when_some(self.sync_message.as_ref(), |p, message| {
                p.child(div().child(message.clone()))
            });
        if let Some(notice) = &status.notice {
            pane = pane.child(div().text_color(rgb(c.muted)).child(notice_text(notice)));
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
            pane = pane.child(label(format!("{}  ·  {}", account.email, account.server)));
            if !matches!(status.state, State::Working) {
                pane = pane.child(devices(account, form, cx));
            }
        } else if !matches!(status.state, State::Working) {
            pane = pane.child(sign_in(form, status, cx));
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

fn sign_in(form: &Form, status: &Status, cx: &mut Context<Shell>) -> Div {
    let c = colors(cx);
    use Field::*;
    let unlock = form.unlock(status);
    let mut pane = stack().gap(px(12.));
    if form.bound {
        let identity = format!("{}  ·  {}", form.email.text(), form.server.text());
        pane = pane.child(label(identity));
    } else if !unlock {
        pane = pane
            .child(field(&form.server, "Server URL", Some(Server), form, cx))
            .child(field(&form.email, "Email", Some(Email), form, cx));
    }
    pane = pane.child(field(&form.mask, "Password", Some(Password), form, cx));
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
        let trees = if n == 1 { "session" } else { "sessions" };
        let here = format!("Sign in and move {n} open {trees} here");
        let leave = "Sign in and leave sessions on the previous device";
        let hint = "Your previous browser stays signed in. Sessions you move here will appear under Elsewhere there. You can also leave them open on the previous device.";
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
        let title = if unlock { "Unlock sync" } else { "Sign in" };
        pane.child(choice("sign-in", title.into(), false, true, cx))
    }
}

fn devices(account: &Account, form: &Form, cx: &mut Context<Shell>) -> Div {
    let c = colors(cx);
    let mut pane = stack().gap(px(12.));
    if let Some(prompt) = &form.prompt {
        let (body, title) = match prompt {
            Prompt::Rename(name) => (field(name, "Device name", None, form, cx), "Save"),
            Prompt::SignOut => (
                div().child("Sign out on this device? Your local sessions will stay here."),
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
    pane = pane
        .child(row().gap(px(8.)).child(sync).child(out))
        .child(c.muted().child("Devices"));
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
        State::Off => "Sign in to sync your sessions across devices.",
        State::Working => "Syncing…",
        State::UpToDate { .. } => "Up to date",
        State::Offline { pending, .. } => {
            return format!("Offline. Canopy will retry. {pending} changes pending.");
        }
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
        State::Removed => "This device was removed from sync. Your local sessions are still here.",
        State::Failed { message } => return message.clone(),
    }
    .into()
}

fn notice_text(notice: &Notice) -> String {
    match notice {
        Notice::RecoveryKey(_) => "A recovery key was generated.",
        Notice::PasswordChanged => "Your sync password changed.",
        Notice::SignedOut => "Signed out. Your local sessions are still here.",
        Notice::SignedOutLocally => "Signed out locally. The server still lists this device until Canopy reconnects.",
        Notice::CredentialsNotSaved(why) => return format!("The keyring could not save your sign-in ({why}). Enter your password again after restarting Canopy."),
        Notice::ClockSkew { .. } => "Another device's clock is ahead of this computer.",
        Notice::MoveUndone { .. } => "A conflicting move was saved in History.",
        Notice::NewDevice { .. } => "This copy now syncs as a new device.",
    }.into()
}
