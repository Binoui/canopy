use super::{
    client::{Client, ClientError},
    keys::{AccountKey, WrapKey, WrappedKey},
    vault::{SessionToken, VaultBlob},
    SyncCode, SyncServer,
};
use crate::{browser::DeviceId, secret::Secret};
use anyhow::{ensure, Context, Result};
use canopy_sync_wire::{RedeemPairing, StartPairing};
use data_encoding::BASE64URL_NOPAD;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

const PREFIX: &str = "CANOPY-PAIR-1";
const INVALID: &str = "Scan a valid Canopy pairing QR code.";
const EXPIRED: &str = "This QR code is invalid, expired or already used. Generate a new one.";

/// A short-lived invitation for a new installation. Only the ticket goes back to the server.
pub struct EmailPairing {
    server: SyncServer,
    email: String,
    ticket: Secret,
    key: WrapKey,
}

impl EmailPairing {
    pub fn server(&self) -> &SyncServer {
        &self.server
    }

    pub fn email(&self) -> &str {
        &self.email
    }

    pub fn parse(text: &str) -> Result<Self> {
        ensure!(text.len() <= 4096 && text.is_ascii(), INVALID);
        let mut fields = text.split('\n');
        let (Some(PREFIX), Some(url), Some(identity), Some(body), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            anyhow::bail!(INVALID);
        };
        let server = SyncServer::parse(url).map_err(|_| anyhow::anyhow!(INVALID))?;
        ensure!(server.url().as_str() == url, INVALID);
        let email = String::from_utf8(
            BASE64URL_NOPAD
                .decode(identity.as_bytes())
                .context(INVALID)?,
        )
        .context(INVALID)?;
        ensure!(
            email.len() <= 254
                && email.contains('@')
                && !email.chars().any(|c| c.is_control() || c.is_whitespace())
                && !SyncCode::is_login(&email),
            INVALID
        );
        let bytes = Zeroizing::new(BASE64URL_NOPAD.decode(body.as_bytes()).context(INVALID)?);
        ensure!(
            bytes.len() == 68 && bytes[64..] == checksum(url, identity, &bytes[..64]),
            INVALID
        );
        Ok(Self {
            server,
            email,
            ticket: Secret::new(BASE64URL_NOPAD.encode(&bytes[..32])),
            key: WrapKey::from_pairing_bytes(bytes[32..64].try_into().unwrap()),
        })
    }

    pub(super) fn issue(client: &Client, vault: &VaultBlob) -> Result<Secret> {
        ensure!(
            !SyncCode::is_login(&vault.email),
            "Use your saved sync code to pair."
        );
        let server = SyncServer::parse(client.server().as_str())?;
        let url = server.url().as_str();
        let identity = BASE64URL_NOPAD.encode(vault.email.trim().as_bytes());
        let mut bytes = Zeroizing::new([0u8; 68]);
        getrandom::fill(&mut bytes[32..64])
            .map_err(|_| anyhow::anyhow!("Could not generate a pairing key."))?;
        let key = WrapKey::from_pairing_bytes(bytes[32..64].try_into().unwrap());
        let wrapped = vault
            .account_key
            .wrap(&key, vault.account_id, vault.key_epoch)?;
        let request = StartPairing {
            wrapped_key: BASE64URL_NOPAD.encode(&wrapped.0),
        };
        let ticket = client
            .start_pairing(vault.session_token.expose(), &request)
            .map_err(pairing_error)?;
        let token = Zeroizing::new(ticket.token);
        ensure!(token.len() == 43, INVALID);
        BASE64URL_NOPAD
            .decode_mut(token.as_bytes(), &mut bytes[..32])
            .map_err(|_| anyhow::anyhow!(INVALID))?;
        let sum = checksum(url, &identity, &bytes[..64]);
        bytes[64..].copy_from_slice(&sum);
        let mut text = format!("{PREFIX}\n{url}\n{identity}\n");
        text.reserve(BASE64URL_NOPAD.encode_len(bytes.len()));
        BASE64URL_NOPAD.encode_append(&*bytes, &mut text);
        Ok(Secret::new(text))
    }

    pub(super) fn redeem(self, device: DeviceId) -> Result<(Client, VaultBlob)> {
        let client = Client::new(self.server.url().clone())?;
        let mut request = RedeemPairing {
            token: self.ticket.expose().to_owned(),
            email: self.email.clone(),
            device_id: device.to_string(),
        };
        let response = client.redeem_pairing(&request);
        request.token.zeroize();
        let session = response.map_err(pairing_error)?;
        let token = SessionToken::new(session.token)?;
        let open = || {
            let id = session.account_id.parse()?;
            let wrapped = WrappedKey(BASE64URL_NOPAD.decode(session.wrapped_key.as_bytes())?);
            let key = AccountKey::unwrap(&wrapped, &self.key, id, session.key_epoch)?;
            Ok::<_, anyhow::Error>((id, key))
        };
        let Ok((account_id, account_key)) = open() else {
            let _ = client.sign_out(token.expose());
            anyhow::bail!("Could not verify the pairing key. Generate a new QR code.");
        };
        let blob = VaultBlob {
            version: super::vault::VAULT_VERSION,
            server: client.server().clone(),
            account_id,
            email: self.email,
            key_epoch: session.key_epoch,
            device_id: device,
            session_token: token,
            account_key,
        };
        Ok((client, blob))
    }
}

fn checksum(url: &str, identity: &str, bytes: &[u8]) -> [u8; 4] {
    Sha256::new()
        .chain_update(PREFIX)
        .chain_update(url)
        .chain_update([0])
        .chain_update(identity)
        .chain_update(bytes)
        .finalize()[..4]
        .try_into()
        .unwrap()
}

fn pairing_error(error: ClientError) -> anyhow::Error {
    anyhow::anyhow!(match error {
        ClientError::Rejected {
            status: 404 | 405, ..
        } =>
            "Update your sync server to pair an email account, or sign in with email and password.",
        ClientError::BadCredentials(_) => EXPIRED,
        ClientError::Unauthorized(_) => "Reconnect this device before pairing.",
        ClientError::Rejected { status: 429, .. } =>
            "Too many attempts. Wait a minute before pairing again.",
        ClientError::InsufficientStorage(_) | ClientError::Conflict(_) =>
            "Check the account quota and device limit before pairing again.",
        _ => "Could not complete pairing. Check your connection and generate a new QR code.",
    })
}
