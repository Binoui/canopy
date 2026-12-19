use super::{client::validate_server_url, keys::crockford_base32, Request, Secret, Zeroizing};
use anyhow::{ensure, Context, Result};
use data_encoding::HEXLOWER;
use sha2::{Digest, Sha256};
use url::Url;

/// The selected destination for a new sync group or a device joining it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncServer(Url);

impl SyncServer {
    pub fn parse(input: &str) -> Result<Self> {
        ensure!(!input.contains('|'), "Invalid server URL.");
        let url = Url::parse(input.trim()).context("Enter a sync server URL.")?;
        ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "Use a server URL without credentials, a query or a fragment."
        );
        let url = validate_server_url(&url).map_err(|error| anyhow::anyhow!("{error}"))?;
        // The v1 client trims trailing slashes before appending each route.
        Ok(Self(Url::parse(url.as_str().trim_end_matches('/'))?))
    }

    pub fn url(&self) -> &Url {
        &self.0
    }

    pub fn preset() -> Option<Self> {
        let server = Self::parse(option_env!("CANOPY_SYNC_SERVER")?).ok()?;
        (server.0.scheme() == "https").then_some(server)
    }
}

/// A reusable sign-in credential. Only the random login is public.
#[derive(Debug)]
pub struct SyncCode {
    server: SyncServer,
    login: String,
    password: Secret,
    text: Secret,
}

impl SyncCode {
    pub fn generate(server: SyncServer) -> Result<Self> {
        let mut bytes = Zeroizing::new([0u8; 40]);
        getrandom::fill(&mut bytes[..36])
            .map_err(|_| anyhow::anyhow!("Could not generate a sync code."))?;
        let check = checksum(&server, &bytes[..36]);
        bytes[36..].copy_from_slice(&check);
        Ok(Self::from_bytes(server, &bytes))
    }

    pub fn parse(server: SyncServer, input: &str) -> Result<Self> {
        let invalid = "Check your sync code and server address.";
        ensure!(input.len() <= 160 && input.is_ascii(), invalid);
        let mut compact = Zeroizing::new(String::with_capacity(input.len()));
        compact.extend(
            input
                .chars()
                .filter(|ch| *ch != '-' && !ch.is_ascii_whitespace()),
        );
        compact.make_ascii_uppercase();
        let body = compact.strip_prefix("CS1").context(invalid)?;
        ensure!(body.len() == 64, invalid);
        let mut bytes = Zeroizing::new([0u8; 40]);
        crockford_base32()
            .decode_mut(body.as_bytes(), &mut *bytes)
            .map_err(|_| anyhow::anyhow!(invalid))?;
        ensure!(bytes[36..] == checksum(&server, &bytes[..36]), invalid);
        Ok(Self::from_bytes(server, &bytes))
    }

    fn from_bytes(server: SyncServer, bytes: &[u8; 40]) -> Self {
        let raw = Zeroizing::new(crockford_base32().encode(bytes));
        let mut text = String::with_capacity(75);
        text.push_str("CS1");
        for group in raw.as_bytes().as_chunks::<8>().0 {
            text.push('-');
            text.push_str(std::str::from_utf8(group).expect("base32 is ASCII"));
        }
        Self {
            server,
            login: format!("cs1-{}@sync.invalid", HEXLOWER.encode(&bytes[..16])),
            password: Secret::new(crockford_base32().encode(&bytes[16..36])),
            text: Secret::new(text),
        }
    }

    pub fn expose(&self) -> &str {
        self.text.expose()
    }

    pub fn create(&self, invite: Option<String>) -> Request {
        Request::SignUp {
            server: self.server.0.clone(),
            email: self.login.clone(),
            password: self.password.clone(),
            invite: invite
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty()),
        }
    }

    pub fn join(&self) -> Request {
        Request::SignIn {
            server: self.server.0.clone(),
            email: self.login.clone(),
            password: self.password.clone(),
        }
    }

    pub fn unlock(&self, email: &str) -> Result<Request> {
        ensure!(self.login == email, "Use the sync code for this profile.");
        Ok(Request::Unlock {
            password: self.password.clone(),
        })
    }

    /// Older servers also accept this pattern as an email, so use it only as a display hint.
    pub fn is_login(email: &str) -> bool {
        email
            .strip_prefix("cs1-")
            .and_then(|s| s.strip_suffix("@sync.invalid"))
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    }
}

// Detect mistyping the code or selecting the wrong service before sending a request.
// The existing v1 password and account-key checks authenticate the user and data.
fn checksum(server: &SyncServer, payload: &[u8]) -> [u8; 4] {
    let digest = Sha256::new()
        .chain_update(b"canopy-sync-code/v1\0")
        .chain_update(server.url().as_str())
        .chain_update(payload)
        .finalize();
    digest[..4].try_into().unwrap()
}
