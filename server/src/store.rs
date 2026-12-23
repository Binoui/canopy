use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use canopy_sync_wire::{
    AccountView, DeviceView, KdfInfo, OwnHead, Rebound, RecoveryBegun, ResetBegun, Session,
    SignedUp, StreamItem, StreamsPage, ERROR_CODE_INVALID_CREDENTIALS, ERROR_CODE_PASSWORD_CHANGED,
};
use data_encoding::BASE64URL_NOPAD;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::config::SignupMode;
use crate::crypto::{ct_eq_32, generate_code, generate_token, sha256};
use crate::domain::{
    AccountId, AssetRequest, AuthContext, DeviceId, DeviceMetaBytes, DigestBytes, Email, ItemKind,
    ResetTokenPurpose, ValidatedKdf, WrappedKeyBytes,
};
use crate::error::ApiError;
use crate::SCHEMA;

pub const SCHEMA_VERSION: i32 = 3;
/// Fixed quota charge per row in `items` to bound durable row and B-tree index
/// overhead (account_id, device_id, seq, kind, epoch, 32-byte digest, stored_at,
/// record header, and primary-key index entry).
pub const ITEM_ROW_OVERHEAD_BYTES: u64 = 256;
/// Fixed quota charge per row in `devices` to bound durable row and B-tree
/// index overhead (account_id, id, timestamps, record header, and primary-key
/// index entry), including retired devices that retain streams.
pub const DEVICE_ROW_OVERHEAD_BYTES: u64 = 128;
pub const RESET_TOKEN_TTL_SECS: i64 = 600;
pub const RESET_CODE_TTL_SECS: i64 = 3600;
pub const WIPED_SESSION_TTL_SECS: i64 = 90 * 24 * 3600;
pub const STREAMS_PAGE_BUDGET_BYTES: usize = 4 * 1024 * 1024;
pub const STREAMS_PAGE_ITEM_LIMIT: usize = 256;
pub const STREAMS_PAGE_DIGEST_LIMIT: usize = 256;
pub const STREAMS_PAGE_DEVICE_LIMIT: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StreamsPageLimits {
    pub budget_bytes: usize,
    pub max_items: usize,
    pub max_digests: usize,
    pub max_devices: usize,
}

impl Default for StreamsPageLimits {
    fn default() -> Self {
        Self {
            budget_bytes: STREAMS_PAGE_BUDGET_BYTES,
            max_items: STREAMS_PAGE_ITEM_LIMIT,
            max_digests: STREAMS_PAGE_DIGEST_LIMIT,
            max_devices: STREAMS_PAGE_DEVICE_LIMIT,
        }
    }
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

pub struct CreateAccountInput {
    pub account_id: AccountId,
    pub email: Email,
    pub kdf: ValidatedKdf,
    pub auth_hash: String,
    pub wrapped_key: WrappedKeyBytes,
    pub device_id: DeviceId,
    pub invite_hash: Option<[u8; 32]>,
    pub signup_mode: SignupMode,
    pub quota_bytes: u64,
}

pub struct SignInLookup {
    pub account_id: String,
    pub auth_hash: String,
    pub cred_version: i64,
}

pub struct AccountAuthLookup {
    pub auth_hash: String,
    pub cred_version: i64,
}

pub struct RecoveryLookup {
    pub account_id: String,
    pub recovery_auth_hash: String,
    pub cred_version: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PutOutcome {
    Created,
    Duplicate,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountSummary {
    pub email: String,
    pub key_epoch: u32,
    pub used_bytes: u64,
    pub quota_bytes: u64,
    pub active_devices: u64,
    pub retired_devices: u64,
    pub created_at: i64,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                crate::create_private_dir(parent)?;
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            if !path.exists() {
                std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .mode(0o600)
                    .open(path)
                    .with_context(|| {
                        format!("Failed to pre-create SQLite database at {}", path.display())
                    })?;
            }
        }
        let mut conn = Connection::open(path)
            .with_context(|| format!("Failed to open SQLite database at {}", path.display()))?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;",
        )
        .context("Failed to configure SQLite pragmas")?;

        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .context("Failed to start schema initialization transaction")?;
        let user_version: i32 = tx
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .context("Failed to read SQLite schema version")?;
        match user_version {
            SCHEMA_VERSION => {}
            1 | 2 => {
                if user_version == 1 {
                    migrate_v1_to_v2(&tx)
                        .context("Failed to migrate sync server schema v1 -> v2")?;
                }
                tx.execute_batch(
                    "ALTER TABLE accounts ADD COLUMN asset_used_bytes INTEGER NOT NULL DEFAULT 0;",
                )
                .context("Failed to migrate sync server schema v2 -> v3")?;
            }
            0 => {
                let table_count: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM sqlite_master
                         WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
                        [],
                        |row| row.get(0),
                    )
                    .context("Failed to inspect existing SQLite tables")?;
                if table_count > 0 {
                    bail!(
                        "Unsupported unversioned sync database at {} (found user_version=0 with {table_count} existing table(s), expected {SCHEMA_VERSION})",
                        path.display()
                    );
                }
            }
            other => {
                bail!(
                    "Unsupported sync database schema version at {} (found user_version={other}, expected {SCHEMA_VERSION})",
                    path.display()
                );
            }
        }
        if user_version != SCHEMA_VERSION {
            tx.execute_batch(SCHEMA)
                .context("Failed to initialize sync server schema")?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)
                .context("Failed to record sync server schema version")?;
        }
        // A restart discards pending pairings. They never enter account backups.
        tx.execute_batch(
            "CREATE TEMP TABLE pairings (
                token_hash BLOB PRIMARY KEY,
                issuer BLOB NOT NULL UNIQUE,
                cred_version INTEGER NOT NULL,
                wrapped_key BLOB NOT NULL,
                expires_at INTEGER NOT NULL
            )",
        )?;
        tx.commit()
            .context("Failed to commit schema initialization transaction")?;

        crate::set_private_file_mode(path)?;
        let mut wal = path.as_os_str().to_os_string();
        wal.push("-wal");
        crate::set_private_file_mode(Path::new(&wal))?;
        let mut shm = path.as_os_str().to_os_string();
        shm.push("-shm");
        crate::set_private_file_mode(Path::new(&shm))?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn read_tx<T, F>(&self, f: F) -> Result<T, ApiError>
    where
        F: FnOnce(&Transaction<'_>) -> Result<T, ApiError>,
    {
        let mut conn = self.lock();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .map_err(|err| ApiError::from(anyhow::Error::from(err)))?;
        f(&tx)
    }

    fn write_tx<T, F>(&self, f: F) -> Result<T, ApiError>
    where
        F: FnOnce(&Transaction<'_>) -> Result<T, ApiError>,
    {
        let mut conn = self.lock();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| ApiError::from(anyhow::Error::from(err)))?;
        let res = f(&tx)?;
        tx.commit()
            .map_err(|err| ApiError::from(anyhow::Error::from(err)))?;
        Ok(res)
    }

    pub fn health_check(&self) -> Result<(), ApiError> {
        let conn = self.lock();
        let one: i64 = conn
            .query_row("SELECT 1", [], |row| row.get(0))
            .map_err(|err| ApiError::from(anyhow::Error::from(err)))?;
        if one != 1 {
            return Err(ApiError::internal("database health check failed"));
        }
        Ok(())
    }

    pub fn prelogin(&self, email: &Email) -> Result<Option<KdfInfo>, ApiError> {
        let conn = self.lock();
        let raw: Option<String> = conn
            .query_row(
                "SELECT kdf FROM accounts WHERE email = ?1",
                params![email.as_str()],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| ApiError::from(anyhow::Error::from(err)))?;
        match raw {
            Some(json) => {
                let info: KdfInfo = serde_json::from_str(&json)
                    .map_err(|err| ApiError::from(anyhow::Error::from(err)))?;
                Ok(Some(info))
            }
            None => Ok(None),
        }
    }

    pub fn is_invite_available(&self, invite_hash: &[u8; 32]) -> Result<bool, ApiError> {
        let conn = self.lock();
        let row: Option<Option<String>> = conn
            .query_row(
                "SELECT used_by FROM invites WHERE code_hash = ?1",
                params![invite_hash.as_slice()],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(matches!(row, Some(None)))
    }

    pub fn create_account(&self, input: CreateAccountInput) -> Result<SignedUp, ApiError> {
        let now = now_unix_secs();
        let (token, token_hash) = generate_token()?;
        let quota_i64 = i64::try_from(input.quota_bytes)
            .map_err(|_| ApiError::internal("quota exceeds SQLite integer range"))?;

        self.write_tx(|tx| {
            match input.signup_mode {
                SignupMode::Closed => {
                    return Err(ApiError::forbidden("sign-ups are closed"));
                }
                SignupMode::Invite => {
                    let Some(invite_hash) = input.invite_hash else {
                        return Err(ApiError::forbidden("an invite code is required"));
                    };
                    let invite_row: Option<Option<String>> = tx
                        .query_row(
                            "SELECT used_by FROM invites WHERE code_hash = ?1",
                            params![invite_hash.as_slice()],
                            |row| row.get(0),
                        )
                        .optional()
                        .map_err(db_err)?;
                    match invite_row {
                        Some(None) => {}
                        _ => return Err(ApiError::forbidden("invalid or used invite code")),
                    }
                }
                SignupMode::Open => {}
            }

            let id_exists: bool = tx
                .query_row(
                    "SELECT 1 FROM accounts WHERE id = ?1",
                    params![input.account_id.as_str()],
                    |_| Ok(true),
                )
                .optional()
                .map_err(db_err)?
                .unwrap_or(false);
            if id_exists {
                return Err(ApiError::conflict("account_id already exists"));
            }

            let email_exists: bool = tx
                .query_row(
                    "SELECT 1 FROM accounts WHERE email = ?1",
                    params![input.email.as_str()],
                    |_| Ok(true),
                )
                .optional()
                .map_err(db_err)?
                .unwrap_or(false);
            if email_exists {
                return Err(ApiError::conflict("email already registered"));
            }

            if input.quota_bytes < DEVICE_ROW_OVERHEAD_BYTES {
                return Err(ApiError::insufficient_storage("account quota exceeded"));
            }
            let initial_used_i64 = i64::try_from(DEVICE_ROW_OVERHEAD_BYTES)
                .map_err(|_| ApiError::internal("used_bytes exceeds SQLite range"))?;

            tx.execute(
                "INSERT INTO accounts (
                    id, email, kdf, auth_hash, wrapped_key, key_epoch,
                    quota_bytes, used_bytes, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?8)",
                params![
                    input.account_id.as_str(),
                    input.email.as_str(),
                    input.kdf.to_json(),
                    input.auth_hash,
                    input.wrapped_key.as_bytes(),
                    quota_i64,
                    initial_used_i64,
                    now,
                ],
            )
            .map_err(db_err)?;

            tx.execute(
                "INSERT INTO devices (account_id, id, meta, created_at, last_seen_at, retired_at)
                 VALUES (?1, ?2, ?3, ?4, ?4, NULL)",
                params![
                    input.account_id.as_str(),
                    input.device_id.as_str(),
                    &[][..],
                    now,
                ],
            )
            .map_err(db_err)?;

            tx.execute(
                "INSERT INTO sessions (token_hash, account_id, device_id, created_at, last_used_at)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![
                    token_hash.as_slice(),
                    input.account_id.as_str(),
                    input.device_id.as_str(),
                    now,
                ],
            )
            .map_err(db_err)?;

            if input.signup_mode == SignupMode::Invite {
                let invite_hash = input
                    .invite_hash
                    .expect("invite_hash checked above for SignupMode::Invite");
                let updated = tx
                    .execute(
                        "UPDATE invites SET used_by = ?1 WHERE code_hash = ?2 AND used_by IS NULL",
                        params![input.account_id.as_str(), invite_hash.as_slice()],
                    )
                    .map_err(db_err)?;
                if updated != 1 {
                    return Err(ApiError::forbidden("invalid or used invite code"));
                }
            }

            Ok(SignedUp {
                token,
                key_epoch: 1,
            })
        })
    }

    pub fn lookup_signin(&self, email: &Email) -> Result<Option<SignInLookup>, ApiError> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id, auth_hash, cred_version FROM accounts WHERE email = ?1",
            params![email.as_str()],
            |row| {
                Ok(SignInLookup {
                    account_id: row.get(0)?,
                    auth_hash: row.get(1)?,
                    cred_version: row.get(2)?,
                })
            },
        )
        .optional()
        .map_err(db_err)
    }

    pub fn start_pairing(
        &self,
        auth: &AuthContext,
        wrapped: &WrappedKeyBytes,
    ) -> Result<String, ApiError> {
        let (token, hash) = generate_token()?;
        self.write_tx(|tx| {
            ensure_session_active_tx(tx, auth)?;
            let now = now_unix_secs();
            tx.execute(
                "DELETE FROM pairings WHERE expires_at <= ?1 OR issuer = ?2",
                params![now, auth.token_hash.as_slice()],
            )
            .map_err(db_err)?;
            tx.execute(
                "INSERT INTO pairings (token_hash, issuer, cred_version, wrapped_key, expires_at)
                 SELECT ?1, ?2, cred_version, ?3, ?4 FROM accounts WHERE id = ?5",
                params![
                    hash.as_slice(),
                    auth.token_hash.as_slice(),
                    wrapped.as_bytes(),
                    now + canopy_sync_wire::PAIRING_SECONDS as i64,
                    auth.account_id
                ],
            )
            .map_err(db_err)?;
            Ok(token)
        })
    }

    pub fn redeem_pairing(
        &self,
        hash: &[u8; 32],
        email: &Email,
        device_id: &DeviceId,
        max_devices: usize,
    ) -> Result<Session, ApiError> {
        self.write_tx(|tx| {
            let now = now_unix_secs();
            let (account_id, key_epoch, wrapped, has_recovery): (String, u32, Vec<u8>, bool) = tx.query_row(
                "SELECT a.id, a.key_epoch, p.wrapped_key, a.recovery_auth_hash IS NOT NULL
                 FROM pairings p
                 JOIN sessions s ON s.token_hash = p.issuer
                 JOIN accounts a ON a.id = s.account_id AND a.cred_version = p.cred_version
                 JOIN devices d ON d.account_id = a.id AND d.id = s.device_id
                 WHERE p.token_hash = ?1 AND p.expires_at > ?2 AND a.email = ?3 AND d.retired_at IS NULL",
                params![hash.as_slice(), now, email.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            ).optional().map_err(db_err)?
                .ok_or_else(|| ApiError::unauthorized("Invalid or expired pairing. Generate a new QR code."))?;
            ensure_device_id_unused(tx, &account_id, device_id)?;
            tx.execute("DELETE FROM pairings WHERE token_hash = ?1", [hash.as_slice()]).map_err(db_err)?;
            let token = enroll_device_tx(tx, &account_id, device_id, max_devices, now)?;
            Ok(Session { account_id, token, key_epoch, wrapped_key: BASE64URL_NOPAD.encode(&wrapped), has_recovery })
        })
    }

    pub fn finish_signin(
        &self,
        account_id: &str,
        device_id: &DeviceId,
        expected_cred_version: i64,
        max_devices: usize,
    ) -> Result<Session, ApiError> {
        let now = now_unix_secs();

        self.write_tx(|tx| {
            let (key_epoch, wrapped_key, has_recovery, cred_version): (u32, Vec<u8>, bool, i64) =
                tx.query_row(
                    "SELECT key_epoch, wrapped_key, recovery_auth_hash IS NOT NULL, cred_version
                     FROM accounts WHERE id = ?1",
                    params![account_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()
                .map_err(db_err)?
                .ok_or_else(|| ApiError::unauthorized("invalid credentials"))?;
            if cred_version != expected_cred_version {
                return Err(ApiError::unauthorized("credentials changed"));
            }

            let token = enroll_device_tx(tx, account_id, device_id, max_devices, now)?;
            Ok(Session {
                account_id: account_id.to_owned(),
                token,
                key_epoch,
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped_key),
                has_recovery,
            })
        })
    }

    pub fn authenticate(&self, token_hash: &[u8; 32]) -> Result<AuthContext, ApiError> {
        let now = now_unix_secs();
        self.write_tx(|tx| {
            let row: Option<(String, String)> = tx
                .query_row(
                    "SELECT s.account_id, s.device_id
                     FROM sessions s
                     JOIN devices d
                       ON d.account_id = s.account_id AND d.id = s.device_id
                     WHERE s.token_hash = ?1 AND d.retired_at IS NULL",
                    params![token_hash.as_slice()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(db_err)?;
            let Some((account_id, device_id)) = row else {
                return Err(session_revoked_error(tx, token_hash, now)?);
            };
            tx.execute(
                "UPDATE sessions SET last_used_at = ?1 WHERE token_hash = ?2",
                params![now, token_hash.as_slice()],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE devices SET last_seen_at = ?1 WHERE account_id = ?2 AND id = ?3",
                params![now, account_id, device_id],
            )
            .map_err(db_err)?;
            Ok(AuthContext {
                account_id,
                device_id,
                token_hash: *token_hash,
            })
        })
    }

    pub fn rebind_session(
        &self,
        auth: &AuthContext,
        new_device: &DeviceId,
        meta: &DeviceMetaBytes,
        retire_old: bool,
        max_devices: usize,
    ) -> Result<Rebound, ApiError> {
        let now = now_unix_secs();
        let (new_token, new_token_hash) = generate_token()?;

        self.write_tx(|tx| {
            ensure_session_active_tx(tx, auth)?;
            ensure_device_id_unused(tx, &auth.account_id, new_device)?;

            if retire_old {
                tx.execute(
                    "UPDATE devices
                     SET retired_at = COALESCE(retired_at, ?1)
                     WHERE account_id = ?2 AND id = ?3",
                    params![now, auth.account_id, auth.device_id],
                )
                .map_err(db_err)?;
                tx.execute(
                    "DELETE FROM sessions WHERE account_id = ?1 AND device_id = ?2",
                    params![auth.account_id, auth.device_id],
                )
                .map_err(db_err)?;
                prune_covered_retired_streams_tx(tx, &auth.account_id)?;
            } else {
                tx.execute(
                    "DELETE FROM sessions WHERE token_hash = ?1",
                    params![auth.token_hash.as_slice()],
                )
                .map_err(db_err)?;
            }

            let new_device_charge =
                DEVICE_ROW_OVERHEAD_BYTES.saturating_add(meta.as_bytes().len() as u64);
            ensure_device_slot_tx(tx, &auth.account_id, max_devices, new_device_charge)?;
            charge_account_quota_tx(tx, &auth.account_id, 0, new_device_charge, false)?;

            tx.execute(
                "INSERT INTO devices (account_id, id, meta, created_at, last_seen_at, retired_at)
                 VALUES (?1, ?2, ?3, ?4, ?4, NULL)",
                params![auth.account_id, new_device.as_str(), meta.as_bytes(), now],
            )
            .map_err(db_err)?;

            tx.execute(
                "INSERT INTO sessions (token_hash, account_id, device_id, created_at, last_used_at)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![
                    new_token_hash.as_slice(),
                    auth.account_id,
                    new_device.as_str(),
                    now,
                ],
            )
            .map_err(db_err)?;

            Ok(Rebound {
                token: new_token,
                old_retired: retire_old,
            })
        })
    }

    pub fn sign_out(&self, auth: &AuthContext) -> Result<(), ApiError> {
        let now = now_unix_secs();
        self.write_tx(|tx| {
            ensure_session_active_tx(tx, auth)?;
            tx.execute(
                "DELETE FROM sessions WHERE account_id = ?1 AND device_id = ?2",
                params![auth.account_id, auth.device_id],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE devices
                 SET retired_at = COALESCE(retired_at, ?1)
                 WHERE account_id = ?2 AND id = ?3",
                params![now, auth.account_id, auth.device_id],
            )
            .map_err(db_err)?;
            prune_covered_retired_streams_tx(tx, &auth.account_id)?;
            Ok(())
        })
    }

    pub fn get_account(&self, auth: &AuthContext) -> Result<AccountView, ApiError> {
        self.read_tx(|tx| {
            ensure_session_active_tx(tx, auth)?;
            let (email, key_epoch, used_bytes, quota_bytes, has_recovery): (
                String,
                u32,
                i64,
                i64,
                bool,
            ) = tx
                .query_row(
                    "SELECT email, key_epoch, used_bytes, quota_bytes, recovery_auth_hash IS NOT NULL
                     FROM accounts WHERE id = ?1",
                    params![auth.account_id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    },
                )
                .optional()
                .map_err(db_err)?
                .ok_or_else(|| ApiError::unauthorized("account not found"))?;
            let devices = list_devices_conn(tx, &auth.account_id)?;
            Ok(AccountView {
                email,
                key_epoch,
                used_bytes: u64::try_from(used_bytes.max(0)).unwrap_or(0),
                quota_bytes: u64::try_from(quota_bytes.max(0)).unwrap_or(0),
                has_recovery,
                devices,
            })
        })
    }

    pub fn put_device_meta(
        &self,
        auth: &AuthContext,
        meta: &DeviceMetaBytes,
    ) -> Result<(), ApiError> {
        let now = now_unix_secs();
        self.write_tx(|tx| {
            ensure_session_active_tx(tx, auth)?;
            let old_len_i64: Option<i64> = tx
                .query_row(
                    "SELECT LENGTH(meta) FROM devices
                     WHERE account_id = ?1 AND id = ?2 AND retired_at IS NULL",
                    params![auth.account_id, auth.device_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?;
            let Some(old_len_i64) = old_len_i64 else {
                return Err(ApiError::unauthorized("device retired or missing"));
            };
            let old_len = u64::try_from(old_len_i64.max(0)).unwrap_or(0);
            charge_account_quota_tx(
                tx,
                &auth.account_id,
                old_len,
                meta.as_bytes().len() as u64,
                true,
            )?;

            tx.execute(
                "UPDATE devices
                 SET meta = ?1, last_seen_at = ?2
                 WHERE account_id = ?3 AND id = ?4 AND retired_at IS NULL",
                params![meta.as_bytes(), now, auth.account_id, auth.device_id],
            )
            .map_err(db_err)?;
            Ok(())
        })
    }

    pub fn delete_device(&self, auth: &AuthContext, target: &DeviceId) -> Result<(), ApiError> {
        let now = now_unix_secs();
        self.write_tx(|tx| {
            ensure_session_active_tx(tx, auth)?;
            let exists: bool = tx
                .query_row(
                    "SELECT 1 FROM devices WHERE account_id = ?1 AND id = ?2",
                    params![auth.account_id, target.as_str()],
                    |_| Ok(true),
                )
                .optional()
                .map_err(db_err)?
                .unwrap_or(false);
            if !exists {
                return Err(ApiError::not_found("device not found"));
            }
            tx.execute(
                "DELETE FROM sessions WHERE account_id = ?1 AND device_id = ?2",
                params![auth.account_id, target.as_str()],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE devices
                 SET retired_at = COALESCE(retired_at, ?1)
                 WHERE account_id = ?2 AND id = ?3",
                params![now, auth.account_id, target.as_str()],
            )
            .map_err(db_err)?;
            prune_covered_retired_streams_tx(tx, &auth.account_id)?;
            Ok(())
        })
    }

    pub fn lookup_account_auth_hash(
        &self,
        account_id: &str,
    ) -> Result<AccountAuthLookup, ApiError> {
        let conn = self.lock();
        conn.query_row(
            "SELECT auth_hash, cred_version FROM accounts WHERE id = ?1",
            params![account_id],
            |row| {
                Ok(AccountAuthLookup {
                    auth_hash: row.get(0)?,
                    cred_version: row.get(1)?,
                })
            },
        )
        .optional()
        .map_err(db_err)?
        .ok_or_else(|| ApiError::unauthorized("account not found"))
    }

    pub fn change_password(
        &self,
        change: canopy_sync_wire::CredentialChange,
        auth: &AuthContext,
        expected_cred_version: i64,
        new_kdf: &ValidatedKdf,
        new_auth_hash: &str,
        new_wrapped_key: &WrappedKeyBytes,
    ) -> Result<(), ApiError> {
        let now = now_unix_secs();
        self.write_tx(|tx| {
            ensure_session_active_tx(tx, auth)?;
            let updated = tx
                .execute(
                    "UPDATE accounts
                     SET kdf = ?1, auth_hash = ?2, wrapped_key = ?3, cred_version = cred_version + 1
                     WHERE id = ?4 AND cred_version = ?5",
                    params![
                        new_kdf.to_json(),
                        new_auth_hash,
                        new_wrapped_key.as_bytes(),
                        auth.account_id,
                        expected_cred_version,
                    ],
                )
                .map_err(db_err)?;
            if updated != 1 {
                return Err(ApiError::unauthorized_code(
                    ERROR_CODE_INVALID_CREDENTIALS,
                    "credentials changed",
                ));
            }
            if change == canopy_sync_wire::CredentialChange::SyncCode {
                tx.execute(
                    "UPDATE accounts SET recovery_auth_hash = NULL, recovery_wrapped_key = NULL WHERE id = ?1",
                    params![auth.account_id],
                ).map_err(db_err)?;
                tx.execute(
                    "DELETE FROM reset_tokens WHERE account_id = ?1 AND purpose = ?2",
                    params![auth.account_id, ResetTokenPurpose::Recovery.as_str()],
                ).map_err(db_err)?;
            }
            revoke_sessions_tx(
                tx,
                &auth.account_id,
                Some(&auth.token_hash),
                RevokeReason::PasswordChanged,
                now,
            )?;
            Ok(())
        })
    }

    pub fn set_recovery(
        &self,
        auth: &AuthContext,
        expected_cred_version: i64,
        recovery_auth_hash: &str,
        recovery_wrapped_key: &WrappedKeyBytes,
    ) -> Result<(), ApiError> {
        self.write_tx(|tx| {
            ensure_session_active_tx(tx, auth)?;
            let updated = tx
                .execute(
                    "UPDATE accounts
                     SET recovery_auth_hash = ?1, recovery_wrapped_key = ?2, cred_version = cred_version + 1
                     WHERE id = ?3 AND cred_version = ?4",
                    params![
                        recovery_auth_hash,
                        recovery_wrapped_key.as_bytes(),
                        auth.account_id,
                        expected_cred_version,
                    ],
                )
                .map_err(db_err)?;
            if updated != 1 {
                return Err(ApiError::unauthorized_code(
                    ERROR_CODE_INVALID_CREDENTIALS,
                    "credentials changed",
                ));
            }
            tx.execute(
                "DELETE FROM reset_tokens WHERE account_id = ?1 AND purpose = ?2",
                params![auth.account_id, ResetTokenPurpose::Recovery.as_str()],
            )
            .map_err(db_err)?;
            Ok(())
        })
    }

    pub fn lookup_recovery(&self, email: &Email) -> Result<Option<RecoveryLookup>, ApiError> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id, recovery_auth_hash, cred_version
             FROM accounts
             WHERE email = ?1 AND recovery_auth_hash IS NOT NULL",
            params![email.as_str()],
            |row| {
                Ok(RecoveryLookup {
                    account_id: row.get(0)?,
                    recovery_auth_hash: row.get(1)?,
                    cred_version: row.get(2)?,
                })
            },
        )
        .optional()
        .map_err(db_err)
    }

    pub fn begin_recovery(
        &self,
        account_id: &str,
        expected_cred_version: i64,
    ) -> Result<RecoveryBegun, ApiError> {
        let now = now_unix_secs();
        let (reset_token, reset_token_hash) = generate_token()?;

        self.write_tx(|tx| {
            tx.execute(
                "DELETE FROM reset_tokens WHERE expires_at < ?1",
                params![now],
            )
            .map_err(db_err)?;

            let row: Option<(u32, Option<Vec<u8>>, i64)> = tx
                .query_row(
                    "SELECT key_epoch, recovery_wrapped_key, cred_version FROM accounts WHERE id = ?1",
                    params![account_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(db_err)?;
            let Some((key_epoch, Some(recovery_wrapped_key), cred_version)) = row else {
                return Err(ApiError::unauthorized("recovery not configured"));
            };
            if cred_version != expected_cred_version {
                return Err(ApiError::unauthorized("credentials changed"));
            }

            tx.execute(
                "INSERT INTO reset_tokens (token_hash, account_id, purpose, target_epoch, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    reset_token_hash.as_slice(),
                    account_id,
                    ResetTokenPurpose::Recovery.as_str(),
                    key_epoch,
                    now + RESET_TOKEN_TTL_SECS,
                ],
            )
            .map_err(db_err)?;

            Ok(RecoveryBegun {
                account_id: account_id.to_owned(),
                key_epoch,
                recovery_wrapped_key: BASE64URL_NOPAD.encode(&recovery_wrapped_key),
                reset_token,
            })
        })
    }

    pub fn validate_reset_token(
        &self,
        reset_token_hash: &[u8; 32],
        purpose: ResetTokenPurpose,
    ) -> Result<(), ApiError> {
        let now = now_unix_secs();
        let conn = self.lock();
        let token_row: Option<(String, u32)> = conn
            .query_row(
                "SELECT account_id, target_epoch
                 FROM reset_tokens
                 WHERE token_hash = ?1 AND purpose = ?2 AND expires_at >= ?3",
                params![reset_token_hash.as_slice(), purpose.as_str(), now],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        let Some((account_id, target_epoch)) = token_row else {
            return Err(ApiError::unauthorized("invalid or expired reset token"));
        };
        let current_epoch: u32 = conn
            .query_row(
                "SELECT key_epoch FROM accounts WHERE id = ?1",
                params![account_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| ApiError::unauthorized("account not found"))?;
        let epoch_ok = match purpose {
            ResetTokenPurpose::Recovery => current_epoch == target_epoch,
            ResetTokenPurpose::WipeReset => current_epoch.checked_add(1) == Some(target_epoch),
        };
        if !epoch_ok {
            return Err(ApiError::conflict("account key epoch changed"));
        }
        Ok(())
    }

    pub fn finish_recovery_reset(
        &self,
        reset_token_hash: &[u8; 32],
        new_kdf: &ValidatedKdf,
        new_auth_hash: &str,
        new_wrapped_key: &WrappedKeyBytes,
        device_id: &DeviceId,
        max_devices: usize,
    ) -> Result<(String, Session), ApiError> {
        let now = now_unix_secs();
        let (session_token, session_token_hash) = generate_token()?;

        self.write_tx(|tx| {
            let token_row: Option<(String, u32)> = tx
                .query_row(
                    "SELECT account_id, target_epoch
                     FROM reset_tokens
                     WHERE token_hash = ?1 AND purpose = ?2 AND expires_at >= ?3",
                    params![
                        reset_token_hash.as_slice(),
                        ResetTokenPurpose::Recovery.as_str(),
                        now,
                    ],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(db_err)?;
            let Some((account_id, target_epoch)) = token_row else {
                return Err(ApiError::unauthorized("invalid or expired reset token"));
            };

            let current_epoch: u32 = tx
                .query_row(
                    "SELECT key_epoch FROM accounts WHERE id = ?1",
                    params![account_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?
                .ok_or_else(|| ApiError::unauthorized("account not found"))?;
            if current_epoch != target_epoch {
                return Err(ApiError::conflict("account key epoch changed"));
            }

            ensure_device_id_unused(tx, &account_id, device_id)?;

            tx.execute(
                "DELETE FROM reset_tokens WHERE account_id = ?1 AND purpose = ?2",
                params![account_id, ResetTokenPurpose::Recovery.as_str()],
            )
            .map_err(db_err)?;

            tx.execute(
                "UPDATE accounts
                 SET kdf = ?1, auth_hash = ?2, wrapped_key = ?3,
                     cred_version = cred_version + 1,
                     recovery_auth_hash = NULL, recovery_wrapped_key = NULL
                 WHERE id = ?4",
                params![
                    new_kdf.to_json(),
                    new_auth_hash,
                    new_wrapped_key.as_bytes(),
                    account_id,
                ],
            )
            .map_err(db_err)?;

            revoke_sessions_tx(tx, &account_id, None, RevokeReason::PasswordChanged, now)?;

            tx.execute(
                "UPDATE devices
                 SET retired_at = COALESCE(retired_at, ?1)
                 WHERE account_id = ?2",
                params![now, account_id],
            )
            .map_err(db_err)?;

            ensure_device_slot_tx(tx, &account_id, max_devices, DEVICE_ROW_OVERHEAD_BYTES)?;
            charge_account_quota_tx(tx, &account_id, 0, DEVICE_ROW_OVERHEAD_BYTES, false)?;

            tx.execute(
                "INSERT INTO devices (account_id, id, meta, created_at, last_seen_at, retired_at)
                 VALUES (?1, ?2, ?3, ?4, ?4, NULL)",
                params![account_id, device_id.as_str(), &[][..], now],
            )
            .map_err(db_err)?;

            tx.execute(
                "INSERT INTO sessions (token_hash, account_id, device_id, created_at, last_used_at)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![
                    session_token_hash.as_slice(),
                    account_id,
                    device_id.as_str(),
                    now,
                ],
            )
            .map_err(db_err)?;

            let session = Session {
                account_id: account_id.clone(),
                token: session_token,
                key_epoch: current_epoch,
                wrapped_key: BASE64URL_NOPAD.encode(new_wrapped_key.as_bytes()),
                has_recovery: false,
            };
            Ok((account_id, session))
        })
    }

    pub fn begin_wipe_reset(
        &self,
        email: &Email,
        code_hash: &[u8; 32],
    ) -> Result<ResetBegun, ApiError> {
        let now = now_unix_secs();
        let (reset_token, reset_token_hash) = generate_token()?;

        self.write_tx(|tx| {
            tx.execute(
                "DELETE FROM reset_tokens WHERE expires_at < ?1",
                params![now],
            )
            .map_err(db_err)?;

            let row: Option<(String, u32, Vec<u8>)> = tx
                .query_row(
                    "SELECT a.id, a.key_epoch, r.code_hash
                     FROM accounts a
                     JOIN reset_codes r ON r.account_id = a.id
                     WHERE a.email = ?1 AND r.expires_at >= ?2",
                    params![email.as_str(), now],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(db_err)?;
            let Some((account_id, key_epoch, stored_hash)) = row else {
                return Err(ApiError::unauthorized("invalid or expired reset code"));
            };
            let stored_arr: [u8; 32] = stored_hash
                .try_into()
                .map_err(|_| ApiError::internal("corrupt reset code hash"))?;
            if !ct_eq_32(&stored_arr, code_hash) {
                return Err(ApiError::unauthorized("invalid or expired reset code"));
            }

            tx.execute(
                "DELETE FROM reset_codes WHERE account_id = ?1",
                params![account_id],
            )
            .map_err(db_err)?;

            let new_epoch = key_epoch
                .checked_add(1)
                .ok_or_else(|| ApiError::internal("key_epoch overflow"))?;

            tx.execute(
                "INSERT INTO reset_tokens (token_hash, account_id, purpose, target_epoch, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    reset_token_hash.as_slice(),
                    account_id,
                    ResetTokenPurpose::WipeReset.as_str(),
                    new_epoch,
                    now + RESET_TOKEN_TTL_SECS,
                ],
            )
            .map_err(db_err)?;

            Ok(ResetBegun {
                account_id,
                key_epoch: new_epoch,
                reset_token,
            })
        })
    }

    pub fn finish_wipe_reset(
        &self,
        reset_token_hash: &[u8; 32],
        new_kdf: &ValidatedKdf,
        new_auth_hash: &str,
        new_wrapped_key: &WrappedKeyBytes,
        device_id: &DeviceId,
        max_devices: usize,
    ) -> Result<(String, Session), ApiError> {
        let now = now_unix_secs();
        let (session_token, session_token_hash) = generate_token()?;

        self.write_tx(|tx| {
            let token_row: Option<(String, u32)> = tx
                .query_row(
                    "SELECT account_id, target_epoch
                     FROM reset_tokens
                     WHERE token_hash = ?1 AND purpose = ?2 AND expires_at >= ?3",
                    params![
                        reset_token_hash.as_slice(),
                        ResetTokenPurpose::WipeReset.as_str(),
                        now,
                    ],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(db_err)?;
            let Some((account_id, target_epoch)) = token_row else {
                return Err(ApiError::unauthorized("invalid or expired reset token"));
            };

            let current_epoch: u32 = tx
                .query_row(
                    "SELECT key_epoch FROM accounts WHERE id = ?1",
                    params![account_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?
                .ok_or_else(|| ApiError::unauthorized("account not found"))?;
            if current_epoch.checked_add(1) != Some(target_epoch) {
                return Err(ApiError::conflict("account key epoch changed"));
            }

            ensure_device_id_unused(tx, &account_id, device_id)?;

            tx.execute(
                "DELETE FROM reset_tokens WHERE account_id = ?1",
                params![account_id],
            )
            .map_err(db_err)?;
            tx.execute(
                "DELETE FROM reset_codes WHERE account_id = ?1",
                params![account_id],
            )
            .map_err(db_err)?;
            tx.execute(
                "DELETE FROM items WHERE account_id = ?1",
                params![account_id],
            )
            .map_err(db_err)?;
            tx.execute(
                "DELETE FROM assets WHERE account_id = ?1",
                params![account_id],
            )
            .map_err(db_err)?;
            tx.execute(
                "DELETE FROM device_cursors WHERE account_id = ?1",
                params![account_id],
            )
            .map_err(db_err)?;
            tx.execute(
                "DELETE FROM snapshot_covers WHERE account_id = ?1",
                params![account_id],
            )
            .map_err(db_err)?;
            revoke_sessions_tx(tx, &account_id, None, RevokeReason::Wiped, now)?;
            tx.execute(
                "UPDATE revoked_sessions
                 SET reason = ?2, expires_at = ?3
                 WHERE account_id = ?1 AND reason != ?2",
                params![
                    account_id,
                    RevokeReason::Wiped.as_str(),
                    now + WIPED_SESSION_TTL_SECS,
                ],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE devices
                 SET retired_at = COALESCE(retired_at, ?1), meta = X''
                 WHERE account_id = ?2",
                params![now, account_id],
            )
            .map_err(db_err)?;

            let remaining_devices_i64: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM devices WHERE account_id = ?1",
                    params![account_id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            let remaining_devices = u64::try_from(remaining_devices_i64.max(0)).unwrap_or(0);
            let retired_overhead_i64 =
                i64::try_from(remaining_devices.saturating_mul(DEVICE_ROW_OVERHEAD_BYTES))
                    .map_err(|_| ApiError::internal("used_bytes exceeds SQLite range"))?;

            tx.execute(
                "UPDATE accounts
                 SET key_epoch = ?1, used_bytes = ?2, asset_used_bytes = 0,
                     kdf = ?3, auth_hash = ?4, wrapped_key = ?5,
                     cred_version = cred_version + 1,
                     recovery_auth_hash = NULL, recovery_wrapped_key = NULL
                 WHERE id = ?6",
                params![
                    target_epoch,
                    retired_overhead_i64,
                    new_kdf.to_json(),
                    new_auth_hash,
                    new_wrapped_key.as_bytes(),
                    account_id,
                ],
            )
            .map_err(db_err)?;

            ensure_device_slot_tx(tx, &account_id, max_devices, DEVICE_ROW_OVERHEAD_BYTES)?;
            charge_account_quota_tx(tx, &account_id, 0, DEVICE_ROW_OVERHEAD_BYTES, false)?;

            tx.execute(
                "INSERT INTO devices (account_id, id, meta, created_at, last_seen_at, retired_at)
                 VALUES (?1, ?2, ?3, ?4, ?4, NULL)",
                params![account_id, device_id.as_str(), &[][..], now],
            )
            .map_err(db_err)?;

            tx.execute(
                "INSERT INTO sessions (token_hash, account_id, device_id, created_at, last_used_at)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![
                    session_token_hash.as_slice(),
                    account_id,
                    device_id.as_str(),
                    now,
                ],
            )
            .map_err(db_err)?;

            let session = Session {
                account_id: account_id.clone(),
                token: session_token,
                key_epoch: target_epoch,
                wrapped_key: BASE64URL_NOPAD.encode(new_wrapped_key.as_bytes()),
                has_recovery: false,
            };
            Ok((account_id, session))
        })
    }

    pub(crate) fn put_asset(
        &self,
        req: &AssetRequest,
        body: &[u8],
    ) -> Result<PutOutcome, ApiError> {
        self.write_tx(|tx| {
            ensure_asset_access_tx(tx, req)?;
            let account = &req.auth.account_id;
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM assets WHERE account_id = ?1 AND id = ?2)",
                    params![account, req.id],
                    |row| row.get(0),
                )
                .map_err(db_err)?;
            if exists {
                return Ok(PutOutcome::Duplicate);
            }
            let charged = tx
                .execute(
                    "UPDATE accounts SET asset_used_bytes = asset_used_bytes + ?2
                     WHERE id = ?1 AND quota_bytes - asset_used_bytes >= ?2",
                    params![account, body.len()],
                )
                .map_err(db_err)?;
            if charged == 0 {
                return Err(ApiError::insufficient_storage("asset quota exceeded"));
            }
            tx.execute(
                "INSERT INTO assets (account_id, id, body) VALUES (?1, ?2, ?3)",
                params![account, req.id, body],
            )
            .map_err(db_err)?;
            Ok(PutOutcome::Created)
        })
    }

    pub(crate) fn get_asset(&self, req: &AssetRequest) -> Result<Vec<u8>, ApiError> {
        self.read_tx(|tx| {
            ensure_asset_access_tx(tx, req)?;
            tx.query_row(
                "SELECT body FROM assets WHERE account_id = ?1 AND id = ?2",
                params![req.auth.account_id, req.id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| ApiError::not_found("asset not found"))
        })
    }

    pub(crate) fn delete_asset(&self, req: &AssetRequest) -> Result<(), ApiError> {
        self.write_tx(|tx| {
            ensure_asset_access_tx(tx, req)?;
            let size: Option<i64> = tx
                .query_row(
                    "DELETE FROM assets WHERE account_id = ?1 AND id = ?2 RETURNING length(body)",
                    params![req.auth.account_id, req.id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(db_err)?;
            if let Some(size) = size {
                tx.execute(
                    "UPDATE accounts SET asset_used_bytes = asset_used_bytes - ?2 WHERE id = ?1",
                    params![req.auth.account_id, size],
                )
                .map_err(db_err)?;
            }
            Ok(())
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn put_stream_item(
        &self,
        auth: &AuthContext,
        kind: ItemKind,
        seq: u64,
        epoch: u32,
        digest: DigestBytes,
        body: &[u8],
        covers: &BTreeMap<String, u64>,
    ) -> Result<PutOutcome, ApiError> {
        if seq == 0 {
            return Err(ApiError::bad_request("seq must be at least 1"));
        }
        let seq_i64 =
            i64::try_from(seq).map_err(|_| ApiError::bad_request("seq exceeds supported range"))?;
        let now = now_unix_secs();

        self.write_tx(|tx| {
            ensure_session_active_tx(tx, auth)?;

            let (account_epoch, used_bytes_i64, quota_bytes_i64): (u32, i64, i64) = tx
                .query_row(
                    "SELECT key_epoch, used_bytes, quota_bytes FROM accounts WHERE id = ?1",
                    params![auth.account_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(db_err)?
                .ok_or_else(|| ApiError::unauthorized("account not found"))?;

            if epoch != account_epoch {
                return Err(ApiError::gone("stale key epoch"));
            }

            let head_i64: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(seq), 0) FROM items WHERE account_id = ?1 AND device_id = ?2",
                    params![auth.account_id, auth.device_id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            let head = u64::try_from(head_i64.max(0)).unwrap_or(0);

            if seq <= head {
                let existing: Option<(String, Vec<u8>)> = tx
                    .query_row(
                        "SELECT kind, digest FROM items
                         WHERE account_id = ?1 AND device_id = ?2 AND seq = ?3",
                        params![auth.account_id, auth.device_id, seq_i64],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(db_err)?;
                if let Some((existing_kind, existing_digest)) = existing {
                    let stored_arr: [u8; 32] = existing_digest
                        .try_into()
                        .map_err(|_| ApiError::internal("corrupt digest length"))?;
                    if ItemKind::from_db(&existing_kind) == kind
                        && ct_eq_32(&stored_arr, digest.as_bytes())
                    {
                        return Ok(PutOutcome::Duplicate);
                    }
                }
                return Err(ApiError::conflict("different item already stored at seq"));
            }

            if seq != head + 1 {
                return Err(ApiError::precondition_failed("sequence gap"));
            }

            let prunable_retired = if kind == ItemKind::Snapshot {
                record_snapshot_covers_tx(tx, auth, covers)?;
                find_prunable_retired_streams_tx(tx, &auth.account_id)?
            } else {
                Vec::new()
            };

            let used_bytes = u64::try_from(used_bytes_i64.max(0)).unwrap_or(0);
            let quota_bytes = u64::try_from(quota_bytes_i64.max(0)).unwrap_or(0);
            let item_charge = (body.len() as u64)
                .checked_add(ITEM_ROW_OVERHEAD_BYTES)
                .ok_or_else(|| ApiError::insufficient_storage("quota exceeded"))?;

            let own_reclaimed: u64 = if kind == ItemKind::Snapshot {
                let overhead_i64 = ITEM_ROW_OVERHEAD_BYTES as i64;
                let sum: i64 = tx
                    .query_row(
                        "SELECT COALESCE(SUM(LENGTH(body) + ?4), 0)
                         FROM items
                         WHERE account_id = ?1 AND device_id = ?2 AND seq < ?3",
                        params![auth.account_id, auth.device_id, seq_i64, overhead_i64],
                        |r| r.get(0),
                    )
                    .map_err(db_err)?;
                u64::try_from(sum.max(0)).unwrap_or(0)
            } else {
                0
            };
            let retired_reclaimed = prunable_retired
                .iter()
                .fold(0u64, |acc, (_, bytes)| acc.saturating_add(*bytes));
            let reclaimed = own_reclaimed.saturating_add(retired_reclaimed);

            let new_used = used_bytes
                .saturating_sub(reclaimed)
                .checked_add(item_charge)
                .ok_or_else(|| ApiError::insufficient_storage("quota exceeded"))?;

            let within_quota = match kind {
                ItemKind::Batch => new_used <= quota_bytes,
                ItemKind::Snapshot => new_used <= quota_bytes || new_used < used_bytes,
            };
            if !within_quota {
                return Err(ApiError::insufficient_storage("account quota exceeded"));
            }

            if kind == ItemKind::Snapshot {
                tx.execute(
                    "DELETE FROM items
                     WHERE account_id = ?1 AND device_id = ?2 AND seq < ?3",
                    params![auth.account_id, auth.device_id, seq_i64],
                )
                .map_err(db_err)?;
                delete_retired_streams_tx(tx, &auth.account_id, &prunable_retired)?;
            }

            tx.execute(
                "INSERT INTO items (account_id, device_id, seq, kind, epoch, body, digest, stored_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    auth.account_id,
                    auth.device_id,
                    seq_i64,
                    kind.as_str(),
                    epoch,
                    body,
                    digest.as_bytes().as_slice(),
                    now,
                ],
            )
            .map_err(db_err)?;

            let new_used_i64 = i64::try_from(new_used)
                .map_err(|_| ApiError::internal("used_bytes exceeds SQLite range"))?;
            tx.execute(
                "UPDATE accounts SET used_bytes = ?1 WHERE id = ?2",
                params![new_used_i64, auth.account_id],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE devices SET last_seen_at = ?1 WHERE account_id = ?2 AND id = ?3",
                params![now, auth.account_id, auth.device_id],
            )
            .map_err(db_err)?;

            Ok(PutOutcome::Created)
        })
    }

    pub fn get_streams(
        &self,
        auth: &AuthContext,
        since: &BTreeMap<String, u64>,
        devices_after: Option<&DeviceId>,
        paging: bool,
        limits: StreamsPageLimits,
    ) -> Result<(StreamsPage, bool), ApiError> {
        let mut conn = self.lock();
        let active: bool = conn
            .query_row(
                "SELECT 1
                 FROM sessions s
                 JOIN devices d
                   ON d.account_id = s.account_id AND d.id = s.device_id
                 WHERE s.token_hash = ?1 AND d.retired_at IS NULL",
                params![auth.token_hash.as_slice()],
                |_| Ok(true),
            )
            .optional()
            .map_err(db_err)?
            .unwrap_or(false);
        if !active {
            return Err(session_revoked_error(
                &conn,
                &auth.token_hash,
                now_unix_secs(),
            )?);
        }

        let mut pruned_any = false;
        if !paging && !since.is_empty() {
            let advances = collect_retired_cursor_advances(&conn, auth, since)?;
            if !advances.is_empty() {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(db_err)?;
                ensure_session_active_tx(&tx, auth)?;
                for (peer_id, seq) in advances {
                    let seq_i64 = i64::try_from(seq)
                        .map_err(|_| ApiError::internal("cursor exceeds SQLite range"))?;
                    tx.execute(
                        "INSERT INTO device_cursors (account_id, device_id, peer_id, seq)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(account_id, device_id, peer_id) DO UPDATE
                           SET seq = MAX(device_cursors.seq, excluded.seq)",
                        params![auth.account_id, auth.device_id, peer_id, seq_i64],
                    )
                    .map_err(db_err)?;
                }
                pruned_any = prune_covered_retired_streams_tx(&tx, &auth.account_id)? > 0;
                tx.commit().map_err(db_err)?;
            }
        }

        let key_epoch: u32 = conn
            .query_row(
                "SELECT key_epoch FROM accounts WHERE id = ?1",
                params![auth.account_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| ApiError::unauthorized("account not found"))?;

        let max_devices = limits.max_devices.max(1);
        let max_devices_i64 = i64::try_from(max_devices.saturating_add(1)).unwrap_or(i64::MAX);
        let devices_after_str = devices_after.map(DeviceId::as_str);
        let mut dev_stmt = conn
            .prepare(
                "SELECT d.id, d.meta, d.created_at, d.last_seen_at, d.retired_at,
                        CASE WHEN d.retired_at IS NOT NULL
                             THEN COALESCE((SELECT MAX(i.seq) FROM items i WHERE i.account_id = d.account_id AND i.device_id = d.id), 0)
                             ELSE 0
                        END
                 FROM devices d
                 WHERE d.account_id = ?1 AND (?2 IS NULL OR d.id > ?2)
                 ORDER BY d.id ASC
                 LIMIT ?3",
            )
            .map_err(db_err)?;
        let mut devices = dev_stmt
            .query_map(
                params![auth.account_id, devices_after_str, max_devices_i64],
                |r| {
                    let meta: Vec<u8> = r.get(1)?;
                    let retired_at: Option<i64> = r.get(4)?;
                    let head_i64: i64 = r.get(5)?;
                    Ok(DeviceView {
                        id: r.get(0)?,
                        meta: BASE64URL_NOPAD.encode(&meta),
                        created_at: r.get(2)?,
                        last_seen_at: r.get(3)?,
                        retired: retired_at.is_some(),
                        stream_head: u64::try_from(head_i64.max(0)).unwrap_or(0),
                    })
                },
            )
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let devices_more = devices.len() > max_devices;
        if devices_more {
            devices.truncate(max_devices);
        }
        let devices_cursor = if devices_more {
            devices.last().map(|d| d.id.clone())
        } else {
            None
        };

        let own_head_i64: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(seq), 0)
                 FROM items
                 WHERE account_id = ?1 AND device_id = ?2",
                params![auth.account_id, auth.device_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        let own_head = u64::try_from(own_head_i64.max(0)).unwrap_or(0);
        let own_since = since.get(&auth.device_id).copied().unwrap_or(0);
        let own_since_i64 = i64::try_from(own_since).unwrap_or(i64::MAX);
        let max_digests = limits.max_digests.max(1);
        let max_digests_i64 = i64::try_from(max_digests.saturating_add(1)).unwrap_or(i64::MAX);

        let mut own_stmt = conn
            .prepare(
                "SELECT seq, digest FROM items
                 WHERE account_id = ?1 AND device_id = ?2 AND seq > ?3
                 ORDER BY seq ASC
                 LIMIT ?4",
            )
            .map_err(db_err)?;
        let mut own_digests = own_stmt
            .query_map(
                params![
                    auth.account_id,
                    auth.device_id,
                    own_since_i64,
                    max_digests_i64
                ],
                |r| {
                    let seq_i64: i64 = r.get(0)?;
                    let digest: Vec<u8> = r.get(1)?;
                    Ok((
                        u64::try_from(seq_i64.max(0)).unwrap_or(0),
                        BASE64URL_NOPAD.encode(&digest),
                    ))
                },
            )
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let own_more = own_digests.len() > max_digests;
        if own_more {
            own_digests.truncate(max_digests);
        }

        let mut peer_ids_stmt = conn
            .prepare(
                "SELECT id FROM devices
                 WHERE account_id = ?1 AND id != ?2
                 ORDER BY id ASC",
            )
            .map_err(db_err)?;
        let peer_ids = peer_ids_stmt
            .query_map(params![auth.account_id, auth.device_id], |r| {
                r.get::<_, String>(0)
            })
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;

        let mut peer_items_stmt = conn
            .prepare(
                "SELECT seq, kind, body, digest, stored_at
                 FROM items
                 WHERE account_id = ?1 AND device_id = ?2 AND seq > ?3
                 ORDER BY seq ASC",
            )
            .map_err(db_err)?;

        let max_items = limits.max_items.max(1);
        let mut items = Vec::new();
        let mut acc_bytes = 0usize;
        let mut items_more = false;

        'peers: for peer_id in peer_ids {
            let cursor = since.get(&peer_id).copied().unwrap_or(0);
            let cursor_i64 = i64::try_from(cursor).unwrap_or(i64::MAX);
            let rows = peer_items_stmt
                .query_map(params![auth.account_id, &peer_id, cursor_i64], |r| {
                    let seq_i64: i64 = r.get(0)?;
                    let kind: String = r.get(1)?;
                    let body: Vec<u8> = r.get(2)?;
                    let digest: Vec<u8> = r.get(3)?;
                    let stored_at: i64 = r.get(4)?;
                    Ok((
                        u64::try_from(seq_i64.max(0)).unwrap_or(0),
                        kind,
                        body,
                        digest,
                        stored_at,
                    ))
                })
                .map_err(db_err)?;

            for row in rows {
                let (seq, kind, body, digest, stored_at) = row.map_err(db_err)?;
                if items.len() >= max_items
                    || (!items.is_empty()
                        && acc_bytes.saturating_add(body.len()) > limits.budget_bytes)
                {
                    items_more = true;
                    break 'peers;
                }
                acc_bytes = acc_bytes.saturating_add(body.len());
                items.push(StreamItem {
                    device: peer_id.clone(),
                    seq,
                    kind,
                    body: BASE64URL_NOPAD.encode(&body),
                    digest: BASE64URL_NOPAD.encode(&digest),
                    stored_at,
                });
            }
        }

        Ok((
            StreamsPage {
                key_epoch,
                items,
                devices,
                own: OwnHead {
                    head: own_head,
                    digests: own_digests,
                },
                more: items_more || own_more || devices_more,
                devices_cursor,
            },
            pruned_any,
        ))
    }

    pub fn create_invites(&self, count: u32) -> Result<Vec<String>> {
        if count == 0 {
            bail!("count must be at least 1");
        }
        let now = now_unix_secs();
        let mut codes = Vec::with_capacity(count as usize);
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for _ in 0..count {
            let (code, hash) = generate_code()?;
            tx.execute(
                "INSERT INTO invites (code_hash, created_at, used_by) VALUES (?1, ?2, NULL)",
                params![hash.as_slice(), now],
            )?;
            codes.push(code);
        }
        tx.commit()?;
        Ok(codes)
    }

    pub fn list_accounts(&self) -> Result<Vec<AccountSummary>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT a.email, a.key_epoch, a.used_bytes, a.quota_bytes, a.created_at,
                    COALESCE(SUM(CASE WHEN d.id IS NOT NULL AND d.retired_at IS NULL THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN d.retired_at IS NOT NULL THEN 1 ELSE 0 END), 0)
             FROM accounts a
             LEFT JOIN devices d ON d.account_id = a.id
             GROUP BY a.id
             ORDER BY a.created_at ASC, a.email ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let used: i64 = r.get(2)?;
                let quota: i64 = r.get(3)?;
                let active: i64 = r.get(5)?;
                let retired: i64 = r.get(6)?;
                Ok(AccountSummary {
                    email: r.get(0)?,
                    key_epoch: r.get(1)?,
                    used_bytes: u64::try_from(used.max(0)).unwrap_or(0),
                    quota_bytes: u64::try_from(quota.max(0)).unwrap_or(0),
                    created_at: r.get(4)?,
                    active_devices: u64::try_from(active.max(0)).unwrap_or(0),
                    retired_devices: u64::try_from(retired.max(0)).unwrap_or(0),
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn create_reset_code(&self, email: &str) -> Result<String> {
        let now = now_unix_secs();
        let (code, _) = generate_code()?;
        let hash = sha256(code.as_bytes());
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let account_id: Option<String> = tx
            .query_row(
                "SELECT id FROM accounts WHERE email = ?1",
                params![email.trim()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(account_id) = account_id else {
            bail!("No account found for {email}");
        };
        tx.execute(
            "INSERT INTO reset_codes (account_id, code_hash, expires_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(account_id) DO UPDATE
               SET code_hash = excluded.code_hash,
                   expires_at = excluded.expires_at",
            params![account_id, hash.as_slice(), now + RESET_CODE_TTL_SECS],
        )?;
        tx.commit()?;
        Ok(code)
    }

    pub fn delete_account(&self, email: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleted = tx.execute(
            "DELETE FROM accounts WHERE email = ?1",
            params![email.trim()],
        )?;
        if deleted == 0 {
            bail!("No account found for {email}");
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_quota(&self, email: &str, quota_bytes: u64) -> Result<()> {
        if quota_bytes == 0 {
            bail!("quota must be greater than zero");
        }
        let quota_i64 = i64::try_from(quota_bytes).context("quota exceeds SQLite integer range")?;
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = tx.execute(
            "UPDATE accounts SET quota_bytes = ?1 WHERE email = ?2",
            params![quota_i64, email.trim()],
        )?;
        if updated == 0 {
            bail!("No account found for {email}");
        }
        tx.commit()?;
        Ok(())
    }

    pub fn checkpoint_wal(&self) -> Result<()> {
        let conn = self.lock();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }
}

fn enroll_device_tx(
    tx: &Transaction<'_>,
    account_id: &str,
    device_id: &DeviceId,
    max_devices: usize,
    now: i64,
) -> Result<String, ApiError> {
    let (token, token_hash) = generate_token()?;
    // An active device of this account signing in again resumes: an installation
    // without a keyring keeps its device id in its database and its token in memory
    // only, so each start signs in again as the same device. Its older sessions end.
    let retired: Option<bool> = tx
        .query_row(
            "SELECT retired_at IS NOT NULL FROM devices WHERE account_id = ?1 AND id = ?2",
            params![account_id, device_id.as_str()],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    match retired {
        Some(true) => return Err(ApiError::conflict("device_id already registered")),
        Some(false) => {
            tx.execute(
                "DELETE FROM sessions WHERE account_id = ?1 AND device_id = ?2",
                params![account_id, device_id.as_str()],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE devices SET last_seen_at = ?3 WHERE account_id = ?1 AND id = ?2",
                params![account_id, device_id.as_str(), now],
            )
            .map_err(db_err)?;
        }
        None => {
            ensure_device_slot_tx(tx, account_id, max_devices, DEVICE_ROW_OVERHEAD_BYTES)?;
            charge_account_quota_tx(tx, account_id, 0, DEVICE_ROW_OVERHEAD_BYTES, false)?;
            tx.execute(
                "INSERT INTO devices (account_id, id, meta, created_at, last_seen_at, retired_at)
                         VALUES (?1, ?2, ?3, ?4, ?4, NULL)",
                params![account_id, device_id.as_str(), &[][..], now],
            )
            .map_err(db_err)?;
        }
    }

    tx.execute(
        "INSERT INTO sessions (token_hash, account_id, device_id, created_at, last_used_at)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
        params![token_hash.as_slice(), account_id, device_id.as_str(), now],
    )
    .map_err(db_err)?;

    Ok(token)
}

fn ensure_asset_access_tx(tx: &Transaction<'_>, req: &AssetRequest) -> Result<(), ApiError> {
    ensure_session_active_tx(tx, &req.auth)?;
    let epoch: u32 = tx
        .query_row(
            "SELECT key_epoch FROM accounts WHERE id = ?1",
            params![req.auth.account_id],
            |row| row.get(0),
        )
        .map_err(db_err)?;
    if epoch != req.epoch {
        return Err(ApiError::gone("stale key epoch"));
    }
    Ok(())
}

fn ensure_session_active_tx(tx: &Transaction<'_>, auth: &AuthContext) -> Result<(), ApiError> {
    let active: bool = tx
        .query_row(
            "SELECT 1
             FROM sessions s
             JOIN devices d
               ON d.account_id = s.account_id AND d.id = s.device_id
             WHERE s.token_hash = ?1 AND d.retired_at IS NULL",
            params![auth.token_hash.as_slice()],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if !active {
        return Err(session_revoked_error(
            tx,
            &auth.token_hash,
            now_unix_secs(),
        )?);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum RevokeReason {
    Wiped,
    PasswordChanged,
}

impl RevokeReason {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Wiped => "wiped",
            Self::PasswordChanged => "password_changed",
        }
    }
}

fn migrate_v1_to_v2(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS revoked_sessions (
             token_hash BLOB PRIMARY KEY,
             account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
             reason TEXT NOT NULL CHECK (reason IN ('wiped', 'password_changed')),
             expires_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_revoked_sessions_expires
             ON revoked_sessions(expires_at);
         INSERT OR REPLACE INTO revoked_sessions (token_hash, account_id, reason, expires_at)
             SELECT token_hash, account_id, 'wiped', expires_at FROM wiped_sessions;
         DROP TABLE wiped_sessions;
         CREATE TABLE IF NOT EXISTS device_cursors (
             account_id TEXT NOT NULL,
             device_id TEXT NOT NULL,
             peer_id TEXT NOT NULL,
             seq INTEGER NOT NULL,
             PRIMARY KEY (account_id, device_id, peer_id),
             FOREIGN KEY (account_id, device_id) REFERENCES devices(account_id, id) ON DELETE CASCADE,
             FOREIGN KEY (account_id, peer_id) REFERENCES devices(account_id, id) ON DELETE CASCADE
         );
         CREATE INDEX IF NOT EXISTS idx_device_cursors_peer
             ON device_cursors(account_id, peer_id);
         CREATE TABLE IF NOT EXISTS snapshot_covers (
             account_id TEXT NOT NULL,
             device_id TEXT NOT NULL,
             peer_id TEXT NOT NULL,
             seq INTEGER NOT NULL,
             PRIMARY KEY (account_id, device_id, peer_id),
             FOREIGN KEY (account_id, device_id) REFERENCES devices(account_id, id) ON DELETE CASCADE,
             FOREIGN KEY (account_id, peer_id) REFERENCES devices(account_id, id) ON DELETE CASCADE
         );
         CREATE INDEX IF NOT EXISTS idx_snapshot_covers_peer
             ON snapshot_covers(account_id, peer_id);
         PRAGMA user_version = 2;",
    )?;
    Ok(())
}

fn revoke_sessions_tx(
    tx: &Transaction<'_>,
    account_id: &str,
    keep_token_hash: Option<&[u8; 32]>,
    reason: RevokeReason,
    now: i64,
) -> Result<(), ApiError> {
    tx.execute(
        "DELETE FROM revoked_sessions WHERE expires_at < ?1",
        params![now],
    )
    .map_err(db_err)?;
    let expires_at = now + WIPED_SESSION_TTL_SECS;
    match keep_token_hash {
        Some(keep) => {
            tx.execute(
                "INSERT OR REPLACE INTO revoked_sessions (token_hash, account_id, reason, expires_at)
                 SELECT token_hash, account_id, ?2, ?3
                 FROM sessions
                 WHERE account_id = ?1 AND token_hash != ?4",
                params![account_id, reason.as_str(), expires_at, keep.as_slice()],
            )
            .map_err(db_err)?;
            tx.execute(
                "DELETE FROM sessions WHERE account_id = ?1 AND token_hash != ?2",
                params![account_id, keep.as_slice()],
            )
            .map_err(db_err)?;
        }
        None => {
            tx.execute(
                "INSERT OR REPLACE INTO revoked_sessions (token_hash, account_id, reason, expires_at)
                 SELECT token_hash, account_id, ?2, ?3
                 FROM sessions
                 WHERE account_id = ?1",
                params![account_id, reason.as_str(), expires_at],
            )
            .map_err(db_err)?;
            tx.execute(
                "DELETE FROM sessions WHERE account_id = ?1",
                params![account_id],
            )
            .map_err(db_err)?;
        }
    }
    Ok(())
}

fn collect_retired_cursor_advances(
    conn: &Connection,
    auth: &AuthContext,
    since: &BTreeMap<String, u64>,
) -> Result<Vec<(String, u64)>, ApiError> {
    let mut stmt = conn
        .prepare(
            "SELECT d.id,
                    COALESCE((SELECT MAX(i.seq) FROM items i WHERE i.account_id = d.account_id AND i.device_id = d.id), 0),
                    COALESCE(c.seq, 0)
             FROM devices d
             LEFT JOIN device_cursors c
               ON c.account_id = d.account_id
              AND c.device_id = ?2
              AND c.peer_id = d.id
             WHERE d.account_id = ?1
               AND d.id != ?2
               AND d.retired_at IS NOT NULL",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![auth.account_id, auth.device_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(db_err)?;
    let mut advances = Vec::new();
    for row in rows {
        let (peer_id, head_i64, cur_i64) = row.map_err(db_err)?;
        let head = u64::try_from(head_i64.max(0)).unwrap_or(0);
        if head == 0 {
            continue;
        }
        let cur = u64::try_from(cur_i64.max(0)).unwrap_or(0);
        if let Some(&seq) = since.get(&peer_id) {
            if seq >= 1 && seq <= head && seq > cur {
                advances.push((peer_id, seq));
            }
        }
    }
    Ok(advances)
}

fn record_snapshot_covers_tx(
    tx: &Transaction<'_>,
    auth: &AuthContext,
    covers: &BTreeMap<String, u64>,
) -> Result<(), ApiError> {
    tx.execute(
        "DELETE FROM snapshot_covers WHERE account_id = ?1 AND device_id = ?2",
        params![auth.account_id, auth.device_id],
    )
    .map_err(db_err)?;
    for (peer_id, &seq) in covers {
        if peer_id == &auth.device_id {
            continue;
        }
        let peer_info: Option<(bool, i64)> = tx
            .query_row(
                "SELECT d.retired_at IS NOT NULL,
                        COALESCE((SELECT MAX(i.seq) FROM items i WHERE i.account_id = d.account_id AND i.device_id = d.id), 0)
                 FROM devices d
                 WHERE d.account_id = ?1 AND d.id = ?2",
                params![auth.account_id, peer_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        let Some((is_retired, peer_head_i64)) = peer_info else {
            continue;
        };
        let seq_i64 = i64::try_from(seq)
            .map_err(|_| ApiError::bad_request("X-Canopy-Covers sequence number out of range"))?;
        tx.execute(
            "INSERT INTO snapshot_covers (account_id, device_id, peer_id, seq)
             VALUES (?1, ?2, ?3, ?4)",
            params![auth.account_id, auth.device_id, peer_id, seq_i64],
        )
        .map_err(db_err)?;
        let peer_head = u64::try_from(peer_head_i64.max(0)).unwrap_or(0);
        if is_retired && peer_head > 0 {
            let capped = seq.min(peer_head);
            let capped_i64 = i64::try_from(capped)
                .map_err(|_| ApiError::internal("cursor exceeds SQLite range"))?;
            tx.execute(
                "INSERT INTO device_cursors (account_id, device_id, peer_id, seq)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(account_id, device_id, peer_id) DO UPDATE
                   SET seq = MAX(device_cursors.seq, excluded.seq)",
                params![auth.account_id, auth.device_id, peer_id, capped_i64],
            )
            .map_err(db_err)?;
        }
    }
    Ok(())
}

fn find_prunable_retired_streams_tx(
    tx: &Transaction<'_>,
    account_id: &str,
) -> Result<Vec<(String, u64)>, ApiError> {
    let active_count: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM devices WHERE account_id = ?1 AND retired_at IS NULL",
            params![account_id],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if active_count < 1 {
        return Ok(Vec::new());
    }
    let overhead_i64 = ITEM_ROW_OVERHEAD_BYTES as i64;
    let mut stmt = tx
        .prepare(
            "WITH retired_heads AS (
                 SELECT r.id AS id,
                        MAX(i.seq) AS head,
                        SUM(LENGTH(i.body) + ?2) AS bytes
                 FROM devices r
                 JOIN items i
                   ON i.account_id = r.account_id AND i.device_id = r.id
                 WHERE r.account_id = ?1
                   AND r.retired_at IS NOT NULL
                 GROUP BY r.id
             )
             SELECT rh.id, rh.bytes
             FROM retired_heads rh
             WHERE EXISTS (
                 SELECT 1
                 FROM snapshot_covers sc
                 JOIN devices s
                   ON s.account_id = sc.account_id AND s.id = sc.device_id
                 WHERE sc.account_id = ?1
                   AND sc.peer_id = rh.id
                   AND s.retired_at IS NULL
                   AND sc.seq >= rh.head
             )
             AND NOT EXISTS (
                 SELECT 1
                 FROM devices a
                 LEFT JOIN device_cursors dc
                   ON dc.account_id = a.account_id
                  AND dc.device_id = a.id
                  AND dc.peer_id = rh.id
                 WHERE a.account_id = ?1
                   AND a.retired_at IS NULL
                   AND COALESCE(dc.seq, 0) < rh.head
             )
             ORDER BY rh.id ASC",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![account_id, overhead_i64], |r| {
            let id: String = r.get(0)?;
            let bytes_i64: i64 = r.get(1)?;
            Ok((id, u64::try_from(bytes_i64.max(0)).unwrap_or(0)))
        })
        .map_err(db_err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db_err)?;
    Ok(rows)
}

fn delete_retired_streams_tx(
    tx: &Transaction<'_>,
    account_id: &str,
    prunable: &[(String, u64)],
) -> Result<(), ApiError> {
    for (retired_id, _) in prunable {
        tx.execute(
            "DELETE FROM items WHERE account_id = ?1 AND device_id = ?2",
            params![account_id, retired_id],
        )
        .map_err(db_err)?;
        tx.execute(
            "DELETE FROM device_cursors WHERE account_id = ?1 AND peer_id = ?2",
            params![account_id, retired_id],
        )
        .map_err(db_err)?;
        tx.execute(
            "DELETE FROM snapshot_covers WHERE account_id = ?1 AND peer_id = ?2",
            params![account_id, retired_id],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

fn prune_covered_retired_streams_tx(
    tx: &Transaction<'_>,
    account_id: &str,
) -> Result<usize, ApiError> {
    let prunable = find_prunable_retired_streams_tx(tx, account_id)?;
    if prunable.is_empty() {
        return Ok(0);
    }
    delete_retired_streams_tx(tx, account_id, &prunable)?;
    let reclaimed = prunable
        .iter()
        .fold(0u64, |acc, (_, bytes)| acc.saturating_add(*bytes));
    let reclaimed_i64 = i64::try_from(reclaimed).unwrap_or(i64::MAX);
    tx.execute(
        "UPDATE accounts SET used_bytes = MAX(0, used_bytes - ?1) WHERE id = ?2",
        params![reclaimed_i64, account_id],
    )
    .map_err(db_err)?;
    Ok(prunable.len())
}

fn session_revoked_error(
    conn: &Connection,
    token_hash: &[u8; 32],
    now: i64,
) -> Result<ApiError, ApiError> {
    let reason: Option<String> = conn
        .query_row(
            "SELECT reason FROM revoked_sessions WHERE token_hash = ?1 AND expires_at >= ?2",
            params![token_hash.as_slice(), now],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    match reason.as_deref() {
        Some("wiped") => Ok(ApiError::gone("account was reset")),
        Some("password_changed") => Ok(ApiError::unauthorized_code(
            ERROR_CODE_PASSWORD_CHANGED,
            "password was changed",
        )),
        _ => Ok(ApiError::unauthorized("invalid or revoked token")),
    }
}

fn ensure_device_id_unused(
    tx: &Transaction<'_>,
    account_id: &str,
    device_id: &DeviceId,
) -> Result<(), ApiError> {
    let exists: bool = tx
        .query_row(
            "SELECT 1 FROM devices WHERE account_id = ?1 AND id = ?2",
            params![account_id, device_id.as_str()],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if exists {
        return Err(ApiError::conflict("device_id already registered"));
    }
    Ok(())
}

fn ensure_device_slot_tx(
    tx: &Transaction<'_>,
    account_id: &str,
    max_devices: usize,
    incoming_bytes: u64,
) -> Result<(), ApiError> {
    let cap = max_devices.max(1);
    let active_i64: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM devices WHERE account_id = ?1 AND retired_at IS NULL",
            params![account_id],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    let active = usize::try_from(active_i64.max(0)).unwrap_or(usize::MAX);
    if active >= cap {
        return Err(ApiError::insufficient_storage(
            "account device limit reached",
        ));
    }

    let (used_bytes_i64, quota_bytes_i64): (i64, i64) = tx
        .query_row(
            "SELECT used_bytes, quota_bytes FROM accounts WHERE id = ?1",
            params![account_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db_err)?
        .ok_or_else(|| ApiError::unauthorized("account not found"))?;
    let mut used_bytes = u64::try_from(used_bytes_i64.max(0)).unwrap_or(0);
    let quota_bytes = u64::try_from(quota_bytes_i64.max(0)).unwrap_or(0);

    let total_i64: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM devices WHERE account_id = ?1",
            params![account_id],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    let mut total = usize::try_from(total_i64.max(0)).unwrap_or(usize::MAX);
    while total >= cap || used_bytes.saturating_add(incoming_bytes) > quota_bytes {
        let Some((prune_id, meta_len_i64)) = find_oldest_empty_retired_device_tx(tx, account_id)?
        else {
            break;
        };
        let reclaimed = prune_retired_device_tx(tx, account_id, &prune_id, meta_len_i64)?;
        used_bytes = used_bytes.saturating_sub(reclaimed);
        total -= 1;
    }
    Ok(())
}

fn find_oldest_empty_retired_device_tx(
    tx: &Transaction<'_>,
    account_id: &str,
) -> Result<Option<(String, i64)>, ApiError> {
    tx.query_row(
        "SELECT d.id, LENGTH(d.meta)
         FROM devices d
         WHERE d.account_id = ?1
           AND d.retired_at IS NOT NULL
           AND NOT EXISTS (
               SELECT 1 FROM items i
               WHERE i.account_id = d.account_id AND i.device_id = d.id
           )
         ORDER BY d.retired_at ASC, d.created_at ASC, d.id ASC
         LIMIT 1",
        params![account_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(db_err)
}

fn prune_retired_device_tx(
    tx: &Transaction<'_>,
    account_id: &str,
    prune_id: &str,
    meta_len_i64: i64,
) -> Result<u64, ApiError> {
    tx.execute(
        "DELETE FROM devices WHERE account_id = ?1 AND id = ?2",
        params![account_id, prune_id],
    )
    .map_err(db_err)?;
    let reclaimed =
        DEVICE_ROW_OVERHEAD_BYTES.saturating_add(u64::try_from(meta_len_i64.max(0)).unwrap_or(0));
    let reclaimed_i64 = i64::try_from(reclaimed).unwrap_or(i64::MAX);
    tx.execute(
        "UPDATE accounts SET used_bytes = MAX(0, used_bytes - ?1) WHERE id = ?2",
        params![reclaimed_i64, account_id],
    )
    .map_err(db_err)?;
    Ok(reclaimed)
}

fn charge_account_quota_tx(
    tx: &Transaction<'_>,
    account_id: &str,
    reclaimed: u64,
    added: u64,
    allow_shrink: bool,
) -> Result<(), ApiError> {
    let (used_bytes_i64, quota_bytes_i64): (i64, i64) = tx
        .query_row(
            "SELECT used_bytes, quota_bytes FROM accounts WHERE id = ?1",
            params![account_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db_err)?
        .ok_or_else(|| ApiError::unauthorized("account not found"))?;
    let used_bytes = u64::try_from(used_bytes_i64.max(0)).unwrap_or(0);
    let quota_bytes = u64::try_from(quota_bytes_i64.max(0)).unwrap_or(0);
    let new_used = used_bytes
        .saturating_sub(reclaimed)
        .checked_add(added)
        .ok_or_else(|| ApiError::insufficient_storage("account quota exceeded"))?;
    let within_quota = new_used <= quota_bytes || (allow_shrink && new_used < used_bytes);
    if !within_quota {
        return Err(ApiError::insufficient_storage("account quota exceeded"));
    }
    let new_used_i64 = i64::try_from(new_used)
        .map_err(|_| ApiError::internal("used_bytes exceeds SQLite range"))?;
    tx.execute(
        "UPDATE accounts SET used_bytes = ?1 WHERE id = ?2",
        params![new_used_i64, account_id],
    )
    .map_err(db_err)?;
    Ok(())
}

fn list_devices_conn(conn: &Connection, account_id: &str) -> Result<Vec<DeviceView>, ApiError> {
    let mut stmt = conn
        .prepare(
            "SELECT d.id, d.meta, d.created_at, d.last_seen_at, d.retired_at,
                    CASE WHEN d.retired_at IS NOT NULL
                         THEN COALESCE((SELECT MAX(i.seq) FROM items i WHERE i.account_id = d.account_id AND i.device_id = d.id), 0)
                         ELSE 0
                    END
             FROM devices d
             WHERE d.account_id = ?1
             ORDER BY d.created_at ASC, d.id ASC",
        )
        .map_err(db_err)?;
    let devices = stmt
        .query_map(params![account_id], |r| {
            let meta: Vec<u8> = r.get(1)?;
            let retired_at: Option<i64> = r.get(4)?;
            let head_i64: i64 = r.get(5)?;
            Ok(DeviceView {
                id: r.get(0)?,
                meta: BASE64URL_NOPAD.encode(&meta),
                created_at: r.get(2)?,
                last_seen_at: r.get(3)?,
                retired: retired_at.is_some(),
                stream_head: u64::try_from(head_i64.max(0)).unwrap_or(0),
            })
        })
        .map_err(db_err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db_err)?;
    Ok(devices)
}

fn db_err(err: rusqlite::Error) -> ApiError {
    ApiError::from(anyhow::Error::from(err))
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
