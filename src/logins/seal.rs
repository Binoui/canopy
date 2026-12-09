use aes_gcm::{
    aead::{rand_core::RngCore, Aead, AeadCore, OsRng, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{rank::ItemUid, LoginsError};
use crate::{address::WebOrigin, secret::Secret};

const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

pub(crate) fn key_id(key: &[u8; 32]) -> [u8; 16] {
    let mut hash = Sha256::new();
    hash.update(b"canopy-logins");
    hash.update(key);
    let digest = hash.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

pub(crate) fn random_key() -> Zeroizing<Vec<u8>> {
    let mut key = Zeroizing::new(vec![0u8; 32]);
    OsRng.fill_bytes(&mut key);
    key
}

pub(crate) fn random_uid() -> ItemUid {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    ItemUid(bytes)
}

pub(crate) fn seal_local(
    key: &[u8; 32],
    origin: &WebOrigin,
    username: &str,
    password: &Secret,
) -> Result<Vec<u8>, LoginsError> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| LoginsError::Corrupt)?;
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let aad = associated_data(origin, username);
    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: password.expose().as_bytes(),
                aad: &aad,
            },
        )
        .map_err(|_| LoginsError::Corrupt)?;
    let mut sealed = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    sealed.extend_from_slice(&nonce);
    sealed.extend_from_slice(&ciphertext);
    Ok(sealed)
}

pub(crate) fn open_local(
    key: &[u8; 32],
    origin: &WebOrigin,
    username: &str,
    sealed: &[u8],
) -> Result<Secret, LoginsError> {
    if sealed.len() < NONCE_LEN + TAG_LEN {
        return Err(LoginsError::Corrupt);
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| LoginsError::Corrupt)?;
    let aad = associated_data(origin, username);
    let bytes = cipher
        .decrypt(
            Nonce::from_slice(&sealed[..NONCE_LEN]),
            Payload {
                msg: &sealed[NONCE_LEN..],
                aad: &aad,
            },
        )
        .map_err(|_| LoginsError::Corrupt)?;
    Secret::from_utf8(Zeroizing::new(bytes)).ok_or(LoginsError::Corrupt)
}

fn associated_data(origin: &WebOrigin, username: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(origin.as_str().len() + 1 + username.len());
    aad.extend_from_slice(origin.as_str().as_bytes());
    aad.push(0);
    aad.extend_from_slice(username.as_bytes());
    aad
}
