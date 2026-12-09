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
