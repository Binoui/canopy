use super::*;
use canopy::{
    address::WebOrigin,
    days::now_ms,
    logins::{Login, autofill::Answer, provider::ConfiguredProvider},
};

pub(crate) enum Panel {
    Choose { offer: u64, index: usize },
    Save(u64),
    Message(String),
}

impl Shell {
    pub(crate) fn apply_provider(&mut self, logins: logins::LoginsUi) {
        self.suggestions = None;
        self.logins = logins;
        self.login_panel = None;
        self.configure_logins();
    }

    pub(crate) fn configure_logins(&mut self) {
        let enabled = self.provider_enabled() && self.replication.logins.is_some();
        self.page
            .send(if enabled { "logins on" } else { "logins off" }.into());
    }

    pub(super) fn provider_enabled(&self) -> bool {
        self.provider == ConfiguredProvider::Vault || self.logins.uses_helper()
    }

    pub(crate) fn reset_logins(&mut self) {
        self.suggestions = None;
        self.logins.new_document();
        self.login_panel = None;
    }

    pub(crate) fn close_login_picker(&mut self) {
        if matches!(self.login_panel, Some(Panel::Choose { .. })) {
            self.login_panel = None;
        }
    }

    fn login_document(&self) -> Option<u32> {
        self.popup.as_ref().map(|p| p.document).or(self.document)
    }

    fn login_page(&self) -> Option<&Url> {
        self.secure_form_page().filter(|_| self.provider_enabled())
    }

    pub(super) fn secure_form_page(&self) -> Option<&Url> {
        self.document?;
        if self.loading.is_some() || self.error.is_some() {
            return None;
        }
        let page = match &self.popup {
            Some(p) => p.url.as_ref()?,
            None => self.tree.location()?,
        };
        let local = match page.host()? {
            url::Host::Ipv4(ip) => ip.is_loopback(),
            url::Host::Ipv6(ip) => ip.is_loopback(),
            url::Host::Domain(host) => host == "localhost" || host.ends_with(".localhost"),
        };
        (page.scheme() == "https" || (page.scheme() == "http" && local)).then_some(page)
    }

    pub(crate) fn login_event(&mut self, event: Event, cx: &mut Context<Self>) {
        let (doc, site) = match &event {
            Event::Fields {
                document, origin, ..
            }
            | Event::Sent {
                document, origin, ..
            }
            | Event::Filled {
                document, origin, ..
            } => (*document, origin),
            _ => return,
        };
        let Some(page) = self.login_page() else {
            return;
        };
        let Some(origin) = WebOrigin::of(page) else {
            return;
        };
        if Some(doc) != self.login_document() || site != origin.as_str() {
            return;
        }
        let Some(vault) = self.replication.logins.as_ref() else {
            return;
        };
        match event {
            Event::Fields {
                username,
                password,
                asks,
                ..
            } => {
                let old = self.logins.deadline();
                self.logins.fields(
                    vault,
                    page.clone(),
                    username && (!asks || password),
                    password,
                    asks,
                );
                self.update_login_panel(old, cx);
            }
            Event::Sent {
                username, password, ..
            } if !password.expose().is_empty() => {
                self.logins.sent(Login {
                    origin,
                    username,
                    password,
                    last_used: now_ms(),
                });
            }
            Event::Filled { success: false, .. } => {
                self.login_panel = Some(Panel::Message(
                    "The sign-in fields changed. Try again.".into(),
                ));
            }
            _ => {}
        }
    }

    pub(crate) fn helper_reply(&mut self, reply: logins::Response, cx: &mut Context<Self>) {
        let Some(vault) = self.replication.logins.as_ref() else {
            return;
        };
        let old = self.logins.deadline();
        if let Err(error) = self.logins.reply(vault, reply) {
            self.login_panel = Some(Panel::Message(error.to_string()));
        }
        self.update_login_panel(old, cx);
        cx.notify();
    }

    fn update_login_panel(&mut self, old: Option<std::time::Instant>, cx: &mut Context<Self>) {
        self.close_login_picker();
        if let Some(deadline) = self.logins.deadline()
            && Some(deadline) != old
            && let Some(save) = &self.logins.save
        {
            let id = save.id;
            self.login_panel = Some(Panel::Save(id));
            cx.spawn(async move |this, cx| {
                async_io::Timer::at(deadline).await;
                let _ = this.update(cx, |this, cx| {
                    this.logins.sweep();
                    if matches!(this.login_panel, Some(Panel::Save(current)) if current == id) {
                        this.login_panel = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    pub(super) fn fill_login(
        &mut self,
        offer: u64,
        index: usize,
        ticket: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.login_panel = None;
        if let (Some(document), Some(origin), Some(vault)) = (
            self.login_document(),
            self.login_page().and_then(WebOrigin::of),
            self.replication.logins.as_ref(),
        ) {
            let fill =
                self.logins
                    .pick(vault, &origin, offer, index)
                    .and_then(|(user, password)| {
                        self.page.run().context("Chromium stopped.")?.page.fill(
                            document,
                            &origin,
                            &user,
                            password.as_ref(),
                            ticket,
                        )?;
                        Ok(())
                    });
            if let Err(error) = fill {
                self.login_panel = Some(Panel::Message(error.to_string()));
            }
        }
        cx.notify();
    }

    fn choose_login(&mut self, offer: u64, cx: &mut Context<Self>) {
        if self.login_page().is_none() {
            return;
        }
        let Some((id, names)) = &self.logins.accounts else {
            return;
        };
        if *id != offer {
            return;
        }
        self.suggestions = None;
        if names.len() == 1 {
            self.fill_login(offer, 0, None, cx);
        } else {
            self.login_panel = Some(Panel::Choose { offer, index: 0 });
            cx.notify();
        }
    }

    fn answer_login(&mut self, id: u64, answer: Answer, cx: &mut Context<Self>) {
        self.login_panel = None;
        if let Some(vault) = self.replication.logins.as_ref()
            && let Err(error) = self.logins.answer(vault, id, answer)
        {
            self.login_panel = Some(Panel::Message(error.to_string()));
        }
        cx.notify();
    }

    pub(crate) fn login_key(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let shortcut = ctrl && shift && key == "l";
        if self.login_page().is_none() {
            return shortcut;
        }
        if shortcut {
            if let Some((id, _)) = self.logins.accounts {
                self.choose_login(id, cx);
            } else if self.logins.locked.is_some() {
                self.logins.unlock();
            } else if let Some(save) = &self.logins.save {
                self.login_panel = Some(Panel::Save(save.id));
            } else {
                self.login_panel = Some(Panel::Message(
                    if self.replication.logins.is_none() {
                        "Canopy couldn't open the login vault."
                    } else {
                        "No saved login matches this form."
                    }
                    .into(),
                ));
            }
            return true;
        }
        if ctrl {
            return false;
        }
        if key == "escape" && self.login_panel.take().is_some() {
            return true;
        }
        if let Some(Panel::Choose { offer, index }) = &mut self.login_panel
            && let Some((_, names)) = &self.logins.accounts
        {
            match key {
                "up" | "down" => *index = step(*index, key == "up", names.len()),
                "enter" => {
                    let (offer, index) = (*offer, *index);
                    self.fill_login(offer, index, None, cx);
                }
                _ => return false,
            }
            return true;
        }
        false
    }

    pub(super) fn login_button(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let c = colors(cx);
        self.login_page()?;
        let (title, chip) = if let Some(save) = &self.logins.save {
            let id = save.id;
            let name = if save.update {
                "Update login?"
            } else {
                "Save login?"
            };
            (
                name.to_owned(),
                button("save-login", cx, move |s, cx| {
                    s.login_panel = Some(Panel::Save(id));
                    cx.notify();
                }),
            )
        } else if let Some(name) = &self.logins.locked {
            (
                format!("Unlock {name}"),
                button("unlock", cx, |s, _| s.logins.unlock()),
            )
        } else {
            let (id, names) = self.logins.accounts.as_ref()?;
            let offer = *id;
            let name = match names.as_slice() {
                [name] if !name.is_empty() => name.clone(),
                _ => "Logins".into(),
            };
            (
                name,
                button("logins", cx, move |s, cx| s.choose_login(offer, cx)),
            )
        };
        Some(
            chip.h(px(28.))
                .flex_shrink_0()
                .max_w(px(155.))
                .px(px(8.))
                .bg(rgb(c.active))
                .text_color(rgb(c.ink))
                .child(icon("key", 15., c.ink))
                .when(!narrow, |b| b.child(label(title))),
        )
    }

    pub(crate) fn login_popup(&self, cx: &mut Context<Self>) -> Option<Div> {
        let c = colors(cx);
        if !matches!(self.mode, Mode::Read) {
            return None;
        }
        let panel = self.login_panel.as_ref()?;
        self.login_page()?;
        let pane = c
            .panel(12.)
            .flex()
            .flex_col()
            .absolute()
            .top(self.site_prompt_top())
            .right(px(HANG))
            .w(px(332.))
            .p(px(14.))
            .gap(px(10.))
            .text_size(px(13.))
            .occlude();
        let header = |title: &str, cx: &mut Context<Self>| {
            panel_head(title.to_owned(), "close-logins", cx, |s, cx| {
                s.login_panel = None;
                cx.notify();
            })
        };
        Some(match panel {
            Panel::Message(text) => pane.child(header(text, cx)),
            Panel::Save(id) => {
                let save = self.logins.save.as_ref().filter(|s| s.id == *id)?;
                let id = *id;
                let head = if save.update {
                    "Update this password?"
                } else {
                    "Save this login?"
                };
                let pane = pane.child(header(head, cx));
                let mut choice = |name: &'static str, answer| {
                    let accept = matches!(answer, Answer::Save);
                    labeled(name, name, accept, false, cx, move |s, cx| {
                        s.answer_login(id, answer, cx)
                    })
                };
                let action = if save.update { "Update" } else { "Save" };
                pane.child(
                    label(format!("{} · {}", save.site, save.keeper)).text_color(rgb(c.muted)),
                )
                .when(!save.username.is_empty(), |v| {
                    v.child(label(save.username.clone()))
                })
                .child(
                    row()
                        .gap(px(6.))
                        .child(choice(action, Answer::Save))
                        .child(choice("Not now", Answer::NotNow))
                        .child(choice("Never for this site", Answer::Never)),
                )
            }
            Panel::Choose { offer, index } => {
                let (id, names) = self.logins.accounts.as_ref().filter(|(i, _)| i == offer)?;
                let id = *id;
                let items = stack()
                    .id("login-list")
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .children(names.iter().enumerate().map(|(i, name)| {
                        button(("login", i), cx, move |s, cx| s.fill_login(id, i, None, cx))
                            .h(px(32.))
                            .px(px(9.))
                            .rounded(px(6.))
                            .flex_shrink_0()
                            .when(i == *index, |b| b.bg(rgb(c.active)).text_color(rgb(c.ink)))
                            .child(label(if name.is_empty() {
                                "Saved password".into()
                            } else {
                                name.clone()
                            }))
                    }));
                pane.child(header("Choose a login", cx))
                    .child(
                        label(self.login_page()?.origin().ascii_serialization())
                            .text_color(rgb(c.muted)),
                    )
                    .child(items)
            }
        })
    }
}
