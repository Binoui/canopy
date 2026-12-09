use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use data_encoding::BASE64URL_NOPAD;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::{
    address::WebOrigin,
    browser::{
        ledger::{Hlc, SealedId, SealedRow, SealedValue, Stamp},
        DeviceId,
    },
    secret::Secret,
};

use super::{
    rank::ItemUid,
    seal,
    store::{self, VaultInner, SAVED},
    Logins, LoginsError, Result,
};

const AAD_DOMAIN: &[u8] = b"canopy-sync/v1/logins";
const ACCOUNT_TAG_DOMAIN: &[u8] = b"canopy-logins-account";
const SEAL_VERSION: u8 = 1;
const NONCE_LEN: usize = 24;
const AEAD_TAG_LEN: usize = 16;

pub(crate) const RECORD_VERSION: u32 = 1;

pub(crate) struct LoginsKey {
    account: [u8; 16],
    account_tag: u32,
    epoch: u32,
    key: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for LoginsKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LoginsKey(..)")
    }
}

impl LoginsKey {
    pub(crate) fn new(account: [u8; 16], epoch: u32, key: Zeroizing<[u8; 32]>) -> Self {
        let mut hash = Sha256::new();
        hash.update(ACCOUNT_TAG_DOMAIN);
        hash.update(account);
        let digest = hash.finalize();
        let account_tag = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
        Self {
            account,
            account_tag,
            epoch,
            key,
        }
    }

    pub(crate) fn account(&self) -> [u8; 16] {
        self.account
    }

    pub(crate) fn epoch(&self) -> u32 {
        self.epoch
    }

    pub(crate) fn tag(&self) -> Tag {
        Tag {
            account_tag: self.account_tag,
            epoch: self.epoch,
        }
    }

    #[cfg(test)]
    pub(crate) fn key_bytes(&self) -> &[u8; 32] {
        &self.key
    }

    pub(crate) fn seal(&self, uid: ItemUid, stamp: Stamp, plain: &[u8]) -> Result<SealedValue> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|_| LoginsError::Corrupt)?;
        let aad = logins_aad(&self.account, self.epoch, uid, stamp);
        let cipher = XChaCha20Poly1305::new((&*self.key).into());
        let ciphertext = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plain,
                    aad: &aad,
                },
            )
            .map_err(|_| LoginsError::Corrupt)?;
        let mut raw = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        raw.extend_from_slice(&nonce);
        raw.extend_from_slice(&ciphertext);
        let encoded = BASE64URL_NOPAD.encode(&raw);
        SealedValue::from_sealed_parts(self.account_tag, self.epoch, &encoded)
            .map_err(|_| LoginsError::Corrupt)
    }

    pub(crate) fn open(
        &self,
        uid: ItemUid,
        stamp: Stamp,
        value: &SealedValue,
    ) -> Result<Zeroizing<Vec<u8>>> {
        if value.tag() != (self.account_tag, self.epoch) {
            return Err(LoginsError::Corrupt);
        }
        let raw = BASE64URL_NOPAD
            .decode(value.ciphertext_b64().as_bytes())
            .map_err(|_| LoginsError::Corrupt)?;
        if raw.len() < NONCE_LEN + AEAD_TAG_LEN {
            return Err(LoginsError::Corrupt);
        }
        let aad = logins_aad(&self.account, self.epoch, uid, stamp);
        let cipher = XChaCha20Poly1305::new((&*self.key).into());
        let plaintext = cipher
            .decrypt(
                XNonce::from_slice(&raw[..NONCE_LEN]),
                Payload {
                    msg: &raw[NONCE_LEN..],
                    aad: &aad,
                },
            )
            .map_err(|_| LoginsError::Corrupt)?;
        Ok(Zeroizing::new(plaintext))
    }
}

fn push_field(aad: &mut Vec<u8>, bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).expect("AAD field fits in u32");
    aad.extend_from_slice(&len.to_be_bytes());
    aad.extend_from_slice(bytes);
}

fn logins_aad(account: &[u8; 16], epoch: u32, uid: ItemUid, stamp: Stamp) -> Vec<u8> {
    let device = stamp.device.to_string();
    let mut aad = Vec::with_capacity(
        4 + AAD_DOMAIN.len() + 1 + 4 + 16 + 4 + 4 + 16 + 8 + 4 + 4 + device.len(),
    );
    push_field(&mut aad, AAD_DOMAIN);
    aad.push(SEAL_VERSION);
    push_field(&mut aad, account);
    aad.extend_from_slice(&epoch.to_be_bytes());
    push_field(&mut aad, &uid.0);
    aad.extend_from_slice(&stamp.ms.to_be_bytes());
    aad.extend_from_slice(&stamp.n.to_be_bytes());
    push_field(&mut aad, device.as_bytes());
    aad
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Record {
    Login {
        origin: WebOrigin,
        username: String,
        password: Option<Secret>,
        made_ms: i64,
        gone_ms: Option<i64>,
    },
    Never {
        origin: WebOrigin,
        made_ms: i64,
        gone_ms: Option<i64>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Plain {
    Read(Record),
    TooNew,
}

#[derive(Serialize)]
struct WireLogin<'a> {
    v: u32,
    kind: &'static str,
    o: &'a str,
    u: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    p: Option<&'a str>,
    made: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    gone: Option<i64>,
}

#[derive(Serialize)]
struct WireNever<'a> {
    v: u32,
    kind: &'static str,
    o: &'a str,
    made: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    gone: Option<i64>,
}

#[derive(Deserialize)]
struct VersionHeader {
    v: u32,
}

#[derive(Deserialize)]
struct WireRecord {
    kind: String,
    o: String,
    u: Option<String>,
    p: Option<String>,
    made: i64,
    gone: Option<i64>,
}

pub(crate) fn to_plain(record: &Record) -> Result<Zeroizing<Vec<u8>>> {
    let mut buf = Zeroizing::new(Vec::with_capacity(128));
    match record {
        Record::Login {
            origin,
            username,
            password,
            made_ms,
            gone_ms,
        } => {
            let wire = WireLogin {
                v: RECORD_VERSION,
                kind: "login",
                o: origin.as_str(),
                u: username.as_str(),
                p: if gone_ms.is_some() {
                    None
                } else {
                    password.as_ref().map(Secret::expose)
                },
                made: *made_ms,
                gone: *gone_ms,
            };
            serde_json::to_writer(&mut *buf, &wire).map_err(|_| LoginsError::Corrupt)?;
        }
        Record::Never {
            origin,
            made_ms,
            gone_ms,
        } => {
            let wire = WireNever {
                v: RECORD_VERSION,
                kind: "never",
                o: origin.as_str(),
                made: *made_ms,
                gone: *gone_ms,
            };
            serde_json::to_writer(&mut *buf, &wire).map_err(|_| LoginsError::Corrupt)?;
        }
    }
    Ok(buf)
}

pub(crate) fn from_plain(bytes: &[u8]) -> Result<Plain> {
    let header: VersionHeader = serde_json::from_slice(bytes).map_err(|_| LoginsError::Corrupt)?;
    if header.v == 0 {
        return Err(LoginsError::Corrupt);
    }
    if header.v > RECORD_VERSION {
        return Ok(Plain::TooNew);
    }
    let mut wire: WireRecord = serde_json::from_slice(bytes).map_err(|_| LoginsError::Corrupt)?;
    match wire.kind.as_str() {
        "login" => {
            let origin = store::parse_origin(&wire.o)?;
            let username = wire.u.ok_or(LoginsError::Corrupt)?;
            let password = if wire.gone.is_some() {
                if let Some(mut extra) = wire.p.take() {
                    extra.zeroize();
                }
                None
            } else {
                let raw = wire.p.take().ok_or(LoginsError::Corrupt)?;
                Some(Secret::new(raw))
            };
            Ok(Plain::Read(Record::Login {
                origin,
                username,
                password,
                made_ms: wire.made,
                gone_ms: wire.gone,
            }))
        }
        "never" => {
            if let Some(mut extra) = wire.p.take() {
                extra.zeroize();
            }
            let origin = store::parse_origin(&wire.o)?;
            Ok(Plain::Read(Record::Never {
                origin,
                made_ms: wire.made,
                gone_ms: wire.gone,
            }))
        }
        _ => {
            if let Some(mut extra) = wire.p.take() {
                extra.zeroize();
            }
            Err(LoginsError::Corrupt)
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Tag {
    pub account_tag: u32,
    pub epoch: u32,
}

impl Tag {
    pub(crate) fn from_value(value: &SealedValue) -> Self {
        let (account_tag, epoch) = value.tag();
        Self { account_tag, epoch }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Hold {
    NewerEpoch,
    Stale,
    TooNew,
    Corrupt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Verdict {
    Agree,
    Absorb,
    Put,
    Hold(Hold),
    Forget,
}

pub(crate) fn judge(local: Option<Stamp>, ledger: Option<(Stamp, Tag)>, key: &Tag) -> Verdict {
    match (local, ledger) {
        (None, None) => Verdict::Agree,
        (None, Some((_, tag))) => {
            if tag.account_tag != key.account_tag {
                Verdict::Forget
            } else if tag.epoch > key.epoch {
                Verdict::Hold(Hold::NewerEpoch)
            } else if tag.epoch < key.epoch {
                Verdict::Hold(Hold::Stale)
            } else {
                Verdict::Absorb
            }
        }
        (Some(_), None) => Verdict::Put,
        (Some(l), Some((s, tag))) => {
            if tag.account_tag != key.account_tag {
                Verdict::Put
            } else if tag.epoch > key.epoch {
                Verdict::Hold(Hold::NewerEpoch)
            } else {
                match s.cmp(&l) {
                    Ordering::Greater => {
                        if tag.epoch == key.epoch {
                            Verdict::Absorb
                        } else {
                            Verdict::Hold(Hold::Stale)
                        }
                    }
                    Ordering::Less => Verdict::Put,
                    Ordering::Equal => {
                        if tag.epoch < key.epoch {
                            Verdict::Put
                        } else {
                            Verdict::Agree
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Default, Eq, PartialEq)]
pub(crate) struct Exchange {
    pub put: Vec<SealedRow>,
    pub forget: Vec<SealedId>,
    pub absorbed: bool,
}

enum OpenOutcome {
    Ready(ItemUid, Stamp, Record),
    Held(Hold),
}

fn open_row(key: &LoginsKey, row: &SealedRow) -> OpenOutcome {
    let uid = ItemUid(row.id.0);
    let Ok(plain_bytes) = key.open(uid, row.stamp, &row.value) else {
        return OpenOutcome::Held(Hold::Corrupt);
    };
    match from_plain(&plain_bytes) {
        Ok(Plain::Read(record)) => OpenOutcome::Ready(uid, row.stamp, record),
        Ok(Plain::TooNew) => OpenOutcome::Held(Hold::TooNew),
        Err(_) => OpenOutcome::Held(Hold::Corrupt),
    }
}

impl Logins {
    pub(crate) fn reconcile(&self, key: &LoginsKey, ledger: &[SealedRow]) -> Result<Exchange> {
        let mut inner = self.lock();
        let local_heads = load_local_heads(&inner)?;
        let ledger_map: BTreeMap<ItemUid, &SealedRow> =
            ledger.iter().map(|row| (ItemUid(row.id.0), row)).collect();

        let all_uids: BTreeSet<ItemUid> = local_heads
            .keys()
            .copied()
            .chain(ledger_map.keys().copied())
            .collect();

        let key_tag = key.tag();
        let mut to_absorb_raw = Vec::new();
        let mut to_put = BTreeSet::new();
        let mut to_forget = Vec::new();
        let mut held = 0usize;

        for uid in all_uids {
            let local = local_heads.get(&uid).copied();
            let led = ledger_map.get(&uid).copied();
            match judge(
                local,
                led.map(|row| (row.stamp, Tag::from_value(&row.value))),
                &key_tag,
            ) {
                Verdict::Agree => {}
                Verdict::Absorb => {
                    if let Some(row) = led {
                        to_absorb_raw.push(row);
                    }
                }
                Verdict::Put => {
                    to_put.insert(uid);
                }
                Verdict::Hold(_) => {
                    held += 1;
                }
                Verdict::Forget => {
                    to_forget.push(SealedId(uid.0));
                }
            }
        }

        let mut opened_absorbs = Vec::with_capacity(to_absorb_raw.len());
        for row in to_absorb_raw {
            match open_row(key, row) {
                OpenOutcome::Ready(uid, stamp, record) => {
                    opened_absorbs.push((uid, stamp, record));
                }
                OpenOutcome::Held(_reason) => {
                    held += 1;
                }
            }
        }

        if opened_absorbs.is_empty() && to_put.is_empty() {
            inner.held = held;
            return Ok(Exchange {
                put: Vec::new(),
                forget: to_forget,
                absorbed: false,
            });
        }

        let (put, mutated) = inner.run_tx(|inner, clock| {
            let mut mutated = false;
            for (uid, stamp, record) in &opened_absorbs {
                clock.observe(*stamp);
                absorb_record(inner, *uid, *stamp, record)?;
                mutated = true;
            }

            if !opened_absorbs.is_empty() {
                let collapsed = collapse_duplicates(inner, clock)?;
                if !collapsed.is_empty() {
                    mutated = true;
                    for uid in collapsed {
                        to_put.insert(uid);
                    }
                }
            }

            let mut put = Vec::with_capacity(to_put.len());
            for uid in &to_put {
                let Some((stamp, record)) = load_syncable_record(inner, *uid)? else {
                    continue;
                };
                let plain = to_plain(&record)?;
                let value = key.seal(*uid, stamp, &plain)?;
                put.push(SealedRow {
                    id: SealedId(uid.0),
                    stamp,
                    value,
                });
            }

            Ok((put, mutated))
        })?;

        inner.held = held;
        if mutated {
            inner.revision += 1;
        }
        Ok(Exchange {
            put,
            forget: to_forget,
            absorbed: mutated,
        })
    }
}

fn load_local_heads(inner: &VaultInner) -> Result<BTreeMap<ItemUid, Stamp>> {
    let mut stmt = inner.db.prepare(
        "SELECT uid, stamp_ms, stamp_n, stamp_dev
         FROM items
         WHERE uid IS NOT NULL",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, u32>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut heads = BTreeMap::new();
    for (uid_raw, ms, n, dev_raw) in rows {
        let uid = ItemUid(
            uid_raw
                .as_slice()
                .try_into()
                .map_err(|_| LoginsError::Corrupt)?,
        );
        let device: DeviceId = dev_raw.parse().map_err(|_| LoginsError::Corrupt)?;
        heads.insert(
            uid,
            Stamp {
                ms,
                n,
                device,
                cut: false,
            },
        );
    }
    Ok(heads)
}

fn absorb_record(
    inner: &mut VaultInner,
    uid: ItemUid,
    stamp: Stamp,
    record: &Record,
) -> Result<()> {
    let existing: Option<i64> = inner
        .db
        .query_row(
            "SELECT id FROM items WHERE uid = ?1",
            [uid.0.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    let dev = stamp.device.to_string();
    match record {
        Record::Login {
            origin,
            username,
            password,
            made_ms,
            gone_ms,
        } => {
            let sealed = if gone_ms.is_some() {
                None
            } else {
                let pw = password.as_ref().ok_or(LoginsError::Corrupt)?;
                let vault_key = inner.vault_key()?;
                Some(seal::seal_local(&vault_key, origin, username, pw)?)
            };
            if let Some(id) = existing {
                inner.db.execute(
                    "UPDATE items
                     SET kind='login', source=?1, origin=?2, username=?3, sealed=?4,
                         made_ms=?5, gone_ms=?6, stamp_ms=?7, stamp_n=?8, stamp_dev=?9
                     WHERE id=?10",
                    params![
                        SAVED,
                        origin.as_str(),
                        username,
                        sealed,
                        made_ms,
                        gone_ms,
                        stamp.ms,
                        stamp.n,
                        dev,
                        id
                    ],
                )?;
            } else {
                inner.db.execute(
                    "INSERT INTO items(
                        uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                        last_used, stamp_ms, stamp_n, stamp_dev
                     ) VALUES(?1, 'login', ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, ?10)",
                    params![
                        uid.0.as_slice(),
                        SAVED,
                        origin.as_str(),
                        username,
                        sealed,
                        made_ms,
                        gone_ms,
                        stamp.ms,
                        stamp.n,
                        dev
                    ],
                )?;
            }
            if let Some(gone) = gone_ms {
                inner.db.execute(
                    "UPDATE items SET sealed=NULL, gone_ms=?1
                     WHERE kind='login' AND source != ?2 AND origin=?3 AND username=?4 AND gone_ms IS NULL",
                    params![gone, SAVED, origin.as_str(), username],
                )?;
            }
        }
        Record::Never {
            origin,
            made_ms,
            gone_ms,
        } => {
            if let Some(id) = existing {
                inner.db.execute(
                    "UPDATE items
                     SET kind='never', source='', origin=?1, username='', sealed=NULL,
                         made_ms=?2, gone_ms=?3, stamp_ms=?4, stamp_n=?5, stamp_dev=?6
                     WHERE id=?7",
                    params![
                        origin.as_str(),
                        made_ms,
                        gone_ms,
                        stamp.ms,
                        stamp.n,
                        dev,
                        id
                    ],
                )?;
            } else {
                inner.db.execute(
                    "INSERT INTO items(
                        uid, kind, source, origin, username, sealed, made_ms, gone_ms,
                        last_used, stamp_ms, stamp_n, stamp_dev
                     ) VALUES(?1, 'never', '', ?2, '', NULL, ?3, ?4, 0, ?5, ?6, ?7)",
                    params![
                        uid.0.as_slice(),
                        origin.as_str(),
                        made_ms,
                        gone_ms,
                        stamp.ms,
                        stamp.n,
                        dev
                    ],
                )?;
            }
        }
    }
    Ok(())
}

struct LiveLoginDup {
    id: i64,
    uid: ItemUid,
    origin: WebOrigin,
    username: String,
    sealed: Option<Vec<u8>>,
    stamp: Stamp,
}

struct LiveNeverDup {
    id: i64,
    uid: ItemUid,
    stamp: Stamp,
}

fn collapse_duplicates(inner: &mut VaultInner, clock: &mut Hlc) -> Result<Vec<ItemUid>> {
    let mut tombstoned = Vec::new();
    let now = store::now_ms();

    let login_groups: BTreeMap<(String, String), Vec<LiveLoginDup>> = {
        let mut stmt = inner.db.prepare(
            "SELECT id, uid, origin, username, sealed, stamp_ms, stamp_n, stamp_dev
             FROM items
             WHERE kind='login' AND source=?1 AND gone_ms IS NULL AND uid IS NOT NULL",
        )?;
        let raw = stmt
            .query_map([SAVED], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<Vec<u8>>>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, u32>(6)?,
                    r.get::<_, String>(7)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut groups: BTreeMap<(String, String), Vec<LiveLoginDup>> = BTreeMap::new();
        for (id, uid_raw, origin_raw, username, sealed, ms, n, dev_raw) in raw {
            let uid = ItemUid(
                uid_raw
                    .as_slice()
                    .try_into()
                    .map_err(|_| LoginsError::Corrupt)?,
            );
            let origin = store::parse_origin(&origin_raw)?;
            let device: DeviceId = dev_raw.parse().map_err(|_| LoginsError::Corrupt)?;
            groups
                .entry((origin_raw, username.clone()))
                .or_default()
                .push(LiveLoginDup {
                    id,
                    uid,
                    origin,
                    username,
                    sealed,
                    stamp: Stamp {
                        ms,
                        n,
                        device,
                        cut: false,
                    },
                });
        }
        groups
    };

    let has_login_dups = login_groups.values().any(|g| g.len() > 1);
    if has_login_dups {
        let vault_key = inner.vault_key()?;
        for mut group in login_groups.into_values() {
            if group.len() <= 1 {
                continue;
            }
            group.sort_by(|a, b| b.stamp.cmp(&a.stamp).then_with(|| b.uid.cmp(&a.uid)));
            let mut kept_passwords: Vec<Secret> = Vec::new();
            for row in group {
                let Some(sealed_bytes) = row.sealed.as_deref() else {
                    continue;
                };
                let Ok(password) =
                    seal::open_local(&vault_key, &row.origin, &row.username, sealed_bytes)
                else {
                    continue;
                };
                if kept_passwords
                    .iter()
                    .any(|kept| kept.expose() == password.expose())
                {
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
                            row.id
                        ],
                    )?;
                    tombstoned.push(row.uid);
                } else {
                    kept_passwords.push(password);
                }
            }
        }
    }

    let never_groups: BTreeMap<String, Vec<LiveNeverDup>> = {
        let mut stmt = inner.db.prepare(
            "SELECT id, uid, origin, stamp_ms, stamp_n, stamp_dev
             FROM items
             WHERE kind='never' AND gone_ms IS NULL AND uid IS NOT NULL",
        )?;
        let raw = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, u32>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut groups: BTreeMap<String, Vec<LiveNeverDup>> = BTreeMap::new();
        for (id, uid_raw, origin_raw, ms, n, dev_raw) in raw {
            let uid = ItemUid(
                uid_raw
                    .as_slice()
                    .try_into()
                    .map_err(|_| LoginsError::Corrupt)?,
            );
            let device: DeviceId = dev_raw.parse().map_err(|_| LoginsError::Corrupt)?;
            groups.entry(origin_raw).or_default().push(LiveNeverDup {
                id,
                uid,
                stamp: Stamp {
                    ms,
                    n,
                    device,
                    cut: false,
                },
            });
        }
        groups
    };

    for mut group in never_groups.into_values() {
        if group.len() <= 1 {
            continue;
        }
        group.sort_by(|a, b| b.stamp.cmp(&a.stamp).then_with(|| b.uid.cmp(&a.uid)));
        for loser in group.into_iter().skip(1) {
            let stamp = clock.issue(now);
            inner.db.execute(
                "UPDATE items
                 SET gone_ms=?1, stamp_ms=?2, stamp_n=?3, stamp_dev=?4
                 WHERE id=?5",
                params![
                    stamp.ms,
                    stamp.ms,
                    stamp.n,
                    stamp.device.to_string(),
                    loser.id
                ],
            )?;
            tombstoned.push(loser.uid);
        }
    }

    Ok(tombstoned)
}

fn load_syncable_record(inner: &mut VaultInner, uid: ItemUid) -> Result<Option<(Stamp, Record)>> {
    let row = inner
        .db
        .query_row(
            "SELECT kind, origin, username, sealed, made_ms, gone_ms, stamp_ms, stamp_n, stamp_dev
             FROM items
             WHERE uid = ?1",
            [uid.0.as_slice()],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<Vec<u8>>>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, u32>(7)?,
                    r.get::<_, String>(8)?,
                ))
            },
        )
        .optional()?;
    let Some((kind, origin_raw, username, sealed, made_ms, gone_ms, ms, n, dev_raw)) = row else {
        return Ok(None);
    };
    let origin = store::parse_origin(&origin_raw)?;
    let device: DeviceId = dev_raw.parse().map_err(|_| LoginsError::Corrupt)?;
    let stamp = Stamp {
        ms,
        n,
        device,
        cut: false,
    };
    let record = match kind.as_str() {
        "login" => {
            let password = if gone_ms.is_some() {
                None
            } else {
                let sealed_bytes = sealed.ok_or(LoginsError::Corrupt)?;
                let vault_key = inner.vault_key()?;
                Some(seal::open_local(
                    &vault_key,
                    &origin,
                    &username,
                    &sealed_bytes,
                )?)
            };
            Record::Login {
                origin,
                username,
                password,
                made_ms,
                gone_ms,
            }
        }
        "never" => Record::Never {
            origin,
            made_ms,
            gone_ms,
        },
        _ => return Err(LoginsError::Corrupt),
    };
    Ok(Some((stamp, record)))
}
