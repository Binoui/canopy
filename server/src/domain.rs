use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use canopy_sync_wire::{
    KdfInfo, KDF_ALG_ARGON2ID, KIND_BATCH, KIND_SNAPSHOT, MAX_KDF_M_KIB, MAX_KDF_P, MAX_KDF_T,
    MIN_KDF_M_KIB, MIN_KDF_P, MIN_KDF_T,
};
use data_encoding::BASE64URL_NOPAD;
use ulid::Ulid;
use zeroize::Zeroizing;

use crate::error::ApiError;

const MAX_EMAIL_LEN: usize = 254;
const MAX_WRAPPED_KEY_BYTES: usize = 1024;
const MIN_WRAPPED_KEY_BYTES: usize = 41;
const MAX_DEVICE_META_BYTES: usize = 4096;
const MAX_COVERS_ENTRIES: usize = 256;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Email {
    trimmed: String,
    normalized: String,
}

impl Email {
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_EMAIL_LEN {
            return Err(ApiError::bad_request("invalid email"));
        }
        if trimmed
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        {
            return Err(ApiError::bad_request("invalid email"));
        }
        let Some((local, domain)) = trimmed.split_once('@') else {
            return Err(ApiError::bad_request("invalid email"));
        };
        if local.is_empty() || domain.is_empty() || domain.contains('@') {
            return Err(ApiError::bad_request("invalid email"));
        }
        Ok(Self {
            trimmed: trimmed.to_owned(),
            normalized: trimmed.to_ascii_lowercase(),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.trimmed
    }

    pub fn normalized(&self) -> &str {
        &self.normalized
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AccountId(String);

impl AccountId {
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        let decoded = BASE64URL_NOPAD
            .decode(raw.as_bytes())
            .map_err(|_| ApiError::bad_request("invalid account_id encoding"))?;
        if decoded.len() != 16 {
            return Err(ApiError::bad_request("account_id must decode to 16 bytes"));
        }
        Ok(Self(BASE64URL_NOPAD.encode(&decoded)))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct DeviceId(String);

impl DeviceId {
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        let parsed = Ulid::from_str(raw.trim())
            .map_err(|_| ApiError::bad_request("device_id must be a valid ULID"))?;
        Ok(Self(parsed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub struct AuthSecret(Zeroizing<[u8; 32]>);

impl AuthSecret {
    pub fn parse(raw: &str, field: &'static str) -> Result<Self, ApiError> {
        let decoded = Zeroizing::new(
            BASE64URL_NOPAD
                .decode(raw.as_bytes())
                .map_err(|_| ApiError::bad_request(format!("invalid {field} encoding")))?,
        );
        if decoded.len() != 32 {
            return Err(ApiError::bad_request(format!(
                "{field} must decode to 32 bytes"
            )));
        }
        let mut bytes = Zeroizing::new([0u8; 32]);
        bytes.copy_from_slice(&decoded);
        Ok(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for AuthSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthSecret([redacted])")
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WrappedKeyBytes(Vec<u8>);

impl WrappedKeyBytes {
    pub fn parse(raw: &str, field: &'static str) -> Result<Self, ApiError> {
        let decoded = BASE64URL_NOPAD
            .decode(raw.as_bytes())
            .map_err(|_| ApiError::bad_request(format!("invalid {field} encoding")))?;
        if decoded.len() < MIN_WRAPPED_KEY_BYTES || decoded.len() > MAX_WRAPPED_KEY_BYTES {
            return Err(ApiError::bad_request(format!(
                "{field} length out of range"
            )));
        }
        Ok(Self(decoded))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceMetaBytes(Vec<u8>);

impl DeviceMetaBytes {
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        let decoded = BASE64URL_NOPAD
            .decode(raw.as_bytes())
            .map_err(|_| ApiError::bad_request("invalid device meta encoding"))?;
        if decoded.len() > MAX_DEVICE_META_BYTES {
            return Err(ApiError::bad_request("device meta too large"));
        }
        Ok(Self(decoded))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DigestBytes([u8; 32]);

impl DigestBytes {
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        let decoded = BASE64URL_NOPAD
            .decode(raw.trim().as_bytes())
            .map_err(|_| ApiError::bad_request("invalid X-Canopy-Digest encoding"))?;
        let arr: [u8; 32] = decoded
            .try_into()
            .map_err(|_| ApiError::bad_request("X-Canopy-Digest must be 32 bytes"))?;
        Ok(Self(arr))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidatedKdf(KdfInfo);

impl ValidatedKdf {
    pub fn parse(kdf: KdfInfo) -> Result<Self, ApiError> {
        if kdf.alg != KDF_ALG_ARGON2ID {
            return Err(ApiError::bad_request("unsupported kdf.alg"));
        }
        if kdf.m_kib < MIN_KDF_M_KIB || kdf.m_kib > MAX_KDF_M_KIB {
            return Err(ApiError::bad_request("kdf.m_kib out of range"));
        }
        if kdf.t < MIN_KDF_T || kdf.t > MAX_KDF_T {
            return Err(ApiError::bad_request("kdf.t out of range"));
        }
        if kdf.p < MIN_KDF_P || kdf.p > MAX_KDF_P {
            return Err(ApiError::bad_request("kdf.p out of range"));
        }
        let salt = BASE64URL_NOPAD
            .decode(kdf.salt.as_bytes())
            .map_err(|_| ApiError::bad_request("invalid kdf.salt encoding"))?;
        if salt.len() != 16 {
            return Err(ApiError::bad_request("kdf.salt must decode to 16 bytes"));
        }
        Ok(Self(KdfInfo {
            alg: kdf.alg,
            m_kib: kdf.m_kib,
            t: kdf.t,
            p: kdf.p,
            salt: BASE64URL_NOPAD.encode(&salt),
        }))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.0).expect("KdfInfo serialization cannot fail")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ItemKind {
    Batch,
    Snapshot,
}

impl ItemKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Batch => KIND_BATCH,
            Self::Snapshot => KIND_SNAPSHOT,
        }
    }

    pub fn from_db(raw: &str) -> Self {
        match raw {
            KIND_SNAPSHOT => Self::Snapshot,
            _ => Self::Batch,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResetTokenPurpose {
    Recovery,
    WipeReset,
}

impl ResetTokenPurpose {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Recovery => "recovery",
            Self::WipeReset => "wipe_reset",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthContext {
    pub account_id: String,
    pub device_id: String,
    pub token_hash: [u8; 32],
}

pub(crate) struct AssetRequest {
    pub auth: AuthContext,
    pub id: String,
    pub epoch: u32,
}

pub fn parse_since(raw: Option<&str>) -> Result<BTreeMap<String, u64>, ApiError> {
    let mut cursors = BTreeMap::new();
    let Some(raw) = raw else {
        return Ok(cursors);
    };
    if raw.trim().is_empty() {
        return Ok(cursors);
    }
    for entry in raw.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((dev, seq_str)) = entry.split_once(':') else {
            return Err(ApiError::bad_request("invalid since cursor format"));
        };
        let dev = DeviceId::parse(dev)?;
        let seq: u64 = seq_str
            .parse()
            .map_err(|_| ApiError::bad_request("invalid since sequence number"))?;
        cursors.insert(dev.as_str().to_owned(), seq);
    }
    Ok(cursors)
}

pub fn parse_covers(raw: Option<&str>) -> Result<BTreeMap<String, u64>, ApiError> {
    let mut covers = BTreeMap::new();
    let Some(raw) = raw else {
        return Ok(covers);
    };
    if raw.trim().is_empty() {
        return Ok(covers);
    }
    let mut count = 0usize;
    for entry in raw.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            return Err(ApiError::bad_request("invalid X-Canopy-Covers header"));
        }
        count += 1;
        if count > MAX_COVERS_ENTRIES {
            return Err(ApiError::bad_request("too many X-Canopy-Covers entries"));
        }
        let Some((dev, seq_str)) = entry.split_once(':') else {
            return Err(ApiError::bad_request("invalid X-Canopy-Covers header"));
        };
        let dev = DeviceId::parse(dev)?;
        let seq: u64 = seq_str
            .trim()
            .parse()
            .map_err(|_| ApiError::bad_request("invalid X-Canopy-Covers sequence number"))?;
        if seq == 0 || i64::try_from(seq).is_err() {
            return Err(ApiError::bad_request(
                "X-Canopy-Covers sequence number out of range",
            ));
        }
        covers
            .entry(dev.as_str().to_owned())
            .and_modify(|existing: &mut u64| *existing = (*existing).max(seq))
            .or_insert(seq);
    }
    Ok(covers)
}

pub fn parse_bool_flag(raw: Option<&str>, name: &'static str) -> Result<bool, ApiError> {
    let Some(raw) = raw else {
        return Ok(false);
    };
    match raw.trim() {
        "" | "0" | "false" => Ok(false),
        "1" | "true" => Ok(true),
        _ => Err(ApiError::bad_request(format!("invalid {name} parameter"))),
    }
}
