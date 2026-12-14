use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use rusqlite::{params, Connection};
use url::Url;
use zeroize::Zeroizing;

use super::{
    autofill::{Answer, Autofill, Looked, SaveWatch, Seen, Settled, Step, OFFER_LIFE, PATIENCE},
    seal, Change, Login, LoginId, LoginProvider, Logins, LoginsError, Reply, SavedLogin, Source,
    VAULT_NAME,
};
use crate::{
    address::WebOrigin,
    secret::Secret,
    secrets::{FileSecret, Purpose, SecretError, SecretStore},
};

fn origin(site: &str) -> WebOrigin {
    WebOrigin::of(&Url::parse(site).unwrap()).unwrap()
}

fn login(site: &str, username: &str, password: &str) -> Login {
    Login {
        origin: origin(site),
        username: username.into(),
        password: Secret::new(password.into()),
        last_used: 7,
    }
}

struct FailingStore(Arc<AtomicUsize>);

impl SecretStore for FailingStore {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(SecretError::Unavailable("locked".into()))
    }

    fn save(&self, _: &[u8]) -> Result<(), SecretError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(SecretError::Unavailable("locked".into()))
    }

    fn clear(&self) -> Result<(), SecretError> {
        Ok(())
    }
}

struct StaticStore(Zeroizing<Vec<u8>>);

impl SecretStore for StaticStore {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        Ok(Some(self.0.clone()))
    }

    fn save(&self, _: &[u8]) -> Result<(), SecretError> {
        Ok(())
    }

    fn clear(&self) -> Result<(), SecretError> {
        Ok(())
    }
}

#[test]
fn logins_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Logins>();
}

#[test]
fn v1_database_migrates_losslessly_without_touching_keyring() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("logins.sqlite3");
    let key = [0x5Au8; 32];
    let site_a = origin("https://alpha.test");
    let site_b = origin("https://beta.test");
    let sealed_a =
        seal::seal_local(&key, &site_a, "alice", &Secret::new("alpha-pw".into())).unwrap();
    let sealed_b = seal::seal_local(&key, &site_b, "bob", &Secret::new("beta-pw".into())).unwrap();
    let kid = seal::key_id(&key);

    {
        let db = Connection::open(&db_path).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE vault(singleton INTEGER PRIMARY KEY CHECK(singleton=1), key_id BLOB NOT NULL);
             CREATE TABLE logins(
                 id INTEGER PRIMARY KEY,
                 source TEXT NOT NULL,
                 origin TEXT NOT NULL,
                 username TEXT NOT NULL,
                 sealed BLOB NOT NULL,
                 last_used INTEGER NOT NULL,
                 UNIQUE(source, origin, username)
             );
             CREATE INDEX logins_origin ON logins(origin);
             PRAGMA user_version = 1;",
        )
        .unwrap();
        db.execute(
            "INSERT INTO vault(singleton, key_id) VALUES(1, ?1)",
            [&kid[..]],
        )
        .unwrap();
        db.execute(
            "INSERT INTO logins(id, source, origin, username, sealed, last_used) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![17i64, "canopy", site_a.as_str(), "alice", sealed_a, 100i64],
        )
        .unwrap();
        db.execute(
            "INSERT INTO logins(id, source, origin, username, sealed, last_used) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![42i64, "chrome:Default", site_b.as_str(), "bob", sealed_b, 200i64],
        )
        .unwrap();
    }

    let touches = Arc::new(AtomicUsize::new(0));
    let migrated = Logins::open_with(dir.path(), Box::new(FailingStore(touches.clone()))).unwrap();
    assert_eq!(touches.load(Ordering::SeqCst), 0);

    let (version, logins_table_exists, canopy_uid_len, import_uid_is_null, clock_n): (
        i32,
        bool,
        Option<i64>,
        bool,
        u32,
    ) = migrated.with_db(|db| {
        let version: i32 = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        let logins_table_exists: bool = db
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='logins'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
            > 0;
        let canopy_uid_len: Option<i64> = db
            .query_row("SELECT length(uid) FROM items WHERE id=17", [], |r| {
                r.get(0)
            })
            .unwrap();
        let import_uid_is_null: bool = db
            .query_row("SELECT uid IS NULL FROM items WHERE id=42", [], |r| {
                r.get(0)
            })
            .unwrap();
        let clock_n: u32 = db
            .query_row("SELECT hlc_n FROM clock WHERE singleton=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        (
            version,
            logins_table_exists,
            canopy_uid_len,
            import_uid_is_null,
            clock_n,
        )
    });
    assert_eq!(version, 2);
    assert!(!logins_table_exists);
    assert_eq!(canopy_uid_len, Some(16));
    assert!(import_uid_is_null);
    assert_eq!(clock_n, 2);

    let list = migrated.entries("").unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].id, LoginId::new(17));
    assert_eq!(list[0].source, Source::Saved);
    assert_eq!(list[1].id, LoginId::new(42));
    assert_eq!(
        list[1].source,
        Source::Imported {
            from: "chrome:Default".into()
        }
    );
    assert_eq!(touches.load(Ordering::SeqCst), 0);
    drop(migrated);

    let unlocked = Logins::open_with(
        dir.path(),
        Box::new(StaticStore(Zeroizing::new(key.to_vec()))),
    )
    .unwrap();
    assert_eq!(
        unlocked.secret(LoginId::new(17)).unwrap().expose(),
        "alpha-pw"
    );
    assert_eq!(
        unlocked.secret(LoginId::new(42)).unwrap().expose(),
        "beta-pw"
    );
}

#[test]
fn future_schema_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let db = Connection::open(dir.path().join("logins.sqlite3")).unwrap();
    db.execute_batch("PRAGMA user_version = 99;").unwrap();
    drop(db);

    let err = Logins::open_with(
        dir.path(),
        Box::new(FileSecret::new(dir.path(), Purpose::Logins)),
    )
    .err()
    .unwrap();
    assert_eq!(err, LoginsError::Storage);
}

#[test]
fn v1_rollback_recovers_empty_and_nonempty_logins_tables() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("logins.sqlite3");
    let key = [0x6Bu8; 32];
    let site_a = origin("https://alpha.test");
    let site_b = origin("https://beta.test");
    let site_c = origin("https://gamma.test");
    let site_d = origin("https://delta.test");
    let bank = origin("https://bank.test");

    let (alice_id, alice_uid, clock_before) = {
        let vault = Logins::open_with(
            dir.path(),
            Box::new(StaticStore(Zeroizing::new(key.to_vec()))),
        )
        .unwrap();
        let alice_id = vault
            .add(login(site_a.as_str(), "alice", "alpha-pw"))
            .unwrap();
        vault
            .upsert_imported(
                "chrome:Default",
                &[login(site_b.as_str(), "bob", "beta-pw")],
            )
            .unwrap();
        vault.never_save(&bank).unwrap();

        let (alice_uid, clock_before): (Vec<u8>, (String, i64, u32)) = vault.with_db(|db| {
            let uid: Vec<u8> = db
                .query_row(
                    "SELECT uid FROM items WHERE id=?1",
                    [alice_id.value()],
                    |r| r.get(0),
                )
                .unwrap();
            let clock: (String, i64, u32) = db
                .query_row(
                    "SELECT device, hlc_ms, hlc_n FROM clock WHERE singleton=1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            (uid, clock)
        });
        (alice_id, alice_uid, clock_before)
    };

    let simulate_v1_open = || {
        let db = Connection::open(&db_path).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS vault(singleton INTEGER PRIMARY KEY CHECK(singleton=1), key_id BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS logins(
                 id INTEGER PRIMARY KEY,
                 source TEXT NOT NULL,
                 origin TEXT NOT NULL,
                 username TEXT NOT NULL,
                 sealed BLOB NOT NULL,
                 last_used INTEGER NOT NULL,
                 UNIQUE(source, origin, username)
             );
             CREATE INDEX IF NOT EXISTS logins_origin ON logins(origin);
             PRAGMA user_version = 1;",
        )
        .unwrap();
        db
    };

    drop(simulate_v1_open());

    let touches = Arc::new(AtomicUsize::new(0));
    let recovered = Logins::open_with(dir.path(), Box::new(FailingStore(touches.clone()))).unwrap();
    assert_eq!(touches.load(Ordering::SeqCst), 0);

    let (version, logins_exists, clock_after, uid_after): (i32, bool, (String, i64, u32), Vec<u8>) =
        recovered.with_db(|db| {
            let version: i32 = db
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            let logins_exists: bool = db
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='logins'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
                > 0;
            let clock: (String, i64, u32) = db
                .query_row(
                    "SELECT device, hlc_ms, hlc_n FROM clock WHERE singleton=1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            let uid: Vec<u8> = db
                .query_row(
                    "SELECT uid FROM items WHERE id=?1",
                    [alice_id.value()],
                    |r| r.get(0),
                )
                .unwrap();
            (version, logins_exists, clock, uid)
        });
    assert_eq!(version, 2);
    assert!(!logins_exists);
    assert_eq!(clock_after, clock_before);
    assert_eq!(uid_after, alice_uid);
    assert_eq!(recovered.entries("").unwrap().len(), 2);
    assert_eq!(recovered.never_saves().unwrap(), vec![bank.clone()]);
    assert_eq!(touches.load(Ordering::SeqCst), 0);
    drop(recovered);

    let unlocked = Logins::open_with(
        dir.path(),
        Box::new(StaticStore(Zeroizing::new(key.to_vec()))),
    )
    .unwrap();
    let entries = unlocked.entries("").unwrap();
    assert_eq!(unlocked.secret(entries[0].id).unwrap().expose(), "alpha-pw");
    assert_eq!(unlocked.secret(entries[1].id).unwrap().expose(), "beta-pw");
    drop(unlocked);

    {
        let db = simulate_v1_open();
        let sealed_a2 =
            seal::seal_local(&key, &site_a, "alice", &Secret::new("alpha-v1-pw".into())).unwrap();
        let sealed_b2 =
            seal::seal_local(&key, &site_b, "bob", &Secret::new("beta-v1-pw".into())).unwrap();
        let sealed_c =
            seal::seal_local(&key, &site_c, "carol", &Secret::new("gamma-pw".into())).unwrap();
        let sealed_d =
            seal::seal_local(&key, &site_d, "dave", &Secret::new("delta-pw".into())).unwrap();
        for (source, site, user, sealed, last_used) in [
            ("canopy", site_a.as_str(), "alice", sealed_a2, 500i64),
            ("chrome:Default", site_b.as_str(), "bob", sealed_b2, 501i64),
            ("canopy", site_c.as_str(), "carol", sealed_c, 502i64),
            ("chrome:Default", site_d.as_str(), "dave", sealed_d, 503i64),
        ] {
            db.execute(
                "INSERT INTO logins(source, origin, username, sealed, last_used) VALUES(?1, ?2, ?3, ?4, ?5)",
                params![source, site, user, sealed, last_used],
            )
            .unwrap();
        }
    }

    let touches2 = Arc::new(AtomicUsize::new(0));
    let merged = Logins::open_with(dir.path(), Box::new(FailingStore(touches2.clone()))).unwrap();
    assert_eq!(touches2.load(Ordering::SeqCst), 0);
    let (version2, logins_exists2, uid_after_merge): (i32, bool, Vec<u8>) = merged.with_db(|db| {
        let version: i32 = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        let logins_exists: bool = db
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='logins'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
            > 0;
        let uid: Vec<u8> = db
            .query_row(
                "SELECT uid FROM items WHERE id=?1",
                [alice_id.value()],
                |r| r.get(0),
            )
            .unwrap();
        (version, logins_exists, uid)
    });
    assert_eq!(version2, 2);
    assert!(!logins_exists2);
    assert_eq!(uid_after_merge, alice_uid);
    drop(merged);

    let final_vault = Logins::open_with(
        dir.path(),
        Box::new(StaticStore(Zeroizing::new(key.to_vec()))),
    )
    .unwrap();
    let all = final_vault.entries("").unwrap();
    let pairs: Vec<(String, String, String)> = all
        .iter()
        .map(|entry| {
            (
                entry.origin.as_str().to_owned(),
                entry.username.clone(),
                final_vault.secret(entry.id).unwrap().expose().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        pairs,
        vec![
            (
                "https://alpha.test".to_owned(),
                "alice".to_owned(),
                "alpha-v1-pw".to_owned(),
            ),
            (
                "https://beta.test".to_owned(),
                "bob".to_owned(),
                "beta-v1-pw".to_owned(),
            ),
            (
                "https://delta.test".to_owned(),
                "dave".to_owned(),
                "delta-pw".to_owned(),
            ),
            (
                "https://gamma.test".to_owned(),
                "carol".to_owned(),
                "gamma-pw".to_owned(),
            ),
        ]
    );
    assert_eq!(final_vault.never_saves().unwrap(), vec![bank]);
}

#[test]
fn delete_truncates_wal_and_wipes_ciphertext_while_connection_is_open() {
    let contains_bytes = |haystack: &[u8], needle: &[u8]| -> bool {
        !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
    };
    let db_files = ["logins.sqlite3", "logins.sqlite3-wal", "logins.sqlite3-shm"];

    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [0x91; 32]);
    vault
        .upsert_imported(
            "chrome:Default",
            &[login("https://wipe.test", "alice", "shadowed-import-pw")],
        )
        .unwrap();
    let id = vault
        .add(login("https://wipe.test", "alice", "canopy-delete-pw"))
        .unwrap();

    let (saved_ct, imported_ct): (Vec<u8>, Vec<u8>) = vault.with_db(|db| {
        let saved: Vec<u8> = db
            .query_row("SELECT sealed FROM items WHERE id=?1", [id.value()], |r| {
                r.get(0)
            })
            .unwrap();
        let imported: Vec<u8> = db
            .query_row(
                "SELECT sealed FROM items WHERE source='chrome:Default' AND username='alice'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        (saved, imported)
    });
    assert!(!saved_ct.is_empty());
    assert!(!imported_ct.is_empty());

    let seen_before_delete = db_files.iter().any(|name| {
        let path = dir.path().join(name);
        path.exists() && contains_bytes(&std::fs::read(path).unwrap(), &saved_ct)
    });
    assert!(
        seen_before_delete,
        "expected saved ciphertext on disk before delete"
    );

    let deleted = vault.delete(id).unwrap();

    for name in db_files {
        let path = dir.path().join(name);
        if path.exists() {
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                !contains_bytes(&bytes, &saved_ct),
                "saved ciphertext lingered in {name} while connection remained open"
            );
            assert!(
                !contains_bytes(&bytes, &imported_ct),
                "imported ciphertext lingered in {name} while connection remained open"
            );
            if name == "logins.sqlite3-wal" {
                assert!(
                    bytes.is_empty(),
                    "expected logins.sqlite3-wal to be truncated to 0 bytes, found {} bytes",
                    bytes.len()
                );
            }
        }
    }

    assert_eq!(vault.secret(id), Err(LoginsError::Gone));
    let restored = vault.restore(deleted).unwrap();
    assert_eq!(vault.secret(restored).unwrap().expose(), "canopy-delete-pw");
    drop(vault);

    let reopened = Logins::with_key(dir.path(), [0x91; 32]);
    let checkpointed_ct: Vec<u8> = reopened.with_db(|db| {
        db.query_row(
            "SELECT sealed FROM items WHERE id=?1",
            [restored.value()],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert!(
        contains_bytes(
            &std::fs::read(dir.path().join("logins.sqlite3")).unwrap(),
            &checkpointed_ct
        ),
        "expected checkpointed ciphertext in logins.sqlite3 before delete"
    );

    let _ = reopened.delete(restored).unwrap();
    for name in db_files {
        let path = dir.path().join(name);
        if path.exists() {
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                !contains_bytes(&bytes, &checkpointed_ct),
                "checkpointed ciphertext lingered in {name} while connection remained open"
            );
            if name == "logins.sqlite3-wal" {
                assert!(
                    bytes.is_empty(),
                    "expected logins.sqlite3-wal to be truncated to 0 bytes, found {} bytes",
                    bytes.len()
                );
            }
        }
    }
}

#[test]
fn crud_aad_rebind_wipe_and_restore_with_newer_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Logins::with_key(dir.path(), [0x11; 32]));
    let wakes = Arc::new(AtomicUsize::new(0));
    {
        let wakes = wakes.clone();
        let vault_ref = vault.clone();
        vault.set_wake(Arc::new(move || {
            wakes.fetch_add(1, Ordering::SeqCst);
            let _ = vault_ref.summary().unwrap();
        }));
    }

    let id = vault
        .add(login("https://site.test", "alice", "sentinel-pw-initial"))
        .unwrap();
    assert_eq!(
        vault.add(login("https://site.test", "alice", "other")),
        Err(LoginsError::Taken)
    );
    assert!(vault.take_changed());
    assert!(!vault.take_changed());
    let wakes_after_add = wakes.load(Ordering::SeqCst);
    assert_eq!(wakes_after_add, 1);

    let rev_before_noop = vault.summary().unwrap().revision;
    let same_id = vault
        .keep(login("https://site.test", "alice", "sentinel-pw-initial"))
        .unwrap();
    assert_eq!(same_id, id);
    assert_eq!(vault.summary().unwrap().revision, rev_before_noop);
    assert!(!vault.take_changed());
    assert_eq!(wakes.load(Ordering::SeqCst), wakes_after_add);

    let uid_before: Vec<u8> = vault.with_db(|db| {
        db.query_row("SELECT uid FROM items WHERE id=?1", [id.value()], |r| {
            r.get(0)
        })
        .unwrap()
    });
    let updated_id = vault
        .keep(login("https://site.test", "alice", "sentinel-pw-updated"))
        .unwrap();
    assert_eq!(updated_id, id);
    assert_eq!(vault.secret(id).unwrap().expose(), "sentinel-pw-updated");
    let uid_after: Vec<u8> = vault.with_db(|db| {
        db.query_row("SELECT uid FROM items WHERE id=?1", [id.value()], |r| {
            r.get(0)
        })
        .unwrap()
    });
    assert_eq!(uid_before, uid_after);
    assert!(vault.take_changed());

    vault
        .change(
            id,
            Change {
                origin: Some(origin("https://renamed.test")),
                username: Some("alice.renamed".into()),
                password: None,
            },
        )
        .unwrap();
    assert_eq!(vault.secret(id).unwrap().expose(), "sentinel-pw-updated");
    let entries = vault.entries("").unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].origin, origin("https://renamed.test"));
    assert_eq!(entries[0].username, "alice.renamed");

    let second = vault
        .add(login("https://other.test", "bob", "bob-pw"))
        .unwrap();
    assert_eq!(
        vault.change(
            second,
            Change {
                origin: Some(origin("https://renamed.test")),
                username: Some("alice.renamed".into()),
                password: None,
            },
        ),
        Err(LoginsError::Taken)
    );

    let deleted = vault.delete(id).unwrap();
    assert!(!format!("{deleted:?}").contains("sentinel-pw-updated"));
    assert_eq!(deleted.origin(), &origin("https://renamed.test"));
    assert_eq!(deleted.username(), "alice.renamed");
    assert_eq!(vault.secret(id), Err(LoginsError::Gone));
    assert_eq!(vault.change(id, Change::default()), Err(LoginsError::Gone));

    let (sealed_is_null, gone_ms, delete_stamp): (bool, Option<i64>, (i64, u32, String)) =
        vault.with_db(|db| {
            db.query_row(
                "SELECT sealed IS NULL, gone_ms, stamp_ms, stamp_n, stamp_dev FROM items WHERE id=?1",
                [id.value()],
                |r| Ok((r.get(0)?, r.get(1)?, (r.get(2)?, r.get(3)?, r.get(4)?))),
            )
            .unwrap()
        });
    assert!(sealed_is_null);
    assert!(gone_ms.is_some());

    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let bytes = std::fs::read(entry.unwrap().path()).unwrap();
        assert!(!bytes
            .windows(b"sentinel-pw-updated".len())
            .any(|w| w == b"sentinel-pw-updated"));
        assert!(!bytes
            .windows(b"sentinel-pw-initial".len())
            .any(|w| w == b"sentinel-pw-initial"));
    }

    let restored_id = vault.restore(deleted).unwrap();
    assert_eq!(restored_id, id);
    assert_eq!(
        vault.secret(restored_id).unwrap().expose(),
        "sentinel-pw-updated"
    );
    let (restored_uid, restore_stamp): (Vec<u8>, (i64, u32, String)) = vault.with_db(|db| {
        db.query_row(
            "SELECT uid, stamp_ms, stamp_n, stamp_dev FROM items WHERE id=?1",
            [restored_id.value()],
            |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))),
        )
        .unwrap()
    });
    assert_eq!(restored_uid, uid_before);
    assert!(restore_stamp > delete_stamp);
}

#[test]
fn editing_imported_login_promotes_it_to_synced_canopy_row() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [0x22; 32]);
    vault
        .upsert_imported(
            "chrome:Default",
            &[login("https://site.test", "alice", "imp-pw")],
        )
        .unwrap();
    let entry = vault.entries("").unwrap().remove(0);
    assert_eq!(
        entry.source,
        Source::Imported {
            from: "chrome:Default".into()
        }
    );
    let uid_before: Option<Vec<u8>> = vault.with_db(|db| {
        db.query_row(
            "SELECT uid FROM items WHERE id=?1",
            [entry.id.value()],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert!(uid_before.is_none());

    vault
        .change(
            entry.id,
            Change {
                username: Some("alice2".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let promoted = vault.entries("").unwrap().remove(0);
    assert_eq!(promoted.source, Source::Saved);
    assert_eq!(promoted.username, "alice2");
    assert_eq!(vault.secret(promoted.id).unwrap().expose(), "imp-pw");
    let uid_after: Option<Vec<u8>> = vault.with_db(|db| {
        db.query_row(
            "SELECT uid FROM items WHERE id=?1",
            [promoted.id.value()],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert_eq!(uid_after.as_deref().map(<[u8]>::len), Some(16));
}

#[test]
fn canopy_tombstone_shadows_chrome_reimport_and_imported_delete_stays_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [0x33; 32]);
    let page = Url::parse("https://shadow.test/login").unwrap();

    vault
        .upsert_imported(
            "chrome:Default",
            &[login(page.as_str(), "alice", "chrome-pw")],
        )
        .unwrap();
    let saved_id = vault
        .keep(login(page.as_str(), "alice", "canopy-pw"))
        .unwrap();
    assert_eq!(vault.for_page(&page).unwrap().len(), 1);
    assert_eq!(vault.secret(saved_id).unwrap().expose(), "canopy-pw");

    let _deleted = vault.delete(saved_id).unwrap();
    assert!(vault.for_page(&page).unwrap().is_empty());
    assert!(vault.entries("").unwrap().is_empty());

    vault
        .upsert_imported(
            "chrome:Default",
            &[login(page.as_str(), "alice", "chrome-pw")],
        )
        .unwrap();
    vault
        .upsert_imported("chrome:Work", &[login(page.as_str(), "alice", "work-pw")])
        .unwrap();
    assert!(vault.for_page(&page).unwrap().is_empty());
    assert!(vault.entries("").unwrap().is_empty());

    let resaved = vault
        .keep(login(page.as_str(), "alice", "fresh-pw"))
        .unwrap();
    assert_eq!(vault.for_page(&page).unwrap().len(), 1);
    assert_eq!(vault.secret(resaved).unwrap().expose(), "fresh-pw");

    vault
        .upsert_imported("chrome:Default", &[login(page.as_str(), "bob", "bob-imp")])
        .unwrap();
    let bob_id = vault.entries("bob").unwrap().into_iter().next().unwrap().id;
    let deleted_bob = vault.delete(bob_id).unwrap();
    assert!(vault.entries("bob").unwrap().is_empty());

    vault
        .upsert_imported(
            "chrome:Default",
            &[login(page.as_str(), "bob", "bob-imp-2")],
        )
        .unwrap();
    assert!(vault.entries("bob").unwrap().is_empty());

    let restored_bob = vault.restore(deleted_bob).unwrap();
    assert_eq!(vault.secret(restored_bob).unwrap().expose(), "bob-imp");
}

#[test]
fn chrome_standard_and_custom_same_basename_profiles_preserve_tombstones() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [0x34; 32]);
    let page = Url::parse("https://upgrade.test/login").unwrap();

    let standard_a = "chrome:Default";
    let custom_b = "chrome:Default#aaaaaaaaaaaaaaaa";
    let custom_c = "chrome:Default#bbbbbbbbbbbbbbbb";

    vault
        .upsert_imported(
            standard_a,
            &[
                login(page.as_str(), "alice", "alice-old"),
                login(page.as_str(), "bob", "bob-old"),
            ],
        )
        .unwrap();
    let bob_id = vault.entries("bob").unwrap().into_iter().next().unwrap().id;
    let _deleted_bob = vault.delete(bob_id).unwrap();
    assert!(vault.entries("bob").unwrap().is_empty());

    assert_eq!(vault.upsert_imported(custom_b, &[]).unwrap(), 0);
    vault
        .upsert_imported(custom_b, &[login(page.as_str(), "carol", "carol-b")])
        .unwrap();
    vault
        .upsert_imported(custom_c, &[login(page.as_str(), "dave", "dave-c")])
        .unwrap();

    let imported = vault
        .upsert_imported(
            standard_a,
            &[
                login(page.as_str(), "alice", "alice-new"),
                login(page.as_str(), "bob", "bob-resurrect"),
            ],
        )
        .unwrap();
    assert_eq!(imported, 1);
    assert!(vault.entries("bob").unwrap().is_empty());

    let alice_entries = vault.entries("alice").unwrap();
    assert_eq!(alice_entries.len(), 1);
    assert_eq!(
        alice_entries[0].source,
        Source::Imported {
            from: standard_a.to_owned()
        }
    );
    assert_eq!(
        vault.secret(alice_entries[0].id).unwrap().expose(),
        "alice-new"
    );

    let carol = vault.entries("carol").unwrap();
    assert_eq!(carol.len(), 1);
    assert_eq!(
        carol[0].source,
        Source::Imported {
            from: custom_b.to_owned()
        }
    );
    let dave = vault.entries("dave").unwrap();
    assert_eq!(dave.len(), 1);
    assert_eq!(
        dave[0].source,
        Source::Imported {
            from: custom_c.to_owned()
        }
    );
}

#[test]
fn never_save_rules_are_idempotent_and_listed() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [0x44; 32]);
    let bank = origin("https://bank.test");
    let mail = origin("https://mail.test");

    assert!(vault.saves_allowed(&bank).unwrap());
    vault.never_save(&mail).unwrap();
    vault.never_save(&bank).unwrap();
    assert!(!vault.saves_allowed(&bank).unwrap());
    assert_eq!(
        vault.never_saves().unwrap(),
        vec![bank.clone(), mail.clone()]
    );
    assert_eq!(vault.summary().unwrap().never_save, 2);

    let rev = vault.summary().unwrap().revision;
    let _ = vault.take_changed();
    vault.never_save(&bank).unwrap();
    assert_eq!(vault.summary().unwrap().revision, rev);
    assert!(!vault.take_changed());

    vault.allow_save(&bank).unwrap();
    assert!(vault.saves_allowed(&bank).unwrap());
    assert_eq!(vault.never_saves().unwrap(), vec![mail]);
    assert_eq!(vault.summary().unwrap().never_save, 1);

    let rev = vault.summary().unwrap().revision;
    vault.allow_save(&bank).unwrap();
    assert_eq!(vault.summary().unwrap().revision, rev);
}

#[test]
fn duplicate_live_canopy_rows_both_stay_visible_until_resolved() {
    let dir = tempfile::tempdir().unwrap();
    let key = [0x55; 32];
    let vault = Logins::with_key(dir.path(), key);
    let site = origin("https://dup.test");
    let page = Url::parse("https://dup.test/sign-in").unwrap();

    let first_id = vault
        .add(login(page.as_str(), "alice", "pw-device-a"))
        .unwrap();
    let sealed_b =
        seal::seal_local(&key, &site, "alice", &Secret::new("pw-device-b".into())).unwrap();
    let uid_b = seal::random_uid();
    let dev_b = ulid::Ulid::new().to_string();
    vault.with_db(|db| {
        db.execute(
            "INSERT INTO items(
                uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                last_used, stamp_ms, stamp_n, stamp_dev
             ) VALUES(?1, 'login', 'canopy', ?2, 'alice', ?3, 10, NULL, 20, 10, 1, ?4)",
            params![uid_b.0.as_slice(), site.as_str(), sealed_b, dev_b],
        )
        .unwrap();
    });

    let for_page = vault.for_page(&page).unwrap();
    assert_eq!(for_page.len(), 2);
    let entries = vault.entries("dup alice").unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(vault.summary().unwrap().accounts, 2);

    let passwords: Vec<String> = for_page
        .iter()
        .map(|saved| vault.password(saved).unwrap().expose().to_owned())
        .collect();
    assert!(passwords.contains(&"pw-device-a".to_owned()));
    assert!(passwords.contains(&"pw-device-b".to_owned()));

    let _ = vault.delete(first_id).unwrap();
    let remaining = vault.for_page(&page).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(
        vault.password(&remaining[0]).unwrap().expose(),
        "pw-device-b"
    );
}

#[test]
fn entries_multi_token_search_and_sort_never_unlock_keyring() {
    let dir = tempfile::tempdir().unwrap();
    {
        let vault = Logins::with_key(dir.path(), [0x66; 32]);
        vault
            .add(login("https://zeta.example", "carol", "pw1"))
            .unwrap();
        vault
            .add(login("https://alpha.example", "bob@work", "pw2"))
            .unwrap();
        vault
            .add(login("https://alpha.example", "alice", "pw3"))
            .unwrap();
    }

    let touches = Arc::new(AtomicUsize::new(0));
    let locked = Logins::open_with(dir.path(), Box::new(FailingStore(touches.clone()))).unwrap();

    let all = locked.entries("").unwrap();
    let pairs: Vec<(&str, &str)> = all
        .iter()
        .map(|e| (e.origin.as_str(), e.username.as_str()))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("https://alpha.example", "alice"),
            ("https://alpha.example", "bob@work"),
            ("https://zeta.example", "carol"),
        ]
    );

    let filtered = locked.entries("ALPHA WORK").unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].username, "bob@work");
    assert!(locked.entries("alpha carol").unwrap().is_empty());
    assert_eq!(touches.load(Ordering::SeqCst), 0);
}

#[test]
fn export_csv_matches_rfc4180_golden_and_preserves_leading_equals() {
    let dir = tempfile::tempdir().unwrap();
    let touches = Arc::new(AtomicUsize::new(0));
    let empty_vault =
        Logins::open_with(dir.path(), Box::new(FailingStore(touches.clone()))).unwrap();
    let mut empty_out = Vec::new();
    assert_eq!(empty_vault.export_csv(&mut empty_out).unwrap(), 0);
    assert_eq!(empty_out, b"name,url,username,password,note\r\n");
    assert_eq!(touches.load(Ordering::SeqCst), 0);
    drop(empty_vault);

    let vault = Logins::with_key(dir.path(), [0x77; 32]);
    vault
        .add(login(
            "https://a.example",
            "user,with\"comma",
            "=SUM(A1:A2)",
        ))
        .unwrap();
    vault
        .add(login(
            "https://b.example:8443",
            "café",
            "line1\nline2\"quoted\r\n🔐",
        ))
        .unwrap();

    let mut buf = Vec::new();
    let count = vault.export_csv(&mut buf).unwrap();
    assert_eq!(count, 2);
    let actual = String::from_utf8(buf).unwrap();
    let expected = concat!(
        "name,url,username,password,note\r\n",
        "a.example,https://a.example,\"user,with\"\"comma\",=SUM(A1:A2),\r\n",
        "b.example,https://b.example:8443,café,\"line1\nline2\"\"quoted\r\n🔐\",\r\n",
    );
    assert_eq!(actual, expected);
}

#[test]
fn import_csv_round_trips_rfc4180_and_applies_conflict_policies() {
    use super::{CsvConflictPolicy, CsvImportOutcome, CsvImportPreview};
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [0x79; 32]);
    vault
        .add(login("https://a.example", "alice", "original-pw"))
        .unwrap();

    let csv = concat!(
        "\u{feff}name,url,username,password,note\r\n",
        "A,https://a.example/login,alice,updated-pw,\r\n",
        "B,https://b.example:8443,\"user,with\"\"quote\",\"line1\nline2\"\"quoted\r\n🔐\",note\r\n",
        "FirefoxDup,https://b.example:8443,\"user,with\"\"quote\",final-pw,\r\n",
        "BadUrl,javascript:alert(1),x,pw,\r\n",
        "EmptyPw,https://c.example,carol,,\r\n",
        "\r\n",
    );

    let preview = vault.preview_csv_import(csv.as_bytes()).unwrap();
    assert_eq!(
        preview,
        CsvImportPreview {
            total_rows: 3,
            new_count: 1,
            conflict_count: 2,
            skipped_invalid: 2,
        }
    );

    let skip_outcome = vault
        .import_csv(csv.as_bytes(), CsvConflictPolicy::Skip)
        .unwrap();
    assert_eq!(
        skip_outcome,
        CsvImportOutcome {
            added: 1,
            updated: 0,
            skipped_conflicts: 2,
            skipped_invalid: 2,
        }
    );
    let a_page = Url::parse("https://a.example/").unwrap();
    let a_saved = vault.for_page(&a_page).unwrap();
    assert_eq!(vault.password(&a_saved[0]).unwrap().expose(), "original-pw");

    let b_page = Url::parse("https://b.example:8443/").unwrap();
    let b_saved = vault.for_page(&b_page).unwrap();
    assert_eq!(b_saved.len(), 1);
    assert_eq!(b_saved[0].username, "user,with\"quote");
    assert_eq!(
        vault.password(&b_saved[0]).unwrap().expose(),
        "line1\nline2\"quoted\r\n🔐"
    );

    let overwrite_outcome = vault
        .import_csv(csv.as_bytes(), CsvConflictPolicy::Overwrite)
        .unwrap();
    assert_eq!(
        overwrite_outcome,
        CsvImportOutcome {
            added: 0,
            updated: 3,
            skipped_conflicts: 0,
            skipped_invalid: 2,
        }
    );
    let a_saved = vault.for_page(&a_page).unwrap();
    assert_eq!(vault.password(&a_saved[0]).unwrap().expose(), "updated-pw");
    let b_saved = vault.for_page(&b_page).unwrap();
    assert_eq!(vault.password(&b_saved[0]).unwrap().expose(), "final-pw");
}

#[test]
fn import_csv_handles_intra_file_duplicates_short_rows_and_bounds() {
    use super::{CsvConflictPolicy, CsvImportError, CsvImportOutcome, CsvImportPreview};
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [0x7b; 32]);

    let csv = concat!(
        "url,password,username\n",
        "https://short.example,only-pw\n",
        "https://explicit-empty.example,ok-pw,\n",
        "https://dup.example,first-pw,alice\n",
        "https://dup.example,second-pw,alice\n",
    );

    let preview = vault.preview_csv_import(csv.as_bytes()).unwrap();
    assert_eq!(
        preview,
        CsvImportPreview {
            total_rows: 3,
            new_count: 2,
            conflict_count: 1,
            skipped_invalid: 1,
        }
    );

    let overwrite_outcome = vault
        .import_csv(csv.as_bytes(), CsvConflictPolicy::Overwrite)
        .unwrap();
    assert_eq!(
        overwrite_outcome,
        CsvImportOutcome {
            added: 2,
            updated: 1,
            skipped_conflicts: 0,
            skipped_invalid: 1,
        }
    );
    assert!(vault
        .for_page(&Url::parse("https://short.example/").unwrap())
        .unwrap()
        .is_empty());
    let empty_user = vault
        .for_page(&Url::parse("https://explicit-empty.example/").unwrap())
        .unwrap();
    assert_eq!(empty_user.len(), 1);
    assert_eq!(empty_user[0].username, "");
    assert_eq!(vault.password(&empty_user[0]).unwrap().expose(), "ok-pw");
    let dup = vault
        .for_page(&Url::parse("https://dup.example/").unwrap())
        .unwrap();
    assert_eq!(dup.len(), 1);
    assert_eq!(vault.password(&dup[0]).unwrap().expose(), "second-pw");

    let too_many_cols = ",".repeat(super::csv::MAX_CSV_IMPORT_COLUMNS + 1);
    assert_eq!(
        vault.preview_csv_import(too_many_cols.as_bytes()),
        Err(CsvImportError::TooManyColumns { line: 1 })
    );

    let mut too_many_rows = String::from("url,username,password\n");
    for _ in 0..=super::csv::MAX_CSV_IMPORT_ROWS {
        too_many_rows.push_str("https://a.test,u,p\n");
    }
    assert_eq!(
        vault.preview_csv_import(too_many_rows.as_bytes()),
        Err(CsvImportError::TooManyRows)
    );
}

#[test]
fn import_csv_supports_firefox_and_bitwarden_headers_and_rejects_malformed() {
    use super::{CsvConflictPolicy, CsvImportError};
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [0x7a; 32]);

    let firefox_csv = "url,username,password,httpRealm,formActionOrigin,guid\nhttps://ff.example,ffuser,ffpass,,,guid1\n";
    let res = vault
        .import_csv(firefox_csv.as_bytes(), CsvConflictPolicy::Skip)
        .unwrap();
    assert_eq!(res.added, 1);

    let bitwarden_csv =
        "name,login_uri,login_username,login_password\nBW,bw.example,bwuser,bwpass\n";
    let res = vault
        .import_csv(bitwarden_csv.as_bytes(), CsvConflictPolicy::Skip)
        .unwrap();
    assert_eq!(res.added, 1);

    assert_eq!(
        vault.preview_csv_import(b""),
        Err(CsvImportError::EmptyFile)
    );
    assert_eq!(
        vault.preview_csv_import(b"foo,bar\n1,2\n"),
        Err(CsvImportError::MissingColumns)
    );
    assert_eq!(
        vault.preview_csv_import(b"url,username,password\n\"unclosed,u,p"),
        Err(CsvImportError::MalformedCsv { line: 2 })
    );
    assert_eq!(
        vault.preview_csv_import(b"url,username,password\n\"ok\"bad,u,p\n"),
        Err(CsvImportError::MalformedCsv { line: 2 })
    );
}

#[test]
fn touch_used_updates_ordering_without_advancing_hlc_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [0x88; 32]);
    let page = Url::parse("https://order.test/").unwrap();
    let wakes = Arc::new(AtomicUsize::new(0));
    {
        let wakes = wakes.clone();
        vault.set_wake(Arc::new(move || {
            wakes.fetch_add(1, Ordering::SeqCst);
        }));
    }

    let first = vault
        .add(Login {
            last_used: 10,
            ..login(page.as_str(), "alice", "pw1")
        })
        .unwrap();
    let second = vault
        .add(Login {
            last_used: 20,
            ..login(page.as_str(), "bob", "pw2")
        })
        .unwrap();
    let _ = vault.take_changed();
    let wakes_before = wakes.load(Ordering::SeqCst);

    let read_stamps = || -> ((i64, u32, String), (i64, u32)) {
        vault.with_db(|db| {
            let item: (i64, u32, String) = db
                .query_row(
                    "SELECT stamp_ms, stamp_n, stamp_dev FROM items WHERE id=?1",
                    [first.value()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            let clock: (i64, u32) = db
                .query_row(
                    "SELECT hlc_ms, hlc_n FROM clock WHERE singleton=1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            (item, clock)
        })
    };
    let before = read_stamps();
    assert_eq!(
        vault.for_page(&page).unwrap()[0].id,
        second,
        "bob starts more recent"
    );

    vault.touch_used(first, 500).unwrap();
    assert_eq!(vault.for_page(&page).unwrap()[0].id, first);
    assert_eq!(read_stamps(), before);
    assert!(!vault.take_changed());
    assert_eq!(wakes.load(Ordering::SeqCst), wakes_before);
}

#[test]
fn upserts_lookup_and_binding() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [42; 32]);
    let page = Url::parse("https://example.test/path").unwrap();
    for _ in 0..2 {
        vault
            .upsert_imported("chrome:one", &[login(page.as_str(), "alice", "fake-one")])
            .unwrap();
    }
    let offered = vault.for_page(&page).unwrap();
    assert_eq!(offered.len(), 1);
    assert!(!format!("{:?}", offered[0]).contains("fake-one"));
    assert!(vault.password(&offered[0]).unwrap().expose() == "fake-one");
    vault
        .upsert_imported(
            "chrome:other",
            &[login(page.as_str(), "alice", "other-fake")],
        )
        .unwrap();
    vault
        .upsert_imported(
            "chrome:one",
            &[login(page.as_str(), "alice", "changed-fake")],
        )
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
        .upsert_imported(
            "chrome:one",
            &[login("https://other.test", "alice", "site-fake")],
        )
        .unwrap();
    let other = vault
        .for_page(&Url::parse("https://other.test").unwrap())
        .unwrap()
        .remove(0);
    vault.with_db(|db| {
        db.execute(
            "UPDATE items SET sealed=(SELECT sealed FROM items WHERE id=?1) WHERE id=?2",
            params![offered[0].id.value(), other.id.value()],
        )
        .unwrap();
    });
    assert!(matches!(vault.password(&other), Err(LoginsError::Corrupt)));
    vault.with_db(|db| {
        db.execute(
            "UPDATE items SET origin='https://third.test' WHERE id=?1",
            [offered[0].id.value()],
        )
        .unwrap();
    });
    assert!(matches!(
        vault.password(&offered[0]),
        Err(LoginsError::Corrupt)
    ));
    assert!(!format!("{:?}", login(page.as_str(), "alice", "fake-one")).contains("fake-one"));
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
    let locked = Logins::open_with(
        dir.path(),
        Box::new(FailingStore(Arc::new(AtomicUsize::new(0)))),
    )
    .unwrap();
    assert_eq!(locked.for_page(&page).unwrap().len(), 1);
}

#[test]
fn a_saved_login_stands_in_for_its_imported_copy() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [7; 32]);
    let page = Url::parse("https://example.test/").unwrap();
    vault
        .upsert_imported(
            "chrome:one",
            &[
                login(page.as_str(), "alice", "old-fake"),
                login(page.as_str(), "bob", "bob-fake"),
            ],
        )
        .unwrap();
    let provider: &dyn LoginProvider = &vault;
    let save = |login: Login| {
        let saved = Rc::new(Cell::new(false));
        let done = saved.clone();
        provider.save(
            login,
            Box::new(move |reply| done.set(matches!(reply, Ok(Reply::Ready(()))))),
        );
        assert!(saved.get(), "the vault answers at once");
    };
    let mut changed = login(page.as_str(), "alice", "new-fake");
    changed.last_used = 9;
    save(changed);
    let found = Rc::new(RefCell::new(Vec::new()));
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
    save(login(page.as_str(), "alice", "newer-fake"));
    vault
        .upsert_imported("chrome:one", &[login(page.as_str(), "alice", "old-fake")])
        .unwrap();
    let offered = vault.for_page(&page).unwrap();
    assert_eq!(offered.len(), 2);
    let alice = offered.iter().find(|l| l.username == "alice").unwrap();
    assert!(vault.password(alice).unwrap().expose() == "newer-fake");
}

#[test]
fn mismatched_key_is_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Logins::with_key(dir.path(), [1; 32]);
    vault
        .upsert_imported("chrome", &[login("https://example.test", "alice", "fake")])
        .unwrap();
    drop(vault);
    let wrong = Logins::with_key(dir.path(), [2; 32]);
    assert_eq!(
        wrong.upsert_imported("chrome", &[login("https://example.test", "alice", "fake")]),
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
    let dir = tempfile::tempdir().unwrap();
    let page = Url::parse("https://example.test/").unwrap();
    let vault = Logins::open_with(
        dir.path(),
        Box::new(FileSecret::new(dir.path(), Purpose::Logins)),
    )
    .unwrap();
    vault
        .upsert_imported("chrome", &[login(page.as_str(), "alice", "persisted-fake")])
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

    let lost = Logins::open_with(
        dir.path(),
        Box::new(FileSecret::new(dir.path(), Purpose::Logins)),
    )
    .unwrap();
    assert_eq!(
        lost.upsert_imported("chrome", &[login(page.as_str(), "alice", "new-fake")]),
        Err(LoginsError::KeyLost)
    );
    assert_eq!(file.load().unwrap(), None);
}

#[test]
fn unavailable_secret_store_never_overwrites_existing_vault() {
    struct UnavailableStore(Arc<AtomicUsize>);
    impl SecretStore for UnavailableStore {
        fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
            Err(SecretError::Unavailable("locked".into()))
        }
        fn save(&self, _: &[u8]) -> Result<(), SecretError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn clear(&self) -> Result<(), SecretError> {
            Ok(())
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let seeded = Logins::with_key(dir.path(), [5; 32]);
    seeded
        .upsert_imported("chrome", &[login("https://example.test", "alice", "fake")])
        .unwrap();
    drop(seeded);

    let saves = Arc::new(AtomicUsize::new(0));
    let locked = Logins::open_with(dir.path(), Box::new(UnavailableStore(saves.clone()))).unwrap();
    assert_eq!(
        locked.upsert_imported("chrome", &[login("https://example.test", "alice", "fake")]),
        Err(LoginsError::KeyringUnavailable)
    );
    assert_eq!(saves.load(Ordering::SeqCst), 0);
}

struct StubProvider {
    entries: Vec<(SavedLogin, String)>,
}

impl LoginProvider for StubProvider {
    fn name(&self) -> String {
        VAULT_NAME.into()
    }

    fn for_page(&self, _page: &Url, done: super::Done<Vec<SavedLogin>>) {
        let items = self.entries.iter().map(|(s, _)| s.clone()).collect();
        done(Ok(Reply::Ready(items)));
    }

    fn password(&self, login: &SavedLogin) -> anyhow::Result<Secret> {
        self.entries
            .iter()
            .find(|(s, _)| s.id == login.id)
            .map(|(_, pw)| Secret::new(pw.clone()))
            .ok_or_else(|| anyhow::anyhow!("missing"))
    }

    fn save(&self, _login: Login, done: super::Done<()>) {
        done(Ok(Reply::Ready(())));
    }
}

#[test]
fn save_watch_patience_refusal_and_script_closed() {
    let start = Instant::now();
    let mut watch = SaveWatch::default();
    assert!(watch.fields(false, start).is_none());

    watch.sent(login("https://example.test", "alice", "pw"), start);
    assert!(watch.fields(true, start).is_none());
    assert!(watch.fields(false, start).is_some());
    assert!(watch.fields(false, start).is_none());

    watch.sent(login("https://example.test", "alice", "pw"), start);
    watch.new_document();
    assert!(watch.fields(true, start).is_none());
    assert!(watch.fields(false, start).is_none());

    watch.sent(login("https://example.test", "alice", "pw"), start);
    assert!(watch
        .fields(false, start + PATIENCE + Duration::from_secs(1))
        .is_none());
    watch.sent(login("https://example.test", "alice", "pw"), start);
    assert!(watch.fields(false, start + PATIENCE).is_some());

    watch.sent(login("https://oauth.test", "alice", "pw"), start);
    assert!(watch.script_closed(start + PATIENCE).is_some());
    assert!(watch.script_closed(start + PATIENCE).is_none());

    watch.sent(login("https://oauth.test", "alice", "pw"), start);
    assert!(watch
        .script_closed(start + PATIENCE + Duration::from_secs(1))
        .is_none());
}

#[test]
fn autofill_offer_stale_ticket_and_locked_flow() {
    let start = Instant::now();
    let page = Url::parse("https://example.test/login").unwrap();
    let saved = SavedLogin {
        id: LoginId::new(1),
        origin: origin("https://example.test"),
        username: "alice".into(),
    };
    let provider = StubProvider {
        entries: vec![(saved.clone(), "pw".into())],
    };

    let mut af = Autofill::new("Bitwarden".into());
    let steps = af.seen(
        Seen::Fields {
            page: page.clone(),
            username: true,
            password: true,
            asks: true,
        },
        start,
    );
    let [Step::LookUp {
        ticket: t1,
        page: p1,
    }] = steps.as_slice()
    else {
        panic!("expected first lookup: {steps:?}");
    };
    assert_eq!(p1, &page);

    let steps = af.seen(
        Seen::Fields {
            page: page.clone(),
            username: true,
            password: true,
            asks: true,
        },
        start,
    );
    let [Step::LookUp { ticket: t2, .. }] = steps.as_slice() else {
        panic!("expected second lookup: {steps:?}");
    };
    assert_ne!(t1, t2);

    assert!(af
        .looked(
            *t1,
            Looked {
                accounts: Ok(Reply::Ready(vec![saved.clone()])),
                saves_allowed: true,
            },
            &provider,
            start,
        )
        .is_empty());

    let locked_steps = af.looked(
        *t2,
        Looked {
            accounts: Ok(Reply::Locked),
            saves_allowed: true,
        },
        &provider,
        start,
    );
    assert_eq!(locked_steps, vec![Step::Locked(Some("Bitwarden".into()))]);

    let relookup = af.provider_changed(VAULT_NAME.into());
    assert!(relookup.contains(&Step::Locked(None)));
    let t3 = relookup
        .iter()
        .find_map(|s| match s {
            Step::LookUp { ticket, .. } => Some(*ticket),
            _ => None,
        })
        .unwrap();

    let ready_steps = af.looked(
        t3,
        Looked {
            accounts: Ok(Reply::Ready(vec![saved.clone()])),
            saves_allowed: true,
        },
        &provider,
        start,
    );
    let [Step::Offer { offer, usernames }] = ready_steps.as_slice() else {
        panic!("expected offer: {ready_steps:?}");
    };
    assert_eq!(usernames, &vec!["alice".to_owned()]);
    assert_eq!(af.pick(*offer, 0), Some(saved));
    assert_eq!(af.pick(*offer + 1, 0), None);
}

#[test]
fn autofill_save_offer_expiry_never_and_script_closed_handoff() {
    let start = Instant::now();
    let page = Url::parse("https://shop.test/account").unwrap();
    let provider = StubProvider { entries: vec![] };

    let mut af = Autofill::new(VAULT_NAME.into());
    assert!(af
        .seen(
            Seen::Sent(login("https://shop.test", "alice", "new-pw")),
            start
        )
        .is_empty());
    let steps = af.seen(
        Seen::Fields {
            page: page.clone(),
            username: false,
            password: false,
            asks: false,
        },
        start + Duration::from_secs(2),
    );
    let [Step::LookUp { ticket, .. }] = steps.as_slice() else {
        panic!("expected save lookup: {steps:?}");
    };

    assert!(af
        .looked(
            *ticket,
            Looked {
                accounts: Ok(Reply::Ready(vec![])),
                saves_allowed: false,
            },
            &provider,
            start + Duration::from_secs(2),
        )
        .is_empty());

    let mut popup = Autofill::new(VAULT_NAME.into());
    popup.seen(
        Seen::Sent(login("https://sso.test", "alice", "sso-pw")),
        start,
    );
    let handed_off = popup
        .script_closed(start + Duration::from_secs(3))
        .expect("popup yields pending login on script close");
    let main_steps = af.consider_save(handed_off);
    let [Step::LookUp {
        ticket: handoff_ticket,
        ..
    }] = main_steps.as_slice()
    else {
        panic!("expected handoff lookup: {main_steps:?}");
    };
    let ask_time = start + Duration::from_secs(3);
    let ask_steps = af.looked(
        *handoff_ticket,
        Looked {
            accounts: Ok(Reply::Ready(vec![])),
            saves_allowed: true,
        },
        &provider,
        ask_time,
    );
    let [Step::AskSave(Some(offer))] = ask_steps.as_slice() else {
        panic!("expected save offer: {ask_steps:?}");
    };
    assert_eq!(offer.site, "sso.test");
    assert_eq!(offer.username, "alice");
    assert!(!offer.update);
    assert_eq!(af.deadline(), Some(ask_time + OFFER_LIFE));

    assert!(af
        .sweep(ask_time + OFFER_LIFE - Duration::from_secs(1))
        .is_empty());
    assert_eq!(af.sweep(ask_time + OFFER_LIFE), vec![Step::AskSave(None)]);
    assert_eq!(af.deadline(), None);

    let mut late_popup = Autofill::new(VAULT_NAME.into());
    late_popup.seen(
        Seen::Sent(login("https://sso.test", "bob", "late-pw")),
        start,
    );
    let late_steps = late_popup.seen(
        Seen::Fields {
            page: Url::parse("https://sso.test/callback").unwrap(),
            username: false,
            password: false,
            asks: false,
        },
        start + Duration::from_secs(1),
    );
    let [Step::LookUp {
        ticket: late_ticket,
        ..
    }] = late_steps.as_slice()
    else {
        panic!("expected save lookup: {late_steps:?}");
    };
    let late_ask = late_popup.looked(
        *late_ticket,
        Looked {
            accounts: Ok(Reply::Ready(vec![])),
            saves_allowed: true,
        },
        &provider,
        start + Duration::from_secs(2),
    );
    assert!(matches!(late_ask.as_slice(), [Step::AskSave(Some(_))]));
    let late_handoff = late_popup
        .script_closed(start + Duration::from_secs(3))
        .expect("popup hands off unanswered save offer on script close");
    assert_eq!(late_handoff.username, "bob");
    assert_eq!(late_handoff.password.expose(), "late-pw");

    let steps = af.seen(
        Seen::Sent(login("https://never.test", "bob", "pw")),
        ask_time,
    );
    assert!(steps.is_empty());
    let steps = af.seen(Seen::ScriptClosed, ask_time + Duration::from_secs(1));
    let [Step::LookUp {
        ticket: never_ticket,
        ..
    }] = steps.as_slice()
    else {
        panic!("expected script-closed lookup: {steps:?}");
    };
    let never_steps = af.looked(
        *never_ticket,
        Looked {
            accounts: Ok(Reply::Ready(vec![])),
            saves_allowed: true,
        },
        &provider,
        ask_time + Duration::from_secs(1),
    );
    let [Step::AskSave(Some(never_offer))] = never_steps.as_slice() else {
        panic!("expected save offer");
    };
    let (settled, follow) = af.answer(never_offer.id, Answer::Never);
    assert!(matches!(settled, Settled::Never(o) if o == origin("https://never.test")));
    assert_eq!(follow, vec![Step::AskSave(None)]);
}

#[test]
fn autofill_concurrent_offer_and_save_lookups_and_answers() {
    let start = Instant::now();
    let page = Url::parse("https://app.test/home").unwrap();
    let existing = SavedLogin {
        id: LoginId::new(9),
        origin: origin("https://app.test"),
        username: "alice".into(),
    };
    let provider = StubProvider {
        entries: vec![(existing.clone(), "old-pw".into())],
    };

    let mut af = Autofill::new(VAULT_NAME.into());
    af.seen(
        Seen::Sent(login("https://app.test", "", "rotated-pw")),
        start,
    );
    let steps = af.seen(
        Seen::Fields {
            page: page.clone(),
            username: true,
            password: false,
            asks: false,
        },
        start + Duration::from_secs(1),
    );
    let [Step::LookUp {
        ticket: offer_ticket,
        ..
    }, Step::LookUp {
        ticket: save_ticket,
        ..
    }] = steps.as_slice()
    else {
        panic!("expected both offer and save lookups: {steps:?}");
    };

    let offer_steps = af.looked(
        *offer_ticket,
        Looked {
            accounts: Ok(Reply::Ready(vec![existing.clone()])),
            saves_allowed: true,
        },
        &provider,
        start + Duration::from_secs(1),
    );
    assert!(matches!(
        offer_steps.as_slice(),
        [Step::Offer { usernames, .. }] if usernames == &vec!["alice".to_owned()]
    ));

    let save_steps = af.looked(
        *save_ticket,
        Looked {
            accounts: Ok(Reply::Ready(vec![existing])),
            saves_allowed: true,
        },
        &provider,
        start + Duration::from_secs(1),
    );
    let [Step::AskSave(Some(offer))] = save_steps.as_slice() else {
        panic!("expected update offer: {save_steps:?}");
    };
    assert!(offer.update);
    assert_eq!(offer.username, "alice");

    let (settled, follow) = af.answer(offer.id, Answer::Save);
    let Settled::Save(saved_login) = settled else {
        panic!("expected Settled::Save, got {settled:?}");
    };
    assert_eq!(saved_login.username, "alice");
    assert_eq!(saved_login.password.expose(), "rotated-pw");
    assert_eq!(follow, vec![Step::AskSave(None)]);

    let (noop, no_steps) = af.answer(offer.id, Answer::NotNow);
    assert!(matches!(noop, Settled::Nothing));
    assert!(no_steps.is_empty());
}

#[test]
fn autofill_refresh_requeries_current_page_without_clearing_save_offer() {
    let start = Instant::now();
    let page = Url::parse("https://app.test/login").unwrap();
    let origin = WebOrigin::of(&page).unwrap();
    let first = SavedLogin {
        id: LoginId::new(1),
        origin: origin.clone(),
        username: "alice".into(),
    };
    let synced = SavedLogin {
        id: LoginId::new(2),
        origin,
        username: "bob".into(),
    };
    let provider = StubProvider {
        entries: vec![
            (first.clone(), "pw-1".into()),
            (synced.clone(), "pw-2".into()),
        ],
    };

    let mut af = Autofill::new(VAULT_NAME.into());
    assert!(af.refresh().is_empty());

    let steps = af.seen(
        Seen::Fields {
            page: page.clone(),
            username: true,
            password: true,
            asks: true,
        },
        start,
    );
    let [Step::LookUp { ticket, .. }] = steps.as_slice() else {
        panic!("expected initial lookup: {steps:?}");
    };
    let _ = af.looked(
        *ticket,
        Looked {
            accounts: Ok(Reply::Ready(vec![first.clone()])),
            saves_allowed: true,
        },
        &provider,
        start,
    );

    let save_steps = af.consider_save(login("https://other.test", "carol", "pw-3"));
    let [Step::LookUp {
        ticket: save_ticket,
        ..
    }] = save_steps.as_slice()
    else {
        panic!("expected save lookup: {save_steps:?}");
    };
    let ask_steps = af.looked(
        *save_ticket,
        Looked {
            accounts: Ok(Reply::Ready(Vec::new())),
            saves_allowed: true,
        },
        &provider,
        start,
    );
    let [Step::AskSave(Some(save_offer))] = ask_steps.as_slice() else {
        panic!("expected active save offer: {ask_steps:?}");
    };

    let refresh_steps = af.refresh();
    let [Step::LookUp {
        ticket: refresh_ticket,
        page: refresh_page,
    }] = refresh_steps.as_slice()
    else {
        panic!("expected refresh lookup: {refresh_steps:?}");
    };
    assert_eq!(refresh_page, &page);

    let offer_steps = af.looked(
        *refresh_ticket,
        Looked {
            accounts: Ok(Reply::Ready(vec![first, synced])),
            saves_allowed: true,
        },
        &provider,
        start,
    );
    assert!(matches!(
        offer_steps.as_slice(),
        [Step::Offer { usernames, .. }]
            if usernames == &vec!["alice".to_owned(), "bob".to_owned()]
    ));

    let (settled, _) = af.answer(save_offer.id, Answer::Save);
    assert!(matches!(settled, Settled::Save(login) if login.username == "carol"));
}

#[cfg(feature = "sync")]
mod sync_exchange_tests {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    use zeroize::Zeroizing;

    use super::*;
    use crate::{
        browser::{
            ledger::{SealedId, SealedRow, SealedValue, Stamp},
            DeviceId,
        },
        logins::{
            exchange::{from_plain, judge, to_plain, Hold, LoginsKey, Plain, Record, Tag, Verdict},
            rank::ItemUid,
        },
        secrets::{FileSecret, Purpose, SecretError, SecretStore},
    };

    fn stamp(ms: i64, n: u32, dev_byte: u128) -> Stamp {
        Stamp {
            ms,
            n,
            device: DeviceId(ulid::Ulid::from(dev_byte)),
            cut: false,
        }
    }

    #[test]
    fn judge_covers_all_twelve_rows() {
        let ours = Tag {
            account_tag: 0xaaaa_bbbb,
            epoch: 2,
        };
        let other_acct = Tag {
            account_tag: 0x1111_2222,
            epoch: 2,
        };
        let newer_epoch = Tag {
            account_tag: 0xaaaa_bbbb,
            epoch: 3,
        };
        let older_epoch = Tag {
            account_tag: 0xaaaa_bbbb,
            epoch: 1,
        };
        let s_low = stamp(100, 0, 1);
        let s_mid = stamp(200, 0, 1);
        let s_high = stamp(300, 0, 1);

        assert_eq!(
            judge(None, Some((s_mid, other_acct)), &ours),
            Verdict::Forget
        );
        assert_eq!(
            judge(None, Some((s_mid, newer_epoch)), &ours),
            Verdict::Hold(Hold::NewerEpoch)
        );
        assert_eq!(
            judge(None, Some((s_mid, older_epoch)), &ours),
            Verdict::Hold(Hold::Stale)
        );
        assert_eq!(judge(None, Some((s_mid, ours)), &ours), Verdict::Absorb);

        assert_eq!(judge(Some(s_mid), None, &ours), Verdict::Put);
        assert_eq!(
            judge(Some(s_mid), Some((s_high, other_acct)), &ours),
            Verdict::Put
        );
        assert_eq!(
            judge(Some(s_mid), Some((s_low, newer_epoch)), &ours),
            Verdict::Hold(Hold::NewerEpoch)
        );
        assert_eq!(
            judge(Some(s_mid), Some((s_mid, newer_epoch)), &ours),
            Verdict::Hold(Hold::NewerEpoch)
        );
        assert_eq!(
            judge(Some(s_mid), Some((s_high, newer_epoch)), &ours),
            Verdict::Hold(Hold::NewerEpoch)
        );
        assert_eq!(
            judge(Some(s_mid), Some((s_high, ours)), &ours),
            Verdict::Absorb
        );
        assert_eq!(
            judge(Some(s_mid), Some((s_high, older_epoch)), &ours),
            Verdict::Hold(Hold::Stale)
        );
        assert_eq!(judge(Some(s_mid), Some((s_low, ours)), &ours), Verdict::Put);
        assert_eq!(
            judge(Some(s_mid), Some((s_low, older_epoch)), &ours),
            Verdict::Put
        );
        assert_eq!(
            judge(Some(s_mid), Some((s_mid, older_epoch)), &ours),
            Verdict::Put
        );
        assert_eq!(
            judge(Some(s_mid), Some((s_mid, ours)), &ours),
            Verdict::Agree
        );
    }

    #[test]
    fn seal_binds_stamp_uid_account_and_epoch_in_aad() {
        let key = LoginsKey::new([0x42; 16], 1, Zeroizing::new([0x99; 32]));
        assert_eq!(format!("{key:?}"), "LoginsKey(..)");

        let uid = ItemUid([0x11; 16]);
        let st = stamp(1_700_000_000_000, 4, 7);
        let plain = b"{\"v\":1,\"kind\":\"never\",\"o\":\"https://example.test\",\"made\":1}";
        let sealed = key.seal(uid, st, plain).unwrap();
        assert_eq!(key.open(uid, st, &sealed).unwrap().as_slice(), plain);

        assert_eq!(
            key.open(uid, stamp(1_700_000_000_001, 4, 7), &sealed),
            Err(LoginsError::Corrupt)
        );
        assert_eq!(
            key.open(uid, stamp(1_700_000_000_000, 5, 7), &sealed),
            Err(LoginsError::Corrupt)
        );
        assert_eq!(
            key.open(uid, stamp(1_700_000_000_000, 4, 8), &sealed),
            Err(LoginsError::Corrupt)
        );
        assert_eq!(
            key.open(ItemUid([0x12; 16]), st, &sealed),
            Err(LoginsError::Corrupt)
        );

        let wrong_epoch = LoginsKey::new([0x42; 16], 2, Zeroizing::new([0x99; 32]));
        assert_eq!(
            wrong_epoch.open(uid, st, &sealed),
            Err(LoginsError::Corrupt)
        );
        let wrong_account = LoginsKey::new([0x43; 16], 1, Zeroizing::new([0x99; 32]));
        assert_eq!(
            wrong_account.open(uid, st, &sealed),
            Err(LoginsError::Corrupt)
        );

        let mut tampered_ct = sealed.ciphertext_b64().as_bytes().to_vec();
        let last = tampered_ct.len() - 1;
        tampered_ct[last] = if tampered_ct[last] == b'A' {
            b'B'
        } else {
            b'A'
        };
        let tampered = SealedValue::from_sealed_parts(
            key.tag().account_tag,
            key.tag().epoch,
            std::str::from_utf8(&tampered_ct).unwrap(),
        )
        .unwrap();
        assert_eq!(key.open(uid, st, &tampered), Err(LoginsError::Corrupt));
    }

    #[test]
    fn plain_wire_format_omits_last_used_and_tombstone_password_and_holds_too_new() {
        let live = Record::Login {
            origin: origin("https://example.test"),
            username: "alice".into(),
            password: Some(Secret::new("hunter2".into())),
            made_ms: 1234,
            gone_ms: None,
        };
        let live_json = to_plain(&live).unwrap();
        let live_text = std::str::from_utf8(&live_json).unwrap();
        assert!(!live_text.contains("last_used"));
        assert!(!live_text.contains("\"gone\""));
        assert_eq!(from_plain(&live_json).unwrap(), Plain::Read(live));

        let tomb = Record::Login {
            origin: origin("https://example.test"),
            username: "alice".into(),
            password: Some(Secret::new("must-not-serialize".into())),
            made_ms: 1234,
            gone_ms: Some(5678),
        };
        let tomb_json = to_plain(&tomb).unwrap();
        let tomb_text = std::str::from_utf8(&tomb_json).unwrap();
        assert!(!tomb_text.contains("must-not-serialize"));
        assert!(!tomb_text.contains("\"p\""));
        assert!(tomb_text.contains("\"o\":\"https://example.test\""));
        assert!(tomb_text.contains("\"u\":\"alice\""));
        assert_eq!(
            from_plain(&tomb_json).unwrap(),
            Plain::Read(Record::Login {
                origin: origin("https://example.test"),
                username: "alice".into(),
                password: None,
                made_ms: 1234,
                gone_ms: Some(5678),
            })
        );

        let never_live = Record::Never {
            origin: origin("https://bank.test"),
            made_ms: 42,
            gone_ms: None,
        };
        let never_json = to_plain(&never_live).unwrap();
        assert!(!std::str::from_utf8(&never_json).unwrap().contains("gone"));
        assert_eq!(from_plain(&never_json).unwrap(), Plain::Read(never_live));

        let future = br#"{"v":2,"kind":"passkey","extra":{"nested":true}}"#;
        assert_eq!(from_plain(future).unwrap(), Plain::TooNew);

        let zero_ver = br#"{"v":0,"kind":"never","o":"https://bank.test","made":1}"#;
        assert_eq!(from_plain(zero_ver), Err(LoginsError::Corrupt));
    }

    #[test]
    fn reconcile_holds_too_new_and_corrupt_and_keeps_chrome_imports_local() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Logins::with_key(dir.path(), [0x55; 32]);
        vault
            .upsert_imported(
                "chrome:Default",
                &[login("https://imported.test", "local-only", "local-pw")],
            )
            .unwrap();
        vault
            .keep(login("https://synced.test", "alice", "sync-pw"))
            .unwrap();

        let key = LoginsKey::new([0x33; 16], 1, Zeroizing::new([0x77; 32]));
        let st = stamp(5_000, 0, 99);
        let too_new_uid = ItemUid([0xaa; 16]);
        let too_new_row = SealedRow {
            id: SealedId(too_new_uid.0),
            stamp: st,
            value: key
                .seal(too_new_uid, st, br#"{"v":9,"future":"payload"}"#)
                .unwrap(),
        };
        let corrupt_uid = ItemUid([0xbb; 16]);
        let corrupt_row = SealedRow {
            id: SealedId(corrupt_uid.0),
            stamp: st,
            value: SealedValue::from_sealed_parts(
                key.tag().account_tag,
                key.tag().epoch,
                &"A".repeat(64),
            )
            .unwrap(),
        };

        let ex = vault
            .reconcile(&key, &[too_new_row.clone(), corrupt_row.clone()])
            .unwrap();
        assert_eq!(
            ex.put.len(),
            1,
            "only Canopy login is put, never Chrome import"
        );
        assert!(ex.forget.is_empty());
        assert!(!ex.absorbed);
        assert_eq!(vault.summary().unwrap().held, 2);
        assert_ne!(ex.put[0].id, too_new_row.id);
        assert_ne!(ex.put[0].id, corrupt_row.id);
    }

    #[test]
    fn reconcile_with_locked_keyring_changes_nothing() {
        struct ToggleStore {
            inner: FileSecret,
            locked: Arc<AtomicBool>,
        }

        impl SecretStore for ToggleStore {
            fn load(&self) -> std::result::Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
                if self.locked.load(Ordering::SeqCst) {
                    return Err(SecretError::Unavailable("locked".into()));
                }
                self.inner.load()
            }

            fn save(&self, value: &[u8]) -> std::result::Result<(), SecretError> {
                if self.locked.load(Ordering::SeqCst) {
                    return Err(SecretError::Unavailable("locked".into()));
                }
                self.inner.save(value)
            }

            fn clear(&self) -> std::result::Result<(), SecretError> {
                self.inner.clear()
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let locked = Arc::new(AtomicBool::new(false));
        let seeded = Logins::open_with(
            dir.path(),
            Box::new(ToggleStore {
                inner: FileSecret::new(dir.path(), Purpose::Logins),
                locked: Arc::clone(&locked),
            }),
        )
        .unwrap();
        seeded
            .keep(login("https://existing.test", "alice", "pw1"))
            .unwrap();
        drop(seeded);

        locked.store(true, Ordering::SeqCst);
        let vault = Logins::open_with(
            dir.path(),
            Box::new(ToggleStore {
                inner: FileSecret::new(dir.path(), Purpose::Logins),
                locked: Arc::clone(&locked),
            }),
        )
        .unwrap();
        let before = vault.summary().unwrap();

        let key = LoginsKey::new([0x21; 16], 1, Zeroizing::new([0x88; 32]));
        let remote_never_uid = ItemUid([0xcc; 16]);
        let st = stamp(9_000, 0, 77);
        let remote_never = SealedRow {
            id: SealedId(remote_never_uid.0),
            stamp: st,
            value: key
                .seal(
                    remote_never_uid,
                    st,
                    &to_plain(&Record::Never {
                        origin: origin("https://blocked.test"),
                        made_ms: 9_000,
                        gone_ms: None,
                    })
                    .unwrap(),
                )
                .unwrap(),
        };

        assert_eq!(
            vault.reconcile(&key, &[remote_never]),
            Err(LoginsError::KeyringUnavailable)
        );
        assert_eq!(vault.summary().unwrap(), before);
        assert!(vault
            .saves_allowed(&origin("https://blocked.test"))
            .unwrap());
    }
}

#[cfg(feature = "desktop-profile")]
#[test]
fn desktop_import_reencrypts_without_syncing_or_overwriting() {
    let old = tempfile::tempdir().unwrap();
    let new = tempfile::tempdir().unwrap();
    let keys = || FileSecret::new(old.path(), Purpose::Logins);
    let source = Logins::open_with(old.path(), Box::new(keys())).unwrap();
    let dest = Logins::open_with(
        new.path(),
        Box::new(FileSecret::new(new.path(), Purpose::Logins)),
    )
    .unwrap();
    let site = "https://local.test";
    source
        .upsert_imported(
            "fixture",
            &[login(site, "a", "sample"), login(site, "b", "older")],
        )
        .unwrap();
    source.keep(login(site, "c", "saved")).unwrap();
    dest.keep(login(site, "b", "newer")).unwrap();
    dest.take_changed();
    assert!(dest
        .import_desktop_vault(old.path(), &FailingStore(Arc::default()))
        .is_err());
    assert_eq!(dest.entries("").unwrap().len(), 1);
    assert_eq!(dest.import_desktop_vault(old.path(), &keys()).unwrap(), 2);
    assert!(!dest.take_changed());
    let entries = dest.entries("").unwrap();
    assert_eq!(entries.len(), 3);
    for (entry, expected) in entries.iter().zip(["sample", "newer", "saved"]) {
        assert_eq!(dest.secret(entry.id).unwrap().expose(), expected);
    }
    dest.delete(entries[0].id).unwrap();
    assert_eq!(dest.import_desktop_vault(old.path(), &keys()).unwrap(), 0);
    assert_eq!(source.entries("").unwrap().len(), 3);
}
