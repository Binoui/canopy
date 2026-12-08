#![allow(dead_code)]

use std::fmt;

use anyhow::Result;
use url::Url;
use zeroize::Zeroizing;

use crate::browser::DeviceId;

use super::keys::{AccountId, AccountKey};

pub(crate) const VAULT_VERSION: u32 = 1;

pub(crate) struct SessionToken(Zeroizing<String>);

impl SessionToken {
    pub(crate) fn new(_value: String) -> Result<Self> {
        todo!()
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

impl VaultBlob {
    pub(crate) fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        todo!()
    }

    pub(crate) fn decode(_bytes: &[u8]) -> Result<Self> {
        todo!()
    }
}
