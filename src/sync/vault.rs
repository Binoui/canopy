#![allow(dead_code)]

use std::fmt;
use std::io::Write;

use anyhow::{anyhow, bail, ensure, Context, Result};
use data_encoding::BASE64URL_NOPAD;
use serde_json::Value;
use url::Url;
use zeroize::Zeroizing;

use crate::browser::DeviceId;

use super::keys::{AccountId, AccountKey};

pub(crate) const VAULT_VERSION: u32 = 1;

pub(crate) struct SessionToken(Zeroizing<String>);

impl SessionToken {
    pub(crate) fn new(value: String) -> Result<Self> {
        Self::from_zeroizing(Zeroizing::new(value))
    }

    pub(crate) fn from_zeroizing(token: Zeroizing<String>) -> Result<Self> {
        ensure!(!token.is_empty(), "Session token cannot be empty");
        Ok(Self(token))
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionToken(..)")
    }
}

pub(crate) struct VaultBlob {
    pub version: u32,
    pub server: Url,
    pub account_id: AccountId,
    pub email: String,
    pub key_epoch: u32,
    pub device_id: DeviceId,
    pub session_token: SessionToken,
    pub account_key: AccountKey,
}

impl fmt::Debug for VaultBlob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultBlob")
            .field("version", &self.version)
            .field("server", &self.server.as_str())
            .field("account_id", &self.account_id)
            .field("email", &self.email)
            .field("key_epoch", &self.key_epoch)
            .field("device_id", &self.device_id)
            .field("session_token", &self.session_token)
            .field("account_key", &self.account_key)
            .finish()
    }
}

fn validate_server(server: &Url) -> Result<()> {
    ensure!(
        matches!(server.scheme(), "http" | "https"),
        "Vault server must use http or https"
    );
    ensure!(server.has_host(), "Vault server must include a host");
    Ok(())
}

enum ExtractedSecret {
    Missing,
    WrongType,
    Text(Zeroizing<String>),
}

fn take_secret(map: &mut serde_json::Map<String, Value>, field: &str) -> ExtractedSecret {
    match map.remove(field) {
        Some(Value::String(s)) => ExtractedSecret::Text(Zeroizing::new(s)),
        Some(_) => ExtractedSecret::WrongType,
        None => ExtractedSecret::Missing,
    }
}

fn require_secret(extracted: ExtractedSecret, field: &str) -> Result<Zeroizing<String>> {
    match extracted {
        ExtractedSecret::Text(s) => Ok(s),
        ExtractedSecret::WrongType => Err(anyhow!("Vault {field} must be a string")),
        ExtractedSecret::Missing => Err(anyhow!("Missing vault {field}")),
    }
}

impl VaultBlob {
    pub(crate) fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        ensure!(
            self.version == VAULT_VERSION,
            "Unsupported vault version: {}",
            self.version
        );
        validate_server(&self.server)?;
        ensure!(!self.email.is_empty(), "Vault email cannot be empty");
        ensure!(self.key_epoch >= 1, "Vault key_epoch must be at least 1");

        let server_json = serde_json::to_string(self.server.as_str())?;
        let account_id_json = serde_json::to_string(&self.account_id.to_string())?;
        let email_json = serde_json::to_string(&self.email)?;
        let device_id_json = serde_json::to_string(&self.device_id.to_string())?;
        let token_json = Zeroizing::new(serde_json::to_string(self.session_token.expose())?);
        let key_b64 = Zeroizing::new(BASE64URL_NOPAD.encode(self.account_key.as_bytes()));

        let mut out = Zeroizing::new(Vec::with_capacity(256));
        write!(
            out,
            "{{\"version\":{},\"server\":{},\"account_id\":{},\"email\":{},\"key_epoch\":{},\"device_id\":{},\"session_token\":{},\"account_key\":\"{}\"}}",
            self.version,
            server_json,
            account_id_json,
            email_json,
            self.key_epoch,
            device_id_json,
            token_json.as_str(),
            key_b64.as_str(),
        )?;
        Ok(out)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self> {
        let parsed: Value = serde_json::from_slice(bytes).context("Invalid vault JSON")?;
        let Value::Object(mut map) = parsed else {
            bail!("Vault payload must be a JSON object");
        };

        // Move secret strings into Zeroizing before any early return so they are wiped on drop.
        let raw_token = take_secret(&mut map, "session_token");
        let raw_key = take_secret(&mut map, "account_key");

        let version_u64 = map
            .get("version")
            .and_then(Value::as_u64)
            .context("Missing vault version")?;
        let version = u32::try_from(version_u64).context("Vault version out of range")?;
        ensure!(
            version == VAULT_VERSION,
            "Unsupported vault version: {version}"
        );

        let server_str = map
            .get("server")
            .and_then(Value::as_str)
            .context("Missing vault server")?;
        let server = Url::parse(server_str).context("Invalid vault server URL")?;
        validate_server(&server)?;

        let account_id: AccountId = map
            .get("account_id")
            .and_then(Value::as_str)
            .context("Missing vault account_id")?
            .parse()?;

        let email = map
            .get("email")
            .and_then(Value::as_str)
            .context("Missing vault email")?
            .to_owned();
        ensure!(!email.is_empty(), "Vault email cannot be empty");

        let epoch_u64 = map
            .get("key_epoch")
            .and_then(Value::as_u64)
            .context("Missing vault key_epoch")?;
        let key_epoch = u32::try_from(epoch_u64).context("Vault key_epoch out of range")?;
        ensure!(key_epoch >= 1, "Vault key_epoch must be at least 1");

        let device_id: DeviceId = map
            .get("device_id")
            .and_then(Value::as_str)
            .context("Missing vault device_id")?
            .parse()
            .context("Invalid vault device_id")?;

        let session_token =
            SessionToken::from_zeroizing(require_secret(raw_token, "session_token")?)?;
        let raw_key = require_secret(raw_key, "account_key")?;

        let key_bytes = Zeroizing::new(
            BASE64URL_NOPAD
                .decode(raw_key.as_bytes())
                .context("Invalid vault account_key encoding")?,
        );
        ensure!(key_bytes.len() == 32, "Vault account_key must be 32 bytes");
        let mut key_arr = Zeroizing::new([0u8; 32]);
        key_arr.copy_from_slice(&key_bytes);
        let account_key = AccountKey::from_zeroizing(key_arr);

        Ok(Self {
            version,
            server,
            account_id,
            email,
            key_epoch,
            device_id,
            session_token,
            account_key,
        })
    }
}
