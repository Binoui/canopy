use super::{client, keys::AccountId, worker, Browser, Installation, Pass, Start, Sync};
use anyhow::{ensure, Context, Result};
use url::Url;

#[derive(Clone)]
pub struct ProfileAccount {
    pub server: Url,
    pub email: String,
    pub copied: bool,
    pub(super) id: AccountId,
    pub(super) device: super::DeviceId,
}

impl ProfileAccount {
    pub fn read(browser: &Browser, installation: Option<&Installation>) -> Result<Option<Self>> {
        let binding = browser.ledger_binding_state(&Pass::new())?;
        if !binding.enrolled {
            return Ok(None);
        }
        let raw = binding
            .bound_to
            .context("Missing sync account for this profile.")?;
        let (server, email) = worker::parse_bound_to(&raw).context("Invalid sync account.")?;
        let server = client::validate_server_url(&server)?;
        ensure!(
            server.username().is_empty() && server.password().is_none() && !email.trim().is_empty(),
            "Invalid sync account."
        );
        let id = raw
            .split('|')
            .nth(1)
            .context("Missing account id.")?
            .parse()?;
        Ok(Some(Self {
            id,
            device: binding.device_id,
            server,
            email,
            copied: binding.installation.as_deref() != installation.map(Installation::as_str),
        }))
    }
}

impl Sync {
    pub fn start_for_profile(start: Start, browser: &Browser) -> Result<Self> {
        let account = ProfileAccount::read(browser, start.installation.as_ref())?;
        if account.as_ref().is_some_and(|p| p.copied) {
            use sha2::{Digest, Sha256};
            let mut hash = Sha256::new();
            hash.update(b"Canopy provisional sync writer");
            hash.update(
                start
                    .installation
                    .as_ref()
                    .map(Installation::as_str)
                    .unwrap_or_default(),
            );
            hash.update(browser.ledger_device_id()?.to_string());
            let mut writer = [0; 16];
            writer.copy_from_slice(&hash.finalize()[..16]);
            browser.isolate_copy_stamps(
                &Pass::new(),
                super::DeviceId(ulid::Ulid::from_bytes(writer)),
            )?;
        }
        Ok(Self::spawn(start, worker::Timings::default(), account))
    }

    pub fn review_tabs(&self, browser: &mut Browser, transfer: bool) -> Result<()> {
        let pass = Pass::new();
        if transfer {
            let state = self.state.borrow();
            ensure!(
                state.reenrolling && state.last_worker_status.account.is_none(),
                "Wait for Canopy to check this profile before moving its trees."
            );
            browser.prepare_tab_handoff(&pass)?;
        } else {
            browser.cancel_tab_handoff(&pass)?;
        }
        Ok(())
    }

    pub fn settle_tabs(&self, browser: &mut Browser) -> Result<Option<(usize, usize)>> {
        let mut state = self.state.borrow_mut();
        if !state.pull_complete
            || state.own.is_none()
            || state.reenrolling
            || state.awaiting_own_check
            || state.digest_mismatch
            || state.apply_error.is_some()
            || !state.held.is_empty()
            || !state.paused.is_empty()
            || state.last_worker_status.account.is_none()
            || state.checked_handoff
        {
            return Ok(None);
        }
        let result = browser.settle_tab_handoff(&Pass::new())?;
        state.checked_handoff = true;
        if result.is_some() {
            self.poke();
        }
        Ok(result)
    }
}
