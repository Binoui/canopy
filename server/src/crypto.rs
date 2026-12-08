use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Algorithm, Argon2, Params, Version,
};
use canopy_sync_wire::{
    KdfInfo, DEFAULT_KDF_M_KIB, DEFAULT_KDF_P, DEFAULT_KDF_T, KDF_ALG_ARGON2ID,
};
use data_encoding::BASE64URL_NOPAD;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::config::ServerHashParams;

type HmacSha256 = Hmac<Sha256>;

const FAKE_SALT_DOMAIN: &[u8] = b"canopy-sync/v1/fake-salt\0";

#[derive(Clone)]
pub struct ServerSecret(Zeroizing<[u8; 32]>);

impl ServerSecret {
    pub fn generate() -> Result<Self> {
        let mut bytes = Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut *bytes).map_err(|err| anyhow!("OS randomness failed: {err}"))?;
        Ok(Self(bytes))
    }

    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read(path)
            .with_context(|| format!("Failed to read server secret at {}", path.display()))?;
        let trimmed = raw.trim_ascii();
        let decoded = Zeroizing::new(if trimmed.len() == 32 && raw.len() == 32 {
            raw
        } else {
            BASE64URL_NOPAD
                .decode(trimmed)
                .with_context(|| format!("Invalid server secret encoding at {}", path.display()))?
        });
        if decoded.len() != 32 {
            bail!(
                "Server secret at {} must be 32 bytes, found {}",
                path.display(),
                decoded.len()
            );
        }
        let mut bytes = Zeroizing::new([0u8; 32]);
        bytes.copy_from_slice(&decoded);
        Ok(Self(bytes))
    }

    pub fn save_new(&self, path: &Path) -> Result<()> {
        let encoded = Zeroizing::new(BASE64URL_NOPAD.encode(&*self.0));
        write_secret_file(path, encoded.as_bytes())
    }

    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.exists() {
            Self::load(path)
        } else {
            let secret = Self::generate()?;
            secret.save_new(path)?;
            Ok(secret)
        }
    }

    pub fn fake_kdf(&self, normalized_email: &str) -> KdfInfo {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&*self.0)
            .expect("HMAC-SHA256 accepts a 32-byte key");
        mac.update(FAKE_SALT_DOMAIN);
        mac.update(normalized_email.as_bytes());
        let tag = mac.finalize().into_bytes();
        KdfInfo {
            alg: KDF_ALG_ARGON2ID.to_owned(),
            m_kib: DEFAULT_KDF_M_KIB,
            t: DEFAULT_KDF_T,
            p: DEFAULT_KDF_P,
            salt: BASE64URL_NOPAD.encode(&tag[..16]),
        }
    }
}

fn write_secret_file(path: &Path, content: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;

        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("Failed to create secret file at {}", path.display()))?;
        file.write_all(content)
            .with_context(|| format!("Failed to write secret file at {}", path.display()))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, content)
            .with_context(|| format!("Failed to write secret file at {}", path.display()))?;
    }
    Ok(())
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

pub fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    bool::from(a.ct_eq(b))
}

pub fn generate_token() -> Result<(String, [u8; 32])> {
    let mut raw = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *raw).map_err(|err| anyhow!("OS randomness failed: {err}"))?;
    let token = BASE64URL_NOPAD.encode(&*raw);
    let hash = sha256(token.as_bytes());
    Ok((token, hash))
}

pub fn generate_code() -> Result<(String, [u8; 32])> {
    let mut raw = Zeroizing::new([0u8; 20]);
    getrandom::fill(&mut *raw).map_err(|err| anyhow!("OS randomness failed: {err}"))?;
    let code = BASE64URL_NOPAD.encode(&*raw);
    let hash = sha256(code.as_bytes());
    Ok((code, hash))
}

pub fn hash_auth_secret(secret: &[u8; 32], params: ServerHashParams) -> Result<String> {
    let mut salt_bytes = [0u8; 16];
    getrandom::fill(&mut salt_bytes).map_err(|err| anyhow!("OS randomness failed: {err}"))?;
    let salt = SaltString::encode_b64(&salt_bytes)
        .map_err(|err| anyhow!("Failed to encode Argon2 salt: {err}"))?;
    let argon_params = Params::new(params.m_kib, params.t, params.p, Some(32))
        .map_err(|err| anyhow!("Invalid Argon2id parameters: {err}"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let hash = argon2
        .hash_password(secret, &salt)
        .map_err(|err| anyhow!("Argon2id hashing failed: {err}"))?;
    Ok(hash.to_string())
}

pub fn verify_auth_secret(secret: &[u8; 32], phc_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc_hash) else {
        return false;
    };
    Argon2::default().verify_password(secret, &parsed).is_ok()
}

pub fn make_dummy_hash(params: ServerHashParams) -> Result<String> {
    hash_auth_secret(&[0xA5; 32], params)
}
