#![allow(dead_code)]

use std::fmt;
use std::str::FromStr;

use anyhow::{anyhow, bail, ensure, Context, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use data_encoding::{BASE32_NOPAD, BASE64URL_NOPAD};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::browser::DeviceId;
use crate::secret::Secret;

type HmacSha256 = Hmac<Sha256>;

pub(crate) const ENVELOPE_VERSION: u8 = 1;
pub(crate) const DEFAULT_KDF_M_KIB: u32 = 65_536;
pub(crate) const DEFAULT_KDF_T: u32 = 3;
pub(crate) const DEFAULT_KDF_P: u32 = 1;
pub(crate) const MAX_INFLATED_BYTES: usize = 64 * 1024 * 1024;

// Upper bounds against an untrusted server advertising excessive KDF cost.
const MAX_KDF_M_KIB: u32 = 512 * 1024;
const MAX_KDF_T: u32 = 32;
const MAX_KDF_P: u32 = 16;

const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
const MIN_ENVELOPE_LEN: usize = 1 + NONCE_LEN + TAG_LEN;
const DEFLATE_LEVEL: u8 = 6;

const INFO_AUTH: &[u8] = b"canopy-sync/v1/auth";
const INFO_WRAP: &[u8] = b"canopy-sync/v1/wrap";
const INFO_STREAMS: &[u8] = b"canopy-sync/v1/streams";
const INFO_DIGEST: &[u8] = b"canopy-sync/v1/digest";
const INFO_DEVICES: &[u8] = b"canopy-sync/v1/devices";
const INFO_RECOVERY_AUTH: &[u8] = b"canopy-sync/v1/recovery-auth";
const INFO_RECOVERY_WRAP: &[u8] = b"canopy-sync/v1/recovery-wrap";

const AAD_ACCOUNT_KEY: &[u8] = b"canopy-sync/v1/key";
const AAD_RECOVERY_KEY: &[u8] = b"canopy-sync/v1/recovery-key";
const AAD_STREAM: &[u8] = b"canopy-sync/v1/stream";
const AAD_DEVICE_META: &[u8] = b"canopy-sync/v1/device-meta";

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|err| anyhow!("OS randomness failed: {err}"))?;
    Ok(buf)
}

fn random_secret<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut buf = Zeroizing::new([0u8; N]);
    getrandom::fill(&mut *buf).map_err(|err| anyhow!("OS randomness failed: {err}"))?;
    Ok(buf)
}

fn hkdf_derive(salt: Option<&[u8]>, ikm: &[u8], info: &[u8], out: &mut [u8]) -> Result<()> {
    Hkdf::<Sha256>::new(salt, ikm)
        .expand(info, out)
        .map_err(|err| anyhow!("HKDF expand failed: {err}"))
}

fn hkdf_expand_32(ikm: &[u8], info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf_derive(None, ikm, info, &mut *out).expect("32-byte HKDF-SHA256 output is always valid");
    out
}

fn push_field(aad: &mut Vec<u8>, bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).expect("AAD field fits in u32");
    aad.extend_from_slice(&len.to_be_bytes());
    aad.extend_from_slice(bytes);
}

fn key_wrap_aad(domain: &[u8], version: u8, account: AccountId, epoch: u32) -> Vec<u8> {
    let mut aad = Vec::with_capacity(4 + domain.len() + 1 + 4 + 16 + 4);
    push_field(&mut aad, domain);
    aad.push(version);
    push_field(&mut aad, account.as_bytes());
    aad.extend_from_slice(&epoch.to_be_bytes());
    aad
}

fn stream_aad(version: u8, at: &Position) -> Vec<u8> {
    let kind = at.kind.as_str().as_bytes();
    let mut aad = Vec::with_capacity(4 + AAD_STREAM.len() + 1 + 20 + 4 + 20 + 4 + kind.len() + 8);
    push_field(&mut aad, AAD_STREAM);
    aad.push(version);
    push_field(&mut aad, at.account.as_bytes());
    aad.extend_from_slice(&at.epoch.to_be_bytes());
    push_field(&mut aad, &at.device.0.to_bytes());
    push_field(&mut aad, kind);
    aad.extend_from_slice(&at.seq.to_be_bytes());
    aad
}

fn device_meta_aad(version: u8, account: AccountId, device: DeviceId) -> Vec<u8> {
    let mut aad = Vec::with_capacity(4 + AAD_DEVICE_META.len() + 1 + 20 + 20);
    push_field(&mut aad, AAD_DEVICE_META);
    aad.push(version);
    push_field(&mut aad, account.as_bytes());
    push_field(&mut aad, &device.0.to_bytes());
    aad
}

fn seal_aead_with_nonce(
    key: &[u8; 32],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| anyhow!("Encryption failed"))?;
    let mut out = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
    out.push(ENVELOPE_VERSION);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

fn seal_aead(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let nonce = random_bytes::<NONCE_LEN>()?;
    seal_aead_with_nonce(key, &nonce, aad, plaintext)
}

fn open_aead(
    key: &[u8; 32],
    aad: &[u8],
    envelope: &[u8],
    auth_error: &'static str,
) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(envelope.len() >= MIN_ENVELOPE_LEN, "Envelope too short");
    let version = envelope[0];
    ensure!(
        version == ENVELOPE_VERSION,
        "Unsupported envelope version: {version}"
    );
    let nonce = XNonce::from_slice(&envelope[1..1 + NONCE_LEN]);
    let ciphertext = &envelope[1 + NONCE_LEN..];
    let cipher = XChaCha20Poly1305::new(key.into());
    let plaintext = cipher
        .decrypt(
            nonce,
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| anyhow!(auth_error))?;
    Ok(Zeroizing::new(plaintext))
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) struct AccountId([u8; 16]);

impl AccountId {
    pub(crate) fn generate() -> Result<Self> {
        random_bytes::<16>().map(Self)
    }

    pub(crate) fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl fmt::Display for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&BASE64URL_NOPAD.encode(&self.0))
    }
}

impl fmt::Debug for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AccountId({self})")
    }
}

impl FromStr for AccountId {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let bytes = BASE64URL_NOPAD
            .decode(s.as_bytes())
            .context("Invalid account id encoding")?;
        let arr: [u8; 16] = bytes
            .try_into()
            .map_err(|_| anyhow!("Account id must be 16 bytes"))?;
        Ok(Self(arr))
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
        random_bytes::<16>().map(Self::default_with_salt)
    }

    pub(crate) fn with_random_salt(m_kib: u32, t: u32, p: u32) -> Result<Self> {
        let salt = random_bytes::<16>()?;
        Ok(Self { m_kib, t, p, salt })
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

    pub(crate) fn to_base64url(self) -> String {
        BASE64URL_NOPAD.encode(&self.0)
    }

    pub(crate) fn from_base64url(encoded: &str) -> Result<Self> {
        let bytes = BASE64URL_NOPAD
            .decode(encoded.as_bytes())
            .context("Invalid digest encoding")?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| anyhow!("Digest must be 32 bytes"))?;
        Ok(Self(arr))
    }
}

fn stretch_bytes(password: &[u8], params: &KdfParams) -> Result<Stretched> {
    ensure!(
        params.m_kib <= MAX_KDF_M_KIB,
        "Argon2id memory {} KiB exceeds limit",
        params.m_kib
    );
    ensure!(
        params.t <= MAX_KDF_T,
        "Argon2id iterations {} exceeds limit",
        params.t
    );
    ensure!(
        params.p <= MAX_KDF_P,
        "Argon2id parallelism {} exceeds limit",
        params.p
    );
    let argon_params = Params::new(params.m_kib, params.t, params.p, Some(32))
        .map_err(|err| anyhow!("Invalid Argon2id parameters: {err}"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut out = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(password, &params.salt, &mut *out)
        .map_err(|err| anyhow!("Argon2id hashing failed: {err}"))?;
    Ok(Stretched(out))
}

pub(crate) fn stretch(password: &str, params: &KdfParams) -> Result<Stretched> {
    stretch_bytes(password.as_bytes(), params)
}

impl Stretched {
    pub(crate) fn split(&self) -> (AuthKey, WrapKey) {
        let auth = AuthKey(hkdf_expand_32(&*self.0, INFO_AUTH));
        let wrap = WrapKey(hkdf_expand_32(&*self.0, INFO_WRAP));
        (auth, wrap)
    }
}

impl AuthKey {
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn to_base64url(&self) -> Zeroizing<String> {
        Zeroizing::new(BASE64URL_NOPAD.encode(&*self.0))
    }
}

impl RecoveryAuthKey {
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn to_base64url(&self) -> Zeroizing<String> {
        Zeroizing::new(BASE64URL_NOPAD.encode(&*self.0))
    }
}

impl AccountKey {
    pub(crate) fn generate() -> Result<Self> {
        random_secret::<32>().map(Self)
    }

    pub(crate) fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub(crate) fn from_zeroizing(bytes: Zeroizing<[u8; 32]>) -> Self {
        Self(bytes)
    }

    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn wrap(
        &self,
        with: &WrapKey,
        account: AccountId,
        epoch: u32,
    ) -> Result<WrappedKey> {
        let aad = key_wrap_aad(AAD_ACCOUNT_KEY, ENVELOPE_VERSION, account, epoch);
        seal_aead(&with.0, &aad, &*self.0).map(WrappedKey)
    }

    pub(crate) fn unwrap(
        wrapped: &WrappedKey,
        with: &WrapKey,
        account: AccountId,
        epoch: u32,
    ) -> Result<Self> {
        let aad = key_wrap_aad(AAD_ACCOUNT_KEY, ENVELOPE_VERSION, account, epoch);
        let plain = open_aead(&with.0, &aad, &wrapped.0, "Wrong password")?;
        Self::from_unwrapped(&plain)
    }

    pub(crate) fn wrap_recovery(
        &self,
        with: &RecoveryWrapKey,
        account: AccountId,
        epoch: u32,
    ) -> Result<RecoveryWrappedKey> {
        let aad = key_wrap_aad(AAD_RECOVERY_KEY, ENVELOPE_VERSION, account, epoch);
        seal_aead(&with.0, &aad, &*self.0).map(RecoveryWrappedKey)
    }

    pub(crate) fn unwrap_recovery(
        wrapped: &RecoveryWrappedKey,
        with: &RecoveryWrapKey,
        account: AccountId,
        epoch: u32,
    ) -> Result<Self> {
        let aad = key_wrap_aad(AAD_RECOVERY_KEY, ENVELOPE_VERSION, account, epoch);
        let plain = open_aead(&with.0, &aad, &wrapped.0, "Wrong recovery key")?;
        Self::from_unwrapped(&plain)
    }

    fn from_unwrapped(plain: &[u8]) -> Result<Self> {
        ensure!(plain.len() == 32, "Unwrapped account key has wrong length");
        let mut key = Zeroizing::new([0u8; 32]);
        key.copy_from_slice(plain);
        Ok(Self(key))
    }

    pub(crate) fn stream_key(&self) -> StreamKey {
        StreamKey(hkdf_expand_32(&*self.0, INFO_STREAMS))
    }

    pub(crate) fn digest_key(&self) -> DigestKey {
        DigestKey(hkdf_expand_32(&*self.0, INFO_DIGEST))
    }

    pub(crate) fn device_key(&self) -> DeviceKey {
        DeviceKey(hkdf_expand_32(&*self.0, INFO_DEVICES))
    }
}

fn digest_bytes(key: &[u8], plaintext: &[u8]) -> [u8; 32] {
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC-SHA256 accepts any key size");
    mac.update(plaintext);
    mac.finalize().into_bytes().into()
}

pub(crate) fn digest(key: &DigestKey, plaintext: &[u8]) -> Digest {
    Digest(digest_bytes(&*key.0, plaintext))
}

pub(crate) fn verify_digest(key: &DigestKey, plaintext: &[u8], expected: &Digest) -> bool {
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(&*key.0).expect("HMAC-SHA256 accepts any key size");
    mac.update(plaintext);
    mac.verify_slice(&expected.0).is_ok()
}

pub(crate) fn seal(key: &StreamKey, at: &Position, plaintext: &[u8]) -> Result<Envelope> {
    let compressed = Zeroizing::new(miniz_oxide::deflate::compress_to_vec(
        plaintext,
        DEFLATE_LEVEL,
    ));
    let aad = stream_aad(ENVELOPE_VERSION, at);
    seal_aead(&key.0, &aad, &compressed).map(Envelope)
}

pub(crate) fn open(key: &StreamKey, at: &Position, envelope: &Envelope) -> Result<Vec<u8>> {
    let aad = stream_aad(ENVELOPE_VERSION, at);
    // Verify the AEAD tag before inflating so untrusted bytes never reach the decompressor.
    let compressed = open_aead(&key.0, &aad, &envelope.0, "Invalid stream envelope")?;
    miniz_oxide::inflate::decompress_to_vec_with_limit(&compressed, MAX_INFLATED_BYTES)
        .map_err(|err| anyhow!("Failed to inflate stream payload: {err:?}"))
}

pub(crate) fn seal_device_meta(
    key: &DeviceKey,
    account: AccountId,
    device: DeviceId,
    plaintext: &[u8],
) -> Result<SealedDeviceMeta> {
    let aad = device_meta_aad(ENVELOPE_VERSION, account, device);
    seal_aead(&key.0, &aad, plaintext).map(SealedDeviceMeta)
}

pub(crate) fn open_device_meta(
    key: &DeviceKey,
    account: AccountId,
    device: DeviceId,
    sealed: &SealedDeviceMeta,
) -> Result<Vec<u8>> {
    let aad = device_meta_aad(ENVELOPE_VERSION, account, device);
    let plain = open_aead(&key.0, &aad, &sealed.0, "Invalid device metadata")?;
    Ok(plain.to_vec())
}

impl RecoverySecret {
    pub(crate) fn generate() -> Result<Self> {
        random_secret::<20>().map(Self)
    }

    pub(crate) fn display(&self) -> Secret {
        let raw = Zeroizing::new(BASE32_NOPAD.encode(&*self.0));
        let mut grouped = String::with_capacity(39);
        for (i, chunk) in raw.as_bytes().chunks(4).enumerate() {
            if i > 0 {
                grouped.push('-');
            }
            grouped.push_str(std::str::from_utf8(chunk).expect("base32 is ASCII"));
        }
        Secret::new(grouped)
    }

    pub(crate) fn parse(text: &str) -> Result<Self> {
        let mut cleaned = Zeroizing::new(String::with_capacity(32));
        for ch in text.chars() {
            if ch.is_ascii_whitespace() || ch == '-' {
                continue;
            }
            if !ch.is_ascii() {
                bail!("Invalid character in recovery key");
            }
            cleaned.push(ch.to_ascii_uppercase());
        }
        ensure!(
            cleaned.len() == 32,
            "Recovery key must be 32 base32 characters"
        );
        let decoded = Zeroizing::new(
            BASE32_NOPAD
                .decode(cleaned.as_bytes())
                .map_err(|_| anyhow!("Invalid recovery key"))?,
        );
        ensure!(decoded.len() == 20, "Recovery key must decode to 20 bytes");
        let mut bytes = Zeroizing::new([0u8; 20]);
        bytes.copy_from_slice(&decoded);
        Ok(Self(bytes))
    }

    pub(crate) fn split(&self) -> (RecoveryAuthKey, RecoveryWrapKey) {
        let auth = RecoveryAuthKey(hkdf_expand_32(&*self.0, INFO_RECOVERY_AUTH));
        let wrap = RecoveryWrapKey(hkdf_expand_32(&*self.0, INFO_RECOVERY_WRAP));
        (auth, wrap)
    }
}
