use std::fmt;
use std::str::FromStr;
use std::sync::OnceLock;

use anyhow::{anyhow, bail, ensure, Context, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use data_encoding::{Encoding, Specification, BASE64URL_NOPAD};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

use crate::browser::DeviceId;
use crate::secret::Secret;

type HmacSha256 = Hmac<Sha256>;

pub(crate) use canopy_sync_wire::{DEFAULT_KDF_M_KIB, DEFAULT_KDF_P, DEFAULT_KDF_T};
use canopy_sync_wire::{MAX_KDF_M_KIB, MAX_KDF_P, MAX_KDF_T, MIN_KDF_M_KIB, MIN_KDF_P, MIN_KDF_T};

#[allow(dead_code)]
pub(crate) const ENVELOPE_VERSION: u8 = 1;
#[allow(dead_code)]
pub(crate) const MAX_INFLATED_BYTES: usize = 64 * 1024 * 1024;

const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
const MIN_ENVELOPE_LEN: usize = 1 + NONCE_LEN + TAG_LEN;
const DEFLATE_LEVEL: u8 = 6;

const INFO_AUTH: &[u8] = b"canopy-sync/v1/auth";
const INFO_WRAP: &[u8] = b"canopy-sync/v1/wrap";
const INFO_STREAMS: &[u8] = b"canopy-sync/v1/streams";
const INFO_DIGEST: &[u8] = b"canopy-sync/v1/digest";
const INFO_DEVICES: &[u8] = b"canopy-sync/v1/devices";
const INFO_LOGINS: &[u8] = b"canopy-sync/v1/logins";
const INFO_RECOVERY_AUTH: &[u8] = b"canopy-sync/v1/recovery-auth";
const INFO_RECOVERY_WRAP: &[u8] = b"canopy-sync/v1/recovery-wrap";

const AAD_ACCOUNT_KEY: &[u8] = b"canopy-sync/v1/key";
const AAD_RECOVERY_KEY: &[u8] = b"canopy-sync/v1/recovery-key";
const AAD_STREAM: &[u8] = b"canopy-sync/v1/stream";
const AAD_DEVICE_META: &[u8] = b"canopy-sync/v1/device-meta";

pub(super) fn crockford_base32() -> &'static Encoding {
    static ENC: OnceLock<Encoding> = OnceLock::new();
    ENC.get_or_init(|| {
        let mut spec = Specification::new();
        spec.symbols.push_str("0123456789ABCDEFGHJKMNPQRSTVWXYZ");
        spec.encoding().expect("valid Crockford Base32 alphabet")
    })
}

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

#[allow(dead_code)]
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) struct AccountId([u8; 16]);

#[allow(dead_code)]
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

#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct KdfParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
    pub salt: [u8; 16],
}

#[allow(dead_code)]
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
        #[allow(dead_code)]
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

#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct WrappedKey(pub Vec<u8>);

#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RecoveryWrappedKey(pub Vec<u8>);

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ItemKind {
    Batch,
    Snapshot,
}

#[allow(dead_code)]
impl ItemKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Batch => "batch",
            Self::Snapshot => "snapshot",
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Position {
    pub account: AccountId,
    pub epoch: u32,
    pub device: DeviceId,
    pub kind: ItemKind,
    pub seq: u64,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Envelope(pub Vec<u8>);

#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SealedDeviceMeta(pub Vec<u8>);

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Digest(pub [u8; 32]);

#[allow(dead_code)]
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

fn stretch_raw(password: &[u8], salt: &[u8], m_kib: u32, t: u32, p: u32) -> Result<Stretched> {
    ensure!(
        m_kib <= MAX_KDF_M_KIB,
        "Argon2id memory {m_kib} KiB exceeds limit"
    );
    ensure!(t <= MAX_KDF_T, "Argon2id iterations {t} exceeds limit");
    ensure!(p <= MAX_KDF_P, "Argon2id parallelism {p} exceeds limit");
    let argon_params = Params::new(m_kib, t, p, Some(32))
        .map_err(|err| anyhow!("Invalid Argon2id parameters: {err}"))?;
    let mut blocks = Zeroizing::new(vec![argon2::Block::default(); argon_params.block_count()]);
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut out = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into_with_memory(password, salt, &mut *out, &mut blocks[..])
        .map_err(|err| anyhow!("Argon2id hashing failed: {err}"))?;
    Ok(Stretched(out))
}

fn stretch_normalized(password: &str, params: &KdfParams) -> Result<Stretched> {
    // RFC 8265 OpaqueString: normalize to NFC so keyboards/IMEs producing NFD derive the same keys.
    let mut normalized = Zeroizing::new(String::with_capacity(password.len()));
    normalized.extend(password.nfc());
    stretch_raw(
        normalized.as_bytes(),
        &params.salt,
        params.m_kib,
        params.t,
        params.p,
    )
}

#[allow(dead_code)]
pub(crate) fn stretch(password: &str, params: &KdfParams) -> Result<Stretched> {
    ensure!(
        params.m_kib >= MIN_KDF_M_KIB && params.t >= MIN_KDF_T && params.p >= MIN_KDF_P,
        "Server asked for weaker protection than Canopy allows"
    );
    stretch_normalized(password, params)
}

#[cfg(test)]
fn stretch_for_test(password: &str, params: &KdfParams) -> Result<Stretched> {
    stretch_normalized(password, params)
}

#[allow(dead_code)]
impl WrapKey {
    pub(super) fn from_pairing_bytes(bytes: &[u8; 32]) -> Self {
        Self(Zeroizing::new(*bytes))
    }
}

#[allow(dead_code)]
impl Stretched {
    pub(crate) fn split(&self) -> (AuthKey, WrapKey) {
        let auth = AuthKey(hkdf_expand_32(&*self.0, INFO_AUTH));
        let wrap = WrapKey(hkdf_expand_32(&*self.0, INFO_WRAP));
        (auth, wrap)
    }
}

#[allow(dead_code)]
impl AuthKey {
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn to_base64url(&self) -> Zeroizing<String> {
        Zeroizing::new(BASE64URL_NOPAD.encode(&*self.0))
    }
}

#[allow(dead_code)]
impl RecoveryAuthKey {
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn to_base64url(&self) -> Zeroizing<String> {
        Zeroizing::new(BASE64URL_NOPAD.encode(&*self.0))
    }
}

#[allow(dead_code)]
impl AccountKey {
    pub(crate) fn generate() -> Result<Self> {
        random_secret::<32>().map(Self)
    }

    pub(crate) fn from_bytes(bytes: &[u8; 32]) -> Self {
        let mut key = Zeroizing::new([0u8; 32]);
        key.copy_from_slice(bytes);
        Self(key)
    }

    pub(crate) fn from_zeroizing(bytes: Zeroizing<[u8; 32]>) -> Self {
        Self(bytes)
    }

    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn wrap_inner(
        &self,
        with: &WrapKey,
        account: AccountId,
        epoch: u32,
        nonce: Option<&[u8; NONCE_LEN]>,
    ) -> Result<WrappedKey> {
        let aad = key_wrap_aad(AAD_ACCOUNT_KEY, ENVELOPE_VERSION, account, epoch);
        match nonce {
            Some(n) => seal_aead_with_nonce(&with.0, n, &aad, &*self.0),
            None => seal_aead(&with.0, &aad, &*self.0),
        }
        .map(WrappedKey)
    }

    pub(crate) fn wrap(
        &self,
        with: &WrapKey,
        account: AccountId,
        epoch: u32,
    ) -> Result<WrappedKey> {
        self.wrap_inner(with, account, epoch, None)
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

    pub(super) fn asset_keys(&self, account: AccountId, epoch: u32) -> AssetKeys {
        AssetKeys {
            encryption: hkdf_expand_32(&*self.0, b"canopy-sync/v1/assets"),
            ids: hkdf_expand_32(&*self.0, b"canopy-sync/v1/asset-ids"),
            account,
            epoch,
        }
    }

    pub(crate) fn logins_key(
        &self,
        account: AccountId,
        epoch: u32,
    ) -> crate::logins::exchange::LoginsKey {
        crate::logins::exchange::LoginsKey::new(
            *account.as_bytes(),
            epoch,
            hkdf_expand_32(&*self.0, INFO_LOGINS),
        )
    }
}

pub(super) struct AssetKeys {
    encryption: Zeroizing<[u8; 32]>,
    ids: Zeroizing<[u8; 32]>,
    account: AccountId,
    epoch: u32,
}

pub(super) struct Asset<'a> {
    pub id: String,
    aad: Vec<u8>,
    key: &'a [u8; 32],
}

impl AssetKeys {
    pub(super) fn asset(&self, hash: &str, part: &str) -> Asset<'_> {
        let mut aad = key_wrap_aad(
            b"canopy-sync/v1/asset",
            ENVELOPE_VERSION,
            self.account,
            self.epoch,
        );
        push_field(&mut aad, hash.as_bytes());
        push_field(&mut aad, part.as_bytes());
        Asset {
            id: data_encoding::HEXLOWER.encode(&digest_bytes(&*self.ids, &aad)),
            aad,
            key: &self.encryption,
        }
    }
}

impl Asset<'_> {
    pub(super) fn seal(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        seal_aead(self.key, &self.aad, bytes)
    }

    pub(super) fn open(&self, envelope: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        open_aead(self.key, &self.aad, envelope, "Image authentication failed")
    }
}

fn digest_bytes(key: &[u8], plaintext: &[u8]) -> [u8; 32] {
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC-SHA256 accepts any key size");
    mac.update(plaintext);
    mac.finalize().into_bytes().into()
}

#[allow(dead_code)]
pub(crate) fn digest(key: &DigestKey, plaintext: &[u8]) -> Digest {
    Digest(digest_bytes(&*key.0, plaintext))
}

#[allow(dead_code)]
pub(crate) fn verify_digest(key: &DigestKey, plaintext: &[u8], expected: &Digest) -> bool {
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(&*key.0).expect("HMAC-SHA256 accepts any key size");
    mac.update(plaintext);
    mac.verify_slice(&expected.0).is_ok()
}

fn seal_inner(
    key: &StreamKey,
    at: &Position,
    plaintext: &[u8],
    nonce: Option<&[u8; NONCE_LEN]>,
) -> Result<Envelope> {
    let compressed = Zeroizing::new(miniz_oxide::deflate::compress_to_vec(
        plaintext,
        DEFLATE_LEVEL,
    ));
    let aad = stream_aad(ENVELOPE_VERSION, at);
    match nonce {
        Some(n) => seal_aead_with_nonce(&key.0, n, &aad, &compressed),
        None => seal_aead(&key.0, &aad, &compressed),
    }
    .map(Envelope)
}

#[allow(dead_code)]
pub(crate) fn seal(key: &StreamKey, at: &Position, plaintext: &[u8]) -> Result<Envelope> {
    seal_inner(key, at, plaintext, None)
}

#[allow(dead_code)]
pub(crate) fn open(
    key: &StreamKey,
    at: &Position,
    envelope: &Envelope,
) -> Result<Zeroizing<Vec<u8>>> {
    let aad = stream_aad(ENVELOPE_VERSION, at);
    // Verify the AEAD tag before inflating so untrusted bytes never reach the decompressor.
    let compressed = open_aead(&key.0, &aad, &envelope.0, "Invalid stream envelope")?;
    let inflated =
        miniz_oxide::inflate::decompress_to_vec_with_limit(&compressed, MAX_INFLATED_BYTES)
            .map_err(|err| anyhow!("Failed to inflate stream payload: {err:?}"))?;
    Ok(Zeroizing::new(inflated))
}

#[allow(dead_code)]
pub(crate) fn seal_device_meta(
    key: &DeviceKey,
    account: AccountId,
    device: DeviceId,
    plaintext: &[u8],
) -> Result<SealedDeviceMeta> {
    let aad = device_meta_aad(ENVELOPE_VERSION, account, device);
    seal_aead(&key.0, &aad, plaintext).map(SealedDeviceMeta)
}

#[allow(dead_code)]
pub(crate) fn open_device_meta(
    key: &DeviceKey,
    account: AccountId,
    device: DeviceId,
    sealed: &SealedDeviceMeta,
) -> Result<Zeroizing<Vec<u8>>> {
    let aad = device_meta_aad(ENVELOPE_VERSION, account, device);
    open_aead(&key.0, &aad, &sealed.0, "Invalid device metadata")
}

#[allow(dead_code)]
impl RecoverySecret {
    pub(crate) fn generate() -> Result<Self> {
        random_secret::<20>().map(Self)
    }

    pub(crate) fn display(&self) -> Secret {
        let raw = Zeroizing::new(crockford_base32().encode(&*self.0));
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
            if cleaned.len() == 32 {
                bail!("Recovery key must be 32 base32 characters");
            }
            let mapped = match ch.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                other => other,
            };
            cleaned.push(mapped);
        }
        ensure!(
            cleaned.len() == 32,
            "Recovery key must be 32 base32 characters"
        );
        let decoded = Zeroizing::new(
            crockford_base32()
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

#[cfg(test)]
mod tests {
    use super::*;
    use data_encoding::HEXLOWER;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use ulid::Ulid;

    #[test]
    fn encrypted_images_bind_account_epoch_hash_and_part() -> Result<()> {
        let key = AccountKey::generate()?;
        let account = AccountId::generate()?;
        let keys = key.asset_keys(account, 1);
        let hash = "2".repeat(64);
        let original = keys.asset(&hash, "original");
        let body = original.seal(b"photo")?;
        assert_eq!(original.open(&body)?.as_slice(), b"photo");
        assert_ne!(original.seal(b"photo")?, body);
        assert_eq!(original.id.len(), 64);
        assert!(HEXLOWER.decode(original.id.as_bytes()).is_ok());
        assert_ne!(original.id, hash);
        let next = key.asset_keys(account, 2);
        let other = key.asset_keys(AccountId::generate()?, 1);
        let unrelated = AccountKey::generate()?.asset_keys(account, 1);
        for wrong in [
            next.asset(&hash, "original"),
            other.asset(&hash, "original"),
            unrelated.asset(&hash, "original"),
            keys.asset(&hash, "preview"),
            keys.asset(&"3".repeat(64), "original"),
        ] {
            assert_ne!(wrong.id, original.id);
            assert!(wrong.open(&body).is_err());
        }
        Ok(())
    }

    struct ZeroizeSpyAlloc;

    static BIG_FREED: AtomicUsize = AtomicUsize::new(0);
    static BIG_FREED_NONZERO: AtomicUsize = AtomicUsize::new(0);

    unsafe impl GlobalAlloc for ZeroizeSpyAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // Match Argon2 block allocations (align >= Block) and ignore Vec<u8> buffers from parallel tests.
            if layout.size() >= 32 * 1024 * 1024
                && layout.align() >= std::mem::align_of::<argon2::Block>()
            {
                BIG_FREED.fetch_add(1, Ordering::SeqCst);
                let slice = unsafe { std::slice::from_raw_parts(ptr, layout.size()) };
                // Compare zeroed pages in bulk, keeping an exact count on failure.
                const ZERO: [u8; 4096] = [0; 4096];
                let nonzero = slice
                    .chunks(ZERO.len())
                    .filter(|chunk| *chunk != &ZERO[..chunk.len()])
                    .map(|chunk| chunk.iter().filter(|b| **b != 0).count())
                    .sum();
                BIG_FREED_NONZERO.fetch_add(nonzero, Ordering::SeqCst);
            }
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static TEST_ALLOC: ZeroizeSpyAlloc = ZeroizeSpyAlloc;

    #[test]
    fn argon2_working_memory_is_zeroized_before_free() {
        let before = BIG_FREED.load(Ordering::SeqCst);
        let _ = stretch("hunter2-password", &KdfParams::default_with_salt([7; 16])).unwrap();
        let after = BIG_FREED.load(Ordering::SeqCst);
        let nonzero = BIG_FREED_NONZERO.load(Ordering::SeqCst);
        assert!(
            after > before,
            "expected Argon2id to allocate and free its 64 MiB working buffer"
        );
        assert_eq!(
            nonzero, 0,
            "64 MiB Argon2 block memory freed with {nonzero} nonzero bytes"
        );
    }

    fn hex(s: &str) -> Vec<u8> {
        let compact: String = s.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        HEXLOWER.decode(compact.as_bytes()).expect("valid hex")
    }

    fn fast_kdf(salt: [u8; 16]) -> KdfParams {
        KdfParams {
            m_kib: 256,
            t: 2,
            p: 1,
            salt,
        }
    }

    fn sample_position(account: AccountId, device: DeviceId) -> Position {
        Position {
            account,
            epoch: 1,
            device,
            kind: ItemKind::Batch,
            seq: 7,
        }
    }

    #[test]
    fn kat_argon2id_phc_reference_vectors() {
        struct Argon2Kat {
            m_kib: u32,
            t: u32,
            p: u32,
            password: &'static [u8],
            salt: &'static [u8],
            expected_hex: &'static str,
        }

        let cases = [
            Argon2Kat {
                m_kib: 256,
                t: 2,
                p: 1,
                password: b"password",
                salt: b"somesalt",
                expected_hex: "9dfeb910e80bad0311fee20f9c0e2b12c17987b4cac90c2ef54d5b3021c68bfe",
            },
            Argon2Kat {
                m_kib: 256,
                t: 2,
                p: 2,
                password: b"password",
                salt: b"somesalt",
                expected_hex: "6d093c501fd5999645e0ea3bf620d7b8be7fd2db59c20d9fff9539da2bf57037",
            },
            Argon2Kat {
                m_kib: 65_536,
                t: 2,
                p: 1,
                password: b"password",
                salt: b"somesalt",
                expected_hex: "09316115d5cf24ed5a15a31a3ba326e5cf32edc24702987c02b6566f61913cf7",
            },
        ];

        for case in cases {
            let stretched =
                stretch_raw(case.password, case.salt, case.m_kib, case.t, case.p).unwrap();
            assert_eq!(stretched.0.as_slice(), hex(case.expected_hex).as_slice());
        }
    }

    #[test]
    fn kat_hkdf_sha256_rfc5869() {
        let cases: &[(&str, &str, &str, &str)] = &[
            (
                "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b",
                "000102030405060708090a0b0c",
                "f0f1f2f3f4f5f6f7f8f9",
                "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865",
            ),
            (
                "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f\
                 202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f\
                 404142434445464748494a4b4c4d4e4f",
                "606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f\
                 808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f\
                 a0a1a2a3a4a5a6a7a8a9aaabacadaeaf",
                "b0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf\
                 d0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeef\
                 f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff",
                "b11e398dc80327a1c8e7f78c596a49344f012eda2d4efad8a050cc4c19afa97c\
                 59045a99cac7827271cb41c65e590e09da3275600c2f09b8367793a9aca3db71\
                 cc30c58179ec3e87c14c01d5c1f3434f1d87",
            ),
            (
                "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b",
                "",
                "",
                "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8",
            ),
        ];

        for &(ikm_hex, salt_hex, info_hex, okm_hex) in cases {
            let ikm = hex(ikm_hex);
            let salt_bytes = hex(salt_hex);
            let salt = if salt_bytes.is_empty() {
                None
            } else {
                Some(salt_bytes.as_slice())
            };
            let info = hex(info_hex);
            let expected = hex(okm_hex);
            let mut out = vec![0u8; expected.len()];
            hkdf_derive(salt, &ikm, &info, &mut out).unwrap();
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn kat_hmac_sha256_rfc4231() {
        let cases: &[(&[u8], &[u8], &str)] = &[
            (
                &[0x0b; 20],
                b"Hi There",
                "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
            ),
            (
                b"Jefe",
                b"what do ya want for nothing?",
                "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
            ),
            (
                &[0xaa; 20],
                &[0xdd; 50],
                "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe",
            ),
            (
                &[
                    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d,
                    0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19,
                ],
                &[0xcd; 50],
                "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b",
            ),
        ];

        for &(key, data, expected_hex) in cases {
            assert_eq!(
                digest_bytes(key, data).as_slice(),
                hex(expected_hex).as_slice()
            );
        }
    }

    #[test]
    fn kat_xchacha20poly1305_draft_appendix_a1() {
        let key: [u8; 32] = [
            0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x8b, 0x8c, 0x8d,
            0x8e, 0x8f, 0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0x9b,
            0x9c, 0x9d, 0x9e, 0x9f,
        ];
        let nonce: [u8; 24] = [
            0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x4b, 0x4c, 0x4d,
            0x4e, 0x4f, 0x50, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57,
        ];
        let aad: [u8; 12] = [
            0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
        ];
        let plaintext = b"Ladies and Gentlemen of the class of '99: \
            If I could offer you only one tip for the future, sunscreen would be it.";
        let expected_ct = hex(
            "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb\
             731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452\
             2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9\
             21f9664c97637da9768812f615c68b13b52e",
        );
        let expected_tag = hex("c0875924c1c7987947deafd8780acf49");

        let envelope = seal_aead_with_nonce(&key, &nonce, &aad, plaintext).unwrap();
        assert_eq!(envelope[0], ENVELOPE_VERSION);
        assert_eq!(&envelope[1..25], &nonce);
        assert_eq!(&envelope[25..envelope.len() - 16], expected_ct.as_slice());
        assert_eq!(&envelope[envelope.len() - 16..], expected_tag.as_slice());

        let opened = open_aead(&key, &aad, &envelope, "auth error").unwrap();
        assert_eq!(opened.as_slice(), plaintext);
    }

    #[test]
    fn end_to_end_golden_vector() {
        use super::super::vault::{SessionToken, VaultBlob, VAULT_VERSION};
        use url::Url;

        let salt: [u8; 16] = std::array::from_fn(|i| (i + 1) as u8);
        let params = KdfParams::default_with_salt(salt);
        let stretched = stretch("caf\u{00e9}-correct-horse-battery-staple", &params).unwrap();
        let (auth_key, wrap_key) = stretched.split();

        let account_id = AccountId(std::array::from_fn(|i| 0x10 + i as u8));
        let device_id = DeviceId(Ulid::from_bytes(std::array::from_fn(|i| 0x20 + i as u8)));
        let account_key_bytes: [u8; 32] = std::array::from_fn(|i| 0x30 + i as u8);
        let account_key = AccountKey::from_bytes(&account_key_bytes);

        let wrap_nonce: [u8; NONCE_LEN] = std::array::from_fn(|i| 0x40 + i as u8);
        let wrapped = account_key
            .wrap_inner(&wrap_key, account_id, 1, Some(&wrap_nonce))
            .unwrap();
        let unwrapped = AccountKey::unwrap(&wrapped, &wrap_key, account_id, 1).unwrap();
        assert_eq!(unwrapped.as_bytes(), account_key.as_bytes());

        let stream_key = account_key.stream_key();
        let digest_key = account_key.digest_key();
        let device_key = account_key.device_key();

        let pos = Position {
            account: account_id,
            epoch: 1,
            device: device_id,
            kind: ItemKind::Batch,
            seq: 42,
        };
        let plaintext =
            br#"{"format":1,"min_reader":1,"rows":[["p:1","url",[1,0],"https://example.com/a"]]}"#;
        let stream_nonce: [u8; NONCE_LEN] = std::array::from_fn(|i| 0x60 + i as u8);
        let sealed = seal_inner(&stream_key, &pos, plaintext, Some(&stream_nonce)).unwrap();
        assert_eq!(
            open(&stream_key, &pos, &sealed).unwrap().as_slice(),
            plaintext
        );

        let batch_digest = digest(&digest_key, plaintext);
        assert!(verify_digest(&digest_key, plaintext, &batch_digest));

        let vault = VaultBlob {
            version: VAULT_VERSION,
            server: Url::parse("https://sync.example.com").unwrap(),
            account_id,
            email: "alice@example.com".to_owned(),
            key_epoch: 1,
            device_id,
            session_token: SessionToken::new("tok_fixed_vector_0123456789abcdef".to_owned())
                .unwrap(),
            account_key: AccountKey::from_bytes(&account_key_bytes),
        };
        let vault_bytes = vault.encode().unwrap();

        assert_eq!(
            auth_key.as_bytes().as_slice(),
            hex("50989c63078f720c463127c3ec42a19f07bd3e2e0bb7da15a2ac4858d69c9763").as_slice()
        );
        assert_eq!(
            wrap_key.0.as_slice(),
            hex("b10c12b58353114b0b2b2fe387057357bc440135e0a430696e6c7c5d84272fec").as_slice()
        );
        assert_eq!(
            wrapped.0.as_slice(),
            hex("01404142434445464748494a4b4c4d4e4f5051525354555657\
                 7001ff9259d7438098a3cf7691cf8e219b142393f5577cec43a95942801ff9e8\
                 5f1550e8fb359b5d49377c5598d87b83")
            .as_slice()
        );
        assert_eq!(
            stream_key.0.as_slice(),
            hex("8f909a9500365e7907e6c917ca8eb309df2a13bb3ba44b87189abfa98ef86ab8").as_slice()
        );
        assert_eq!(
            digest_key.0.as_slice(),
            hex("a6fc443e82f86e0aa6b7f3992829675787513ef70e1db54d1210422b53ece9fc").as_slice()
        );
        assert_eq!(
            device_key.0.as_slice(),
            hex("e69d2f8be15cf231742635489f38bc9f73954cb7b1ae741c107534e185762a63").as_slice()
        );
        assert_eq!(
            sealed.0.as_slice(),
            hex("01606162636465666768696a6b6c6d6e6f7071727374757677\
                 0b5409495391d659af19378080889deba93e87ca351f5fda34af31033daaae76\
                 14b80cf5edc478c975a15540419f6702063b298dc34f2f0e47201300859c83ce\
                 954bbd0eaf18045429b2f0282cdc0266206fe0f25239cb8cd92251")
            .as_slice()
        );
        assert_eq!(
            batch_digest.as_bytes().as_slice(),
            hex("03260e40bcec0016e425f1c70f4e9ef544c96ac6d5d46767b98f8a5ab559d614").as_slice()
        );
        assert_eq!(
            vault_bytes.as_slice(),
            br#"{"version":1,"server":"https://sync.example.com/","account_id":"EBESExQVFhcYGRobHB0eHw","email":"alice@example.com","key_epoch":1,"device_id":"1044H269154RKJGA9A5CP2TBHF","session_token":"tok_fixed_vector_0123456789abcdef","account_key":"MDEyMzQ1Njc4OTo7PD0-P0BBQkNERUZHSElKS0xNTk8"}"#
        );
        let decoded_vault = VaultBlob::decode(&vault_bytes).unwrap();
        assert_eq!(decoded_vault.account_id, account_id);
        assert_eq!(decoded_vault.device_id, device_id);
        assert_eq!(decoded_vault.account_key.as_bytes(), &account_key_bytes);
    }

    #[test]
    fn kdf_bounds_rejected() {
        let salt = [0x11; 16];
        for over in [
            KdfParams {
                m_kib: MAX_KDF_M_KIB + 1,
                t: DEFAULT_KDF_T,
                p: DEFAULT_KDF_P,
                salt,
            },
            KdfParams {
                m_kib: DEFAULT_KDF_M_KIB,
                t: MAX_KDF_T + 1,
                p: DEFAULT_KDF_P,
                salt,
            },
            KdfParams {
                m_kib: DEFAULT_KDF_M_KIB,
                t: DEFAULT_KDF_T,
                p: MAX_KDF_P + 1,
                salt,
            },
        ] {
            let err = stretch("pw", &over).unwrap_err();
            assert!(
                err.to_string().contains("exceeds limit"),
                "unexpected error for over-limit params {over:?}: {err}"
            );
        }

        for weak in [
            KdfParams {
                m_kib: 0,
                t: DEFAULT_KDF_T,
                p: DEFAULT_KDF_P,
                salt,
            },
            KdfParams {
                m_kib: DEFAULT_KDF_M_KIB,
                t: 0,
                p: DEFAULT_KDF_P,
                salt,
            },
            KdfParams {
                m_kib: DEFAULT_KDF_M_KIB,
                t: DEFAULT_KDF_T,
                p: 0,
                salt,
            },
            KdfParams {
                m_kib: 8,
                t: 1,
                p: 1,
                salt,
            },
            KdfParams {
                m_kib: DEFAULT_KDF_M_KIB - 1,
                t: DEFAULT_KDF_T,
                p: DEFAULT_KDF_P,
                salt,
            },
            KdfParams {
                m_kib: DEFAULT_KDF_M_KIB,
                t: DEFAULT_KDF_T - 1,
                p: DEFAULT_KDF_P,
                salt,
            },
        ] {
            let err = stretch("pw", &weak).unwrap_err();
            assert!(
                err.to_string()
                    .contains("Server asked for weaker protection than Canopy allows"),
                "unexpected error for weak params {weak:?}: {err}"
            );
        }
    }

    #[test]
    fn derived_keys_are_domain_separated() {
        let stretched =
            stretch_for_test("correct horse battery staple", &fast_kdf([0x42; 16])).unwrap();
        let (auth, wrap) = stretched.split();
        assert_ne!(auth.0.as_slice(), wrap.0.as_slice());
        assert_ne!(auth.0.as_slice(), stretched.0.as_slice());
        assert_ne!(wrap.0.as_slice(), stretched.0.as_slice());

        let account_key = AccountKey::generate().unwrap();
        let account = AccountId([0x11; 16]);
        let stream = account_key.stream_key();
        let dig = account_key.digest_key();
        let dev = account_key.device_key();
        let logins = account_key.logins_key(account, 1);
        assert_ne!(stream.0.as_slice(), dig.0.as_slice());
        assert_ne!(stream.0.as_slice(), dev.0.as_slice());
        assert_ne!(dig.0.as_slice(), dev.0.as_slice());
        assert_ne!(stream.0.as_slice(), account_key.0.as_slice());
        assert_ne!(logins.key_bytes(), stream.0.as_slice());
        assert_ne!(logins.key_bytes(), dig.0.as_slice());
        assert_ne!(logins.key_bytes(), dev.0.as_slice());
        assert_ne!(logins.key_bytes(), account_key.0.as_slice());

        let kat_account_key = AccountKey::from_bytes(&[0x42; 32]);
        let kat_logins = kat_account_key.logins_key(AccountId([0x24; 16]), 3);
        let expected_logins = hkdf_expand_32(&[0x42; 32], b"canopy-sync/v1/logins");
        assert_eq!(kat_logins.key_bytes(), expected_logins.as_slice());
        assert_eq!(kat_logins.epoch(), 3);
        assert_eq!(kat_logins.account(), [0x24; 16]);

        let recovery = RecoverySecret::generate().unwrap();
        let (rec_auth, rec_wrap) = recovery.split();
        assert_ne!(rec_auth.0.as_slice(), rec_wrap.0.as_slice());
    }

    #[test]
    fn wrap_unwrap_wrong_password_and_tamper() {
        let params = fast_kdf([0x5a; 16]);
        let (_, wrap_key) = stretch_for_test("good-password", &params).unwrap().split();
        let (_, wrong_wrap) = stretch_for_test("wrong-password", &params).unwrap().split();
        let account = AccountId::generate().unwrap();
        let other_account = AccountId::generate().unwrap();
        let account_key = AccountKey::generate().unwrap();

        let wrapped = account_key.wrap(&wrap_key, account, 1).unwrap();
        let unwrapped = AccountKey::unwrap(&wrapped, &wrap_key, account, 1).unwrap();
        assert_eq!(unwrapped.as_bytes(), account_key.as_bytes());

        let err = AccountKey::unwrap(&wrapped, &wrong_wrap, account, 1).unwrap_err();
        assert!(err.to_string().contains("Wrong password"));

        assert!(AccountKey::unwrap(&wrapped, &wrap_key, other_account, 1).is_err());
        assert!(AccountKey::unwrap(&wrapped, &wrap_key, account, 2).is_err());
        assert!(AccountKey::unwrap(&wrapped, &wrap_key, account, 0).is_err());

        let rec_key = RecoveryWrapKey(Zeroizing::new(*wrap_key.0));
        assert!(
            AccountKey::unwrap_recovery(
                &RecoveryWrappedKey(wrapped.0.clone()),
                &rec_key,
                account,
                1,
            )
            .is_err(),
            "password wrapping must not open as a recovery wrapping"
        );

        for idx in 0..wrapped.0.len() {
            let mut mutated = wrapped.0.clone();
            mutated[idx] ^= 0x01;
            assert!(
                AccountKey::unwrap(&WrappedKey(mutated), &wrap_key, account, 1).is_err(),
                "byte flip at index {idx} must be rejected"
            );
        }

        for len in [0, 1, 24, 40] {
            let truncated = WrappedKey(wrapped.0[..len].to_vec());
            assert!(AccountKey::unwrap(&truncated, &wrap_key, account, 1).is_err());
        }
    }

    #[test]
    fn seal_open_roundtrip_aad_and_byte_tamper() {
        let account_key = AccountKey::generate().unwrap();
        let stream_key = account_key.stream_key();
        let other_stream_key = AccountKey::generate().unwrap().stream_key();
        let account = AccountId::generate().unwrap();
        let device = DeviceId(Ulid::new());
        let pos = sample_position(account, device);
        let plaintext =
            br#"{"format":1,"min_reader":1,"rows":[["p:1","url",[1,0],"https://example.com"]]}"#;

        let envelope = seal(&stream_key, &pos, plaintext).unwrap();
        let opened = open(&stream_key, &pos, &envelope).unwrap();
        assert_eq!(opened.as_slice(), plaintext);

        let empty_env = seal(&stream_key, &pos, b"").unwrap();
        assert_eq!(open(&stream_key, &pos, &empty_env).unwrap().as_slice(), b"");

        assert!(open(&other_stream_key, &pos, &envelope).is_err());

        let bad_account = Position {
            account: AccountId::generate().unwrap(),
            ..pos
        };
        assert!(open(&stream_key, &bad_account, &envelope).is_err());

        let bad_epoch = Position { epoch: 2, ..pos };
        assert!(open(&stream_key, &bad_epoch, &envelope).is_err());

        let bad_device = Position {
            device: DeviceId(Ulid::new()),
            ..pos
        };
        assert!(open(&stream_key, &bad_device, &envelope).is_err());

        let bad_kind = Position {
            kind: ItemKind::Snapshot,
            ..pos
        };
        assert!(open(&stream_key, &bad_kind, &envelope).is_err());

        let bad_seq = Position {
            seq: pos.seq + 1,
            ..pos
        };
        assert!(open(&stream_key, &bad_seq, &envelope).is_err());

        let mut bad_ver = envelope.0.clone();
        bad_ver[0] = 2;
        let err = open(&stream_key, &pos, &Envelope(bad_ver)).unwrap_err();
        assert!(err.to_string().contains("Unsupported envelope version"));

        for idx in 0..envelope.0.len() {
            let mut mutated = envelope.0.clone();
            mutated[idx] ^= 0x80;
            assert!(
                open(&stream_key, &pos, &Envelope(mutated)).is_err(),
                "byte flip at index {idx} must be rejected"
            );
        }
    }

    #[test]
    fn open_rejects_inflated_payload_over_cap() {
        let account_key = AccountKey::generate().unwrap();
        let stream_key = account_key.stream_key();
        let pos = sample_position(AccountId::generate().unwrap(), DeviceId(Ulid::new()));

        let oversized = vec![0u8; MAX_INFLATED_BYTES + 1];
        let compressed = miniz_oxide::deflate::compress_to_vec(&oversized, 1);
        let aad = stream_aad(ENVELOPE_VERSION, &pos);
        let envelope = Envelope(seal_aead(&stream_key.0, &aad, &compressed).unwrap());

        let err = open(&stream_key, &pos, &envelope).unwrap_err();
        assert!(err.to_string().contains("inflate"));
    }

    #[test]
    fn device_meta_roundtrip_and_tamper() {
        let account_key = AccountKey::generate().unwrap();
        let device_key = account_key.device_key();
        let account = AccountId::generate().unwrap();
        let other_account = AccountId::generate().unwrap();
        let device = DeviceId(Ulid::new());
        let other_device = DeviceId(Ulid::new());
        let payload = br#"{"name":"Robofix","kind":"desktop"}"#;

        let sealed = seal_device_meta(&device_key, account, device, payload).unwrap();
        assert_eq!(
            open_device_meta(&device_key, account, device, &sealed)
                .unwrap()
                .as_slice(),
            payload
        );

        assert!(open_device_meta(&device_key, other_account, device, &sealed).is_err());
        assert!(open_device_meta(&device_key, account, other_device, &sealed).is_err());

        for idx in 0..sealed.0.len() {
            let mut mutated = sealed.0.clone();
            mutated[idx] ^= 0x04;
            assert!(
                open_device_meta(&device_key, account, device, &SealedDeviceMeta(mutated)).is_err(),
                "device meta byte flip at {idx} must be rejected"
            );
        }
    }

    #[test]
    fn digest_is_stable_across_reseals_and_keyed_per_account() {
        let key_a = AccountKey::generate().unwrap();
        let key_b = AccountKey::generate().unwrap();
        let pos = sample_position(AccountId::generate().unwrap(), DeviceId(Ulid::new()));
        let plaintext = b"batch plaintext bytes";

        let env1 = seal(&key_a.stream_key(), &pos, plaintext).unwrap();
        let env2 = seal(&key_a.stream_key(), &pos, plaintext).unwrap();
        assert_ne!(env1.0, env2.0);

        let dig_key_a = key_a.digest_key();
        let d1 = digest(&dig_key_a, plaintext);
        let d2 = digest(&dig_key_a, plaintext);
        assert_eq!(d1, d2);
        assert!(verify_digest(&dig_key_a, plaintext, &d1));

        let mut flipped = d1;
        flipped.0[0] ^= 0x01;
        assert!(!verify_digest(&dig_key_a, plaintext, &flipped));

        let d_other_plain = digest(&dig_key_a, b"different plaintext");
        assert_ne!(d1, d_other_plain);

        let d_other_account = digest(&key_b.digest_key(), plaintext);
        assert_ne!(d1, d_other_account);

        let parsed = Digest::from_base64url(&d1.to_base64url()).unwrap();
        assert_eq!(parsed, d1);
        assert!(Digest::from_base64url("not-valid-b64!").is_err());
        assert!(Digest::from_base64url("AAAA").is_err());
    }

    #[test]
    fn recovery_secret_display_parse_and_wrap() {
        let secret = RecoverySecret::generate().unwrap();
        let shown = secret.display();
        let text = shown.expose();
        assert_eq!(text.len(), 39);
        assert_eq!(text.split('-').count(), 8);
        assert!(text.split('-').all(|g| g.len() == 4));
        assert!(
            !text.chars().any(|c| matches!(c, 'I' | 'L' | 'O' | 'U')),
            "Crockford Base32 output must not contain I, L, O, or U: {text}"
        );

        let parsed_exact = RecoverySecret::parse(text).unwrap();
        let mangled = format!("  {} \n ", text.to_lowercase().replace('-', " "));
        let parsed_mangled = RecoverySecret::parse(&mangled).unwrap();
        let no_sep = text.replace('-', "");
        let parsed_no_sep = RecoverySecret::parse(&no_sep).unwrap();
        assert_eq!(parsed_exact.0.as_slice(), secret.0.as_slice());
        assert_eq!(parsed_mangled.0.as_slice(), secret.0.as_slice());
        assert_eq!(parsed_no_sep.0.as_slice(), secret.0.as_slice());

        // Look-alike confusion: 0/O and 1/I/L map to 0 and 1 on input.
        let zero_one_secret = RecoverySecret(Zeroizing::new([
            0x00, 0x08, 0x42, 0x10, 0x84, 0x21, 0x08, 0x42, 0x10, 0x84, 0x21, 0x08, 0x42, 0x10,
            0x84, 0x21, 0x08, 0x42, 0x10, 0x84,
        ]));
        let canonical = zero_one_secret.display();
        let confused = canonical.expose().replace('0', "o").replace('1', "l");
        let confused_i = canonical.expose().replace('0', "O").replace('1', "i");
        assert_eq!(
            RecoverySecret::parse(&confused).unwrap().0.as_slice(),
            zero_one_secret.0.as_slice()
        );
        assert_eq!(
            RecoverySecret::parse(&confused_i).unwrap().0.as_slice(),
            zero_one_secret.0.as_slice()
        );

        assert!(RecoverySecret::parse("").is_err());
        assert!(RecoverySecret::parse(&no_sep[..31]).is_err());
        assert!(RecoverySecret::parse(&format!("{no_sep}A")).is_err());
        assert!(RecoverySecret::parse(&format!("U{}", &no_sep[1..])).is_err());
        assert!(RecoverySecret::parse(&format!("é{}", &no_sep[1..])).is_err());

        let account = AccountId::generate().unwrap();
        let account_key = AccountKey::generate().unwrap();
        let (rec_auth_1, rec_wrap_1) = secret.split();
        let (rec_auth_2, rec_wrap_2) = parsed_mangled.split();
        assert_eq!(rec_auth_1.as_bytes(), rec_auth_2.as_bytes());

        let wrapped = account_key.wrap_recovery(&rec_wrap_1, account, 1).unwrap();
        let unwrapped = AccountKey::unwrap_recovery(&wrapped, &rec_wrap_2, account, 1).unwrap();
        assert_eq!(unwrapped.as_bytes(), account_key.as_bytes());

        let other_recovery = RecoverySecret::generate().unwrap();
        let (_, wrong_rec_wrap) = other_recovery.split();
        let err = AccountKey::unwrap_recovery(&wrapped, &wrong_rec_wrap, account, 1).unwrap_err();
        assert!(err.to_string().contains("Wrong recovery key"));

        assert!(AccountKey::unwrap_recovery(
            &wrapped,
            &rec_wrap_2,
            AccountId::generate().unwrap(),
            1,
        )
        .is_err());
        assert!(AccountKey::unwrap_recovery(&wrapped, &rec_wrap_2, account, 2).is_err());
        for idx in 0..wrapped.0.len() {
            let mut mutated = wrapped.0.clone();
            mutated[idx] ^= 0x01;
            assert!(
                AccountKey::unwrap_recovery(&RecoveryWrappedKey(mutated), &rec_wrap_2, account, 1,)
                    .is_err(),
                "recovery wrapped byte flip at index {idx} must be rejected"
            );
        }
    }

    #[test]
    fn kdf_random_salt_and_stretch_sensitivity() {
        let p1 = KdfParams::generate().unwrap();
        let p2 = KdfParams::generate().unwrap();
        assert_eq!(p1.m_kib, DEFAULT_KDF_M_KIB);
        assert_eq!(p1.t, DEFAULT_KDF_T);
        assert_eq!(p1.p, DEFAULT_KDF_P);
        assert_ne!(p1.salt, p2.salt);

        let f1 = KdfParams::with_random_salt(256, 2, 1).unwrap();
        let f2 = KdfParams::with_random_salt(256, 2, 1).unwrap();
        assert_ne!(f1.salt, f2.salt);

        let s1 = stretch_for_test("same-pass", &f1).unwrap();
        let s1_repeat = stretch_for_test("same-pass", &f1).unwrap();
        let s1_diff_pass = stretch_for_test("other-pass", &f1).unwrap();
        let s2_diff_salt = stretch_for_test("same-pass", &f2).unwrap();
        assert_eq!(s1.0.as_slice(), s1_repeat.0.as_slice());
        assert_ne!(s1.0.as_slice(), s1_diff_pass.0.as_slice());
        assert_ne!(s1.0.as_slice(), s2_diff_salt.0.as_slice());
    }

    #[test]
    fn stretch_normalizes_unicode_nfc_and_nfd() {
        let params = KdfParams::default_with_salt([0x33; 16]);
        let (auth_nfc, wrap_nfc) = stretch("caf\u{00e9}", &params).unwrap().split();
        let (auth_nfd, wrap_nfd) = stretch("cafe\u{0301}", &params).unwrap().split();
        assert_eq!(
            auth_nfc.as_bytes(),
            auth_nfd.as_bytes(),
            "NFC and NFD spellings of the same password must derive the same auth key"
        );
        assert_eq!(
            wrap_nfc.0.as_slice(),
            wrap_nfd.0.as_slice(),
            "NFC and NFD spellings of the same password must derive the same wrap key"
        );
    }

    #[test]
    fn account_id_roundtrip_and_validation() {
        let id = AccountId::generate().unwrap();
        let text = id.to_string();
        assert_eq!(text.len(), 22);
        let parsed: AccountId = text.parse().unwrap();
        assert_eq!(parsed, id);
        assert!("".parse::<AccountId>().is_err());
        assert!("not*base64".parse::<AccountId>().is_err());
        assert!("AAAA".parse::<AccountId>().is_err());
    }

    #[test]
    fn secrets_never_leak_through_debug() {
        let stretched = stretch_for_test("super-secret-password", &fast_kdf([0xab; 16])).unwrap();
        let (auth, wrap) = stretched.split();
        let account_key = AccountKey::generate().unwrap();
        let stream = account_key.stream_key();
        let dig = account_key.digest_key();
        let dev = account_key.device_key();
        let recovery = RecoverySecret::generate().unwrap();
        let shown = recovery.display();
        let (rec_auth, rec_wrap) = recovery.split();

        let checks: &[(String, &[u8])] = &[
            (format!("{stretched:?}"), &*stretched.0),
            (format!("{auth:?}"), &*auth.0),
            (format!("{wrap:?}"), &*wrap.0),
            (format!("{account_key:?}"), &*account_key.0),
            (format!("{stream:?}"), &*stream.0),
            (format!("{dig:?}"), &*dig.0),
            (format!("{dev:?}"), &*dev.0),
            (format!("{recovery:?}"), &*recovery.0),
            (format!("{rec_auth:?}"), &*rec_auth.0),
            (format!("{rec_wrap:?}"), &*rec_wrap.0),
        ];

        for (debug_str, raw) in checks {
            assert!(
                debug_str.ends_with("(..)"),
                "unexpected Debug output: {debug_str}"
            );
            assert!(!debug_str.contains(&HEXLOWER.encode(raw)));
            assert!(!debug_str.contains(&BASE64URL_NOPAD.encode(raw)));
            assert!(!debug_str.contains(&format!("{}", raw[0])));
        }

        let shown_debug = format!("{shown:?}");
        assert_eq!(shown_debug, "Secret(..)");
        assert!(!shown_debug.contains(&shown.expose()[..4]));
    }

    #[test]
    fn account_flow_crypto_roundtrips() {
        let dev1 = DeviceId(Ulid::new());
        let dev2 = DeviceId(Ulid::new());
        let dev3 = DeviceId(Ulid::new());
        let dev4 = DeviceId(Ulid::new());
        let meta = br#"{"name":"Robofix","kind":"desktop"}"#;

        let account_id = AccountId::generate().unwrap();
        let account_key = AccountKey::generate().unwrap();
        let kdf1 = fast_kdf([0x10; 16]);
        let (auth1, wrap1) = stretch_for_test("pass-1", &kdf1).unwrap().split();
        let wrapped1 = account_key.wrap(&wrap1, account_id, 1).unwrap();
        let sealed_meta1 =
            seal_device_meta(&account_key.device_key(), account_id, dev1, meta).unwrap();
        assert_eq!(
            open_device_meta(&account_key.device_key(), account_id, dev1, &sealed_meta1)
                .unwrap()
                .as_slice(),
            meta,
            "sign up seals device meta after minting account_id and account_key"
        );

        let recovery = RecoverySecret::generate().unwrap();
        let (rec_auth, rec_wrap) = recovery.split();
        let rec_wrapped = account_key.wrap_recovery(&rec_wrap, account_id, 1).unwrap();

        let (auth1_check, wrap1_dev2) = stretch_for_test("pass-1", &kdf1).unwrap().split();
        assert_eq!(auth1_check.as_bytes(), auth1.as_bytes());
        let unwrapped_dev2 = AccountKey::unwrap(&wrapped1, &wrap1_dev2, account_id, 1).unwrap();
        assert_eq!(unwrapped_dev2.as_bytes(), account_key.as_bytes());
        let sealed_meta2 =
            seal_device_meta(&unwrapped_dev2.device_key(), account_id, dev2, meta).unwrap();
        assert_eq!(
            open_device_meta(&account_key.device_key(), account_id, dev2, &sealed_meta2)
                .unwrap()
                .as_slice(),
            meta,
            "sign in unwraps account_key before sealing device meta"
        );

        let kdf2 = fast_kdf([0x20; 16]);
        let (_auth2, wrap2) = stretch_for_test("pass-2", &kdf2).unwrap().split();
        let wrapped2 = account_key.wrap(&wrap2, account_id, 1).unwrap();
        assert_eq!(
            AccountKey::unwrap(&wrapped2, &wrap2, account_id, 1)
                .unwrap()
                .as_bytes(),
            account_key.as_bytes(),
            "password change keeps account_key and epoch"
        );
        assert!(AccountKey::unwrap(&wrapped2, &wrap1, account_id, 1).is_err());

        let rec_parsed = RecoverySecret::parse(recovery.display().expose()).unwrap();
        let (rec_auth_check, rec_wrap_check) = rec_parsed.split();
        assert_eq!(rec_auth_check.as_bytes(), rec_auth.as_bytes());
        let recovered_key =
            AccountKey::unwrap_recovery(&rec_wrapped, &rec_wrap_check, account_id, 1).unwrap();
        assert_eq!(recovered_key.as_bytes(), account_key.as_bytes());
        let kdf3 = fast_kdf([0x30; 16]);
        let (_auth3, wrap3) = stretch_for_test("pass-3", &kdf3).unwrap().split();
        let wrapped3 = recovered_key.wrap(&wrap3, account_id, 1).unwrap();
        assert_eq!(
            AccountKey::unwrap(&wrapped3, &wrap3, account_id, 1)
                .unwrap()
                .as_bytes(),
            account_key.as_bytes(),
            "recovery reset preserves account_key under new password"
        );
        let sealed_meta3 =
            seal_device_meta(&recovered_key.device_key(), account_id, dev3, meta).unwrap();
        assert_eq!(
            open_device_meta(&account_key.device_key(), account_id, dev3, &sealed_meta3)
                .unwrap()
                .as_slice(),
            meta
        );

        let new_epoch = 2;
        let fresh_account_key = AccountKey::generate().unwrap();
        assert_ne!(fresh_account_key.as_bytes(), account_key.as_bytes());
        let kdf4 = fast_kdf([0x40; 16]);
        let (_auth4, wrap4) = stretch_for_test("pass-4", &kdf4).unwrap().split();
        let wrapped4 = fresh_account_key
            .wrap(&wrap4, account_id, new_epoch)
            .unwrap();
        assert_eq!(
            AccountKey::unwrap(&wrapped4, &wrap4, account_id, new_epoch)
                .unwrap()
                .as_bytes(),
            fresh_account_key.as_bytes()
        );
        assert!(AccountKey::unwrap(&wrapped4, &wrap4, account_id, 1).is_err());
        let sealed_meta4 =
            seal_device_meta(&fresh_account_key.device_key(), account_id, dev4, meta).unwrap();
        assert_eq!(
            open_device_meta(
                &fresh_account_key.device_key(),
                account_id,
                dev4,
                &sealed_meta4
            )
            .unwrap()
            .as_slice(),
            meta
        );
        assert!(
            open_device_meta(&account_key.device_key(), account_id, dev4, &sealed_meta4).is_err()
        );
    }

    #[test]
    #[ignore]
    fn argon2id_default_params_timing() {
        use std::hint::black_box;
        use std::time::Instant;

        let params = KdfParams::default_with_salt([0x77; 16]);
        let mut samples_ms = Vec::with_capacity(7);
        let mut first_out = None;
        for _ in 0..7 {
            let start = Instant::now();
            let stretched = stretch(black_box("benchmark-passphrase"), black_box(&params)).unwrap();
            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
            let bytes: [u8; 32] = *black_box(&*stretched.0);
            if let Some(prev) = first_out {
                assert_eq!(bytes, prev);
            } else {
                first_out = Some(bytes);
            }
            samples_ms.push(elapsed_ms);
        }
        samples_ms.sort_by(|a, b| a.total_cmp(b));
        let median = samples_ms[samples_ms.len() / 2];
        let min = samples_ms[0];
        let max = *samples_ms.last().unwrap();
        println!(
            "argon2id(m={} KiB, t={}, p={}): median={median:.2} ms, range={min:.2}..{max:.2} ms, runs={}",
            params.m_kib,
            params.t,
            params.p,
            samples_ms.len()
        );
    }
}
