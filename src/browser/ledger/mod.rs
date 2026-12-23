pub(crate) mod columns;
#[cfg(test)]
mod convergence;
#[cfg(test)]
mod exchange;
#[cfg(feature = "sync")]
mod handoff;
pub(crate) mod merge;
pub(crate) mod project;
#[cfg(test)]
mod scenarios;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use anyhow::{bail, ensure, Context, Result};
#[cfg(test)]
use rusqlite::Connection;
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::json;
use url::Url;

use super::workspace::Record;
use super::{places, Browser, CaptureKind, DeviceId, Seat, SeatMark, TreeId, VisitId};

/// Proof that the caller is the sync engine. A private field keeps `Pages` and `Views` from
/// touching the ledger directly.
#[cfg(feature = "sync")]
pub(crate) use crate::sync::Pass;

#[cfg(not(feature = "sync"))]
#[allow(dead_code)]
pub(crate) struct Pass(());

#[cfg(all(test, not(feature = "sync")))]
#[allow(dead_code)]
impl Pass {
    pub(crate) fn for_test() -> Self {
        Self(())
    }
}

/// Vault binding observed at startup before consulting the database.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VaultBinding {
    Present(DeviceId),
    Empty,
    Unavailable,
}

/// Why this database was signed out, kept until the person signs in again.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Disconnect {
    SignedOut,
    Removed,
    /// Signed out here; the server still lists the device (`sync_revoke`).
    SignOutPending,
}

impl Disconnect {
    fn as_str(self) -> &'static str {
        match self {
            Self::SignedOut => "signed_out",
            Self::Removed => "removed",
            Self::SignOutPending => "sign_out_pending",
        }
    }

    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "signed_out" => Ok(Self::SignedOut),
            "removed" => Ok(Self::Removed),
            "sign_out_pending" => Ok(Self::SignOutPending),
            other => anyhow::bail!("Unknown sync_state.disconnect: {other}"),
        }
    }
}

/// Server's report of this device's own stream head and recent digests.
#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OwnStream {
    pub head: u64,
    pub digests: Vec<(u64, String)>,
}

/// Result of the installation binding check.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Binding {
    Unbound,
    Ok,
    Reenroll { rebind: bool, old: DeviceId },
}

/// Snapshot of `sync_state` relevant to binding and batching.
#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BindingState {
    pub device_id: DeviceId,
    pub enrolled: bool,
    pub bound_to: Option<String>,
    /// The installation (machine and data folder) that enrolled this database, hashed.
    pub installation: Option<String>,
    pub disconnect: Option<Disconnect>,
    pub next_seq: u64,
    pub acked_seq: u64,
}

/// Device directory entry stored in `sync_devices` for UI labels ("On <name>").
#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyncDeviceInfo {
    pub id: DeviceId,
    pub name: String,
    pub kind: DeviceKind,
    pub last_seen_ms: Option<i64>,
    pub retired: bool,
}

/// Hybrid logical clock stamp plus the cycle-repair cut bit. Total order: `(ms, n, device, cut)`.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Stamp {
    pub ms: i64,
    pub n: u32,
    pub device: DeviceId,
    pub cut: bool,
}

impl Stamp {
    #[allow(dead_code)]
    pub(crate) fn repair(self) -> Stamp {
        Stamp { cut: true, ..self }
    }
}

/// Local hybrid logical clock persisted in `sync_state.(hlc_ms, hlc_n)`.
#[allow(dead_code)]
pub(crate) struct Hlc {
    last_ms: i64,
    last_n: u32,
    me: DeviceId,
}

#[allow(dead_code)]
impl Hlc {
    pub(crate) fn new(last_ms: i64, last_n: u32, me: DeviceId) -> Self {
        Self {
            last_ms,
            last_n,
            me,
        }
    }

    pub(crate) fn state(&self) -> (i64, u32) {
        (self.last_ms, self.last_n)
    }

    pub(crate) fn issue(&mut self, wall_ms: i64) -> Stamp {
        let ms = wall_ms.max(self.last_ms);
        let n = if ms == self.last_ms {
            self.last_n + 1
        } else {
            0
        };
        self.last_ms = ms;
        self.last_n = n;
        Stamp {
            ms,
            n,
            device: self.me,
            cut: false,
        }
    }

    pub(crate) fn observe(&mut self, remote: Stamp) {
        if (remote.ms, remote.n) > (self.last_ms, self.last_n) {
            self.last_ms = remote.ms;
            self.last_n = remote.n;
        }
    }
}

#[allow(dead_code)]
pub(crate) const MAX_AHEAD_MS: i64 = 24 * 60 * 60 * 1000;

#[allow(dead_code)]
pub(crate) const BATCH_CAP: usize = 2000;

pub(crate) const BATCH_MAX_BYTES: usize = 1024 * 1024;

pub(crate) const MAX_SYNC_CAPTURE_BYTES: usize = 32 * 1024;

pub(crate) const MAX_SYNC_CAPTURES_TOTAL_BYTES: usize = 2 * 1024 * 1024;

#[allow(dead_code)]
pub(crate) const OUR_READER_VERSION: u32 = 4;

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

/// 16-byte opaque identifier for a sealed register, encoded as 32 lowercase hex chars after `s:`.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct SealedId(pub [u8; 16]);

impl std::fmt::Display for SealedId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl std::str::FromStr for SealedId {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let bytes = s.as_bytes();
        ensure!(
            bytes.len() == 32,
            "Sealed id must be 32 lowercase hex chars"
        );
        let mut out = [0u8; 16];
        for (i, &[hi_byte, lo_byte]) in bytes.as_chunks::<2>().0.iter().enumerate() {
            let hi = hex_nibble(hi_byte).context("Invalid hex in sealed id")?;
            let lo = hex_nibble(lo_byte).context("Invalid hex in sealed id")?;
            out[i] = (hi << 4) | lo;
        }
        Ok(Self(out))
    }
}

const SEALED_CT_MIN: usize = 40;
const SEALED_CT_MAX: usize = 21_800;

/// Opaque sealed payload validated to `<account_tag:08x><epoch:08x>.<base64url_nopad>`.
#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SealedValue(String);

#[allow(dead_code)]
impl SealedValue {
    pub(crate) fn parse(raw: &str) -> Result<Self> {
        let bytes = raw.as_bytes();
        ensure!(
            bytes.len() >= 17 + SEALED_CT_MIN && bytes.len() <= 17 + SEALED_CT_MAX,
            "Invalid sealed value length"
        );
        ensure!(
            bytes[..16].iter().all(|&b| hex_nibble(b).is_some()),
            "Sealed value prefix must be 16 lowercase hex chars"
        );
        ensure!(bytes[16] == b'.', "Missing separator in sealed value");
        ensure!(
            bytes[17..]
                .iter()
                .all(|&b| matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_')),
            "Invalid base64url character in sealed value"
        );
        Ok(Self(raw.to_owned()))
    }

    pub(crate) fn from_sealed_parts(account_tag: u32, epoch: u32, ct_b64: &str) -> Result<Self> {
        Self::parse(&format!("{account_tag:08x}{epoch:08x}.{ct_b64}"))
    }

    pub(crate) fn tag(&self) -> (u32, u32) {
        let account =
            u32::from_str_radix(&self.0[0..8], 16).expect("account tag validated by SealedValue");
        let epoch =
            u32::from_str_radix(&self.0[8..16], 16).expect("epoch validated by SealedValue");
        (account, epoch)
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn ciphertext_b64(&self) -> &str {
        &self.0[17..]
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SealedRow {
    pub id: SealedId,
    pub stamp: Stamp,
    pub value: SealedValue,
}

/// Tree lifetime identifier, minted at birth, detach, and undo, and retired by attach.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct TreeLife(pub String);

#[allow(dead_code)]
impl TreeLife {
    pub(crate) fn derived(page: VisitId, edge: Stamp) -> TreeLife {
        TreeLife(format!("{page}~{}.{}.{}", edge.ms, edge.n, edge.device.0))
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct EventUid(pub String);

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct CaptureUid(pub String);

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Entity {
    Page(VisitId),
    Tree(TreeLife),
    Event(EventUid),
    Capture(CaptureUid),
    Bookmark(Url),
    Declined(String),
    Device(DeviceId),
    Sealed(SealedId),
    Workspace(String),
}

#[allow(dead_code)]
impl Entity {
    pub(crate) fn reader(&self) -> u32 {
        match self {
            Self::Workspace(_) => 4,
            Self::Capture(_) => 3,
            Self::Sealed(_) => 2,
            Self::Page(_)
            | Self::Tree(_)
            | Self::Event(_)
            | Self::Bookmark(_)
            | Self::Declined(_)
            | Self::Device(_) => 1,
        }
    }

    pub(crate) fn encode(&self) -> String {
        match self {
            Self::Workspace(key) => format!("w:{key}"),
            Self::Page(id) => format!("p:{id}"),
            Self::Tree(life) => format!("t:{}", life.0),
            Self::Event(uid) => format!("e:{}", uid.0),
            Self::Capture(uid) => format!("c:{}", uid.0),
            Self::Bookmark(url) => format!("b:{}", url.as_str()),
            Self::Declined(key) => format!("d:{key}"),
            Self::Device(id) => format!("v:{id}"),
            Self::Sealed(id) => format!("s:{id}"),
        }
    }

    pub(crate) fn decode(raw: &str) -> Result<Self> {
        let Some((prefix, rest)) = raw.split_once(':') else {
            bail!("Invalid ledger entity key: {raw}");
        };
        match prefix {
            "w" => Ok(Self::Workspace(rest.to_owned())),
            "p" => Ok(Self::Page(rest.parse().context("Invalid page entity id")?)),
            "t" => {
                anyhow::ensure!(!rest.is_empty(), "Empty tree life entity id");
                Ok(Self::Tree(TreeLife(rest.to_owned())))
            }
            "e" => {
                anyhow::ensure!(!rest.is_empty(), "Empty arrival uid");
                Ok(Self::Event(EventUid(rest.to_owned())))
            }
            "c" => {
                anyhow::ensure!(!rest.is_empty(), "Empty capture uid");
                Ok(Self::Capture(CaptureUid(rest.to_owned())))
            }
            "b" => Ok(Self::Bookmark(
                Url::parse(rest).context("Invalid bookmark entity URL")?,
            )),
            "d" => {
                anyhow::ensure!(!rest.is_empty(), "Empty declined suggestion key");
                Ok(Self::Declined(rest.to_owned()))
            }
            "v" => Ok(Self::Device(
                rest.parse().context("Invalid device entity id")?,
            )),
            "s" => Ok(Self::Sealed(
                rest.parse().context("Invalid sealed entity id")?,
            )),
            _ => bail!("Unknown ledger entity prefix: {prefix}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Field {
    Born,
    Gone,
    Parent,
    Url,
    Title,
    Opened,
    Later,
    Seat,
    Dismissed,
    Settled,
    Origin,
    Name,
    Note,
    Holder,
    Released,
    Library,
    Arrival,
    Capture,
    Bookmark,
    Declined,
    Device,
    Retired,
    Workspace,
    Sealed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Rule {
    LastWriter,
    Earliest,
    Greatest,
    Once,
}

impl Field {
    #[cfg(test)]
    pub(crate) const ALL: &[Field] = &[
        Self::Born,
        Self::Gone,
        Self::Parent,
        Self::Url,
        Self::Title,
        Self::Opened,
        Self::Later,
        Self::Seat,
        Self::Dismissed,
        Self::Settled,
        Self::Origin,
        Self::Name,
        Self::Note,
        Self::Holder,
        Self::Released,
        Self::Library,
        Self::Arrival,
        Self::Capture,
        Self::Bookmark,
        Self::Declined,
        Self::Device,
        Self::Retired,
        Self::Workspace,
        Self::Sealed,
    ];

    pub(crate) fn rule(self) -> Rule {
        match self {
            Self::Opened => Rule::Earliest,
            Self::Released | Self::Gone | Self::Retired | Self::Capture => Rule::Greatest,
            Self::Born | Self::Arrival => Rule::Once,
            Self::Parent
            | Self::Url
            | Self::Title
            | Self::Later
            | Self::Seat
            | Self::Dismissed
            | Self::Settled
            | Self::Origin
            | Self::Name
            | Self::Note
            | Self::Holder
            | Self::Library
            | Self::Bookmark
            | Self::Declined
            | Self::Device
            | Self::Workspace
            | Self::Sealed => Rule::LastWriter,
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Born => "born",
            Self::Gone => "gone",
            Self::Parent => "parent",
            Self::Url => "url",
            Self::Title => "title",
            Self::Opened => "opened",
            Self::Later => "later",
            Self::Seat => "seat",
            Self::Dismissed => "dismissed",
            Self::Settled => "settled",
            Self::Origin => "origin",
            Self::Name => "name",
            Self::Note => "note",
            Self::Holder => "holder",
            Self::Released => "released",
            Self::Library => "library",
            Self::Arrival => "arrival",
            Self::Capture => "capture",
            Self::Bookmark => "bookmark",
            Self::Declined => "declined",
            Self::Device => "device",
            Self::Retired => "retired",
            Self::Workspace => "workspace",
            Self::Sealed => "sealed",
        }
    }

    #[allow(dead_code)]
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "born" => Self::Born,
            "gone" => Self::Gone,
            "parent" => Self::Parent,
            "url" => Self::Url,
            "title" => Self::Title,
            "opened" => Self::Opened,
            "later" => Self::Later,
            "seat" => Self::Seat,
            "dismissed" => Self::Dismissed,
            "settled" => Self::Settled,
            "origin" => Self::Origin,
            "name" => Self::Name,
            "note" => Self::Note,
            "holder" => Self::Holder,
            "released" => Self::Released,
            "library" => Self::Library,
            "arrival" => Self::Arrival,
            "capture" => Self::Capture,
            "bookmark" => Self::Bookmark,
            "declined" => Self::Declined,
            "device" => Self::Device,
            "retired" => Self::Retired,
            "workspace" => Self::Workspace,
            "sealed" => Self::Sealed,
            _ => return None,
        })
    }

    pub(crate) const fn since_version(self) -> u32 {
        match self {
            Self::Workspace => 24,
            Self::Note => 23,
            Self::Capture => 21,
            Self::Seat => 20,
            _ => 19,
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Born(Born),
    Parent(ParentValue),
    Text(String),
    Time(Option<i64>),
    Seat(Option<SeatMark>),
    Origin(Option<Origin>),
    Name(Option<String>),
    Note(Option<String>),
    Device(DeviceId),
    Stamp(Stamp),
    Library(LibraryValue),
    Arrival(Arrival),
    Capture(CaptureValue),
    Bookmark(Option<BookmarkValue>),
    Flag(bool),
    Meta(DeviceMeta),
    Workspace(Box<Record>),
    Sealed(SealedValue),
    Unknown(serde_json::Value),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Born {
    pub created_at: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ParentValue {
    Root(TreeLife),
    Child(VisitId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum LibraryValue {
    Ordinary,
    Saved { key: String, at: i64 },
    Settled { at: i64 },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Origin {
    pub source_page_url: String,
    pub source_citation_url: Option<String>,
    pub source_link_text: String,
    pub source_excerpt: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Arrival {
    pub page: VisitId,
    pub from: Option<VisitId>,
    pub kind: ArrivalKind,
    pub at: i64,
    pub device: Option<DeviceId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ArrivalKind {
    New,
    Return,
    Reload,
}

impl ArrivalKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Return => "return",
            Self::Reload => "reload",
        }
    }

    pub(crate) fn parse(s: &str) -> Result<Self> {
        match s {
            "new" => Ok(Self::New),
            "return" => Ok(Self::Return),
            "reload" => Ok(Self::Reload),
            _ => bail!("Unknown arrival kind: {s}"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SyncCapture {
    pub visit: VisitId,
    pub document_url: String,
    pub citation_url: Option<String>,
    pub title: String,
    pub body: String,
    pub captured_at: i64,
    pub kind: CaptureKind,
    pub source_page_url: Option<String>,
    pub source_citation_url: Option<String>,
    pub source_link_text: Option<String>,
    pub source_excerpt: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CaptureValue {
    Live(Box<SyncCapture>),
    Pruned { visit: VisitId },
}

impl CaptureValue {
    pub(crate) fn visit(&self) -> VisitId {
        match self {
            Self::Live(c) => c.visit,
            Self::Pruned { visit } => *visit,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BookmarkValue {
    pub title: String,
    pub folder: Option<String>,
    pub key: String,
    pub added_at: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DeviceMeta {
    pub name: String,
    pub kind: DeviceKind,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceKind {
    Desktop,
    Phone,
}

impl DeviceKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Phone => "phone",
        }
    }

    pub(crate) fn parse(s: &str) -> Result<Self> {
        match s {
            "desktop" => Ok(Self::Desktop),
            "phone" => Ok(Self::Phone),
            _ => bail!("Unknown device kind: {s}"),
        }
    }
}

#[allow(dead_code)]
impl Value {
    pub(crate) fn encode(&self) -> String {
        match self {
            Self::Born(b) => json!({ "created_at": b.created_at }).to_string(),
            Self::Parent(ParentValue::Root(life)) => json!(["root", life.0]).to_string(),
            Self::Parent(ParentValue::Child(page)) => {
                json!(["child", page.to_string()]).to_string()
            }
            Self::Text(s) => json!(s).to_string(),
            Self::Time(t) => json!(t).to_string(),
            Self::Seat(None) => "null".to_owned(),
            Self::Seat(Some(mark)) => json!([mark.seat.as_str(), mark.since]).to_string(),
            Self::Origin(None) => "null".to_owned(),
            Self::Origin(Some(o)) => json!({
                "source_citation_url": o.source_citation_url,
                "source_excerpt": o.source_excerpt,
                "source_link_text": o.source_link_text,
                "source_page_url": o.source_page_url,
            })
            .to_string(),
            Self::Name(n) | Self::Note(n) => json!(n).to_string(),
            Self::Device(dev) => json!(dev.to_string()).to_string(),
            Self::Stamp(s) => {
                if s.cut {
                    json!([s.ms, s.n, s.device.to_string(), 1]).to_string()
                } else {
                    json!([s.ms, s.n, s.device.to_string()]).to_string()
                }
            }
            Self::Library(LibraryValue::Ordinary) => json!(["ordinary"]).to_string(),
            Self::Library(LibraryValue::Saved { key, at }) => json!(["saved", key, at]).to_string(),
            Self::Library(LibraryValue::Settled { at }) => json!(["settled", at]).to_string(),
            Self::Arrival(a) => json!({
                "at": a.at,
                "device": a.device.map(|d| d.to_string()),
                "from": a.from.map(|v| v.to_string()),
                "kind": a.kind.as_str(),
                "page": a.page.to_string(),
            })
            .to_string(),
            Self::Capture(CaptureValue::Live(c)) => json!({
                "body": c.body,
                "captured_at": c.captured_at,
                "citation_url": c.citation_url,
                "document_url": c.document_url,
                "kind": c.kind.as_str(),
                "source_citation_url": c.source_citation_url,
                "source_excerpt": c.source_excerpt,
                "source_link_text": c.source_link_text,
                "source_page_url": c.source_page_url,
                "title": c.title,
                "visit": c.visit.to_string(),
            })
            .to_string(),
            Self::Capture(CaptureValue::Pruned { visit }) => json!({
                "pruned": true,
                "visit": visit.to_string(),
            })
            .to_string(),
            Self::Bookmark(None) => "null".to_owned(),
            Self::Bookmark(Some(b)) => json!({
                "added_at": b.added_at,
                "folder": b.folder,
                "key": b.key,
                "title": b.title,
            })
            .to_string(),
            Self::Flag(b) => json!(b).to_string(),
            Self::Meta(m) => json!({
                "kind": m.kind.as_str(),
                "name": m.name,
            })
            .to_string(),
            Self::Sealed(s) => json!(s.as_str()).to_string(),
            Self::Workspace(r) => json!(r).to_string(),
            Self::Unknown(v) => v.to_string(),
        }
    }

    pub(crate) fn decode(field_name: &str, raw: &str) -> Result<(Option<Field>, Value)> {
        let v: serde_json::Value = serde_json::from_str(raw)
            .with_context(|| format!("Invalid JSON for field {field_name}"))?;
        let Some(field) = Field::from_name(field_name) else {
            return Ok((None, Value::Unknown(v)));
        };
        let value = match field {
            Field::Born => {
                let created_at = v
                    .as_object()
                    .and_then(|o| o.get("created_at"))
                    .and_then(serde_json::Value::as_i64)
                    .context("Invalid born value")?;
                Value::Born(Born { created_at })
            }
            Field::Gone | Field::Declined | Field::Retired => Value::Flag(
                v.as_bool()
                    .with_context(|| format!("Expected bool for {field_name}"))?,
            ),
            Field::Parent => {
                let arr = v.as_array().context("Expected array for parent")?;
                anyhow::ensure!(arr.len() == 2, "Expected 2 elements in parent");
                let kind = arr[0].as_str().context("Expected parent kind string")?;
                let target = arr[1].as_str().context("Expected parent target string")?;
                match kind {
                    "root" => {
                        anyhow::ensure!(!target.is_empty(), "Empty tree life in parent");
                        Value::Parent(ParentValue::Root(TreeLife(target.to_owned())))
                    }
                    "child" => Value::Parent(ParentValue::Child(
                        target.parse().context("Invalid child parent visit id")?,
                    )),
                    _ => bail!("Unknown parent kind: {kind}"),
                }
            }
            Field::Url | Field::Title => Value::Text(
                v.as_str()
                    .with_context(|| format!("Expected string for {field_name}"))?
                    .to_owned(),
            ),
            Field::Opened | Field::Later | Field::Dismissed | Field::Settled => {
                if v.is_null() {
                    Value::Time(None)
                } else {
                    Value::Time(Some(v.as_i64().with_context(|| {
                        format!("Expected integer or null for {field_name}")
                    })?))
                }
            }
            Field::Seat => {
                if v.is_null() {
                    Value::Seat(None)
                } else {
                    let arr = v.as_array().context("Expected array or null for seat")?;
                    let kind = arr
                        .first()
                        .and_then(serde_json::Value::as_str)
                        .context("Missing seat kind")?;
                    match Seat::parse(kind) {
                        Some(seat) => {
                            anyhow::ensure!(arr.len() == 2, "Expected 2 elements in seat");
                            let since = arr[1].as_i64().context("Invalid seat timestamp")?;
                            Value::Seat(Some(SeatMark { seat, since }))
                        }
                        None => Value::Unknown(v),
                    }
                }
            }
            Field::Origin => {
                if v.is_null() {
                    Value::Origin(None)
                } else {
                    let obj = v
                        .as_object()
                        .context("Expected object or null for origin")?;
                    let source_page_url = obj
                        .get("source_page_url")
                        .and_then(serde_json::Value::as_str)
                        .context("Missing source_page_url")?
                        .to_owned();
                    let source_citation_url = match obj.get("source_citation_url") {
                        None | Some(serde_json::Value::Null) => None,
                        Some(s) => Some(
                            s.as_str()
                                .context("Expected string or null for source_citation_url")?
                                .to_owned(),
                        ),
                    };
                    let source_link_text = obj
                        .get("source_link_text")
                        .and_then(serde_json::Value::as_str)
                        .context("Missing source_link_text")?
                        .to_owned();
                    let source_excerpt = obj
                        .get("source_excerpt")
                        .and_then(serde_json::Value::as_str)
                        .context("Missing source_excerpt")?
                        .to_owned();
                    Value::Origin(Some(Origin {
                        source_page_url,
                        source_citation_url,
                        source_link_text,
                        source_excerpt,
                    }))
                }
            }
            Field::Note => Value::Note(serde_json::from_value(v)?),
            Field::Name => {
                if v.is_null() {
                    Value::Name(None)
                } else {
                    Value::Name(Some(
                        v.as_str()
                            .context("Expected string or null for name")?
                            .to_owned(),
                    ))
                }
            }
            Field::Holder => {
                let s = v.as_str().context("Expected device string for holder")?;
                Value::Device(s.parse().context("Invalid device id in holder")?)
            }
            Field::Released => {
                let arr = v.as_array().context("Expected stamp array for released")?;
                anyhow::ensure!(
                    arr.len() == 3 || arr.len() == 4,
                    "Expected 3 or 4 elements in released stamp"
                );
                let ms = arr[0].as_i64().context("Invalid stamp ms")?;
                let n = u32::try_from(arr[1].as_u64().context("Invalid stamp n")?)
                    .context("Stamp n overflow")?;
                let device: DeviceId = arr[2]
                    .as_str()
                    .context("Invalid stamp device")?
                    .parse()
                    .context("Invalid device ULID in stamp")?;
                let cut = match arr.get(3) {
                    None => false,
                    Some(c) => match c.as_u64() {
                        Some(0) => false,
                        Some(1) => true,
                        _ => bail!("Invalid stamp cut bit"),
                    },
                };
                Value::Stamp(Stamp { ms, n, device, cut })
            }
            Field::Library => {
                let arr = v.as_array().context("Expected array for library")?;
                let kind = arr
                    .first()
                    .and_then(serde_json::Value::as_str)
                    .context("Missing library kind")?;
                match kind {
                    "ordinary" => {
                        anyhow::ensure!(arr.len() == 1, "Unexpected elements in ordinary library");
                        Value::Library(LibraryValue::Ordinary)
                    }
                    "saved" => {
                        anyhow::ensure!(arr.len() == 3, "Expected 3 elements in saved library");
                        let key = arr[1].as_str().context("Invalid shelf key")?.to_owned();
                        let at = arr[2].as_i64().context("Invalid saved at")?;
                        Value::Library(LibraryValue::Saved { key, at })
                    }
                    "settled" => {
                        anyhow::ensure!(arr.len() == 2, "Expected 2 elements in settled library");
                        let at = arr[1].as_i64().context("Invalid settled at")?;
                        Value::Library(LibraryValue::Settled { at })
                    }
                    _ => bail!("Unknown library kind: {kind}"),
                }
            }
            Field::Arrival => {
                let obj = v.as_object().context("Expected object for arrival")?;
                let page: VisitId = obj
                    .get("page")
                    .and_then(serde_json::Value::as_str)
                    .context("Missing arrival page")?
                    .parse()
                    .context("Invalid arrival page id")?;
                let from = match obj.get("from") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(s) => Some(
                        s.as_str()
                            .context("Invalid arrival from")?
                            .parse()
                            .context("Invalid arrival from visit id")?,
                    ),
                };
                let kind = ArrivalKind::parse(
                    obj.get("kind")
                        .and_then(serde_json::Value::as_str)
                        .context("Missing arrival kind")?,
                )?;
                let at = obj
                    .get("at")
                    .and_then(serde_json::Value::as_i64)
                    .context("Missing arrival at")?;
                let device = match obj.get("device") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(s) => Some(
                        s.as_str()
                            .context("Invalid arrival device")?
                            .parse()
                            .context("Invalid arrival device id")?,
                    ),
                };
                Value::Arrival(Arrival {
                    page,
                    from,
                    kind,
                    at,
                    device,
                })
            }
            Field::Capture => {
                let obj = v.as_object().context("Expected object for capture")?;
                let visit: VisitId = obj
                    .get("visit")
                    .and_then(serde_json::Value::as_str)
                    .context("Missing capture visit")?
                    .parse()
                    .context("Invalid capture visit id")?;
                if obj
                    .get("pruned")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
                {
                    Value::Capture(CaptureValue::Pruned { visit })
                } else {
                    let opt_str = |key: &str| -> Result<Option<String>> {
                        match obj.get(key) {
                            None | Some(serde_json::Value::Null) => Ok(None),
                            Some(s) => Ok(Some(
                                s.as_str()
                                    .with_context(|| format!("Invalid capture {key}"))?
                                    .to_owned(),
                            )),
                        }
                    };
                    let document_url = obj
                        .get("document_url")
                        .and_then(serde_json::Value::as_str)
                        .context("Missing capture document_url")?
                        .to_owned();
                    let title = obj
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .context("Missing capture title")?
                        .to_owned();
                    let body = obj
                        .get("body")
                        .and_then(serde_json::Value::as_str)
                        .context("Missing capture body")?
                        .to_owned();
                    let captured_at = obj
                        .get("captured_at")
                        .and_then(serde_json::Value::as_i64)
                        .context("Missing capture captured_at")?;
                    let kind = CaptureKind::parse(
                        obj.get("kind")
                            .and_then(serde_json::Value::as_str)
                            .context("Missing capture kind")?,
                    )?;
                    Value::Capture(CaptureValue::Live(Box::new(SyncCapture {
                        visit,
                        document_url,
                        citation_url: opt_str("citation_url")?,
                        title,
                        body,
                        captured_at,
                        kind,
                        source_page_url: opt_str("source_page_url")?,
                        source_citation_url: opt_str("source_citation_url")?,
                        source_link_text: opt_str("source_link_text")?,
                        source_excerpt: opt_str("source_excerpt")?,
                    })))
                }
            }
            Field::Bookmark => {
                if v.is_null() {
                    Value::Bookmark(None)
                } else {
                    let obj = v
                        .as_object()
                        .context("Expected object or null for bookmark")?;
                    let title = obj
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .context("Missing bookmark title")?
                        .to_owned();
                    let folder = match obj.get("folder") {
                        None | Some(serde_json::Value::Null) => None,
                        Some(s) => Some(s.as_str().context("Invalid bookmark folder")?.to_owned()),
                    };
                    let key = obj
                        .get("key")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let added_at = obj
                        .get("added_at")
                        .and_then(serde_json::Value::as_i64)
                        .context("Missing bookmark added_at")?;
                    Value::Bookmark(Some(BookmarkValue {
                        title,
                        folder,
                        key,
                        added_at,
                    }))
                }
            }
            Field::Device => {
                let obj = v.as_object().context("Expected object for device meta")?;
                let name = obj
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .context("Missing device name")?
                    .to_owned();
                let kind = DeviceKind::parse(
                    obj.get("kind")
                        .and_then(serde_json::Value::as_str)
                        .context("Missing device kind")?,
                )?;
                Value::Meta(DeviceMeta { name, kind })
            }
            Field::Workspace => Value::Workspace(serde_json::from_value(v)?),
            Field::Sealed => {
                let s = v.as_str().context("Expected string for sealed")?;
                Value::Sealed(SealedValue::parse(s)?)
            }
        };
        Ok((Some(field), value))
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Assertion {
    pub entity: Entity,
    pub field: Option<Field>,
    pub raw_field: String,
    pub stamp: Stamp,
    pub value: Value,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Outgoing {
    pub device: DeviceId,
    pub seq: u64,
    pub kind: OutKind,
    pub body: Vec<u8>,
    pub covers: Vec<(DeviceId, u64)>,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OutKind {
    Batch,
    Snapshot,
}

impl OutKind {
    #[allow(dead_code)]
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Batch => "batch",
            Self::Snapshot => "snapshot",
        }
    }

    #[allow(dead_code)]
    pub(crate) fn parse(s: &str) -> Result<Self> {
        match s {
            "batch" => Ok(Self::Batch),
            "snapshot" => Ok(Self::Snapshot),
            _ => bail!("Unknown outbox kind: {s}"),
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Incoming {
    pub device: DeviceId,
    pub seq: u64,
    pub snapshot: bool,
    pub min_reader: u32,
    pub assertions: Vec<Assertion>,
}

#[allow(dead_code)]
impl Incoming {
    pub(crate) fn decode_plain(
        expected_device: DeviceId,
        expected_seq: u64,
        expected_snapshot: bool,
        body: &[u8],
    ) -> Result<Self> {
        let (device, seq, kind, min_reader, assertions) = decode_plain_body(body)?;
        ensure!(
            device == expected_device,
            "Batch plaintext device {device} does not match stream {expected_device}"
        );
        ensure!(
            seq == expected_seq,
            "Batch plaintext seq {seq} does not match stream seq {expected_seq}"
        );
        let snapshot = kind == OutKind::Snapshot;
        ensure!(
            snapshot == expected_snapshot,
            "Batch plaintext kind {:?} does not match envelope kind",
            kind
        );
        Ok(Self {
            device,
            seq,
            snapshot,
            min_reader,
            assertions,
        })
    }
}

#[cfg(test)]
impl Incoming {
    pub(crate) fn from_outgoing(outgoing: &Outgoing) -> Result<Self> {
        let (device, seq, kind, min_reader, assertions) = decode_outgoing(outgoing)?;
        Ok(Self {
            device,
            seq,
            snapshot: kind == OutKind::Snapshot,
            min_reader,
            assertions,
        })
    }
}

/// Why a device's stream stopped at an item. Its later items wait for the next apply.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamHold {
    /// A stamp more than `MAX_AHEAD_MS` past this device's clock: "Clock ahead on <device>".
    ClockAhead { ahead_ms: i64 },
    /// A newer client wrote it: "Update Canopy".
    NeedsUpdate { min_reader: u32 },
    /// An item is missing before it; the puller fetches again from the cursor.
    Gap { expected: u64, got: u64 },
}

/// What an apply changed, for the store owner (Pages on desktop, Views on Android).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Applied {
    /// Pages no longer in the local forest. Their live views close as after a local delete.
    pub removed: HashSet<VisitId>,
    /// Trees that were tabs here and are not any more. The foreground page never moves.
    pub left_here: Vec<TreeId>,
    /// Trees the cycle rule made out of this device's own drags, for the notice: cut here, or
    /// cut elsewhere and received in this apply.
    pub cut: Vec<TreeId>,
    pub forest_changed: bool,
    pub held: HashMap<DeviceId, StreamHold>,
    pub(crate) sealed: bool,
}

impl Applied {
    fn from_projection(
        p: project::ProjectOutcome,
        held: HashMap<DeviceId, StreamHold>,
        sealed: bool,
    ) -> Self {
        Self {
            removed: p.removed,
            left_here: p.left_here,
            cut: p.cut,
            forest_changed: p.forest_changed,
            held,
            sealed,
        }
    }
}

pub(super) const SCHEMA_19_TABLES: &str = "
CREATE TABLE sync_former (
    device_id TEXT PRIMARY KEY,
    successor INTEGER NOT NULL DEFAULT 0 CHECK (successor IN (0, 1)),
    through   INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE sync_ledger (
    entity    TEXT NOT NULL,
    field     TEXT NOT NULL,
    value     TEXT NOT NULL,
    stamp_ms  INTEGER NOT NULL,
    stamp_n   INTEGER NOT NULL,
    stamp_dev TEXT NOT NULL,
    stamp_cut INTEGER NOT NULL DEFAULT 0 CHECK (stamp_cut IN (0, 1)),
    out_seq   INTEGER,
    mine      INTEGER NOT NULL CHECK (mine IN (0, 1)),
    PRIMARY KEY (entity, field),
    CHECK (stamp_cut = 0 OR field = 'parent'),
    CHECK (stamp_cut = 0 OR mine = 0)
) WITHOUT ROWID;
CREATE INDEX sync_ledger_out    ON sync_ledger(out_seq) WHERE out_seq IS NOT NULL;
CREATE INDEX sync_ledger_parent ON sync_ledger(value)   WHERE field = 'parent';
CREATE INDEX sync_ledger_dev    ON sync_ledger(stamp_dev);
CREATE TABLE sync_outbox (
    seq  INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('batch', 'snapshot')),
    body BLOB NOT NULL
);
CREATE TABLE sync_cursors (device_id TEXT PRIMARY KEY, seq INTEGER NOT NULL);
CREATE TABLE sync_revoke (device_id TEXT PRIMARY KEY);
CREATE TABLE sync_devices (
    device_id TEXT PRIMARY KEY,
    name      TEXT NOT NULL,
    kind      TEXT NOT NULL CHECK (kind IN ('desktop', 'phone')),
    last_seen INTEGER,
    retired   INTEGER NOT NULL DEFAULT 0 CHECK (retired IN (0, 1))
);
CREATE TABLE sync_held (
    visit_id TEXT NOT NULL,
    tbl      TEXT NOT NULL,
    row      TEXT NOT NULL
);
CREATE INDEX sync_held_visit ON sync_held(visit_id);
";

pub(super) fn seed(tx: &Transaction<'_>) -> Result<()> {
    for field in [
        Field::Born,
        Field::Url,
        Field::Title,
        Field::Opened,
        Field::Later,
        Field::Dismissed,
        Field::Settled,
    ] {
        let expr = columns::codec_expr_for(field, "v", "");
        let name = field.name();
        tx.execute_batch(&format!(
            "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
             SELECT 'p:' || v.id, '{name}', {expr}, v.created_at, 0, s.device_id, 0, 0, 1
             FROM visits v, sync_state s WHERE s.singleton = 1;"
        ))?;
    }
    let child_parent = columns::codec_expr_for(Field::Parent, "v", "");
    tx.execute_batch(&format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         SELECT 'p:' || v.id, 'parent', {child_parent}, v.created_at, 0, s.device_id, 0, 0, 1
         FROM visits v, sync_state s
         WHERE v.parent_id IS NOT NULL AND s.singleton = 1;"
    ))?;
    let origin_expr = columns::codec_expr_for(Field::Origin, "o", "");
    tx.execute_batch(&format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         SELECT 'p:' || o.visit_id, 'origin', {origin_expr}, v.created_at, 0, s.device_id, 0, 0, 1
         FROM origins o
         JOIN visits v ON v.id = o.visit_id
         JOIN sync_state s ON s.singleton = 1;"
    ))?;
    let name_expr = columns::codec_expr_for(Field::Name, "t", "");
    let lib_expr = columns::codec_expr_for(Field::Library, "t", "");
    tx.execute_batch(&format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         SELECT 'p:' || t.root_id, 'parent', json_array('root', t.life), v.created_at, 0, s.device_id, 0, 0, 1
         FROM tree_state t
         JOIN visits v ON v.id = t.root_id
         JOIN sync_state s ON s.singleton = 1;
         INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         SELECT 't:' || t.life, 'name', {name_expr}, t.library_at, 0, s.device_id, 0, 0, 1
         FROM tree_state t, sync_state s WHERE s.singleton = 1;
         INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         SELECT 't:' || t.life, 'library', {lib_expr}, t.library_at, 0, s.device_id, 0, 0, 1
         FROM tree_state t, sync_state s WHERE s.singleton = 1;
         INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         SELECT 't:' || t.life, 'holder', json_quote(s.device_id), t.library_at, 0, s.device_id, 0, 0, 1
         FROM tree_state t, sync_state s
         WHERE s.singleton = 1 AND t.holder = s.device_id;"
    ))?;
    let legacy_arrival = columns::codec_expr_for(Field::Arrival, "e", "NULL");
    tx.execute_batch(&format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         SELECT 'e:' || e.uid, 'arrival', {legacy_arrival}, e.at, 0, s.device_id, 0, 0, 1
         FROM visit_events e, sync_state s WHERE s.singleton = 1;"
    ))?;
    let bookmark_expr = columns::codec_expr_for_version(Field::Bookmark, "b", "", 19);
    tx.execute_batch(&format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         SELECT 'b:' || b.url, 'bookmark', {bookmark_expr}, b.added_at, 0, s.device_id, 0, 0, 1
         FROM bookmarks b, sync_state s WHERE s.singleton = 1;
         INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         SELECT 'd:' || d.key, 'declined', 'true', 0, 0, s.device_id, 0, 0, 1
         FROM declined_suggestions d, sync_state s WHERE s.singleton = 1;
         UPDATE sync_state
         SET hlc_ms = MAX(0, COALESCE((SELECT MAX(stamp_ms) FROM sync_ledger), 0)),
             hlc_n = 0
         WHERE singleton = 1;"
    ))?;
    Ok(())
}

pub(super) fn seed_captures(tx: &Transaction<'_>) -> Result<()> {
    let capture_expr = columns::codec_expr_for(Field::Capture, "c", "");
    let candidates: Vec<(String, String, i64)> = {
        let mut stmt = tx.prepare(&format!(
            "SELECT c.uid, {capture_expr}, c.captured_at
             FROM captures c
             ORDER BY c.captured_at DESC, c.uid DESC"
        ))?;
        let out = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out
    };
    if candidates.is_empty() {
        return Ok(());
    }
    let device_id: String = tx.query_row(
        "SELECT device_id FROM sync_state WHERE singleton = 1",
        [],
        |r| r.get(0),
    )?;
    let mut insert = tx.prepare(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         VALUES (?1, 'capture', ?2, ?3, 0, ?4, 0, 0, 1)
         ON CONFLICT(entity, field) DO NOTHING",
    )?;
    let mut used = 0usize;
    let mut max_ms: Option<i64> = None;
    for (uid, value, captured_at) in candidates {
        if value.len() > MAX_SYNC_CAPTURE_BYTES {
            continue;
        }
        if used + value.len() > MAX_SYNC_CAPTURES_TOTAL_BYTES {
            break;
        }
        insert.execute(params![format!("c:{uid}"), &value, captured_at, &device_id])?;
        used += value.len();
        max_ms = Some(max_ms.map_or(captured_at, |m| m.max(captured_at)));
    }
    drop(insert);
    if let Some(ms) = max_ms {
        tx.execute(
            "UPDATE sync_state SET hlc_ms = MAX(hlc_ms, ?1) WHERE singleton = 1",
            [ms],
        )?;
    }
    Ok(())
}

pub(super) fn install_triggers_for_version(tx: &Transaction<'_>, version: u32) -> Result<()> {
    for sql in columns::capture_triggers_for_version(version) {
        tx.execute_batch(&sql)?;
    }
    Ok(())
}

pub(super) fn drop_capture_triggers(conn: &rusqlite::Connection) -> Result<()> {
    let trigger_names: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'sync_capture_%'",
        )?;
        let out = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out
    };
    for name in trigger_names {
        conn.execute(&format!("DROP TRIGGER \"{name}\""), [])?;
    }
    Ok(())
}

pub(super) fn reinstall_triggers_for_version(tx: &Transaction<'_>, version: u32) -> Result<()> {
    drop_capture_triggers(tx)?;
    install_triggers_for_version(tx, version)
}

pub(super) fn reinstall_triggers(tx: &Transaction<'_>) -> Result<()> {
    reinstall_triggers_for_version(tx, columns::CURRENT_SCHEMA_VERSION)
}

#[cfg(test)]
pub(super) fn drop_for_legacy_18(c: &Connection) -> Result<()> {
    drop_capture_triggers(c)?;
    c.execute_batch(
        "DROP VIEW IF EXISTS temp.offline_images;
         DROP TABLE IF EXISTS sync_former;
         DROP TABLE IF EXISTS sync_ledger;
         DROP TABLE IF EXISTS sync_outbox;
         DROP TABLE IF EXISTS sync_cursors;
         DROP TABLE IF EXISTS sync_revoke;
         DROP TABLE IF EXISTS sync_devices;
         DROP TABLE IF EXISTS sync_held;",
    )?;
    Ok(())
}

struct RawRow {
    entity: String,
    field: String,
    value: String,
    stamp_ms: i64,
    stamp_n: u32,
    stamp_dev: String,
    stamp_cut: bool,
}

fn defer_oversized_snapshot(tx: &Transaction<'_>, rows: &[RawRow], initial: bool) -> Result<bool> {
    const SNAPSHOT_BUDGET: usize = canopy_sync_wire::DEFAULT_MAX_BODY_BYTES as usize * 15 / 16;
    if !rows.iter().any(|r| r.field == Field::Workspace.name()) {
        return Ok(false);
    }
    let estimated_bytes = rows
        .iter()
        .map(|r| r.entity.len() + r.field.len() + r.value.len() + 128)
        .sum::<usize>();
    if estimated_bytes <= SNAPSHOT_BUDGET {
        return Ok(false);
    }
    if initial {
        let mut queue =
            tx.prepare("UPDATE sync_ledger SET out_seq=0 WHERE entity=?1 AND field=?2")?;
        for row in rows {
            queue.execute(params![row.entity, row.field])?;
        }
    }
    Ok(true)
}

fn encode_batch_plain(
    device: DeviceId,
    seq: u64,
    kind: OutKind,
    rows: &[RawRow],
) -> Result<Vec<u8>> {
    let me = device.to_string();
    let mut min_reader = 1u32;
    let mut encoded_rows = Vec::with_capacity(rows.len());
    for row in rows {
        min_reader = min_reader.max(Entity::decode(&row.entity)?.reader());
        let stamp = if row.stamp_cut {
            json!([row.stamp_ms, row.stamp_n, row.stamp_dev, 1])
        } else if row.stamp_dev == me {
            json!([row.stamp_ms, row.stamp_n])
        } else {
            json!([row.stamp_ms, row.stamp_n, row.stamp_dev])
        };
        let value: serde_json::Value = serde_json::from_str(&row.value)
            .with_context(|| format!("Invalid ledger JSON for {}:{}", row.entity, row.field))?;
        if row.field == "url" && value.as_str().is_some_and(|s| s.starts_with("canopy:")) {
            min_reader = min_reader.max(4);
        }
        encoded_rows.push(json!([row.entity, row.field, stamp, value]));
    }
    let plain = json!({
        "format": 1u32,
        "min_reader": min_reader,
        "device": me,
        "seq": seq,
        "kind": kind.as_str(),
        "rows": encoded_rows,
    });
    Ok(serde_json::to_vec(&plain)?)
}

#[allow(dead_code)]
pub(crate) fn decode_plain_body(
    body: &[u8],
) -> Result<(DeviceId, u64, OutKind, u32, Vec<Assertion>)> {
    decode_plain_body_with_reader(body, OUR_READER_VERSION)
}

fn decode_plain_body_with_reader(
    body: &[u8],
    reader_version: u32,
) -> Result<(DeviceId, u64, OutKind, u32, Vec<Assertion>)> {
    let v: serde_json::Value = serde_json::from_slice(body)?;
    let obj = v
        .as_object()
        .context("Expected JSON object in batch plaintext")?;
    let format = obj
        .get("format")
        .and_then(serde_json::Value::as_u64)
        .context("Missing format")?;
    let min_reader = u32::try_from(
        obj.get("min_reader")
            .and_then(serde_json::Value::as_u64)
            .context("Missing min_reader")?,
    )?;
    let device: DeviceId = obj
        .get("device")
        .and_then(serde_json::Value::as_str)
        .context("Missing device")?
        .parse()?;
    let seq = obj
        .get("seq")
        .and_then(serde_json::Value::as_u64)
        .context("Missing seq")?;
    let kind = OutKind::parse(
        obj.get("kind")
            .and_then(serde_json::Value::as_str)
            .context("Missing kind")?,
    )?;
    if min_reader > reader_version {
        return Ok((device, seq, kind, min_reader, Vec::new()));
    }
    ensure!(format == 1, "Unsupported batch format {format}");
    let rows_arr = obj
        .get("rows")
        .and_then(serde_json::Value::as_array)
        .context("Missing rows")?;
    let mut assertions = Vec::with_capacity(rows_arr.len());
    for item in rows_arr {
        let arr = item.as_array().context("Expected row array")?;
        ensure!(arr.len() == 4, "Expected 4 elements in row");
        let entity = Entity::decode(arr[0].as_str().context("Expected entity string")?)?;
        let raw_field = arr[1].as_str().context("Expected field string")?.to_owned();
        let stamp_arr = arr[2].as_array().context("Expected stamp array")?;
        ensure!(
            (2..=4).contains(&stamp_arr.len()),
            "Expected 2..=4 elements in stamp"
        );
        let ms = stamp_arr[0].as_i64().context("Invalid stamp ms")?;
        let n = u32::try_from(stamp_arr[1].as_u64().context("Invalid stamp n")?)?;
        let stamp_dev = match stamp_arr.get(2) {
            None => device,
            Some(d) => d.as_str().context("Invalid stamp device")?.parse()?,
        };
        let cut = match stamp_arr.get(3) {
            None => false,
            Some(c) => match c.as_u64() {
                Some(0) => false,
                Some(1) => true,
                _ => bail!("Invalid stamp cut bit"),
            },
        };
        let value_json = serde_json::to_string(&arr[3])?;
        if matches!(entity, Entity::Capture(_))
            && raw_field == Field::Capture.name()
            && value_json.len() > MAX_SYNC_CAPTURE_BYTES
        {
            continue;
        }
        let (field, value) = Value::decode(&raw_field, &value_json)?;
        match (&entity, &value) {
            (Entity::Workspace(key), Value::Workspace(record)) => {
                ensure!(key == &record.key(), "Wrong workspace record key");
                record.validate()?;
            }
            (Entity::Workspace(_), _) | (_, Value::Workspace(_)) => {
                bail!("Mismatched workspace record")
            }
            (Entity::Page(_), Value::Text(address))
                if field == Some(Field::Url) && address.starts_with("canopy:") =>
            {
                super::content::stored_address(address)?;
            }
            _ => {}
        }
        ensure!(
            match (&entity, field) {
                (Entity::Sealed(_), Some(Field::Sealed)) | (Entity::Sealed(_), None) => true,
                (Entity::Sealed(_), Some(_)) | (_, Some(Field::Sealed)) => false,
                _ => true,
            },
            "Mismatched sealed entity/field pair: {entity:?} {raw_field}"
        );
        ensure!(
            match (&entity, field) {
                (Entity::Capture(_), Some(Field::Capture)) | (Entity::Capture(_), None) => true,
                (Entity::Capture(_), Some(_)) | (_, Some(Field::Capture)) => false,
                _ => true,
            },
            "Mismatched capture entity/field pair: {entity:?} {raw_field}"
        );
        assertions.push(Assertion {
            entity,
            field,
            raw_field,
            stamp: Stamp {
                ms,
                n,
                device: stamp_dev,
                cut,
            },
            value,
        });
    }
    Ok((device, seq, kind, min_reader, assertions))
}

#[cfg(test)]
pub(crate) fn decode_outgoing(
    outgoing: &Outgoing,
) -> Result<(DeviceId, u64, OutKind, u32, Vec<Assertion>)> {
    decode_plain_body(&outgoing.body)
}

fn read_cursors(conn: &rusqlite::Connection) -> Result<Vec<(DeviceId, u64)>> {
    let mut stmt = conn.prepare("SELECT device_id, seq FROM sync_cursors ORDER BY device_id")?;
    let raw: Vec<(String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    raw.into_iter()
        .map(|(d, s)| Ok((d.parse()?, u64::try_from(s)?)))
        .collect()
}

fn read_clock(tx: &Transaction<'_>) -> Result<Hlc> {
    let (device, ms, n): (String, i64, u32) = tx.query_row(
        "SELECT device_id, hlc_ms, hlc_n FROM sync_state WHERE singleton = 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok(Hlc::new(ms, n, device.parse()?))
}

fn write_clock(tx: &Transaction<'_>, clock: &Hlc) -> Result<()> {
    let (ms, n) = clock.state();
    tx.execute(
        "UPDATE sync_state SET hlc_ms = ?1, hlc_n = ?2 WHERE singleton = 1",
        params![ms, n],
    )?;
    Ok(())
}

/// A row this device asserts from Rust rather than through a capture trigger, pending.
fn write_local(
    tx: &Transaction<'_>,
    entity: &str,
    field: Field,
    value: &str,
    stamp: Stamp,
) -> Result<()> {
    tx.execute(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, 0, 1)
         ON CONFLICT(entity, field) DO UPDATE SET
           value = excluded.value, stamp_ms = excluded.stamp_ms, stamp_n = excluded.stamp_n,
           stamp_dev = excluded.stamp_dev, stamp_cut = 0, out_seq = 0, mine = 1",
        params![entity, field.name(), value, stamp.ms, stamp.n, stamp.device.to_string()],
    )?;
    Ok(())
}

pub(super) fn write_workspace(tx: &Transaction<'_>, record: Record) -> Result<()> {
    record.validate()?;
    let entity = Entity::Workspace(record.key()).encode();
    let mut clock = read_clock(tx)?;
    let now = tx.query_row(
        "SELECT CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)",
        [],
        |r| r.get(0),
    )?;
    let stamp = clock.issue(now);
    let value = Value::Workspace(Box::new(record)).encode();
    write_local(tx, &entity, Field::Workspace, &value, stamp)?;
    write_clock(tx, &clock)
}

/// Enforces the total live synced capture byte cap by deterministically pruning oldest live
/// captures (prefix-cutoff on `(captured_at DESC, uid DESC)`) to `CaptureValue::Pruned`.
fn prune_captures_with_cap(
    tx: &Transaction<'_>,
    clock: &mut Hlc,
    wall_ms: i64,
    max_total_bytes: usize,
) -> Result<bool> {
    let raw_rows: Vec<(String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT entity, value FROM sync_ledger
             WHERE entity >= 'c:' AND entity < 'c;' AND field = 'capture'",
        )?;
        let out = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out
    };
    if raw_rows.is_empty() {
        return Ok(false);
    }
    let gone: HashSet<String> = {
        let mut stmt = tx.prepare(
            "SELECT substr(entity, 3) FROM sync_ledger
             WHERE entity >= 'p:' AND entity < 'p;' AND field = 'gone' AND value = 'true'",
        )?;
        let out = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        out
    };
    let mut live: Vec<(String, i64, VisitId, usize)> = Vec::new();
    let mut total_bytes = 0usize;
    for (entity, raw_val) in raw_rows {
        let (_, Value::Capture(CaptureValue::Live(cap))) = Value::decode("capture", &raw_val)?
        else {
            continue;
        };
        if gone.contains(&cap.visit.to_string()) {
            continue;
        }
        let len = raw_val.len();
        total_bytes += len;
        live.push((entity, cap.captured_at, cap.visit, len));
    }
    if total_bytes <= max_total_bytes {
        return Ok(false);
    }
    live.sort_by(|a, b| (b.1, b.0.as_str()).cmp(&(a.1, a.0.as_str())));
    let mut used = 0usize;
    let mut cutoff = false;
    let mut pruned = false;
    for (entity, _, visit, len) in live {
        if !cutoff && used + len <= max_total_bytes {
            used += len;
            continue;
        }
        cutoff = true;
        let tombstone = Value::Capture(CaptureValue::Pruned { visit }).encode();
        write_local(
            tx,
            &entity,
            Field::Capture,
            &tombstone,
            clock.issue(wall_ms),
        )?;
        pruned = true;
    }
    Ok(pruned)
}

pub(super) fn prune_captures_in_tx(tx: &Transaction<'_>, wall_ms: i64) -> Result<()> {
    let mut clock = read_clock(tx)?;
    if prune_captures_with_cap(tx, &mut clock, wall_ms, MAX_SYNC_CAPTURES_TOTAL_BYTES)? {
        write_clock(tx, &clock)?;
    }
    Ok(())
}

/// Claims for this database's current id every tree whose winning holder is a former id this
/// database succeeded (`sync_former.successor`): an id retired when this database took over, by
/// a sign-out, a removal or a re-enroll that retired it. Its trees are this database's tabs,
/// including those that arrive later from its stream, such as the batches a restore lost. A
/// former id still live elsewhere (a copy's original) keeps its trees. A claim a release ended
/// (a tree closed to History) stays ended, and nothing is claimed for a former id until its
/// stream is applied through `sync_former.through`, its head when this database took over, so
/// a release a restore lost is read before the claim. Returns whether it claimed any.
fn claim_successor_trees(tx: &Transaction<'_>, clock: &mut Hlc, wall_ms: i64) -> Result<bool> {
    let held: Vec<(String, i64, u32, String, Option<String>)> = {
        let mut stmt = tx.prepare(
            "SELECT l.entity, l.stamp_ms, l.stamp_n, l.stamp_dev, r.value
             FROM sync_ledger l
             JOIN sync_former f ON f.successor = 1 AND l.value = json_quote(f.device_id)
             LEFT JOIN sync_cursors c ON c.device_id = f.device_id
             LEFT JOIN sync_ledger r ON r.entity = l.entity AND r.field = 'released'
             WHERE l.field = 'holder' AND COALESCE(c.seq, 0) >= f.through
             ORDER BY l.entity",
        )?;
        let out = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        out
    };
    let claim = Value::Device(places::device_id_on(tx)?).encode();
    let mut claimed = false;
    for (entity, ms, n, device, released) in held {
        let stamp = Stamp {
            ms,
            n,
            device: device.parse()?,
            cut: false,
        };
        let released = match released
            .map(|raw| Value::decode("released", &raw))
            .transpose()?
        {
            Some((_, Value::Stamp(s))) => Some(s),
            _ => None,
        };
        if merge::released_claim(stamp, released) {
            continue;
        }
        write_local(tx, &entity, Field::Holder, &claim, clock.issue(wall_ms))?;
        claimed = true;
    }
    Ok(claimed)
}

/// Records `old` as a former id this database succeeded, whose stream is known up to
/// `through`, and claims the trees it holds once that much of it is applied.
fn succeed(tx: &Transaction<'_>, old: &str, through: u64, wall_ms: i64) -> Result<()> {
    tx.execute(
        "INSERT INTO sync_former(device_id, successor, through) VALUES (?1, 1, ?2)
         ON CONFLICT(device_id) DO UPDATE SET successor = 1,
                                              through = MAX(through, excluded.through)",
        params![old, i64::try_from(through)?],
    )?;
    let mut clock = read_clock(tx)?;
    claim_successor_trees(tx, &mut clock, wall_ms)?;
    write_clock(tx, &clock)?;
    Ok(())
}

/// Merges one remote assertion into its register and raises the clock to its stamp. A remote
/// winner is not this device's to send, so it leaves the pending set, and not this database's
/// own. Returns whether the assertion won. A parent this database wrote and the winner replaced
/// goes to `own_parents`, page to stamp.
fn merge_assertion(
    tx: &Transaction<'_>,
    clock: &mut Hlc,
    a: &Assertion,
    own_parents: &mut HashMap<VisitId, Stamp>,
) -> Result<bool> {
    clock.observe(a.stamp);
    if matches!(a.value, Value::Capture(CaptureValue::Live(_)))
        && a.value.encode().len() > MAX_SYNC_CAPTURE_BYTES
    {
        return Ok(false);
    }
    let entity = a.entity.encode();
    let current = tx
        .prepare_cached(
            "SELECT value, stamp_ms, stamp_n, stamp_dev, stamp_cut, mine FROM sync_ledger
             WHERE entity = ?1 AND field = ?2",
        )?
        .query_row(params![entity, a.raw_field], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, u32>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)? != 0,
                r.get::<_, bool>(5)?,
            ))
        })
        .optional()?
        .map(
            |(value, ms, n, device, cut, mine)| -> Result<(merge::Row, bool)> {
                let stamp = Stamp {
                    ms,
                    n,
                    device: device.parse()?,
                    cut,
                };
                let value = Value::decode(&a.raw_field, &value)?.1;
                Ok((merge::Row { value, stamp }, mine))
            },
        )
        .transpose()?;
    let won = merge::merge_row(current.as_ref().map(|(row, _)| row), a);
    if let Some(winner) = &won {
        tx.prepare_cached(
            "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 0)
             ON CONFLICT(entity, field) DO UPDATE SET
               value = excluded.value, stamp_ms = excluded.stamp_ms, stamp_n = excluded.stamp_n,
               stamp_dev = excluded.stamp_dev, stamp_cut = excluded.stamp_cut, out_seq = NULL,
               mine = 0",
        )?
        .execute(params![
            entity,
            a.raw_field,
            winner.value.encode(),
            winner.stamp.ms,
            winner.stamp.n,
            winner.stamp.device.to_string(),
            winner.stamp.cut,
        ])?;
        if let (Entity::Page(page), Value::Flag(true), Some(Field::Gone)) =
            (&a.entity, &winner.value, a.field)
        {
            tx.execute(
                "DELETE FROM sync_held WHERE visit_id = ?1",
                [page.to_string()],
            )?;
        }
        if let (Entity::Page(page), Some(Field::Parent), Some((row, true))) =
            (&a.entity, a.field, &current)
        {
            own_parents.insert(*page, row.stamp);
        }
    }
    Ok(won.is_some())
}

#[allow(dead_code)]
impl Browser {
    pub(crate) fn isolate_copy_stamps(&self, pass: &Pass, writer: DeviceId) -> Result<()> {
        let source = self.ledger_binding_state(pass)?.device_id;
        for (name, event) in [
            ("insert", "INSERT"),
            ("update", "UPDATE OF stamp_ms, stamp_n"),
        ] {
            self.connection.execute_batch(&format!(
                "CREATE TEMP TRIGGER IF NOT EXISTS copy_stamp_{name} AFTER {event} ON main.sync_ledger
                 WHEN NEW.mine = 1 AND NEW.out_seq = 0 AND NEW.stamp_dev = '{source}'
                  AND EXISTS (SELECT 1 FROM sync_state WHERE applying = 0 AND device_id = '{source}')
                 BEGIN
                   INSERT INTO sync_former(device_id) VALUES ('{writer}') ON CONFLICT DO NOTHING;
                   UPDATE sync_ledger SET stamp_dev = '{writer}'
                    WHERE entity = NEW.entity AND field = NEW.field;
                 END;"
            ))?;
        }
        Ok(())
    }

    pub(crate) fn ledger_device_id(&self) -> Result<DeviceId> {
        places::device_id_on(&self.connection)
    }

    pub(crate) fn ledger_binding_state(&self, _: &Pass) -> Result<BindingState> {
        let (dev_raw, enrolled, bound_to, installation, disconnect, next_seq, acked_seq): (
            String,
            bool,
            Option<String>,
            Option<String>,
            Option<String>,
            i64,
            i64,
        ) = self.connection.query_row(
            "SELECT device_id, enrolled, bound_to, installation, disconnect, next_seq, acked_seq
             FROM sync_state WHERE singleton = 1",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )?;
        Ok(BindingState {
            device_id: dev_raw.parse()?,
            enrolled,
            bound_to,
            installation,
            disconnect: disconnect.as_deref().map(Disconnect::parse).transpose()?,
            next_seq: u64::try_from(next_seq).context("Negative next_seq in sync_state")?,
            acked_seq: u64::try_from(acked_seq).context("Negative acked_seq in sync_state")?,
        })
    }

    /// `installation`: this start's machine and data folder, hashed; `None` when the machine
    /// has no id. A database enrolled by another installation is a copy whatever the vault
    /// holds, and without a machine id only the vault can prove this is the same installation.
    pub(crate) fn ledger_check_binding(
        &self,
        pass: &Pass,
        vault: VaultBinding,
        installation: Option<&str>,
        own: Option<&OwnStream>,
        digest_mismatch: bool,
    ) -> Result<Binding> {
        let state = self.ledger_binding_state(pass)?;
        if !state.enrolled {
            return Ok(Binding::Unbound);
        }
        let copied = match vault {
            VaultBinding::Present(device) => {
                device != state.device_id || state.installation.as_deref() != installation
            }
            VaultBinding::Empty => true,
            VaultBinding::Unavailable => {
                installation.is_none() || state.installation.as_deref() != installation
            }
        };
        if copied {
            return Ok(Binding::Reenroll {
                rebind: false,
                old: state.device_id,
            });
        }
        if digest_mismatch || own.is_some_and(|o| o.head >= state.next_seq) {
            return Ok(Binding::Reenroll {
                rebind: true,
                old: state.device_id,
            });
        }
        Ok(Binding::Ok)
    }

    pub(crate) fn ledger_pending_count(&self, _: &Pass) -> Result<usize> {
        let rows: i64 = self.connection.query_row(
            "SELECT (SELECT COUNT(*) FROM sync_ledger WHERE out_seq = 0)
                  + (SELECT COUNT(*) FROM sync_outbox)",
            [],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(rows.max(0)).unwrap_or(0))
    }

    pub(crate) fn ledger_sync_devices(
        &mut self,
        _: &Pass,
        devices: &[SyncDeviceInfo],
    ) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut stmt = tx.prepare(
            "INSERT INTO sync_devices(device_id, name, kind, last_seen, retired)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(device_id) DO UPDATE SET
               name = excluded.name,
               kind = excluded.kind,
               last_seen = excluded.last_seen,
               retired = excluded.retired",
        )?;
        for device in devices {
            stmt.execute(params![
                device.id.to_string(),
                device.name,
                device.kind.as_str(),
                device.last_seen_ms,
                i64::from(device.retired),
            ])?;
        }
        drop(stmt);
        tx.commit()?;
        Ok(())
    }

    pub fn sync_devices(&self) -> Result<Vec<SyncDeviceInfo>> {
        let mut stmt = self.connection.prepare(
            "SELECT device_id, name, kind, last_seen, retired
             FROM sync_devices
             ORDER BY COALESCE(last_seen, 0) DESC, name ASC, device_id ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, i64>(4)? != 0,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(id, name, kind, last_seen_ms, retired)| {
                Ok(SyncDeviceInfo {
                    id: id.parse()?,
                    name,
                    kind: DeviceKind::parse(&kind)?,
                    last_seen_ms,
                    retired,
                })
            })
            .collect()
    }

    /// Builds the next batch from pending rows (`out_seq = 0`, at most `BATCH_CAP`), stores it
    /// in `sync_outbox`, and marks those rows `out_seq = seq` in one transaction.
    pub(crate) fn ledger_take_batch(&mut self, pass: &Pass) -> Result<Option<Outgoing>> {
        self.ledger_take_batch_capped(pass, BATCH_CAP)
    }

    pub(crate) fn ledger_take_batch_capped(
        &mut self,
        _: &Pass,
        cap: usize,
    ) -> Result<Option<Outgoing>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        prune_captures_in_tx(&tx, super::now_ms()?)?;
        let candidates: Vec<RawRow> = {
            let mut stmt = tx.prepare(
                "SELECT entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut
                 FROM sync_ledger
                 WHERE out_seq = 0
                 ORDER BY entity, field
                 LIMIT ?1",
            )?;
            let out = stmt
                .query_map([cap as i64], |r| {
                    Ok(RawRow {
                        entity: r.get(0)?,
                        field: r.get(1)?,
                        value: r.get(2)?,
                        stamp_ms: r.get(3)?,
                        stamp_n: r.get(4)?,
                        stamp_dev: r.get(5)?,
                        stamp_cut: r.get::<_, i64>(6)? != 0,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            out
        };
        if candidates.is_empty() {
            return Ok(None);
        }
        let mut rows = Vec::with_capacity(candidates.len());
        let mut total_bytes = 0usize;
        for row in candidates {
            let row_bytes = row.entity.len() + row.field.len() + row.value.len() + 64;
            if !rows.is_empty() && total_bytes + row_bytes > BATCH_MAX_BYTES {
                break;
            }
            total_bytes += row_bytes;
            rows.push(row);
        }
        let (dev_raw, next_seq): (String, i64) = tx.query_row(
            "SELECT device_id, next_seq FROM sync_state WHERE singleton = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let device: DeviceId = dev_raw.parse()?;
        let seq = u64::try_from(next_seq).context("Negative next_seq in sync_state")?;
        let body = encode_batch_plain(device, seq, OutKind::Batch, &rows)?;
        {
            let mut mark =
                tx.prepare("UPDATE sync_ledger SET out_seq = ?1 WHERE entity = ?2 AND field = ?3")?;
            for row in &rows {
                mark.execute(params![next_seq, row.entity, row.field])?;
            }
        }
        tx.execute(
            "UPDATE sync_state SET next_seq = ?1 WHERE singleton = 1",
            [next_seq + 1],
        )?;
        tx.execute(
            "INSERT INTO sync_outbox(seq, kind, body) VALUES (?1, 'batch', ?2)",
            params![next_seq, &body],
        )?;
        tx.commit()?;
        Ok(Some(Outgoing {
            device,
            seq,
            kind: OutKind::Batch,
            body,
            covers: Vec::new(),
        }))
    }

    /// Returns built, unacknowledged outbox items, oldest first.
    pub(crate) fn ledger_unacked(&self, _: &Pass) -> Result<Vec<Outgoing>> {
        let device = places::device_id_on(&self.connection)?;
        let mut stmt = self
            .connection
            .prepare("SELECT seq, kind, body FROM sync_outbox ORDER BY seq ASC")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(seq, kind, body)| {
                Ok(Outgoing {
                    device,
                    seq: u64::try_from(seq)?,
                    kind: OutKind::parse(&kind)?,
                    body,
                    covers: Vec::new(),
                })
            })
            .collect()
    }

    /// Marks `seq` acknowledged: clears `out_seq` on rows still at `seq` and drops the outbox
    /// entry. Idempotent.
    pub(crate) fn ledger_acked(&mut self, _: &Pass, seq: u64) -> Result<()> {
        let seq_i64 = i64::try_from(seq)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE sync_ledger SET out_seq = NULL WHERE out_seq = ?1",
            [seq_i64],
        )?;
        tx.execute("DELETE FROM sync_outbox WHERE seq = ?1", [seq_i64])?;
        tx.execute(
            "UPDATE sync_state SET acked_seq = MAX(acked_seq, ?1) WHERE singleton = 1",
            [seq_i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn ledger_take_snapshot(&mut self, pass: &Pass, all: bool) -> Result<Outgoing> {
        self.ledger_plan_snapshot(pass, all, false)?
            .context("Snapshot exceeded the upload budget")
    }

    /// Builds a snapshot item in `sync_outbox`. Requires an empty outbox.
    ///
    /// With `all = false`, carries every winning row stamped by this database's current or
    /// former ids, every cycle repair (`stamp_cut = 1`), and every `s:` sealed winner regardless
    /// of author, minus fields and arrivals of gone pages (their `gone` rows stay). With
    /// `all = true`, carries every live row regardless of author (used after an account reset
    /// wipes the server).
    pub(crate) fn ledger_plan_snapshot(
        &mut self,
        _: &Pass,
        all: bool,
        initial: bool,
    ) -> Result<Option<Outgoing>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let has_outbox: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM sync_outbox)", [], |r| r.get(0))?;
        ensure!(
            !has_outbox,
            "Cannot build a snapshot while unacknowledged outbox items exist."
        );
        prune_captures_in_tx(&tx, super::now_ms()?)?;
        let (dev_raw, next_seq): (String, i64) = tx.query_row(
            "SELECT device_id, next_seq FROM sync_state WHERE singleton = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let device: DeviceId = dev_raw.parse()?;
        let seq = u64::try_from(next_seq).context("Negative next_seq in sync_state")?;

        let gone: HashSet<String> = {
            let mut stmt = tx.prepare(
                "SELECT substr(entity, 3) FROM sync_ledger
                 WHERE entity LIKE 'p:%' AND field = 'gone' AND value = 'true'",
            )?;
            let out = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<HashSet<_>>>()?;
            out
        };

        let candidates: Vec<(RawRow, Option<i64>)> = {
            let sql = if all {
                "SELECT entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq
                 FROM sync_ledger
                 ORDER BY entity, field"
            } else {
                "SELECT entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq
                 FROM sync_ledger
                 WHERE stamp_dev = (SELECT device_id FROM sync_state WHERE singleton = 1)
                    OR stamp_dev IN (SELECT device_id FROM sync_former)
                    OR stamp_dev IN (
                        SELECT substr(entity, 3) FROM sync_ledger
                        WHERE entity >= 'v:' AND entity < 'v;'
                          AND field = 'retired' AND value = 'true'
                    )
                    OR stamp_cut = 1
                    OR (entity >= 's:' AND entity < 's;')
                 ORDER BY entity, field"
            };
            let mut stmt = tx.prepare(sql)?;
            let out = stmt
                .query_map([], |r| {
                    Ok((
                        RawRow {
                            entity: r.get(0)?,
                            field: r.get(1)?,
                            value: r.get(2)?,
                            stamp_ms: r.get(3)?,
                            stamp_n: r.get(4)?,
                            stamp_dev: r.get(5)?,
                            stamp_cut: r.get::<_, i64>(6)? != 0,
                        },
                        r.get::<_, Option<i64>>(7)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            out
        };

        let mut kept = Vec::with_capacity(candidates.len());
        let mut pending_to_mark = Vec::new();
        for (row, out_seq) in candidates {
            let dropped = if let Some(page_id) = row.entity.strip_prefix("p:") {
                gone.contains(page_id) && row.field != "gone"
            } else if row.entity.starts_with("e:") && row.field == "arrival" {
                matches!(
                    Value::decode("arrival", &row.value)?.1,
                    Value::Arrival(arr) if gone.contains(&arr.page.to_string())
                )
            } else if row.entity.starts_with("c:") && row.field == "capture" {
                matches!(
                    Value::decode("capture", &row.value)?.1,
                    Value::Capture(cap) if gone.contains(&cap.visit().to_string())
                )
            } else {
                false
            };
            // A gone page's other rows are covered by its `gone` row: mark them sent with the
            // snapshot so the next batch does not carry them.
            if out_seq == Some(0) {
                pending_to_mark.push((row.entity.clone(), row.field.clone()));
            }
            if !dropped {
                kept.push(row);
            }
        }

        if defer_oversized_snapshot(&tx, &kept, initial)? {
            tx.commit()?;
            return Ok(None);
        }
        let body = encode_batch_plain(device, seq, OutKind::Snapshot, &kept)?;
        {
            let mut mark = tx.prepare(
                "UPDATE sync_ledger SET out_seq = ?1
                 WHERE entity = ?2 AND field = ?3 AND out_seq = 0",
            )?;
            for (entity, field) in &pending_to_mark {
                mark.execute(params![next_seq, entity, field])?;
            }
        }
        tx.execute(
            "UPDATE sync_state SET next_seq = ?1 WHERE singleton = 1",
            [next_seq + 1],
        )?;
        tx.execute(
            "INSERT INTO sync_outbox(seq, kind, body) VALUES (?1, 'snapshot', ?2)",
            params![next_seq, &body],
        )?;
        let covers: Vec<(DeviceId, u64)> = {
            let mut stmt = tx.prepare(
                "SELECT substr(l.entity, 3), c.seq
                 FROM sync_ledger l
                 JOIN sync_cursors c ON c.device_id = substr(l.entity, 3)
                 WHERE l.entity >= 'v:' AND l.entity < 'v;'
                   AND l.field = 'retired' AND l.value = 'true'
                   AND c.seq > 0
                 ORDER BY c.device_id",
            )?;
            let raw: Vec<(String, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let mut out = Vec::with_capacity(raw.len());
            for (peer_raw, peer_seq) in raw {
                let peer: DeviceId = peer_raw.parse()?;
                if peer != device {
                    out.push((peer, u64::try_from(peer_seq)?));
                }
            }
            out
        };

        tx.commit()?;
        Ok(Some(Outgoing {
            device,
            seq,
            kind: OutKind::Snapshot,
            body,
            covers,
        }))
    }

    /// Merges other devices' items and projects the result, in one transaction.
    pub(crate) fn ledger_apply(&mut self, pass: &Pass, incoming: Vec<Incoming>) -> Result<Applied> {
        self.ledger_apply_at(pass, incoming, super::now_ms()?)
    }

    /// `ledger_apply` against this device's wall clock `now_ms`.
    ///
    /// Each item continues its stream from `sync_cursors`. A gap, a newer reader, or a stamp
    /// more than `MAX_AHEAD_MS` past `now_ms` stops that stream at the item: its later items
    /// wait for the next apply and the other streams go on. Every merged stamp raises the
    /// clock. When a merged row won, the projection then writes the tables and `forest_on`
    /// validates them, and any broken invariant rolls the whole apply back, cursors included.
    /// Re-applying an item writes nothing.
    pub(crate) fn ledger_apply_at(
        &mut self,
        pass: &Pass,
        incoming: Vec<Incoming>,
        now_ms: i64,
    ) -> Result<Applied> {
        self.ledger_apply_at_with_reader(pass, incoming, now_ms, OUR_READER_VERSION)
    }

    fn ledger_apply_at_with_reader(
        &mut self,
        _: &Pass,
        incoming: Vec<Incoming>,
        now_ms: i64,
        reader_version: u32,
    ) -> Result<Applied> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let me = places::device_id_on(&tx)?;
        let mut cursors: HashMap<DeviceId, u64> = read_cursors(&tx)?.into_iter().collect();
        let mut clock = read_clock(&tx)?;
        let read = clock.state();
        let mut held = HashMap::new();
        let mut own_parents = HashMap::new();
        let mut workspace_won = false;
        let mut forest_won = false;
        let mut sealed_won = false;
        let mut capture_won = false;
        let mut advanced = false;
        for item in incoming {
            if item.device == me || held.contains_key(&item.device) {
                continue;
            }
            let cursor = cursors.get(&item.device).copied().unwrap_or(0);
            if item.seq <= cursor {
                continue;
            }
            let ahead_ms = item
                .assertions
                .iter()
                .map(|a| a.stamp.ms)
                .max()
                .map_or(0, |ms| ms - now_ms);
            let hold = if !item.snapshot && item.seq != cursor + 1 {
                Some(StreamHold::Gap {
                    expected: cursor + 1,
                    got: item.seq,
                })
            } else if item.min_reader > reader_version {
                Some(StreamHold::NeedsUpdate {
                    min_reader: item.min_reader,
                })
            } else if ahead_ms > MAX_AHEAD_MS {
                Some(StreamHold::ClockAhead { ahead_ms })
            } else {
                None
            };
            if let Some(hold) = hold {
                held.insert(item.device, hold);
                continue;
            }
            for assertion in &item.assertions {
                if merge_assertion(&tx, &mut clock, assertion, &mut own_parents)? {
                    if matches!(assertion.entity, Entity::Sealed(_)) {
                        sealed_won = true;
                    } else if matches!(assertion.entity, Entity::Workspace(_)) {
                        workspace_won = true;
                    } else {
                        if matches!(assertion.entity, Entity::Capture(_)) {
                            capture_won = true;
                        }
                        forest_won = true;
                    }
                }
            }
            cursors.insert(item.device, item.seq);
            advanced = true;
            tx.execute(
                "INSERT INTO sync_cursors(device_id, seq) VALUES (?1, ?2)
                 ON CONFLICT(device_id) DO UPDATE SET seq = excluded.seq",
                params![item.device.to_string(), i64::try_from(item.seq)?],
            )?;
        }
        if advanced {
            forest_won |= claim_successor_trees(&tx, &mut clock, now_ms)?;
        }
        if capture_won {
            prune_captures_with_cap(&tx, &mut clock, now_ms, MAX_SYNC_CAPTURES_TOTAL_BYTES)?;
        }
        if clock.state() != read {
            write_clock(&tx, &clock)?;
        }
        let projected = if forest_won {
            project::project(&tx, &own_parents)?
        } else {
            project::ProjectOutcome::default()
        };
        let mut applied = Applied::from_projection(projected, held, sealed_won);
        applied.forest_changed |= workspace_won;
        tx.commit()?;
        Ok(applied)
    }

    /// Merges raw rows past every cursor and projects them: the model's replay of every item
    /// ever uploaded.
    #[cfg(test)]
    pub(crate) fn ledger_remerge(&mut self, rows: &[Assertion]) -> Result<Applied> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut clock = read_clock(&tx)?;
        let mut own_parents = HashMap::new();
        let mut sealed = false;
        let mut capture_won = false;
        for row in rows {
            if merge_assertion(&tx, &mut clock, row, &mut own_parents)? {
                if matches!(row.entity, Entity::Sealed(_)) {
                    sealed = true;
                } else if matches!(row.entity, Entity::Capture(_)) {
                    capture_won = true;
                }
            }
        }
        if capture_won {
            let wall = clock.state().0;
            prune_captures_with_cap(&tx, &mut clock, wall, MAX_SYNC_CAPTURES_TOTAL_BYTES)?;
        }
        write_clock(&tx, &clock)?;
        let applied =
            Applied::from_projection(project::project(&tx, &own_parents)?, HashMap::new(), sealed);
        tx.commit()?;
        Ok(applied)
    }

    /// Every `s:` sealed winner in `sync_ledger`, ordered by entity id.
    pub(crate) fn ledger_sealed(&self, _: &Pass) -> Result<Vec<SealedRow>> {
        let mut stmt = self.connection.prepare(
            "SELECT entity, value, stamp_ms, stamp_n, stamp_dev, stamp_cut
             FROM sync_ledger
             WHERE entity >= 's:' AND entity < 's;' AND field = 'sealed'
             ORDER BY entity",
        )?;
        let raw: Vec<(String, String, i64, u32, String, bool)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get::<_, i64>(5)? != 0,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        raw.into_iter()
            .map(|(entity, value, ms, n, dev, cut)| {
                let Entity::Sealed(id) = Entity::decode(&entity)? else {
                    bail!("Expected sealed entity in sealed range: {entity}");
                };
                let (_, Value::Sealed(value)) = Value::decode("sealed", &value)? else {
                    bail!("Expected sealed value for {entity}");
                };
                Ok(SealedRow {
                    id,
                    stamp: Stamp {
                        ms,
                        n,
                        device: dev.parse()?,
                        cut,
                    },
                    value,
                })
            })
            .collect()
    }

    /// Writes each sealed row as a pending local assertion (`out_seq = 0, mine = 1`) at its exact
    /// stamp and advances the forest HLC to at least every written stamp, in one transaction.
    pub(crate) fn ledger_put_sealed(&mut self, _: &Pass, rows: &[SealedRow]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut clock = read_clock(&tx)?;
        let before = clock.state();
        for row in rows {
            ensure!(
                !row.stamp.cut,
                "Sealed row stamp cannot carry a cycle cut bit"
            );
            let entity = Entity::Sealed(row.id).encode();
            let value = Value::Sealed(row.value.clone()).encode();
            write_local(&tx, &entity, Field::Sealed, &value, row.stamp)?;
            clock.observe(row.stamp);
        }
        if clock.state() != before {
            write_clock(&tx, &clock)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Removes `s:` rows sealed for another account so they never ride into a snapshot.
    pub(crate) fn ledger_forget_sealed(&mut self, _: &Pass, ids: &[SealedId]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut stmt = tx.prepare("DELETE FROM sync_ledger WHERE entity = ?1")?;
        for &id in ids {
            stmt.execute([Entity::Sealed(id).encode()])?;
        }
        drop(stmt);
        tx.commit()?;
        Ok(())
    }

    /// Cursors for the puller: each device stream's last applied seq.
    pub(crate) fn ledger_cursors(&self, _: &Pass) -> Result<Vec<(DeviceId, u64)>> {
        read_cursors(&self.connection)
    }

    /// The server's device listing says these devices left the account: writes `retired =
    /// true` for each one not marked yet and reprojects, so their trees lose their holder.
    /// Returns what that changed, for the store owner, as an apply does.
    pub(crate) fn ledger_retired(&mut self, pass: &Pass, devices: &[DeviceId]) -> Result<Applied> {
        self.ledger_retired_at(pass, devices, super::now_ms()?)
    }

    pub(crate) fn ledger_retired_at(
        &mut self,
        _: &Pass,
        devices: &[DeviceId],
        wall_ms: i64,
    ) -> Result<Applied> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut clock = read_clock(&tx)?;
        let mut added = false;
        for &device in devices {
            let entity = Entity::Device(device).encode();
            let marked: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sync_ledger
                               WHERE entity = ?1 AND field = 'retired' AND value = 'true')",
                [&entity],
                |r| r.get(0),
            )?;
            if !marked {
                write_local(&tx, &entity, Field::Retired, "true", clock.issue(wall_ms))?;
                added = true;
            }
        }
        let mut applied = Applied::default();
        if added {
            write_clock(&tx, &clock)?;
            applied = Applied::from_projection(
                project::project(&tx, &HashMap::new())?,
                HashMap::new(),
                false,
            );
        }
        tx.commit()?;
        Ok(applied)
    }

    /// First enrollment. The provisional id never left this database, so it becomes the
    /// enrolled id in every stamp and in every holder, release and arrival that names it,
    /// keeping (ms, n). Anything built under it is built again, from seq 1.
    pub(crate) fn ledger_bind(
        &mut self,
        pass: &Pass,
        bound_to: &str,
        device: DeviceId,
    ) -> Result<()> {
        self.ledger_bind_succeeding(pass, bound_to, None, device, None)
    }

    /// `ledger_bind` for a database that also takes over `former`, an id the vault held and
    /// the server retired when this database enrolled anew, with its stream's head on the
    /// server (see `succeed`).
    pub(crate) fn ledger_bind_succeeding(
        &mut self,
        _: &Pass,
        bound_to: &str,
        installation: Option<&str>,
        device: DeviceId,
        former: Option<(DeviceId, u64)>,
    ) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (old_raw, enrolled): (String, bool) = tx.query_row(
            "SELECT device_id, enrolled FROM sync_state WHERE singleton = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        ensure!(!enrolled, "This database is already enrolled.");
        let old: DeviceId = old_raw.parse()?;
        let new = device.to_string();
        tx.execute("UPDATE sync_state SET applying = 1 WHERE singleton = 1", [])?;
        tx.execute(
            "UPDATE sync_state SET device_id = ?1, enrolled = 1, bound_to = ?2, installation = ?3,
                                   next_seq = 1, acked_seq = 0
             WHERE singleton = 1",
            params![new, bound_to, installation],
        )?;
        tx.execute(
            "UPDATE tree_state SET holder = ?2 WHERE holder = ?1",
            params![old_raw, new],
        )?;
        tx.execute(
            "UPDATE sync_ledger SET stamp_dev = ?2 WHERE stamp_dev = ?1",
            params![old_raw, new],
        )?;
        tx.execute(
            "UPDATE sync_ledger SET value = ?2 WHERE field = 'holder' AND value = ?1",
            params![Value::Device(old).encode(), Value::Device(device).encode()],
        )?;
        let named: Vec<(String, String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT entity, field, value FROM sync_ledger
                 WHERE field IN ('released', 'arrival') AND instr(value, ?1) > 0",
            )?;
            let out = stmt
                .query_map([&old_raw], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            out
        };
        for (entity, field, raw) in named {
            let value = match Value::decode(&field, &raw)?.1 {
                Value::Stamp(s) if s.device == old => Value::Stamp(Stamp { device, ..s }),
                Value::Arrival(a) if a.device == Some(old) => Value::Arrival(Arrival {
                    device: Some(device),
                    ..a
                }),
                _ => continue,
            };
            tx.execute(
                "UPDATE sync_ledger SET value = ?3 WHERE entity = ?1 AND field = ?2",
                params![entity, field, value.encode()],
            )?;
        }
        tx.execute("DELETE FROM sync_outbox", [])?;
        tx.execute("UPDATE sync_ledger SET out_seq = 0 WHERE out_seq > 0", [])?;
        tx.execute("UPDATE sync_state SET applying = 0 WHERE singleton = 1", [])?;
        if let Some((former, head)) = former {
            succeed(&tx, &former.to_string(), head, super::now_ms()?)?;
            project::project(&tx, &HashMap::new())?;
        }
        tx.commit()?;
        Ok(())
    }

    /// This database no longer owns its stream: a restored backup, a copied folder, or a
    /// sign-out then sign-in. It switches to `new` and changes no stamp, because other rows
    /// point at stamps. Rows in unacknowledged items go back to pending, and the old id's
    /// stream is read from its acknowledged seq like any other device's, which brings back
    /// what a restore lost. With `old_retired`, every tree the old id held is claimed again
    /// so this database's tabs stay its tabs; otherwise those trees belong to the other copy.
    pub(crate) fn ledger_reenroll(
        &mut self,
        pass: &Pass,
        new: DeviceId,
        old_retired: bool,
    ) -> Result<()> {
        self.ledger_reenroll_at_bound(pass, None, new, old_retired, None, super::now_ms()?)
    }

    /// `old_head`: the old id's stream head on the server, when known; its trees are claimed
    /// once its stream is applied that far.
    pub(crate) fn ledger_reenroll_bound(
        &mut self,
        pass: &Pass,
        bound_to: &str,
        installation: Option<&str>,
        new: DeviceId,
        old_retired: bool,
        old_head: Option<u64>,
    ) -> Result<()> {
        self.ledger_reenroll_at_bound(
            pass,
            Some((bound_to, installation)),
            new,
            old_retired,
            old_head,
            super::now_ms()?,
        )
    }

    pub(crate) fn ledger_reenroll_at(
        &mut self,
        pass: &Pass,
        new: DeviceId,
        old_retired: bool,
        wall_ms: i64,
    ) -> Result<()> {
        self.ledger_reenroll_at_bound(pass, None, new, old_retired, None, wall_ms)
    }

    /// `bound`: the account and the installation (`None` without a machine id) that
    /// re-enrolled; `None` keeps the recorded ones.
    fn ledger_reenroll_at_bound(
        &mut self,
        _: &Pass,
        bound: Option<(&str, Option<&str>)>,
        new: DeviceId,
        old_retired: bool,
        old_head: Option<u64>,
        wall_ms: i64,
    ) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (old_raw, enrolled, acked_seq): (String, bool, i64) = tx.query_row(
            "SELECT device_id, enrolled, acked_seq FROM sync_state WHERE singleton = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        ensure!(enrolled, "Only an enrolled database re-enrolls.");
        ensure!(
            new.to_string() != old_raw,
            "Re-enrolling needs a fresh device id."
        );
        tx.execute(
            "INSERT OR IGNORE INTO sync_former(device_id) VALUES (?1)",
            [&old_raw],
        )?;
        tx.execute(
            "UPDATE sync_state
             SET device_id = ?1,
                 bound_to = COALESCE(?2, bound_to),
                 installation = CASE WHEN ?3 THEN ?4 ELSE installation END,
                 next_seq = 1,
                 acked_seq = 0
             WHERE singleton = 1",
            params![
                new.to_string(),
                bound.map(|(bound_to, _)| bound_to),
                bound.is_some(),
                bound.and_then(|(_, installation)| installation)
            ],
        )?;
        tx.execute("UPDATE sync_ledger SET out_seq = 0 WHERE out_seq > 0", [])?;
        tx.execute("DELETE FROM sync_outbox", [])?;
        tx.execute(
            "INSERT INTO sync_cursors(device_id, seq) VALUES (?1, ?2)
             ON CONFLICT(device_id) DO UPDATE SET seq = MAX(seq, excluded.seq)",
            params![old_raw, acked_seq],
        )?;
        if old_retired {
            let acked = u64::try_from(acked_seq)?;
            succeed(&tx, &old_raw, old_head.unwrap_or(acked).max(acked), wall_ms)?;
        }
        project::project(&tx, &HashMap::new())?;
        tx.commit()?;
        Ok(())
    }

    /// Signed out, or removed from the account elsewhere: the enrolled id is retired for good.
    /// It joins `sync_former` with its cursor at its last acknowledged seq, as in a re-enroll,
    /// and a fresh provisional id takes its place, so this database is unenrolled again: an
    /// empty vault now reads as signed out rather than as a copy, and the next sign-in enrolls
    /// like a first one. The trees the old id held are claimed by the provisional id, so tabs
    /// stay tabs, and that first enrollment rewrites those claims to the enrolled id.
    /// `why` is kept in `sync_state.disconnect` until `ledger_clear_disconnect`. Signed out
    /// without telling the server (`SignOutPending`), the enrolled id joins `sync_revoke`.
    pub(crate) fn ledger_unbind(&mut self, pass: &Pass, why: Disconnect) -> Result<()> {
        self.ledger_unbind_at(pass, why, super::now_ms()?)
    }

    pub(crate) fn ledger_unbind_at(
        &mut self,
        _: &Pass,
        why: Disconnect,
        wall_ms: i64,
    ) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        #[cfg(feature = "sync")]
        handoff::clear(&tx)?;
        let (old_raw, enrolled, acked_seq): (String, bool, i64) = tx.query_row(
            "SELECT device_id, enrolled, acked_seq FROM sync_state WHERE singleton = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        tx.execute(
            "UPDATE sync_state SET disconnect = ?1 WHERE singleton = 1",
            [why.as_str()],
        )?;
        if enrolled && why == Disconnect::SignOutPending {
            tx.execute(
                "INSERT OR IGNORE INTO sync_revoke(device_id) VALUES (?1)",
                [&old_raw],
            )?;
        }
        if !enrolled {
            tx.commit()?;
            return Ok(());
        }
        tx.execute(
            "INSERT INTO sync_cursors(device_id, seq) VALUES (?1, ?2)
             ON CONFLICT(device_id) DO UPDATE SET seq = MAX(seq, excluded.seq)",
            params![old_raw, acked_seq],
        )?;
        tx.execute(
            "UPDATE sync_state
             SET device_id = ?1, enrolled = 0, bound_to = NULL, installation = NULL,
                 next_seq = 1, acked_seq = 0
             WHERE singleton = 1",
            [DeviceId(ulid::Ulid::new()).to_string()],
        )?;
        tx.execute("UPDATE sync_ledger SET out_seq = 0 WHERE out_seq > 0", [])?;
        tx.execute("DELETE FROM sync_outbox", [])?;
        succeed(&tx, &old_raw, u64::try_from(acked_seq)?, wall_ms)?;
        project::project(&tx, &HashMap::new())?;
        tx.commit()?;
        Ok(())
    }

    /// Sign out started: the enrolled id stays in `sync_revoke` until the server confirms, so
    /// a restart finishes it.
    pub(crate) fn ledger_sign_out_started(&mut self, _: &Pass) -> Result<()> {
        self.connection.execute(
            "INSERT OR IGNORE INTO sync_revoke(device_id)
             SELECT device_id FROM sync_state WHERE singleton = 1 AND enrolled = 1",
            [],
        )?;
        Ok(())
    }

    /// Device ids signed out here that the server has not yet confirmed forgetting.
    pub(crate) fn ledger_revoke_pending(&self, _: &Pass) -> Result<Vec<DeviceId>> {
        let mut stmt = self
            .connection
            .prepare("SELECT device_id FROM sync_revoke ORDER BY device_id")?;
        let raw: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        raw.iter().map(|d| Ok(d.parse()?)).collect()
    }

    /// The server confirmed `device` signed out.
    pub(crate) fn ledger_forgotten(&mut self, _: &Pass, device: DeviceId) -> Result<()> {
        self.connection.execute(
            "DELETE FROM sync_revoke WHERE device_id = ?1",
            [device.to_string()],
        )?;
        Ok(())
    }

    /// The person signed in or up again: the reason sync stopped is no longer news.
    pub(crate) fn ledger_clear_disconnect(&mut self, _: &Pass) -> Result<()> {
        self.connection.execute(
            "UPDATE sync_state SET disconnect = NULL WHERE singleton = 1",
            [],
        )?;
        Ok(())
    }

    /// Debug builds and tests: verifies that the pure projection of `sync_ledger` equals the
    /// domain tables on every synced column and that `forest_on` passes.
    #[cfg(any(test, debug_assertions))]
    pub(crate) fn ledger_check(&self) -> Result<()> {
        let (dev_raw, hlc_ms, hlc_n): (String, i64, u32) = self.connection.query_row(
            "SELECT device_id, hlc_ms, hlc_n FROM sync_state WHERE singleton = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let me: DeviceId = dev_raw.parse()?;
        let mine: HashSet<String> = {
            let mut stmt = self.connection.prepare(
                "SELECT substr(entity, 3) FROM sync_ledger WHERE field = 'arrival' AND mine = 1",
            )?;
            let out = stmt
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            out
        };
        let snap = project::load_snapshot(&self.connection)?;
        if let Some((max_ms, max_n)) = snap.max_stamp {
            ensure!(
                (max_ms, max_n) <= (hlc_ms, hlc_n),
                "ledger stamp ({max_ms}, {max_n}) exceeds sync_state HLC ({hlc_ms}, {hlc_n})"
            );
        }

        let st = merge::structure(&snap.graph);
        ensure!(
            st.cuts.is_empty(),
            "Unrepaired cycle in sync_ledger: {:?}",
            st.cuts
        );

        let mut actual_visits: HashSet<VisitId> = HashSet::new();
        {
            let mut stmt = self.connection.prepare(
                "SELECT id, parent_id, url, title, created_at, opened_at, later_at, dismissed_at, branch_settled_at, seat, seat_at
                 FROM visits",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let id: VisitId = row.get::<_, String>(0)?.parse()?;
                actual_visits.insert(id);
                let Some(exp_parent_val) = st.parent.get(&id) else {
                    bail!("visits contains page {id} not projected from sync_ledger");
                };
                let exp_parent = match exp_parent_val {
                    ParentValue::Root(_) => None,
                    ParentValue::Child(p) => Some(*p),
                };
                let act_parent: Option<VisitId> = row
                    .get::<_, Option<String>>(1)?
                    .map(|s| s.parse())
                    .transpose()?;
                let act_url: String = row.get(2)?;
                let act_title: String = row.get(3)?;
                let act_created: i64 = row.get(4)?;
                let act_opened: Option<i64> = row.get(5)?;
                let act_later: Option<i64> = row.get(6)?;
                let act_dismissed: Option<i64> = row.get(7)?;
                let act_settled: Option<i64> = row.get(8)?;
                let act_seat = SeatMark::from_columns(row.get(9)?, row.get(10)?)?;

                ensure!(
                    act_parent == exp_parent,
                    "parent mismatch on {id}: {act_parent:?} vs {exp_parent:?}"
                );
                ensure!(act_url == snap.url[&id], "url mismatch on {id}");
                let exp_title = snap.title.get(&id).map(String::as_str).unwrap_or("");
                ensure!(act_title == exp_title, "title mismatch on {id}");
                ensure!(
                    act_created == snap.graph.born[&id].created_at,
                    "created_at mismatch on {id}"
                );
                let exp_opened = snap.opened.get(&id).copied().flatten();
                ensure!(act_opened == exp_opened, "opened_at mismatch on {id}");
                let exp_later = snap.later.get(&id).copied().flatten();
                ensure!(act_later == exp_later, "later_at mismatch on {id}");
                let exp_dismissed = if exp_opened.is_some() {
                    None
                } else {
                    snap.dismissed.get(&id).copied().flatten()
                };
                ensure!(
                    act_dismissed == exp_dismissed,
                    "dismissed_at mismatch on {id}"
                );
                let exp_settled = snap.settled.get(&id).copied().flatten();
                ensure!(
                    act_settled == exp_settled,
                    "branch_settled_at mismatch on {id}"
                );
                let exp_seat = snap.seat.get(&id).copied().flatten();
                ensure!(
                    act_seat == exp_seat,
                    "seat mismatch on {id}: {act_seat:?} vs {exp_seat:?}"
                );
            }
        }
        ensure!(
            actual_visits.len() == st.materialized.len(),
            "visits count {} differs from ledger projection {}",
            actual_visits.len(),
            st.materialized.len()
        );
        project::check_held(&self.connection, &st, &snap.graph)?;

        let mut actual_origins: HashMap<VisitId, Origin> = HashMap::new();
        {
            let mut stmt = self.connection.prepare(
                "SELECT visit_id, source_page_url, source_citation_url, source_link_text, source_excerpt
                 FROM origins",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let id: VisitId = row.get::<_, String>(0)?.parse()?;
                actual_origins.insert(
                    id,
                    Origin {
                        source_page_url: row.get(1)?,
                        source_citation_url: row.get(2)?,
                        source_link_text: row.get(3)?,
                        source_excerpt: row.get(4)?,
                    },
                );
            }
        }
        let expected_origins: HashMap<VisitId, Origin> = snap
            .origins
            .into_iter()
            .filter(|(id, _)| st.materialized.contains(id))
            .collect();
        ensure!(
            actual_origins == expected_origins,
            "origins table disagrees with sync_ledger"
        );

        let mut actual_trees: HashSet<VisitId> = HashSet::new();
        {
            let mut stmt = self.connection.prepare(
                "SELECT root_id, life, name, holder, library, library_at, shelf_key, place, note
                 FROM tree_state",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let root: VisitId = row.get::<_, String>(0)?.parse()?;
                actual_trees.insert(root);
                let Some(exp) = st.roots.get(&root) else {
                    bail!("tree_state contains root {root} not projected from sync_ledger");
                };
                let act_life: String = row.get(1)?;
                let act_name: Option<String> = row.get(2)?;
                let act_holder: Option<DeviceId> = row
                    .get::<_, Option<String>>(3)?
                    .map(|s| s.parse())
                    .transpose()?;
                let act_lib: String = row.get(4)?;
                let act_lib_at: i64 = row.get(5)?;
                let act_key: Option<String> = row.get(6)?;
                let act_place: String = row.get(7)?;

                ensure!(act_life == exp.life.0, "life mismatch on tree {root}");
                ensure!(
                    row.get::<_, Option<String>>(8)? == exp.note,
                    "note mismatch on tree {root}"
                );
                ensure!(act_name == exp.name, "name mismatch on tree {root}");
                ensure!(act_holder == exp.holder, "holder mismatch on tree {root}");
                let exp_lib_name = match &exp.library {
                    LibraryValue::Ordinary => {
                        ensure!(
                            act_lib == "ordinary" && act_key.is_none(),
                            "library mismatch on tree {root}"
                        );
                        "ordinary"
                    }
                    LibraryValue::Saved { key, at } => {
                        ensure!(
                            act_lib == "saved"
                                && act_key.as_deref() == Some(key.as_str())
                                && act_lib_at == *at,
                            "saved library mismatch on tree {root}"
                        );
                        "saved"
                    }
                    LibraryValue::Settled { at } => {
                        ensure!(
                            act_lib == "settled" && act_key.is_none() && act_lib_at == *at,
                            "settled library mismatch on tree {root}"
                        );
                        "settled"
                    }
                };
                let exp_place = places::local_place(exp.holder, exp_lib_name, me);
                ensure!(
                    act_place == exp_place,
                    "place mismatch on tree {root}: {act_place} vs {exp_place}"
                );
            }
        }
        ensure!(
            actual_trees.len() == st.roots.len(),
            "tree_state count {} differs from ledger projection {}",
            actual_trees.len(),
            st.roots.len()
        );

        let expected_events: HashMap<EventUid, (Arrival, Stamp)> = snap
            .arrivals
            .into_iter()
            .filter(|(_, (arr, _))| st.materialized.contains(&arr.page))
            .collect();
        let mut actual_event_uids: HashSet<EventUid> = HashSet::new();
        {
            let mut stmt = self.connection.prepare(
                "SELECT uid, device, visit_id, from_visit_id, kind, at FROM visit_events",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let uid = EventUid(row.get(0)?);
                let Some((exp, stamp)) = expected_events.get(&uid) else {
                    bail!(
                        "visit_events contains uid {} not projected from sync_ledger",
                        uid.0
                    );
                };
                actual_event_uids.insert(uid.clone());
                let act_dev: Option<DeviceId> = row
                    .get::<_, Option<String>>(1)?
                    .map(|s| s.parse())
                    .transpose()?;
                let act_page: VisitId = row.get::<_, String>(2)?.parse()?;
                let act_from: Option<VisitId> = row
                    .get::<_, Option<String>>(3)?
                    .map(|s| s.parse())
                    .transpose()?;
                let act_kind = ArrivalKind::parse(&row.get::<_, String>(4)?)?;
                let act_at: i64 = row.get(5)?;

                // A received row names its device; a local one is history this database
                // wrote itself, under an id it held then. The table, not the ledger, says which.
                // A legacy arrival names no device and has a uid made from its legacy row, so
                // every database migrated from that file holds it under the one winning stamp.
                let named = project::named_device(exp, *stamp);
                match act_dev {
                    Some(d) => ensure!(d == named, "arrival device mismatch on {}", uid.0),
                    None => ensure!(
                        exp.device.is_none() || (mine.contains(&uid.0) && named == stamp.device),
                        "arrival device mismatch on {}: received, yet counted as local",
                        uid.0
                    ),
                }
                ensure!(act_page == exp.page, "arrival page mismatch on {}", uid.0);
                ensure!(act_kind == exp.kind, "arrival kind mismatch on {}", uid.0);
                ensure!(act_at == exp.at, "arrival at mismatch on {}", uid.0);
                match exp.from {
                    None => ensure!(act_from.is_none(), "arrival from mismatch on {}", uid.0),
                    Some(f) if st.materialized.contains(&f) => {
                        ensure!(act_from == Some(f), "arrival from mismatch on {}", uid.0);
                    }
                    // The ledger's `from` is a page no longer projected. The table may hold
                    // NULL (the delete nulled it) or a page an undo restored as a copy: the
                    // undo re-points `from` locally, and `from` never syncs after birth.
                    Some(_) => {
                        if let Some(af) = act_from {
                            ensure!(
                                st.materialized.contains(&af),
                                "arrival from points to missing page on {}",
                                uid.0
                            );
                        }
                    }
                }
            }
        }
        ensure!(
            actual_event_uids.len() == expected_events.len(),
            "visit_events count {} differs from ledger projection {}",
            actual_event_uids.len(),
            expected_events.len()
        );

        let mut actual_bookmarks: HashMap<Url, (String, Option<String>, String, i64, i64)> =
            HashMap::new();
        {
            let mut stmt = self.connection.prepare(
                "SELECT url, title, folder, order_key, added_at, position FROM bookmarks",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let u = Url::parse(&row.get::<_, String>(0)?)?;
                actual_bookmarks.insert(
                    u,
                    (
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ),
                );
            }
        }
        let expected_bookmarks: HashMap<Url, (String, Option<String>, String, i64)> = snap
            .bookmarks
            .into_iter()
            .map(|(u, b)| (u, (b.title, b.folder, b.key, b.added_at)))
            .collect();
        let actual_bookmark_fields: HashMap<Url, (String, Option<String>, String, i64)> =
            actual_bookmarks
                .iter()
                .map(|(u, (t, f, k, a, _))| (u.clone(), (t.clone(), f.clone(), k.clone(), *a)))
                .collect();
        ensure!(
            actual_bookmark_fields == expected_bookmarks,
            "bookmarks table disagrees with sync_ledger"
        );
        let mut by_folder: HashMap<Option<&str>, Vec<(&str, i64)>> = HashMap::new();
        for (_, folder, key, _, pos) in actual_bookmarks.values() {
            if !key.is_empty() {
                by_folder
                    .entry(folder.as_deref())
                    .or_default()
                    .push((key.as_str(), *pos));
            }
        }
        for (folder, mut entries) in by_folder {
            entries.sort_by_key(|&(_, pos)| pos);
            for pair in entries.windows(2) {
                ensure!(
                    pair[0].0 <= pair[1].0,
                    "bookmarks order_key disagrees with position in folder {:?}: {:?} vs {:?}",
                    folder,
                    pair[0],
                    pair[1]
                );
            }
        }

        let mut actual_captures: HashMap<String, SyncCapture> = HashMap::new();
        {
            let mut stmt = self.connection.prepare(
                "SELECT uid, visit_id, document_url, citation_url, title, body, captured_at,
                        kind, source_page_url, source_citation_url, source_link_text,
                        source_excerpt
                 FROM captures",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                actual_captures.insert(
                    row.get(0)?,
                    SyncCapture {
                        visit: row.get::<_, String>(1)?.parse()?,
                        document_url: row.get(2)?,
                        citation_url: row.get(3)?,
                        title: row.get(4)?,
                        body: row.get(5)?,
                        captured_at: row.get(6)?,
                        kind: CaptureKind::parse(&row.get::<_, String>(7)?)?,
                        source_page_url: row.get(8)?,
                        source_citation_url: row.get(9)?,
                        source_link_text: row.get(10)?,
                        source_excerpt: row.get(11)?,
                    },
                );
            }
        }
        for (uid, val) in &snap.captures {
            let CaptureValue::Live(exp) = val else {
                continue;
            };
            ensure!(
                Value::Capture(val.clone()).encode().len() <= MAX_SYNC_CAPTURE_BYTES,
                "synced capture {} exceeds MAX_SYNC_CAPTURE_BYTES",
                uid.0
            );
            if !st.materialized.contains(&exp.visit) {
                continue;
            }
            let Some(act) = actual_captures.get(&uid.0) else {
                bail!("captures table missing synced capture {}", uid.0);
            };
            ensure!(
                act == exp.as_ref(),
                "captures table disagrees with sync_ledger on {}",
                uid.0
            );
        }

        let actual_declined: HashSet<String> = {
            let mut stmt = self
                .connection
                .prepare("SELECT key FROM declined_suggestions")?;
            let out = stmt
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<HashSet<_>>>()?;
            out
        };
        ensure!(
            actual_declined == snap.declined,
            "declined_suggestions table disagrees with sync_ledger"
        );

        super::forest_on(&self.connection)?;
        Ok(())
    }
}
