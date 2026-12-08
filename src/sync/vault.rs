use std::fmt;
use std::io::Write;

use anyhow::{anyhow, bail, ensure, Context, Result};
use data_encoding::BASE64URL_NOPAD;
use serde_json::Value;
use url::Url;
use zeroize::Zeroizing;

use crate::browser::DeviceId;

use super::keys::{AccountId, AccountKey};

#[allow(dead_code)]
pub(crate) const VAULT_VERSION: u32 = 1;

#[allow(dead_code)]
pub(crate) struct SessionToken(Zeroizing<String>);

#[allow(dead_code)]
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

#[allow(dead_code)]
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
            .field("device_id", &self.device_id.to_string())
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

struct CountingWriter(usize);

impl Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[allow(dead_code)]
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

        let version_str = self.version.to_string();
        let server_json = serde_json::to_string(self.server.as_str())?;
        let account_id_json = serde_json::to_string(&self.account_id.to_string())?;
        let email_json = serde_json::to_string(&self.email)?;
        let epoch_str = self.key_epoch.to_string();
        let device_id_json = serde_json::to_string(&self.device_id.to_string())?;

        // Measure the JSON-escaped token first so `out` is allocated at its exact size and never
        // reallocates an unwiped intermediate copy of the session token.
        let mut token_len = CountingWriter(0);
        serde_json::to_writer(&mut token_len, self.session_token.expose())?;

        let mut key_b64 = Zeroizing::new([0u8; 43]);
        BASE64URL_NOPAD.encode_mut(self.account_key.as_bytes(), &mut *key_b64);

        const PREFIX_VERSION: &[u8] = br#"{"version":"#;
        const PREFIX_SERVER: &[u8] = br#","server":"#;
        const PREFIX_ACCOUNT_ID: &[u8] = br#","account_id":"#;
        const PREFIX_EMAIL: &[u8] = br#","email":"#;
        const PREFIX_EPOCH: &[u8] = br#","key_epoch":"#;
        const PREFIX_DEVICE_ID: &[u8] = br#","device_id":"#;
        const PREFIX_TOKEN: &[u8] = br#","session_token":"#;
        const PREFIX_KEY: &[u8] = br#","account_key":""#;
        const SUFFIX: &[u8] = br#""}"#;

        let exact_len = PREFIX_VERSION.len()
            + version_str.len()
            + PREFIX_SERVER.len()
            + server_json.len()
            + PREFIX_ACCOUNT_ID.len()
            + account_id_json.len()
            + PREFIX_EMAIL.len()
            + email_json.len()
            + PREFIX_EPOCH.len()
            + epoch_str.len()
            + PREFIX_DEVICE_ID.len()
            + device_id_json.len()
            + PREFIX_TOKEN.len()
            + token_len.0
            + PREFIX_KEY.len()
            + key_b64.len()
            + SUFFIX.len();

        let mut out = Zeroizing::new(Vec::with_capacity(exact_len));
        out.extend_from_slice(PREFIX_VERSION);
        out.extend_from_slice(version_str.as_bytes());
        out.extend_from_slice(PREFIX_SERVER);
        out.extend_from_slice(server_json.as_bytes());
        out.extend_from_slice(PREFIX_ACCOUNT_ID);
        out.extend_from_slice(account_id_json.as_bytes());
        out.extend_from_slice(PREFIX_EMAIL);
        out.extend_from_slice(email_json.as_bytes());
        out.extend_from_slice(PREFIX_EPOCH);
        out.extend_from_slice(epoch_str.as_bytes());
        out.extend_from_slice(PREFIX_DEVICE_ID);
        out.extend_from_slice(device_id_json.as_bytes());
        out.extend_from_slice(PREFIX_TOKEN);
        serde_json::to_writer(&mut *out, self.session_token.expose())?;
        out.extend_from_slice(PREFIX_KEY);
        out.extend_from_slice(&*key_b64);
        out.extend_from_slice(SUFFIX);
        debug_assert_eq!(out.len(), exact_len);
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

#[cfg(test)]
mod tests {
    use super::*;
    use ulid::Ulid;

    fn sample_blob() -> VaultBlob {
        VaultBlob {
            version: VAULT_VERSION,
            server: Url::parse("https://alfred.tailnet.ts.net").unwrap(),
            account_id: AccountId::generate().unwrap(),
            email: "alice@example.com".to_owned(),
            key_epoch: 1,
            device_id: DeviceId(Ulid::new()),
            session_token: SessionToken::new("tok_secret_value_12345".to_owned()).unwrap(),
            account_key: AccountKey::generate().unwrap(),
        }
    }

    #[test]
    fn vault_blob_roundtrip_and_device_binding() {
        let original = sample_blob();
        let encoded = original.encode().unwrap();
        let decoded = VaultBlob::decode(&encoded).unwrap();

        assert_eq!(decoded.version, original.version);
        assert_eq!(decoded.server, original.server);
        assert_eq!(decoded.account_id, original.account_id);
        assert_eq!(decoded.email, original.email);
        assert_eq!(decoded.key_epoch, original.key_epoch);
        assert_eq!(decoded.device_id, original.device_id);
        assert_eq!(
            decoded.session_token.expose(),
            original.session_token.expose()
        );
        assert_eq!(
            decoded.account_key.as_bytes(),
            original.account_key.as_bytes()
        );
    }

    #[test]
    fn vault_blob_escapes_special_characters() {
        let mut blob = sample_blob();
        blob.email = "a\"b\\c@example.com".to_owned();
        blob.session_token = SessionToken::new("tok\"with\\quotes\nline".to_owned()).unwrap();

        let encoded = blob.encode().unwrap();
        let decoded = VaultBlob::decode(&encoded).unwrap();
        assert_eq!(decoded.email, blob.email);
        assert_eq!(decoded.session_token.expose(), blob.session_token.expose());
    }

    #[test]
    fn vault_blob_encode_does_not_reallocate() {
        let token = BASE64URL_NOPAD.encode(&[0x5a; 32]);
        let blob = VaultBlob {
            version: VAULT_VERSION,
            server: Url::parse("https://alfred.tail1234.ts.net").unwrap(),
            account_id: AccountId::generate().unwrap(),
            email: "someone@example.com".to_owned(),
            key_epoch: 1,
            device_id: DeviceId(Ulid::new()),
            session_token: SessionToken::new(token).unwrap(),
            account_key: AccountKey::generate().unwrap(),
        };
        let out = blob.encode().unwrap();
        assert_eq!(
            out.capacity(),
            out.len(),
            "VaultBlob::encode buffer reallocated (len={} cap={})",
            out.len(),
            out.capacity()
        );

        let mut big = blob;
        big.session_token = SessionToken::new(format!("tok\"\\{}\n", "x".repeat(512))).unwrap();
        let big_out = big.encode().unwrap();
        assert_eq!(big_out.capacity(), big_out.len());
    }

    #[test]
    fn vault_blob_debug_redacts_secrets() {
        let blob = sample_blob();
        let dbg = format!("{blob:?}");
        assert!(dbg.contains("SessionToken(..)"));
        assert!(dbg.contains("AccountKey(..)"));
        assert!(!dbg.contains(blob.session_token.expose()));
        assert!(!dbg.contains(&BASE64URL_NOPAD.encode(blob.account_key.as_bytes())));
        assert!(dbg.contains(&blob.device_id.to_string()));
        assert!(dbg.contains(&blob.email));
    }

    #[test]
    fn vault_blob_rejects_bad_versions_and_fields() {
        let blob = sample_blob();
        let encoded = blob.encode().unwrap();
        let base: serde_json::Map<String, Value> = match serde_json::from_slice(&encoded).unwrap() {
            Value::Object(m) => m,
            _ => unreachable!(),
        };

        let mut future = serde_json::Map::new();
        future.insert("version".to_owned(), Value::from(2));
        let err = VaultBlob::decode(&serde_json::to_vec(&future).unwrap()).unwrap_err();
        assert!(err.to_string().contains("Unsupported vault version: 2"));

        let mut v0 = base.clone();
        v0.insert("version".to_owned(), Value::from(0));
        assert!(VaultBlob::decode(&serde_json::to_vec(&v0).unwrap()).is_err());

        for field in [
            "version",
            "server",
            "account_id",
            "email",
            "key_epoch",
            "device_id",
            "session_token",
            "account_key",
        ] {
            let mut missing = base.clone();
            missing.remove(field);
            assert!(
                VaultBlob::decode(&serde_json::to_vec(&missing).unwrap()).is_err(),
                "missing field {field} must be rejected"
            );
        }

        let mut bad_scheme = base.clone();
        bad_scheme.insert("server".to_owned(), Value::from("file:///etc/passwd"));
        assert!(VaultBlob::decode(&serde_json::to_vec(&bad_scheme).unwrap()).is_err());

        let mut bad_epoch = base.clone();
        bad_epoch.insert("key_epoch".to_owned(), Value::from(0));
        assert!(VaultBlob::decode(&serde_json::to_vec(&bad_epoch).unwrap()).is_err());

        let mut bad_email = base.clone();
        bad_email.insert("email".to_owned(), Value::from(""));
        assert!(VaultBlob::decode(&serde_json::to_vec(&bad_email).unwrap()).is_err());

        let mut bad_token = base.clone();
        bad_token.insert("session_token".to_owned(), Value::from(""));
        assert!(VaultBlob::decode(&serde_json::to_vec(&bad_token).unwrap()).is_err());

        let mut bad_device = base.clone();
        bad_device.insert("device_id".to_owned(), Value::from("not-a-ulid"));
        assert!(VaultBlob::decode(&serde_json::to_vec(&bad_device).unwrap()).is_err());

        let mut bad_account = base.clone();
        bad_account.insert("account_id".to_owned(), Value::from("short"));
        assert!(VaultBlob::decode(&serde_json::to_vec(&bad_account).unwrap()).is_err());

        let mut short_key = base.clone();
        short_key.insert(
            "account_key".to_owned(),
            Value::from(BASE64URL_NOPAD.encode(&[0u8; 16])),
        );
        assert!(VaultBlob::decode(&serde_json::to_vec(&short_key).unwrap()).is_err());

        let mut bad_key = base.clone();
        bad_key.insert("account_key".to_owned(), Value::from("!!!"));
        assert!(VaultBlob::decode(&serde_json::to_vec(&bad_key).unwrap()).is_err());

        assert!(VaultBlob::decode(b"not json").is_err());
        assert!(VaultBlob::decode(b"[]").is_err());
        assert!(VaultBlob::decode(&encoded[..encoded.len() / 2]).is_err());

        let mut invalid_ver = sample_blob();
        invalid_ver.version = 2;
        assert!(invalid_ver.encode().is_err());

        let mut invalid_email = sample_blob();
        invalid_email.email.clear();
        assert!(invalid_email.encode().is_err());

        let mut invalid_epoch = sample_blob();
        invalid_epoch.key_epoch = 0;
        assert!(invalid_epoch.encode().is_err());

        let mut invalid_scheme = sample_blob();
        invalid_scheme.server = Url::parse("ftp://example.com").unwrap();
        assert!(invalid_scheme.encode().is_err());

        assert!(SessionToken::new(String::new()).is_err());
    }
}
