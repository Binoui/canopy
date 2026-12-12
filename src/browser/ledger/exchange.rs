//! In-process devices for sync tests, ported from `design/model/sync_model.py` (`Sim`,
//! `Server`, `Device`, `full_exchange`, `assert_converged`). Each device is the real store, a
//! `Browser` on its own file with its own wall clock. The server keeps one stream per device.
//! Nothing touches a network.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::{PoisonError, RwLock, RwLockReadGuard};

use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OptionalExtension};
use url::Url;

use super::{Applied, Assertion, Incoming, OutKind, Outgoing, Pass, Stamp, StreamHold, Value};
use crate::browser::settle::BranchBatch;
use crate::browser::{
    Browser, DeleteId, Deleted, DeviceId, Move, MoveOutcome, MoveSet, MoveTo, Navigation,
    NavigationTarget, SeatMark, Slot, SourceContext, TabPlacement, TreeId, Visibility, VisitId,
    TEST_WALL_MS,
};

pub(crate) const HOUR: i64 = 3_600_000;
pub(crate) const DAY: i64 = 24 * HOUR;
const START_MS: i64 = 1_700_000_000_000;

/// splitmix64: small, seeded, and the same on every platform.
#[derive(Clone)]
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed ^ 0x5DEE_CE66_D1CE_4E5B)
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    /// Inclusive on both ends, like Python's `randint`.
    pub(crate) fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi - lo + 1)
    }

    pub(crate) fn chance(&mut self, p: f64) -> bool {
        ((self.next_u64() >> 11) as f64 / (1u64 << 53) as f64) < p
    }

    pub(crate) fn pick<T: Clone>(&mut self, items: &[T]) -> Option<T> {
        (!items.is_empty()).then(|| items[self.below(items.len())].clone())
    }

    pub(crate) fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

/// One stream per device. A device appends only to its own, and retired streams are kept.
#[derive(Default)]
pub(crate) struct Server {
    pub(crate) streams: BTreeMap<DeviceId, Vec<Outgoing>>,
    pub(crate) retired: BTreeSet<DeviceId>,
    /// Every item the server ever accepted, for the replay check.
    pub(crate) archive: Vec<Outgoing>,
}

impl Server {
    fn register(&mut self, device: DeviceId) {
        assert!(
            self.streams.insert(device, Vec::new()).is_none(),
            "device ids are never reused"
        );
    }

    pub(crate) fn head(&self, device: DeviceId) -> u64 {
        self.streams
            .get(&device)
            .and_then(|s| s.last())
            .map_or(0, |i| i.seq)
    }

    fn upload(&mut self, device: DeviceId, item: &Outgoing) -> u16 {
        if self.retired.contains(&device) {
            return 401;
        }
        let head = self.head(device);
        let stream = self.streams.get_mut(&device).expect("registered device");
        if let Some(old) = stream.iter().find(|o| o.seq == item.seq) {
            return if old == item { 200 } else { 409 };
        }
        if item.seq != head + 1 {
            return 412;
        }
        if item.kind == OutKind::Snapshot {
            stream.clear();
        }
        stream.push(item.clone());
        self.archive.push(item.clone());
        201
    }

    pub(crate) fn fetch(&self, device: DeviceId, cursor: u64) -> Vec<Outgoing> {
        self.streams
            .get(&device)
            .map(|s| s.iter().filter(|i| i.seq > cursor).cloned().collect())
            .unwrap_or_default()
    }
}

/// Held shared by every simulated exchange and alone by timing tests. SQLite-heavy threads in
/// one process slow each other through SQLite's allocation-statistics lock, enough to fail
/// `commit_load_trigger_overhead`.
pub(crate) static HEAVY: RwLock<()> = RwLock::new(());

type Shared = RwLockReadGuard<'static, ()>;

thread_local! {
    static SHARED: RefCell<Weak<Shared>> = const { RefCell::new(Weak::new()) };
}

/// One shared hold per thread. A second `read` on a thread that already holds one would wait
/// behind a queued writer forever, and a test that shadows its world holds two.
fn hold_shared() -> Rc<Shared> {
    SHARED.with(|held| {
        let alive = held.borrow().upgrade();
        alive.unwrap_or_else(|| {
            let guard = Rc::new(HEAVY.read().unwrap_or_else(PoisonError::into_inner));
            *held.borrow_mut() = Rc::downgrade(&guard);
            guard
        })
    })
}

struct World {
    now: i64,
    server: Server,
    dir: tempfile::TempDir,
    files: u64,
    _heavy: Rc<Shared>,
}

/// A clock and a server shared by every device of one test.
#[derive(Clone)]
pub(crate) struct Sim(Rc<RefCell<World>>);

impl Sim {
    pub(crate) fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("canopy-sync-")
            .tempdir()
            .expect("temp dir");
        Self(Rc::new(RefCell::new(World {
            now: START_MS,
            server: Server::default(),
            dir,
            files: 0,
            _heavy: hold_shared(),
        })))
    }

    pub(crate) fn now(&self) -> i64 {
        self.0.borrow().now
    }

    pub(crate) fn advance(&self, ms: i64) {
        self.0.borrow_mut().now += ms;
    }

    pub(crate) fn server<R>(&self, f: impl FnOnce(&Server) -> R) -> R {
        f(&self.0.borrow().server)
    }

    pub(crate) fn server_mut<R>(&self, f: impl FnOnce(&mut Server) -> R) -> R {
        f(&mut self.0.borrow_mut().server)
    }

    pub(crate) fn retire(&self, device: DeviceId) {
        self.server_mut(|s| s.retired.insert(device));
    }

    fn file(&self, name: &str) -> PathBuf {
        let mut w = self.0.borrow_mut();
        w.files += 1;
        w.dir.path().join(format!("{name}-{}.sqlite3", w.files))
    }

    pub(crate) fn device(&self, name: &str, offset: i64) -> Device {
        let path = self.file(name);
        self.device_from(name, offset, path)
    }

    fn device_from(&self, name: &str, offset: i64, path: PathBuf) -> Device {
        TEST_WALL_MS.with(|c| c.set(Some(self.now() + offset)));
        Device {
            name: name.to_owned(),
            offset,
            sim: self.clone(),
            b: open_store(&path),
            path,
            nav: Navigation::default(),
            undo_record: None,
            put_away: None,
            status: HashMap::new(),
        }
    }

    /// A device on an existing database file, migrated on open. The caller owns the file.
    pub(crate) fn open_file(&self, name: &str, path: PathBuf) -> Device {
        self.device_from(name, 0, path)
    }

    /// Two copies of one schema-18 profile, or of variants of it, each migrated on open.
    pub(crate) fn migrate(&self, name: &str, legacy: &Legacy) -> Device {
        let path = self.file(name);
        std::fs::copy(&legacy.path, &path).expect("copy legacy profile");
        self.device_from(name, 0, path)
    }
}

/// A store whose `julianday('now')` reads the simulated device's clock, so capture triggers
/// stamp from the same clock as the Rust side.
fn open_store(path: &std::path::Path) -> Browser {
    let conn = Connection::open(path).expect("open store");
    conn.create_scalar_function("julianday", 1, FunctionFlags::SQLITE_UTF8, |ctx| {
        let arg: String = ctx.get(0)?;
        if arg != "now" {
            return Err(rusqlite::Error::UserFunctionError(
                format!("the test clock answers julianday('now') only, not {arg:?}").into(),
            ));
        }
        let ms = TEST_WALL_MS.with(Cell::get).ok_or_else(|| {
            rusqlite::Error::UserFunctionError("no simulated wall clock set".into())
        })?;
        Ok(2_440_587.5 + (ms as f64 + 0.5) / 86_400_000.0)
    })
    .expect("register test clock");
    conn.execute_batch("PRAGMA synchronous = OFF")
        .expect("pragma");
    Browser::with_connection(conn).expect("browser")
}

/// A schema-18 profile on disk, built once and copied per device.
pub(crate) struct Legacy {
    path: PathBuf,
    pub(crate) ids: BTreeMap<String, VisitId>,
}

pub(crate) struct LegacyPage {
    pub key: String,
    pub parent: Option<String>,
    pub url: String,
    pub title: String,
    pub created: i64,
    pub opened: Option<i64>,
}

pub(crate) struct LegacyTree {
    pub root: String,
    pub place: &'static str,
    pub at: i64,
    pub name: Option<&'static str>,
}

impl Legacy {
    /// Builds the profile through schema 19's tables, then turns it back into schema 18,
    /// the way `ledger_check_passes_after_schema_18_migration_and_catches_drift` does.
    pub(crate) fn build(
        sim: &Sim,
        pages: &[LegacyPage],
        trees: &[LegacyTree],
        events: &[(String, i64)],
    ) -> Self {
        let path = sim.file("legacy");
        TEST_WALL_MS.with(|c| c.set(Some(sim.now())));
        let mut b = open_store(&path);
        let ids: BTreeMap<String, VisitId> = pages
            .iter()
            .map(|p| (p.key.clone(), VisitId(ulid::Ulid::new())))
            .collect();
        for p in pages {
            b.connection
                .execute(
                    "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        ids[&*p.key].to_string(),
                        p.parent.as_deref().map(|q| ids[q].to_string()),
                        p.url,
                        p.title,
                        p.created,
                        p.opened
                    ],
                )
                .unwrap();
        }
        let mut shelf = Vec::new();
        for t in trees {
            let root = ids[&*t.root];
            let tx = b.connection.transaction().unwrap();
            crate::browser::places::append_tab(&tx, root, root, t.at).unwrap();
            tx.commit().unwrap();
            b.rename_tree(TreeId(root), t.name.unwrap_or("")).unwrap();
            match t.place {
                "tab" => {}
                "shelf" => shelf.push(root),
                "history" => {
                    b.place_tree(TreeId(root), Move::History).unwrap();
                }
                other => panic!("no legacy place {other}"),
            }
        }
        for root in shelf {
            b.place_tree(TreeId(root), Move::Shelf(Slot::End)).unwrap();
        }
        for (page, at) in events {
            b.connection
                .execute(
                    "INSERT INTO visit_events(visit_id, kind, at) VALUES (?1, 'new', ?2)",
                    params![ids[page].to_string(), at],
                )
                .unwrap();
        }
        for t in trees {
            b.connection
                .execute(
                    "UPDATE tree_state SET library_at = ?2 WHERE root_id = ?1",
                    params![ids[&*t.root].to_string(), t.at],
                )
                .unwrap();
        }
        crate::browser::places::legacy_18(&b.connection);
        b.connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        drop(b);
        Self { path, ids }
    }

    /// A copy of this profile with one page moved under another, before any migration.
    pub(crate) fn with_parent(&self, sim: &Sim, page: &str, parent: &str) -> Self {
        let path = sim.file("legacy");
        std::fs::copy(&self.path, &path).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE visits SET parent_id = ?2 WHERE id = ?1",
            params![self.ids[page].to_string(), self.ids[parent].to_string()],
        )
        .unwrap();
        drop(conn);
        Self {
            path,
            ids: self.ids.clone(),
        }
    }
}

/// A copy of a device's database at one moment.
pub(crate) struct Backup {
    pub(crate) path: PathBuf,
    pub(crate) id: DeviceId,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Page {
    pub parent: Option<VisitId>,
    pub url: String,
    pub title: String,
    pub created_at: i64,
    pub opened_at: Option<i64>,
    pub later_at: Option<i64>,
    pub seat: Option<SeatMark>,
    pub dismissed_at: Option<i64>,
    pub settled_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TreeRow {
    pub life: String,
    pub name: Option<String>,
    pub holder: Option<DeviceId>,
    pub library: String,
    pub library_at: i64,
    pub shelf_key: Option<String>,
    pub place: String,
}

pub(crate) struct Device {
    pub(crate) name: String,
    pub(crate) offset: i64,
    sim: Sim,
    pub(crate) b: Browser,
    path: PathBuf,
    nav: Navigation,
    undo_record: Option<(DeleteId, Deleted)>,
    put_away: Option<BranchBatch>,
    /// "Clock ahead" per stream, from the last apply that saw it.
    pub(crate) status: HashMap<DeviceId, StreamHold>,
}

fn url(s: &str) -> Url {
    Url::parse(s).expect("test url")
}

impl Device {
    // ---- clock --------------------------------------------------------------------------

    pub(crate) fn wall(&self) -> i64 {
        self.sim.now() + self.offset
    }

    /// Sets the thread's wall clock to this device's, for the Rust side and the triggers.
    fn tick(&self) -> i64 {
        let ms = self.wall();
        TEST_WALL_MS.with(|c| c.set(Some(ms)));
        ms
    }

    // ---- local operations (Browser methods) ---------------------------------------------

    fn finish_load(&mut self, u: Url) -> VisitId {
        let ticket = self.nav.pending_ticket().expect("requested load");
        self.nav.started(ticket);
        assert!(self
            .b
            .commit_load(&mut self.nav, ticket, u, Visibility::Selected)
            .unwrap());
        self.nav.current.as_ref().expect("committed").visit
    }

    /// A committed root page: a tree and an arrival.
    pub(crate) fn commit_root(&mut self, address: &str, title: &str) -> VisitId {
        self.tick();
        let u = url(address);
        self.b
            .navigate(&mut self.nav, u.clone(), NavigationTarget::Root)
            .unwrap();
        let id = self.finish_load(u);
        self.set_title(id, title);
        id
    }

    /// `add_roots`: an opened root and a tree, with no arrival.
    pub(crate) fn add_root(&mut self, address: &str) -> VisitId {
        self.tick();
        self.b.add_roots(&[url(address)]).unwrap()[0]
    }

    /// A link followed from `q`. Only an opened page has links to follow.
    pub(crate) fn commit_child(
        &mut self,
        q: VisitId,
        address: &str,
        title: &str,
    ) -> Option<VisitId> {
        self.page(q)?.opened_at?;
        self.tick();
        let u = url(address);
        self.b
            .navigate(&mut self.nav, u.clone(), NavigationTarget::ChildOf(q))
            .unwrap();
        let id = self.finish_load(u);
        self.set_title(id, title);
        Some(id)
    }

    /// A link queued from `q`. Only an opened page offers links.
    pub(crate) fn queue(&mut self, q: VisitId, address: &str, title: &str) -> Option<VisitId> {
        let parent = self.page(q).filter(|v| v.opened_at.is_some())?;
        self.tick();
        let source = SourceContext {
            page_url: url(&parent.url),
            citation_url: None,
            link_text: title.to_owned(),
            excerpt: String::new(),
        };
        Some(self.b.queue_link(q, url(address), source).unwrap())
    }

    /// Selects `p`, opening it if it waited: an arrival.
    pub(crate) fn read(&mut self, p: VisitId) -> bool {
        if !self.has(p) {
            return false;
        }
        self.tick();
        let u = self.b.restore(&mut self.nav, p).unwrap();
        self.finish_load(u);
        true
    }

    /// The statement `title_for_document` runs. An empty title is never stored.
    pub(crate) fn set_title(&mut self, p: VisitId, title: &str) -> bool {
        if title.trim().is_empty() || self.page(p).is_none_or(|v| v.title == title) {
            return false;
        }
        self.tick();
        self.b
            .connection
            .execute(
                "UPDATE visits SET title = ?1 WHERE id = ?2",
                params![title, p.to_string()],
            )
            .unwrap();
        true
    }

    pub(crate) fn set_later(&mut self, p: VisitId, on: bool) -> bool {
        let Some(before) = self.page(p) else {
            return false;
        };
        self.tick();
        self.b.set_later(p, on).unwrap();
        self.page(p).unwrap().seat != before.seat
    }

    pub(crate) fn dismiss(&mut self, p: VisitId) -> bool {
        if !self.has(p) {
            return false;
        }
        self.tick();
        self.b.dismiss(p).unwrap();
        true
    }

    pub(crate) fn rename(&mut self, r: VisitId, name: Option<&str>) -> bool {
        if self.tree(r).is_none() {
            return false;
        }
        self.tick();
        self.b.rename_tree(TreeId(r), name.unwrap_or("")).unwrap();
        true
    }

    /// Drags tree `r` under page `x`.
    pub(crate) fn attach(&mut self, r: VisitId, x: VisitId) -> bool {
        if self.tree(r).is_none() || !self.has(x) {
            return false;
        }
        self.tick();
        matches!(
            self.b.move_pages(MoveSet::Branch(r), MoveTo::Page(x)),
            Ok(MoveOutcome::BranchMoved { .. })
        )
    }

    /// Moves one page only, lifting its direct children to its old parent.
    pub(crate) fn move_page(&mut self, p: VisitId, to: MoveTo) -> bool {
        self.tick();
        matches!(
            self.b.move_pages(MoveSet::Page(p), to),
            Ok(MoveOutcome::BranchMoved { .. })
        )
    }

    /// Makes `x` and what hangs under it a tree of its own.
    pub(crate) fn detach(&mut self, x: VisitId) -> bool {
        if self.page(x).is_none_or(|v| v.parent.is_none()) {
            return false;
        }
        self.tick();
        matches!(
            self.b
                .move_pages(MoveSet::Branch(x), MoveTo::OwnTree(TabPlacement::End)),
            Ok(MoveOutcome::BranchMoved { .. })
        )
    }

    pub(crate) fn delete(&mut self, head: VisitId) -> bool {
        if !self.has(head) {
            return false;
        }
        self.tick();
        match self.b.delete_branch(head) {
            Ok(Some((id, deleted, _))) => {
                self.undo_record = Some((id, deleted));
                true
            }
            _ => false,
        }
    }

    pub(crate) fn undo(&mut self) -> bool {
        let Some((id, deleted)) = self.undo_record.take() else {
            return false;
        };
        self.tick();
        match self.b.undo_delete(id, &deleted) {
            Ok(copies) if !copies.is_empty() => {
                if let Some(batch) = self.put_away.as_mut() {
                    batch.remap(&copies);
                }
                true
            }
            _ => false,
        }
    }

    pub(crate) fn put_away(&mut self, head: VisitId) -> bool {
        if !self.has(head) {
            return false;
        }
        self.tick();
        match self.b.put_away_branches(&[head]) {
            Ok(Some(put)) => {
                self.put_away = Some(put.batch);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn undo_put_away(&mut self) -> bool {
        let Some(batch) = self.put_away.take() else {
            return false;
        };
        self.tick();
        self.b.undo_put_away(&batch).is_ok()
    }

    /// Saves `r` at `slot` among the other saved trees, or at the end.
    pub(crate) fn save(&mut self, r: VisitId, slot: Option<usize>) -> bool {
        if self.tree(r).is_none() {
            return false;
        }
        let others: Vec<VisitId> = self.shelf().into_iter().filter(|&t| t != r).collect();
        let slot = match slot {
            Some(i) if i < others.len() => Slot::Before(TreeId(others[i])),
            _ => Slot::End,
        };
        self.place(r, Move::Shelf(slot))
    }

    /// Putting away a whole tree releases it if held here and marks it Settled in the library.
    pub(crate) fn settle(&mut self, r: VisitId) -> bool {
        self.place(r, Move::History)
    }

    pub(crate) fn open_tree(&mut self, r: VisitId) -> bool {
        self.place(r, Move::Open)
    }

    pub(crate) fn continue_here(&mut self, r: VisitId) -> bool {
        self.place(r, Move::Continue)
    }

    fn place(&mut self, r: VisitId, to: Move) -> bool {
        if self.tree(r).is_none() {
            return false;
        }
        self.tick();
        self.b.place_tree(TreeId(r), to).is_ok()
    }

    pub(crate) fn bookmark(&mut self, address: &str, title: &str) {
        self.tick();
        let draft = crate::browser::BookmarkDraft::new(
            crate::browser::BookmarkUrl::try_from_url(url(address)).unwrap(),
            title,
            None,
        );
        self.b.add_bookmark(draft).unwrap();
    }

    pub(crate) fn unbookmark_any(&mut self, rng: &mut Rng) {
        self.tick();
        let marks = self.b.bookmarks().unwrap();
        if let Some(mark) = rng.pick(&marks) {
            self.b
                .remove_bookmarks(&crate::browser::BookmarkSelection::One(mark.id))
                .unwrap();
        }
    }

    pub(crate) fn reorder_bookmark_any(&mut self, rng: &mut Rng) {
        self.tick();
        let marks = self.b.bookmarks().unwrap();
        let Some(what) = rng.pick(&marks) else {
            return;
        };
        let slot = if marks.len() >= 2 && rng.chance(0.7) {
            let anchor = rng.pick(&marks).unwrap();
            if rng.chance(0.5) {
                crate::browser::BookmarkSlot::Before(anchor.id)
            } else {
                crate::browser::BookmarkSlot::After(anchor.id)
            }
        } else {
            let folder = rng
                .pick(&[None, Some("work"), Some("trip")])
                .flatten()
                .and_then(crate::browser::FolderName::parse);
            crate::browser::BookmarkSlot::End(folder)
        };
        let _ = self
            .b
            .place_bookmarks(&crate::browser::BookmarkSelection::One(what.id), &slot)
            .unwrap();
    }

    pub(crate) fn capture_page(&mut self, page: VisitId, text: &str) {
        let Some(visit) = self.page(page).filter(|v| v.opened_at.is_some()) else {
            return;
        };
        let Ok(page_url) = Url::parse(&visit.url) else {
            return;
        };
        self.tick();
        let payload = crate::browser::CapturePayload {
            document_url: page_url.clone(),
            citation_url: None,
            title: visit.title,
            text: text.to_owned(),
            kind: crate::browser::CaptureKind::Selection,
        };
        let _ = self.b.save_capture(page, &page_url, payload).unwrap();
    }

    pub(crate) fn decline_tree(&mut self, r: VisitId) {
        self.tick();
        self.b
            .decline(&format!("tree {r}").parse().unwrap())
            .unwrap();
    }

    // ---- enrollment ---------------------------------------------------------------------

    pub(crate) fn id(&self) -> DeviceId {
        self.b.ledger_device_id().unwrap()
    }

    pub(crate) fn enrolled(&self) -> bool {
        self.b
            .connection
            .query_row("SELECT enrolled FROM sync_state", [], |r| r.get(0))
            .unwrap()
    }

    pub(crate) fn enroll(&mut self) {
        if self.enrolled() {
            return;
        }
        self.tick();
        let id = DeviceId(ulid::Ulid::new());
        self.sim.server_mut(|s| s.register(id));
        self.b
            .ledger_bind(
                &Pass::for_test(),
                &format!("test#account#{}", self.name),
                id,
            )
            .unwrap();
    }

    fn checkpoint(&self) {
        self.b
            .connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
    }

    /// The database file's bytes after a full checkpoint.
    pub(crate) fn file_bytes(&self) -> Vec<u8> {
        self.checkpoint();
        std::fs::read(&self.path).unwrap()
    }

    pub(crate) fn backup(&self) -> Backup {
        self.checkpoint();
        let path = self.sim.file(&format!("{}-backup", self.name));
        std::fs::copy(&self.path, &path).unwrap();
        Backup {
            path,
            id: self.id(),
        }
    }

    /// Switches to a fresh id; the old one becomes a former id whose stream is read like
    /// anyone's. With `retire_old`, the server retires the old id.
    fn rebind(&mut self, retire_old: bool) {
        let old = self.id();
        let new = DeviceId(ulid::Ulid::new());
        self.sim.server_mut(|s| {
            s.register(new);
            if retire_old {
                s.retired.insert(old);
            }
        });
        let wall = self.tick();
        self.b
            .ledger_reenroll_at(&Pass::for_test(), new, retire_old, wall)
            .unwrap();
    }

    /// A backup restored in place: it learns its stream ran ahead and re-enrolls.
    pub(crate) fn restore(&mut self, backup: &Backup) {
        assert_eq!(backup.id, self.id(), "a backup of this device");
        let path = self.sim.file(&self.name);
        std::fs::copy(&backup.path, &path).unwrap();
        self.tick();
        self.b = open_store(&path);
        self.path = path;
        self.nav = Navigation::default();
        self.undo_record = None;
        self.put_away = None;
        self.rebind(true);
    }

    /// A copied data folder started elsewhere: it switches id before its first write.
    pub(crate) fn clone_as(&self, name: &str) -> Device {
        assert!(self.enrolled(), "copies of enrolled databases only");
        self.checkpoint();
        let path = self.sim.file(name);
        std::fs::copy(&self.path, &path).unwrap();
        let mut twin = self.sim.device_from(name, self.offset, path);
        twin.rebind(false);
        twin
    }

    /// Sign out, then sign in on the same database.
    pub(crate) fn reenroll(&mut self) {
        self.push();
        self.rebind(true);
    }

    // ---- exchange -----------------------------------------------------------------------

    fn upload(&mut self, item: &Outgoing, twice: bool) -> u16 {
        let me = self.id();
        let code = self.sim.server_mut(|s| s.upload(me, item));
        if twice {
            let again = self.sim.server_mut(|s| s.upload(me, item));
            assert_eq!(again, 200, "a resend is answered 200");
        }
        if code == 200 || code == 201 {
            self.b.ledger_acked(&Pass::for_test(), item.seq).unwrap();
        }
        code
    }

    pub(crate) fn take_batch(&mut self, cap: usize) -> Option<Outgoing> {
        self.tick();
        self.b
            .ledger_take_batch_capped(&Pass::for_test(), cap)
            .unwrap()
    }

    pub(crate) fn push(&mut self) -> usize {
        self.push_with(super::BATCH_CAP, None, false)
    }

    pub(crate) fn push_with(&mut self, cap: usize, limit: Option<usize>, twice: bool) -> usize {
        self.enroll();
        self.tick();
        let mut sent = 0;
        for item in self.b.ledger_unacked(&Pass::for_test()).unwrap() {
            let code = self.upload(&item, twice);
            assert!(
                code == 200 || code == 201,
                "{}: resend got {code}",
                self.name
            );
            sent += 1;
        }
        while limit.is_none_or(|l| sent < l) {
            let Some(item) = self.take_batch(cap) else {
                break;
            };
            let code = self.upload(&item, twice);
            assert!(
                code == 200 || code == 201,
                "{}: upload got {code}",
                self.name
            );
            sent += 1;
        }
        sent
    }

    /// Builds the next batch and uploads it, and the acknowledgement never arrives.
    pub(crate) fn lost_ack(&mut self, cap: usize) {
        self.take_batch(cap);
        let me = self.id();
        for item in self.b.ledger_unacked(&Pass::for_test()).unwrap() {
            self.sim.server_mut(|s| s.upload(me, &item));
        }
    }

    pub(crate) fn take_snapshot(&mut self) {
        self.push();
        self.tick();
        let item = self
            .b
            .ledger_take_snapshot(&Pass::for_test(), false)
            .unwrap();
        assert_eq!(
            self.upload(&item, false),
            201,
            "{}: snapshot upload",
            self.name
        );
    }

    pub(crate) fn pull(&mut self) -> Applied {
        self.pull_with(None, None, None)
    }

    pub(crate) fn pull_only(&mut self, only: &[DeviceId]) -> Applied {
        let only: BTreeSet<DeviceId> = only.iter().copied().collect();
        self.pull_with(Some(&only), None, None)
    }

    /// Fetches every stream from its cursor (at most `limit` items each) and applies them,
    /// streams interleaved at random when `rng` is given.
    pub(crate) fn pull_with(
        &mut self,
        only: Option<&BTreeSet<DeviceId>>,
        limit: Option<usize>,
        mut rng: Option<&mut Rng>,
    ) -> Applied {
        self.enroll();
        let wall = self.tick();
        let retired: Vec<DeviceId> = self.sim.server(|s| s.retired.iter().copied().collect());
        let retirement = self
            .b
            .ledger_retired_at(&Pass::for_test(), &retired, wall)
            .unwrap();
        let me = self.id();
        let cursors: HashMap<DeviceId, u64> = self
            .b
            .ledger_cursors(&Pass::for_test())
            .unwrap()
            .into_iter()
            .collect();
        let mut queues: BTreeMap<DeviceId, VecDeque<Outgoing>> = self.sim.server(|s| {
            s.streams
                .keys()
                .filter(|&&d| d != me && only.is_none_or(|o| o.contains(&d)))
                .filter_map(|&d| {
                    let mut items = s.fetch(d, cursors.get(&d).copied().unwrap_or(0));
                    if let Some(l) = limit {
                        items.truncate(l);
                    }
                    (!items.is_empty()).then(|| (d, items.into()))
                })
                .collect()
        });
        let mut delivery = Vec::new();
        while !queues.is_empty() {
            let keys: Vec<DeviceId> = queues.keys().copied().collect();
            let d = match rng.as_deref_mut() {
                Some(r) => keys[r.below(keys.len())],
                None => keys[0],
            };
            let q = queues.get_mut(&d).unwrap();
            delivery.push(q.pop_front().unwrap());
            if q.is_empty() {
                queues.remove(&d);
            }
        }
        let mut applied = self.apply(delivery);
        applied.removed.extend(retirement.removed);
        applied.left_here.extend(retirement.left_here);
        applied.cut.extend(retirement.cut);
        applied.forest_changed |= retirement.forest_changed;
        applied
    }

    pub(crate) fn apply(&mut self, items: Vec<Outgoing>) -> Applied {
        let wall = self.tick();
        let before: HashMap<DeviceId, u64> = self
            .b
            .ledger_cursors(&Pass::for_test())
            .unwrap()
            .into_iter()
            .collect();
        let incoming: Vec<Incoming> = items
            .iter()
            .map(|o| Incoming::from_outgoing(o).unwrap())
            .collect();
        let applied = self
            .b
            .ledger_apply_at(&Pass::for_test(), incoming, wall)
            .unwrap_or_else(|e| panic!("{}: apply failed: {e:#}", self.name));
        for (d, seq) in self.b.ledger_cursors(&Pass::for_test()).unwrap() {
            if before.get(&d).is_none_or(|&b| b < seq) {
                self.status.remove(&d);
            }
        }
        for (d, hold) in &applied.held {
            if matches!(hold, StreamHold::ClockAhead { .. }) {
                self.status.insert(*d, *hold);
            }
        }
        applied
    }

    /// Merges raw rows past every cursor, then projects: a replay of uploaded items.
    pub(crate) fn remerge(&mut self, rows: &[Assertion]) {
        self.tick();
        self.b
            .ledger_remerge(rows)
            .unwrap_or_else(|e| panic!("{}: remerge failed: {e:#}", self.name));
    }

    /// Nothing to send and every other stream read to its head.
    pub(crate) fn quiet(&self) -> bool {
        let pending: bool = self
            .b
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sync_ledger WHERE out_seq = 0)
                     OR EXISTS(SELECT 1 FROM sync_outbox)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        if pending {
            return false;
        }
        let me = self.id();
        let cursors: HashMap<DeviceId, u64> = self
            .b
            .ledger_cursors(&Pass::for_test())
            .unwrap()
            .into_iter()
            .collect();
        self.sim.server(|s| {
            s.streams
                .keys()
                .filter(|&&d| d != me)
                .all(|&d| cursors.get(&d).copied().unwrap_or(0) >= s.head(d))
        })
    }

    /// The tables equal the ledger's projection and pass the window's own load checks.
    pub(crate) fn check(&self) {
        self.b
            .ledger_check()
            .unwrap_or_else(|e| panic!("{}: {e:#}", self.name));
    }

    // ---- reading ------------------------------------------------------------------------

    pub(crate) fn page(&self, p: VisitId) -> Option<Page> {
        self.b
            .connection
            .query_row(
                "SELECT parent_id, url, title, created_at, opened_at, later_at, dismissed_at,
                        branch_settled_at, seat, seat_at
                 FROM visits WHERE id = ?1",
                [p.to_string()],
                |r| {
                    let seat_kind: Option<String> = r.get(8)?;
                    let seat_at: Option<i64> = r.get(9)?;
                    Ok(Page {
                        parent: r.get::<_, Option<String>>(0)?.map(|s| s.parse().unwrap()),
                        url: r.get(1)?,
                        title: r.get(2)?,
                        created_at: r.get(3)?,
                        opened_at: r.get(4)?,
                        later_at: r.get(5)?,
                        seat: SeatMark::from_columns(seat_kind, seat_at).unwrap(),
                        dismissed_at: r.get(6)?,
                        settled_at: r.get(7)?,
                    })
                },
            )
            .optional()
            .unwrap()
    }

    pub(crate) fn has(&self, p: VisitId) -> bool {
        self.page(p).is_some()
    }

    pub(crate) fn parent(&self, p: VisitId) -> Option<VisitId> {
        self.page(p)
            .unwrap_or_else(|| panic!("{}: page {p} is not in the forest", self.name))
            .parent
    }

    pub(crate) fn title(&self, p: VisitId) -> Option<String> {
        self.page(p).map(|v| v.title)
    }

    fn ids(&self, sql: &str, arg: &str) -> Vec<VisitId> {
        let mut stmt = self.b.connection.prepare(sql).unwrap();
        let out = stmt
            .query_map([arg], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|s| s.unwrap().parse().unwrap())
            .collect();
        out
    }

    /// Pages at this address, sorted by id.
    pub(crate) fn find(&self, address: &str) -> Vec<VisitId> {
        let mut out = self.ids(
            "SELECT id FROM visits WHERE url = ?1",
            url(address).as_str(),
        );
        out.sort_by_key(VisitId::to_string);
        out
    }

    /// Every page, in birth order (then address, then id).
    pub(crate) fn pages(&self) -> Vec<VisitId> {
        self.ids(
            "SELECT id FROM visits WHERE ?1 = ?1 ORDER BY created_at, url, id",
            "",
        )
    }

    pub(crate) fn opened_pages(&self) -> Vec<VisitId> {
        self.ids(
            "SELECT id FROM visits WHERE opened_at IS NOT NULL AND ?1 = ?1
             ORDER BY created_at, url, id",
            "",
        )
    }

    pub(crate) fn roots(&self) -> Vec<VisitId> {
        self.ids(
            "SELECT t.root_id FROM tree_state t JOIN visits v ON v.id = t.root_id
             WHERE ?1 = ?1 ORDER BY v.created_at, v.url, t.root_id",
            "",
        )
    }

    /// Saved trees in shelf order.
    pub(crate) fn shelf(&self) -> Vec<VisitId> {
        self.ids(
            "SELECT root_id FROM tree_state WHERE library = 'saved' AND ?1 = ?1
             ORDER BY shelf_key, root_id",
            "",
        )
    }

    pub(crate) fn subtree(&self, r: VisitId) -> Vec<VisitId> {
        self.ids(
            "WITH RECURSIVE t(id) AS (SELECT ?1 UNION ALL
                 SELECT v.id FROM visits v JOIN t ON v.parent_id = t.id)
             SELECT t.id FROM t JOIN visits v ON v.id = t.id ORDER BY v.created_at, v.url, t.id",
            &r.to_string(),
        )
    }

    pub(crate) fn tree(&self, r: VisitId) -> Option<TreeRow> {
        self.b
            .connection
            .query_row(
                "SELECT life, name, holder, library, library_at, shelf_key, place
                 FROM tree_state WHERE root_id = ?1",
                [r.to_string()],
                |row| {
                    Ok(TreeRow {
                        life: row.get(0)?,
                        name: row.get(1)?,
                        holder: row.get::<_, Option<String>>(2)?.map(|s| s.parse().unwrap()),
                        library: row.get(3)?,
                        library_at: row.get(4)?,
                        shelf_key: row.get(5)?,
                        place: row.get(6)?,
                    })
                },
            )
            .optional()
            .unwrap()
    }

    /// The tree's resting page.
    pub(crate) fn rest(&self, r: VisitId) -> VisitId {
        self.b.tree_target(TreeId(r)).unwrap()
    }

    /// One ledger register: the winning value's JSON and its stamp.
    pub(crate) fn row(&self, entity: &str, field: &str) -> Option<(String, Stamp)> {
        self.b
            .connection
            .query_row(
                "SELECT value, stamp_ms, stamp_n, stamp_dev, stamp_cut FROM sync_ledger
                 WHERE entity = ?1 AND field = ?2",
                [entity, field],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        Stamp {
                            ms: r.get(1)?,
                            n: r.get(2)?,
                            device: r.get::<_, String>(3)?.parse().unwrap(),
                            cut: r.get::<_, i64>(4)? != 0,
                        },
                    ))
                },
            )
            .optional()
            .unwrap()
    }

    /// The register `field` of the tree rooted at `r`, under its current life.
    pub(crate) fn tree_row(&self, r: VisitId, field: &str) -> Option<(String, Stamp)> {
        let life = self.tree(r)?.life;
        self.row(&format!("t:{life}"), field)
    }

    pub(crate) fn hlc(&self) -> (i64, u32) {
        self.b
            .connection
            .query_row("SELECT hlc_ms, hlc_n FROM sync_state", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap()
    }

    /// Every ledger row, decoded, as an assertion another device could merge.
    pub(crate) fn ledger_rows(&self) -> Vec<Assertion> {
        let mut stmt = self
            .b
            .connection
            .prepare(
                "SELECT entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut
                 FROM sync_ledger ORDER BY entity, field",
            )
            .unwrap();
        let out = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, u32>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            })
            .unwrap()
            .map(|row| {
                let (entity, field, value, ms, n, dev, cut) = row.unwrap();
                let (parsed_field, value) = Value::decode(&field, &value).unwrap();
                Assertion {
                    entity: super::Entity::decode(&entity).unwrap(),
                    field: parsed_field,
                    raw_field: field,
                    stamp: Stamp {
                        ms,
                        n,
                        device: dev.parse().unwrap(),
                        cut: cut != 0,
                    },
                    value,
                }
            })
            .collect();
        out
    }
}

/// Every assertion in an uploaded item.
pub(crate) fn rows_of(item: &Outgoing) -> Vec<Assertion> {
    super::decode_outgoing(item).unwrap().4
}

/// The ledger rows that can still change what anyone sees: all but the fields and arrivals
/// of gone pages (the model's `live_ledger`). Equal on every device after a full exchange.
pub(crate) fn live_ledger(d: &Device) -> Vec<String> {
    let rows = d.ledger_rows();
    let gone: std::collections::HashSet<VisitId> = rows
        .iter()
        .filter_map(|a| match (&a.entity, a.raw_field.as_str()) {
            (super::Entity::Page(p), "gone") => Some(*p),
            _ => None,
        })
        .collect();
    rows.into_iter()
        .filter(|a| match (&a.entity, &a.value) {
            (super::Entity::Page(p), _) => a.raw_field == "gone" || !gone.contains(p),
            (super::Entity::Event(_), Value::Arrival(arr)) => !gone.contains(&arr.page),
            (super::Entity::Capture(_), Value::Capture(cap)) => !gone.contains(&cap.visit()),
            _ => true,
        })
        .map(|a| {
            format!(
                "{} {} {} @{}.{}.{}{}",
                a.entity.encode(),
                a.raw_field,
                a.value.encode(),
                a.stamp.ms,
                a.stamp.n,
                a.stamp.device,
                if a.stamp.cut { " cut" } else { "" }
            )
        })
        .collect()
}

fn lines(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn.prepare(sql).unwrap();
    let n = stmt.column_count();
    let out = stmt
        .query_map([], |r| {
            let mut cells = Vec::with_capacity(n);
            for i in 0..n {
                cells.push(format!("{:?}", r.get::<_, rusqlite::types::Value>(i)?));
            }
            Ok(cells.join(" | "))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    out
}

/// The synced columns of the domain tables. Local columns (tab order, pins, resting page,
/// place, an ordinary tree's `library_at`, an arrival's device as seen from here) are left out.
pub(crate) fn synced_view(d: &Device) -> Vec<String> {
    let c = &d.b.connection;
    let mut out = Vec::new();
    for (table, sql) in [
        (
            "visit",
            "SELECT id, parent_id, url, title, created_at, opened_at, later_at, dismissed_at,
                    branch_settled_at, seat, seat_at FROM visits ORDER BY id",
        ),
        (
            "tree",
            "SELECT root_id, life, name, note, holder, library,
                    CASE WHEN library = 'ordinary' THEN NULL ELSE library_at END, shelf_key
             FROM tree_state ORDER BY root_id",
        ),
        (
            "arrival",
            "SELECT uid, visit_id, kind, at FROM visit_events ORDER BY uid",
        ),
        (
            "origin",
            "SELECT visit_id, source_page_url, source_citation_url, source_link_text,
                    source_excerpt FROM origins ORDER BY visit_id",
        ),
        (
            "capture",
            "SELECT c.uid, c.visit_id, c.document_url, c.citation_url, c.title, c.body,
                    c.captured_at, c.kind, c.source_page_url, c.source_citation_url,
                    c.source_link_text, c.source_excerpt
             FROM captures c
             JOIN sync_ledger l
               ON l.entity = 'c:' || c.uid
              AND l.field = 'capture'
              AND json_extract(l.value, '$.pruned') IS NULL
             ORDER BY c.uid",
        ),
        (
            "bookmark",
            "SELECT url, title, folder, order_key, added_at FROM bookmarks ORDER BY url",
        ),
        (
            "bookmark_order",
            "SELECT folder, url FROM bookmarks ORDER BY folder IS NOT NULL, folder, position, id",
        ),
        (
            "declined",
            "SELECT key FROM declined_suggestions ORDER BY key",
        ),
    ] {
        out.extend(lines(c, sql).into_iter().map(|l| format!("{table}: {l}")));
    }
    out
}

fn first_difference(a: &[String], b: &[String]) -> String {
    let left: BTreeSet<&String> = a.iter().collect();
    let right: BTreeSet<&String> = b.iter().collect();
    let only_a: Vec<_> = left.difference(&right).take(6).collect();
    let only_b: Vec<_> = right.difference(&left).take(6).collect();
    format!("only in the first: {only_a:#?}\nonly in the second: {only_b:#?}")
}

/// Every device uploads everything and applies everything, until nothing moves.
pub(crate) fn full_exchange(devices: &mut [&mut Device]) {
    for _ in 0..60 {
        for d in devices.iter_mut() {
            d.push();
            d.pull();
        }
        if devices.iter().all(|d| d.quiet()) {
            return;
        }
    }
    panic!("exchange did not settle");
}

/// Equal synced columns and equal live rows on every device, and every device passes its
/// checks.
pub(crate) fn assert_converged(devices: &[&Device]) {
    let first = devices[0];
    let (view, live) = (synced_view(first), live_ledger(first));
    for d in &devices[1..] {
        let other = synced_view(d);
        assert!(
            other == view,
            "{} shows a different forest than {}\n{}",
            d.name,
            first.name,
            first_difference(&view, &other)
        );
        let other = live_ledger(d);
        assert!(
            other == live,
            "{} holds different live rows than {}\n{}",
            d.name,
            first.name,
            first_difference(&live, &other)
        );
    }
    for d in devices {
        d.check();
    }
}

pub(crate) fn pair(offsets: (i64, i64)) -> (Sim, Device, Device) {
    let sim = Sim::new();
    let a = sim.device("A", offsets.0);
    let b = sim.device("B", offsets.1);
    (sim, a, b)
}
