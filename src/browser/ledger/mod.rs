pub(crate) mod columns;

use anyhow::{bail, Context, Result};
#[cfg(test)]
use rusqlite::Connection;
use rusqlite::Transaction;
use serde_json::json;
use url::Url;

use super::{Browser, DeviceId, VisitId};

/// Proof that the caller is the sync engine. A private field keeps `Pages` and `Views` from
/// touching the ledger directly.
#[allow(dead_code)]
pub(crate) struct Pass(());

#[cfg(test)]
#[allow(dead_code)]
impl Pass {
    pub(crate) fn for_test() -> Self {
        Self(())
    }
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

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Entity {
    Page(VisitId),
    Tree(TreeLife),
    Event(EventUid),
    Bookmark(Url),
    Declined(String),
    Device(DeviceId),
}

#[allow(dead_code)]
impl Entity {
    pub(crate) fn encode(&self) -> String {
        match self {
            Self::Page(id) => format!("p:{id}"),
            Self::Tree(life) => format!("t:{}", life.0),
            Self::Event(uid) => format!("e:{}", uid.0),
            Self::Bookmark(url) => format!("b:{}", url.as_str()),
            Self::Declined(key) => format!("d:{key}"),
            Self::Device(id) => format!("v:{id}"),
        }
    }

    pub(crate) fn decode(raw: &str) -> Result<Self> {
        let Some((prefix, rest)) = raw.split_once(':') else {
            bail!("Invalid ledger entity key: {raw}");
        };
        match prefix {
            "p" => Ok(Self::Page(rest.parse().context("Invalid page entity id")?)),
            "t" => {
                anyhow::ensure!(!rest.is_empty(), "Empty tree life entity id");
                Ok(Self::Tree(TreeLife(rest.to_owned())))
            }
            "e" => {
                anyhow::ensure!(!rest.is_empty(), "Empty arrival uid");
                Ok(Self::Event(EventUid(rest.to_owned())))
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
    Dismissed,
    Settled,
    Origin,
    Name,
    Holder,
    Released,
    Library,
    Arrival,
    Bookmark,
    Declined,
    Device,
    Retired,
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
        Self::Dismissed,
        Self::Settled,
        Self::Origin,
        Self::Name,
        Self::Holder,
        Self::Released,
        Self::Library,
        Self::Arrival,
        Self::Bookmark,
        Self::Declined,
        Self::Device,
        Self::Retired,
    ];

    pub(crate) fn rule(self) -> Rule {
        match self {
            Self::Opened => Rule::Earliest,
            Self::Released | Self::Gone | Self::Retired => Rule::Greatest,
            Self::Born | Self::Arrival => Rule::Once,
            Self::Parent
            | Self::Url
            | Self::Title
            | Self::Later
            | Self::Dismissed
            | Self::Settled
            | Self::Origin
            | Self::Name
            | Self::Holder
            | Self::Library
            | Self::Bookmark
            | Self::Declined
            | Self::Device => Rule::LastWriter,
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
            Self::Dismissed => "dismissed",
            Self::Settled => "settled",
            Self::Origin => "origin",
            Self::Name => "name",
            Self::Holder => "holder",
            Self::Released => "released",
            Self::Library => "library",
            Self::Arrival => "arrival",
            Self::Bookmark => "bookmark",
            Self::Declined => "declined",
            Self::Device => "device",
            Self::Retired => "retired",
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
            "dismissed" => Self::Dismissed,
            "settled" => Self::Settled,
            "origin" => Self::Origin,
            "name" => Self::Name,
            "holder" => Self::Holder,
            "released" => Self::Released,
            "library" => Self::Library,
            "arrival" => Self::Arrival,
            "bookmark" => Self::Bookmark,
            "declined" => Self::Declined,
            "device" => Self::Device,
            "retired" => Self::Retired,
            _ => return None,
        })
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Born(Born),
    Parent(ParentValue),
    Text(String),
    Time(Option<i64>),
    Origin(Option<Origin>),
    Name(Option<String>),
    Device(DeviceId),
    Stamp(Stamp),
    Library(LibraryValue),
    Arrival(Arrival),
    Bookmark(Option<BookmarkValue>),
    Flag(bool),
    Meta(DeviceMeta),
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
            Self::Origin(None) => "null".to_owned(),
            Self::Origin(Some(o)) => json!({
                "source_citation_url": o.source_citation_url,
                "source_excerpt": o.source_excerpt,
                "source_link_text": o.source_link_text,
                "source_page_url": o.source_page_url,
            })
            .to_string(),
            Self::Name(n) => json!(n).to_string(),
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
    pub seq: u64,
    pub kind: OutKind,
    pub body: Vec<u8>,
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

pub(super) const SCHEMA_19_TABLES: &str = "
CREATE TABLE sync_former (device_id TEXT PRIMARY KEY);
CREATE TABLE sync_ledger (
    entity    TEXT NOT NULL,
    field     TEXT NOT NULL,
    value     TEXT NOT NULL,
    stamp_ms  INTEGER NOT NULL,
    stamp_n   INTEGER NOT NULL,
    stamp_dev TEXT NOT NULL,
    stamp_cut INTEGER NOT NULL DEFAULT 0 CHECK (stamp_cut IN (0, 1)),
    out_seq   INTEGER,
    PRIMARY KEY (entity, field),
    CHECK (stamp_cut = 0 OR field = 'parent')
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
CREATE TABLE sync_devices (
    device_id TEXT PRIMARY KEY,
    name      TEXT NOT NULL,
    kind      TEXT NOT NULL CHECK (kind IN ('desktop', 'phone')),
    last_seen INTEGER,
    retired   INTEGER NOT NULL DEFAULT 0 CHECK (retired IN (0, 1))
);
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
            "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq)
             SELECT 'p:' || v.id, '{name}', {expr}, v.created_at, 0, s.device_id, 0, 0
             FROM visits v, sync_state s WHERE s.singleton = 1;"
        ))?;
    }
    let child_parent = columns::codec_expr_for(Field::Parent, "v", "");
    tx.execute_batch(&format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq)
         SELECT 'p:' || v.id, 'parent', {child_parent}, v.created_at, 0, s.device_id, 0, 0
         FROM visits v, sync_state s
         WHERE v.parent_id IS NOT NULL AND s.singleton = 1;"
    ))?;
    let origin_expr = columns::codec_expr_for(Field::Origin, "o", "");
    tx.execute_batch(&format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq)
         SELECT 'p:' || o.visit_id, 'origin', {origin_expr}, v.created_at, 0, s.device_id, 0, 0
         FROM origins o
         JOIN visits v ON v.id = o.visit_id
         JOIN sync_state s ON s.singleton = 1;"
    ))?;
    let name_expr = columns::codec_expr_for(Field::Name, "t", "");
    let lib_expr = columns::codec_expr_for(Field::Library, "t", "");
    tx.execute_batch(&format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq)
         SELECT 'p:' || t.root_id, 'parent', json_array('root', t.life), v.created_at, 0, s.device_id, 0, 0
         FROM tree_state t
         JOIN visits v ON v.id = t.root_id
         JOIN sync_state s ON s.singleton = 1;
         INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq)
         SELECT 't:' || t.life, 'name', {name_expr}, t.library_at, 0, s.device_id, 0, 0
         FROM tree_state t, sync_state s WHERE s.singleton = 1;
         INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq)
         SELECT 't:' || t.life, 'library', {lib_expr}, t.library_at, 0, s.device_id, 0, 0
         FROM tree_state t, sync_state s WHERE s.singleton = 1;
         INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq)
         SELECT 't:' || t.life, 'holder', json_quote(s.device_id), t.library_at, 0, s.device_id, 0, 0
         FROM tree_state t, sync_state s
         WHERE s.singleton = 1 AND t.holder = s.device_id;"
    ))?;
    let legacy_arrival = columns::codec_expr_for(Field::Arrival, "e", "NULL");
    tx.execute_batch(&format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq)
         SELECT 'e:' || e.uid, 'arrival', {legacy_arrival}, e.at, 0, s.device_id, 0, 0
         FROM visit_events e, sync_state s WHERE s.singleton = 1;"
    ))?;
    let bookmark_expr = columns::codec_expr_for(Field::Bookmark, "b", "");
    tx.execute_batch(&format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq)
         SELECT 'b:' || b.url, 'bookmark', {bookmark_expr}, b.added_at, 0, s.device_id, 0, 0
         FROM bookmarks b, sync_state s WHERE s.singleton = 1;
         INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq)
         SELECT 'd:' || d.key, 'declined', 'true', 0, 0, s.device_id, 0, 0
         FROM declined_suggestions d, sync_state s WHERE s.singleton = 1;
         UPDATE sync_state
         SET hlc_ms = MAX(0, COALESCE((SELECT MAX(stamp_ms) FROM sync_ledger), 0)),
             hlc_n = 0
         WHERE singleton = 1;"
    ))?;
    Ok(())
}

pub(super) fn install_triggers(tx: &Transaction<'_>) -> Result<()> {
    for sql in columns::capture_triggers() {
        tx.execute_batch(&sql)?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn drop_for_legacy_18(c: &Connection) -> Result<()> {
    let trigger_names: Vec<String> = {
        let mut stmt = c.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'sync_capture_%'",
        )?;
        let out = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out
    };
    for name in trigger_names {
        c.execute(&format!("DROP TRIGGER \"{name}\""), [])?;
    }
    c.execute_batch(
        "DROP TABLE IF EXISTS sync_former;
         DROP TABLE IF EXISTS sync_ledger;
         DROP TABLE IF EXISTS sync_outbox;
         DROP TABLE IF EXISTS sync_cursors;
         DROP TABLE IF EXISTS sync_devices;",
    )?;
    Ok(())
}

#[allow(dead_code)]
impl Browser {
    pub(crate) fn ledger_device_id(&self) -> Result<DeviceId> {
        super::places::device_id_on(&self.connection)
    }
}
