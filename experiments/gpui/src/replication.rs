use super::*;
use canopy::{
    browser::Browser,
    logins::Logins,
    sync::{
        DeviceKind, DeviceLabel, Installation, KeyringSecret, ProfileAccount,
        Request as SyncRequest, SecretStore, Start, State, Sync,
    },
};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) enum Store {
    Keyring,
    #[cfg(debug_assertions)]
    File,
}

pub(super) struct Session {
    pub engine: Sync,
    installation: Option<Installation>,
    pub(super) logins: Option<Logins>,
}

impl Session {
    pub fn start(
        dir: &Path,
        browser: &Browser,
        store: Store,
    ) -> Result<(Self, async_channel::Receiver<()>)> {
        let (wake, wakes) = async_channel::bounded(1);
        let installation = Installation::of(dir);
        let (secrets, logins): (Box<dyn SecretStore>, _) = match store {
            Store::Keyring => (
                Box::new(KeyringSecret::for_data_dir(dir)),
                Logins::open(dir),
            ),
            #[cfg(debug_assertions)]
            Store::File => {
                use canopy::secrets::{FileSecret, Purpose};
                (
                    Box::new(FileSecret::for_data_dir(dir)),
                    Logins::open_with(dir, Box::new(FileSecret::new(dir, Purpose::Logins))),
                )
            }
        };
        let engine = Sync::start_for_profile(
            Start {
                device: DeviceLabel {
                    name: "Canopy GPUI".to_owned(),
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
        let logins = logins.ok();
        if let Some(vault) = &logins {
            vault.set_wake(engine.poker());
        }
        Ok((
            Self {
                engine,
                installation,
                logins,
            },
            wakes,
        ))
    }

    pub fn foreground(&self, active: bool) {
        self.engine.request(SyncRequest::Foreground(active));
    }
}

impl Shell {
    pub(super) fn open_sync(&mut self, cx: &mut Context<Self>) {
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
        self.sync_message = None;
        if matches!(request, SyncRequest::SignIn { .. })
            && let Err(error) = self
                .replication
                .engine
                .review_tabs(&mut self.tree.browser, move_tabs)
        {
            self.sync_message = Some(error.to_string());
            cx.notify();
            return;
        }
        self.replication.engine.request(request);
        cx.notify();
    }

    pub(super) fn pump_sync(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let pump = self
            .replication
            .engine
            .pump_with(&mut self.tree.browser, self.replication.logins.as_ref());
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
            let signed_out = self.sync_status.account.is_some()
                && matches!(status.state, State::Off | State::Removed);
            self.sync_status = status;
            if signed_out && matches!(self.mode, Mode::Sync(_)) {
                self.open_sync(cx);
            }
        }
        let handoff = self
            .replication
            .engine
            .settle_tabs(&mut self.tree.browser)?;
        if let Some((taken, skipped)) = handoff {
            self.sync_message = Some(if skipped == 0 {
                format!("Moved {taken} open trees to this device.")
            } else {
                format!("Moved {taken} trees here. Left {skipped} changed trees alone.")
            });
        }
        if pump.applied.is_none() && handoff.is_none() {
            if devices_changed {
                self.update_results()?;
            }
            return Ok(());
        }
        self.bookmarks = self.tree.browser.bookmarks()?;
        self.refresh_from_store()?;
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
            self.set_document(None);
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
            } else if self.loading.is_none() {
                self.open(Scope::Search(PaletteScope::NewTree), false, cx);
            }
        }
        Ok(())
    }
}
