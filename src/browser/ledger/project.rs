//! The ledger's winners projected into the domain tables. `ledger_apply` calls `project` inside
//! its transaction; it is the only writer of remote changes. Each table is diffed against the
//! structure and written under `applying = 1`, so the capture triggers stay quiet, then
//! `forest_on` validates the result before the caller commits.

use std::collections::{HashMap, HashSet};

use anyhow::{bail, ensure, Result};
use rusqlite::{params, Connection, Transaction};
use url::Url;

use super::columns::{Class, COLUMNS};
use super::merge::{self, PageGraph, Structure};
use super::{
    places, Arrival, ArrivalKind, BookmarkValue, CaptureUid, CaptureValue, DeviceId, DeviceMeta,
    Entity, EventUid, Field, LibraryValue, Origin, ParentValue, SeatMark, Stamp, SyncCapture,
    TreeId, Value, VisitId,
};

/// Every winning row of `sync_ledger`, parsed: the structure's input plus the page columns the
/// projection copies.
#[derive(Debug, Default)]
pub(crate) struct LedgerSnapshot {
    pub graph: PageGraph,
    pub url: HashMap<VisitId, String>,
    pub title: HashMap<VisitId, String>,
    pub opened: HashMap<VisitId, Option<i64>>,
    pub later: HashMap<VisitId, Option<i64>>,
    pub seat: HashMap<VisitId, Option<SeatMark>>,
    pub dismissed: HashMap<VisitId, Option<i64>>,
    pub settled: HashMap<VisitId, Option<i64>>,
    pub origins: HashMap<VisitId, Origin>,
    pub arrivals: HashMap<EventUid, (Arrival, Stamp)>,
    pub captures: HashMap<CaptureUid, CaptureValue>,
    pub bookmarks: HashMap<Url, BookmarkValue>,
    pub declined: HashSet<String>,
    pub devices: HashMap<DeviceId, DeviceMeta>,
    pub max_stamp: Option<(i64, u32)>,
}

impl LedgerSnapshot {
    fn opened_at(&self, page: VisitId) -> Option<i64> {
        self.opened.get(&page).copied().flatten()
    }
}

/// What one projection changed, for `Applied`.
#[derive(Debug, Default)]
pub(crate) struct ProjectOutcome {
    pub removed: HashSet<VisitId>,
    pub left_here: Vec<TreeId>,
    pub cut: Vec<TreeId>,
    pub forest_changed: bool,
}

pub(crate) fn load_snapshot(conn: &Connection) -> Result<LedgerSnapshot> {
    let mut snap = LedgerSnapshot::default();
    let mut stmt = conn.prepare(
        "SELECT entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut
         FROM sync_ledger",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let entity_raw: String = row.get(0)?;
        let field_raw: String = row.get(1)?;
        let stamp = Stamp {
            ms: row.get(3)?,
            n: row.get(4)?,
            device: row.get::<_, String>(5)?.parse()?,
            cut: row.get::<_, i64>(6)? != 0,
        };
        let pair = (stamp.ms, stamp.n);
        if snap.max_stamp.is_none_or(|cur| pair > cur) {
            snap.max_stamp = Some(pair);
        }
        if field_raw == Field::Workspace.name() {
            continue;
        }
        let value_raw: String = row.get(2)?;
        let entity = Entity::decode(&entity_raw)?;
        let (field, val) = Value::decode(&field_raw, &value_raw)?;
        let Some(field) = field else {
            continue;
        };
        match (entity, field, val) {
            (Entity::Page(id), Field::Born, Value::Born(b)) => {
                snap.graph.born.insert(id, b);
            }
            (Entity::Page(id), Field::Gone, Value::Flag(true)) => {
                snap.graph.gone.insert(id);
            }
            (Entity::Page(_), Field::Gone, Value::Flag(false)) => {}
            (Entity::Page(id), Field::Parent, Value::Parent(p)) => {
                snap.graph.parent.insert(id, (p, stamp));
            }
            (Entity::Page(id), Field::Url, Value::Text(u)) => {
                snap.graph.has_url.insert(id);
                snap.url.insert(id, u);
            }
            (Entity::Page(id), Field::Title, Value::Text(t)) => {
                snap.title.insert(id, t);
            }
            (Entity::Page(id), Field::Opened, Value::Time(t)) => {
                if t.is_some() {
                    snap.graph.opened.insert(id);
                }
                snap.opened.insert(id, t);
            }
            (Entity::Page(id), Field::Later, Value::Time(t)) => {
                snap.later.insert(id, t);
            }
            (Entity::Page(id), Field::Seat, Value::Seat(s)) => {
                snap.seat.insert(id, s);
            }
            (Entity::Page(_), Field::Seat, Value::Unknown(_)) => {}
            (Entity::Page(id), Field::Dismissed, Value::Time(t)) => {
                snap.dismissed.insert(id, t);
            }
            (Entity::Page(id), Field::Settled, Value::Time(t)) => {
                snap.settled.insert(id, t);
            }
            (Entity::Page(id), Field::Origin, Value::Origin(Some(o))) => {
                snap.origins.insert(id, o);
            }
            (Entity::Page(id), Field::Origin, Value::Origin(None)) => {
                snap.origins.remove(&id);
            }
            (Entity::Tree(life), Field::Note, Value::Note(note)) => {
                snap.graph.trees.entry(life).or_default().note = note;
            }
            (Entity::Tree(life), Field::Name, Value::Name(n)) => {
                snap.graph.trees.entry(life).or_default().name = n;
            }
            (Entity::Tree(life), Field::Holder, Value::Device(dev)) => {
                snap.graph.trees.entry(life).or_default().holder = Some((dev, stamp));
            }
            (Entity::Tree(life), Field::Released, Value::Stamp(s)) => {
                snap.graph.trees.entry(life).or_default().released = Some(s);
            }
            (Entity::Tree(life), Field::Library, Value::Library(lib)) => {
                snap.graph.trees.entry(life).or_default().library = Some(lib);
            }
            (Entity::Event(uid), Field::Arrival, Value::Arrival(arr)) => {
                snap.arrivals.insert(uid, (arr, stamp));
            }
            (Entity::Capture(uid), Field::Capture, Value::Capture(cap)) => {
                snap.captures.insert(uid, cap);
            }
            (Entity::Bookmark(u), Field::Bookmark, Value::Bookmark(Some(b))) => {
                snap.bookmarks.insert(u, b);
            }
            (Entity::Bookmark(u), Field::Bookmark, Value::Bookmark(None)) => {
                snap.bookmarks.remove(&u);
            }
            (Entity::Declined(k), Field::Declined, Value::Flag(true)) => {
                snap.declined.insert(k);
            }
            (Entity::Declined(k), Field::Declined, Value::Flag(false)) => {
                snap.declined.remove(&k);
            }
            (Entity::Device(d), Field::Retired, Value::Flag(true)) => {
                snap.graph.retired.insert(d);
            }
            (Entity::Device(_), Field::Retired, Value::Flag(false)) => {}
            (Entity::Device(d), Field::Device, Value::Meta(m)) => {
                snap.devices.insert(d, m);
            }
            (Entity::Sealed(_), Field::Sealed, Value::Sealed(_)) => {}
            (e, f, v) => {
                bail!("Mismatched entity/field/value in ledger: {e:?} {f:?} {v:?}")
            }
        }
    }
    Ok(snap)
}

#[cfg(test)]
thread_local! {
    /// A broken rule for the fault test: it edits the structure before anything is written.
    pub(crate) static FAULT: std::cell::Cell<Option<fn(&mut Structure)>> =
        const { std::cell::Cell::new(None) };
}

/// Projects the ledger into the tables and validates them. Writes each cycle repair the
/// structure finds back to the ledger (`out_seq = 0`), so this device publishes it.
/// `own_parents` holds the parents this database wrote that the caller's merge replaced; the
/// pages where the winner is now that very edge's repair, made elsewhere, were cut here.
pub(crate) fn project(
    tx: &Transaction<'_>,
    own_parents: &HashMap<VisitId, Stamp>,
) -> Result<ProjectOutcome> {
    let me = places::device_id_on(tx)?;
    let mut snap = load_snapshot(tx)?;
    let mut st = merge::structure(&snap.graph);
    let mut cut: Vec<TreeId> = own_parents
        .iter()
        .filter(|&(p, edge)| {
            snap.graph
                .parent
                .get(p)
                .is_some_and(|&(_, winner)| winner == edge.repair())
        })
        .map(|(&p, _)| TreeId(p))
        .collect();
    if !st.cuts.is_empty() {
        for c in &st.cuts {
            let mine: bool = tx.query_row(
                "SELECT mine FROM sync_ledger WHERE entity = ?1 AND field = 'parent'",
                [Entity::Page(c.page).encode()],
                |r| r.get(0),
            )?;
            write_repair(tx, &c.repair())?;
            snap.graph
                .parent
                .insert(c.page, (ParentValue::Root(c.life()), c.edge.repair()));
            if mine {
                cut.push(TreeId(c.page));
            }
        }
        st = merge::structure(&snap.graph);
        ensure!(st.cuts.is_empty(), "A cycle remained after its repair.");
    }
    cut.sort_by_key(|t| t.root().0);
    cut.dedup();
    #[cfg(test)]
    if let Some(fault) = FAULT.get() {
        fault(&mut st);
    }

    let before = Before::read(tx)?;
    tx.execute("UPDATE sync_state SET applying = 1 WHERE singleton = 1", [])?;
    tx.execute_batch("PRAGMA defer_foreign_keys = ON;")?;
    let held = Held::read(tx)?;
    let waiting: Vec<VisitId> = before
        .visits
        .keys()
        .copied()
        .filter(|id| !st.materialized.contains(id) && !snap.graph.gone.contains(id))
        .collect();
    held.hold(tx, &waiting)?;
    let mut changed = clear_current(tx, &before, &st, &snap)?;
    changed |= drop_trees(tx, &before, &st)?;
    changed |= write_visits(tx, &before, &st, &snap)?;
    held.put_back(tx, |id| {
        st.materialized.contains(id) && !before.visits.contains_key(id)
    })?;
    changed |= write_arrivals(tx, &st, &snap)?;
    changed |= write_trees(tx, &before, &st, &snap, me)?;
    places::compact_tabs(tx)?;
    let removed = remove_visits(tx, &before, &st)?;
    changed |= !removed.is_empty();
    changed |= write_origins(tx, &st, &snap)?;
    changed |= write_captures(tx, &st, &snap)?;
    changed |= write_bookmarks(tx, &snap)?;
    changed |= write_declined(tx, &snap)?;
    write_devices(tx, &snap)?;
    tx.execute("UPDATE sync_state SET applying = 0 WHERE singleton = 1", [])?;

    check_held(tx, &st, &snap.graph)?;
    super::super::forest_on(tx)?;
    ensure!(
        !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "Foreign key violation after sync projection."
    );

    let mut left_here: Vec<TreeId> = before
        .trees
        .iter()
        .filter(|(_, t)| t.place == "tab")
        .map(|(&r, _)| r)
        .filter(|r| st.roots.get(r).is_none_or(|root| root.holder != Some(me)))
        .map(TreeId)
        .collect();
    left_here.sort_by_key(|t| t.root().0);
    Ok(ProjectOutcome {
        removed,
        left_here,
        cut,
        forest_changed: changed,
    })
}

fn write_repair(tx: &Transaction<'_>, repair: &super::Assertion) -> Result<()> {
    tx.execute(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0)
         ON CONFLICT(entity, field) DO UPDATE SET
           value = excluded.value, stamp_ms = excluded.stamp_ms, stamp_n = excluded.stamp_n,
           stamp_dev = excluded.stamp_dev, stamp_cut = excluded.stamp_cut, out_seq = 0, mine = 0",
        params![
            repair.entity.encode(),
            repair.raw_field,
            repair.value.encode(),
            repair.stamp.ms,
            repair.stamp.n,
            repair.stamp.device.to_string(),
            i64::from(repair.stamp.cut),
        ],
    )?;
    Ok(())
}

#[derive(Eq, PartialEq)]
struct VisitRow {
    parent_id: Option<VisitId>,
    url: String,
    title: String,
    created_at: i64,
    opened_at: Option<i64>,
    later_at: Option<i64>,
    seat: Option<SeatMark>,
    dismissed_at: Option<i64>,
    branch_settled_at: Option<i64>,
}

#[derive(Eq, PartialEq)]
struct TreeRow {
    life: String,
    last_visit_id: VisitId,
    name: Option<String>,
    note: Option<String>,
    holder: Option<DeviceId>,
    library: &'static str,
    library_at: i64,
    shelf_key: Option<String>,
    place: &'static str,
    position: Option<i64>,
    pinned: bool,
}

/// The tables as they were before this projection.
struct Before {
    visits: HashMap<VisitId, VisitRow>,
    trees: HashMap<VisitId, TreeRow>,
    current: Option<VisitId>,
}

fn library_name(raw: &str) -> Result<&'static str> {
    Ok(match raw {
        "ordinary" => "ordinary",
        "saved" => "saved",
        "settled" => "settled",
        _ => bail!("Unknown tree library {raw}"),
    })
}

fn place_name(raw: &str) -> Result<&'static str> {
    Ok(match raw {
        "tab" => "tab",
        "elsewhere" => "elsewhere",
        "shelf" => "shelf",
        "history" => "history",
        _ => bail!("Unknown tree place {raw}"),
    })
}

impl Before {
    fn read(tx: &Transaction<'_>) -> Result<Self> {
        let mut visits = HashMap::new();
        let mut stmt = tx.prepare(
            "SELECT id, parent_id, url, title, created_at, opened_at, later_at, dismissed_at,
                    branch_settled_at, seat, seat_at
             FROM visits",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            visits.insert(
                row.get::<_, String>(0)?.parse()?,
                VisitRow {
                    parent_id: row
                        .get::<_, Option<String>>(1)?
                        .map(|s| s.parse())
                        .transpose()?,
                    url: row.get(2)?,
                    title: row.get(3)?,
                    created_at: row.get(4)?,
                    opened_at: row.get(5)?,
                    later_at: row.get(6)?,
                    dismissed_at: row.get(7)?,
                    branch_settled_at: row.get(8)?,
                    seat: SeatMark::from_columns(row.get(9)?, row.get(10)?)?,
                },
            );
        }
        let mut trees = HashMap::new();
        let mut stmt = tx.prepare(
            "SELECT root_id, life, last_visit_id, name, holder, library, library_at, shelf_key,
                    place, position, pinned, note
             FROM tree_state",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            trees.insert(
                row.get::<_, String>(0)?.parse()?,
                TreeRow {
                    life: row.get(1)?,
                    last_visit_id: row.get::<_, String>(2)?.parse()?,
                    name: row.get(3)?,
                    note: row.get(11)?,
                    holder: row
                        .get::<_, Option<String>>(4)?
                        .map(|s| s.parse())
                        .transpose()?,
                    library: library_name(&row.get::<_, String>(5)?)?,
                    library_at: row.get(6)?,
                    shelf_key: row.get(7)?,
                    place: place_name(&row.get::<_, String>(8)?)?,
                    position: row.get(9)?,
                    pinned: row.get::<_, i64>(10)? != 0,
                },
            );
        }
        let current = tx
            .query_row(
                "SELECT current_id FROM session WHERE singleton = 1",
                [],
                |r| r.get::<_, Option<String>>(0),
            )?
            .map(|s| s.parse())
            .transpose()?;
        Ok(Self {
            visits,
            trees,
            current,
        })
    }
}

/// The window keeps showing its page while it stays an opened page, even when its tree now
/// lives on another device. A removed page leaves the window to land as after a local delete.
fn clear_current(
    tx: &Transaction<'_>,
    before: &Before,
    st: &Structure,
    snap: &LedgerSnapshot,
) -> Result<bool> {
    let Some(cur) = before.current else {
        return Ok(false);
    };
    if st.materialized.contains(&cur) && snap.opened_at(cur).is_some() {
        return Ok(false);
    }
    tx.execute(
        "UPDATE session SET current_id = NULL WHERE singleton = 1",
        [],
    )?;
    Ok(true)
}

fn drop_trees(tx: &Transaction<'_>, before: &Before, st: &Structure) -> Result<bool> {
    let mut changed = false;
    let mut stmt = tx.prepare("DELETE FROM tree_state WHERE root_id = ?1")?;
    for root in before.trees.keys() {
        if !st.roots.contains_key(root) {
            stmt.execute([root.to_string()])?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Inserts and updates every materialized page. Foreign keys are deferred, so a child may be
/// written before its parent.
fn write_visits(
    tx: &Transaction<'_>,
    before: &Before,
    st: &Structure,
    snap: &LedgerSnapshot,
) -> Result<bool> {
    let mut insert = tx.prepare(
        "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at, later_at,
                            dismissed_at, branch_settled_at, seat, seat_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    let mut update = tx.prepare(
        "UPDATE visits
         SET parent_id = ?2, url = ?3, title = ?4, created_at = ?5, opened_at = ?6,
             later_at = ?7, dismissed_at = ?8, branch_settled_at = ?9, seat = ?10, seat_at = ?11
         WHERE id = ?1",
    )?;
    let mut changed = false;
    let mut pages: Vec<VisitId> = st.materialized.iter().copied().collect();
    pages.sort_by_key(|id| id.0);
    for id in pages {
        let opened_at = snap.opened_at(id);
        let want = VisitRow {
            parent_id: match st.parent.get(&id) {
                Some(ParentValue::Child(p)) => Some(*p),
                _ => None,
            },
            url: snap.url.get(&id).cloned().unwrap_or_default(),
            title: snap.title.get(&id).cloned().unwrap_or_default(),
            created_at: snap.graph.born.get(&id).map_or(0, |b| b.created_at),
            opened_at,
            later_at: snap.later.get(&id).copied().flatten(),
            seat: snap.seat.get(&id).copied().flatten(),
            // The read-versus-dismiss clamp: an opened page is never dismissed.
            dismissed_at: if opened_at.is_some() {
                None
            } else {
                snap.dismissed.get(&id).copied().flatten()
            },
            branch_settled_at: snap.settled.get(&id).copied().flatten(),
        };
        let values = params![
            id.to_string(),
            want.parent_id.map(|p| p.to_string()),
            want.url,
            want.title,
            want.created_at,
            want.opened_at,
            want.later_at,
            want.dismissed_at,
            want.branch_settled_at,
            want.seat.map(|m| m.seat.as_str()),
            want.seat.map(|m| m.since),
        ];
        match before.visits.get(&id) {
            Some(have) if *have == want => {}
            Some(_) => {
                update.execute(values)?;
                changed = true;
            }
            None => {
                insert.execute(values)?;
                changed = true;
            }
        }
    }
    Ok(changed)
}

/// The device an arrival names. A legacy arrival names none and comes from the device that
/// wrote its row.
pub(crate) fn named_device(arrival: &Arrival, stamp: Stamp) -> DeviceId {
    arrival.device.unwrap_or(stamp.device)
}

/// Arrivals of materialized pages. A row already in the table keeps its attribution: this
/// database's own history stays local (`device IS NULL`), whatever stamp later wins. A row this
/// call inserts was received, so it names its device, even this one's (another device's undo
/// copies the arrivals it restores), and gets a high local id, which the local readers ignore.
/// The order among new rows is (at, uid).
fn write_arrivals(tx: &Transaction<'_>, st: &Structure, snap: &LedgerSnapshot) -> Result<bool> {
    struct Have {
        id: i64,
        device: Option<String>,
        visit_id: VisitId,
        from_visit_id: Option<VisitId>,
        kind: ArrivalKind,
        at: i64,
    }
    let mut have: HashMap<String, Have> = HashMap::new();
    {
        let mut stmt = tx.prepare(
            "SELECT id, uid, device, visit_id, from_visit_id, kind, at FROM visit_events",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            have.insert(
                row.get(1)?,
                Have {
                    id: row.get(0)?,
                    device: row.get(2)?,
                    visit_id: row.get::<_, String>(3)?.parse()?,
                    from_visit_id: row
                        .get::<_, Option<String>>(4)?
                        .map(|s| s.parse())
                        .transpose()?,
                    kind: ArrivalKind::parse(&row.get::<_, String>(5)?)?,
                    at: row.get(6)?,
                },
            );
        }
    }
    let mut want: Vec<(&str, &Arrival, Stamp)> = snap
        .arrivals
        .iter()
        .filter(|(_, (a, _))| st.materialized.contains(&a.page))
        .map(|(uid, (a, stamp))| (uid.0.as_str(), a, *stamp))
        .collect();
    want.sort_by(|(ua, a, _), (ub, b, _)| (a.at, *ua).cmp(&(b.at, *ub)));
    let wanted: HashSet<&str> = want.iter().map(|(uid, _, _)| *uid).collect();

    let mut changed = false;
    let mut delete = tx.prepare("DELETE FROM visit_events WHERE id = ?1")?;
    for (uid, h) in &have {
        if !wanted.contains(uid.as_str()) {
            delete.execute([h.id])?;
            changed = true;
        }
    }
    let mut insert = tx.prepare(
        "INSERT INTO visit_events(uid, device, visit_id, from_visit_id, kind, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    let mut update = tx.prepare(
        "UPDATE visit_events SET device = ?2, visit_id = ?3, from_visit_id = ?4, kind = ?5, at = ?6
         WHERE id = ?1",
    )?;
    for (uid, a, stamp) in want {
        let named = named_device(a, stamp).to_string();
        let from = a.from.filter(|f| st.materialized.contains(f));
        match have.get(uid) {
            Some(h) => {
                // An undo re-points `from` at the restored copy of a deleted page; the ledger
                // still names the gone page, so a materialized local `from` is kept then.
                let from = from.or(h.from_visit_id.filter(|f| st.materialized.contains(f)));
                // Local stays local; a received legacy arrival names whichever migrated
                // database's stamp wins now.
                let device = h.device.as_ref().map(|_| named.clone());
                if h.device != device
                    || h.visit_id != a.page
                    || h.from_visit_id != from
                    || h.kind != a.kind
                    || h.at != a.at
                {
                    update.execute(params![
                        h.id,
                        device,
                        a.page.to_string(),
                        from.map(|f| f.to_string()),
                        a.kind.as_str(),
                        a.at,
                    ])?;
                    changed = true;
                }
            }
            None => {
                insert.execute(params![
                    uid,
                    named,
                    a.page.to_string(),
                    from.map(|f| f.to_string()),
                    a.kind.as_str(),
                    a.at,
                ])?;
                changed = true;
            }
        }
    }
    Ok(changed)
}

/// The resting page: kept while it is an opened page of the tree; else this device's newest
/// arrival there; else anyone's newest by (at, uid); else the tree's newest opened page. Every
/// candidate is an opened page of the tree, so the resting-page trigger cannot reject it.
fn choose_rest(
    tx: &Transaction<'_>,
    members: &[VisitId],
    kept: Option<VisitId>,
    snap: &LedgerSnapshot,
) -> Result<Option<VisitId>> {
    let opened: Vec<VisitId> = members
        .iter()
        .copied()
        .filter(|&m| snap.opened_at(m).is_some())
        .collect();
    if let Some(cur) = kept.filter(|k| opened.contains(k)) {
        return Ok(Some(cur));
    }
    let mut mine: Option<(i64, VisitId)> = None;
    let mut anyone: Option<(i64, String, VisitId)> = None;
    let mut stmt =
        tx.prepare_cached("SELECT id, uid, device, at FROM visit_events WHERE visit_id = ?1")?;
    for &m in &opened {
        let mut rows = stmt.query([m.to_string()])?;
        while let Some(row) = rows.next()? {
            let (id, uid, device, at): (i64, String, Option<String>, i64) =
                (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
            if device.is_none() && mine.as_ref().is_none_or(|b| id > b.0) {
                mine = Some((id, m));
            }
            if anyone
                .as_ref()
                .is_none_or(|b| (at, uid.as_str()) > (b.0, b.1.as_str()))
            {
                anyone = Some((at, uid, m));
            }
        }
    }
    Ok(mine
        .map(|(_, p)| p)
        .or(anyone.map(|(_, _, p)| p))
        .or_else(|| {
            opened
                .iter()
                .copied()
                .max_by_key(|&m| (snap.opened_at(m), m.0))
        }))
}

/// One tree row per materialized root. Holder and library come from the ledger; place is
/// their local view; tab order, pins and the resting page are this device's own.
fn write_trees(
    tx: &Transaction<'_>,
    before: &Before,
    st: &Structure,
    snap: &LedgerSnapshot,
    me: DeviceId,
) -> Result<bool> {
    let mut next_tab = before
        .trees
        .values()
        .filter_map(|t| (t.place == "tab").then_some(t.position).flatten())
        .max()
        .unwrap_or(-1)
        + 1;
    let mut roots: Vec<VisitId> = st.roots.keys().copied().collect();
    roots.sort_by_key(|r| r.0);
    let mut insert = tx.prepare(
        "INSERT INTO tree_state(root_id, life, last_visit_id, name, holder, library, library_at,
                                shelf_key, place, position, pinned, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    let mut update = tx.prepare(
        "UPDATE tree_state
         SET life = ?2, last_visit_id = ?3, name = ?4, holder = ?5, library = ?6,
             library_at = ?7, shelf_key = ?8, place = ?9, position = ?10, pinned = ?11, note = ?12
         WHERE root_id = ?1",
    )?;
    let mut changed = false;
    for root_id in roots {
        let root = &st.roots[&root_id];
        let have = before.trees.get(&root_id);
        let members = st.members.get(&root_id).map_or(&[][..], Vec::as_slice);
        let Some(last_visit_id) = choose_rest(tx, members, have.map(|t| t.last_visit_id), snap)?
        else {
            bail!("Tree {root_id} has no opened page to rest on.");
        };
        let (library, library_at, shelf_key) = match &root.library {
            LibraryValue::Ordinary => {
                let at = have
                    .filter(|t| t.library == "ordinary")
                    .map(|t| t.library_at)
                    .unwrap_or_else(|| snap.graph.born.get(&root_id).map_or(0, |b| b.created_at));
                ("ordinary", at, None)
            }
            LibraryValue::Saved { key, at } => ("saved", *at, Some(key.clone())),
            LibraryValue::Settled { at } => ("settled", *at, None),
        };
        let place = places::local_place(root.holder, library, me);
        let (position, pinned) = match (place, have) {
            ("tab", Some(t)) if t.place == "tab" => (t.position, t.pinned),
            ("tab", _) => {
                next_tab += 1;
                (Some(next_tab - 1), false)
            }
            ("shelf", Some(t)) if t.place == "shelf" => (t.position, false),
            ("shelf", _) => (Some(0), false),
            _ => (None, false),
        };
        let want = TreeRow {
            life: root.life.0.clone(),
            last_visit_id,
            name: root.name.clone(),
            note: root.note.clone(),
            holder: root.holder,
            library,
            library_at,
            shelf_key,
            place,
            position,
            pinned,
        };
        if have == Some(&want) {
            continue;
        }
        let values = params![
            root_id.to_string(),
            want.life,
            want.last_visit_id.to_string(),
            want.name,
            want.holder.map(|d| d.to_string()),
            want.library,
            want.library_at,
            want.shelf_key,
            want.place,
            want.position,
            want.pinned,
            want.note,
        ];
        if have.is_some() {
            update.execute(values)?;
        } else {
            insert.execute(values)?;
        }
        changed = true;
    }
    Ok(changed)
}

/// Rows of pages the ledger keeps but does not project for now: a page waiting for its
/// parent, its url, or an opened page in its tree. A merge cannot rebuild them (captures,
/// downloads, the arrival log's local order, scroll position), so they wait in `sync_held`,
/// one JSON object per row, and come back with the page, under their own ids: those tables
/// never hand an id out twice. Only a winning `gone` drops them, in `merge_assertion`.
struct Held {
    /// Each table whose rows leave with their page (`ON DELETE CASCADE` on `visits`): its
    /// page column and its columns.
    tables: Vec<(String, String, Vec<String>)>,
    /// Pages with held rows.
    pages: HashSet<VisitId>,
}

fn json_row(columns: &[impl AsRef<str>]) -> String {
    let pairs: Vec<String> = columns
        .iter()
        .map(|c| format!("'{0}', \"{0}\"", c.as_ref()))
        .collect();
    format!("json_object({})", pairs.join(", "))
}

fn local_visit_columns() -> Vec<&'static str> {
    COLUMNS
        .iter()
        .filter(|c| c.table == "visits" && matches!(c.class, Class::Local(_)))
        .map(|c| c.column)
        .collect()
}

fn id_list(pages: impl IntoIterator<Item = VisitId>) -> String {
    serde_json::Value::from_iter(pages.into_iter().map(|p| p.to_string())).to_string()
}

impl Held {
    fn read(tx: &Transaction<'_>) -> Result<Self> {
        let mut tables = Vec::new();
        for (table, column, action) in places::visit_references(tx)? {
            if action != "CASCADE" {
                continue;
            }
            let columns = tx
                .prepare("SELECT name FROM pragma_table_info(?1) ORDER BY cid")?
                .query_map([&table], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            tables.push((table, column, columns));
        }
        let pages = tx
            .prepare("SELECT DISTINCT visit_id FROM sync_held")?
            .query_map([], |r| r.get::<_, String>(0))?
            .map(|id| Ok(id?.parse()?))
            .collect::<Result<_>>()?;
        Ok(Self { tables, pages })
    }

    /// Copies the rows of `pages`, about to leave `visits`, into `sync_held`.
    fn hold(&self, tx: &Transaction<'_>, pages: &[VisitId]) -> Result<()> {
        if pages.is_empty() {
            return Ok(());
        }
        let ids = id_list(pages.iter().copied());
        for (table, column, columns) in &self.tables {
            tx.execute(
                &format!(
                    "INSERT INTO sync_held(visit_id, tbl, row)
                     SELECT \"{column}\", ?2, {} FROM \"{table}\"
                     WHERE \"{column}\" IN (SELECT value FROM json_each(?1))",
                    json_row(columns)
                ),
                params![ids, table],
            )?;
        }
        tx.execute(
            &format!(
                "INSERT INTO sync_held(visit_id, tbl, row)
                 SELECT id, 'visits', {} FROM visits WHERE id IN (SELECT value FROM json_each(?1))",
                json_row(&local_visit_columns())
            ),
            [ids],
        )?;
        Ok(())
    }

    /// Puts back the rows of held pages projected again.
    fn put_back(&self, tx: &Transaction<'_>, back: impl Fn(&VisitId) -> bool) -> Result<()> {
        let pages: Vec<VisitId> = self.pages.iter().copied().filter(back).collect();
        if pages.is_empty() {
            return Ok(());
        }
        let ids = id_list(pages);
        let held = "tbl = ?2 AND visit_id IN (SELECT value FROM json_each(?1))";
        for (table, _, columns) in &self.tables {
            let names: Vec<String> = columns.iter().map(|c| format!("\"{c}\"")).collect();
            let values: Vec<String> = columns
                .iter()
                .map(|c| format!("json_extract(row, '$.{c}')"))
                .collect();
            tx.execute(
                &format!(
                    "INSERT INTO \"{table}\"({}) SELECT {} FROM sync_held WHERE {held}",
                    names.join(", "),
                    values.join(", ")
                ),
                params![ids, table],
            )?;
        }
        let set: Vec<String> = local_visit_columns()
            .iter()
            .map(|c| {
                format!(
                    "\"{c}\" = (SELECT json_extract(row, '$.{c}') FROM sync_held
                                 WHERE tbl = 'visits' AND visit_id = visits.id)"
                )
            })
            .collect();
        tx.execute(
            &format!(
                "UPDATE visits SET {} WHERE id IN (SELECT value FROM json_each(?1))",
                set.join(", ")
            ),
            [&ids],
        )?;
        tx.execute(
            "DELETE FROM sync_held WHERE visit_id IN (SELECT value FROM json_each(?1))",
            [&ids],
        )?;
        Ok(())
    }
}

/// `sync_held` keeps rows of waiting pages only: pages the ledger has, neither projected nor
/// gone.
pub(crate) fn check_held(conn: &Connection, st: &Structure, graph: &PageGraph) -> Result<()> {
    let mut stmt = conn.prepare("SELECT DISTINCT visit_id FROM sync_held")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let page: VisitId = row.get::<_, String>(0)?.parse()?;
        ensure!(
            graph.born.contains_key(&page)
                && !st.materialized.contains(&page)
                && !graph.gone.contains(&page),
            "sync_held keeps rows of page {page}, which is not waiting"
        );
    }
    Ok(())
}

/// Deletes pages no longer materialized (gone, waiting, or in a hidden tree). Their origins,
/// captures, downloads and arrivals go by cascade; a waiting page's were held first.
fn remove_visits(
    tx: &Transaction<'_>,
    before: &Before,
    st: &Structure,
) -> Result<HashSet<VisitId>> {
    let removed: HashSet<VisitId> = before
        .visits
        .keys()
        .copied()
        .filter(|id| !st.materialized.contains(id))
        .collect();
    let mut stmt = tx.prepare("DELETE FROM visits WHERE id = ?1")?;
    for id in &removed {
        stmt.execute([id.to_string()])?;
    }
    Ok(removed)
}

fn write_origins(tx: &Transaction<'_>, st: &Structure, snap: &LedgerSnapshot) -> Result<bool> {
    let mut have: HashMap<VisitId, Origin> = HashMap::new();
    {
        let mut stmt = tx.prepare(
            "SELECT visit_id, source_page_url, source_citation_url, source_link_text,
                    source_excerpt
             FROM origins",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            have.insert(
                row.get::<_, String>(0)?.parse()?,
                Origin {
                    source_page_url: row.get(1)?,
                    source_citation_url: row.get(2)?,
                    source_link_text: row.get(3)?,
                    source_excerpt: row.get(4)?,
                },
            );
        }
    }
    let mut changed = false;
    let mut delete = tx.prepare("DELETE FROM origins WHERE visit_id = ?1")?;
    for id in have.keys() {
        if !snap.origins.contains_key(id) || !st.materialized.contains(id) {
            delete.execute([id.to_string()])?;
            changed = true;
        }
    }
    let mut upsert = tx.prepare(
        "INSERT INTO origins(visit_id, source_page_url, source_citation_url, source_link_text,
                             source_excerpt)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(visit_id) DO UPDATE SET
           source_page_url = excluded.source_page_url,
           source_citation_url = excluded.source_citation_url,
           source_link_text = excluded.source_link_text,
           source_excerpt = excluded.source_excerpt",
    )?;
    for (id, origin) in &snap.origins {
        if st.materialized.contains(id) && have.get(id) != Some(origin) {
            upsert.execute(params![
                id.to_string(),
                origin.source_page_url,
                origin.source_citation_url,
                origin.source_link_text,
                origin.source_excerpt,
            ])?;
            changed = true;
        }
    }
    Ok(changed)
}

fn write_captures(tx: &Transaction<'_>, st: &Structure, snap: &LedgerSnapshot) -> Result<bool> {
    let have: HashSet<String> = {
        let mut stmt = tx.prepare("SELECT uid FROM captures")?;
        let out = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        out
    };
    let mut want: Vec<(&str, &SyncCapture)> = snap
        .captures
        .iter()
        .filter_map(|(uid, val)| match val {
            CaptureValue::Live(cap) if st.materialized.contains(&cap.visit) => {
                Some((uid.0.as_str(), cap.as_ref()))
            }
            _ => None,
        })
        .collect();
    want.sort_by(|(ua, a), (ub, b)| (a.captured_at, *ua).cmp(&(b.captured_at, *ub)));
    let mut insert = tx.prepare(
        "INSERT INTO captures(uid, visit_id, document_url, citation_url, title, body, captured_at,
                              kind, source_page_url, source_citation_url, source_link_text,
                              source_excerpt)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    let mut changed = false;
    for (uid, cap) in want {
        if have.contains(uid) {
            continue;
        }
        insert.execute(params![
            uid,
            cap.visit.to_string(),
            cap.document_url,
            cap.citation_url,
            cap.title,
            cap.body,
            cap.captured_at,
            cap.kind.as_str(),
            cap.source_page_url,
            cap.source_citation_url,
            cap.source_link_text,
            cap.source_excerpt,
        ])?;
        changed = true;
    }
    Ok(changed)
}

fn write_bookmarks(tx: &Transaction<'_>, snap: &LedgerSnapshot) -> Result<bool> {
    struct HaveBookmark {
        title: String,
        folder: Option<String>,
        order_key: String,
        added_at: i64,
        position: i64,
    }
    #[derive(Eq, Ord, PartialEq, PartialOrd)]
    enum BookmarkOrder<'a> {
        ExistingUnkeyed {
            position: i64,
            added_at: i64,
            url: &'a str,
        },
        NewUnkeyed {
            added_at: i64,
            url: &'a str,
        },
        Keyed {
            key: &'a str,
            added_at: i64,
            url: &'a str,
        },
    }
    let mut have: HashMap<String, HaveBookmark> = HashMap::new();
    let mut max_pos = 0i64;
    {
        let mut stmt =
            tx.prepare("SELECT url, title, folder, order_key, added_at, position FROM bookmarks")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let position: i64 = row.get(5)?;
            max_pos = max_pos.max(position);
            have.insert(
                row.get(0)?,
                HaveBookmark {
                    title: row.get(1)?,
                    folder: row.get(2)?,
                    order_key: row.get(3)?,
                    added_at: row.get(4)?,
                    position,
                },
            );
        }
    }
    let want: HashMap<&str, &BookmarkValue> = snap
        .bookmarks
        .iter()
        .map(|(u, b)| (u.as_str(), b))
        .collect();
    let mut changed = false;
    let mut delete = tx.prepare("DELETE FROM bookmarks WHERE url = ?1")?;
    for url in have.keys() {
        if !want.contains_key(url.as_str()) {
            delete.execute([url])?;
            changed = true;
        }
    }
    let mut ordered: Vec<(&str, &BookmarkValue)> = want.into_iter().collect();
    ordered.sort_by_cached_key(|&(url, bm)| {
        let rank = if !bm.key.is_empty() {
            BookmarkOrder::Keyed {
                key: bm.key.as_str(),
                added_at: bm.added_at,
                url,
            }
        } else if let Some(cur) = have.get(url).filter(|cur| cur.folder == bm.folder) {
            BookmarkOrder::ExistingUnkeyed {
                position: cur.position,
                added_at: bm.added_at,
                url,
            }
        } else {
            BookmarkOrder::NewUnkeyed {
                added_at: bm.added_at,
                url,
            }
        };
        (&bm.folder, rank)
    });

    let mut folder_pos: HashMap<Option<&str>, i64> = HashMap::new();
    let mut to_update: Vec<(&str, &BookmarkValue, i64, bool)> = Vec::new();
    let mut to_insert: Vec<(&str, &BookmarkValue, i64)> = Vec::new();
    for (url, bm) in ordered {
        let next_pos = folder_pos.entry(bm.folder.as_deref()).or_insert(0);
        let target_pos = *next_pos;
        *next_pos += 1;
        match have.get(url) {
            Some(cur)
                if cur.title == bm.title
                    && cur.folder == bm.folder
                    && cur.order_key == bm.key
                    && cur.added_at == bm.added_at
                    && cur.position == target_pos => {}
            Some(cur) => {
                let slot_changed = cur.folder != bm.folder || cur.position != target_pos;
                to_update.push((url, bm, target_pos, slot_changed));
            }
            None => {
                to_insert.push((url, bm, target_pos));
            }
        }
    }

    if !to_update.is_empty() || !to_insert.is_empty() {
        let base = max_pos
            .max(have.len() as i64)
            .max(snap.bookmarks.len() as i64)
            + 1;
        let mut shift = tx.prepare("UPDATE bookmarks SET position = ?2 WHERE url = ?1")?;
        let mut offset = 0i64;
        for &(url, _, _, slot_changed) in &to_update {
            if slot_changed {
                shift.execute(params![url, base + offset])?;
                offset += 1;
            }
        }
        let mut update = tx.prepare(
            "UPDATE bookmarks
             SET title = ?2, folder = ?3, order_key = ?4, added_at = ?5, position = ?6
             WHERE url = ?1",
        )?;
        for (url, bm, target_pos, _) in to_update {
            update.execute(params![
                url,
                bm.title,
                bm.folder,
                bm.key,
                bm.added_at,
                target_pos
            ])?;
            changed = true;
        }
        let mut insert = tx.prepare(
            "INSERT INTO bookmarks(url, title, folder, position, order_key, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (url, bm, target_pos) in to_insert {
            insert.execute(params![
                url,
                bm.title,
                bm.folder,
                target_pos,
                bm.key,
                bm.added_at
            ])?;
            changed = true;
        }
    }
    Ok(changed)
}

fn write_declined(tx: &Transaction<'_>, snap: &LedgerSnapshot) -> Result<bool> {
    let have: HashSet<String> = {
        let mut stmt = tx.prepare("SELECT key FROM declined_suggestions")?;
        let out = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        out
    };
    let mut changed = false;
    let mut delete = tx.prepare("DELETE FROM declined_suggestions WHERE key = ?1")?;
    for key in have.difference(&snap.declined) {
        delete.execute([key])?;
        changed = true;
    }
    let mut insert = tx.prepare("INSERT INTO declined_suggestions(key) VALUES (?1)")?;
    for key in snap.declined.difference(&have) {
        insert.execute([key])?;
        changed = true;
    }
    Ok(changed)
}

fn write_devices(tx: &Transaction<'_>, snap: &LedgerSnapshot) -> Result<()> {
    let mut upsert = tx.prepare(
        "INSERT INTO sync_devices(device_id, name, kind, retired) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(device_id) DO UPDATE SET
           name = excluded.name, kind = excluded.kind, retired = MAX(retired, excluded.retired)",
    )?;
    for (dev, meta) in &snap.devices {
        upsert.execute(params![
            dev.to_string(),
            meta.name,
            meta.kind.as_str(),
            snap.graph.retired.contains(dev),
        ])?;
    }
    let mut retire =
        tx.prepare("UPDATE sync_devices SET retired = 1 WHERE device_id = ?1 AND retired = 0")?;
    for dev in &snap.graph.retired {
        retire.execute([dev.to_string()])?;
    }
    Ok(())
}
