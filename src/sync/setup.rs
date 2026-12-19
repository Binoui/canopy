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
    id: [u8; 16],
    password: Secret,
    text: Secret,
}

impl SyncCode {
    pub fn generate(server: SyncServer) -> Result<Self> {
        let mut id = [0; 16];
        getrandom::fill(&mut id)
            .map_err(|_| anyhow::anyhow!("Could not generate a sync identifier."))?;
        Self::issue(server, id)
    }

    fn issue(server: SyncServer, id: [u8; 16]) -> Result<Self> {
        let mut bytes = Zeroizing::new([0u8; 40]);
        bytes[..16].copy_from_slice(&id);
        getrandom::fill(&mut bytes[16..36])
            .map_err(|_| anyhow::anyhow!("Could not generate a sync code."))?;
        let check = server_checksum(&server, &bytes[..36]);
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
        ensure!(
            bytes[36..] == server_checksum(&server, &bytes[..36]),
            invalid
        );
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
            id: bytes[..16].try_into().unwrap(),
            password: Secret::new(crockford_base32().encode(&bytes[16..36])),
            text: Secret::new(text),
        }
    }

    pub fn expose(&self) -> &str {
        self.text.expose()
    }

    fn login(&self) -> String {
        format!("cs1-{}@sync.invalid", HEXLOWER.encode(&self.id))
    }

    pub fn server(&self) -> &SyncServer {
        &self.server
    }

    pub fn replacement(&self) -> Result<Self> {
        Self::issue(self.server.clone(), self.id)
    }

    pub fn rotate(&self, next: &Self, email: &str) -> Result<Request> {
        ensure!(
            self.login() == email && self.id == next.id && self.server == next.server,
            "Use the sync codes for this profile."
        );
        ensure!(self.password != next.password, "Generate a new sync code.");
        Ok(Request::RotateCode {
            current: self.password.clone(),
            new: next.password.clone(),
        })
    }

    pub fn pairing_text(&self) -> Secret {
        Secret::new(format!(
            "CANOPY-SYNC-1\n{}\n{}",
            self.server.url(),
            self.expose()
        ))
    }

    /// Reading a QR only prepares a local draft. Confirm the destination before joining.
    pub fn from_pairing(input: &str) -> Result<Self> {
        let invalid = "Scan a Canopy Sync QR code.";
        ensure!(input.len() <= 4096 && input.is_ascii(), invalid);
        let mut fields = input.split('\n');
        let (Some("CANOPY-SYNC-1"), Some(url), Some(code), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            anyhow::bail!(invalid);
        };
        let server = SyncServer::parse(url).map_err(|_| anyhow::anyhow!(invalid))?;
        ensure!(server.url().as_str() == url, invalid);
        let parsed = Self::parse(server, code)?;
        ensure!(parsed.expose() == code, invalid);
        Ok(parsed)
    }

    pub fn create(&self, invite: Option<String>) -> Request {
        Request::SignUp {
            server: self.server.0.clone(),
            email: self.login(),
            password: self.password.clone(),
            invite: invite
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty()),
        }
    }

    pub fn join(&self) -> Request {
        Request::SignIn {
            server: self.server.0.clone(),
            email: self.login(),
            password: self.password.clone(),
        }
    }

    pub fn check_login(&self, email: &str) -> Result<()> {
        ensure!(self.login() == email, "Use the sync code for this profile.");
        Ok(())
    }

    pub fn unlock(&self, email: &str) -> Result<Request> {
        self.check_login(email)?;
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

fn server_checksum(server: &SyncServer, payload: &[u8]) -> [u8; 4] {
    let digest = Sha256::new()
        .chain_update(b"canopy-sync-code/v1\0")
        .chain_update(server.url().as_str())
        .chain_update(payload)
        .finalize();
    digest[..4].try_into().unwrap()
}
