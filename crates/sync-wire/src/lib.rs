use std::fmt;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CredentialChange {
    Password,
    SyncCode,
}

impl CredentialChange {
    pub fn path(self) -> &'static str {
        match self {
            Self::Password => "/v1/password",
            Self::SyncCode => "/v1/sync-code",
        }
    }
}

pub const HEADER_EPOCH: &str = "X-Canopy-Epoch";
pub const HEADER_DIGEST: &str = "X-Canopy-Digest";
pub const HEADER_COVERS: &str = "X-Canopy-Covers";

pub const ERROR_CODE_PASSWORD_CHANGED: &str = "password_changed";
pub const ERROR_CODE_INVALID_CREDENTIALS: &str = "invalid_credentials";

pub const KDF_ALG_ARGON2ID: &str = "argon2id";
pub const DEFAULT_KDF_M_KIB: u32 = 65_536;
pub const DEFAULT_KDF_T: u32 = 3;
pub const DEFAULT_KDF_P: u32 = 1;
pub const MIN_KDF_M_KIB: u32 = DEFAULT_KDF_M_KIB;
pub const MIN_KDF_T: u32 = DEFAULT_KDF_T;
pub const MIN_KDF_P: u32 = DEFAULT_KDF_P;
pub const MAX_KDF_M_KIB: u32 = 256 * 1024;
pub const MAX_KDF_T: u32 = 10;
pub const MAX_KDF_P: u32 = 4;

pub const KIND_BATCH: &str = "batch";
pub const KIND_SNAPSHOT: &str = "snapshot";

pub const PAIRING_SECONDS: u64 = 60;

#[derive(Serialize, Deserialize)]
pub struct StartPairing {
    pub wrapped_key: String,
}

#[derive(Serialize, Deserialize)]
pub struct PairingTicket {
    pub token: String,
}

#[derive(Serialize, Deserialize)]
pub struct RedeemPairing {
    pub token: String,
    pub email: String,
    pub device_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Prelogin {
    pub email: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct KdfInfo {
    pub alg: String,
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
    pub salt: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DeviceMetaPut {
    pub meta: String,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct SignUp {
    pub email: String,
    pub kdf: KdfInfo,
    pub auth_key: String,
    pub wrapped_key: String,
    pub account_id: String,
    pub device_id: String,
    #[serde(default)]
    pub invite: Option<String>,
}

impl fmt::Debug for SignUp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignUp")
            .field("email", &self.email)
            .field("kdf", &self.kdf)
            .field("auth_key", &"[redacted]")
            .field("wrapped_key", &self.wrapped_key)
            .field("account_id", &self.account_id)
            .field("device_id", &self.device_id)
            .field("invite", &self.invite.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct SignedUp {
    pub token: String,
    pub key_epoch: u32,
}

impl fmt::Debug for SignedUp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedUp")
            .field("token", &"[redacted]")
            .field("key_epoch", &self.key_epoch)
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct SignIn {
    pub email: String,
    pub auth_key: String,
    pub device_id: String,
}

impl fmt::Debug for SignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn")
            .field("email", &self.email)
            .field("auth_key", &"[redacted]")
            .field("device_id", &self.device_id)
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub account_id: String,
    pub token: String,
    pub key_epoch: u32,
    pub wrapped_key: String,
    pub has_recovery: bool,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("account_id", &self.account_id)
            .field("token", &"[redacted]")
            .field("key_epoch", &self.key_epoch)
            .field("wrapped_key", &self.wrapped_key)
            .field("has_recovery", &self.has_recovery)
            .finish()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DeviceHello {
    pub id: String,
    pub meta: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Rebind {
    pub device: DeviceHello,
    pub retire_old: bool,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Rebound {
    pub token: String,
    pub old_retired: bool,
}

impl fmt::Debug for Rebound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rebound")
            .field("token", &"[redacted]")
            .field("old_retired", &self.old_retired)
            .finish()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AccountView {
    pub email: String,
    pub key_epoch: u32,
    pub used_bytes: u64,
    pub quota_bytes: u64,
    pub has_recovery: bool,
    pub devices: Vec<DeviceView>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DeviceView {
    pub id: String,
    pub meta: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub retired: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stream_head: u64,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Credentials {
    pub kdf: KdfInfo,
    pub auth_key: String,
    pub wrapped_key: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("kdf", &self.kdf)
            .field("auth_key", &"[redacted]")
            .field("wrapped_key", &self.wrapped_key)
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct PasswordChange {
    pub auth_key: String,
    pub new: Credentials,
}

impl fmt::Debug for PasswordChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordChange")
            .field("auth_key", &"[redacted]")
            .field("new", &self.new)
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct RecoverySet {
    pub auth_key: String,
    pub recovery_auth: String,
    pub recovery_wrapped_key: String,
}

impl fmt::Debug for RecoverySet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoverySet")
            .field("auth_key", &"[redacted]")
            .field("recovery_auth", &"[redacted]")
            .field("recovery_wrapped_key", &self.recovery_wrapped_key)
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct RecoveryBegin {
    pub email: String,
    pub recovery_auth: String,
}

impl fmt::Debug for RecoveryBegin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoveryBegin")
            .field("email", &self.email)
            .field("recovery_auth", &"[redacted]")
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct RecoveryBegun {
    pub account_id: String,
    pub key_epoch: u32,
    pub recovery_wrapped_key: String,
    pub reset_token: String,
}

impl fmt::Debug for RecoveryBegun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoveryBegun")
            .field("account_id", &self.account_id)
            .field("key_epoch", &self.key_epoch)
            .field("recovery_wrapped_key", &self.recovery_wrapped_key)
            .field("reset_token", &"[redacted]")
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct RecoveryReset {
    pub reset_token: String,
    pub new: Credentials,
    pub device_id: String,
}

impl fmt::Debug for RecoveryReset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoveryReset")
            .field("reset_token", &"[redacted]")
            .field("new", &self.new)
            .field("device_id", &self.device_id)
            .finish()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResetRequest {
    pub email: String,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResetBegin {
    pub email: String,
    pub code: String,
}

impl fmt::Debug for ResetBegin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResetBegin")
            .field("email", &self.email)
            .field("code", &"[redacted]")
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResetBegun {
    pub account_id: String,
    pub key_epoch: u32,
    pub reset_token: String,
}

impl fmt::Debug for ResetBegun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResetBegun")
            .field("account_id", &self.account_id)
            .field("key_epoch", &self.key_epoch)
            .field("reset_token", &"[redacted]")
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Reset {
    pub reset_token: String,
    pub new: Credentials,
    pub device_id: String,
}

impl fmt::Debug for Reset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reset")
            .field("reset_token", &"[redacted]")
            .field("new", &self.new)
            .field("device_id", &self.device_id)
            .finish()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StreamsPage {
    pub key_epoch: u32,
    pub items: Vec<StreamItem>,
    pub devices: Vec<DeviceView>,
    pub own: OwnHead,
    pub more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices_cursor: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct OwnHead {
    pub head: u64,
    pub digests: Vec<(u64, String)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StreamItem {
    pub device: String,
    pub seq: u64,
    pub kind: String,
    pub body: String,
    pub digest: String,
    pub stored_at: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BatchPlain {
    pub format: u32,
    pub min_reader: u32,
    pub device: String,
    pub seq: u64,
    pub kind: String,
    pub rows: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HealthView {
    pub ok: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_kdf() -> KdfInfo {
        KdfInfo {
            alg: KDF_ALG_ARGON2ID.to_owned(),
            m_kib: DEFAULT_KDF_M_KIB,
            t: DEFAULT_KDF_T,
            p: DEFAULT_KDF_P,
            salt: "AAAAAAAAAAAAAAAAAAAAAA".to_owned(),
        }
    }

    #[test]
    fn signup_defaults_missing_invite_to_none() {
        let json = r#"{
            "email": "alice@example.com",
            "kdf": {"alg": "argon2id", "m_kib": 65536, "t": 3, "p": 1, "salt": "AAAAAAAAAAAAAAAAAAAAAA"},
            "auth_key": "auth_secret",
            "wrapped_key": "wrapped",
            "account_id": "AAAAAAAAAAAAAAAAAAAAAA",
            "device_id": "01J00000000000000000000000"
        }"#;
        let parsed: SignUp = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.invite, None);
        assert!(!format!("{parsed:?}").contains("auth_secret"));
    }

    #[test]
    fn streams_page_and_batch_plain_roundtrip() {
        let page = StreamsPage {
            key_epoch: 2,
            items: vec![StreamItem {
                device: "01J00000000000000000000000".to_owned(),
                seq: 1,
                kind: KIND_BATCH.to_owned(),
                body: "ZW52ZWxvcGU".to_owned(),
                digest: "ZGlnZXN0".to_owned(),
                stored_at: 1_700_000_000,
            }],
            devices: vec![DeviceView {
                id: "01J00000000000000000000000".to_owned(),
                meta: "bWV0YQ".to_owned(),
                created_at: 1_700_000_000,
                last_seen_at: Some(1_700_000_010),
                retired: false,
                stream_head: 0,
            }],
            own: OwnHead {
                head: 3,
                digests: vec![(2, "d2".to_owned()), (3, "d3".to_owned())],
            },
            more: false,
            devices_cursor: None,
        };
        let encoded = serde_json::to_string(&page).unwrap();
        assert!(!encoded.contains("devices_cursor"));
        let decoded: StreamsPage = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, page);

        let paged = StreamsPage {
            more: true,
            devices_cursor: Some("01J00000000000000000000000".to_owned()),
            ..page
        };
        let paged_json = serde_json::to_string(&paged).unwrap();
        let paged_decoded: StreamsPage = serde_json::from_str(&paged_json).unwrap();
        assert_eq!(paged_decoded, paged);

        let plain = BatchPlain {
            format: 1,
            min_reader: 1,
            device: "01J00000000000000000000000".to_owned(),
            seq: 1,
            kind: KIND_SNAPSHOT.to_owned(),
            rows: vec![serde_json::json!(["p:01", "title", [100, 0], "Hello"])],
        };
        let encoded = serde_json::to_string(&plain).unwrap();
        let decoded: BatchPlain = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, plain);
    }

    #[test]
    fn debug_redacts_secrets() {
        let creds = Credentials {
            kdf: sample_kdf(),
            auth_key: "super-secret-auth".to_owned(),
            wrapped_key: "wrapped".to_owned(),
        };
        let session = Session {
            account_id: "acct".to_owned(),
            token: "super-secret-token".to_owned(),
            key_epoch: 1,
            wrapped_key: "wrapped".to_owned(),
            has_recovery: true,
        };
        let begun = RecoveryBegun {
            account_id: "acct".to_owned(),
            key_epoch: 1,
            recovery_wrapped_key: "rwk".to_owned(),
            reset_token: "super-secret-reset".to_owned(),
        };
        assert!(!format!("{creds:?}").contains("super-secret-auth"));
        assert!(!format!("{session:?}").contains("super-secret-token"));
        assert!(!format!("{begun:?}").contains("super-secret-reset"));
    }

    #[test]
    fn device_view_stream_head_and_error_body_code_roundtrip() {
        let active = DeviceView {
            id: "01J00000000000000000000000".to_owned(),
            meta: String::new(),
            created_at: 1_700_000_000,
            last_seen_at: None,
            retired: false,
            stream_head: 0,
        };
        let active_json = serde_json::to_string(&active).unwrap();
        assert!(!active_json.contains("stream_head"));
        assert_eq!(
            serde_json::from_str::<DeviceView>(&active_json).unwrap(),
            active
        );

        let retired = DeviceView {
            retired: true,
            stream_head: 12,
            ..active
        };
        let retired_json = serde_json::to_string(&retired).unwrap();
        assert!(retired_json.contains("\"stream_head\":12"));
        assert_eq!(
            serde_json::from_str::<DeviceView>(&retired_json).unwrap(),
            retired
        );

        let plain_err = ErrorBody {
            error: "revoked".to_owned(),
            code: None,
        };
        let plain_json = serde_json::to_string(&plain_err).unwrap();
        assert!(!plain_json.contains("code"));
        assert_eq!(
            serde_json::from_str::<ErrorBody>(&plain_json).unwrap(),
            plain_err
        );

        let coded_err = ErrorBody {
            error: "password changed".to_owned(),
            code: Some(ERROR_CODE_PASSWORD_CHANGED.to_owned()),
        };
        let coded_json = serde_json::to_string(&coded_err).unwrap();
        assert!(coded_json.contains(ERROR_CODE_PASSWORD_CHANGED));
        assert_eq!(
            serde_json::from_str::<ErrorBody>(&coded_json).unwrap(),
            coded_err
        );
    }
}
