#![allow(dead_code)]

use std::fmt;
use std::str::FromStr;

use anyhow::Result;
use zeroize::Zeroizing;

use crate::browser::DeviceId;
use crate::secret::Secret;

pub(crate) const ENVELOPE_VERSION: u8 = 1;
pub(crate) const DEFAULT_KDF_M_KIB: u32 = 65_536;
pub(crate) const DEFAULT_KDF_T: u32 = 3;
pub(crate) const DEFAULT_KDF_P: u32 = 1;
pub(crate) const MAX_INFLATED_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) struct AccountId([u8; 16]);

impl AccountId {
    pub(crate) fn generate() -> Result<Self> {
        todo!()
    }

    pub(crate) fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl fmt::Display for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&data_encoding::BASE64URL_NOPAD.encode(&self.0))
    }
}

impl fmt::Debug for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AccountId({self})")
    }
}

impl FromStr for AccountId {
    type Err = anyhow::Error;

    fn from_str(_s: &str) -> Result<Self> {
        todo!()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct KdfParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
    pub salt: [u8; 16],
}

impl KdfParams {
    pub(crate) fn default_with_salt(salt: [u8; 16]) -> Self {
        Self {
            m_kib: DEFAULT_KDF_M_KIB,
            t: DEFAULT_KDF_T,
            p: DEFAULT_KDF_P,
            salt,
        }
    }

    pub(crate) fn generate() -> Result<Self> {
        todo!()
    }

    pub(crate) fn with_random_salt(_m_kib: u32, _t: u32, _p: u32) -> Result<Self> {
        todo!()
    }
}

macro_rules! secret_bytes {
    ($name:ident, $len:literal) => {
        pub(crate) struct $name(Zeroizing<[u8; $len]>);

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "(..)"))
            }
        }
    };
}

secret_bytes!(Stretched, 32);
secret_bytes!(AuthKey, 32);
secret_bytes!(WrapKey, 32);
secret_bytes!(AccountKey, 32);
secret_bytes!(StreamKey, 32);
secret_bytes!(DigestKey, 32);
secret_bytes!(DeviceKey, 32);
secret_bytes!(RecoverySecret, 20);
secret_bytes!(RecoveryAuthKey, 32);
secret_bytes!(RecoveryWrapKey, 32);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct WrappedKey(pub Vec<u8>);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RecoveryWrappedKey(pub Vec<u8>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ItemKind {
    Batch,
    Snapshot,
}

impl ItemKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Batch => "batch",
            Self::Snapshot => "snapshot",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Position {
    pub account: AccountId,
    pub epoch: u32,
    pub device: DeviceId,
    pub kind: ItemKind,
    pub seq: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Envelope(pub Vec<u8>);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SealedDeviceMeta(pub Vec<u8>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Digest(pub [u8; 32]);

impl Digest {
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn to_base64url(&self) -> String {
        todo!()
    }

    pub(crate) fn from_base64url(_encoded: &str) -> Result<Self> {
        todo!()
    }
}

pub(crate) fn stretch(_password: &str, _params: &KdfParams) -> Result<Stretched> {
    todo!()
}

impl Stretched {
    pub(crate) fn split(&self) -> (AuthKey, WrapKey) {
        todo!()
    }
}

impl AuthKey {
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn to_base64url(&self) -> Zeroizing<String> {
        todo!()
    }
}

impl RecoveryAuthKey {
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn to_base64url(&self) -> Zeroizing<String> {
        todo!()
    }
}

impl AccountKey {
    pub(crate) fn generate() -> Result<Self> {
        todo!()
    }

    pub(crate) fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn wrap(
        &self,
        _with: &WrapKey,
        _account: AccountId,
        _epoch: u32,
    ) -> Result<WrappedKey> {
        todo!()
    }

    pub(crate) fn unwrap(
        _wrapped: &WrappedKey,
        _with: &WrapKey,
        _account: AccountId,
        _epoch: u32,
    ) -> Result<Self> {
        todo!()
    }

    pub(crate) fn wrap_recovery(
        &self,
        _with: &RecoveryWrapKey,
        _account: AccountId,
        _epoch: u32,
    ) -> Result<RecoveryWrappedKey> {
        todo!()
    }

    pub(crate) fn unwrap_recovery(
        _wrapped: &RecoveryWrappedKey,
        _with: &RecoveryWrapKey,
        _account: AccountId,
        _epoch: u32,
    ) -> Result<Self> {
        todo!()
    }

    pub(crate) fn stream_key(&self) -> StreamKey {
        todo!()
    }

    pub(crate) fn digest_key(&self) -> DigestKey {
        todo!()
    }

    pub(crate) fn device_key(&self) -> DeviceKey {
        todo!()
    }
}

pub(crate) fn digest(_key: &DigestKey, _plaintext: &[u8]) -> Digest {
    todo!()
}

pub(crate) fn verify_digest(_key: &DigestKey, _plaintext: &[u8], _expected: &Digest) -> bool {
    todo!()
}

pub(crate) fn seal(_key: &StreamKey, _at: &Position, _plaintext: &[u8]) -> Result<Envelope> {
    todo!()
}

pub(crate) fn open(_key: &StreamKey, _at: &Position, _envelope: &Envelope) -> Result<Vec<u8>> {
    todo!()
}

pub(crate) fn seal_device_meta(
    _key: &DeviceKey,
    _account: AccountId,
    _device: DeviceId,
    _plaintext: &[u8],
) -> Result<SealedDeviceMeta> {
    todo!()
}

pub(crate) fn open_device_meta(
    _key: &DeviceKey,
    _account: AccountId,
    _device: DeviceId,
    _sealed: &SealedDeviceMeta,
) -> Result<Vec<u8>> {
    todo!()
}

impl RecoverySecret {
    pub(crate) fn generate() -> Result<Self> {
        todo!()
    }

    pub(crate) fn display(&self) -> Secret {
        todo!()
    }

    pub(crate) fn parse(_text: &str) -> Result<Self> {
        todo!()
    }

    pub(crate) fn split(&self) -> (RecoveryAuthKey, RecoveryWrapKey) {
        todo!()
    }
}
