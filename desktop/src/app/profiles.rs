use super::*;
use canopy::profiles::{Profile as Entry, Profiles};
use canopy::{agent::Ask, instance::Reply};
use gpui::{Div, Entity, FontWeight, Stateful};
use std::collections::HashMap;

pub(super) struct Host {
    root: Profile,
    profiles: Profiles,
    store: platform::Store,
    pending: Vec<Url>,
    browser: Option<Entity<Shell>>,
    closing: HashMap<PathBuf, async_channel::Receiver<()>>,
    focus: FocusHandle,
    picker: Option<Picker>,
    root_lock: Option<std::rc::Rc<platform::RootInstance>>,
    private: Private,
}

enum Private {
    Closed,
    Opening,
    Open(gpui::AnyWindowHandle),
}

struct PrivateWindow(Option<Entity<Shell>>);

impl Render for PrivateWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.0.clone())
    }
}

struct Picker {
    index: usize,
    edit: Option<Edit>,
    error: Option<String>,
    scroll: gpui::ScrollHandle,
}

struct Edit {
    rename: Option<String>,
    name: Address,
}

impl platform::Listener {
    pub(super) fn serve<T: 'static>(
        self,
        window: &mut Window,
        cx: &mut Context<T>,
        open: fn(&mut T, &[Url], &mut Context<T>) -> Result<()>,
        ask: fn(&mut T, Ask, Reply, &mut Context<T>),
    ) -> gpui::Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            while self.readable().await.is_ok() {
                let result = this.update_in(cx, |owner, window, cx| {
                    let target = std::cell::RefCell::new((owner, cx));
                    self.answer(
                        |urls| {
                            window.activate_window();
                            let (owner, cx) = &mut *target.borrow_mut();
                            open(owner, urls, cx)
                        },
                        |command, reply| {
                            let (owner, cx) = &mut *target.borrow_mut();
                            ask(owner, command, reply, cx);
                        },
                    )
                });
                match result {
                    Err(_) => break,
                    Ok(Err(error)) => eprintln!("Canopy: {error:#}"),
                    Ok(Ok(())) => {}
                }
            }
        })
    }
}

impl Host {
    pub fn new(
        root: Profile,
        profiles: Profiles,
        store: platform::Store,
        (listener, guard): (platform::Listener, platform::InstanceGuard),
        urls: Vec<Url>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut listener_task = Some(listener.serve(
            window,
            cx,
            |host, urls, cx| {
                if host.picker.is_none()
                    && let Some(browser) = &host.browser
                {
                    browser.update(cx, |s, cx| s.open_urls(urls, cx))
                } else {
                    host.pending.extend_from_slice(urls);
                    Ok(())
                }
            },
            |host, ask, reply, cx| {
                if let Some(browser) = &host.browser {
                    browser.update(cx, |s, cx| s.answer(ask, reply, cx));
                } else {
                    reply.send(Err(anyhow::anyhow!("Choose a profile in Canopy first.")));
                }
            },
        ));
        let main = window.window_handle().window_id();
        let owner = cx.entity();
        cx.on_window_closed(move |cx, id| {
            if matches!(owner.read(cx).private, Private::Open(handle) if handle.window_id() == id) {
                owner.update(cx, |host, cx| {
                    host.private = Private::Closed;
                    host.quit_if_idle(cx);
                });
                return;
            }
            if id == main {
                listener_task.take();
            }
            if let Some(shell) = owner.read(cx).browser.clone() {
                shell.update(cx, |s, cx| {
                    s.closed_window(id, cx);
                    if id == main {
                        s.page.generation += 1;
                        s.begin_shutdown();
                    }
                });
            }
            if id == main {
                // Waiting for CEF in the close callback can leave the window frozen on screen.
                let closing = owner.read(cx).closing.clone();
                let owner = owner.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(100))
                        .await;
                    for done in closing.into_values() {
                        let _ = done.recv().await;
                    }
                    owner.update(cx, |host, cx| {
                        host.browser.take();
                        host.root_lock.take();
                        host.quit_if_idle(cx);
                    });
                })
                .detach();
            }
        })
        .detach();

        let mut host = Self {
            root,
            profiles,
            store,
            pending: urls,
            browser: None,
            closing: HashMap::new(),
            focus: cx.focus_handle(),
            picker: None,
            root_lock: Some(guard.into_root()),
            private: Private::Closed,
        };
        host.show(window, cx);
        if !host.profiles.ask_on_startup() {
            host.choose(window, cx);
        }
        host
    }

    fn quit_if_idle(&self, cx: &mut App) {
        if self.root_lock.is_none() && matches!(self.private, Private::Closed) {
            cx.defer(|cx| {
                platform::exit_deadline();
                cx.quit();
            });
        }
    }

    fn open_private(&mut self, filter: canopy::blocking::RequestBlocker, cx: &mut Context<Self>) {
        match self.private {
            Private::Opening => return,
            Private::Open(handle) => {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
                return;
            }
            Private::Closed => {}
        }
        self.private = Private::Opening;
        let owner = cx.entity();
        let options = super::window_options(cx);
        let open = cx.open_window(options, move |window, cx| {
            window.set_window_title("Private · Canopy");
            window
                .observe_window_display(|window, _| window.refresh())
                .detach();
            let shell = owner.update(cx, |host, cx| {
                host.private = Private::Open(window.window_handle());
                match Shell::open_profile(Workspace::Private(filter), host.store, window, cx) {
                    Ok(shell) => {
                        shell.update(cx, |s, cx| s.resume_profile(&[], cx));
                        Some(shell)
                    }
                    Err(error) => {
                        host.private_error(error, cx);
                        window.defer(cx, |window, _| window.remove_window());
                        None
                    }
                }
            });
            cx.new(|_| PrivateWindow(shell))
        });
        cx.spawn(async move |owner, cx| {
            if let Err(error) = open.await {
                let _ = owner.update(cx, |host, cx| {
                    host.private = Private::Closed;
                    host.private_error(error, cx);
                    host.quit_if_idle(cx);
                });
            }
        })
        .detach();
    }

    fn private_error(&self, error: anyhow::Error, cx: &mut App) {
        if let Some(browser) = &self.browser {
            browser.update(cx, |s, cx| {
                s.notice(format!("Could not open private window. {error}"));
                cx.notify();
            });
        }
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let index = self.profiles.active_index();
        let scroll = gpui::ScrollHandle::new();
        scroll.scroll_to_item(index);
        self.picker = Some(Picker {
            index,
            edit: None,
            error: None,
            scroll,
        });
        window.set_window_title("Profiles · Canopy");
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(browser) = &self.browser {
            browser.update(cx, |s, cx| {
                s.focus.focus(window, cx);
                if let Err(error) = s.open_urls(&self.pending, cx) {
                    s.failure(error.to_string(), cx);
                }
                if let Some(row) = s.current() {
                    window.set_window_title(&format!("{} · Canopy", row.label()));
                } else {
                    window.set_window_title("Canopy");
                }
                cx.notify();
            });
            self.pending.clear();
            self.picker = None;
            cx.notify();
        }
    }

    fn open(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        if self.browser.is_some() && self.profiles.active().id() == entry.id() {
            return Ok(());
        }
        let dir = entry.directory(self.root.directory());
        self.closing.retain(|_, done| !done.is_closed());
        ensure!(
            !self.closing.contains_key(&dir),
            "This profile is still saving. Try again in a moment."
        );
        if let Some(current) = &self.browser {
            ensure!(
                !current.read(cx).page.downloading(),
                "Wait for the current download to finish before switching profiles."
            );
        }
        let instance = if dir == self.root.directory() {
            None
        } else {
            Some(
                platform::launch(&dir, &[])?
                    .context("This profile is already open in another window.")?,
            )
        };
        let profile = Profile::in_directory(dir)?;
        let next = Shell::open_profile(
            Workspace::Regular {
                profile,
                instance,
                root_lock: self.root_lock.clone().context("Canopy is closing")?,
            },
            self.store,
            window,
            cx,
        )?;
        self.root.remember_default()?;
        self.profiles.select(entry.id())?;
        next.update(cx, |s, cx| s.resume_profile(&self.pending, cx));
        if let Some(previous) = self.browser.replace(next) {
            previous.update(cx, |s, cx| {
                s.page.generation += 1;
                s.closed_window(s.main_window.window_id(), cx);
                s.begin_shutdown();
                let run = s.page.take_run();
                let pusher = s.replication.take_pusher();
                let lock = s.profile_lock.take().map(|(_, lock)| lock);
                let (finished, done) = async_channel::bounded(1);
                if let Some(dir) = &s.dir {
                    self.closing.insert(dir.clone(), done);
                }
                // Keep the profile locked while Chromium flushes site data off the UI thread.
                cx.background_spawn(async move {
                    drop(run);
                    replication::Session::finish_stop(pusher);
                    drop(lock);
                    drop(finished);
                })
                .detach();
            });
        }
        self.pending.clear();
        Ok(())
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        if let Some(edit) = &picker.edit {
            let name = edit.name.text();
            if let Some(id) = &edit.rename {
                match self.profiles.rename(id, name) {
                    Ok(()) => {
                        picker.edit = None;
                        picker.error = None;
                    }
                    Err(e) => picker.error = Some(e.to_string()),
                }
                cx.notify();
                return;
            }
            if let Err(e) = self.profiles.create(name) {
                picker.error = Some(e.to_string());
                cx.notify();
                return;
            }
            picker.edit = None;
            picker.index = self.profiles.entries().len() - 1;
        }
        let entry = self.profiles.entries()[picker.index].clone();
        match self.open(&entry, window, cx) {
            Ok(()) => self.dismiss(window, cx),
            Err(error) => {
                self.focus.focus(window, cx);
                self.picker.as_mut().unwrap().error = Some(format!("{error:#}"));
                cx.notify();
            }
        }
    }

    fn edit(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let picker = self.picker.as_mut().unwrap();
        let entry = index.map(|i| &self.profiles.entries()[i]);
        picker.edit = Some(Edit {
            rename: entry.map(|p| p.id().to_owned()),
            name: entry
                .map(|p| Address::selected(p.name().to_owned()))
                .unwrap_or_default(),
        });
        picker.error = None;
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        let result = self.profiles.set_prompt(!self.profiles.ask_on_startup());
        self.picker.as_mut().unwrap().error = result.err().map(|e| e.to_string());
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let k = &event.keystroke;
        let ctrl = k.modifiers.control || k.modifiers.platform;
        let picker = self.picker.as_mut().unwrap();
        let count = self.profiles.entries().len();
        cx.notify();
        match k.key.as_str() {
            "q" if ctrl => window.remove_window(),
            "escape" if picker.edit.is_some() => {
                picker.edit = None;
                picker.error = None;
            }
            "escape" => self.dismiss(window, cx),
            "enter" if !event.is_held => self.choose(window, cx),
            _ if picker.edit.is_some() => {
                chrome::edit(&mut picker.edit.as_mut().unwrap().name, None, event, cx)
            }
            "n" if ctrl => self.edit(None, cx),
            "f2" => {
                let index = picker.index;
                self.edit(Some(index), cx);
            }
            "space" => self.toggle(cx),
            key => {
                picker.index = match key {
                    "home" => 0,
                    "end" => count - 1,
                    "up" => (picker.index + count - 1) % count,
                    "down" | "tab" => (picker.index + 1) % count,
                    _ => return,
                };
                picker.scroll.scroll_to_item(picker.index);
            }
        }
    }
}

/// Black or white, whichever reads better on a colour.
fn letter_on(color: u32) -> u32 {
    let part = |shift: u32| f32::from((color >> shift) as u8);
    if part(16) * 0.299 + part(8) * 0.587 + part(0) * 0.114 > 140. {
        0x0b0c0b
    } else {
        0xffffff
    }
}

fn avatar(entry: &Entry, size: f32, fill: u32, letter: u32) -> Div {
    div()
        .size(px(size))
        .rounded_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(fill))
        .text_color(rgb(letter))
        .text_size(px((size * 0.46).round()))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            entry
                .name()
                .chars()
                .next()
                .unwrap()
                .to_uppercase()
                .to_string(),
        )
}

impl Shell {
    pub(super) fn open_private(&mut self, cx: &mut Context<Self>) {
        if self.is_private() {
            return self.open(Scope::Search(PaletteScope::NewTree), false, cx);
        }
        let filter = self.page.blocker.clone();
        let _ = self
            .host
            .update(cx, |host, cx| host.open_private(filter, cx));
    }

    pub(super) fn show_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_private() {
            return;
        }
        self.exit_fullscreen(true, cx);
        let _ = self.host.update(cx, |h, cx| h.show(window, cx));
    }

    pub(super) fn profile_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let host = self.host.upgrade().unwrap();
        let profiles = &host.read(cx).profiles;
        let entry = profiles.active();
        let c = chrome::colors(cx);
        let tip = format!("{} · Switch profile    Ctrl+Shift+P", entry.name());
        // A colour only helps to tell profiles apart.
        let (fill, letter) = if profiles.entries().len() > 1 {
            (entry.color(), letter_on(entry.color()))
        } else {
            (c.hover, c.text)
        };
        div()
            .id("profiles")
            .size(px(28.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(c.border)))
            .tooltip(move |_, cx| cx.new(|_| chrome::Tip(tip.clone())).into())
            .on_click(cx.listener(|s, _, w, cx| s.show_profiles(w, cx)))
            .child(avatar(entry, 24., fill, letter))
    }
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(picker) = &self.picker else {
            return self.browser.as_ref().unwrap().clone().into_any_element();
        };
        let c = chrome::colors(cx);
        let row = || div().flex().items_center().gap(px(12.));
        let action = |id: &'static str| {
            row()
                .id(id)
                .rounded(px(8.))
                .h(px(32.))
                .px(px(12.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(c.hover)))
        };
        let mut card = c
            .panel(14.)
            .flex()
            .flex_col()
            .w(px(416.))
            .p(px(20.))
            .gap(px(12.));
        let title = |label: &'static str| {
            div()
                .flex_1()
                .text_size(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label)
        };
        if let Some(edit) = &picker.edit {
            let rename = edit.rename.is_some();
            card = card
                .child(title(if rename {
                    "Rename profile"
                } else {
                    "Add profile"
                }))
                .child(c.field().h(px(40.)).px(px(12.)).child(chrome::editor(
                    &edit.name,
                    "Profile name",
                    cx,
                )))
                .child(
                    row()
                        .justify_end()
                        .child(action("cancel").child("Cancel").on_click(cx.listener(
                            |h, _, _, cx| {
                                let p = h.picker.as_mut().unwrap();
                                p.edit = None;
                                p.error = None;
                                cx.notify();
                            },
                        )))
                        .child(
                            action("save")
                                .bg(rgb(c.active))
                                .text_color(rgb(c.ink))
                                .child(if rename { "Save" } else { "Create and switch" })
                                .on_click(cx.listener(|h, _, window, cx| h.choose(window, cx))),
                        ),
                );
        } else {
            card = card.child(row().child(title("Who's browsing?")).when(
                self.browser.is_some(),
                |head| {
                    head.child(
                        action("close")
                            .child("Close")
                            .on_click(cx.listener(|h, _, window, cx| h.dismiss(window, cx))),
                    )
                },
            ));
            let mut rows = div()
                .id("profile-list")
                .overflow_y_scroll()
                .track_scroll(&picker.scroll)
                .max_h(px(
                    (f32::from(window.viewport_size().height) - 280.).max(100.)
                ));
            let selected = self.profiles.active_index();
            for (i, p) in self.profiles.entries().iter().enumerate() {
                let active = selected == i;
                rows = rows.child(
                    row()
                        .id(("profile", i))
                        .h(px(52.))
                        .px(px(12.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .when(i == picker.index, |s| s.bg(rgb(c.active)))
                        .hover(move |s| s.bg(rgb(c.hover)))
                        .on_click(cx.listener(move |h, _, window, cx| {
                            h.picker.as_mut().unwrap().index = i;
                            h.choose(window, cx);
                        }))
                        .child(avatar(p, 32., p.color(), letter_on(p.color())))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .font_weight(FontWeight(550.))
                                .child(p.name().to_owned()),
                        )
                        .when(active, |s| {
                            s.child(div().text_size(px(12.)).text_color(rgb(c.ink)).child(
                                if self.browser.is_some() {
                                    "Current"
                                } else {
                                    "Last used"
                                },
                            ))
                        })
                        .child(
                            div()
                                .id(("rename-profile", i))
                                .text_size(px(12.))
                                .text_color(rgb(c.muted))
                                .py_2()
                                .px_1()
                                .hover(move |s| s.text_color(rgb(c.text)).underline())
                                .child("Rename")
                                .on_click(cx.listener(move |h, _, _, cx| {
                                    cx.stop_propagation();
                                    h.edit(Some(i), cx);
                                })),
                        ),
                );
            }
            let ask = self.profiles.ask_on_startup();
            card = card
                .child(rows)
                .child(
                    action("add-profile")
                        .text_color(rgb(c.ink))
                        .child(chrome::icon("plus", 16., c.ink))
                        .child("Add profile")
                        .on_click(cx.listener(|h, _, _, cx| h.edit(None, cx))),
                )
                .child(div().h(px(1.)).bg(rgb(c.border)))
                .child(
                    action("ask")
                        .child(div().flex_1().child("Ask at startup"))
                        .child(chrome::switch(ask, cx))
                        .on_click(cx.listener(|h, _, _, cx| h.toggle(cx))),
                );
        }
        if let Some(error) = &picker.error {
            card = card.child(div().text_color(rgb(c.danger)).child(error.clone()));
        }
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .font_family(super::FONT)
            .text_size(px(13.))
            .text_color(rgb(c.text))
            .bg(rgb(c.chrome))
            .child(card)
            .into_any_element()
    }
}
