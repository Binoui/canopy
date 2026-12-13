use super::{client, keys::AccountId, worker, Browser, Installation, Pass, Start, Sync};
use anyhow::{ensure, Context, Result};
use url::Url;

#[derive(Clone)]
pub struct ProfileAccount {
    pub server: Url,
    pub email: String,
    pub copied: bool,
    pub(super) id: AccountId,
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
            server,
            email,
            copied: installation.is_none()
                || binding.installation.as_deref() != installation.map(Installation::as_str),
        }))
    }
}

impl Sync {
    pub fn start_for_profile(start: Start, browser: &Browser) -> Result<Self> {
        let account = ProfileAccount::read(browser, start.installation.as_ref())?;
        Ok(Self::spawn(start, worker::Timings::default(), account))
    }
}
