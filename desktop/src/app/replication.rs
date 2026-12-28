use super::*;
use canopy::{
    browser::Browser,
    logins::Logins,
    sync::{
        DeviceKind, DeviceLabel, Installation, ProfileAccount, Request as SyncRequest, Start,
        State, Sync,
    },
};
use std::sync::Arc;

fn default_interface(routes: &str) -> Option<&str> {
    routes
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let interface = fields.next()?;
            let destination = fields.next()?;
            let flags = u32::from_str_radix(fields.nth(1)?, 16).ok()?;
            let metric = fields.nth(2)?.parse::<u32>().ok()?;
            let mask = fields.next()?;
            (destination == "00000000" && mask == "00000000" && flags & 1 != 0)
                .then_some((metric, interface))
        })
        .min_by_key(|&(metric, _)| metric)
        .map(|(_, interface)| interface)
}

fn wifi_route() -> bool {
    std::fs::read_to_string("/proc/net/route").is_ok_and(|routes| {
        default_interface(&routes).is_some_and(|net| {
            Path::new("/sys/class/net")
                .join(net)
                .join("wireless")
                .is_dir()
        })
    })
}

#[derive(Default)]
pub(super) struct Session {
    engine: Option<Sync>,
    installation: Option<Installation>,
    pub(super) logins: Option<Logins>,
    stopping: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    pub fn start(
        dir: &Path,
        browser: &Browser,
        store: platform::Store,
    ) -> Result<(Self, async_channel::Receiver<()>)> {
        let (wake, wakes) = async_channel::bounded(1);
        let installation = platform::installation(dir);
        let (secrets, logins) = store.open(dir);
        let engine = Sync::start_for_profile(
            Start {
                device: DeviceLabel {
                    name: "Canopy".to_owned(),
                    kind: DeviceKind::Desktop,
                },
                secrets,
                wake: Arc::new(move || {
                    let _ = wake.try_send(());
                }),
                installation: installation.clone(),
            },
            browser,
        )?;
        if let Some(vault) = &logins {
            vault.set_wake(engine.poker());
        }
        Ok((
            Self {
                engine: Some(engine),
                installation,
                logins,
                stopping: None,
            },
            wakes,
        ))
    }

    pub fn poke(&self) {
        if let Some(engine) = &self.engine {
            engine.poke();
        }
    }

    pub fn request(&self, request: SyncRequest) {
        if let Some(engine) = &self.engine {
            engine.request(request);
        }
    }

    pub fn foreground(&self, active: bool) {
        self.request(SyncRequest::Foreground(active));
    }

    pub fn begin_stop(&mut self) {
        if self.stopping.is_none() {
            self.stopping = self.engine.as_ref().and_then(Sync::stop);
        }
    }

    pub fn take_pusher(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.begin_stop();
        self.stopping.take()
    }

    // A keyring prompt must not hold the instance socket indefinitely. Unsent changes stay in the outbox.
    pub fn finish_stop(pusher: Option<std::thread::JoinHandle<()>>) {
        let Some(pusher) = pusher else {
            return;
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !pusher.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if pusher.is_finished() {
            let _ = pusher.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        Self::finish_stop(self.take_pusher());
    }
}

impl Shell {
    pub(super) fn open_sync(&mut self, cx: &mut Context<Self>) {
        if self.replication.engine.is_none() {
            return;
        }
        self.exit_fullscreen(true, cx);
        match ProfileAccount::read(&self.tree.browser, self.replication.installation.as_ref()) {
            Ok(binding) => {
                let copied = binding.as_ref().is_some_and(|p| p.copied)
                    || matches!(
                        self.sync_status.state,
                        State::NeedsPassword {
                            reason: canopy::sync::PasswordReason::CopiedProfile
                        }
                    );
                let form = chrome::account::Form::new(
                    &self.sync_status,
                    binding.map(|account| (account.server, account.email)),
                    copied.then(|| self.forest.tabs().len()),
                );
                self.mode = Mode::Sync(Box::new(form));
                if self.replication.logins.is_none() {
                    self.sync_message =
                        Some("The login vault could not open. Saved passwords won’t sync.".into());
                }
            }
            Err(error) => self.sync_message = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn submit_sync(
        &mut self,
        request: SyncRequest,
        move_tabs: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(engine) = &self.replication.engine else {
            return;
        };
        self.sync_message = None;
        if matches!(request, SyncRequest::SignIn { .. })
            && let Err(error) = engine.review_tabs(&mut self.tree.browser, move_tabs)
        {
            self.sync_message = Some(error.to_string());
            cx.notify();
            return;
        }
        engine.request(request);
        cx.notify();
    }

    pub(super) fn pump_sync(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let Some(engine) = &self.replication.engine else {
            return Ok(());
        };
        if self.tree.browser.image_settings()?.download == canopy::browser::ImageDownload::Wifi {
            self.tree.browser.set_image_wifi(wifi_route())?;
        }
        let pump = engine.pump_with(&mut self.tree.browser, self.replication.logins.as_ref());
        if pump.logins_changed
            && let Some(vault) = self.replication.logins.as_ref()
        {
            self.logins.refresh(vault);
            self.refresh_vault();
            self.close_login_picker();
        }
        let devices_changed = pump.status.as_ref().is_some_and(|status| {
            status.account.as_ref().map(|a| &a.devices)
                != self.sync_status.account.as_ref().map(|a| &a.devices)
        });
        if let Some(status) = pump.status {
            let signed_in = self.sync_status.account.is_none() && status.account.is_some();
            let signed_out = self.sync_status.account.is_some()
                && matches!(status.state, State::Off | State::Removed);
            let locked = matches!(status.state, State::NeedsPassword { .. })
                && !matches!(self.sync_status.state, State::NeedsPassword { .. });
            if matches!(status.notice, Some(canopy::sync::Notice::PasswordChanged))
                && let Mode::Sync(form) = &mut self.mode
            {
                form.finish_rotation();
            }
            self.sync_status = status;
            if (signed_in || signed_out || locked) && matches!(self.mode, Mode::Sync(_)) {
                self.open_sync(cx);
            }
        }
        let handoff = self
            .replication
            .engine
            .as_ref()
            .context("Sync is off")?
            .settle_tabs(&mut self.tree.browser)?;
        if let Some((taken, skipped)) = handoff {
            self.sync_message = Some(if skipped == 0 {
                format!("Moved {taken} open sessions to this device.")
            } else {
                format!("Moved {taken} sessions here. Left {skipped} changed sessions alone.")
            });
        }
        if pump.applied.is_none() && handoff.is_none() {
            if devices_changed {
                self.update_results()?;
            }
            return Ok(());
        }
        self.refresh_bookmarks()?;
        self.refresh_from_store(TabUpdate::Sessions(self.tree.browser.named_sessions()?))?;
        let applied = pump.applied.unwrap_or_default();
        let forgotten = self.tree.forget(&applied.removed);
        if forgotten.pending {
            self.cancel();
        }
        let stale_capture =
            matches!(&self.mode, Mode::Reader(c) if applied.removed.contains(&c.visit));
        if stale_capture {
            self.dismiss(cx);
        }
        if forgotten.current {
            self.reset_logins();
            self.set_document(None, cx);
            self.error = None;
            if self.loading.is_none() {
                self.page.send("blank".into());
            }
        }
        if self.document.is_none()
            && self.loading.is_none()
            && (forgotten.current || forgotten.pending || handoff.is_some())
        {
            let mode = std::mem::replace(&mut self.mode, Mode::Read);
            self.navigate(Act::Resume, cx);
            if mode.overlay() && !stale_capture {
                self.mode = mode;
            } else if !self.has_page() && self.loading.is_none() {
                self.open(Scope::Search(PaletteScope::NewTree), false, cx);
            }
        }
        Ok(())
    }
}

#[test]
#[cfg(debug_assertions)]
fn previous_gpui_profile_keeps_its_visits_vault_and_installation() -> Result<()> {
    use canopy::{address::WebOrigin, logins::Login, secret::Secret};

    let home = tempfile::tempdir()?;
    let dir = home.path().join("canopy-gpui");
    std::fs::create_dir(&dir)?;
    let url = Url::parse("https://example.test/")?;
    let installation = Installation::from_id("machine", &dir).unwrap();
    let visit =
        Browser::open(&dir.join("gpui.sqlite3"))?.plant(None, std::slice::from_ref(&url))?[0].id;
    let login = platform::Store::File.open(&dir).1.unwrap().add(Login {
        origin: WebOrigin::of(&url).unwrap(),
        username: "test".into(),
        password: Secret::new("fixture".into()),
        last_used: 7,
    })?;

    let profile = Profile::default_in(home.path())?;
    let tree = Tree::open(&profile.database())?;
    let (session, _wakes) =
        Session::start(profile.directory(), &tree.browser, platform::Store::File)?;
    assert_eq!(tree.browser.visit(visit)?.url, url);
    assert_eq!(
        session.logins.as_ref().unwrap().secret(login)?.expose(),
        "fixture"
    );
    assert_eq!(
        Installation::from_id("machine", profile.directory()),
        Some(installation)
    );
    assert!(!home.path().join("canopy").exists());
    assert!(!dir.join("forest.sqlite3").exists());
    Ok(())
}

#[test]
fn wifi_auto_download_uses_the_preferred_active_default_route() {
    assert_eq!(
        default_interface(
            "wlan0 00000000 0 0003 0 0 600 00000000\neth0 00000000 0 0003 0 0 100 00000000"
        ),
        Some("eth0")
    );
    assert_eq!(
        default_interface(
            "wlan0 00000000 0 0000 0 0 0 00000000\neth0 00000000 0 0003 0 0 100 00FFFFFF"
        ),
        None
    );
}
