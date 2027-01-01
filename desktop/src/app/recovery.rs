use super::*;
use async_channel::Receiver;
use canopy::blocking::RequestBlocker;
use canopy_desktop::page::Frames;

pub(super) struct HelperRun {
    pub page: Page,
    pub transfers: downloads::Transfers,
    pub print_socket: std::os::unix::net::UnixDatagram,
    pub share_socket: std::os::unix::net::UnixDatagram,
    pub uploads: Option<platform::uploads::Uploads>,
}

pub(super) struct Streams {
    events: Receiver<Event>,
    frames: Frames,
    disconnected: Receiver<()>,
    audio_errors: Receiver<String>,
}

enum State {
    Live(Box<HelperRun>),
    Reaping,
    Stopped,
}

pub(super) struct Connection {
    helper: platform::Helper,
    pub blocker: RequestBlocker,
    state: State,
    pub generation: u64,
    retried: Option<VisitId>,
}

impl HelperRun {
    fn start(
        helper: &platform::Helper,
        blocker: &RequestBlocker,
        software: bool,
    ) -> Result<(State, capture::Capture, Streams)> {
        let mut command = helper.browser();
        let transfers = downloads::Transfers::attach(&mut command, helper)?;
        let uploads = match helper {
            platform::Helper::Profile(_) => Some(platform::uploads::Uploads::attach(&mut command)?),
            platform::Helper::Private => None,
        };
        let disconnected = platform::filter::attach(&mut command, blocker.clone())?;
        let audio_errors = platform::audio::attach(&mut command)?;
        let capture = capture::Capture::attach(&mut command)?;
        let print_socket = platform::printing::transport::attach(&mut command)?;
        let share_socket = platform::screen_share::attach(&mut command)?;
        let (page, frames) = if software {
            Page::spawn(command)
        } else {
            Page::spawn_cef(command)
        }
        .context("Start the CEF helper")?;
        let streams = Streams {
            events: page.events.clone(),
            frames,
            disconnected,
            audio_errors,
        };
        Ok((
            State::Live(Box::new(Self {
                page,
                transfers,
                print_socket,
                share_socket,
                uploads,
            })),
            capture,
            streams,
        ))
    }
}

impl Connection {
    pub fn new(
        helper: platform::Helper,
        blocker: RequestBlocker,
    ) -> Result<(Self, capture::Capture, Streams)> {
        let (state, capture, streams) = HelperRun::start(&helper, &blocker, false)?;
        Ok((
            Self {
                helper,
                blocker,
                state,
                generation: 0,
                retried: None,
            },
            capture,
            streams,
        ))
    }

    pub fn run(&mut self) -> Option<&mut HelperRun> {
        match &mut self.state {
            State::Live(run) => Some(run),
            _ => None,
        }
    }

    pub fn send(&mut self, command: String) {
        if let Some(run) = self.run() {
            run.page.send(command);
        }
    }

    pub fn begin_close(&mut self) {
        if let Some(run) = self.run() {
            run.page.begin_close();
        }
    }

    pub fn take_run(&mut self) -> Option<Box<HelperRun>> {
        match std::mem::replace(&mut self.state, State::Stopped) {
            State::Live(run) => Some(run),
            _ => None,
        }
    }

    pub fn transfers(&self) -> Option<&downloads::Transfers> {
        match &self.state {
            State::Live(run) if run.transfers.is_active() => Some(&run.transfers),
            _ => None,
        }
    }

    pub fn downloading(&self) -> bool {
        self.transfers().is_some()
    }
}

enum Output {
    Event(Event),
    Frame(Update),
}

impl Shell {
    pub(super) fn watch_helper(
        &mut self,
        streams: Streams,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let generation = self.page.generation;
        self.blocking.disconnected = false;
        self.watch_imports(cx);
        cx.spawn(async move |this, cx| {
            if let Ok(message) = streams.audio_errors.recv().await {
                let _ = this.update(cx, |app, cx| {
                    if app.page.generation == generation {
                        app.notice(message);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let _ = streams.disconnected.recv().await;
            let _ = this.update(cx, |app, cx| {
                if app.page.generation == generation {
                    app.blocking.disconnected = true;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(output) = futures_lite::future::or(
                async { streams.events.recv().await.map(Output::Event) },
                async { streams.frames.recv().await.map(Output::Frame) },
            )
            .await
            {
                let current = this.update_in(cx, |app, window, cx| {
                    if app.page.generation != generation {
                        return false;
                    }
                    match output {
                        Output::Frame(frame) => app.paint(frame, cx),
                        Output::Event(Event::Text {
                            document,
                            request,
                            text,
                        }) => app.receive_text(document, request, text),
                        Output::Event(Event::Scroll { document, y }) => {
                            app.record_scroll(document, y, cx)
                        }
                        Output::Event(event) => {
                            if let Err(error) = app.observe(event, window, cx) {
                                app.failure(error.to_string(), cx);
                            }
                            cx.notify();
                        }
                    }
                    true
                });
                if !matches!(current, Ok(true)) {
                    return;
                }
            }
            let _ = this.update_in(cx, |app, _, cx| app.lost(generation, cx));
        })
        .detach();
    }

    fn restorable(&self, document: u32) -> Option<VisitId> {
        let page = self.live_pages.iter().find(|p| p.document == document)?;
        let visit = page.committed.visit;
        let saved = self.forest.visit(visit)?;
        (page.history.confirmed_get && saved.url == page.committed.page_url).then_some(visit)
    }

    fn active_get(&self) -> Option<VisitId> {
        if self.loading.is_some() || self.tree.pending() {
            return None;
        }
        self.restorable(self.document?)
            .filter(|&v| Some(v) == self.forest.current())
    }

    fn recover_get(&mut self, peer: Option<VisitId>, cx: &mut Context<Self>) {
        self.navigate(Act::Reload, cx);
        if let Some(load) = self.loading.as_mut() {
            load.panes = PaneRestore::AfterCrash { peer };
        }
    }

    fn clear_active(&mut self, cx: &mut Context<Self>) {
        self.blur_keyboard();
        self.document = None;
        self.tree.failed();
        self.loading = None;
        self.pending_page = None;
        self.popup = None;
        if let Some(frame) = self.popup_frame.take() {
            cx.drop_image(frame.image, None);
        }
        self.web_drag = None;
        self.panes.menu = None;
        self.end_reading();
        self.reset_logins();
    }

    fn recovery_error(&mut self, message: &str) {
        if self.tree.view.native().is_some() {
            self.error = None;
            return;
        }
        self.error = Some(Failure {
            message: if self.forest.current().is_some() {
                message.into()
            } else {
                "Chromium stopped. Enter an address to try again.".into()
            },
            address: self.tree.location().cloned(),
        });
    }

    fn lost(&mut self, generation: u64, cx: &mut Context<Self>) {
        if self.page.generation != generation {
            return;
        }
        self.text_reads.cancel(None);
        if let chrome::settings::data::Status::Clearing(request) = self.clearing {
            self.cleared(request, false);
        }
        self.close_inspector(cx);
        self.page.generation += 1;
        let restart = generation == 0;
        let restore = restart && self.active_get().is_some();
        let peer = self
            .panes
            .other
            .doc
            .filter(|_| self.panes.other.loading.is_none())
            .and_then(|doc| self.restorable(doc));
        let State::Live(run) = std::mem::replace(&mut self.page.state, State::Reaping) else {
            return;
        };
        self.close_download_progress();
        self.exit_fullscreen(false, cx);
        self.capture.stop();
        self.shares.clear();
        self.passkey = None;
        self.permissions.shutdown();
        self.drop_background();
        self.clear_active(cx);
        self.clear_reference(cx);
        self.panes.other.view.flush_scroll(&mut self.tree.browser);
        self.panes.other = Default::default();
        self.panes.viewports.clear();
        self.panes.editor = None;
        self.live_pages.clear();
        self.apply_mute();
        self.surfaces.clear(cx);
        if let Some(frame) = self.widget.take() {
            cx.drop_image(frame.image, None);
        }
        self.ended_widget = 0;
        self.dialogs.clear();
        self.prints.clear();
        self.auth = None;
        self.closing.clear();
        self.recovery_error(if restart {
            "Chromium stopped. Press Ctrl+R to load the page again."
        } else {
            "Chromium stopped again. Press Ctrl+R to restart it."
        });
        if restore {
            self.recover_get(peer, cx);
        }
        let reaped = cx.background_spawn(async move { drop(run) });
        self.restart_after(Some(reaped), restart, cx);
        cx.notify();
    }

    pub(super) fn ensure_helper(&mut self, cx: &mut Context<Self>) {
        if matches!(self.page.state, State::Stopped) {
            self.page.state = State::Reaping;
            self.restart_after(None, true, cx);
        }
    }

    fn restart_after(
        &mut self,
        reaped: Option<gpui::Task<()>>,
        restart: bool,
        cx: &mut Context<Self>,
    ) {
        let main = self.main_window;
        let generation = self.page.generation;
        cx.spawn(async move |this, cx| {
            if let Some(reaped) = reaped {
                reaped.await;
            }
            let _ = main.update(cx, |_, window, cx| {
                let _ = this.update(cx, |app, cx| {
                    if app.page.generation != generation {
                        return;
                    }
                    app.page.state = State::Stopped;
                    if !restart && app.loading.is_none() {
                        return;
                    }
                    match HelperRun::start(&app.page.helper, &app.page.blocker, true) {
                        Ok((state, capture, streams)) => {
                            app.page.state = state;
                            app.capture = capture;
                            app.watch_helper(streams, window, cx);
                            app.apply_theme(cx);
                            app.configure_logins();
                            if app.tree.view.native().is_some() && app.loading.is_none() {
                                app.page.send("native 0".into());
                                app.restore_other_page();
                            }
                        }
                        Err(error) => {
                            app.tree.failed();
                            app.loading = None;
                            app.recovery_error(&format!(
                                "Could not restart Chromium. {error}. Press Ctrl+R to retry."
                            ));
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(super) fn crashed(&mut self, document: u32, request: u32, cx: &mut Context<Self>) {
        self.background.crashed(request);
        let active = self.document == Some(document);
        let restore = self
            .active_get()
            .filter(|&visit| active && request == 0 && self.page.retried != Some(visit));
        let affected = |load: &Load| {
            request == load.id
                || match load.target {
                    Target::Select {
                        document: owner, ..
                    }
                    | Target::Reload {
                        document: owner, ..
                    }
                    | Target::Traverse {
                        document: owner, ..
                    } => owner == document,
                    _ => false,
                }
        };
        if self.reference_doc() == Some(document)
            || self
                .panes
                .reference
                .as_ref()
                .and_then(|r| r.page.loading.as_ref())
                .is_some_and(affected)
        {
            self.clear_reference(cx);
            self.notice("A reference page stopped. Select it to reopen it.".into());
        }
        if self.panes.other.doc == Some(document)
            || self.panes.other.loading.as_ref().is_some_and(affected)
        {
            if self.panes.other.doc == Some(document) {
                self.panes.other.doc = None;
            }
            self.peer_failure("The page stopped. Select it to reopen it.".into());
        }
        self.end_document(document, cx);
        self.surfaces.release(document, cx);
        self.panes.viewports.remove(&document);
        self.prune_surfaces(cx);
        self.apply_mute();
        if active {
            self.cancel();
            self.clear_active(cx);
            if let Some(visit) = restore {
                self.page.retried = Some(visit);
                self.recover_get(
                    self.other_visit().filter(|id| self.doc_for(*id).is_some()),
                    cx,
                );
            } else {
                self.recovery_error("The page stopped. Press Ctrl+R to load it again.");
            }
        } else if self.loading.as_ref().is_some_and(affected) {
            self.cancel();
            if self.document.is_some() {
                self.notice("The new page stopped. Try opening it again.".into());
            } else {
                self.recovery_error("The page stopped. Press Ctrl+R to try again.");
            }
        }
    }
}
