CREATE TABLE IF NOT EXISTS accounts (
    id TEXT PRIMARY KEY,
    email TEXT NOT NULL UNIQUE COLLATE NOCASE,
    kdf TEXT NOT NULL,
    auth_hash TEXT NOT NULL,
    wrapped_key BLOB NOT NULL,
    key_epoch INTEGER NOT NULL DEFAULT 1,
    cred_version INTEGER NOT NULL DEFAULT 1,
    recovery_auth_hash TEXT,
    recovery_wrapped_key BLOB,
    quota_bytes INTEGER NOT NULL,
    used_bytes INTEGER NOT NULL DEFAULT 0,
    asset_used_bytes INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    verified_at INTEGER
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash BLOB PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_sessions_account_device
    ON sessions(account_id, device_id);

CREATE TABLE IF NOT EXISTS revoked_sessions (
    token_hash BLOB PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    reason TEXT NOT NULL CHECK (reason IN ('wiped', 'password_changed')),
    expires_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_revoked_sessions_expires
    ON revoked_sessions(expires_at);

CREATE TABLE IF NOT EXISTS devices (
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    meta BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER,
    retired_at INTEGER,
    PRIMARY KEY (account_id, id)
);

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

CREATE TABLE IF NOT EXISTS items (
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('batch', 'snapshot')),
    epoch INTEGER NOT NULL,
    body BLOB NOT NULL,
    digest BLOB NOT NULL,
    stored_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, device_id, seq)
);

CREATE TABLE IF NOT EXISTS assets (
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    body BLOB NOT NULL,
    PRIMARY KEY (account_id, id)
);

CREATE TABLE IF NOT EXISTS reset_codes (
    account_id TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    code_hash BLOB NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS reset_tokens (
    token_hash BLOB PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    purpose TEXT NOT NULL CHECK (purpose IN ('recovery', 'wipe_reset')),
    target_epoch INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_reset_tokens_account
    ON reset_tokens(account_id);

CREATE TABLE IF NOT EXISTS invites (
    code_hash BLOB PRIMARY KEY,
    created_at INTEGER NOT NULL,
    used_by TEXT
);
