pub mod autofill;
mod csv;
#[cfg(feature = "sync")]
pub(crate) mod exchange;
pub mod provider;
mod rank;
mod seal;
mod store;
#[cfg(test)]
mod tests;
#[cfg(all(unix, feature = "desktop-profile"))]
pub mod transfer;

use std::sync::Arc;

use url::Url;

use crate::{address::WebOrigin, secret::Secret};

pub use csv::{
    CsvConflictPolicy, CsvImportError, CsvImportOutcome, CsvImportPreview, MAX_CSV_IMPORT_BYTES,
};
pub use store::Logins;

/// Script that discovers sign-in fields, fills them, and reports submitted credentials.
pub const FIELDS_SCRIPT: &str = include_str!("../login_fields.js");

pub const VAULT_NAME: &str = "Canopy vault";

/// Called after a local write commits, from the thread that wrote.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug)]
pub struct Login {
    pub origin: WebOrigin,
    pub username: String,
    pub password: Secret,
    pub last_used: i64,
}

/// A provider's local handle for one saved account.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct LoginId(i64);

impl LoginId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    pub fn value(self) -> i64 {
        self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedLogin {
    pub id: LoginId,
    pub origin: WebOrigin,
    pub username: String,
}

/// One visible account without its secret, so listing never unlocks the keystore.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub id: LoginId,
    pub origin: WebOrigin,
    pub username: String,
    pub source: Source,
    pub last_used: i64,
    pub changed_ms: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Source {
    Saved,
    Imported { from: String },
}

impl Source {
    pub(crate) fn from_db(raw: &str) -> Self {
        if raw == store::SAVED {
            Self::Saved
        } else {
            Self::Imported {
                from: raw.to_owned(),
            }
        }
    }

    pub(crate) fn as_db(&self) -> &str {
        match self {
            Self::Saved => store::SAVED,
            Self::Imported { from } => from.as_str(),
        }
    }
}

/// Fields to update on an existing account; `None` keeps the current value.
#[derive(Default)]
pub struct Change {
    pub origin: Option<WebOrigin>,
    pub username: Option<String>,
    pub password: Option<Secret>,
}

/// In-memory undo payload returned by `Logins::delete` after wiping ciphertext on disk.
#[derive(Debug)]
pub struct DeletedLogin {
    pub(crate) uid: Option<rank::ItemUid>,
    pub(crate) source: Source,
    pub(crate) origin: WebOrigin,
    pub(crate) username: String,
    pub(crate) password: Secret,
    pub(crate) made_ms: i64,
    pub(crate) last_used: i64,
}

impl DeletedLogin {
    pub fn origin(&self) -> &WebOrigin {
        &self.origin
    }

    pub fn username(&self) -> &str {
        &self.username
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Summary {
    pub accounts: usize,
    pub never_save: usize,
    pub held: usize,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoginsError {
    KeyringUnavailable,
    KeyLost,
    Corrupt,
    Storage,
    Gone,
    Taken,
}

impl std::fmt::Display for LoginsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::KeyringUnavailable => "The system keyring is unavailable.",
            Self::KeyLost => "The vault key is missing or does not match.",
            Self::Corrupt => "The saved login could not be opened.",
            Self::Storage => "The login vault could not be accessed.",
            Self::Gone => "That saved login is no longer there.",
            Self::Taken => "A login for this site and user name is already saved.",
        })
    }
}

impl std::error::Error for LoginsError {}

impl From<rusqlite::Error> for LoginsError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}

pub(crate) type Result<T> = std::result::Result<T, LoginsError>;

/// A provider's answer: the value, or that the user has to unlock the provider first.
pub enum Reply<T> {
    Ready(T),
    Locked,
}

/// Called with a provider's answer, at once or later on the same thread.
pub type Done<T> = Box<dyn FnOnce(anyhow::Result<Reply<T>>)>;

/// Storage backend for saved logins, either the built-in vault or an external helper.
pub trait LoginProvider {
    fn name(&self) -> String;
    fn for_page(&self, page: &Url, done: Done<Vec<SavedLogin>>);
    fn password(&self, login: &SavedLogin) -> anyhow::Result<Secret>;
    fn save(&self, login: Login, done: Done<()>);
    fn unlock(&self, done: Box<dyn FnOnce(anyhow::Result<bool>)>) {
        done(Ok(true))
    }
}

impl LoginProvider for Logins {
    fn name(&self) -> String {
        VAULT_NAME.into()
    }

    fn for_page(&self, page: &Url, done: Done<Vec<SavedLogin>>) {
        done(
            Logins::for_page(self, page)
                .map(Reply::Ready)
                .map_err(Into::into),
        );
    }

    fn password(&self, login: &SavedLogin) -> anyhow::Result<Secret> {
        Ok(Logins::password(self, login)?)
    }

    fn save(&self, login: Login, done: Done<()>) {
        done(
            self.keep(login)
                .map(|_| Reply::Ready(()))
                .map_err(Into::into),
        );
    }
}

impl LoginProvider for Arc<Logins> {
    fn name(&self) -> String {
        LoginProvider::name(&**self)
    }

    fn for_page(&self, page: &Url, done: Done<Vec<SavedLogin>>) {
        LoginProvider::for_page(&**self, page, done);
    }

    fn password(&self, login: &SavedLogin) -> anyhow::Result<Secret> {
        LoginProvider::password(&**self, login)
    }

    fn save(&self, login: Login, done: Done<()>) {
        LoginProvider::save(&**self, login, done);
    }

    fn unlock(&self, done: Box<dyn FnOnce(anyhow::Result<bool>)>) {
        LoginProvider::unlock(&**self, done);
    }
}
