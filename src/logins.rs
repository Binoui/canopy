use aes_gcm::{
    aead::{rand_core::RngCore, Aead, AeadCore, OsRng, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, fs::OpenOptions, os::unix::fs::OpenOptionsExt, path::Path};
use url::Url;
use zeroize::Zeroizing;

use crate::{
    address::WebOrigin,
    secret::Secret,
    secrets::{load_or_create, KeyNeed, KeyringSecret, Purpose, SecretError, SecretStore},
};

#[derive(Debug)]
pub struct Login {
    pub origin: WebOrigin,
    pub username: String,
    pub password: Secret,
    pub last_used: i64,
}

/// A provider's own handle for one saved account.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoginId(i64);

impl LoginId {
    pub fn new(value: i64) -> Self {
        Self(value)
    }
}

#[derive(Clone, Debug)]
pub struct SavedLogin {
    pub id: LoginId,
    pub origin: WebOrigin,
    pub username: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoginsError {
    KeyringUnavailable,
    KeyLost,
    Corrupt,
    Storage,
}
impl std::fmt::Display for LoginsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::KeyringUnavailable => "The system keyring is unavailable.",
            Self::KeyLost => "The vault key is missing or does not match.",
            Self::Corrupt => "The saved login could not be opened.",
            Self::Storage => "The login vault could not be accessed.",
        })
    }
}
impl std::error::Error for LoginsError {}
impl From<rusqlite::Error> for LoginsError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}
type Result<T> = std::result::Result<T, LoginsError>;

/// A provider's answer: the value, or that the user has to unlock the provider first.
pub enum Reply<T> {
    Ready(T),
    Locked,
}

/// Called with a provider's answer, at once or later on the same thread.
pub type Done<T> = Box<dyn FnOnce(anyhow::Result<Reply<T>>)>;

/// Where saved logins are kept. The vault on this computer is one provider; a password
/// manager the user already has, reached through a helper program, is another. A provider
/// may take its time, so it answers through `done`.
pub trait LoginProvider {
    /// Where the logins are kept, as the user reads it in "Login saved in …".
    fn name(&self) -> String;
    /// The accounts saved for this page, most recently used first. Each belongs to the
    /// page's own origin.
    fn for_page(&self, page: &Url, done: Done<Vec<SavedLogin>>);
    /// The password of an account a recent `for_page` returned.
    fn password(&self, login: &SavedLogin) -> anyhow::Result<Secret>;
    /// Keeps `login`, replacing the password of the same account on the same site.
    fn save(&self, login: Login, done: Done<()>);
    /// Asks the user to unlock the provider, after an answer of `Locked`. Answers whether
    /// it is now unlocked.
    fn unlock(&self, done: Box<dyn FnOnce(anyhow::Result<bool>)>) {
        done(Ok(true))
    }
}

pub(crate) const VAULT_NAME: &str = "Canopy vault";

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
        let saved = self.upsert(SAVED, std::slice::from_ref(&login));
        done(saved.map(|_| Reply::Ready(())).map_err(Into::into));
    }
}

/// The source of logins saved in Canopy itself, next to those imported from a browser.
const SAVED: &str = "canopy";

pub struct Logins {
    db: Connection,
    secrets: Box<dyn SecretStore>,
    key: RefCell<Option<Zeroizing<[u8; 32]>>>,
}

impl Logins {
    pub fn open(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir).map_err(|_| LoginsError::Storage)?;
        let secrets = Box::new(KeyringSecret::new(data_dir, Purpose::Logins));
        Self::open_with(data_dir, secrets)
    }

    pub fn open_with(data_dir: &Path, secrets: Box<dyn SecretStore>) -> Result<Self> {
        std::fs::create_dir_all(data_dir).map_err(|_| LoginsError::Storage)?;
        let path = data_dir.join("logins.sqlite3");
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)
            .map_err(|_| LoginsError::Storage)?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|_| LoginsError::Storage)?;
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS vault(singleton INTEGER PRIMARY KEY CHECK(singleton=1),key_id BLOB NOT NULL);
            CREATE TABLE IF NOT EXISTS logins(id INTEGER PRIMARY KEY,source TEXT NOT NULL,origin TEXT NOT NULL,username TEXT NOT NULL,sealed BLOB NOT NULL,last_used INTEGER NOT NULL,UNIQUE(source,origin,username));
            CREATE INDEX IF NOT EXISTS logins_origin ON logins(origin);
            PRAGMA user_version=1;")?;
        Ok(Self {
            db,
            secrets,
            key: RefCell::new(None),
        })
    }

    fn vault_key(&self) -> Result<Zeroizing<[u8; 32]>> {
        let expected: Option<Vec<u8>> = self
            .db
            .query_row("SELECT key_id FROM vault WHERE singleton=1", [], |r| {
                r.get(0)
            })
            .optional()?;
        let key = if let Some(key) = self.key.borrow().as_ref() {
            Zeroizing::new(**key)
        } else {
            let need = if expected.is_some() {
                KeyNeed::ExistingOnly
            } else {
                KeyNeed::CreateIfMissing
            };
            let stored = load_or_create(self.secrets.as_ref(), need, || {
                let mut key = Zeroizing::new(vec![0; 32]);
                OsRng.fill_bytes(&mut key);
                key
            })
            .map_err(|err| match err {
                SecretError::Unavailable(_) => LoginsError::KeyringUnavailable,
                SecretError::Failed(_) => LoginsError::Storage,
            })?;
            match stored {
                Some(bytes) => Zeroizing::new(
                    bytes
                        .as_slice()
                        .try_into()
                        .map_err(|_| LoginsError::KeyLost)?,
                ),
                None => return Err(LoginsError::KeyLost),
            }
        };
        let mut hash = Sha256::new();
        hash.update(b"canopy-logins");
        hash.update(*key);
        let id = hash.finalize();
        if let Some(expected) = expected {
            if expected != id[..16] {
                return Err(LoginsError::KeyLost);
            }
        } else {
            self.db.execute(
                "INSERT INTO vault(singleton,key_id) VALUES(1,?1)",
                [&id[..16]],
            )?;
        }
        *self.key.borrow_mut() = Some(Zeroizing::new(*key));
        Ok(key)
    }

    pub fn upsert_imported(&mut self, source: &str, logins: &[Login]) -> Result<usize> {
        self.upsert(source, logins)
    }

    fn upsert(&self, source: &str, logins: &[Login]) -> Result<usize> {
        if logins.is_empty() {
            return Ok(0);
        }
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| {
            let key = self.vault_key()?;
            let cipher = Aes256Gcm::new_from_slice(&*key).map_err(|_| LoginsError::Corrupt)?;
            for login in logins {
                let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
                let aad = associated_data(&login.origin, &login.username);
                let ciphertext = cipher
                    .encrypt(
                        &nonce,
                        Payload {
                            msg: login.password.expose().as_bytes(),
                            aad: &aad,
                        },
                    )
                    .map_err(|_| LoginsError::Corrupt)?;
                let mut sealed = nonce.to_vec();
                sealed.extend(ciphertext);
                self.db.execute("INSERT INTO logins(source,origin,username,sealed,last_used) VALUES(?1,?2,?3,?4,?5)
                    ON CONFLICT(source,origin,username) DO UPDATE SET sealed=excluded.sealed,last_used=excluded.last_used",
                    params![source, login.origin.as_str(), login.username, sealed, login.last_used])?;
            }
            Ok(logins.len())
        })();
        match result {
            Ok(count) => {
                self.db.execute_batch("COMMIT")?;
                Ok(count)
            }
            Err(error) => {
                let _ = self.db.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }

    pub fn for_page(&self, page: &Url) -> Result<Vec<SavedLogin>> {
        let Some(origin) = WebOrigin::of(page) else {
            return Ok(Vec::new());
        };
        // An account saved in Canopy stands in for imported copies of the same account.
        let mut stmt = self.db.prepare(
            "SELECT id,username FROM logins l WHERE origin=?1 AND (source=?2 OR NOT EXISTS
                (SELECT 1 FROM logins s WHERE s.origin=l.origin AND s.username=l.username AND s.source=?2))
             ORDER BY last_used DESC,id",
        )?;
        let rows = stmt.query_map([origin.as_str(), SAVED], |r| {
            Ok(SavedLogin {
                id: LoginId(r.get(0)?),
                origin: origin.clone(),
                username: r.get(1)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn password(&self, login: &SavedLogin) -> Result<Secret> {
        let sealed: Vec<u8> = self
            .db
            .query_row(
                "SELECT sealed FROM logins WHERE id=?1 AND origin=?2 AND username=?3",
                params![login.id.0, login.origin.as_str(), login.username],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(LoginsError::Corrupt)?;
        if sealed.len() < 28 {
            return Err(LoginsError::Corrupt);
        }
        let key = self.vault_key()?;
        let cipher = Aes256Gcm::new_from_slice(&*key).map_err(|_| LoginsError::Corrupt)?;
        let aad = associated_data(&login.origin, &login.username);
        let bytes = cipher
            .decrypt(
                Nonce::from_slice(&sealed[..12]),
                Payload {
                    msg: &sealed[12..],
                    aad: &aad,
                },
            )
            .map_err(|_| LoginsError::Corrupt)?;
        Secret::from_utf8(Zeroizing::new(bytes)).ok_or(LoginsError::Corrupt)
    }

    #[cfg(test)]
    fn with_key(data_dir: &Path, key: [u8; 32]) -> Self {
        let vault = Self::open(data_dir).unwrap();
        *vault.key.borrow_mut() = Some(Zeroizing::new(key));
        vault
    }
}

fn associated_data(origin: &WebOrigin, username: &str) -> Vec<u8> {
    let mut aad = origin.as_str().as_bytes().to_vec();
    aad.push(0);
    aad.extend(username.as_bytes());
    aad
}

#[cfg(test)]
mod tests {
    use super::*;
    fn login(site: &str, password: &str) -> Login {
        Login {
            origin: WebOrigin::of(&Url::parse(site).unwrap()).unwrap(),
            username: "alice".into(),
            password: Secret::new(password.into()),
            last_used: 7,
        }
    }
    #[test]
    fn upserts_lookup_and_binding() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Logins::with_key(dir.path(), [42; 32]);
        let page = Url::parse("https://example.test/path").unwrap();
        for _ in 0..2 {
            vault
                .upsert_imported("chrome:one", &[login(page.as_str(), "fake-one")])
                .unwrap();
        }
        let offered = vault.for_page(&page).unwrap();
        assert_eq!(offered.len(), 1);
        assert!(!format!("{:?}", offered[0]).contains("fake-one"));
        assert!(vault.password(&offered[0]).unwrap().expose() == "fake-one");
        vault
            .upsert_imported("chrome:other", &[login(page.as_str(), "other-fake")])
            .unwrap();
        vault
            .upsert_imported("chrome:one", &[login(page.as_str(), "changed-fake")])
            .unwrap();
        assert_eq!(vault.for_page(&page).unwrap().len(), 2);
        assert!(vault.password(&offered[0]).unwrap().expose() == "changed-fake");
        assert!(vault
            .for_page(&Url::parse("http://example.test").unwrap())
            .unwrap()
            .is_empty());
        assert!(vault
            .for_page(&Url::parse("https://sub.example.test").unwrap())
            .unwrap()
            .is_empty());
        vault
            .upsert_imported("chrome:one", &[login("https://other.test", "site-fake")])
            .unwrap();
        let other = vault
            .for_page(&Url::parse("https://other.test").unwrap())
            .unwrap()
            .remove(0);
        vault
            .db
            .execute(
                "UPDATE logins SET sealed=(SELECT sealed FROM logins WHERE id=?1) WHERE id=?2",
                params![offered[0].id.0, other.id.0],
            )
            .unwrap();
        assert!(matches!(vault.password(&other), Err(LoginsError::Corrupt)));
        vault
            .db
            .execute(
                "UPDATE logins SET origin='https://third.test' WHERE id=?1",
                [offered[0].id.0],
            )
            .unwrap();
        assert!(matches!(
            vault.password(&offered[0]),
            Err(LoginsError::Corrupt)
        ));
        assert!(!format!("{:?}", login(page.as_str(), "fake-one")).contains("fake-one"));
        let rows = vault.for_page(&page).unwrap();
        assert!(vault.password(&rows[0]).unwrap().expose() == "other-fake");
        for entry in std::fs::read_dir(dir.path()).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            assert!(!bytes
                .windows(b"other-fake".len())
                .any(|w| w == b"other-fake"));
            assert!(!bytes
                .windows(b"changed-fake".len())
                .any(|w| w == b"changed-fake"));
        }
        let locked = Logins::open(dir.path()).unwrap();
        assert_eq!(locked.for_page(&page).unwrap().len(), 1);
    }

    #[test]
    fn a_saved_login_stands_in_for_its_imported_copy() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Logins::with_key(dir.path(), [7; 32]);
        let page = Url::parse("https://example.test/").unwrap();
        let mut bob = login(page.as_str(), "bob-fake");
        bob.username = "bob".into();
        vault
            .upsert_imported("chrome:one", &[login(page.as_str(), "old-fake"), bob])
            .unwrap();
        let provider: &dyn LoginProvider = &vault;
        let save = |login: Login| {
            let saved = std::rc::Rc::new(std::cell::Cell::new(false));
            let done = saved.clone();
            provider.save(
                login,
                Box::new(move |reply| done.set(matches!(reply, Ok(Reply::Ready(()))))),
            );
            assert!(saved.get(), "the vault answers at once");
        };
        let mut changed = login(page.as_str(), "new-fake");
        changed.last_used = 9;
        save(changed);
        let found = std::rc::Rc::new(RefCell::new(Vec::new()));
        let done = found.clone();
        provider.for_page(
            &page,
            Box::new(move |reply| {
                if let Ok(Reply::Ready(logins)) = reply {
                    *done.borrow_mut() = logins;
                }
            }),
        );
        let offered = found.take();
        let names: Vec<_> = offered.iter().map(|l| l.username.as_str()).collect();
        assert_eq!(names, ["alice", "bob"]);
        assert!(provider.password(&offered[0]).unwrap().expose() == "new-fake");
        assert!(provider.password(&offered[1]).unwrap().expose() == "bob-fake");
        // Saving again replaces the saved password; a later import does not bring the old one back.
        save(login(page.as_str(), "newer-fake"));
        vault
            .upsert_imported("chrome:one", &[login(page.as_str(), "old-fake")])
            .unwrap();
        let offered = vault.for_page(&page).unwrap();
        assert_eq!(offered.len(), 2);
        let alice = offered.iter().find(|l| l.username == "alice").unwrap();
        assert!(vault.password(alice).unwrap().expose() == "newer-fake");
    }

    #[test]
    fn mismatched_key_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Logins::with_key(dir.path(), [1; 32]);
        vault
            .upsert_imported("chrome", &[login("https://example.test", "fake")])
            .unwrap();
        drop(vault);
        let mut wrong = Logins::with_key(dir.path(), [2; 32]);
        assert_eq!(
            wrong.upsert_imported("chrome", &[login("https://example.test", "fake")]),
            Err(LoginsError::KeyLost)
        );
        let correct = Logins::with_key(dir.path(), [1; 32]);
        let saved = correct
            .for_page(&Url::parse("https://example.test").unwrap())
            .unwrap();
        assert!(correct.password(&saved[0]).unwrap().expose() == "fake");
    }

    #[test]
    fn file_secret_persists_key_and_missing_key_is_never_reminted() {
        use crate::secrets::FileSecret;

        let dir = tempfile::tempdir().unwrap();
        let page = Url::parse("https://example.test/").unwrap();
        let mut vault = Logins::open_with(
            dir.path(),
            Box::new(FileSecret::new(dir.path(), Purpose::Logins)),
        )
        .unwrap();
        vault
            .upsert_imported("chrome", &[login(page.as_str(), "persisted-fake")])
            .unwrap();
        drop(vault);

        let reopened = Logins::open_with(
            dir.path(),
            Box::new(FileSecret::new(dir.path(), Purpose::Logins)),
        )
        .unwrap();
        let saved = reopened.for_page(&page).unwrap();
        assert_eq!(
            reopened.password(&saved[0]).unwrap().expose(),
            "persisted-fake"
        );
        drop(reopened);

        let file = FileSecret::new(dir.path(), Purpose::Logins);
        file.clear().unwrap();

        let mut lost = Logins::open_with(
            dir.path(),
            Box::new(FileSecret::new(dir.path(), Purpose::Logins)),
        )
        .unwrap();
        assert_eq!(
            lost.upsert_imported("chrome", &[login(page.as_str(), "new-fake")]),
            Err(LoginsError::KeyLost)
        );
        assert_eq!(file.load().unwrap(), None);
    }

    #[test]
    fn unavailable_secret_store_never_overwrites_existing_vault() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        struct UnavailableStore(Arc<AtomicUsize>);
        impl SecretStore for UnavailableStore {
            fn load(&self) -> std::result::Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
                Err(SecretError::Unavailable("locked".into()))
            }
            fn save(&self, _: &[u8]) -> std::result::Result<(), SecretError> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
            fn clear(&self) -> std::result::Result<(), SecretError> {
                Ok(())
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let mut seeded = Logins::with_key(dir.path(), [5; 32]);
        seeded
            .upsert_imported("chrome", &[login("https://example.test", "fake")])
            .unwrap();
        drop(seeded);

        let saves = Arc::new(AtomicUsize::new(0));
        let mut locked =
            Logins::open_with(dir.path(), Box::new(UnavailableStore(saves.clone()))).unwrap();
        assert_eq!(
            locked.upsert_imported("chrome", &[login("https://example.test", "fake")]),
            Err(LoginsError::KeyringUnavailable)
        );
        assert_eq!(saves.load(Ordering::SeqCst), 0);
    }
}
