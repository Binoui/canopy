use std::{
    collections::{HashMap, HashSet},
    fs::OpenOptions,
    io::Write,
    path::Path,
    sync::{Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{params, Connection, OptionalExtension};
use url::Url;
use zeroize::Zeroizing;

#[cfg(all(target_os = "linux", feature = "desktop-profile"))]
use crate::secrets::{KeyringSecret, Purpose};
use crate::{
    address::WebOrigin,
    browser::{
        ledger::{Hlc, Stamp},
        DeviceId,
    },
    secret::Secret,
    secrets::{load_or_create, KeyNeed, SecretError, SecretStore},
};

use super::{
    csv::{self, CsvConflictPolicy, CsvImportError, CsvImportOutcome, CsvImportPreview},
    rank::{self, ItemUid, Row},
    seal, Change, DeletedLogin, Entry, Login, LoginId, LoginsError, Result, SavedLogin, Source,
    Summary, Wake,
};

pub(super) const SAVED: &str = "canopy";
const SCHEMA_VERSION: i32 = 2;

pub(super) struct VaultInner {
    pub(super) db: Connection,
    secrets: Box<dyn SecretStore>,
    key: Option<Zeroizing<[u8; 32]>>,
    device: DeviceId,
    clock: Hlc,
    pub(super) revision: u64,
    changed: bool,
    pub(super) held: usize,
    wake: Option<Wake>,
}

/// Encrypted login vault backed by `<data_dir>/logins.sqlite3`.
///
/// Safe to share across threads; opening and metadata reads never touch the keystore.
pub struct Logins {
    inner: Mutex<VaultInner>,
}

impl Logins {
    #[cfg(all(target_os = "linux", feature = "desktop-profile"))]
    pub fn open(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir).map_err(|_| LoginsError::Storage)?;
        let secrets = Box::new(KeyringSecret::new(data_dir, Purpose::Logins));
        Self::open_with(data_dir, secrets)
    }

    /// Opens or creates `<data_dir>/logins.sqlite3` and migrates v1 without touching `secrets`.
    pub fn open_with(data_dir: &Path, secrets: Box<dyn SecretStore>) -> Result<Self> {
        std::fs::create_dir_all(data_dir).map_err(|_| LoginsError::Storage)?;
        let path = data_dir.join("logins.sqlite3");
        create_private_file(&path)?;
        let db = Connection::open(&path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;")?;
        let (device, clock) = init_schema(&db)?;
        Ok(Self {
            inner: Mutex::new(VaultInner {
                db,
                secrets,
                key: None,
                device,
                clock,
                revision: 0,
                changed: false,
                held: 0,
                wake: None,
            }),
        })
    }

    /// Registers a callback invoked after every committed local write.
    pub fn set_wake(&self, wake: Wake) {
        self.lock().wake = Some(wake);
    }

    /// Visible accounts for `page`'s origin, most recently used first. Never touches the keystore.
    pub fn for_page(&self, page: &Url) -> Result<Vec<SavedLogin>> {
        let Some(origin) = WebOrigin::of(page) else {
            return Ok(Vec::new());
        };
        let inner = self.lock();
        let rows = inner.load_login_rows(Some(&origin))?;
        let mut visible = rank::visible(rows);
        visible.sort_by(|a, b| b.last_used.cmp(&a.last_used).then_with(|| a.id.cmp(&b.id)));
        Ok(visible
            .into_iter()
            .map(|row| SavedLogin {
                id: row.id,
                origin: row.origin,
                username: row.username,
            })
            .collect())
    }

    /// Updates local `last_used` ordering without advancing the sync HLC stamp.
    pub fn touch_used(&self, id: LoginId, now_ms: i64) -> Result<()> {
        let inner = self.lock();
        inner.db.execute(
            "UPDATE items SET last_used=?1 WHERE id=?2 AND kind='login' AND gone_ms IS NULL",
            params![now_ms, id.value()],
        )?;
        Ok(())
    }

    /// Visible accounts matching `query`, sorted by origin then username. Never touches the keystore.
    pub fn entries(&self, query: &str) -> Result<Vec<Entry>> {
        let inner = self.lock();
        let rows = inner.load_login_rows(None)?;
        let mut visible: Vec<Row> = rank::visible(rows)
            .into_iter()
            .filter(|row| rank::matches(row, query))
            .collect();
        visible.sort_by(|a, b| {
            a.origin
                .as_str()
                .cmp(b.origin.as_str())
                .then_with(|| a.username.cmp(&b.username))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(visible
            .into_iter()
            .map(|row| Entry {
                id: row.id,
                origin: row.origin,
                username: row.username,
                source: row.source,
                last_used: row.last_used,
                changed_ms: row.stamp.ms,
            })
            .collect())
    }

    /// Decrypts the password for a `SavedLogin` after checking id, origin, username, and liveness.
    pub fn password(&self, login: &SavedLogin) -> Result<Secret> {
        let mut inner = self.lock();
        let row = inner
            .db
            .query_row(
                "SELECT origin, username, sealed, gone_ms FROM items WHERE id=?1 AND kind='login'",
                [login.id.value()],
                |r| {
                    Ok(PasswordRow {
                        origin: r.get(0)?,
                        username: r.get(1)?,
                        sealed: r.get(2)?,
                        gone_ms: r.get(3)?,
                    })
                },
            )
            .optional()?;
        let Some(row) = row else {
            return Err(LoginsError::Gone);
        };
        if row.gone_ms.is_some() {
            return Err(LoginsError::Gone);
        }
        if row.origin != login.origin.as_str() || row.username != login.username {
            return Err(LoginsError::Corrupt);
        }
        let sealed = row.sealed.ok_or(LoginsError::Corrupt)?;
        let key = inner.vault_key()?;
        seal::open_local(&key, &login.origin, &login.username, &sealed)
    }

    /// Decrypts the password of a live account by `LoginId`.
    pub fn secret(&self, id: LoginId) -> Result<Secret> {
        let mut inner = self.lock();
        let row: Option<(String, String, Option<Vec<u8>>)> = inner
            .db
            .query_row(
                "SELECT origin, username, sealed FROM items WHERE id=?1 AND kind='login' AND gone_ms IS NULL",
                [id.value()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((origin_raw, username, sealed)) = row else {
            return Err(LoginsError::Gone);
        };
        let origin = parse_origin(&origin_raw)?;
        let sealed = sealed.ok_or(LoginsError::Corrupt)?;
        let key = inner.vault_key()?;
        seal::open_local(&key, &origin, &username, &sealed)
    }

    /// Saves `login` as a Canopy account, updating an existing live Canopy copy in place if its
    /// password changed, or doing nothing if the stored password already matches.
    pub fn keep(&self, login: Login) -> Result<LoginId> {
        self.commit_write(true, |inner, clock| {
            let key = inner.vault_key()?;
            let existing: Option<(i64, Option<Vec<u8>>)> = inner
                .db
                .query_row(
                    "SELECT id, sealed FROM items
                     WHERE kind='login' AND source=?1 AND origin=?2 AND username=?3 AND gone_ms IS NULL
                     ORDER BY stamp_ms DESC, stamp_n DESC, stamp_dev DESC, id DESC
                     LIMIT 1",
                    params![SAVED, login.origin.as_str(), login.username],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((id, sealed_opt)) = existing {
                if let Some(sealed) = sealed_opt {
                    if let Ok(current) =
                        seal::open_local(&key, &login.origin, &login.username, &sealed)
                    {
                        if current.expose() == login.password.expose() {
                            return Ok((LoginId::new(id), false));
                        }
                    }
                }
                let sealed = seal::seal_local(&key, &login.origin, &login.username, &login.password)?;
                let stamp = clock.issue(now_ms());
                inner.db.execute(
                    "UPDATE items
                     SET sealed=?1, last_used=MAX(last_used, ?2),
                         stamp_ms=?3, stamp_n=?4, stamp_dev=?5
                     WHERE id=?6",
                    params![
                        sealed,
                        login.last_used,
                        stamp.ms,
                        stamp.n,
                        stamp.device.to_string(),
                        id
                    ],
                )?;
                return Ok((LoginId::new(id), true));
            }
            let sealed = seal::seal_local(&key, &login.origin, &login.username, &login.password)?;
            let uid = seal::random_uid();
            let stamp = clock.issue(now_ms());
            inner.db.execute(
                "INSERT INTO items(
                    uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                    last_used, stamp_ms, stamp_n, stamp_dev
                 ) VALUES(?1, 'login', ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10)",
                params![
                    uid.0.as_slice(),
                    SAVED,
                    login.origin.as_str(),
                    login.username,
                    sealed,
                    stamp.ms,
                    login.last_used,
                    stamp.ms,
                    stamp.n,
                    stamp.device.to_string()
                ],
            )?;
            Ok((LoginId::new(inner.db.last_insert_rowid()), true))
        })
    }

    /// Adds a new Canopy account, returning `LoginsError::Taken` if a live Canopy copy exists.
    pub fn add(&self, login: Login) -> Result<LoginId> {
        self.commit_write(true, |inner, clock| {
            let taken: bool = inner
                .db
                .query_row(
                    "SELECT 1 FROM items
                     WHERE kind='login' AND source=?1 AND origin=?2 AND username=?3 AND gone_ms IS NULL
                     LIMIT 1",
                    params![SAVED, login.origin.as_str(), login.username],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if taken {
                return Err(LoginsError::Taken);
            }
            let key = inner.vault_key()?;
            let sealed = seal::seal_local(&key, &login.origin, &login.username, &login.password)?;
            let uid = seal::random_uid();
            let stamp = clock.issue(now_ms());
            inner.db.execute(
                "INSERT INTO items(
                    uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                    last_used, stamp_ms, stamp_n, stamp_dev
                 ) VALUES(?1, 'login', ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10)",
                params![
                    uid.0.as_slice(),
                    SAVED,
                    login.origin.as_str(),
                    login.username,
                    sealed,
                    stamp.ms,
                    login.last_used,
                    stamp.ms,
                    stamp.n,
                    stamp.device.to_string()
                ],
            )?;
            Ok((LoginId::new(inner.db.last_insert_rowid()), true))
        })
    }

    /// Edits a live account by id. Renaming onto another live Canopy account returns `Taken`.
    /// Editing an imported account promotes it to a synced Canopy account.
    pub fn change(&self, id: LoginId, change: Change) -> Result<()> {
        self.commit_write(true, |inner, clock| {
            let row = inner
                .db
                .query_row(
                    "SELECT uid, source, origin, username, sealed FROM items
                     WHERE id=?1 AND kind='login' AND gone_ms IS NULL",
                    [id.value()],
                    |r| {
                        Ok(EditRow {
                            uid: r.get(0)?,
                            source: r.get(1)?,
                            origin: r.get(2)?,
                            username: r.get(3)?,
                            sealed: r.get(4)?,
                        })
                    },
                )
                .optional()?;
            let Some(row) = row else {
                return Err(LoginsError::Gone);
            };
            let old_origin = parse_origin(&row.origin)?;
            let new_origin = change.origin.unwrap_or_else(|| old_origin.clone());
            let new_username = change.username.unwrap_or_else(|| row.username.clone());
            let identity_changed = new_origin != old_origin || new_username != row.username;
            let was_saved = row.source == SAVED;

            if !identity_changed && change.password.is_none() && was_saved {
                return Ok(((), false));
            }

            let taken: bool = inner
                .db
                .query_row(
                    "SELECT 1 FROM items
                     WHERE id != ?1 AND kind='login' AND source=?2 AND origin=?3 AND username=?4 AND gone_ms IS NULL
                     LIMIT 1",
                    params![id.value(), SAVED, new_origin.as_str(), new_username],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if taken {
                return Err(LoginsError::Taken);
            }

            let new_sealed = match change.password {
                Some(new_password) => {
                    let key = inner.vault_key()?;
                    seal::seal_local(&key, &new_origin, &new_username, &new_password)?
                }
                None if identity_changed => {
                    let key = inner.vault_key()?;
                    let old_bytes = row.sealed.ok_or(LoginsError::Corrupt)?;
                    let password = seal::open_local(&key, &old_origin, &row.username, &old_bytes)?;
                    seal::seal_local(&key, &new_origin, &new_username, &password)?
                }
                None => row.sealed.ok_or(LoginsError::Corrupt)?,
            };

            let uid = match row.uid {
                Some(bytes) if bytes.len() == 16 => bytes,
                _ => seal::random_uid().0.to_vec(),
            };
            let stamp = clock.issue(now_ms());
            inner.db.execute(
                "UPDATE items
                 SET uid=?1, source=?2, origin=?3, username=?4, sealed=?5,
                     stamp_ms=?6, stamp_n=?7, stamp_dev=?8
                 WHERE id=?9",
                params![
                    uid,
                    SAVED,
                    new_origin.as_str(),
                    new_username,
                    new_sealed,
                    stamp.ms,
                    stamp.n,
                    stamp.device.to_string(),
                    id.value()
                ],
            )?;
            Ok(((), true))
        })
    }

    /// Immediately wipes ciphertext from disk and tombstones the account, returning an in-memory
    /// `DeletedLogin` that can be passed to `restore` for transient undo.
    pub fn delete(&self, id: LoginId) -> Result<DeletedLogin> {
        let (deleted, wake) = {
            let mut inner = self.lock();
            let (deleted, syncable) = inner.run_tx(|inner, clock| {
                let row = inner
                    .db
                    .query_row(
                        "SELECT uid, source, origin, username, sealed, made_ms, last_used FROM items
                         WHERE id=?1 AND kind='login' AND gone_ms IS NULL",
                        [id.value()],
                        |r| {
                            Ok(DeleteRow {
                                uid: r.get(0)?,
                                source: r.get(1)?,
                                origin: r.get(2)?,
                                username: r.get(3)?,
                                sealed: r.get(4)?,
                                made_ms: r.get(5)?,
                                last_used: r.get(6)?,
                            })
                        },
                    )
                    .optional()?;
                let Some(row) = row else {
                    return Err(LoginsError::Gone);
                };
                let origin = parse_origin(&row.origin)?;
                let sealed = row.sealed.ok_or(LoginsError::Corrupt)?;
                let key = inner.vault_key()?;
                let password = seal::open_local(&key, &origin, &row.username, &sealed)?;
                let source = Source::from_db(&row.source);
                let uid = match row.uid {
                    Some(bytes) => Some(ItemUid(
                        bytes.as_slice().try_into().map_err(|_| LoginsError::Corrupt)?,
                    )),
                    None => None,
                };
                let now = now_ms();
                let syncable = source == Source::Saved;
                if syncable {
                    let stamp = clock.issue(now);
                    inner.db.execute(
                        "UPDATE items
                         SET sealed=NULL, gone_ms=?1, stamp_ms=?2, stamp_n=?3, stamp_dev=?4
                         WHERE id=?5",
                        params![
                            stamp.ms,
                            stamp.ms,
                            stamp.n,
                            stamp.device.to_string(),
                            id.value()
                        ],
                    )?;
                    inner.db.execute(
                        "UPDATE items SET sealed=NULL, gone_ms=?1
                         WHERE kind='login' AND source != ?2 AND origin=?3 AND username=?4 AND gone_ms IS NULL",
                        params![stamp.ms, SAVED, origin.as_str(), row.username],
                    )?;
                } else {
                    inner.db.execute(
                        "UPDATE items SET sealed=NULL, gone_ms=?1 WHERE id=?2",
                        params![now, id.value()],
                    )?;
                }
                Ok((
                    DeletedLogin {
                        uid,
                        source,
                        origin,
                        username: row.username,
                        password,
                        made_ms: row.made_ms,
                        last_used: row.last_used,
                    },
                    syncable,
                ))
            })?;
            let _ = inner.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            inner.revision += 1;
            if syncable {
                inner.changed = true;
            }
            (deleted, inner.wake.clone())
        };
        if let Some(wake) = wake {
            wake();
        }
        Ok(deleted)
    }

    /// Re-encrypts and restores a deleted login, issuing a newer HLC stamp on Canopy rows so the
    /// restore wins over the delete tombstone in LWW sync.
    pub fn restore(&self, deleted: DeletedLogin) -> Result<LoginId> {
        let syncable = deleted.source == Source::Saved;
        self.commit_write(syncable, |inner, clock| {
            let key = inner.vault_key()?;
            let sealed =
                seal::seal_local(&key, &deleted.origin, &deleted.username, &deleted.password)?;
            if syncable {
                let taken: bool = inner
                    .db
                    .query_row(
                        "SELECT 1 FROM items
                         WHERE kind='login' AND source=?1 AND origin=?2 AND username=?3 AND gone_ms IS NULL
                         LIMIT 1",
                        params![SAVED, deleted.origin.as_str(), deleted.username],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                if taken {
                    return Err(LoginsError::Taken);
                }
                let stamp = clock.issue(now_ms());
                let uid = deleted.uid.unwrap_or_else(seal::random_uid);
                let existing_id: Option<i64> = inner
                    .db
                    .query_row(
                        "SELECT id FROM items WHERE uid=?1 AND kind='login'",
                        [uid.0.as_slice()],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(id) = existing_id {
                    inner.db.execute(
                        "UPDATE items
                         SET source=?1, origin=?2, username=?3, sealed=?4, gone_ms=NULL,
                             last_used=?5, stamp_ms=?6, stamp_n=?7, stamp_dev=?8
                         WHERE id=?9",
                        params![
                            SAVED,
                            deleted.origin.as_str(),
                            deleted.username,
                            sealed,
                            deleted.last_used,
                            stamp.ms,
                            stamp.n,
                            stamp.device.to_string(),
                            id
                        ],
                    )?;
                    return Ok((LoginId::new(id), true));
                }
                inner.db.execute(
                    "INSERT INTO items(
                        uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                        last_used, stamp_ms, stamp_n, stamp_dev
                     ) VALUES(?1, 'login', ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10)",
                    params![
                        uid.0.as_slice(),
                        SAVED,
                        deleted.origin.as_str(),
                        deleted.username,
                        sealed,
                        deleted.made_ms,
                        deleted.last_used,
                        stamp.ms,
                        stamp.n,
                        stamp.device.to_string()
                    ],
                )?;
                return Ok((LoginId::new(inner.db.last_insert_rowid()), true));
            }

            let source_str = deleted.source.as_db();
            let existing: Option<(i64, Option<i64>)> = inner
                .db
                .query_row(
                    "SELECT id, gone_ms FROM items
                     WHERE kind='login' AND source=?1 AND origin=?2 AND username=?3",
                    params![source_str, deleted.origin.as_str(), deleted.username],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((id, gone_ms)) = existing {
                if gone_ms.is_none() {
                    return Err(LoginsError::Taken);
                }
                inner.db.execute(
                    "UPDATE items SET sealed=?1, gone_ms=NULL, last_used=?2 WHERE id=?3",
                    params![sealed, deleted.last_used, id],
                )?;
                return Ok((LoginId::new(id), true));
            }
            let now = now_ms();
            inner.db.execute(
                "INSERT INTO items(
                    uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                    last_used, stamp_ms, stamp_n, stamp_dev
                 ) VALUES(NULL, 'login', ?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, 0, ?8)",
                params![
                    source_str,
                    deleted.origin.as_str(),
                    deleted.username,
                    sealed,
                    deleted.made_ms,
                    deleted.last_used,
                    now,
                    inner.device.to_string()
                ],
            )?;
            Ok((LoginId::new(inner.db.last_insert_rowid()), true))
        })
    }

    pub fn saves_allowed(&self, origin: &WebOrigin) -> Result<bool> {
        let inner = self.lock();
        let blocked: bool = inner
            .db
            .query_row(
                "SELECT 1 FROM items WHERE kind='never' AND origin=?1 AND gone_ms IS NULL LIMIT 1",
                [origin.as_str()],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        Ok(!blocked)
    }

    /// Marks `origin` as never-save. A second call writes nothing.
    pub fn never_save(&self, origin: &WebOrigin) -> Result<()> {
        self.commit_write(true, |inner, clock| {
            let exists: bool = inner
                .db
                .query_row(
                    "SELECT 1 FROM items WHERE kind='never' AND origin=?1 AND gone_ms IS NULL LIMIT 1",
                    [origin.as_str()],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if exists {
                return Ok(((), false));
            }
            let uid = seal::random_uid();
            let stamp = clock.issue(now_ms());
            inner.db.execute(
                "INSERT INTO items(
                    uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                    last_used, stamp_ms, stamp_n, stamp_dev
                 ) VALUES(?1, 'never', '', ?2, '', NULL, ?3, NULL, 0, ?4, ?5, ?6)",
                params![
                    uid.0.as_slice(),
                    origin.as_str(),
                    stamp.ms,
                    stamp.ms,
                    stamp.n,
                    stamp.device.to_string()
                ],
            )?;
            Ok(((), true))
        })
    }

    /// Tombstones every live never-save rule for `origin`. Idempotent when none exist.
    pub fn allow_save(&self, origin: &WebOrigin) -> Result<()> {
        self.commit_write(true, |inner, clock| {
            let ids: Vec<i64> = {
                let mut stmt = inner.db.prepare(
                    "SELECT id FROM items WHERE kind='never' AND origin=?1 AND gone_ms IS NULL",
                )?;
                let rows = stmt.query_map([origin.as_str()], |r| r.get(0))?;
                rows.collect::<std::result::Result<Vec<_>, _>>()?
            };
            if ids.is_empty() {
                return Ok(((), false));
            }
            let now = now_ms();
            for id in ids {
                let stamp = clock.issue(now);
                inner.db.execute(
                    "UPDATE items SET gone_ms=?1, stamp_ms=?2, stamp_n=?3, stamp_dev=?4 WHERE id=?5",
                    params![stamp.ms, stamp.ms, stamp.n, stamp.device.to_string(), id],
                )?;
            }
            Ok(((), true))
        })
    }

    pub fn never_saves(&self) -> Result<Vec<WebOrigin>> {
        let inner = self.lock();
        let mut stmt = inner.db.prepare(
            "SELECT DISTINCT origin FROM items WHERE kind='never' AND gone_ms IS NULL ORDER BY origin",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut origins = Vec::new();
        for raw in rows {
            origins.push(parse_origin(&raw?)?);
        }
        Ok(origins)
    }

    /// Re-encrypt visible accounts from another desktop profile as local imports.
    /// Keep the source read-only and never override a local edit or deletion.
    #[cfg(feature = "desktop-profile")]
    pub fn import_desktop_vault(&self, dir: &Path, secrets: &dyn SecretStore) -> Result<usize> {
        use rusqlite::OpenFlags;
        let source = Connection::open_with_flags(
            dir.join("logins.sqlite3"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        let mut query = source.prepare(
            "SELECT origin, username, sealed, last_used, source FROM items AS i
             WHERE kind='login' AND gone_ms IS NULL AND
                (source='canopy' OR NOT EXISTS (
                    SELECT 1 FROM items AS s WHERE s.kind='login' AND s.source='canopy'
                    AND s.origin=i.origin AND s.username=i.username))
             ORDER BY last_used DESC, id",
        )?;
        if !query.exists([])? {
            return Ok(0);
        }
        let saved = secrets
            .load()
            .map_err(|_| LoginsError::KeyringUnavailable)?
            .ok_or(LoginsError::KeyLost)?;
        let old_key: &[u8; 32] = saved
            .as_slice()
            .try_into()
            .map_err(|_| LoginsError::KeyLost)?;
        let expected: Vec<u8> =
            source.query_row("SELECT key_id FROM vault WHERE singleton=1", [], |r| {
                r.get(0)
            })?;
        if expected != seal::key_id(old_key) {
            return Err(LoginsError::KeyLost);
        }
        self.commit_write(false, |inner, _| {
            let existing: HashSet<_> = inner
                .load_login_rows(None)?
                .into_iter()
                .map(|r| (r.origin, r.username))
                .collect();
            let mut count = 0;
            let device = inner.device.to_string();
            let now = now_ms();
            let key = inner.vault_key()?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let origin = parse_origin(&row.get::<_, String>(0)?)?;
                let username: String = row.get(1)?;
                if !existing.contains(&(origin.clone(), username.clone())) {
                    let password =
                        seal::open_local(old_key, &origin, &username, &row.get::<_, Vec<u8>>(2)?)?;
                    let sealed = seal::seal_local(&key, &origin, &username, &password)?;
                    let last_used: i64 = row.get(3)?;
                    let from: String = row.get(4)?;
                    let label = if from == SAVED {
                        "Canopy GTK".to_owned()
                    } else {
                        from
                    };
                    count += inner.db.execute(
                        "INSERT INTO items(uid,kind,source,origin,username,sealed,made_ms,gone_ms,
                            last_used,stamp_ms,stamp_n,stamp_dev)
                         VALUES(NULL,'login',?1,?2,?3,?4,?5,NULL,?5,?6,0,?7)
                         ON CONFLICT DO NOTHING",
                        params![
                            label,
                            origin.as_str(),
                            username,
                            sealed,
                            last_used,
                            now,
                            device
                        ],
                    )?;
                }
            }
            Ok((count, count > 0))
        })
    }

    /// Imports logins under a local-only external `source` (such as `"chrome:Default"` or `"chrome:Default#<hash>"`).
    /// Tombstoned imported rows stay deleted and are not resurrected by re-import.
    pub fn upsert_imported(&self, source: &str, logins: &[Login]) -> Result<usize> {
        if source == SAVED {
            return Err(LoginsError::Storage);
        }
        if logins.is_empty() {
            return Ok(0);
        }
        self.commit_write(false, |inner, _| {
            let key = inner.vault_key()?;
            let now = now_ms();
            let device = inner.device.to_string();
            let mut count = 0usize;
            for login in logins {
                let existing: Option<(i64, Option<i64>)> = inner
                    .db
                    .query_row(
                        "SELECT id, gone_ms FROM items
                         WHERE kind='login' AND source=?1 AND origin=?2 AND username=?3",
                        params![source, login.origin.as_str(), login.username],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                match existing {
                    Some((_, Some(_))) => continue,
                    Some((id, None)) => {
                        let sealed = seal::seal_local(
                            &key,
                            &login.origin,
                            &login.username,
                            &login.password,
                        )?;
                        inner.db.execute(
                            "UPDATE items SET sealed=?1, last_used=?2 WHERE id=?3",
                            params![sealed, login.last_used, id],
                        )?;
                        count += 1;
                    }
                    None => {
                        let sealed = seal::seal_local(
                            &key,
                            &login.origin,
                            &login.username,
                            &login.password,
                        )?;
                        inner.db.execute(
                            "INSERT INTO items(
                                uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                                last_used, stamp_ms, stamp_n, stamp_dev
                             ) VALUES(NULL, 'login', ?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, 0, ?8)",
                            params![
                                source,
                                login.origin.as_str(),
                                login.username,
                                sealed,
                                login.last_used,
                                login.last_used,
                                now,
                                device
                            ],
                        )?;
                        count += 1;
                    }
                }
            }
            Ok((count, count > 0))
        })
    }

    /// Streams visible accounts as Chrome-compatible RFC 4180 CSV directly into `out`.
    pub fn export_csv(&self, out: &mut dyn Write) -> Result<usize> {
        let mut inner = self.lock();
        let rows = inner.load_login_rows(None)?;
        let mut visible = rank::visible(rows);
        visible.sort_by(|a, b| {
            a.origin
                .as_str()
                .cmp(b.origin.as_str())
                .then_with(|| a.username.cmp(&b.username))
                .then_with(|| a.id.cmp(&b.id))
        });
        let key = if visible.is_empty() {
            None
        } else {
            Some(inner.vault_key()?)
        };
        csv::write(
            &visible,
            |row| {
                let sealed: Option<Vec<u8>> = inner
                    .db
                    .query_row(
                        "SELECT sealed FROM items WHERE id=?1 AND kind='login' AND gone_ms IS NULL",
                        [row.id.value()],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                let sealed = sealed.ok_or(LoginsError::Corrupt)?;
                let key = key.as_ref().ok_or(LoginsError::KeyLost)?;
                seal::open_local(key, &row.origin, &row.username, &sealed)
            },
            out,
        )
    }

    pub fn preview_csv_import(
        &self,
        input: &[u8],
    ) -> std::result::Result<CsvImportPreview, CsvImportError> {
        let parsed = csv::parse(input)?;
        let inner = self.lock();
        let rows = inner.load_login_rows(None)?;
        let mut existing: HashSet<(WebOrigin, String)> = rank::visible(rows)
            .into_iter()
            .map(|row| (row.origin, row.username))
            .collect();
        let mut new_count = 0usize;
        let mut conflict_count = 0usize;
        for row in &parsed.rows {
            if existing.insert((row.origin.clone(), row.username.clone())) {
                new_count += 1;
            } else {
                conflict_count += 1;
            }
        }
        Ok(CsvImportPreview {
            total_rows: parsed.rows.len(),
            new_count,
            conflict_count,
            skipped_invalid: parsed.skipped_invalid,
        })
    }

    pub fn import_csv(
        &self,
        input: &[u8],
        policy: CsvConflictPolicy,
    ) -> std::result::Result<CsvImportOutcome, CsvImportError> {
        let parsed = csv::parse(input)?;
        if parsed.rows.is_empty() {
            return Ok(CsvImportOutcome {
                added: 0,
                updated: 0,
                skipped_conflicts: 0,
                skipped_invalid: parsed.skipped_invalid,
            });
        }
        let outcome = self.commit_write(true, |inner, clock| {
            let visible = rank::visible(inner.load_login_rows(None)?);
            let mut existing: HashMap<(WebOrigin, String), LoginId> = visible
                .into_iter()
                .map(|row| ((row.origin, row.username), row.id))
                .collect();
            let mut key = None;
            let now = now_ms();
            let mut added = 0usize;
            let mut updated = 0usize;
            let mut skipped_conflicts = 0usize;

            for row in parsed.rows {
                if let Some(&existing_id) =
                    existing.get(&(row.origin.clone(), row.username.clone()))
                {
                    match policy {
                        CsvConflictPolicy::Skip => {
                            skipped_conflicts += 1;
                            continue;
                        }
                        CsvConflictPolicy::Overwrite => {
                            let vault_key = match key.as_ref() {
                                Some(k) => k,
                                None => key.insert(inner.vault_key()?),
                            };
                            let sealed = seal::seal_local(
                                vault_key,
                                &row.origin,
                                &row.username,
                                &row.password,
                            )?;
                            let current_uid: Option<Vec<u8>> = inner
                                .db
                                .query_row(
                                    "SELECT uid FROM items WHERE id=?1 AND kind='login' AND gone_ms IS NULL",
                                    [existing_id.value()],
                                    |r| r.get(0),
                                )
                                .optional()?
                                .flatten();
                            let uid = match current_uid {
                                Some(bytes) if bytes.len() == 16 => bytes,
                                _ => seal::random_uid().0.to_vec(),
                            };
                            let stamp = clock.issue(now);
                            inner.db.execute(
                                "UPDATE items
                                 SET uid=?1, source=?2, sealed=?3,
                                     stamp_ms=?4, stamp_n=?5, stamp_dev=?6
                                 WHERE id=?7",
                                params![
                                    uid,
                                    SAVED,
                                    sealed,
                                    stamp.ms,
                                    stamp.n,
                                    stamp.device.to_string(),
                                    existing_id.value()
                                ],
                            )?;
                            updated += 1;
                        }
                    }
                } else {
                    let vault_key = match key.as_ref() {
                        Some(k) => k,
                        None => key.insert(inner.vault_key()?),
                    };
                    let sealed =
                        seal::seal_local(vault_key, &row.origin, &row.username, &row.password)?;
                    let uid = seal::random_uid();
                    let stamp = clock.issue(now);
                    inner.db.execute(
                        "INSERT INTO items(
                            uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                            last_used, stamp_ms, stamp_n, stamp_dev
                         ) VALUES(?1, 'login', ?2, ?3, ?4, ?5, ?6, NULL, 0, ?7, ?8, ?9)",
                        params![
                            uid.0.as_slice(),
                            SAVED,
                            row.origin.as_str(),
                            row.username,
                            sealed,
                            stamp.ms,
                            stamp.ms,
                            stamp.n,
                            stamp.device.to_string()
                        ],
                    )?;
                    let inserted_id = LoginId::new(inner.db.last_insert_rowid());
                    existing.insert((row.origin, row.username), inserted_id);
                    added += 1;
                }
            }

            let wrote = added > 0 || updated > 0;
            Ok((
                CsvImportOutcome {
                    added,
                    updated,
                    skipped_conflicts,
                    skipped_invalid: parsed.skipped_invalid,
                },
                wrote,
            ))
        })?;
        Ok(outcome)
    }

    pub fn summary(&self) -> Result<Summary> {
        let inner = self.lock();
        let rows = inner.load_login_rows(None)?;
        let accounts = rank::visible(rows).len();
        let never_save: usize = inner.db.query_row(
            "SELECT COUNT(DISTINCT origin) FROM items WHERE kind='never' AND gone_ms IS NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(Summary {
            accounts,
            never_save,
            held: inner.held,
            revision: inner.revision,
        })
    }

    pub fn take_changed(&self) -> bool {
        let mut inner = self.lock();
        std::mem::replace(&mut inner.changed, false)
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, VaultInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn commit_write<T>(
        &self,
        syncable: bool,
        body: impl FnOnce(&mut VaultInner, &mut Hlc) -> Result<(T, bool)>,
    ) -> Result<T> {
        let (value, wake) = {
            let mut inner = self.lock();
            let (value, wrote) = inner.run_tx(body)?;
            let wake = if wrote {
                inner.revision += 1;
                if syncable {
                    inner.changed = true;
                }
                inner.wake.clone()
            } else {
                None
            };
            (value, wake)
        };
        if let Some(wake) = wake {
            wake();
        }
        Ok(value)
    }

    #[cfg(test)]
    pub(super) fn with_key(data_dir: &Path, key: [u8; 32]) -> Self {
        let vault = Self::open_with(
            data_dir,
            Box::new(crate::secrets::FileSecret::new(
                data_dir,
                crate::secrets::Purpose::Logins,
            )),
        )
        .unwrap();
        vault.lock().key = Some(Zeroizing::new(key));
        vault
    }

    #[cfg(test)]
    pub(super) fn with_db<T>(&self, f: impl FnOnce(&Connection) -> T) -> T {
        let inner = self.lock();
        f(&inner.db)
    }
}

impl VaultInner {
    pub(super) fn run_tx<T>(
        &mut self,
        body: impl FnOnce(&mut Self, &mut Hlc) -> Result<T>,
    ) -> Result<T> {
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        let (ms, n) = self.clock.state();
        let mut tx_clock = Hlc::new(ms, n, self.device);
        let result = (|| {
            let value = body(self, &mut tx_clock)?;
            let (new_ms, new_n) = tx_clock.state();
            if (new_ms, new_n) != (ms, n) {
                self.db.execute(
                    "UPDATE clock SET hlc_ms=?1, hlc_n=?2 WHERE singleton=1",
                    params![new_ms, new_n],
                )?;
            }
            Ok(value)
        })();
        match result {
            Ok(value) => {
                self.db.execute_batch("COMMIT")?;
                self.clock = tx_clock;
                Ok(value)
            }
            Err(error) => {
                let _ = self.db.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }

    pub(super) fn vault_key(&mut self) -> Result<Zeroizing<[u8; 32]>> {
        let expected: Option<Vec<u8>> = self
            .db
            .query_row("SELECT key_id FROM vault WHERE singleton=1", [], |r| {
                r.get(0)
            })
            .optional()?;
        let key =
            if let Some(key) = self.key.as_ref() {
                Zeroizing::new(**key)
            } else {
                let need = if expected.is_some() {
                    KeyNeed::ExistingOnly
                } else {
                    KeyNeed::CreateIfMissing
                };
                let stored = load_or_create(self.secrets.as_ref(), need, seal::random_key)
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
        let id = seal::key_id(&key);
        if let Some(expected) = expected {
            if expected.as_slice() != id.as_slice() {
                return Err(LoginsError::KeyLost);
            }
        } else {
            self.db.execute(
                "INSERT INTO vault(singleton,key_id) VALUES(1,?1)",
                [&id[..]],
            )?;
        }
        self.key = Some(Zeroizing::new(*key));
        Ok(key)
    }

    fn load_login_rows(&self, origin_filter: Option<&WebOrigin>) -> Result<Vec<Row>> {
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<RawLoginRow> {
            Ok(RawLoginRow {
                id: r.get(0)?,
                source: r.get(1)?,
                origin: r.get(2)?,
                username: r.get(3)?,
                last_used: r.get(4)?,
                stamp_ms: r.get(5)?,
                stamp_n: r.get(6)?,
                stamp_dev: r.get(7)?,
                gone_ms: r.get(8)?,
            })
        };
        let raw_rows: Vec<RawLoginRow> = if let Some(origin) = origin_filter {
            let mut stmt = self.db.prepare(
                "SELECT id, source, origin, username, last_used, stamp_ms, stamp_n, stamp_dev, gone_ms
                 FROM items
                 WHERE kind='login' AND origin=?1",
            )?;
            let mapped = stmt.query_map([origin.as_str()], map_row)?;
            mapped.collect::<std::result::Result<Vec<_>, _>>()?
        } else {
            let mut stmt = self.db.prepare(
                "SELECT id, source, origin, username, last_used, stamp_ms, stamp_n, stamp_dev, gone_ms
                 FROM items
                 WHERE kind='login'",
            )?;
            let mapped = stmt.query_map([], map_row)?;
            mapped.collect::<std::result::Result<Vec<_>, _>>()?
        };

        let mut rows = Vec::with_capacity(raw_rows.len());
        for raw in raw_rows {
            let origin = parse_origin(&raw.origin)?;
            let device: DeviceId = raw.stamp_dev.parse().map_err(|_| LoginsError::Corrupt)?;
            rows.push(Row {
                id: LoginId::new(raw.id),
                source: Source::from_db(&raw.source),
                origin,
                username: raw.username,
                stamp: Stamp {
                    ms: raw.stamp_ms,
                    n: raw.stamp_n,
                    device,
                    cut: false,
                },
                last_used: raw.last_used,
                gone: raw.gone_ms.is_some(),
            });
        }
        Ok(rows)
    }
}

struct PasswordRow {
    origin: String,
    username: String,
    sealed: Option<Vec<u8>>,
    gone_ms: Option<i64>,
}

struct EditRow {
    uid: Option<Vec<u8>>,
    source: String,
    origin: String,
    username: String,
    sealed: Option<Vec<u8>>,
}

struct DeleteRow {
    uid: Option<Vec<u8>>,
    source: String,
    origin: String,
    username: String,
    sealed: Option<Vec<u8>>,
    made_ms: i64,
    last_used: i64,
}

struct RawLoginRow {
    id: i64,
    source: String,
    origin: String,
    username: String,
    last_used: i64,
    stamp_ms: i64,
    stamp_n: u32,
    stamp_dev: String,
    gone_ms: Option<i64>,
}

fn create_private_file(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
            .map_err(|_| LoginsError::Storage)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|_| LoginsError::Storage)?;
    }
    #[cfg(not(unix))]
    {
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|_| LoginsError::Storage)?;
    }
    Ok(())
}

const ITEMS_DDL: &str = "
    CREATE TABLE clock(
        singleton INTEGER PRIMARY KEY CHECK(singleton=1),
        device TEXT NOT NULL,
        hlc_ms INTEGER NOT NULL,
        hlc_n INTEGER NOT NULL
    );
    CREATE TABLE items(
        id INTEGER PRIMARY KEY,
        uid BLOB UNIQUE CHECK(
            (kind = 'login' AND source != 'canopy' AND uid IS NULL)
            OR ((kind = 'never' OR source = 'canopy') AND uid IS NOT NULL AND length(uid) = 16)
        ),
        kind TEXT NOT NULL CHECK(kind IN ('login', 'never')),
        source TEXT NOT NULL,
        origin TEXT NOT NULL,
        username TEXT NOT NULL,
        sealed BLOB,
        made_ms INTEGER NOT NULL,
        gone_ms INTEGER,
        last_used INTEGER NOT NULL DEFAULT 0,
        stamp_ms INTEGER NOT NULL,
        stamp_n INTEGER NOT NULL,
        stamp_dev TEXT NOT NULL
    );
    CREATE INDEX items_live_origin ON items(origin) WHERE gone_ms IS NULL;
    CREATE INDEX items_account ON items(kind, source, origin, username);
    CREATE UNIQUE INDEX items_imported_unique
        ON items(source, origin, username)
        WHERE kind = 'login' AND source != 'canopy';
";

fn init_schema(db: &Connection) -> Result<(DeviceId, Hlc)> {
    db.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| {
        let version: i32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        match version {
            0 => {
                db.execute_batch(
                    "CREATE TABLE IF NOT EXISTS vault(
                        singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                        key_id BLOB NOT NULL
                    );",
                )?;
                db.execute_batch(ITEMS_DDL)?;
                let device = DeviceId(ulid::Ulid::new());
                let now = now_ms();
                db.execute(
                    "INSERT INTO clock(singleton, device, hlc_ms, hlc_n) VALUES(1, ?1, ?2, 0)",
                    params![device.to_string(), now],
                )?;
                db.execute_batch("PRAGMA user_version = 2;")?;
            }
            1 => {
                if table_exists(db, "items")? {
                    recover_v1_rollback(db)?;
                } else {
                    db.execute_batch(ITEMS_DDL)?;
                    let device = DeviceId(ulid::Ulid::new());
                    let dev_str = device.to_string();
                    let now = now_ms();
                    db.execute(
                        "INSERT INTO items(
                            id, uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                            last_used, stamp_ms, stamp_n, stamp_dev
                         )
                         SELECT
                            id,
                            CASE WHEN source = 'canopy' THEN randomblob(16) ELSE NULL END,
                            'login',
                            source,
                            origin,
                            username,
                            sealed,
                            last_used,
                            NULL,
                            last_used,
                            ?1,
                            ROW_NUMBER() OVER (ORDER BY id),
                            ?2
                         FROM logins",
                        params![now, dev_str],
                    )?;
                    let migrated: i64 =
                        db.query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))?;
                    db.execute(
                        "INSERT INTO clock(singleton, device, hlc_ms, hlc_n) VALUES(1, ?1, ?2, ?3)",
                        params![dev_str, now, migrated],
                    )?;
                    db.execute_batch("DROP TABLE logins; PRAGMA user_version = 2;")?;
                }
            }
            SCHEMA_VERSION => {}
            _ => return Err(LoginsError::Storage),
        }
        let (dev_raw, hlc_ms, hlc_n): (String, i64, u32) = db.query_row(
            "SELECT device, hlc_ms, hlc_n FROM clock WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let device: DeviceId = dev_raw.parse().map_err(|_| LoginsError::Corrupt)?;
        Ok((device, Hlc::new(hlc_ms, hlc_n, device)))
    })();
    match result {
        Ok(state) => {
            db.execute_batch("COMMIT")?;
            Ok(state)
        }
        Err(error) => {
            let _ = db.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

fn table_exists(db: &Connection, name: &str) -> rusqlite::Result<bool> {
    let count: i64 = db.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
        [name],
        |r| r.get(0),
    )?;
    Ok(count > 0)
}

fn recover_v1_rollback(db: &Connection) -> Result<()> {
    if table_exists(db, "logins")? {
        let stray: Vec<(String, String, String, Vec<u8>, i64)> = {
            let mut stmt = db.prepare(
                "SELECT source, origin, username, sealed, last_used FROM logins ORDER BY id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        if !stray.is_empty() {
            let (dev_raw, hlc_ms, hlc_n): (String, i64, u32) = db.query_row(
                "SELECT device, hlc_ms, hlc_n FROM clock WHERE singleton=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let device: DeviceId = dev_raw.parse().map_err(|_| LoginsError::Corrupt)?;
            let mut clock = Hlc::new(hlc_ms, hlc_n, device);
            let now = now_ms();
            let mut clock_changed = false;

            for (source, origin, username, sealed, last_used) in stray {
                if source == SAVED {
                    let stamp = clock.issue(now);
                    clock_changed = true;
                    let existing: Option<i64> = db
                        .query_row(
                            "SELECT id FROM items
                             WHERE kind='login' AND source=?1 AND origin=?2 AND username=?3 AND gone_ms IS NULL
                             ORDER BY stamp_ms DESC, stamp_n DESC, stamp_dev DESC, id DESC
                             LIMIT 1",
                            params![SAVED, origin, username],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(id) = existing {
                        db.execute(
                            "UPDATE items
                             SET sealed=?1, last_used=MAX(last_used, ?2),
                                 stamp_ms=?3, stamp_n=?4, stamp_dev=?5
                             WHERE id=?6",
                            params![
                                sealed,
                                last_used,
                                stamp.ms,
                                stamp.n,
                                stamp.device.to_string(),
                                id
                            ],
                        )?;
                    } else {
                        let uid = seal::random_uid();
                        db.execute(
                            "INSERT INTO items(
                                uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                                last_used, stamp_ms, stamp_n, stamp_dev
                             ) VALUES(?1, 'login', ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10)",
                            params![
                                uid.0.as_slice(),
                                SAVED,
                                origin,
                                username,
                                sealed,
                                last_used,
                                last_used,
                                stamp.ms,
                                stamp.n,
                                stamp.device.to_string()
                            ],
                        )?;
                    }
                } else {
                    let existing: Option<(i64, Option<i64>)> = db
                        .query_row(
                            "SELECT id, gone_ms FROM items
                             WHERE kind='login' AND source=?1 AND origin=?2 AND username=?3",
                            params![source, origin, username],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    match existing {
                        Some((_, Some(_))) => {}
                        Some((id, None)) => {
                            db.execute(
                                "UPDATE items SET sealed=?1, last_used=MAX(last_used, ?2) WHERE id=?3",
                                params![sealed, last_used, id],
                            )?;
                        }
                        None => {
                            db.execute(
                                "INSERT INTO items(
                                    uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                                    last_used, stamp_ms, stamp_n, stamp_dev
                                 ) VALUES(NULL, 'login', ?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, 0, ?8)",
                                params![
                                    source, origin, username, sealed, last_used, last_used, now,
                                    dev_raw
                                ],
                            )?;
                        }
                    }
                }
            }

            if clock_changed {
                let (new_ms, new_n) = clock.state();
                db.execute(
                    "UPDATE clock SET hlc_ms=?1, hlc_n=?2 WHERE singleton=1",
                    params![new_ms, new_n],
                )?;
            }
        }
        db.execute_batch("DROP TABLE logins;")?;
    }
    db.execute_batch("PRAGMA user_version = 2;")?;
    Ok(())
}

pub(super) fn parse_origin(raw: &str) -> Result<WebOrigin> {
    Url::parse(raw)
        .ok()
        .and_then(|url| WebOrigin::of(&url))
        .ok_or(LoginsError::Corrupt)
}

pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}
