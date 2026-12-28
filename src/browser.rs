mod content;
pub use content::{tab_kind, TabKind};
mod workspace;
pub use workspace::{NamedSession, NoteVersion, SessionId};
pub(crate) mod assets;
pub use assets::{ImageDownload, ImageImporter, ImageSettings, ImageTab, PreparedImage};
mod places;
use crate::forest::ForestProjection;
pub use ledger::{Applied, StreamHold};
#[cfg(test)]
pub(crate) use places::ShelfKey;
pub(crate) use places::Spot;
pub use places::{ClosedTab, DeleteId, Deleted, DeviceId, Held, Move, Place, Slot, Stow};
mod bookmarks;
mod history;
pub(crate) mod ledger;
mod moves;
mod mute;
pub use mute::MutePolicy;
mod page_scale;
pub mod policy;
mod settle;
pub mod standing;
pub use bookmarks::{
    match_bookmarks, AddBookmarkResult, Bookmark, BookmarkAction, BookmarkDraft, BookmarkError,
    BookmarkId, BookmarkMatch, BookmarkMatches, BookmarkOutcome, BookmarkSelection, BookmarkSlot,
    BookmarkToggle, BookmarkUndoId, BookmarkUrl, FolderName, ImportedBookmark, PlaceResult, Placed,
    Placement, RemovedBookmarks, Restored, UpdateBookmarkResult,
};
pub use history::{Arrival, ArrivalKind, LogOrder, Showings};
#[cfg(any(feature = "desktop", test))]
pub(crate) use moves::OwnTreeMove;
pub use moves::{BranchReceipt, MoveOutcome, MoveSet, MoveTo, TabPlacement};
pub use page_scale::PageScale;
pub use settle::{tidy_page_count, BranchBatch, DormantBatch, PutAway, TidyScope};
pub use standing::{
    ArchiveLanding, ArchiveReceipt, LeftFacts, LinkPlan, PageInTree, Relation, Seat, SeatMark,
    SeatWrite, SelectFacts, SessionOutcome, SessionVerb, Sound, Standing, Step,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};
use ulid::Ulid;
use url::Url;

use crate::address::{same_resource, web_url};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct VisitId(Ulid);

impl std::fmt::Display for VisitId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::str::FromStr for VisitId {
    type Err = ulid::DecodeError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}

impl serde::Serialize for VisitId {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for VisitId {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(|_| {
            serde::de::Error::invalid_value(serde::de::Unexpected::Str(&text), &"a page id")
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TreeId(pub(crate) VisitId);

impl TreeId {
    pub fn root(self) -> VisitId {
        self.0
    }
}

/// Parses the root's id. Whether that page is a root is checked where the tree is used.
impl std::str::FromStr for TreeId {
    type Err = ulid::DecodeError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}

impl serde::Serialize for TreeId {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for TreeId {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(|_| {
            serde::de::Error::invalid_value(serde::de::Unexpected::Str(&text), &"a tree id")
        })
    }
}

/// Which trees a forest projection includes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForestScope {
    All,
    Open,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationTarget {
    Root,
    ChildOf(VisitId),
    /// A separate starting page in an existing tree.
    Branch(TreeId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VisitPreview {
    pub title: String,
    pub snippet: String,
}

/// A page known from another browser's history.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportedPage {
    pub url: Url,
    pub title: String,
    pub visits: usize,
    pub typed: usize,
    /// Milliseconds since the Unix epoch.
    pub last_visit: Option<i64>,
    pub source: Option<String>,
}

/// Where the window goes after a tree is settled.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Landing {
    /// The current page is in an open tree, or there is none.
    Unchanged,
    /// Load this page of the open tree visited last. The current page stays in its settled
    /// tree until that load commits.
    Restore(VisitId),
    /// No open tree is left. The current page is already cleared, so the caller must stop
    /// showing it.
    Start,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeState {
    pub last_event_at: Option<i64>,
    pub note: Option<String>,
    pub root: TreeId,
    pub last_visit: VisitId,
    /// The name the user gave the tree. Without one, the tree is named after its pages.
    pub name: Option<String>,
    pub(crate) spot: Spot,
}

impl TreeState {
    pub fn place(&self) -> Place {
        self.spot.place()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VisitState {
    Queued,
    Opened,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceContext {
    pub page_url: Url,
    pub citation_url: Option<Url>,
    pub link_text: String,
    pub excerpt: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureKind {
    Page,
    Selection,
}

impl CaptureKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Selection => "selection",
        }
    }

    pub(crate) fn parse(raw: &str) -> Result<Self> {
        match raw {
            "page" => Ok(Self::Page),
            "selection" => Ok(Self::Selection),
            other => bail!("Unknown capture kind: {other}"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapturePayload {
    pub document_url: Url,
    pub citation_url: Option<Url>,
    pub title: String,
    pub text: String,
    pub kind: CaptureKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Capture {
    pub id: i64,
    pub visit: VisitId,
    pub document_url: Url,
    pub citation_url: Option<Url>,
    pub title: String,
    pub text: String,
    pub captured_at: i64,
    pub kind: CaptureKind,
    pub source: Option<SourceContext>,
}

/// A file saved from a page. The file stays where it was saved; Canopy only remembers
/// where that is, so it can be moved or deleted behind its back.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Download {
    pub id: i64,
    pub visit: VisitId,
    pub path: PathBuf,
    /// Bytes on disk when the file was saved.
    pub size: u64,
    /// Where the file came from, when that is a web address.
    pub source: Option<Url>,
    pub saved_at: i64,
}

impl Download {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchHit {
    pub visit: VisitId,
    pub capture_id: Option<i64>,
    pub title: String,
    pub excerpt: String,
    pub captured_at: Option<i64>,
    pub source: Option<SourceContext>,
    pub state: VisitState,
}

/// One page a command asked `Browser::plant` for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Planted {
    pub id: VisitId,
    /// False when the address was already under that page and was given back.
    pub new: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Visit {
    pub dismissed_at: Option<i64>,
    pub branch_settled_at: Option<i64>,
    /// The stored parent anchors tree membership only, not browsing history.
    pub branch_start: bool,
    pub id: VisitId,
    pub parent: Option<VisitId>,
    pub url: Url,
    pub title: String,
    pub created_at: i64,
    pub opened_at: Option<i64>,
    pub later_at: Option<i64>,
    pub seat: Option<SeatMark>,
    pub state: VisitState,
    pub source: Option<SourceContext>,
}

impl Visit {
    pub fn navigation_parent(&self) -> Option<VisitId> {
        self.parent.filter(|_| !self.branch_start)
    }

    pub fn label(&self) -> &str {
        if self.title.trim().is_empty() {
            self.url.host_str().unwrap_or(self.url.as_str())
        } else {
            &self.title
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub visits: Vec<Visit>,
    pub current: Option<VisitId>,
}

impl Snapshot {
    pub fn current_visit(&self) -> Option<&Visit> {
        self.current
            .and_then(|id| self.visits.iter().find(|visit| visit.id == id))
    }

    pub fn breadcrumb(&self) -> Vec<&Visit> {
        let mut result = Vec::new();
        let mut cursor = self.current;
        while let Some(id) = cursor {
            let Some(visit) = self.visits.iter().find(|visit| visit.id == id) else {
                break;
            };
            result.push(visit);
            cursor = visit.navigation_parent();
        }
        result.reverse();
        result
    }
}

mod navigation;
pub use navigation::{Document, LoadTicket, Navigation, PendingTarget, ViewId, Visibility};
use navigation::{Intent, NewVisitOrigin, Pending};

const MAX_TREE_NAME: usize = 80;

pub struct Browser {
    connection: Connection,
    last_branch_mark: i64,
    undone_deletes: HashSet<DeleteId>,
}

fn migrate_pins(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "ALTER TABLE tree_state ADD COLUMN pin_order INTEGER CHECK(pin_order > 0);
                 CREATE UNIQUE INDEX tree_state_pin_order ON tree_state(pin_order)
                    WHERE pin_order IS NOT NULL;
                 PRAGMA user_version = 9;",
    )?;
    Ok(())
}

impl Browser {
    pub fn in_memory() -> Result<Self> {
        let connection = Connection::open_in_memory()?;
        connection.pragma_update(None, "temp_store", "MEMORY")?;
        Self::with_connection(connection)
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        Self::with_connection(Connection::open(path)?)
    }

    fn with_connection(mut connection: Connection) -> Result<Self> {
        connection.busy_timeout(std::time::Duration::from_secs(2))?;
        // `downloads` is created here and not in a numbered step below: it changes no
        // existing table, and a Canopy from before it simply never reads it.
        connection.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS visits (
                 id TEXT PRIMARY KEY NOT NULL,
                 parent_id TEXT REFERENCES visits(id),
                 url TEXT NOT NULL,
                 title TEXT NOT NULL DEFAULT '',
                 created_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS visits_parent ON visits(parent_id);
             CREATE TABLE IF NOT EXISTS downloads (
                 id INTEGER PRIMARY KEY,
                 visit_id TEXT NOT NULL REFERENCES visits(id) ON DELETE CASCADE,
                 path TEXT NOT NULL,
                 size INTEGER NOT NULL,
                 source_url TEXT,
                 saved_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS downloads_visit ON downloads(visit_id, id);
             CREATE TABLE IF NOT EXISTS session (
                 singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
                 current_id TEXT REFERENCES visits(id)
             );
             INSERT OR IGNORE INTO session(singleton, current_id) VALUES(1, NULL);",
        )?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > 24 {
            bail!("This database comes from a newer version of Canopy.");
        }
        if version == 0 {
            let transaction = connection.transaction()?;
            transaction.execute_batch(
                "ALTER TABLE visits ADD COLUMN opened_at INTEGER;
                 UPDATE visits SET opened_at = created_at;
                 ALTER TABLE session ADD COLUMN capture_enabled INTEGER NOT NULL DEFAULT 1;
                 CREATE TABLE origins (
                     visit_id TEXT PRIMARY KEY REFERENCES visits(id) ON DELETE CASCADE,
                     source_page_url TEXT NOT NULL,
                     source_citation_url TEXT,
                     source_link_text TEXT NOT NULL,
                     source_excerpt TEXT NOT NULL
                 );
                 CREATE TABLE captures (
                     id INTEGER PRIMARY KEY,
                     visit_id TEXT NOT NULL REFERENCES visits(id) ON DELETE CASCADE,
                     document_url TEXT NOT NULL,
                     citation_url TEXT,
                     title TEXT NOT NULL,
                     body TEXT NOT NULL,
                     captured_at INTEGER NOT NULL,
                     kind TEXT NOT NULL CHECK(kind IN ('page', 'selection')),
                     source_page_url TEXT,
                     source_citation_url TEXT,
                     source_link_text TEXT,
                     source_excerpt TEXT
                 );
                 CREATE INDEX captures_visit ON captures(visit_id, id DESC);
                 CREATE VIRTUAL TABLE captures_fts USING fts5(
                     title, body, document_url, citation_url, source_page_url,
                     source_link_text, source_excerpt,
                     content='captures', content_rowid='id'
                 );
                 CREATE TRIGGER captures_insert AFTER INSERT ON captures BEGIN
                     INSERT INTO captures_fts(rowid, title, body, document_url, citation_url,
                         source_page_url, source_link_text, source_excerpt)
                     VALUES(new.id, new.title, new.body, new.document_url, new.citation_url,
                         new.source_page_url, new.source_link_text, new.source_excerpt);
                 END;
                 CREATE TRIGGER captures_delete AFTER DELETE ON captures BEGIN
                     INSERT INTO captures_fts(captures_fts, rowid, title, body, document_url,
                         citation_url, source_page_url, source_link_text, source_excerpt)
                     VALUES('delete', old.id, old.title, old.body, old.document_url,
                         old.citation_url, old.source_page_url, old.source_link_text, old.source_excerpt);
                 END;
                 PRAGMA user_version = 1;",
            )?;
            transaction.commit()?;
        }
        if version < 2 {
            let transaction = connection.transaction()?;
            transaction.execute_batch(
                "CREATE TABLE tree_state (
                    root_id TEXT PRIMARY KEY NOT NULL REFERENCES visits(id),
                    last_visit_id TEXT NOT NULL REFERENCES visits(id)
                 );
                 ALTER TABLE session ADD COLUMN theme_mode TEXT NOT NULL DEFAULT 'system'
                    CHECK(theme_mode IN ('system', 'light', 'dark'));
                 INSERT INTO tree_state(root_id, last_visit_id)
                    SELECT id, id FROM visits WHERE parent_id IS NULL;
                 WITH RECURSIVE ancestry(id, parent_id) AS (
                    SELECT id, parent_id FROM visits
                    WHERE id = (SELECT current_id FROM session WHERE singleton = 1)
                    UNION
                    SELECT v.id, v.parent_id FROM visits v JOIN ancestry a ON v.id=a.parent_id
                 )
                 UPDATE tree_state SET last_visit_id =
                    (SELECT current_id FROM session WHERE singleton = 1)
                    WHERE root_id IN (SELECT id FROM ancestry WHERE parent_id IS NULL);
                 PRAGMA user_version = 2;",
            )?;
            places::create_tree_state_triggers(&transaction)?;
            transaction.commit()?;
        }
        if version < 3 {
            // Dark became the default theme. A forest still on the old `system` default starts
            // dark too; System stays one click away in Settings.
            let transaction = connection.transaction()?;
            transaction.execute_batch(
                "UPDATE session SET theme_mode = 'dark' WHERE theme_mode = 'system';
                 PRAGMA user_version = 3;",
            )?;
            transaction.commit()?;
        }
        if version < 4 {
            // Pages and bookmarks imported from another browser. They stay out of the forest:
            // search and the new-tree page read them, and opening one starts a visit.
            let transaction = connection.transaction()?;
            transaction.execute_batch(
                "CREATE TABLE imported_pages (
                    source TEXT NOT NULL,
                    url TEXT NOT NULL,
                    title TEXT NOT NULL,
                    visits INTEGER NOT NULL,
                    typed INTEGER NOT NULL,
                    last_visit INTEGER,
                    folder TEXT,
                    PRIMARY KEY(source, url)
                 );
                 PRAGMA user_version = 4;",
            )?;
            transaction.commit()?;
        }
        if version < 5 {
            // A name the user chose for a tree. NULL keeps the automatic name.
            let transaction = connection.transaction()?;
            transaction.execute_batch(
                "ALTER TABLE tree_state ADD COLUMN name TEXT;
                 PRAGMA user_version = 5;",
            )?;
            transaction.commit()?;
        }
        if version < 6 {
            // One row each time a page becomes the current page: a new visit, a return to an
            // earlier one, or a reload. `from_visit_id` is the page that was current before, so
            // the log keeps revisits, tree switches and time between pages, which the forest
            // alone cannot. Opened visits from before the log count as one arrival each.
            let transaction = connection.transaction()?;
            transaction.execute_batch(
                "CREATE TABLE visit_events (
                    id INTEGER PRIMARY KEY,
                    visit_id TEXT NOT NULL REFERENCES visits(id) ON DELETE CASCADE,
                    from_visit_id TEXT REFERENCES visits(id) ON DELETE SET NULL,
                    kind TEXT NOT NULL CHECK(kind IN ('new', 'return', 'reload')),
                    at INTEGER NOT NULL
                 );
                 CREATE INDEX visit_events_visit ON visit_events(visit_id, at);
                 CREATE INDEX visit_events_at ON visit_events(at);
                 INSERT INTO visit_events(visit_id, from_visit_id, kind, at)
                    SELECT id, parent_id, 'new', opened_at FROM visits
                    WHERE opened_at IS NOT NULL ORDER BY opened_at, id;
                 PRAGMA user_version = 6;",
            )?;
            transaction.commit()?;
        }
        if version < 7 {
            // Where the user left each page, in CSS pixels from the top, so a page reloaded
            // from the tree opens where they stopped reading. NULL until the page is scrolled.
            let transaction = connection.transaction()?;
            transaction.execute_batch(
                "ALTER TABLE visits ADD COLUMN scroll_y INTEGER;
                 PRAGMA user_version = 7;",
            )?;
            transaction.commit()?;
        }
        if version < 8 {
            let transaction = connection.transaction()?;
            transaction.execute_batch(
                "ALTER TABLE tree_state ADD COLUMN settled_at INTEGER CHECK(settled_at > 0);
                 PRAGMA user_version = 8;",
            )?;
            transaction.commit()?;
        }
        if version < 9 {
            let transaction = connection.transaction()?;
            migrate_pins(&transaction)?;
            transaction.commit()?;
        }
        if version < 10 {
            let tx = connection.transaction()?;
            bookmarks::migrate(&tx)?;
            tx.commit()?;
        }
        if version < 11 {
            let tx = connection.transaction()?;
            tx.execute_batch("CREATE TABLE declined_suggestions(key TEXT PRIMARY KEY NOT NULL); PRAGMA user_version=11;")?;
            tx.commit()?;
        }
        if version < 12 {
            let tx = connection.transaction()?;
            tx.execute_batch(
                "ALTER TABLE visits ADD COLUMN dismissed_at INTEGER;
                ALTER TABLE visits ADD COLUMN branch_settled_at INTEGER;
                PRAGMA user_version=12;",
            )?;
            tx.commit()?;
        }
        if version < 13 {
            let tx = connection.transaction()?;
            page_scale::migrate(&tx)?;
            tx.commit()?;
        }
        if version < 14 {
            let tx = connection.transaction()?;
            tx.execute_batch("ALTER TABLE session ADD COLUMN trees_help INTEGER NOT NULL DEFAULT 1; PRAGMA user_version=14;")?;
            tx.commit()?;
        }
        if version < 15 {
            let tx = connection.transaction()?;
            tx.execute_batch(
                "ALTER TABLE tree_state ADD COLUMN tab_order INTEGER CHECK(tab_order >= 0);
                 WITH positions AS (
                     SELECT t.root_id, ROW_NUMBER() OVER (ORDER BY r.created_at, r.rowid) - 1 AS position
                     FROM tree_state t JOIN visits r ON r.id=t.root_id WHERE t.settled_at IS NULL
                 ) UPDATE tree_state SET tab_order=(SELECT position FROM positions WHERE positions.root_id=tree_state.root_id);
                 PRAGMA user_version=15;",
            )?;
            tx.commit()?;
        }
        if version < 16 {
            let tx = connection.transaction()?;
            places::migrate_16(&tx)?;
            tx.commit()?;
        }
        if version < 17 {
            let tx = connection.transaction()?;
            tx.execute_batch(
                "DELETE FROM captures
                 WHERE kind='page' AND EXISTS (
                     SELECT 1 FROM visits AS visit
                     JOIN visits AS parent ON parent.id=visit.parent_id
                     WHERE visit.id=captures.visit_id
                       AND captures.title=parent.title
                       AND captures.title<>visit.title
                       AND visit.url<>parent.url
                 );
                 PRAGMA user_version=17;",
            )?;
            tx.commit()?;
        }
        if version < 18 {
            let tx = connection.transaction()?;
            tx.execute_batch(
                "ALTER TABLE visits ADD COLUMN later_at INTEGER; PRAGMA user_version=18;",
            )?;
            tx.commit()?;
        }
        if version < 19 {
            let tx = connection.transaction()?;
            places::migrate_19(&tx)?;
            tx.commit()?;
        }
        if version < 20 {
            let tx = connection.transaction()?;
            places::migrate_20(&tx)?;
            tx.commit()?;
        }
        if version < 21 {
            let tx = connection.transaction()?;
            places::migrate_21(&tx)?;
            tx.commit()?;
        }
        if version < 22 {
            let tx = connection.transaction()?;
            tx.execute_batch(
                "ALTER TABLE visits ADD COLUMN branch_start INTEGER NOT NULL DEFAULT 0
                     CHECK(branch_start IN (0,1));
                 CREATE TRIGGER clear_branch_start AFTER UPDATE OF parent_id ON visits
                 WHEN OLD.parent_id IS NOT NEW.parent_id AND NEW.branch_start=1
                 BEGIN
                     UPDATE visits SET branch_start=0 WHERE id=NEW.id;
                 END;
                 PRAGMA user_version=22;",
            )?;
            tx.commit()?;
        }
        if version < 23 {
            let tx = connection.transaction()?;
            // Older clients retain unknown registers. Restore notes received before upgrade.
            tx.execute_batch(
                "ALTER TABLE tree_state ADD COLUMN note TEXT;
                 UPDATE tree_state SET note=(
                     SELECT json_extract(value, '$') FROM sync_ledger
                     WHERE entity='t:' || tree_state.life AND field='note' AND json_type(value)='text'
                 );
                 PRAGMA user_version=23;",
            )?;
            ledger::reinstall_triggers(&tx)?;
            tx.commit()?;
        }
        if version < 24 {
            let tx = connection.transaction()?;
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS workspace_local (
                   singleton INTEGER PRIMARY KEY CHECK(singleton=1)
               );
               CREATE TABLE IF NOT EXISTS note_history (
                   id INTEGER PRIMARY KEY,
                   note TEXT NOT NULL,
                   text TEXT NOT NULL
               );
               CREATE INDEX IF NOT EXISTS note_history_by_note ON note_history(note,id);
               CREATE TRIGGER IF NOT EXISTS clear_note_history AFTER DELETE ON visits
               WHEN OLD.url LIKE 'canopy:note/%' BEGIN
                   DELETE FROM note_history WHERE note=substr(OLD.url,13);
               END;
               PRAGMA user_version=24;",
            )?;
            tx.commit()?;
        }
        assets::initialize(&connection)?;
        Ok(Self {
            connection,
            last_branch_mark: 0,
            undone_deletes: HashSet::new(),
        })
    }

    #[cfg(test)]
    pub(crate) fn device_id(&self) -> Result<DeviceId> {
        places::device_id_on(&self.connection)
    }

    pub fn replace_imported(&mut self, source: &str, pages: &[ImportedPage]) -> Result<usize> {
        self.import_pages(source, pages, &[])?;
        Ok(pages.len())
    }

    /// Imported pages whose title or URL contains `query`, typed and visited most first.
    pub fn search_imported(&self, query: &str, limit: usize) -> Result<Vec<ImportedPage>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let literal = query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let mut statement = self.connection.prepare(
            r"SELECT url, MAX(title), SUM(visits), SUM(typed), MAX(last_visit),
                     CASE
                         WHEN COUNT(DISTINCT CASE
                             WHEN instr(source, ':') > 0 THEN substr(source, 1, instr(source, ':') - 1)
                             ELSE source
                         END) = 1 THEN MAX(source)
                         ELSE NULL
                     END
              FROM imported_pages
              WHERE title LIKE ?1 ESCAPE '\' OR url LIKE ?1 ESCAPE '\'
              GROUP BY url
              ORDER BY SUM(typed) DESC, SUM(visits) DESC, MAX(last_visit) DESC
              LIMIT ?2",
        )?;
        let rows =
            statement.query_map(params![format!("%{literal}%"), limit as i64], imported_row)?;
        let mut pages = Vec::new();
        for row in rows {
            pages.extend(row?);
        }
        Ok(pages)
    }

    /// The most visited imported page of each of the busiest hosts.
    pub fn chrome_favorites(&self, limit: usize) -> Result<Vec<ImportedPage>> {
        let mut statement = self.connection.prepare(
            "SELECT url, MAX(title), SUM(visits), SUM(typed), MAX(last_visit),
                    CASE
                        WHEN COUNT(DISTINCT CASE
                            WHEN instr(source, ':') > 0 THEN substr(source, 1, instr(source, ':') - 1)
                            ELSE source
                        END) = 1 THEN MAX(source)
                        ELSE NULL
                    END
             FROM imported_pages WHERE visits > 0 GROUP BY url
             ORDER BY SUM(typed) DESC, SUM(visits) DESC, url",
        )?;
        let mut hosts = HashSet::new();
        let mut favorites = Vec::new();
        let rows = statement.query_map([], imported_row)?;
        for row in rows {
            let Some(page) = row? else { continue };
            if hosts.insert(crate::suggest::site(&page.url).to_owned()) {
                favorites.push(page);
                if favorites.len() == limit {
                    break;
                }
            }
        }
        Ok(favorites)
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        snapshot_on(&self.connection, ForestScope::All)
    }

    pub fn preview(&self, id: VisitId) -> Result<VisitPreview> {
        self.connection
            .query_row(
                &format!("SELECT CASE WHEN trim(v.title)='' THEN v.url ELSE v.title END,
                COALESCE(substr(({NOTE_TEXT}), 1, 320), NULLIF(substr(o.source_excerpt, 1, 320), ''),
                    (SELECT substr(c.body, 1, 320) FROM captures c
                     WHERE c.visit_id=v.id ORDER BY c.id DESC LIMIT 1), '')
             FROM visits v LEFT JOIN origins o ON o.visit_id=v.id WHERE v.id=?1"),
                [id.to_string()],
                |row| {
                    Ok(VisitPreview {
                        title: row.get(0)?,
                        snippet: row.get(1)?,
                    })
                },
            )
            .context("This visit no longer exists.")
            .map(|mut preview| {
                let snippet = preview.snippet.trim();
                preview.snippet = snippet
                    .strip_prefix(preview.title.trim())
                    .unwrap_or(snippet)
                    .trim_start_matches(|c: char| {
                        c.is_whitespace() || matches!(c, '|' | ':' | '–' | '-')
                    })
                    .to_owned();
                preview
            })
    }

    pub fn tree_states(&self) -> Result<Vec<TreeState>> {
        tree_states_on(&self.connection, ForestScope::All)
    }

    /// Read visits and tree state together. Open scope starts at tab roots.
    pub fn forest(&self, scope: ForestScope) -> Result<ForestProjection> {
        let tx = self.connection.unchecked_transaction()?;
        let forest = project_forest(&tx, scope)?;
        tx.commit()?;
        Ok(forest)
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn open_tab_rests(&self) -> Result<std::collections::HashMap<TreeId, VisitId>> {
        let mut query = self
            .connection
            .prepare_cached("SELECT root_id, last_visit_id FROM tree_state WHERE place = 'tab'")?;
        let mut rows = query.query([])?;
        let mut rests = std::collections::HashMap::new();
        while let Some(row) = rows.next()? {
            rests.insert(
                TreeId(row.get::<_, String>(0)?.parse()?),
                row.get::<_, String>(1)?.parse()?,
            );
        }
        Ok(rests)
    }

    pub fn show_start(&mut self) -> Result<()> {
        self.connection
            .execute("UPDATE session SET current_id=NULL WHERE singleton=1", [])?;
        Ok(())
    }

    pub fn set_later(&mut self, id: VisitId, keep: bool) -> Result<()> {
        let forest = forest_on(&self.connection)?;
        let Some(visit) = forest.visit(id) else {
            return Ok(());
        };
        if visit.state != VisitState::Opened {
            return Ok(());
        }
        let Some(tree) = forest.tree_of(id) else {
            return Ok(());
        };
        let target = PageInTree { tree, page: id };
        let verb = if keep {
            SessionVerb::Pin(target)
        } else {
            SessionVerb::Unpin(target)
        };
        self.session(verb)?;
        Ok(())
    }

    pub fn session(&mut self, verb: SessionVerb) -> Result<SessionOutcome> {
        self.session_with_landing(verb, None)
    }

    pub fn archive_page(&mut self, target: PageInTree, next: VisitId) -> Result<SessionOutcome> {
        self.session_with_landing(SessionVerb::Archive(target), Some(next))
    }

    fn session_with_landing(
        &mut self,
        verb: SessionVerb,
        next: Option<VisitId>,
    ) -> Result<SessionOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let forest = forest_on(&tx)?;
        let target = verb.target();
        let Some(visit) = forest.visit(target.page) else {
            return Ok(SessionOutcome {
                changed: false,
                landing: Landing::Unchanged,
                receipt: None,
            });
        };
        if forest.tree_of(target.page) != Some(target.tree)
            || !forest
                .tree(target.tree)
                .is_some_and(|tree| tree.place.is_tab())
        {
            return Ok(SessionOutcome {
                changed: false,
                landing: Landing::Unchanged,
                receipt: None,
            });
        }
        let now = now_ms()?;
        let outcome = match verb {
            SessionVerb::Pin(_) => {
                let already_pinned = matches!(
                    visit.seat,
                    Some(SeatMark {
                        seat: Seat::Pinned,
                        ..
                    })
                ) && !forest.is_settled(target.page)
                    && visit.dismissed_at.is_none();
                if already_pinned {
                    SessionOutcome {
                        changed: false,
                        landing: Landing::Unchanged,
                        receipt: None,
                    }
                } else {
                    let unsettled = tx.execute(
                        "WITH RECURSIVE ancestry(id,parent_id) AS (
                             SELECT id,parent_id FROM visits WHERE id=?1 UNION ALL
                             SELECT v.id,v.parent_id FROM visits v JOIN ancestry a ON v.id=a.parent_id
                         ) UPDATE visits SET branch_settled_at=NULL
                         WHERE id IN (SELECT id FROM ancestry) AND branch_settled_at IS NOT NULL",
                        [target.page.to_string()],
                    )?;
                    let undismissed = tx.execute(
                        "UPDATE visits SET dismissed_at=NULL WHERE id=?1 AND dismissed_at IS NOT NULL",
                        [target.page.to_string()],
                    )?;
                    let seated = tx.execute(
                        "UPDATE visits SET seat='pinned', seat_at=?2
                         WHERE id=?1 AND (seat IS NULL OR seat <> 'pinned')",
                        params![target.page.to_string(), now],
                    )?;
                    SessionOutcome {
                        changed: unsettled + undismissed + seated > 0,
                        landing: Landing::Unchanged,
                        receipt: None,
                    }
                }
            }
            SessionVerb::Unpin(_) => {
                let changed = tx.execute(
                    "UPDATE visits
                     SET seat = CASE WHEN opened_at IS NULL THEN NULL ELSE 'active' END,
                         seat_at = CASE WHEN opened_at IS NULL THEN NULL ELSE ?2 END
                     WHERE id = ?1 AND seat = 'pinned'",
                    params![target.page.to_string(), now],
                )?;
                SessionOutcome {
                    changed: changed > 0,
                    landing: Landing::Unchanged,
                    receipt: None,
                }
            }
            SessionVerb::Archive(_) => {
                let prior_seat = visit.seat;
                let prior_last_visit = forest.tree(target.tree).map(|tree| tree.last_visit);
                let cleared = tx.execute(
                    "UPDATE visits SET seat=NULL, seat_at=NULL
                     WHERE id=?1 AND seat IS NOT NULL",
                    [target.page.to_string()],
                )?;
                let dismissed = tx.execute(
                    "UPDATE visits SET dismissed_at=COALESCE(dismissed_at, ?2)
                     WHERE id=?1 AND opened_at IS NULL AND dismissed_at IS NULL",
                    params![target.page.to_string(), now],
                )?;
                let cleared_seat = (cleared > 0).then_some(prior_seat).flatten();
                let dismissed_at = (dismissed > 0).then_some(now);
                let is_current = forest.current() == Some(target.page);
                let is_last_visit = prior_last_visit == Some(target.page);
                let mut landing = Landing::Unchanged;
                let mut touched_tree = false;
                let mut last_visit = None;
                let mut tree_put_away = None;
                if is_current {
                    let destination = if let Some(next) = next {
                        if next == target.page
                            || forest.tree_of(next) != Some(target.tree)
                            || !forest.is_drawn(next)
                        {
                            bail!("The next page is no longer available.");
                        }
                        ArchiveLanding::Select(next)
                    } else {
                        let after = forest_on(&tx)?;
                        let showings = history::showings_on(&tx)?;
                        standing::landing_after_archive(&after, target.page, &showings)
                    };
                    match destination {
                        ArchiveLanding::Select(next) => {
                            if is_last_visit
                                && forest
                                    .visit(next)
                                    .is_some_and(|v| v.state == VisitState::Opened)
                            {
                                tx.execute(
                                    "UPDATE tree_state SET last_visit_id=?2 WHERE root_id=?1",
                                    params![target.tree.root().to_string(), next.to_string()],
                                )?;
                                if let Some(before) = prior_last_visit {
                                    last_visit = Some((before, next));
                                }
                            }
                            landing = Landing::Restore(next);
                            touched_tree = true;
                        }
                        ArchiveLanding::PutTreeAway(tree) => {
                            tree_put_away = places::capture_tab(&tx, tree)?;
                            places::place_in(&tx, tree, Move::History, now)?;
                            landing = places::land(&tx)?;
                            touched_tree = true;
                        }
                    }
                } else if is_last_visit {
                    let after = forest_on(&tx)?;
                    let showings = history::showings_on(&tx)?;
                    if let Some(survivor) =
                        opened_survivor_for_last_visit(&after, target.tree, target.page, &showings)
                    {
                        tx.execute(
                            "UPDATE tree_state SET last_visit_id=?2 WHERE root_id=?1",
                            params![target.tree.root().to_string(), survivor.to_string()],
                        )?;
                        if let Some(before) = prior_last_visit {
                            last_visit = Some((before, survivor));
                        }
                        touched_tree = true;
                    }
                }
                let changed = cleared + dismissed > 0 || touched_tree;
                let receipt = changed.then_some(ArchiveReceipt {
                    target,
                    cleared_seat,
                    dismissed_at,
                    last_visit,
                    tree_put_away,
                    was_current: is_current,
                });
                SessionOutcome {
                    changed,
                    landing,
                    receipt,
                }
            }
        };
        tx.commit()?;
        Ok(outcome)
    }

    pub fn undo_archive(&mut self, receipt: &ArchiveReceipt) -> Result<Landing> {
        let tx = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let forest = forest_on(&tx)?;
        if forest.tree_of(receipt.target.page) != Some(receipt.target.tree)
            || forest.is_settled(receipt.target.page)
        {
            return Ok(Landing::Unchanged);
        }
        let mut restored_any = false;
        if let Some(returned) = receipt.tree_put_away {
            if places::restore_tab(&tx, receipt.target.tree, returned)? {
                restored_any = true;
            }
        }
        if let Some(mark) = receipt.cleared_seat {
            let updated = tx.execute(
                "UPDATE visits SET seat=?2, seat_at=?3
                 WHERE id=?1 AND seat IS NULL
                   AND COALESCE((SELECT mine FROM sync_ledger WHERE entity='p:'||?1 AND field='seat'), 1) = 1",
                params![receipt.target.page.to_string(), mark.seat.as_str(), mark.since],
            )?;
            if updated > 0 {
                restored_any = true;
            }
        }
        if let Some(at) = receipt.dismissed_at {
            let updated = tx.execute(
                "UPDATE visits SET dismissed_at=NULL
                 WHERE id=?1 AND dismissed_at=?2
                   AND COALESCE((SELECT mine FROM sync_ledger WHERE entity='p:'||?1 AND field='dismissed'), 1) = 1",
                params![receipt.target.page.to_string(), at],
            )?;
            if updated > 0 {
                restored_any = true;
            }
        }
        if let Some((before, written)) = receipt.last_visit {
            if forest.tree_of(before) == Some(receipt.target.tree) {
                let updated = tx.execute(
                    "UPDATE tree_state SET last_visit_id=?1
                     WHERE root_id=?2 AND last_visit_id=?3",
                    params![
                        before.to_string(),
                        receipt.target.tree.root().to_string(),
                        written.to_string(),
                    ],
                )?;
                if updated > 0 {
                    restored_any = true;
                }
            }
        }
        tx.commit()?;
        Ok(if receipt.was_current && restored_any {
            Landing::Restore(receipt.target.page)
        } else {
            Landing::Unchanged
        })
    }

    pub fn dismiss(&mut self, head: VisitId) -> Result<()> {
        self.visit(head)?;
        self.connection.execute(
            "WITH RECURSIVE branch(id) AS (SELECT ?1 UNION ALL
                SELECT v.id FROM visits v JOIN branch b ON v.parent_id=b.id)
             UPDATE visits SET dismissed_at=COALESCE(dismissed_at,?2), seat=NULL, seat_at=NULL
             WHERE id IN (SELECT id FROM branch) AND opened_at IS NULL",
            params![head.to_string(), now_ms()?],
        )?;
        Ok(())
    }

    pub fn forward(&self, forest: &ForestProjection, current: VisitId) -> Result<Option<VisitId>> {
        if forest.is_settled(current) {
            return Ok(None);
        }
        let id: Option<String> = self
            .connection
            .query_row(
                "SELECT v.id FROM visits v JOIN visit_events e ON e.visit_id=v.id
                 WHERE v.parent_id=?1 AND NOT v.branch_start AND v.opened_at IS NOT NULL AND v.dismissed_at IS NULL
                 AND v.branch_settled_at IS NULL AND e.device IS NULL ORDER BY e.id DESC LIMIT 1",
                [current.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        id.map(|id| Ok(id.parse()?)).transpose()
    }

    /// Gives `tree` a name that stays whatever its pages become. An empty name goes back to
    /// naming the tree after its pages.
    pub fn rename_tree(&mut self, tree: TreeId, name: &str) -> Result<()> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let name: String = name.chars().take(MAX_TREE_NAME).collect();
        let renamed = self.connection.execute(
            "UPDATE tree_state SET name=?1 WHERE root_id=?2",
            params![(!name.is_empty()).then_some(name), tree.0.to_string()],
        )?;
        if renamed == 0 {
            bail!("This tree no longer exists.");
        }
        Ok(())
    }

    pub fn set_tree_note(&mut self, tree: TreeId, text: &str) -> Result<()> {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let note: String = line.chars().take(160).collect();
        if self.connection.execute(
            "UPDATE tree_state SET note=?1 WHERE root_id=?2",
            params![(!note.is_empty()).then_some(note), tree.root().to_string()],
        )? == 0
        {
            bail!("This tree no longer exists.");
        }
        Ok(())
    }

    pub fn tree_target(&self, tree: TreeId) -> Result<VisitId> {
        let id: String = self
            .connection
            .query_row(
                "SELECT last_visit_id FROM tree_state WHERE root_id=?1",
                [tree.0.to_string()],
                |row| row.get(0),
            )
            .context("This tree no longer exists.")?;
        Ok(id.parse()?)
    }

    pub fn matching_visits(&self, query: &str, limit: usize) -> Result<Vec<Visit>> {
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let literal = query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("%{literal}%");
        let mut statement = self.connection.prepare_cached(&format!(
            r"SELECT {VISIT_COLUMNS} FROM visits v LEFT JOIN origins o ON o.visit_id=v.id
              WHERE v.title LIKE ?1 ESCAPE '\' OR v.url LIKE ?1 ESCAPE '\'
                 OR o.source_page_url LIKE ?1 ESCAPE '\' OR o.source_excerpt LIKE ?1 ESCAPE '\'
                 OR o.source_link_text LIKE ?1 ESCAPE '\'
                 OR ({NOTE_TEXT}) LIKE ?1 ESCAPE '\'
              ORDER BY v.created_at DESC, v.rowid DESC LIMIT ?2",
        ))?;
        let mut rows = statement.query(params![pattern, limit as i64])?;
        let mut visits = Vec::new();
        while let Some(row) = rows.next()? {
            visits.push(visit_from_row(row)?);
        }
        Ok(visits)
    }

    pub fn search_captures(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let query = query.trim();
        if query.is_empty() || limit == 0 || !query.chars().any(char::is_alphanumeric) {
            return Ok(Vec::new());
        }
        let phrase = query
            .strip_prefix('"')
            .and_then(|q| q.strip_suffix('"'))
            .unwrap_or(query);
        let literal = format!("\"{}\"", phrase.replace('"', "\"\""));
        let mut statement = self.connection.prepare(
            "SELECT c.visit_id, c.id, c.title, snippet(captures_fts, 1, '', '', '…', 28),
                c.captured_at, c.source_page_url, c.source_citation_url,
                c.source_link_text, c.source_excerpt
             FROM captures_fts JOIN captures c ON c.id=captures_fts.rowid
             WHERE captures_fts MATCH ?1 ORDER BY bm25(captures_fts), c.id DESC LIMIT ?2",
        )?;
        let mut rows = statement.query(params![literal, limit as i64])?;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            hits.push(SearchHit {
                visit: row.get::<_, String>(0)?.parse()?,
                capture_id: Some(row.get(1)?),
                title: row.get(2)?,
                excerpt: row.get(3)?,
                captured_at: Some(row.get(4)?),
                source: source_from_row(row, 5)?,
                state: VisitState::Opened,
            });
        }
        Ok(hits)
    }

    pub fn search(&self, query: &str) -> Result<Vec<SearchHit>> {
        let mut hits = self.search_pages_and_captures(query)?;
        let captured: HashSet<_> = hits
            .iter()
            .filter(|hit| hit.capture_id.is_some())
            .map(|hit| hit.visit)
            .collect();
        hits.retain(|hit| hit.capture_id.is_some() || !captured.contains(&hit.visit));
        Ok(hits)
    }

    /// Opening a page and reading its saved text are separate choices in the palette.
    pub fn search_pages_and_captures(&self, query: &str) -> Result<Vec<SearchHit>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let mut hits = self.search_captures(query, 100)?;
        for visit in self.matching_visits(query, 100)? {
            hits.push(SearchHit {
                visit: visit.id,
                capture_id: None,
                title: visit.label().to_owned(),
                excerpt: visit
                    .source
                    .as_ref()
                    .map(|source| source.excerpt.clone())
                    .unwrap_or_default(),
                captured_at: None,
                source: visit.source,
                state: visit.state,
            });
        }
        Ok(hits)
    }

    fn current_id(&self) -> Result<Option<VisitId>> {
        current_id_on(&self.connection)
    }

    pub(crate) fn contains_visit(&self, id: VisitId) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM visits WHERE id=?1)",
            [id.to_string()],
            |r| r.get(0),
        )?)
    }
    pub fn visit(&self, id: VisitId) -> Result<Visit> {
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT {VISIT_COLUMNS} FROM visits v
             LEFT JOIN origins o ON o.visit_id=v.id WHERE v.id=?1",
        ))?;
        let mut rows = statement.query([id.to_string()])?;
        rows.next()?
            .map(visit_from_row)
            .transpose()?
            .context("This visit no longer exists.")
    }

    pub fn navigate(
        &mut self,
        navigation: &mut Navigation,
        url: Url,
        target: NavigationTarget,
    ) -> Result<Url> {
        web_url(url.as_str())?;
        let parent = match target {
            NavigationTarget::Root => None,
            NavigationTarget::Branch(tree) => {
                require_open_tree(&self.connection, tree.root())?;
                Some(tree.root())
            }
            NavigationTarget::ChildOf(parent) => {
                let opened: bool = self
                    .connection
                    .query_row(
                        "SELECT opened_at IS NOT NULL FROM visits WHERE id=?1",
                        [parent.to_string()],
                        |row| row.get(0),
                    )
                    .context("The navigation parent does not exist.")?;
                if !opened {
                    bail!("The navigation parent has not been opened.");
                }
                Some(parent)
            }
        };
        navigation.request(
            Intent::New {
                parent,
                source: None,
                origin: if matches!(target, NavigationTarget::Branch(_)) {
                    NewVisitOrigin::Branch
                } else {
                    NewVisitOrigin::Explicit
                },
                bypass_dedupe: false,
            },
            url.clone(),
        );
        Ok(url)
    }

    /// Plants each URL as a new tree before its page loads, all of them or none.
    /// Restoring a root loads it.
    pub fn add_roots(&mut self, urls: &[Url]) -> Result<Vec<VisitId>> {
        for url in urls {
            web_url(url.as_str())?;
        }
        let transaction = self.connection.transaction()?;
        let mut roots = Vec::with_capacity(urls.len());
        for url in urls {
            roots.push(insert_root(&transaction, url, false)?);
        }
        transaction.commit()?;
        Ok(roots)
    }

    /// Puts each URL in the forest for a command, without loading it, all of them or none.
    ///
    /// Without `under`, each URL is a new tree at the end of the tabs. A tree must rest on an
    /// opened page, so its first page is stored opened and kept for later. It carries a dot
    /// until the owner arrives there, which is also when it loads.
    ///
    /// With `under`, each URL waits under that page, as a middle-clicked link with no link
    /// text does. An address already drawn under that page, or repeated in `urls`, is given
    /// back instead of planted twice, so a command sent again adds nothing.
    pub fn plant(&mut self, under: Option<VisitId>, urls: &[Url]) -> Result<Vec<Planted>> {
        for url in urls {
            web_url(url.as_str())?;
        }
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut planted = Vec::with_capacity(urls.len());
        match under {
            None => {
                for url in urls {
                    let id = insert_root(&transaction, url, true)?;
                    planted.push(Planted { id, new: true });
                }
            }
            Some(parent) => {
                let forest = forest_on(&transaction)?;
                let source = SourceContext {
                    page_url: waiting_parent(&forest, parent)?.url.clone(),
                    citation_url: None,
                    link_text: String::new(),
                    excerpt: String::new(),
                };
                let mut drawn: Vec<(&Url, VisitId)> = forest
                    .children(parent)
                    .iter()
                    .filter(|&&child| forest.is_drawn(child))
                    .filter_map(|&child| Some((&forest.visit(child)?.url, child)))
                    .collect();
                for url in urls {
                    let known = drawn.iter().find(|(drawn, _)| *drawn == url);
                    let page = match known {
                        Some(&(_, id)) => Planted { id, new: false },
                        None => {
                            let id = insert_waiting(&transaction, parent, url, &source)?;
                            drawn.push((url, id));
                            Planted { id, new: true }
                        }
                    };
                    planted.push(page);
                }
            }
        }
        transaction.commit()?;
        Ok(planted)
    }

    pub fn restore(&mut self, navigation: &mut Navigation, id: VisitId) -> Result<Url> {
        self.restore_with_step(navigation, id, Step::Switch)
    }

    pub fn restore_with_step(
        &mut self,
        navigation: &mut Navigation,
        id: VisitId,
        step: Step,
    ) -> Result<Url> {
        let visit = self.visit(id)?;
        navigation.request(Intent::Restore { visit: id, step }, visit.url.clone());
        Ok(visit.url)
    }

    pub fn back(&mut self, navigation: &mut Navigation, sound: Sound) -> Result<Option<Url>> {
        let Some(current) = navigation
            .current
            .as_ref()
            .map(|d| d.visit)
            .or(self.current_id()?)
        else {
            return Ok(None);
        };
        let Some(parent) = self.visit(current)?.navigation_parent() else {
            return Ok(None);
        };
        self.restore_with_step(navigation, parent, Step::Back { left: sound })
            .map(Some)
    }

    pub fn forward_to(&mut self, navigation: &mut Navigation, target: VisitId) -> Result<Url> {
        self.restore_with_step(navigation, target, Step::Advance)
    }

    /// The visit a requested navigation returns to, before its load starts.
    pub fn requested_restore(&self, navigation: &Navigation) -> Option<VisitId> {
        match &navigation.pending {
            Pending::Requested {
                intent: Intent::Restore { visit, .. },
                ..
            } => Some(*visit),
            _ => None,
        }
    }

    fn set_scroll(&mut self, visit: VisitId, y: i64) -> Result<()> {
        self.connection.execute(
            "UPDATE visits SET scroll_y = ?1 WHERE id = ?2",
            params![y, visit.to_string()],
        )?;
        Ok(())
    }

    pub fn scroll(&self, visit: VisitId) -> Result<Option<i64>> {
        Ok(self.connection.query_row(
            "SELECT scroll_y FROM visits WHERE id = ?1",
            [visit.to_string()],
            |row| row.get(0),
        )?)
    }

    pub fn reload(&mut self, navigation: &mut Navigation) -> Result<Option<Url>> {
        navigation
            .current
            .as_ref()
            .map(|d| d.visit)
            .or(self.current_id()?)
            .map(|id| self.restore_with_step(navigation, id, Step::Reload))
            .transpose()
    }

    pub fn commit_load(
        &mut self,
        navigation: &mut Navigation,
        ticket: LoadTicket,
        url: Url,
        visibility: Visibility,
    ) -> Result<bool> {
        let Pending::Loading {
            ticket: active,
            intent,
            ..
        } = &navigation.pending
        else {
            return Ok(false);
        };
        if *active != ticket {
            return Ok(false);
        }
        web_url(url.as_str())?;
        let mut intent = intent.clone();
        let previous = self.current_id()?;
        if let Intent::New {
            parent: Some(parent),
            origin,
            bypass_dedupe,
            ..
        } = intent
        {
            if !bypass_dedupe
                && visibility == Visibility::Selected
                && previous == Some(parent)
                && !self.visit_is_pinned(parent)?
            {
                let matching = match origin {
                    NewVisitOrigin::Page => self.nearest_matching_visit(parent, &url)?,
                    NewVisitOrigin::Explicit => {
                        // An address retried over an error or sign-in page can repair that visit.
                        let shown = self.visit(parent)?;
                        (shown.url == url && crate::naming::is_error_page(&shown.title, &shown.url))
                            .then_some(parent)
                    }
                    NewVisitOrigin::Branch | NewVisitOrigin::FormPost => None,
                };
                if let Some(visit) = matching {
                    let step = if previous == Some(visit) {
                        Step::Reload
                    } else {
                        Step::Advance
                    };
                    intent = Intent::Restore { visit, step };
                }
            }
        }
        let (kind, step) = match &intent {
            Intent::New {
                origin: NewVisitOrigin::Branch,
                ..
            } => ("new", Step::Switch),
            Intent::New { parent, .. } => (
                "new",
                if parent.is_some() && *parent == previous {
                    Step::Advance
                } else {
                    Step::Switch
                },
            ),
            Intent::Restore { visit, .. } if previous == Some(*visit) => ("reload", Step::Reload),
            Intent::Restore { step, .. } => ("return", *step),
        };
        let transaction = self.connection.transaction()?;
        let now = now_ms()?;
        let id = match intent {
            Intent::New {
                parent,
                source,
                origin,
                ..
            } => {
                let id = VisitId(Ulid::new());
                let branch = matches!(origin, NewVisitOrigin::Branch);
                if branch {
                    require_open_tree(&transaction, parent.context("Missing tree for branch")?)?;
                }
                transaction.execute(
                    "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at, branch_start)
                     VALUES (?1, ?2, ?3, '', ?4, ?4, ?5)",
                    params![id.to_string(), parent.map(|id| id.to_string()), url.as_str(), now, branch],
                )?;
                if let Some(source) = source.filter(|s| tab_kind(&s.page_url) == TabKind::Web) {
                    write_source(&transaction, id, &source)?;
                }
                if parent.is_none() && visibility != Visibility::Selected {
                    places::append_tab(&transaction, id, id, now)?;
                }
                id
            }
            Intent::Restore { visit, .. } => {
                let changed = transaction.execute(
                    "UPDATE visits SET url = ?1, opened_at=CASE WHEN ?4 THEN COALESCE(opened_at, ?3) ELSE opened_at END WHERE id = ?2 AND url NOT LIKE 'canopy:%'",
                    params![url.as_str(), visit.to_string(), now, visibility != Visibility::Hidden],
                )?;
                if changed != 1 {
                    bail!("This visit no longer exists.")
                }
                visit
            }
        };
        if visibility == Visibility::Selected {
            record_selection(&transaction, id, previous, kind, step, now)?;
        }
        transaction.commit()?;
        navigation.publish(id, url);
        Ok(true)
    }

    fn nearest_matching_visit(&self, from: VisitId, url: &Url) -> Result<Option<VisitId>> {
        let mut statement = self.connection.prepare_cached(
            "WITH RECURSIVE path(id, parent_id, url, depth) AS (
                 SELECT id, CASE WHEN NOT branch_start THEN parent_id END, url, 0 FROM visits WHERE id=?1
                 UNION ALL
                 SELECT v.id, CASE WHEN NOT v.branch_start THEN v.parent_id END, v.url, p.depth+1 FROM visits v JOIN path p ON v.id=p.parent_id
             ) SELECT id, url FROM path ORDER BY depth",
        )?;
        let mut rows = statement.query([from.to_string()])?;
        while let Some(row) = rows.next()? {
            if same_resource(&content::stored_address(&row.get::<_, String>(1)?)?, url) {
                return Ok(Some(row.get::<_, String>(0)?.parse()?));
            }
        }
        Ok(None)
    }

    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn update_unopened_url(
        &mut self,
        navigation: &mut Navigation,
        url: Url,
    ) -> Result<()> {
        let Some(document) = navigation.current.as_ref() else {
            return Ok(());
        };
        web_url(url.as_str())?;
        let visit = document.visit;
        let changed = self.connection.execute(
            "UPDATE visits SET url=?1 WHERE id=?2 AND opened_at IS NULL",
            params![url.as_str(), visit.to_string()],
        )?;
        if changed == 1 {
            navigation.publish(visit, url);
        }
        Ok(())
    }

    pub fn select_document(
        &mut self,
        navigation: &Navigation,
        document: &Document,
        step: Step,
    ) -> Result<()> {
        if navigation.current.as_ref() != Some(document) {
            return Ok(());
        }
        let previous = self.current_id()?;
        if previous == Some(document.visit) {
            return Ok(());
        }
        let transaction = self.connection.transaction()?;
        let now = now_ms()?;
        transaction.execute(
            "UPDATE visits SET opened_at=COALESCE(opened_at, ?1) WHERE id=?2",
            params![now, document.visit.to_string()],
        )?;
        record_selection(&transaction, document.visit, previous, "return", step, now)?;
        transaction.commit()?;
        Ok(())
    }

    pub fn title_for_document(
        &mut self,
        navigation: &Navigation,
        document: &Document,
        title: &str,
    ) -> Result<()> {
        if !navigation.valid(document)
            || document.page_url != document.stored_url
            || title.trim().is_empty()
        {
            return Ok(());
        }
        self.connection.execute(
            "UPDATE visits SET title=?1 WHERE id=?2",
            params![title, document.visit.to_string()],
        )?;
        Ok(())
    }

    pub fn source_for_document(
        &mut self,
        navigation: &Navigation,
        document: &Document,
        child: VisitId,
        source: SourceContext,
    ) -> Result<bool> {
        if !navigation.valid(document) {
            return Ok(false);
        }
        self.set_source_context(child, document.visit, source)
    }

    pub fn capture_for_document(
        &mut self,
        navigation: &Navigation,
        document: &Document,
        payload: CapturePayload,
    ) -> Result<Option<i64>> {
        if !navigation.valid(document) {
            return Ok(None);
        }
        self.save_capture(document.visit, &document.stored_url, payload)
    }

    pub fn scroll_for_document(
        &mut self,
        navigation: &Navigation,
        document: &Document,
        y: i64,
    ) -> Result<()> {
        if navigation.valid(document) {
            self.set_scroll(document.visit, y)?;
        }
        Ok(())
    }

    /// Queue a link under the document that offered it, if that document is still current in its view.
    pub fn queue_from_document(
        &mut self,
        navigation: &Navigation,
        document: &Document,
        url: Url,
        link_text: &str,
    ) -> Result<Option<VisitId>> {
        if !navigation.valid(document) || !self.contains_visit(document.visit)? {
            return Ok(None);
        }

        let source = SourceContext {
            page_url: document.page_url.clone(),
            citation_url: None,
            link_text: link_text.to_owned(),
            excerpt: String::new(),
        };
        self.queue_link(document.visit, url, source).map(Some)
    }

    pub fn queue_link(
        &mut self,
        parent: VisitId,
        url: Url,
        source: SourceContext,
    ) -> Result<VisitId> {
        web_url(url.as_str())?;
        let source = self.checked_source(parent, source)?;
        let transaction = self.connection.transaction()?;
        let id = insert_waiting(&transaction, parent, &url, &source)?;
        transaction.commit()?;
        Ok(id)
    }

    fn set_source_context(
        &mut self,
        child: VisitId,
        parent: VisitId,
        source: SourceContext,
    ) -> Result<bool> {
        let visit = self.visit(child)?;
        if visit.parent != Some(parent)
            || visit
                .source
                .as_ref()
                .is_none_or(|original| original.page_url != source.page_url)
        {
            return Ok(false);
        }
        let source = self.checked_source(parent, source)?;
        let transaction = self.connection.transaction()?;
        write_source(&transaction, child, &source)?;
        if visit.state == VisitState::Queued && !source.link_text.trim().is_empty() {
            transaction.execute(
                "UPDATE visits SET title=?1 WHERE id=?2",
                params![source.link_text, child.to_string()],
            )?;
        }
        transaction.commit()?;
        Ok(true)
    }

    pub(crate) fn visit_is_pinned(&self, id: VisitId) -> Result<bool> {
        let pinned: bool = self.connection.query_row(
            "WITH RECURSIVE ancestry(id, parent_id, branch_settled_at) AS (
                 SELECT id, parent_id, branch_settled_at FROM visits WHERE id = ?1
                 UNION ALL
                 SELECT v.id, v.parent_id, v.branch_settled_at
                 FROM visits v JOIN ancestry a ON v.id = a.parent_id
             )
             SELECT EXISTS(SELECT 1 FROM visits WHERE id = ?1 AND seat = 'pinned')
                AND NOT EXISTS(SELECT 1 FROM ancestry WHERE branch_settled_at IS NOT NULL)",
            [id.to_string()],
            |row| row.get(0),
        )?;
        Ok(pinned)
    }

    pub fn follow_link(
        &mut self,
        navigation: &mut Navigation,
        parent: VisitId,
        url: Url,
        source: SourceContext,
    ) -> Result<LinkPlan> {
        web_url(url.as_str())?;
        let source = self.checked_source(parent, source)?;
        if self.visit_is_pinned(parent)? {
            let transaction = self.connection.transaction()?;
            let child = insert_waiting(&transaction, parent, &url, &source)?;
            transaction.commit()?;
            return Ok(LinkPlan::Beside(child));
        }
        navigation.request(
            Intent::New {
                parent: Some(parent),
                source: Some(Box::new(source)),
                origin: NewVisitOrigin::Page,
                bypass_dedupe: false,
            },
            url.clone(),
        );
        Ok(LinkPlan::Navigate(url))
    }

    fn request_link(
        &self,
        navigation: &mut Navigation,
        parent: VisitId,
        url: Url,
        source: SourceContext,
        origin: NewVisitOrigin,
    ) -> Result<Url> {
        web_url(url.as_str())?;
        let source = self.checked_source(parent, source)?;
        navigation.request(
            Intent::New {
                parent: Some(parent),
                source: Some(Box::new(source)),
                origin,
                bypass_dedupe: false,
            },
            url.clone(),
        );
        Ok(url)
    }

    pub fn open_citation(
        &mut self,
        navigation: &mut Navigation,
        child: VisitId,
    ) -> Result<Option<Url>> {
        if !forest_on(&self.connection)?.citation_parent_matches(child) {
            return Ok(None);
        }
        let visit = self.visit(child)?;
        let Some(parent) = visit.parent else {
            return Ok(None);
        };
        let Some(source) = visit.source else {
            return Ok(None);
        };
        let Some(citation) = source.citation_url.clone() else {
            return Ok(None);
        };
        self.request_link(
            navigation,
            parent,
            citation,
            source,
            NewVisitOrigin::Explicit,
        )
        .map(Some)
    }

    pub(crate) fn open_saved_link(
        &self,
        navigation: &mut Navigation,
        capture: &Capture,
    ) -> Result<Url> {
        let target = capture
            .citation_url
            .as_ref()
            .unwrap_or(&capture.document_url);
        let source = SourceContext {
            page_url: capture.document_url.clone(),
            citation_url: capture.citation_url.clone(),
            link_text: capture.title.clone(),
            excerpt: capture.text.chars().take(1000).collect(),
        };
        self.request_link(
            navigation,
            capture.visit,
            target.clone(),
            source,
            NewVisitOrigin::Explicit,
        )
    }

    fn checked_source(&self, parent: VisitId, mut source: SourceContext) -> Result<SourceContext> {
        let visit = self.visit(parent)?;
        if visit.state != VisitState::Opened {
            bail!("The source of this link has not been opened yet.");
        }
        if tab_kind(&visit.url) != TabKind::Web {
            anyhow::ensure!(
                source.page_url == visit.url && source.citation_url.is_none(),
                "Invalid source for a local tab."
            );
            source.link_text = bounded(&source.link_text, 300);
            source.excerpt.clear();
            return Ok(source);
        }
        web_url(source.page_url.as_str())?;
        if visit.url.origin() != source.page_url.origin() {
            bail!("The source does not match the page on screen.");
        }
        check_citation(&source.page_url, source.citation_url.as_ref())?;
        source.link_text = bounded(&source.link_text, 300);
        source.excerpt = bounded(&source.excerpt, 1000);
        Ok(source)
    }

    fn save_capture(
        &mut self,
        visit: VisitId,
        expected_visit_url: &Url,
        mut payload: CapturePayload,
    ) -> Result<Option<i64>> {
        let visit = self.visit(visit)?;
        if visit.state != VisitState::Opened || &visit.url != expected_visit_url {
            return Ok(None);
        }
        web_url(payload.document_url.as_str())?;
        if payload.document_url.origin() != visit.url.origin() {
            return Ok(None);
        }
        check_citation(&payload.document_url, payload.citation_url.as_ref())?;
        payload.text = bounded(&payload.text, 200_000);
        if payload.text.is_empty() {
            return Ok(None);
        }
        payload.title = bounded(&payload.title, 500);
        if payload.title.is_empty() {
            payload.title = visit.label().to_owned();
        }
        if payload.kind == CaptureKind::Page {
            let latest: Option<i64> = self.connection.query_row(
                "SELECT id FROM captures WHERE visit_id=?1 AND kind='page' ORDER BY id DESC LIMIT 1",
                [visit.id.to_string()],
                |row| row.get(0),
            ).optional()?;
            if let Some(id) = latest {
                let latest = self.capture(id)?;
                if latest.document_url == payload.document_url
                    && latest.title == payload.title
                    && latest.text == payload.text
                    && latest.citation_url == payload.citation_url
                    && latest.source == visit.source
                {
                    return Ok(Some(id));
                }
            }
        }
        let tx = self.connection.transaction()?;
        let captured_at = now_ms()?;
        let source = visit.source.as_ref();
        tx.execute(
            "INSERT INTO captures(visit_id,document_url,citation_url,title,body,captured_at,kind,
                source_page_url,source_citation_url,source_link_text,source_excerpt)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                visit.id.to_string(),
                payload.document_url.as_str(),
                payload.citation_url.as_ref().map(Url::as_str),
                payload.title,
                payload.text,
                captured_at,
                payload.kind.as_str(),
                source.map(|s| s.page_url.as_str()),
                source.and_then(|s| s.citation_url.as_ref().map(Url::as_str)),
                source.map(|s| s.link_text.as_str()),
                source.map(|s| s.excerpt.as_str())
            ],
        )?;
        let id = tx.last_insert_rowid();
        ledger::prune_captures_in_tx(&tx, captured_at)?;
        tx.commit()?;
        Ok(Some(id))
    }

    pub(crate) fn capture_optional(&self, id: i64) -> Result<Option<Capture>> {
        let mut statement = self.connection.prepare(
            "SELECT id,visit_id,document_url,citation_url,title,body,captured_at,kind,
                source_page_url,source_citation_url,source_link_text,source_excerpt FROM captures WHERE id=?1",
        )?;
        let mut rows = statement.query([id])?;
        rows.next()?.map(capture_from_row).transpose()
    }

    pub fn capture(&self, id: i64) -> Result<Capture> {
        self.capture_optional(id)?
            .context("This saved text no longer exists.")
    }

    /// The saved text to read a page from: its newest page text, else its newest selection.
    pub(crate) fn saved_text_id(&self, visit: VisitId) -> Result<Option<i64>> {
        Ok(self
            .connection
            .query_row(
                "SELECT id FROM captures WHERE visit_id=?1 ORDER BY kind='page' DESC, id DESC LIMIT 1",
                [visit.to_string()],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn captures(&self, visit: VisitId) -> Result<Vec<Capture>> {
        let mut statement = self.connection.prepare(
            "SELECT id,visit_id,document_url,citation_url,title,body,captured_at,kind,
                source_page_url,source_citation_url,source_link_text,source_excerpt
             FROM captures WHERE visit_id=?1 ORDER BY id DESC",
        )?;
        let mut rows = statement.query([visit.to_string()])?;
        let mut captures = Vec::new();
        while let Some(row) = rows.next()? {
            captures.push(capture_from_row(row)?);
        }
        Ok(captures)
    }

    /// The page a download starting now belongs to. A navigation that turns into a download
    /// leaves no page of its own, so its file goes to the page that navigation came from: the
    /// parent it was given, or the parent of the pending page it tried to open. Any other
    /// download belongs to this navigation's committed document. A fresh candidate
    /// keeps its opening page separately until it has a document of its own.
    pub fn download_page(
        &self,
        navigation: &Navigation,
        request: Option<&Url>,
    ) -> Result<Option<VisitId>> {
        if let Pending::Loading { intent, url, .. } = &navigation.pending {
            if request == Some(url) {
                let from = match intent {
                    Intent::New { parent, .. } => *parent,
                    Intent::Restore { visit, .. } => self
                        .connection
                        .query_row(
                            "SELECT parent_id FROM visits WHERE id=?1",
                            [visit.to_string()],
                            |row| row.get::<_, Option<String>>(0),
                        )
                        .optional()?
                        .flatten()
                        .map(|id| id.parse())
                        .transpose()?,
                };
                if from.is_some() {
                    return Ok(from);
                }
            }
        }
        Ok(navigation.current.as_ref().map(|document| document.visit))
    }

    /// Attaches a saved file to the page it was downloaded from.
    pub fn record_download(
        &mut self,
        visit: VisitId,
        path: &Path,
        size: u64,
        source: Option<&Url>,
    ) -> Result<i64> {
        let path = path
            .to_str()
            .context("The saved file's path is not valid UTF-8.")?;
        let known: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM visits WHERE id=?1)",
            [visit.to_string()],
            |row| row.get(0),
        )?;
        if !known {
            bail!("This visit no longer exists.");
        }
        self.connection.execute(
            "INSERT INTO downloads(visit_id, path, size, source_url, saved_at)
             VALUES(?1, ?2, ?3, ?4, ?5)",
            params![
                visit.to_string(),
                path,
                i64::try_from(size)?,
                source.map(Url::as_str),
                now_ms()?
            ],
        )?;
        Ok(self.connection.last_insert_rowid())
    }

    pub fn has_download(&self, visit: VisitId, path: &Path) -> Result<bool> {
        let Some(path) = path.to_str() else {
            return Ok(false);
        };
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM downloads WHERE visit_id=?1 AND path=?2)",
            params![visit.to_string(), path],
            |row| row.get(0),
        )?)
    }

    pub fn download(&self, id: i64) -> Result<Download> {
        let mut statement = self.connection.prepare(
            "SELECT id, visit_id, path, size, source_url, saved_at FROM downloads WHERE id=?1",
        )?;
        let mut rows = statement.query([id])?;
        download_from_row(rows.next()?.context("This download is no longer known.")?)
    }

    /// Every recorded download, oldest first.
    pub fn downloads(&self) -> Result<Vec<Download>> {
        let mut statement = self.connection.prepare(
            "SELECT id, visit_id, path, size, source_url, saved_at FROM downloads ORDER BY id",
        )?;
        let mut rows = statement.query([])?;
        let mut downloads = Vec::new();
        while let Some(row) = rows.next()? {
            downloads.push(download_from_row(row)?);
        }
        Ok(downloads)
    }

    /// Removes one download record without touching the file on disk or its page.
    pub fn remove_download(&mut self, id: i64) -> Result<bool> {
        let removed = self
            .connection
            .execute("DELETE FROM downloads WHERE id=?1", [id])?;
        Ok(removed > 0)
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode) -> Result<()> {
        let value = match mode {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        };
        self.connection.execute(
            "UPDATE session SET theme_mode=?1 WHERE singleton=1",
            [value],
        )?;
        Ok(())
    }

    pub fn theme_mode(&self) -> Result<ThemeMode> {
        let mode: String = self.connection.query_row(
            "SELECT theme_mode FROM session WHERE singleton=1",
            [],
            |row| row.get(0),
        )?;
        Ok(match mode.as_str() {
            "light" => ThemeMode::Light,
            "dark" => ThemeMode::Dark,
            _ => ThemeMode::System,
        })
    }

    pub fn trees_help(&self) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT trees_help FROM session WHERE singleton=1",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn set_trees_help(&mut self, show: bool) -> Result<()> {
        self.connection
            .execute("UPDATE session SET trees_help=?1 WHERE singleton=1", [show])?;
        Ok(())
    }

    pub fn capture_enabled(&self) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT capture_enabled FROM session WHERE singleton=1",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn set_capture_enabled(&mut self, enabled: bool) -> Result<()> {
        self.connection.execute(
            "UPDATE session SET capture_enabled=?1 WHERE singleton=1",
            [enabled],
        )?;
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    /// The wall clock of the simulated device a test is driving. Unset, it is the real clock.
    pub(crate) static TEST_WALL_MS: std::cell::Cell<Option<i64>> =
        const { std::cell::Cell::new(None) };
}

fn now_ms() -> Result<i64> {
    #[cfg(test)]
    if let Some(ms) = TEST_WALL_MS.with(std::cell::Cell::get) {
        return Ok(ms);
    }
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as i64)
}

fn bounded(value: &str, limit: usize) -> String {
    value.trim().chars().take(limit).collect()
}

fn check_citation(document: &Url, citation: Option<&Url>) -> Result<()> {
    if let Some(citation) = citation {
        web_url(citation.as_str())?;
        if document.origin() != citation.origin() {
            bail!("The citation link must belong to the source site.");
        }
    }
    Ok(())
}

fn source_from_row(row: &Row<'_>, start: usize) -> Result<Option<SourceContext>> {
    let Some(page_url) = row.get::<_, Option<String>>(start)? else {
        return Ok(None);
    };
    Ok(Some(SourceContext {
        page_url: web_url(&page_url)?,
        citation_url: row
            .get::<_, Option<String>>(start + 1)?
            .map(|s| web_url(&s))
            .transpose()?,
        link_text: row.get::<_, Option<String>>(start + 2)?.unwrap_or_default(),
        excerpt: row.get::<_, Option<String>>(start + 3)?.unwrap_or_default(),
    }))
}

fn write_source(connection: &Connection, visit: VisitId, source: &SourceContext) -> Result<()> {
    connection.execute(
        "INSERT INTO origins(visit_id,source_page_url,source_citation_url,source_link_text,source_excerpt)
         VALUES(?1,?2,?3,?4,?5) ON CONFLICT(visit_id) DO UPDATE SET source_page_url=excluded.source_page_url,
            source_citation_url=excluded.source_citation_url,source_link_text=excluded.source_link_text,
            source_excerpt=excluded.source_excerpt",
        params![visit.to_string(), source.page_url.as_str(), source.citation_url.as_ref().map(Url::as_str), source.link_text, source.excerpt],
    )?;
    Ok(())
}

/// A new tree at the end of the tabs whose first page is stored opened, though it has not
/// loaded. `later` pins that page so it carries a dot until unpinned.
fn insert_root(transaction: &rusqlite::Transaction<'_>, url: &Url, later: bool) -> Result<VisitId> {
    let id = VisitId(Ulid::new());
    let now = now_ms()?;
    let seat = if later { Seat::Pinned } else { Seat::Active };
    transaction.execute(
        "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at, seat, seat_at)
         VALUES (?1, NULL, ?2, '', ?3, ?3, ?4, ?3)",
        params![id.to_string(), url.as_str(), now, seat.as_str()],
    )?;
    places::append_tab(transaction, id, id, now)?;
    Ok(id)
}

/// A page that waits under `parent`, titled with the text of the link that led to it.
fn insert_waiting(
    transaction: &rusqlite::Transaction<'_>,
    parent: VisitId,
    url: &Url,
    source: &SourceContext,
) -> Result<VisitId> {
    let id = VisitId(Ulid::new());
    transaction.execute(
        "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,?4,?5,NULL)",
        params![id.to_string(), parent.to_string(), url.as_str(), source.link_text.trim(), now_ms()?],
    )?;
    if tab_kind(&source.page_url) == TabKind::Web {
        write_source(transaction, id, source)?;
    }
    Ok(id)
}

/// The page a command may put waiting pages under, or the sentence that says why not.
fn waiting_parent(forest: &ForestProjection, page: VisitId) -> Result<&Visit> {
    let (Some(visit), Some(tree)) = (
        forest.visit(page),
        forest.tree_of(page).and_then(|tree| forest.tree(tree)),
    ) else {
        bail!("Canopy has no page {page}.");
    };
    if matches!(tree.place, Place::History { .. }) {
        bail!("Page {page} is in a tree in History, so nothing can wait under it.");
    }
    if tree.place.open_elsewhere().is_some() {
        bail!("Page {page} is in a tree open on another device, so nothing can wait under it.");
    }
    if forest.is_settled(page) {
        bail!("Page {page} is in a closed branch, so nothing can wait under it.");
    }
    if visit.state == VisitState::Queued {
        if visit.dismissed_at.is_some() {
            bail!(
                "Page {page} is a waiting page that was dismissed, so nothing can wait under it."
            );
        }
        match visit.parent {
            Some(parent) => bail!(
                "Page {page} is still waiting to be read, so open pages under its parent {parent}."
            ),
            None => bail!("Page {page} is still waiting to be read."),
        }
    }
    Ok(visit)
}

fn capture_from_row(row: &Row<'_>) -> Result<Capture> {
    let kind: String = row.get(7)?;
    let kind = match kind.as_str() {
        "page" => CaptureKind::Page,
        "selection" => CaptureKind::Selection,
        _ => bail!("Unknown saved text kind."),
    };
    Ok(Capture {
        id: row.get(0)?,
        visit: row.get::<_, String>(1)?.parse()?,
        document_url: web_url(&row.get::<_, String>(2)?)?,
        citation_url: row
            .get::<_, Option<String>>(3)?
            .map(|s| web_url(&s))
            .transpose()?,
        title: row.get(4)?,
        text: row.get(5)?,
        captured_at: row.get(6)?,
        kind,
        source: source_from_row(row, 8)?,
    })
}

fn download_from_row(row: &Row<'_>) -> Result<Download> {
    Ok(Download {
        id: row.get(0)?,
        visit: row.get::<_, String>(1)?.parse()?,
        path: row.get::<_, String>(2)?.into(),
        size: row.get::<_, i64>(3)?.max(0) as u64,
        source: row
            .get::<_, Option<String>>(4)?
            .map(|s| web_url(&s))
            .transpose()?,
        saved_at: row.get(5)?,
    })
}

/// An imported page from a search row, or `None` when its URL is not a web address.
fn imported_row(row: &Row) -> rusqlite::Result<Option<ImportedPage>> {
    let url: String = row.get(0)?;
    let Ok(url) = web_url(&url) else {
        return Ok(None);
    };
    Ok(Some(ImportedPage {
        url,
        title: row.get(1)?,
        visits: row.get::<_, i64>(2)?.max(0) as usize,
        typed: row.get::<_, i64>(3)?.max(0) as usize,
        last_visit: row.get(4)?,
        source: row.get(5)?,
    }))
}

fn root_of_on(transaction: &rusqlite::Transaction<'_>, id: VisitId) -> Result<VisitId> {
    let root: String = transaction.query_row(
        "WITH RECURSIVE ancestry(id,parent_id) AS (
             SELECT id,parent_id FROM visits WHERE id=?1 UNION ALL
             SELECT v.id,v.parent_id FROM visits v JOIN ancestry a ON v.id=a.parent_id
         ) SELECT id FROM ancestry WHERE parent_id IS NULL",
        [id.to_string()],
        |r| r.get(0),
    )?;
    Ok(root.parse()?)
}

fn stored_standing_on(transaction: &rusqlite::Transaction<'_>, id: VisitId) -> Result<Standing> {
    let settled: bool = transaction.query_row(
        "WITH RECURSIVE ancestry(id, parent_id, branch_settled_at) AS (
             SELECT id, parent_id, branch_settled_at FROM visits WHERE id=?1 UNION ALL
             SELECT v.id, v.parent_id, v.branch_settled_at
             FROM visits v JOIN ancestry a ON v.id=a.parent_id
         ) SELECT EXISTS(SELECT 1 FROM ancestry WHERE branch_settled_at IS NOT NULL)",
        [id.to_string()],
        |r| r.get(0),
    )?;
    if settled {
        return Ok(Standing::Archived);
    }
    let (opened_at, dismissed_at, seat, seat_at): (
        Option<i64>,
        Option<i64>,
        Option<String>,
        Option<i64>,
    ) = transaction.query_row(
        "SELECT opened_at, dismissed_at, seat, seat_at FROM visits WHERE id=?1",
        [id.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let seat = SeatMark::from_columns(seat, seat_at)?;
    if matches!(
        seat,
        Some(SeatMark {
            seat: Seat::Pinned,
            ..
        })
    ) {
        return Ok(Standing::Pinned);
    }
    if opened_at.is_none() {
        return Ok(if dismissed_at.is_none() {
            Standing::Waiting
        } else {
            Standing::Archived
        });
    }
    Ok(
        if matches!(
            seat,
            Some(SeatMark {
                seat: Seat::Active,
                ..
            })
        ) {
            Standing::Active
        } else {
            Standing::Archived
        },
    )
}

fn opened_survivor_for_last_visit(
    forest: &ForestProjection,
    tree: TreeId,
    archived: VisitId,
    recency: &Showings,
) -> Option<VisitId> {
    let mut best_seated: Option<(standing::RecencyKey, VisitId)> = None;
    let mut best_opened: Option<(standing::RecencyKey, VisitId)> = None;
    let mut stack = vec![tree.root()];
    while let Some(id) = stack.pop() {
        stack.extend(forest.children(id).iter().copied());
        if id == archived {
            continue;
        }
        let Some(visit) = forest.visit(id) else {
            continue;
        };
        if visit.state != VisitState::Opened {
            continue;
        }
        let key = standing::RecencyKey::of(visit, recency);
        if !forest.is_settled(id)
            && matches!(Standing::of(visit), Standing::Active | Standing::Pinned)
            && best_seated.as_ref().is_none_or(|(best, _)| key > *best)
        {
            best_seated = Some((key.clone(), id));
        }
        if best_opened.as_ref().is_none_or(|(best, _)| key > *best) {
            best_opened = Some((key, id));
        }
    }
    if let Some((_, id)) = best_seated {
        return Some(id);
    }
    if let Some(ancestor) = forest.path(archived).into_iter().rev().skip(1).find(|&id| {
        forest
            .visit(id)
            .is_some_and(|v| v.state == VisitState::Opened)
    }) {
        return Some(ancestor);
    }
    best_opened.map(|(_, id)| id)
}

fn record_selection(
    transaction: &rusqlite::Transaction<'_>,
    id: VisitId,
    previous: Option<VisitId>,
    kind: &str,
    step: Step,
    now: i64,
) -> Result<()> {
    transaction.execute(
        "UPDATE visits SET dismissed_at=NULL WHERE id=?1 AND dismissed_at IS NOT NULL",
        [id.to_string()],
    )?;
    transaction.execute(
        "WITH RECURSIVE ancestry(id,parent_id) AS (
            SELECT id,parent_id FROM visits WHERE id=?1 UNION ALL
            SELECT v.id,v.parent_id FROM visits v JOIN ancestry a ON v.id=a.parent_id
        ) UPDATE visits SET branch_settled_at=NULL
        WHERE id IN (SELECT id FROM ancestry) AND branch_settled_at IS NOT NULL",
        [id.to_string()],
    )?;
    let root = root_of_on(transaction, id)?;
    let selected_standing = stored_standing_on(transaction, id)?;
    let left = match previous {
        Some(prev) => {
            let prev_standing = stored_standing_on(transaction, prev)?;
            let id_parent: Option<String> = transaction.query_row(
                "SELECT parent_id FROM visits WHERE id=?1",
                [id.to_string()],
                |r| r.get(0),
            )?;
            let relation = if id_parent.as_deref() == Some(prev.to_string().as_str()) {
                Relation::Child
            } else if root_of_on(transaction, prev)? == root {
                Relation::SameTree
            } else {
                Relation::OtherTree
            };
            let busy_children: bool = transaction.query_row(
                "SELECT EXISTS(
                     SELECT 1 FROM visits
                     WHERE parent_id=?1
                       AND branch_settled_at IS NULL
                       AND (seat IN ('active', 'pinned')
                            OR (opened_at IS NULL AND dismissed_at IS NULL))
                 )",
                [prev.to_string()],
                |r| r.get(0),
            )?;
            Some(LeftFacts {
                id: prev,
                standing: prev_standing,
                busy_children,
                relation,
            })
        }
        None => None,
    };
    let facts = SelectFacts {
        selected: id,
        selected_standing,
        left,
    };
    for write in standing::on_select(&facts, step) {
        match write {
            SeatWrite::Active(page) => {
                transaction.execute(
                    "UPDATE visits SET seat='active', seat_at=?2
                     WHERE id=?1 AND seat IS NULL",
                    params![page.to_string(), now],
                )?;
            }
            SeatWrite::Archive(page) => {
                transaction.execute(
                    "UPDATE visits SET seat=NULL, seat_at=NULL
                     WHERE id=?1 AND seat='active'",
                    [page.to_string()],
                )?;
            }
        }
    }
    transaction.execute(
        "INSERT INTO visit_events(visit_id, from_visit_id, kind, at) VALUES (?1, ?2, ?3, ?4)",
        params![id.to_string(), previous.map(|id| id.to_string()), kind, now],
    )?;
    transaction.execute(
        "UPDATE session SET current_id = ?1 WHERE singleton = 1",
        [id.to_string()],
    )?;
    places::append_tab(transaction, root, id, now)?;
    transaction.execute(
        "UPDATE tree_state SET last_visit_id=?2 WHERE root_id=?1",
        params![root.to_string(), id.to_string()],
    )?;
    places::place_in(transaction, TreeId(root), Move::Open, now)?;
    Ok(())
}

const NOTE_TEXT: &str = "CASE WHEN v.url LIKE 'canopy:note/%' THEN (
    SELECT json_extract(n.value,'$.Note.text') FROM sync_ledger n
    WHERE n.entity>='w:n:'||substr(v.url,13)||':' AND n.entity<'w:n:'||substr(v.url,13)||';'
      AND json_type(n.value,'$.Note') IS NOT NULL
    ORDER BY n.stamp_ms DESC,n.stamp_n DESC,n.stamp_dev DESC,n.entity LIMIT 1
) END";

const VISIT_COLUMNS: &str = "v.id, v.parent_id, v.url, v.title, v.created_at, v.opened_at,
    o.source_page_url, o.source_citation_url, o.source_link_text, o.source_excerpt,
    v.dismissed_at, v.branch_settled_at, v.later_at, v.seat, v.seat_at, v.branch_start";

fn visit_from_row(row: &Row<'_>) -> Result<Visit> {
    let opened_at: Option<i64> = row.get(5)?;
    let seat = SeatMark::from_columns(row.get(13)?, row.get(14)?)?;
    Ok(Visit {
        dismissed_at: row.get(10)?,
        branch_settled_at: row.get(11)?,
        branch_start: row.get(15)?,
        later_at: row.get(12)?,
        seat,
        id: row.get::<_, String>(0)?.parse()?,
        parent: row
            .get::<_, Option<String>>(1)?
            .map(|id| id.parse())
            .transpose()?,
        url: content::stored_address(&row.get::<_, String>(2)?)?,
        title: row.get(3)?,
        created_at: row.get(4)?,
        opened_at,
        state: if opened_at.is_some() {
            VisitState::Opened
        } else {
            VisitState::Queued
        },
        source: source_from_row(row, 6)?,
    })
}

const TAB_ROOTS: &str = "SELECT root_id, root_id FROM tree_state WHERE place='tab'";

fn members_sql(roots: &str) -> String {
    format!(
        "WITH RECURSIVE members(root_id, visit_id) AS (
             {roots}
             UNION ALL
             SELECT m.root_id, v.id FROM members m CROSS JOIN visits v ON v.parent_id=m.visit_id
         )"
    )
}

fn snapshot_on(connection: &Connection, scope: ForestScope) -> Result<Snapshot> {
    let (members, visits_table) = match scope {
        ForestScope::All => (String::new(), "visits v"),
        ForestScope::Open => (
            members_sql(TAB_ROOTS),
            "members m CROSS JOIN visits v ON v.id=m.visit_id",
        ),
    };
    let mut statement = connection.prepare_cached(&format!(
        "{members} SELECT {VISIT_COLUMNS} FROM {visits_table}
         LEFT JOIN origins o ON o.visit_id=v.id ORDER BY v.created_at, v.rowid",
    ))?;
    let mut rows = statement.query([])?;
    let mut visits = Vec::new();
    while let Some(row) = rows.next()? {
        visits.push(visit_from_row(row)?);
    }
    let mut current = current_id_on(connection)?;
    if scope == ForestScope::Open {
        current = current.filter(|id| visits.iter().any(|visit| visit.id == *id));
    }
    Ok(Snapshot { visits, current })
}

fn tree_states_on(connection: &Connection, scope: ForestScope) -> Result<Vec<TreeState>> {
    let (roots, trees) = match scope {
        ForestScope::All => (
            "SELECT id, id FROM visits WHERE parent_id IS NULL",
            "tree_state t JOIN visits r ON r.id=t.root_id
             LEFT JOIN activity a ON a.root_id=t.root_id",
        ),
        ForestScope::Open => (
            TAB_ROOTS,
            "activity a CROSS JOIN tree_state t ON t.root_id=a.root_id
             JOIN visits r ON r.id=t.root_id",
        ),
    };
    let members = members_sql(roots);
    let order = places::ORDER.replace("root_id", "t.root_id");
    // Keep this device's resting page in storage. Elsewhere previews follow Move::Continue,
    // breaking ties at the latest event time by uid, using the same membership walk.
    let mut statement = connection.prepare_cached(&format!(
        "{members}, activity(root_id, latest_event_at) AS (
             SELECT m.root_id, MAX(e.at)
             FROM members m LEFT JOIN visit_events e ON e.visit_id=m.visit_id
             GROUP BY m.root_id
         )
         SELECT t.root_id,
                COALESCE(CASE WHEN t.place='elsewhere' THEN (
                    SELECT e.visit_id FROM visit_events e
                    JOIN members m ON m.visit_id=e.visit_id AND m.root_id=t.root_id
                    JOIN visits v ON v.id=e.visit_id
                    WHERE e.at=a.latest_event_at AND v.opened_at IS NOT NULL
                    ORDER BY e.uid DESC LIMIT 1
                ) END, t.last_visit_id),
                t.name, t.place, t.position,
                a.latest_event_at, t.pinned, t.holder, t.shelf_key, t.library_at, t.note
         FROM {trees}
         ORDER BY {order}",
    ))?;
    let mut rows = statement.query([])?;
    let mut states = Vec::new();
    let mut shelf_rank: u32 = 0;
    while let Some(row) = rows.next()? {
        let place: String = row.get(3)?;
        let rank = if place == "shelf" {
            let r = shelf_rank;
            shelf_rank += 1;
            r
        } else {
            0
        };
        let holder: Option<String> = row.get(7)?;
        states.push(TreeState {
            last_event_at: row.get(5)?,
            note: row.get(10)?,
            root: TreeId(row.get::<_, String>(0)?.parse()?),
            last_visit: row.get::<_, String>(1)?.parse()?,
            name: row.get(2)?,
            spot: Spot::from_row(
                &place,
                row.get(4)?,
                row.get(6)?,
                holder.as_deref(),
                row.get(8)?,
                row.get(9)?,
                rank,
            )?,
        });
    }
    Ok(states)
}

fn require_open_tree(connection: &Connection, root: VisitId) -> Result<()> {
    if !connection
        .prepare_cached("SELECT 1 FROM tree_state WHERE root_id=?1 AND place='tab'")?
        .exists([root.to_string()])?
    {
        bail!("The selected tree is no longer open.");
    }
    Ok(())
}

fn current_id_on(connection: &Connection) -> Result<Option<VisitId>> {
    let id: Option<String> = connection.query_row(
        "SELECT current_id FROM session WHERE singleton = 1",
        [],
        |row| row.get(0),
    )?;
    id.map(|id| id.parse().map_err(Into::into)).transpose()
}

fn forest_on(connection: &Connection) -> Result<ForestProjection> {
    project_forest(connection, ForestScope::All)
}

fn project_forest(connection: &Connection, scope: ForestScope) -> Result<ForestProjection> {
    ForestProjection::from_snapshot(
        snapshot_on(connection, scope)?,
        tree_states_on(connection, scope)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestBrowser {
        browser: Browser,
        navigation: Navigation,
    }
    impl std::ops::Deref for TestBrowser {
        type Target = Browser;
        fn deref(&self) -> &Browser {
            &self.browser
        }
    }
    impl std::ops::DerefMut for TestBrowser {
        fn deref_mut(&mut self) -> &mut Browser {
            &mut self.browser
        }
    }
    impl TestBrowser {
        fn open(path: &Path) -> Result<Self> {
            Ok(Self {
                browser: Browser::open(path)?,
                navigation: Navigation::default(),
            })
        }
        fn with_connection(connection: Connection) -> Result<Self> {
            Ok(Self {
                browser: Browser::with_connection(connection)?,
                navigation: Navigation::default(),
            })
        }
        fn navigate(&mut self, url: Url, target: NavigationTarget) -> Result<Url> {
            self.browser.navigate(&mut self.navigation, url, target)
        }
        fn restore(&mut self, id: VisitId) -> Result<Url> {
            self.browser.restore(&mut self.navigation, id)
        }
        fn back(&mut self) -> Result<Option<Url>> {
            self.browser.back(&mut self.navigation, Sound::Silent)
        }
        fn back_with_sound(&mut self, sound: Sound) -> Result<Option<Url>> {
            self.browser.back(&mut self.navigation, sound)
        }
        fn forward_to(&mut self, target: VisitId) -> Result<Url> {
            self.browser.forward_to(&mut self.navigation, target)
        }
        fn reload(&mut self) -> Result<Option<Url>> {
            self.browser.reload(&mut self.navigation)
        }
        fn follow_link(
            &mut self,
            parent: VisitId,
            url: Url,
            source: SourceContext,
        ) -> Result<LinkPlan> {
            self.browser
                .follow_link(&mut self.navigation, parent, url, source)
        }
        fn open_citation(&mut self, child: VisitId) -> Result<Option<Url>> {
            self.browser.open_citation(&mut self.navigation, child)
        }
        // These SQLite tests model an accepted request followed by Started. They have no
        // native signal queue; navigation_smoke covers policy and Started interleavings.
        fn started(&mut self, url: Url) -> Result<()> {
            let ticket = self
                .navigation
                .pending_ticket()
                .unwrap_or_else(|| self.navigation.native_request(url.clone()));
            self.navigation.started(ticket);
            Ok(())
        }
        fn committed(&mut self, url: Url) -> Result<bool> {
            let Some(ticket) = self.navigation.pending_ticket() else {
                return Ok(false);
            };
            self.browser
                .commit_load(&mut self.navigation, ticket, url, Visibility::Selected)
        }
        fn failed(&mut self, _url: &Url, cancelled: bool) {
            if !cancelled {
                if let Some(ticket) = self.navigation.pending_ticket() {
                    self.navigation.failed(ticket);
                }
            }
        }
        fn redirected(&mut self, url: Url) {
            if let Some(ticket) = self.navigation.pending_ticket() {
                self.navigation.redirected(ticket, url);
            }
        }
        fn title_changed(&mut self, url: &Url, title: &str) -> Result<()> {
            if let Some(document) = self
                .navigation
                .current
                .as_ref()
                .filter(|d| &d.page_url == url)
            {
                self.browser
                    .title_for_document(&self.navigation, document, title)?;
            }
            Ok(())
        }
        fn requested_restore(&self) -> Option<VisitId> {
            self.browser.requested_restore(&self.navigation)
        }
        fn place_tree(&mut self, tree: TreeId, to: Move) -> Result<Landing> {
            let landing = self.browser.place_tree(tree, to)?;
            if landing == Landing::Start {
                self.navigation.clear();
            }
            Ok(landing)
        }
        fn download_page(&self, url: Option<&Url>) -> Result<Option<VisitId>> {
            self.browser.download_page(&self.navigation, url)
        }
    }

    fn url(path: &str) -> Url {
        Url::parse(&format!("https://example.org/{path}")).unwrap()
    }
    fn memory() -> TestBrowser {
        TestBrowser::with_connection(Connection::open_in_memory().unwrap()).unwrap()
    }
    fn follow(browser: &mut TestBrowser, path: &str, target: NavigationTarget) -> VisitId {
        let url = browser.navigate(url(path), target).unwrap();
        browser.started(url.clone()).unwrap();
        assert!(browser.committed(url).unwrap());
        browser.snapshot().unwrap().current.unwrap()
    }

    fn follow_child(browser: &mut TestBrowser, path: &str) -> VisitId {
        let parent = browser.current_id().unwrap().unwrap();
        follow(browser, path, NavigationTarget::ChildOf(parent))
    }

    #[test]
    fn memory_forests_keep_temporary_tables_and_visits_local() -> Result<()> {
        let mut first = Browser::in_memory()?;
        first.create_note(NavigationTarget::Root, "private note")?;
        first
            .connection
            .execute_batch("CREATE TEMP TABLE scratch AS SELECT * FROM visits")?;
        let files: i64 = first.connection.query_row(
            "SELECT count(*) FROM pragma_database_list WHERE file != ''",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(files, 0);
        assert_eq!(first.snapshot()?.visits.len(), 1);
        assert!(Browser::in_memory()?.snapshot()?.visits.is_empty());
        drop(first);
        assert!(Browser::in_memory()?.snapshot()?.visits.is_empty());
        Ok(())
    }

    fn historical_connection(version: i64) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        let sql = include_str!("../tests/fixtures/schema-v8.sql");
        connection.execute_batch(sql).unwrap();
        if version >= 9 {
            let tx = connection.unchecked_transaction().unwrap();
            migrate_pins(&tx).unwrap();
            tx.commit().unwrap();
        }
        if version >= 10 {
            let tx = connection.unchecked_transaction().unwrap();
            bookmarks::migrate(&tx).unwrap();
            tx.commit().unwrap();
        }
        connection
    }

    fn recent_pages_oracle(
        b: &Browser,
        forest: &crate::forest::ForestProjection,
        limit: usize,
    ) -> Vec<VisitId> {
        let Some(current) = forest.current() else {
            return vec![];
        };
        let Some(tree) = forest.tree_of(current) else {
            return vec![];
        };
        let opened = |id| {
            forest
                .visit(id)
                .is_some_and(|v| v.state == VisitState::Opened)
        };
        let root = tree.root();
        let total = forest.opened_descendant_count(root) + usize::from(opened(root));
        let mut seen = std::collections::HashSet::new();
        let mut out = vec![];
        let mut stmt = b
            .connection
            .prepare("SELECT visit_id FROM visit_events ORDER BY id DESC")
            .unwrap();
        let mut rows = stmt.query([]).unwrap();
        while out.len() < limit && seen.len() < total {
            let Some(row) = rows.next().unwrap() else {
                break;
            };
            let id: VisitId = row.get::<_, String>(0).unwrap().parse().unwrap();
            if forest.tree_of(id) != Some(tree) || !opened(id) || !seen.insert(id) {
                continue;
            }
            if id != current && !forest.is_settled(id) {
                out.push(id);
            }
        }
        out
    }
    #[test]
    fn showings_count_new_and_return_rows_not_reloads() {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let child = follow_child(&mut b, "child");
        let load = b.restore(root).unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        let load = b.reload().unwrap().unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        let shown = b.showings().unwrap();
        assert_eq!(shown.times(root), 2);
        assert_eq!(shown.times(child), 1);
        assert!(shown.last_shown(root) > shown.last_shown(child));
        b.connection
            .execute(
                "UPDATE visit_events SET at = CASE WHEN visit_id = ?1 THEN 9000 ELSE 4000 END",
                [root.to_string()],
            )
            .unwrap();
        let shown = b.showings().unwrap();
        assert_eq!(shown.last_at(root), Some(9000));
        assert_eq!(shown.last_at(child), Some(4000));
    }
    #[test]
    fn previous_follows_the_recent_pages_rule_also_while_loading() {
        let mut b = memory();
        let root = follow(&mut b, "hub", NavigationTarget::Root);
        let a = follow_child(&mut b, "a");
        let hidden = follow_child(&mut b, "put-away");
        let load = b.restore(a).unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        b.put_away_branches(&[hidden]).unwrap();
        let c = follow_child(&mut b, "c");
        let other = follow(&mut b, "other", NavigationTarget::Root);
        let load = b.restore(c).unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        b.connection
            .execute("UPDATE visit_events SET at=1", [])
            .unwrap();
        let mut forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        let shown = b.showings().unwrap();
        assert_eq!(shown.previous(&forest), Some(a));
        assert_eq!(shown.recent(&forest), recent_pages_oracle(&b, &forest, 100));
        assert!(!shown.recent(&forest).contains(&hidden));
        assert!(!shown.recent(&forest).contains(&other));
        let loading = b.restore(root).unwrap();
        b.started(loading).unwrap();
        forest.show_current(root);
        assert_eq!(shown.previous(&forest), Some(c));
        assert_eq!(
            shown.previous(&forest),
            recent_pages_oracle(&b, &forest, 1).first().copied()
        );
    }
    #[test]
    fn showings_leave_out_trees_that_are_not_tabs() {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        follow(&mut b, "other", NavigationTarget::Root);
        b.place_tree(TreeId(root), Move::Shelf(Slot::First))
            .unwrap();
        assert_eq!(b.showings().unwrap().times(root), 0);
        b.place_tree(TreeId(root), Move::History).unwrap();
        assert_eq!(b.showings().unwrap().last_shown(root), None);
    }

    #[test]
    fn chrome_fill_survives_bookmarks_and_declines_ahead_of_it() {
        let mut b = memory();
        let pages: Vec<_> = (0..12)
            .map(|i| ImportedPage {
                url: web_url(&format!("https://site{i}.test/")).unwrap(),
                title: format!("Site {i}"),
                visits: 100 - i,
                typed: 0,
                last_visit: None,
                source: None,
            })
            .collect();
        b.replace_imported("chrome", &pages).unwrap();
        for page in &pages[..8] {
            b.add_bookmark(BookmarkDraft::new(
                BookmarkUrl::try_from_url(page.url.clone()).unwrap(),
                &page.title,
                None,
            ))
            .unwrap();
        }
        b.decline(&crate::suggest::SuggestionKey::Page(pages[8].url.clone()))
            .unwrap();
        let bookmarks = b.bookmarks().unwrap();
        let declined = b.declined().unwrap();
        let chrome = b
            .chrome_favorites(3 + bookmarks.len() + declined.len())
            .unwrap();
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        let result = crate::suggest::rank(
            &crate::suggest::Inputs {
                forest: &forest,
                bookmarks: &bookmarks,
                declined: &declined,
                arrivals: &[],
                chrome: &chrome,
                left: None,
            },
            100,
        );
        assert_eq!(result.len(), 3);
        assert!(result.iter().all(|s| s.why() == "Often in Chrome"));
    }

    #[test]
    fn opens_a_real_version_10_database_and_declines_persist() {
        let connection = historical_connection(10);
        assert!(connection
            .prepare("SELECT key FROM declined_suggestions")
            .is_err());
        let mut browser = Browser::with_connection(connection).unwrap();
        let key = crate::suggest::SuggestionKey::Page(url("declined"));
        browser.decline(&key).unwrap();
        browser.decline(&key).unwrap();
        let mut browser = Browser::with_connection(browser.connection).unwrap();
        assert_eq!(browser.declined().unwrap(), HashSet::from([key]));
        browser
            .add_bookmark(BookmarkDraft::new(
                BookmarkUrl::try_from_url(url("kept")).unwrap(),
                "First title",
                None,
            ))
            .unwrap();
        browser
            .add_bookmark(BookmarkDraft::new(
                BookmarkUrl::try_from_url(url("kept")).unwrap(),
                "Second title",
                None,
            ))
            .unwrap();
        assert_eq!(browser.bookmarks().unwrap().len(), 1);
        assert_eq!(browser.bookmarks().unwrap()[0].title, "First title");
    }

    #[test]
    fn seeded_history_pins_ranked_suggestions() {
        let b = memory();
        let now = 100 * crate::suggest::DAY;
        for i in 1..=40_u128 {
            let id = ulid::Ulid::from(i).to_string();
            b.connection
                .execute(
                    "INSERT INTO visits(id,url,title,created_at,opened_at) VALUES(?1,?2,?3,?4,?4)",
                    params![
                        id,
                        format!("https://seed{i}.test/"),
                        format!("Seed {i}"),
                        now - 10 * crate::suggest::DAY
                    ],
                )
                .unwrap();
            b.connection
                .execute(
                    "INSERT INTO tree_state(root_id,last_visit_id,library,library_at,place) VALUES(?1,?1,'settled',?2,'history')",
                    params![id, now],
                )
                .unwrap();
            for day in 1..=3 {
                b.connection
                    .execute(
                        "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'return',?2)",
                        params![id, now - day * crate::suggest::DAY],
                    )
                    .unwrap();
            }
        }
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        let arrivals = b.arrivals(&forest, 0).unwrap();
        let result = crate::suggest::rank(
            &crate::suggest::Inputs {
                forest: &forest,
                bookmarks: &[],
                declined: &HashSet::new(),
                arrivals: &arrivals,
                chrome: &[],
                left: b.last_event_tree(&forest).unwrap(),
            },
            now,
        );
        assert_eq!(
            result
                .iter()
                .map(|s| (s.key().to_string(), s.why()))
                .collect::<Vec<_>>(),
            vec![
                (
                    "tree 00000000000000000000000001".into(),
                    "Opened 3 days in a row".into()
                ),
                (
                    "tree 00000000000000000000000002".into(),
                    "Opened 3 days in a row".into()
                ),
                (
                    "tree 00000000000000000000000003".into(),
                    "Opened 3 days in a row".into()
                ),
            ]
        );
    }

    #[test]
    fn history_counts_returns_but_never_reloads_and_finds_the_last_tree_outside_the_window() {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        let before = b.arrivals(&forest, 0).unwrap().len();
        let load = b.reload().unwrap().unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        assert_eq!(b.arrivals(&forest, 0).unwrap().len(), before);
        let child = follow_child(&mut b, "child");
        let load = b.restore(root).unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        let arrivals = b.arrivals(&forest, 0).unwrap();
        assert_eq!(arrivals.len(), before + 2);
        assert_eq!(arrivals.last().unwrap().kind, ArrivalKind::Return);
        assert_eq!(arrivals.last().unwrap().from, Some(child));
        b.connection
            .execute("UPDATE visit_events SET at=1", [])
            .unwrap();
        assert!(b.arrivals(&forest, 2).unwrap().is_empty());
        assert_eq!(b.last_event_tree(&forest).unwrap(), Some(TreeId(root)));
    }

    #[test]
    fn arrivals_skip_a_page_the_callers_forest_does_not_hold_yet() {
        let mut b = memory();
        follow(&mut b, "known", NavigationTarget::Root);
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        let known = b.arrivals(&forest, 0).unwrap().len();
        follow(&mut b, "newer", NavigationTarget::Root);
        assert_eq!(b.arrivals(&forest, 0).unwrap().len(), known);
        assert_eq!(b.last_event_tree(&forest).unwrap(), None);
    }

    #[test]
    fn previous_tree_uses_the_source_when_resuming_an_older_cursor() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        follow(&mut b, "b", NavigationTarget::Root);
        let c = follow(&mut b, "c", NavigationTarget::Root);
        b.connection
            .execute("UPDATE session SET current_id=?1", [a.to_string()])
            .unwrap();
        let load = b.restore(c).unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        assert_eq!(b.previous_tree().unwrap(), Some(TreeId(a)));
    }

    #[test]
    fn previous_tree_skips_current_and_settled_and_survives_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("forest.sqlite3");
        let mut b = TestBrowser::open(&path).unwrap();
        assert_eq!(b.previous_tree().unwrap(), None);
        let a = follow(&mut b, "a", NavigationTarget::Root);
        assert_eq!(b.previous_tree().unwrap(), None);
        let c = follow(&mut b, "c", NavigationTarget::Root);
        follow_child(&mut b, "c-child");
        b.connection
            .execute("UPDATE visit_events SET at=1", [])
            .unwrap();
        assert_eq!(b.previous_tree().unwrap(), Some(TreeId(a)));
        let load = b.restore(a).unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        assert_eq!(b.previous_tree().unwrap(), Some(TreeId(c)));
        drop(b);
        let mut b = TestBrowser::open(&path).unwrap();
        assert_eq!(b.previous_tree().unwrap(), Some(TreeId(c)));
        b.place_tree(TreeId(c), crate::browser::Move::History)
            .unwrap();
        assert_eq!(b.previous_tree().unwrap(), None);
    }

    #[test]
    fn forward_skips_a_put_away_child_and_can_open_a_kept_child() {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let kept = follow(&mut b, "kept", NavigationTarget::ChildOf(root));
        b.set_later(kept, true).unwrap();
        let closed = follow(&mut b, "closed", NavigationTarget::ChildOf(root));
        let next = |b: &TestBrowser| {
            let forest =
                ForestProjection::from_snapshot(b.snapshot().unwrap(), b.tree_states().unwrap())
                    .unwrap();
            b.forward(&forest, root).unwrap()
        };
        assert_eq!(next(&b), Some(closed));
        b.put_away_branches(&[closed]).unwrap();
        assert_eq!(next(&b), Some(kept));
    }

    #[test]
    fn recent_pages_are_the_current_trees_read_pages_newest_first() {
        let mut b = memory();
        let other = follow(&mut b, "other", NavigationTarget::Root);
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let x = follow_child(&mut b, "x");
        let y = follow_child(&mut b, "y");
        let recent = |b: &TestBrowser, limit| {
            let forest = crate::forest::ForestProjection::from_snapshot(
                b.snapshot().unwrap(),
                b.tree_states().unwrap(),
            )
            .unwrap();
            b.recent_pages(&forest, limit).unwrap()
        };
        assert_eq!(recent(&b, 8), [x, root]);
        let load = b.restore(root).unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        assert_eq!(recent(&b, 8), [y, x], "the other tree is left out");
        assert_eq!(recent(&b, 1), [y]);
        b.set_later(y, true).unwrap();
        assert_eq!(recent(&b, 1), [x]);
        b.set_later(y, false).unwrap();
        let load = b.restore(x).unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        assert_eq!(recent(&b, 8), [root, y]);
        b.connection
            .execute(
                "UPDATE visits SET branch_settled_at=1 WHERE id=?1",
                [y.to_string()],
            )
            .unwrap();
        assert_eq!(recent(&b, 8), [root], "put-away pages are left out");
        assert!(!recent(&b, 8).contains(&other));
    }

    #[test]
    fn the_tree_just_left_follows_the_order_of_the_log_not_the_clock() {
        let mut b = memory();
        let old = follow(&mut b, "old", NavigationTarget::Root);
        let recent = follow(&mut b, "recent", NavigationTarget::Root);
        b.connection
            .execute(
                "UPDATE visit_events SET at=at+7200000 WHERE visit_id=?1",
                [old.to_string()],
            )
            .unwrap();
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        assert_eq!(b.last_event_tree(&forest).unwrap(), Some(TreeId(recent)));
        b.close_tab(TreeId(recent)).unwrap();
        assert_eq!(b.last_shown_among([recent, old]).unwrap(), Some(recent));
        assert_eq!(b.last_shown_among([old]).unwrap(), Some(old));
        assert_eq!(b.last_shown_among([]).unwrap(), None);
    }

    #[test]
    fn opens_a_version_9_database_and_copies_chrome_bookmarks_once() {
        let connection = historical_connection(9);
        for (i, folder) in [
            "Bookmarks bar",
            "Bookmarks bar",
            "Bookmarks bar › Work",
            "Bookmarks bar › Work › Rust",
            "Other bookmarks",
            "Mobile bookmarks",
        ]
        .iter()
        .enumerate()
        {
            connection.execute("INSERT INTO imported_pages(source,url,title,visits,typed,last_visit,folder) VALUES('chrome',?1,?2,?3,0,NULL,?4)", params![format!("https://example.org/{i}"), format!("Title {i}"), i as i64, folder]).unwrap();
        }
        connection
            .execute(
                "INSERT INTO imported_pages(source,url,title,visits,typed,last_visit,folder)
                 VALUES('chrome','file:///home/me/notes.html','Notes',0,0,NULL,'Bookmarks bar')",
                [],
            )
            .unwrap();
        let mut browser = Browser::with_connection(connection).unwrap();
        let bookmarks = browser.bookmarks().unwrap();
        assert_eq!(bookmarks.len(), 6);
        assert_eq!(
            browser
                .connection
                .query_row(
                    "SELECT COUNT(*) FROM imported_pages WHERE url LIKE 'file:%'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            1,
            "a bookmark that is not a web address keeps its imported row"
        );
        assert_eq!(bookmarks[0].url.path(), "/1");
        assert_eq!(bookmarks[1].url.path(), "/0");
        assert_eq!(
            bookmarks
                .iter()
                .map(|b| b.folder.as_deref())
                .collect::<Vec<_>>(),
            [
                None,
                None,
                Some("Mobile bookmarks"),
                Some("Other bookmarks"),
                Some("Work"),
                Some("Work › Rust")
            ]
        );
        assert_eq!(browser.search_imported("example", 20).unwrap().len(), 5);
        assert!(browser
            .connection
            .prepare("SELECT folder FROM imported_pages")
            .is_err());
        browser
            .remove_bookmarks(&BookmarkSelection::One(bookmarks[0].id))
            .unwrap();
        let reopened = Browser::with_connection(browser.connection).unwrap();
        assert_eq!(reopened.bookmarks().unwrap().len(), 5);
        assert!(!reopened
            .bookmarks()
            .unwrap()
            .iter()
            .any(|b| b.url == bookmarks[0].url));
    }

    #[test]
    fn toggle_current_bookmark_adds_removes_and_needs_a_page() {
        let mut b = memory();
        assert_eq!(b.toggle_current_bookmark().unwrap(), BookmarkToggle::NoPage);
        let id = follow(&mut b, "chosen", NavigationTarget::Root);
        let BookmarkToggle::Added(bookmark) = b.toggle_current_bookmark().unwrap() else {
            panic!("expected Added");
        };
        let visit = b
            .snapshot()
            .unwrap()
            .visits
            .into_iter()
            .find(|v| v.id == id)
            .unwrap();
        assert_eq!((bookmark.url, bookmark.title), (visit.url, visit.title));
        assert!(matches!(
            b.toggle_current_bookmark().unwrap(),
            BookmarkToggle::Removed(_)
        ));
        assert!(b.bookmarks().unwrap().is_empty());
        b.toggle_current_bookmark().unwrap();
        assert!(b.bookmarks().unwrap()[0].id.get() > bookmark.id.get());
    }

    #[test]
    fn a_failed_bookmark_import_rolls_back_history_replacement() {
        let mut b = memory();
        let history = ImportedPage {
            url: url("history"),
            title: "History".into(),
            visits: 1,
            typed: 0,
            last_visit: None,
            source: Some("chrome".into()),
        };
        b.import_pages("chrome", std::slice::from_ref(&history), &[])
            .unwrap();
        b.connection.execute_batch("CREATE TRIGGER reject_bookmark BEFORE INSERT ON bookmarks BEGIN SELECT RAISE(ABORT, 'fixture failure'); END;").unwrap();
        let bookmark = ImportedBookmark {
            url: url("bookmark"),
            title: String::new(),
            folder: "Bookmarks bar".into(),
            visits: 0,
            added_at: None,
        };
        assert!(b.import_pages("chrome", &[], &[bookmark]).is_err());
        assert_eq!(b.search_imported("history", 10).unwrap(), [history]);
        assert!(b.bookmarks().unwrap().is_empty());
    }

    #[test]
    fn import_bookmarks_appends_absent_ones_at_the_end_of_their_folder() {
        let mut b = memory();
        let draft = |path: &str, folder: &str, visits| ImportedBookmark {
            url: url(path),
            title: path.into(),
            folder: folder.into(),
            visits,
            added_at: Some(1_600_000_000_000),
        };
        b.import_pages(
            "chrome",
            &[],
            &[
                draft("first", "Bookmarks bar", 5),
                draft("second", "Bookmarks bar", 1),
                draft("nested", "Bookmarks bar › Work › Rust", 1),
            ],
        )
        .unwrap();
        let original = b.bookmarks().unwrap();
        assert_eq!(original[0].added_at, Some(1_600_000_000_000));
        b.remove_bookmarks(&BookmarkSelection::One(original[1].id))
            .unwrap();
        b.import_pages(
            "chrome",
            &[],
            &[
                draft("first", "Other bookmarks", 100),
                draft("third", "Bookmarks bar", 100),
            ],
        )
        .unwrap();
        let rows = b.bookmarks().unwrap();
        assert_eq!(rows[0], original[0]);
        assert_eq!(rows[1].url, url("third"));
        assert_eq!(rows[2], original[2]);
        assert_eq!(
            b.import_pages("chrome", &[], &[draft("third", "Bookmarks bar", 100)])
                .unwrap(),
            0
        );
        let tx = b.connection.transaction().unwrap();
        assert!(tx.execute("INSERT INTO bookmarks(url,title,folder,position,added_at) VALUES('https://invalid/','',' ',0,0)", []).is_err());
    }

    #[test]
    fn opens_a_version_8_database_with_every_tree_unpinned() {
        let connection = historical_connection(8);
        let root = Ulid::new().to_string();
        connection.execute("INSERT INTO visits(id,url,created_at,opened_at) VALUES(?1,'https://example.org/',1,1)", [&root]).unwrap();
        connection
            .execute(
                "INSERT INTO tree_state(root_id,last_visit_id,settled_at) VALUES(?1,?1,2)",
                [&root],
            )
            .unwrap();
        let b = Browser::with_connection(connection).unwrap();
        let states = b.tree_states().unwrap();
        assert_eq!(states.len(), 1);
        assert!(!states[0].spot.place().pinned());
        assert_eq!(states[0].last_event_at, None);
        assert!(!states[0].spot.place().is_tab());
        assert_eq!(
            b.connection
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            24
        );
    }

    fn tab_roots(b: &Browser) -> Vec<TreeId> {
        crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap()
        .tabs()
        .iter()
        .map(|tree| tree.id)
        .collect()
    }

    #[test]
    fn tree_age_uses_the_newest_event_anywhere_in_the_tree_including_reload() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let child = follow_child(&mut b, "child");
        b.connection
            .execute("UPDATE visit_events SET at=10", [])
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'reload',100)",
                [a.to_string()],
            )
            .unwrap();
        let state = &b.tree_states().unwrap()[0];
        assert_eq!(state.last_visit, child);
        assert_eq!(state.last_event_at, Some(100));
    }

    #[test]
    fn the_same_address_over_an_error_page_reloads_it_instead_of_branching() {
        let mut b = memory();
        let pull = follow(&mut b, "pull/32", NavigationTarget::Root);
        b.title_changed(&url("pull/32"), "Page not found · GitHub")
            .unwrap();
        // Signed in, the page loads again at the same address: the root works now.
        let again = follow_child(&mut b, "pull/32");
        assert_eq!(again, pull);
        assert_eq!(b.snapshot().unwrap().visits.len(), 1);
        assert_eq!(events(&b.browser).last().unwrap().2, "reload");
        b.title_changed(&url("pull/32"), "Keep logins · Pull Request #32")
            .unwrap();
        assert_eq!(
            b.visit(pull).unwrap().title,
            "Keep logins · Pull Request #32"
        );

        // A real page loaded again at its own address still makes the child it always did.
        let child = follow_child(&mut b, "pull/32");
        assert_ne!(child, pull);
        assert_eq!(b.visit(child).unwrap().parent, Some(pull));
        // So does another address under an error page.
        b.title_changed(&url("pull/32"), "404 Not Found").unwrap();
        let other = follow_child(&mut b, "pulls");
        assert_eq!(b.visit(other).unwrap().parent, Some(child));
    }

    #[test]
    fn unfocused_pane_opens_a_waiting_page_without_selecting_it() {
        let mut b = memory();
        let source_visit = follow(&mut b, "source", NavigationTarget::Root);
        let q = b
            .queue_link(
                source_visit,
                url("queued"),
                SourceContext {
                    page_url: url("source"),
                    citation_url: None,
                    link_text: String::new(),
                    excerpt: String::new(),
                },
            )
            .unwrap();
        let arrivals = events(&b.browser);
        let mut background = Navigation::default();
        b.browser.restore(&mut background, q).unwrap();
        let ticket = background.pending_ticket().unwrap();
        background.started(ticket);
        b.browser
            .commit_load(&mut background, ticket, url("final"), Visibility::Unfocused)
            .unwrap();
        assert!(b.visit(q).unwrap().opened_at.is_some());
        assert_eq!(b.current_id().unwrap(), Some(source_visit));
        assert_eq!(events(&b.browser), arrivals);
    }

    #[test]
    fn unopened_hidden_commits_and_script_routes_keep_selection_and_arrivals() {
        let mut b = memory();
        let source_visit = follow(&mut b, "source", NavigationTarget::Root);
        let q = b
            .queue_link(
                source_visit,
                url("queued"),
                SourceContext {
                    page_url: url("source"),
                    citation_url: None,
                    link_text: String::new(),
                    excerpt: String::new(),
                },
            )
            .unwrap();
        let targets = b.tree_states().unwrap();
        let arrivals = events(&b.browser);
        let mut background = Navigation::default();
        b.browser.restore(&mut background, q).unwrap();
        let ticket = background.pending_ticket().unwrap();
        background.started(ticket);
        b.browser
            .commit_load(&mut background, ticket, url("final"), Visibility::Hidden)
            .unwrap();
        assert!(b.visit(q).unwrap().opened_at.is_none());
        b.browser
            .update_unopened_url(&mut background, url("script-route"))
            .unwrap();
        assert_eq!(b.visit(q).unwrap().url, url("script-route"));
        assert_eq!(b.snapshot().unwrap().visits.len(), 2);
        assert_eq!(b.current_id().unwrap(), Some(source_visit));
        assert_eq!(b.tree_states().unwrap(), targets);
        assert_eq!(events(&b.browser), arrivals);
        b.browser
            .select_document(
                &background,
                background.current.as_ref().unwrap(),
                Step::Switch,
            )
            .unwrap();
        assert!(b.visit(q).unwrap().opened_at.is_some());
        assert_eq!(b.current_id().unwrap(), Some(q));
        assert_eq!(events(&b.browser).len(), arrivals.len() + 1);
    }

    #[test]
    fn interleaved_views_ticket_cancellation_redirect_and_hidden_commit() {
        let mut browser = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let mut a = Navigation::default();
        let mut b = Navigation::default();
        browser
            .navigate(&mut a, url("same"), NavigationTarget::Root)
            .unwrap();
        browser
            .navigate(&mut b, url("same"), NavigationTarget::Root)
            .unwrap();
        let first = a.pending_ticket().unwrap();
        let other = b.pending_ticket().unwrap();
        a.started(first);
        b.started(other);
        a.failed(first);
        assert_eq!(b.pending_ticket(), Some(other));
        assert!(!browser
            .commit_load(&mut a, first, url("same"), Visibility::Selected)
            .unwrap());
        browser
            .navigate(&mut a, url("same"), NavigationTarget::Root)
            .unwrap();
        let cancelled = first;
        let first = a.pending_ticket().unwrap();
        a.started(first);
        a.failed(cancelled);
        a.failed(other);
        b.redirected(first, url("wrong"));
        a.redirected(first, url("final"));
        assert!(browser
            .commit_load(&mut a, first, url("final"), Visibility::Selected)
            .unwrap());
        let before = browser.snapshot().unwrap();
        let targets = browser.tree_states().unwrap();
        let arrivals = events(&browser);
        assert!(browser
            .commit_load(&mut b, other, url("same"), Visibility::Hidden)
            .unwrap());
        assert_eq!(browser.snapshot().unwrap().current, before.current);
        assert_eq!(events(&browser), arrivals);
        let document = b.current.clone().unwrap();
        let states = browser.tree_states().unwrap();
        let (added, existing) = states.split_last().unwrap();
        assert_eq!(existing, targets);
        assert_eq!(added.root, TreeId(document.visit));
        assert_eq!(added.last_visit, document.visit);
        assert_eq!(added.last_event_at, None);
        assert!(added.place().is_tab());
        browser
            .title_for_document(&b, &document, "hidden title")
            .unwrap();
        assert_eq!(browser.visit(document.visit).unwrap().title, "hidden title");
        assert!(!browser
            .commit_load(&mut b, other, url("same"), Visibility::Selected)
            .unwrap());
        browser
            .navigate(&mut a, url("same"), NavigationTarget::Root)
            .unwrap();
        let replacement = a.pending_ticket().unwrap();
        a.started(first);
        a.failed(first);
        assert!(!browser
            .commit_load(&mut a, first, url("same"), Visibility::Selected)
            .unwrap());
        assert_eq!(a.pending_ticket(), Some(replacement));
        a.failed(replacement);
        let hidden_load = b.native_request(url("hidden-next"));
        b.started(hidden_load);
        browser
            .select_document(&b, &document, Step::Switch)
            .unwrap();
        assert_eq!(b.pending_ticket(), Some(hidden_load));
        assert_eq!(browser.snapshot().unwrap().current, Some(document.visit));
    }

    #[test]
    fn replaced_document_capture_and_scroll_are_dropped() {
        let mut browser = memory();
        follow(&mut browser, "same", NavigationTarget::Root);
        let old = browser.navigation.current.clone().unwrap();
        let source = SourceContext {
            page_url: old.page_url.clone(),
            citation_url: None,
            link_text: "initial".into(),
            excerpt: "initial excerpt".into(),
        };
        let queued = browser
            .queue_link(old.visit, url("queued"), source.clone())
            .unwrap();
        let replacement = follow(&mut browser, "same", NavigationTarget::Root);
        let mut late_source = source.clone();
        late_source.excerpt = "late enrichment".into();
        assert!(!browser
            .browser
            .source_for_document(&browser.navigation, &old, queued, late_source)
            .unwrap());
        assert_eq!(browser.visit(queued).unwrap().source, Some(source));
        assert_eq!(
            browser
                .browser
                .capture_for_document(
                    &browser.navigation,
                    &old,
                    payload("same", "late capture", CaptureKind::Page)
                )
                .unwrap(),
            None
        );
        browser
            .browser
            .scroll_for_document(&browser.navigation, &old, 900)
            .unwrap();
        assert_eq!(browser.scroll(replacement).unwrap(), None);
        assert!(browser.search("late capture").unwrap().is_empty());
    }

    #[test]
    fn failed_commit_preserves_document_and_ticket_for_retry() {
        let mut browser = memory();
        let root = follow(&mut browser, "root", NavigationTarget::Root);
        let old = browser.navigation.current.clone();
        let request = browser
            .navigate(url("child"), NavigationTarget::ChildOf(root))
            .unwrap();
        browser.started(request.clone()).unwrap();
        let ticket = browser.navigation.pending_ticket();
        let before = browser.snapshot().unwrap();
        let arrivals = events(&browser);
        browser.connection.execute_batch("CREATE TRIGGER reject_commit BEFORE UPDATE ON tree_state BEGIN SELECT RAISE(ABORT, 'rollback'); END;").unwrap();
        assert!(browser.committed(request.clone()).is_err());
        assert_eq!(browser.navigation.current, old);
        assert_eq!(browser.navigation.pending_ticket(), ticket);
        assert_eq!(browser.snapshot().unwrap(), before);
        assert_eq!(events(&browser), arrivals);
        browser
            .connection
            .execute_batch("DROP TRIGGER reject_commit")
            .unwrap();
        assert!(browser.committed(request).unwrap());
    }

    #[test]
    fn replaced_document_title_cannot_retitle_equal_url() {
        let mut browser = memory();
        let first = follow(&mut browser, "same", NavigationTarget::Root);
        let old_document = browser.navigation.current.clone().unwrap();
        assert_eq!(old_document.visit, first);
        let replacement = follow(&mut browser, "same", NavigationTarget::Root);
        browser
            .browser
            .title_for_document(&browser.navigation, &old_document, "late old title")
            .unwrap();
        assert_eq!(browser.visit(replacement).unwrap().title, "");
    }

    #[test]
    fn queueing_a_link_in_a_settled_tree_does_not_reopen_it() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        b.place_tree(TreeId(a), crate::browser::Move::History)
            .unwrap();
        let states = b.tree_states().unwrap();
        b.queue_link(a, url("queued"), source("context")).unwrap();
        assert_eq!(b.tree_states().unwrap(), states);
    }

    #[test]
    fn settled_trees_stay_settled_after_restart_and_v7_forests_open_with_every_tree_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forest.db");
        let a = {
            let mut b = TestBrowser::open(&path).unwrap();
            let a = follow(&mut b, "a", NavigationTarget::Root);
            b.place_tree(TreeId(a), crate::browser::Move::History)
                .unwrap();
            a
        };
        let b = Browser::open(&path).unwrap();
        assert!(!b.tree_states().unwrap()[0].spot.place().is_tab());
        assert_eq!(b.visit(a).unwrap().url, url("a"));
        drop(b);
        let legacy = dir.path().join("legacy.db");
        let connection = Connection::open(&legacy).unwrap();
        connection
            .execute_batch(
                &include_str!("../tests/fixtures/schema-v8.sql")
                    .replace(", settled_at INTEGER CHECK(settled_at > 0)", "")
                    .replace("PRAGMA user_version=8", "PRAGMA user_version=7"),
            )
            .unwrap();
        connection.execute("INSERT INTO visits(id,url,created_at,opened_at) VALUES(?1,'https://example.org/a',1,1)", [a.to_string()]).unwrap();
        connection
            .execute(
                "INSERT INTO tree_state(root_id,last_visit_id) VALUES(?1,?1)",
                [a.to_string()],
            )
            .unwrap();
        drop(connection);
        assert!(Browser::open(&legacy).unwrap().tree_states().unwrap()[0]
            .spot
            .place()
            .is_tab());
    }

    #[test]
    fn a_failed_reopen_commit_rolls_back_with_the_cursor() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        b.place_tree(TreeId(a), crate::browser::Move::History)
            .unwrap();
        let before = b.snapshot().unwrap();
        let states = b.tree_states().unwrap();
        b.connection.execute_batch("CREATE TRIGGER reject_target BEFORE UPDATE ON tree_state BEGIN SELECT RAISE(ABORT, 'test failure'); END;").unwrap();
        let request = b.restore(a).unwrap();
        b.started(request.clone()).unwrap();
        assert!(b.committed(request).is_err());
        assert_eq!(b.snapshot().unwrap(), before);
        assert_eq!(b.tree_states().unwrap(), states);
    }

    #[test]
    fn open_forest_matches_full_tabs_and_reads_only_their_visits() {
        let mut b = memory();
        let shelf = follow(&mut b, "shelf", NavigationTarget::Root);
        let shelf_child = follow_child(&mut b, "shelf-child");
        let open = follow(&mut b, "open", NavigationTarget::Root);
        let open_child = follow_child(&mut b, "open-child");
        let pinned = follow(&mut b, "pinned", NavigationTarget::Root);
        b.place_tree(TreeId(pinned), Move::Pin(true)).unwrap();
        b.place_tree(TreeId(shelf), Move::Shelf(Slot::End)).unwrap();

        let full = b.forest(ForestScope::All).unwrap();
        assert_eq!(b.forest(ForestScope::Open).unwrap().current(), Some(pinned));
        assert_eq!(full.shelf()[0].id, TreeId(shelf));

        let history = follow(&mut b, "history", NavigationTarget::Root);
        let history_child = follow_child(&mut b, "history-child");
        b.place_tree(TreeId(history), Move::History).unwrap();
        let full = b.forest(ForestScope::All).unwrap();
        let tabs = b.forest(ForestScope::Open).unwrap();
        assert_eq!(full.current(), Some(history_child));
        assert_eq!(tabs.current(), None);
        assert_eq!(tabs.trees(), full.tabs());
        assert_eq!(tabs.tabs()[0].id, TreeId(pinned));
        assert_eq!(tabs.children(open), &[open_child]);
        assert_eq!(tabs.visit(open_child), full.visit(open_child));
        for id in [shelf, shelf_child, history, history_child] {
            assert!(tabs.visit(id).is_none());
        }

        b.connection
            .execute(
                "UPDATE visits SET url='invalid' WHERE id=?1",
                [history_child.to_string()],
            )
            .unwrap();
        assert_eq!(b.forest(ForestScope::Open).unwrap(), tabs);
        assert!(b.forest(ForestScope::All).is_err());
    }

    #[test]
    fn visit_reads_one_row_with_the_snapshot_decoder() {
        let mut b = memory();
        let other = follow(&mut b, "other", NavigationTarget::Root);
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let child = b
            .queue_link(
                root,
                url("later"),
                SourceContext {
                    page_url: url("root"),
                    citation_url: None,
                    link_text: "Later".into(),
                    excerpt: "link context".into(),
                },
            )
            .unwrap();
        let snapshot = b.snapshot().unwrap();
        for visit in snapshot.visits {
            assert_eq!(b.visit(visit.id).unwrap(), visit);
        }
        let expected = b.visit(child).unwrap();
        b.connection
            .execute(
                "UPDATE visits SET url='invalid' WHERE id=?1",
                [other.to_string()],
            )
            .unwrap();
        assert_eq!(b.visit(child).unwrap(), expected);
        assert_eq!(
            b.visit(other).unwrap_err().to_string(),
            b.snapshot().unwrap_err().to_string()
        );
        assert_eq!(
            b.visit(VisitId(Ulid::new())).unwrap_err().to_string(),
            "This visit no longer exists."
        );
    }

    #[test]
    fn back_prefers_the_nearest_other_visit_in_the_open_tree() {
        use policy::{back_target, BackEntry, BackFrom, BackTarget};

        let mut b = memory();
        let other_tree = follow(&mut b, "other", NavigationTarget::Root);
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let sibling = follow(&mut b, "repeated", NavigationTarget::ChildOf(root));
        let parent = follow(&mut b, "parent", NavigationTarget::ChildOf(root));
        let shown = follow_child(&mut b, "repeated");
        let entry = |steps, visit| BackEntry {
            steps,
            visit,
            changes_uri: visit == shown,
        };
        let earlier = [
            entry(1, shown),
            entry(3, other_tree),
            entry(5, sibling),
            entry(6, root),
        ];
        let from = |visit, earlier| BackFrom::Shown { visit, earlier };
        let forest = forest_on(&b.connection).unwrap();
        assert_eq!(
            back_target(&forest, from(shown, &earlier)),
            BackTarget::Engine(earlier[2])
        );
        assert_eq!(
            back_target(&forest, from(shown, &earlier[..2])),
            BackTarget::Parent(parent)
        );
        assert_eq!(
            back_target(&forest, from(root, &earlier[1..2])),
            BackTarget::Boundary
        );
        assert_eq!(
            back_target(&forest, from(VisitId(Ulid::new()), &earlier)),
            BackTarget::Boundary
        );

        b.place_tree(TreeId(root), Move::History).unwrap();
        let forest = forest_on(&b.connection).unwrap();
        assert_eq!(
            back_target(&forest, from(shown, &earlier)),
            BackTarget::Boundary
        );
    }

    #[test]
    fn back_at_the_root_picks_the_nearest_entry_that_changes_its_uri() {
        use policy::{back_target, BackEntry, BackFrom, BackTarget};

        let mut b = memory();
        let other_tree = follow(&mut b, "other", NavigationTarget::Root);
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let entry = |steps, visit, changes_uri| BackEntry {
            steps,
            visit,
            changes_uri,
        };
        let earlier = [
            entry(1, root, false),
            entry(2, other_tree, true),
            entry(4, root, true),
            entry(5, root, true),
        ];
        let from = |earlier| BackFrom::Shown {
            visit: root,
            earlier,
        };
        let forest = forest_on(&b.connection).unwrap();
        assert_eq!(
            back_target(&forest, from(&earlier[..2])),
            BackTarget::Boundary
        );
        assert_eq!(
            back_target(&forest, from(&earlier)),
            BackTarget::InPage(earlier[2])
        );

        b.place_tree(TreeId(root), Move::History).unwrap();
        let forest = forest_on(&b.connection).unwrap();
        assert_eq!(back_target(&forest, from(&earlier)), BackTarget::Boundary);
    }

    #[test]
    fn back_from_a_pending_visit_picks_its_parent_even_in_a_closed_tree() {
        use policy::{back_target, BackFrom, BackTarget};

        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let child = follow_child(&mut b, "child");
        b.place_tree(TreeId(root), Move::History).unwrap();
        let forest = forest_on(&b.connection).unwrap();
        assert_eq!(
            back_target(&forest, BackFrom::Pending(child)),
            BackTarget::Parent(root)
        );
        assert_eq!(
            back_target(&forest, BackFrom::Pending(root)),
            BackTarget::Boundary
        );
    }

    #[test]
    fn startup_distinguishes_reload_ancestor_and_tree_landing() {
        use policy::{startup_choice, StartupChoice, StartupPage};

        let mut b = memory();
        let choice = |page, notify_changed| StartupChoice {
            page,
            notify_changed,
        };
        assert_eq!(
            startup_choice(&mut b).unwrap(),
            choice(StartupPage::Reload, false)
        );

        let other = follow(&mut b, "other", NavigationTarget::Root);
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let branch = follow_child(&mut b, "branch");
        let leaf = follow_child(&mut b, "leaf");
        assert_eq!(
            startup_choice(&mut b).unwrap(),
            choice(StartupPage::Reload, false)
        );

        // A saved session can point into a branch put away by another window.
        b.connection
            .execute(
                "UPDATE visits SET branch_settled_at=1 WHERE id=?1",
                [branch.to_string()],
            )
            .unwrap();
        assert_eq!(
            startup_choice(&mut b).unwrap(),
            choice(StartupPage::Show(root), false)
        );
        assert_eq!(b.current_id().unwrap(), Some(leaf));

        assert_eq!(
            b.place_tree(TreeId(root), Move::History).unwrap(),
            Landing::Restore(other)
        );
        assert_eq!(
            startup_choice(&mut b).unwrap(),
            choice(StartupPage::Show(other), true)
        );
        assert_eq!(b.current_id().unwrap(), Some(leaf));

        // Another window has put away the last open tree without landing this window.
        let tx = b.connection.transaction().unwrap();
        places::place_in(&tx, TreeId(other), Move::History, now_ms().unwrap()).unwrap();
        tx.commit().unwrap();
        assert_eq!(
            startup_choice(&mut b).unwrap(),
            choice(StartupPage::Blank, true)
        );
        assert_eq!(b.current_id().unwrap(), None);
    }

    #[test]
    fn the_current_page_stays_in_a_settled_tree_until_the_landing_commits() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let c = follow(&mut b, "c", NavigationTarget::Root);
        b.place_tree(TreeId(c), crate::browser::Move::History)
            .unwrap();
        let request = b.restore(a).unwrap();
        b.started(request.clone()).unwrap();
        assert_eq!(b.snapshot().unwrap().current, Some(c));
        assert!(!b.tree_states().unwrap()[1].spot.place().is_tab());
        b.committed(request).unwrap();
        assert_eq!(b.snapshot().unwrap().current, Some(a));
    }
    #[test]
    fn settling_another_tree_hides_it_and_keeps_every_page_and_the_current_page() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let c = follow(&mut b, "c", NavigationTarget::Root);
        assert_eq!(
            b.place_tree(TreeId(a), crate::browser::Move::History)
                .unwrap(),
            Landing::Unchanged
        );
        assert_eq!(b.snapshot().unwrap().visits.len(), 2);
        assert_eq!(b.snapshot().unwrap().current, Some(c));
        assert!(!b
            .tree_states()
            .unwrap()
            .iter()
            .find(|s| s.root == TreeId(a))
            .unwrap()
            .place()
            .is_tab());
    }

    #[test]
    fn settling_the_current_tree_lands_on_the_open_tree_visited_last_not_created_last() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        follow(&mut b, "b", NavigationTarget::Root);
        let request = b.restore(a).unwrap();
        b.started(request.clone()).unwrap();
        b.committed(request).unwrap();
        let c = follow(&mut b, "c", NavigationTarget::Root);
        assert_eq!(
            b.place_tree(TreeId(c), crate::browser::Move::History)
                .unwrap(),
            Landing::Restore(a)
        );
        assert_eq!(b.snapshot().unwrap().current, Some(c));
    }

    #[test]
    fn a_failed_landing_keeps_the_tree_settled_and_settling_again_retries_it() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let c = follow(&mut b, "c", NavigationTarget::Root);
        assert_eq!(
            b.place_tree(TreeId(c), crate::browser::Move::History)
                .unwrap(),
            Landing::Restore(a)
        );
        let states = b.tree_states().unwrap();
        let request = b.restore(a).unwrap();
        b.started(request.clone()).unwrap();
        b.failed(&request, false);
        assert_eq!(b.snapshot().unwrap().current, Some(c));
        assert_eq!(
            b.place_tree(TreeId(c), crate::browser::Move::History)
                .unwrap(),
            Landing::Restore(a)
        );
        assert_eq!(b.tree_states().unwrap(), states);
    }

    #[test]
    fn settling_the_last_open_tree_clears_the_current_page_and_ignores_its_inflight_load() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let request = b
            .navigate(url("child"), NavigationTarget::ChildOf(a))
            .unwrap();
        b.started(request.clone()).unwrap();
        assert_eq!(
            b.place_tree(TreeId(a), crate::browser::Move::History)
                .unwrap(),
            Landing::Start
        );
        assert!(!b.committed(request).unwrap());
        assert_eq!(b.snapshot().unwrap().current, None);
        assert_eq!(b.snapshot().unwrap().visits.len(), 1);
    }

    #[test]
    fn settling_the_last_open_tree_before_the_landing_commits_clears_the_current_page() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let c = follow(&mut b, "c", NavigationTarget::Root);
        assert_eq!(
            b.place_tree(TreeId(c), crate::browser::Move::History)
                .unwrap(),
            Landing::Restore(a)
        );
        assert_eq!(
            b.place_tree(TreeId(a), crate::browser::Move::History)
                .unwrap(),
            Landing::Start
        );
        assert_eq!(b.snapshot().unwrap().current, None);
        assert_eq!(b.snapshot().unwrap().visits.len(), 2);
    }

    #[test]
    fn a_load_in_flight_in_the_current_tree_cannot_bring_its_tab_back_once_the_landing_is_requested(
    ) {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let c = follow(&mut b, "c", NavigationTarget::Root);
        let request = b
            .navigate(url("child"), NavigationTarget::ChildOf(c))
            .unwrap();
        b.started(request.clone()).unwrap();
        assert_eq!(
            b.place_tree(TreeId(c), crate::browser::Move::History)
                .unwrap(),
            Landing::Restore(a)
        );
        b.restore(a).unwrap();
        assert!(!b.committed(request).unwrap());
        assert!(!b.tree_states().unwrap()[1].spot.place().is_tab());
    }

    #[test]
    fn a_page_already_loading_in_another_tree_arrives_and_brings_its_tab_back() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        follow(&mut b, "c", NavigationTarget::Root);
        let request = b.restore(a).unwrap();
        b.started(request.clone()).unwrap();
        assert_eq!(
            b.place_tree(TreeId(a), crate::browser::Move::History)
                .unwrap(),
            Landing::Unchanged
        );
        assert!(b.committed(request).unwrap());
        assert!(b.tree_states().unwrap()[0].spot.place().is_tab());
    }

    #[test]
    fn restoring_reloading_or_following_a_link_in_a_settled_tree_reopens_it() {
        for action in 0..3 {
            let mut b = memory();
            let a = follow(&mut b, "a", NavigationTarget::Root);
            follow(&mut b, "c", NavigationTarget::Root);
            b.place_tree(TreeId(a), crate::browser::Move::History)
                .unwrap();
            let request = b.restore(a).unwrap();
            b.started(request.clone()).unwrap();
            if action != 0 {
                b.committed(request.clone()).unwrap();
                b.place_tree(TreeId(a), crate::browser::Move::History)
                    .unwrap();
            }
            let request = match action {
                1 => b.reload().unwrap().unwrap(),
                2 => b
                    .navigate(url("child"), NavigationTarget::ChildOf(a))
                    .unwrap(),
                _ => request,
            };
            if action != 0 {
                b.started(request.clone()).unwrap();
            }
            assert!(b.committed(request).unwrap());
            assert!(b.tree_states().unwrap()[0].spot.place().is_tab());
        }
    }

    #[test]
    fn a_planted_tree_never_loaded_is_the_last_choice_for_landing() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        b.add_roots(&[url("planted")]).unwrap();
        let c = follow(&mut b, "c", NavigationTarget::Root);
        assert_eq!(
            b.place_tree(TreeId(c), crate::browser::Move::History)
                .unwrap(),
            Landing::Restore(a)
        );
    }

    #[test]
    fn settling_a_page_that_is_not_a_root_is_refused() {
        let mut b = memory();
        follow(&mut b, "a", NavigationTarget::Root);
        let child = follow_child(&mut b, "child");
        assert!(b
            .place_tree(TreeId(child), crate::browser::Move::History)
            .is_err());
    }

    #[test]
    fn a_renamed_tree_keeps_its_name_until_the_name_is_cleared() {
        let mut b = memory();
        let root = follow(&mut b, "a", NavigationTarget::Root);
        b.title_changed(&url("a"), "First title").unwrap();
        let title = |b: &Browser| {
            let states = b.tree_states().unwrap();
            crate::forest::ForestProjection::from_snapshot(b.snapshot().unwrap(), states)
                .unwrap()
                .trees()[0]
                .title
                .clone()
        };
        assert_eq!(title(&b), "First title");

        b.rename_tree(TreeId(root), "  Trip   to Lisbon ").unwrap();
        assert_eq!(title(&b), "Trip to Lisbon");
        // Neither a new page nor a new title changes a chosen name.
        follow_child(&mut b, "b");
        b.title_changed(&url("b"), "Elsewhere").unwrap();
        assert_eq!(title(&b), "Trip to Lisbon");
        assert_eq!(
            b.tree_target(TreeId(root)).unwrap(),
            b.current_id().unwrap().unwrap()
        );

        b.rename_tree(TreeId(root), &"long ".repeat(40)).unwrap();
        assert_eq!(title(&b).chars().count(), MAX_TREE_NAME);
        b.rename_tree(TreeId(root), "   ").unwrap();
        assert_eq!(title(&b), "First title");

        let child = b.current_id().unwrap().unwrap();
        assert!(b.rename_tree(TreeId(child), "Not a tree").is_err());
    }

    #[test]
    fn added_roots_are_trees_in_order_and_load_when_restored() {
        let mut b = memory();
        let earlier = follow(&mut b, "earlier", NavigationTarget::Root);
        let planted = b.add_roots(&[url("first"), url("last")]).unwrap();
        let (first, last) = (planted[0], planted[1]);
        let roots: Vec<_> = b
            .tree_states()
            .unwrap()
            .iter()
            .map(|t| t.root.root())
            .collect();
        assert_eq!(roots, [earlier, first, last]);
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        assert_eq!(forest.trees().len(), 3);
        assert_eq!(forest.current(), Some(earlier));
        let loading = b.restore(last).unwrap();
        b.started(loading.clone()).unwrap();
        assert!(b.committed(url("last-redirected")).unwrap());
        let snapshot = b.snapshot().unwrap();
        assert_eq!(snapshot.current, Some(last));
        assert_eq!(
            snapshot.current_visit().unwrap().url,
            url("last-redirected")
        );
        assert_eq!(b.tree_states().unwrap().len(), 3);
        assert!(b
            .add_roots(&[url("valid"), Url::parse("file:///etc/passwd").unwrap()])
            .is_err());
        assert_eq!(
            b.tree_states().unwrap().len(),
            3,
            "a refused batch plants nothing"
        );
    }

    fn rows(b: &Browser) -> (i64, i64, i64) {
        b.connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM visits), (SELECT COUNT(*) FROM tree_state),
                        (SELECT COUNT(*) FROM origins)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    }

    fn projected(b: &Browser) -> ForestProjection {
        ForestProjection::from_snapshot(b.snapshot().unwrap(), b.tree_states().unwrap()).unwrap()
    }

    fn ids(planted: &[Planted]) -> Vec<VisitId> {
        planted.iter().map(|page| page.id).collect()
    }

    #[test]
    fn planted_trees_are_tabs_at_the_end_kept_for_later_and_not_shown() {
        let mut b = memory();
        let earlier = follow(&mut b, "earlier", NavigationTarget::Root);
        let planted = b
            .plant(None, &[url("first"), url("last"), url("first")])
            .unwrap();
        assert!(planted.iter().all(|page| page.new));
        let planted = ids(&planted);
        assert_eq!(
            tab_roots(&b),
            [earlier, planted[0], planted[1], planted[2]].map(TreeId)
        );
        let forest = projected(&b);
        assert_eq!(forest.current(), Some(earlier));
        assert!(b.navigation.pending_ticket().is_none());
        for &root in &planted {
            let visit = forest.visit(root).unwrap();
            assert_eq!(visit.state, VisitState::Opened);
            assert_eq!(
                visit.seat,
                Some(SeatMark {
                    seat: Seat::Pinned,
                    since: visit.opened_at.unwrap(),
                })
            );
            assert!(matches!(
                forest.dot(root),
                Some(crate::forest::Dot::Kept { .. })
            ));
            let tree = forest.tree(TreeId(root)).unwrap();
            assert_eq!((tree.page_count, tree.dot_count), (1, 1));
            assert_eq!(tree.last_visit, root);
        }
        let loading = b.restore(planted[1]).unwrap();
        b.started(loading.clone()).unwrap();
        assert!(b.committed(loading).unwrap());
        let forest = projected(&b);
        assert_eq!(forest.current(), Some(planted[1]));
        assert_eq!(
            forest.standing(planted[1]),
            Some(Standing::Pinned),
            "arriving at a pinned planted root preserves Pinned standing"
        );
        assert!(forest.dot(planted[0]).is_some());
    }

    #[test]
    fn a_page_planted_under_a_page_waits_as_a_middle_clicked_link_does() {
        let mut b = memory();
        let parent = follow(&mut b, "parent", NavigationTarget::Root);
        let clicked = b
            .queue_link(
                parent,
                url("clicked"),
                SourceContext {
                    page_url: url("parent"),
                    citation_url: None,
                    link_text: String::new(),
                    excerpt: String::new(),
                },
            )
            .unwrap();
        let planted = b.plant(Some(parent), &[url("planted")]).unwrap();
        assert_eq!(planted.len(), 1);
        assert!(planted[0].new);
        let (clicked, planted) = (b.visit(clicked).unwrap(), b.visit(planted[0].id).unwrap());
        assert_eq!(planted.url, url("planted"));
        assert_eq!(
            Visit {
                id: clicked.id,
                url: clicked.url.clone(),
                created_at: clicked.created_at,
                ..planted.clone()
            },
            clicked
        );
        assert_eq!(planted.state, VisitState::Queued);
        let forest = projected(&b);
        assert!(forest.is_waiting(planted.id));
        assert!(forest.source_parent_matches(planted.id));
        assert_eq!(forest.current(), Some(parent));
        assert!(b.navigation.pending_ticket().is_none());
    }

    #[test]
    fn planting_an_address_again_under_a_page_gives_the_same_page_back() {
        let mut b = memory();
        let parent = follow(&mut b, "parent", NavigationTarget::Root);
        let first = b
            .plant(Some(parent), &[url("a"), url("b"), url("a")])
            .unwrap();
        assert_eq!(
            first.iter().map(|page| page.new).collect::<Vec<_>>(),
            [true, true, false]
        );
        assert_eq!(first[0].id, first[2].id);
        let before = rows(&b);
        let again = b.plant(Some(parent), &[url("b"), url("a")]).unwrap();
        assert_eq!(
            again,
            [first[1], first[0]].map(|page| Planted {
                id: page.id,
                new: false
            })
        );
        assert_eq!(rows(&b), before, "a command sent again adds nothing");

        let read = follow_child(&mut b, "read");
        assert_eq!(parent, b.visit(read).unwrap().parent.unwrap());
        assert_eq!(
            b.plant(Some(parent), &[url("read")]).unwrap(),
            [Planted {
                id: read,
                new: false
            }],
            "a page already read under it is given back too"
        );
        let elsewhere = b.plant(Some(read), &[url("a")]).unwrap();
        assert!(elsewhere[0].new, "the same address under another page");
        b.dismiss(first[0].id).unwrap();
        let replanted = b.plant(Some(parent), &[url("a")]).unwrap();
        assert!(replanted[0].new, "a dismissed page is not drawn");
        assert_ne!(replanted[0].id, first[0].id);
    }

    #[test]
    fn plant_refuses_a_page_nothing_can_wait_under_and_stores_nothing() {
        let mut b = memory();
        let old = follow(&mut b, "old", NavigationTarget::Root);
        let away = follow(&mut b, "away", NavigationTarget::Root);
        let kept = follow(&mut b, "kept", NavigationTarget::Root);
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let closed = follow_child(&mut b, "closed");
        let under = follow_child(&mut b, "under");
        let shown = follow(&mut b, "shown", NavigationTarget::ChildOf(root));
        let waiting = b.plant(Some(shown), &[url("waiting")]).unwrap()[0].id;
        let dismissed = b.plant(Some(shown), &[url("dismissed")]).unwrap()[0].id;
        b.dismiss(dismissed).unwrap();
        b.put_away_branches(&[closed]).unwrap();
        b.place_tree(TreeId(old), Move::History).unwrap();
        b.place_tree(TreeId(kept), Move::Shelf(Slot::First))
            .unwrap();
        b.connection
            .execute(
                "UPDATE tree_state SET holder=?2, place='elsewhere', position=NULL, pinned=0 WHERE root_id=?1",
                params![away.to_string(), DeviceId(Ulid::new()).to_string()],
            )
            .unwrap();
        let unknown = VisitId(Ulid::new());
        let before = rows(&b);
        let state = (b.snapshot().unwrap(), b.tree_states().unwrap());
        for (page, sentence) in [
            (unknown, format!("Canopy has no page {unknown}.")),
            (
                old,
                format!("Page {old} is in a tree in History, so nothing can wait under it."),
            ),
            (
                away,
                format!(
                    "Page {away} is in a tree open on another device, so nothing can wait under it."
                ),
            ),
            (
                closed,
                format!("Page {closed} is in a closed branch, so nothing can wait under it."),
            ),
            (
                under,
                format!("Page {under} is in a closed branch, so nothing can wait under it."),
            ),
            (
                dismissed,
                format!(
                    "Page {dismissed} is a waiting page that was dismissed, so nothing can wait under it."
                ),
            ),
            (
                waiting,
                format!(
                    "Page {waiting} is still waiting to be read, so open pages under its parent {shown}."
                ),
            ),
        ] {
            let error = b.plant(Some(page), &[url("source")]).unwrap_err();
            assert_eq!(error.to_string(), sentence);
        }
        assert_eq!(rows(&b), before);
        assert!(state == (b.snapshot().unwrap(), b.tree_states().unwrap()));

        let saved = b.plant(Some(kept), &[url("source")]).unwrap();
        assert!(saved[0].new, "a tree saved for later takes waiting pages");
        assert!(matches!(
            projected(&b).tree(TreeId(kept)).unwrap().place,
            Place::Shelf { .. }
        ));
    }

    #[test]
    fn plant_stores_every_address_or_none() {
        let mut b = memory();
        let parent = follow(&mut b, "parent", NavigationTarget::Root);
        let before = rows(&b);
        let local = Url::parse("file:///etc/passwd").unwrap();
        for under in [None, Some(parent)] {
            assert_eq!(
                b.plant(under, &[url("valid"), local.clone()])
                    .unwrap_err()
                    .to_string(),
                "Only HTTP and HTTPS addresses are supported."
            );
            assert_eq!(rows(&b), before);
            assert_eq!(b.plant(under, &[]).unwrap(), []);
        }
        assert_eq!(rows(&b), before);
    }

    #[test]
    fn returning_then_following_keeps_both_children() {
        let mut browser = memory();
        let a = follow(&mut browser, "a", NavigationTarget::Root);
        let b = follow_child(&mut browser, "b");
        let load = browser.restore(a).unwrap();
        browser.started(load.clone()).unwrap();
        browser.committed(load).unwrap();
        let c = follow_child(&mut browser, "c");
        let snapshot = browser.snapshot().unwrap();
        assert_eq!(snapshot.visits.len(), 3);
        assert_eq!(snapshot.current, Some(c));
        assert_eq!(
            snapshot
                .visits
                .iter()
                .filter(|v| v.parent == Some(a))
                .map(|v| v.id)
                .collect::<Vec<_>>(),
            vec![b, c]
        );
        assert_eq!(
            snapshot
                .breadcrumb()
                .iter()
                .map(|v| v.id)
                .collect::<Vec<_>>(),
            vec![a, c]
        );
    }

    #[test]
    fn same_url_in_another_context_is_a_new_visit() {
        let mut browser = memory();
        let a = follow(&mut browser, "same", NavigationTarget::Root);
        let b = follow_child(&mut browser, "same");
        assert_ne!(a, b);
        assert_eq!(browser.snapshot().unwrap().visits[1].parent, Some(a));
    }

    #[test]
    fn reload_redirect_and_duplicate_commits_do_not_grow_the_tree() {
        let mut browser = memory();
        let a = follow(&mut browser, "a", NavigationTarget::Root);
        let request = browser.reload().unwrap().unwrap();
        browser.started(request).unwrap();
        browser.redirected(url("final"));
        browser.committed(url("final")).unwrap();
        assert!(!browser.committed(url("final")).unwrap());
        let snapshot = browser.snapshot().unwrap();
        assert_eq!(snapshot.visits.len(), 1);
        assert_eq!(snapshot.current, Some(a));
        assert_eq!(snapshot.visits[0].url, url("final"));
    }

    fn events(browser: &Browser) -> Vec<(VisitId, Option<VisitId>, String)> {
        let mut statement = browser
            .connection
            .prepare("SELECT visit_id, from_visit_id, kind FROM visit_events ORDER BY id")
            .unwrap();
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?.parse().unwrap(),
                    row.get::<_, Option<String>>(1)?
                        .map(|id| id.parse().unwrap()),
                    row.get(2)?,
                ))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn page_navigation_returns_to_the_nearest_matching_ancestor() {
        let mut browser = memory();
        let root = follow(&mut browser, "same#root", NavigationTarget::Root);
        let nearer = follow_child(&mut browser, "same#nearer");
        let child = follow_child(&mut browser, "child");
        browser.started(url("redirect")).unwrap();
        browser.redirected(url("same#landed"));
        assert!(browser.committed(url("same#landed")).unwrap());

        let snapshot = browser.snapshot().unwrap();
        assert_eq!(snapshot.current, Some(nearer));
        assert_eq!(snapshot.visits.len(), 3);
        assert_eq!(browser.visit(root).unwrap().url, url("same#root"));
        assert_eq!(browser.visit(nearer).unwrap().parent, Some(root));
        assert_eq!(browser.visit(child).unwrap().parent, Some(nearer));
        assert_eq!(
            events(&browser).last(),
            Some(&(nearer, Some(child), "return".into()))
        );
    }

    #[test]
    fn page_navigation_to_the_current_resource_records_a_reload() {
        let mut browser = memory();
        let root = follow(&mut browser, "same", NavigationTarget::Root);
        let child = follow_child(&mut browser, "same#child");
        browser.started(url("same")).unwrap();
        assert!(browser.committed(url("same")).unwrap());

        let snapshot = browser.snapshot().unwrap();
        assert_eq!(snapshot.current, Some(child));
        assert_eq!(snapshot.visits.len(), 2);
        assert_eq!(browser.visit(child).unwrap().parent, Some(root));
        assert_eq!(
            events(&browser).last(),
            Some(&(child, Some(child), "reload".into()))
        );
    }

    #[test]
    fn typed_ancestor_address_creates_a_child() {
        let mut browser = memory();
        let root = follow(&mut browser, "root", NavigationTarget::Root);
        let child = follow_child(&mut browser, "child");
        let typed = follow_child(&mut browser, "root");

        assert_ne!(typed, root);
        assert_eq!(browser.visit(typed).unwrap().parent, Some(child));
        assert_eq!(
            events(&browser).last(),
            Some(&(typed, Some(child), "new".into()))
        );
    }

    #[test]
    fn hidden_root_gets_a_tab_without_becoming_selected() {
        let mut b = memory();
        let shown = follow(&mut b, "shown", NavigationTarget::Root);
        let arrivals = events(&b);

        let mut hidden = Navigation::default();
        let ticket = hidden.native_request(url("hidden"));
        hidden.started(ticket);
        assert!(b
            .commit_load(&mut hidden, ticket, url("hidden"), Visibility::Hidden)
            .unwrap());
        let document = hidden.current.as_ref().unwrap();
        let root = document.visit;

        let forest = b.forest(ForestScope::All).unwrap();
        let tab = forest.tree(TreeId(root)).unwrap();
        assert_eq!(tab.last_visit, root);
        assert!(tab.place.is_tab());
        assert_eq!(forest.current(), Some(shown));
        assert_eq!(events(&b), arrivals);
    }

    #[test]
    fn hidden_navigation_to_an_ancestor_creates_a_child() {
        let mut browser = memory();
        let root = follow(&mut browser, "root", NavigationTarget::Root);
        let child = follow_child(&mut browser, "child");
        let arrivals = events(&browser);
        let ticket = browser.navigation.native_request(url("root"));
        browser.navigation.started(ticket);
        assert!(browser
            .browser
            .commit_load(
                &mut browser.navigation,
                ticket,
                url("root"),
                Visibility::Hidden
            )
            .unwrap());

        let document = browser.navigation.current.as_ref().unwrap();
        assert_ne!(document.visit, root);
        assert_eq!(browser.visit(document.visit).unwrap().parent, Some(child));
        assert_eq!(browser.current_id().unwrap(), Some(child));
        assert_eq!(events(&browser), arrivals);
    }

    #[test]
    fn page_navigation_to_an_off_path_address_creates_a_child() {
        let mut browser = memory();
        let root = follow(&mut browser, "root", NavigationTarget::Root);
        let sibling = follow_child(&mut browser, "same");
        let other_tree = follow(&mut browser, "same", NavigationTarget::Root);
        let child = follow(&mut browser, "child", NavigationTarget::ChildOf(root));
        browser.started(url("same")).unwrap();
        assert!(browser.committed(url("same")).unwrap());

        let landed = browser.current_id().unwrap().unwrap();
        assert_ne!(landed, sibling);
        assert_ne!(landed, other_tree);
        assert_eq!(browser.visit(landed).unwrap().parent, Some(child));
    }

    #[test]
    fn form_post_to_an_ancestor_creates_a_child() {
        let mut browser = memory();
        let root = follow(&mut browser, "root", NavigationTarget::Root);
        let child = follow_child(&mut browser, "form");
        let ticket = browser.navigation.native_request(url("submit"));
        browser.navigation.started(ticket);
        browser.navigation.mark_form_post(ticket);
        browser.redirected(url("root"));
        assert!(browser.committed(url("root")).unwrap());

        let result = browser.current_id().unwrap().unwrap();
        assert_ne!(result, root);
        assert_eq!(browser.visit(result).unwrap().parent, Some(child));
        assert_eq!(
            events(&browser).last(),
            Some(&(result, Some(child), "new".into()))
        );
    }

    #[test]
    fn every_arrival_on_a_page_is_logged_with_the_page_before_it() {
        let mut browser = memory();
        let a = follow(&mut browser, "a", NavigationTarget::Root);
        let b = follow_child(&mut browser, "b");
        let back = browser.back().unwrap().unwrap();
        browser.started(back.clone()).unwrap();
        assert!(browser.committed(back.clone()).unwrap());
        assert!(!browser.committed(back).unwrap());
        let reload = browser.reload().unwrap().unwrap();
        browser.started(reload.clone()).unwrap();
        browser.committed(reload).unwrap();
        let other = follow(&mut browser, "other", NavigationTarget::Root);
        let failed = browser.restore(b).unwrap();
        browser.started(failed.clone()).unwrap();
        browser.failed(&failed, false);
        let event = |visit, from, kind: &str| (visit, from, kind.to_owned());
        assert_eq!(
            events(&browser),
            [
                event(a, None, "new"),
                event(b, Some(a), "new"),
                event(a, Some(b), "return"),
                event(a, Some(a), "reload"),
                event(other, Some(a), "new"),
            ]
        );
    }

    #[test]
    fn failed_and_cancelled_navigation_preserve_committed_state() {
        let mut browser = memory();
        let a = follow(&mut browser, "a", NavigationTarget::Root);
        browser
            .navigate(url("bad"), NavigationTarget::ChildOf(a))
            .unwrap();
        browser.started(url("bad")).unwrap();
        browser.failed(&url("bad"), false);
        assert!(!browser.committed(url("bad")).unwrap());
        browser
            .navigate(url("new"), NavigationTarget::ChildOf(a))
            .unwrap();
        browser.failed(&url("bad"), true);
        browser.started(url("new")).unwrap();
        browser.committed(url("new")).unwrap();
        let snapshot = browser.snapshot().unwrap();
        assert_eq!(snapshot.visits.len(), 2);
        assert_eq!(snapshot.visits[1].parent, Some(a));
    }

    #[test]
    fn reopen_restores_cursor_titles_roots_and_search() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("forest.sqlite3");
        let expected = {
            let mut browser = TestBrowser::open(&db).unwrap();
            follow(&mut browser, "a", NavigationTarget::Root);
            browser
                .title_changed(&url("a"), "Rust documentation")
                .unwrap();
            follow(&mut browser, "b", NavigationTarget::Root);
            browser
                .title_changed(&url("b"), "A café page at 100%")
                .unwrap();
            assert_eq!(browser.search("Rust").unwrap().len(), 1);
            assert_eq!(browser.search("%").unwrap().len(), 1);
            assert!(browser
                .snapshot()
                .unwrap()
                .visits
                .iter()
                .all(|v| v.parent.is_none()));
            browser.snapshot().unwrap()
        };
        let browser = TestBrowser::open(&db).unwrap();
        assert_eq!(browser.snapshot().unwrap(), expected);
    }

    #[test]
    fn scroll_positions_survive_reopening_and_only_restores_report_a_target() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("forest.sqlite3");
        let (a, b) = {
            let mut browser = TestBrowser::open(&db).unwrap();
            let a = follow(&mut browser, "a", NavigationTarget::Root);
            let b = follow(&mut browser, "b", NavigationTarget::ChildOf(a));
            assert_eq!(browser.scroll(a).unwrap(), None);
            browser.set_scroll(a, 1800).unwrap();
            browser.set_scroll(b, 0).unwrap();
            (a, b)
        };
        let mut browser = TestBrowser::open(&db).unwrap();
        assert_eq!(browser.scroll(a).unwrap(), Some(1800));
        assert_eq!(browser.scroll(b).unwrap(), Some(0));

        assert_eq!(browser.requested_restore(), None);
        browser
            .navigate(url("c"), NavigationTarget::ChildOf(b))
            .unwrap();
        assert_eq!(browser.requested_restore(), None);
        let target = browser.back().unwrap().unwrap();
        assert_eq!(browser.requested_restore(), Some(a));
        browser.started(target).unwrap();
        assert_eq!(browser.requested_restore(), None);
    }

    #[test]
    fn late_title_does_not_rename_a_different_page() {
        let mut browser = memory();
        follow(&mut browser, "a", NavigationTarget::Root);
        follow_child(&mut browser, "b");
        browser.title_changed(&url("a"), "Old title").unwrap();
        assert!(browser
            .snapshot()
            .unwrap()
            .visits
            .iter()
            .all(|v| v.title.is_empty()));
    }

    fn source(comment: &str) -> SourceContext {
        SourceContext {
            page_url: url("thread"),
            citation_url: Some(url(&format!("thread#{comment}"))),
            link_text: format!("Article from {comment}"),
            excerpt: format!("The source comment {comment} mentions a useful article."),
        }
    }

    fn payload(document: &str, text: &str, kind: CaptureKind) -> CapturePayload {
        CapturePayload {
            document_url: url(document),
            citation_url: None,
            title: "A saved article".into(),
            text: text.into(),
            kind,
        }
    }

    #[test]
    fn continue_leads_with_the_latest_trail_and_caps_the_list_at_three() {
        let mut b = memory();
        for i in 0..4 {
            let root = follow(&mut b, &format!("old-{i}"), NavigationTarget::Root);
            b.set_tree_note(TreeId(root), "Revisit").unwrap();
        }
        follow(&mut b, "latest", NavigationTarget::Root);
        let page = follow_child(&mut b, "article");
        b.connection
            .execute(
                "UPDATE visit_events SET at=1 WHERE visit_id<>?1",
                [page.to_string()],
            )
            .unwrap();
        let forest = b.forest(ForestScope::All).unwrap();
        let cards = crate::views::continuations(&forest, &Default::default(), 0);
        assert_eq!(cards.len(), 3);
        assert_eq!(cards[0].resume.id, page);
        assert!(cards[1..].iter().all(|c| c.note.is_some()));
    }

    #[test]
    fn continue_preview_keeps_the_fork_and_waiting_count_honest() {
        let mut b = memory();
        let previews = |b: &TestBrowser| {
            let forest = b.forest(ForestScope::All).unwrap();
            crate::views::continuations(&forest, &Default::default(), 0)
        };
        let root = follow(&mut b, "thread", NavigationTarget::Root);
        assert!(previews(&b).is_empty());
        let link = b.queue_link(root, url("article"), source("42")).unwrap();
        let first = previews(&b).pop().unwrap();
        assert_eq!(first.resume.id, root);
        assert_eq!(first.related[0].id, link);
        assert_eq!(first.excerpt, Some(source("42").excerpt));
        let branch = follow(&mut b, "branch", NavigationTarget::Branch(TreeId(root)));
        let second = previews(&b).pop().unwrap();
        assert!(second.source.is_none() && second.excerpt.is_none());
        assert_eq!(second.resume.id, branch);
        assert!(second.related.is_empty());
        assert_eq!(second.other[0].id, link);
        for i in 0..3 {
            b.queue_link(root, url(&format!("extra{i}")), source("42"))
                .unwrap();
        }
        let more = previews(&b).pop().unwrap();
        assert_eq!(more.waiting, 4);
        assert_eq!(more.other.len(), 2);
        b.place_tree(TreeId(root), Move::History).unwrap();
        assert!(previews(&b).is_empty());
    }

    #[test]
    fn upgrade_from_22_recovers_synced_notes_and_records_edits() {
        let mut b = memory();
        let tree = TreeId(follow(&mut b, "thread", NavigationTarget::Root));
        b.set_tree_note(tree, "A note from another device").unwrap();
        // Simulate v22 with an unrecognized note register already in its ledger.
        let mut db = b.browser.connection;
        let tx = db.transaction().unwrap();
        ledger::reinstall_triggers_for_version(&tx, 22).unwrap();
        tx.execute_batch("ALTER TABLE tree_state DROP COLUMN note; PRAGMA user_version=22;")
            .unwrap();
        tx.commit().unwrap();
        let mut upgraded = Browser::with_connection(db).unwrap();
        assert_eq!(
            upgraded.tree_states().unwrap()[0].note.as_deref(),
            Some("A note from another device")
        );
        upgraded.set_tree_note(tree, &"é".repeat(165)).unwrap();
        let value: String = upgraded
            .connection
            .query_row(
                "SELECT json_extract(value, '$') FROM sync_ledger WHERE field='note'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value, "é".repeat(160));
    }

    #[test]
    fn later_uses_the_offering_document_and_rejects_stale_offers() {
        let mut b = memory();
        let parent = follow(&mut b, "parent", NavigationTarget::Root);
        let mut offering = std::mem::take(&mut b.navigation);
        let shown = follow(&mut b, "shown", NavigationTarget::Root);
        let old = offering.current.clone().unwrap();
        let source_url = url("parent#part");
        offering.same_document(source_url.clone());
        let document = offering.current.clone().unwrap();
        let child = b
            .queue_from_document(&offering, &document, url("later"), "Link text")
            .unwrap()
            .unwrap();

        let queued = b.visit(child).unwrap();
        assert_eq!(queued.parent, Some(parent));
        assert_eq!(queued.state, VisitState::Queued);
        assert_eq!(queued.title, "Link text");
        assert_eq!(queued.source.unwrap().page_url, source_url);
        assert_eq!(b.current_id().unwrap(), Some(shown));

        let before = b.snapshot().unwrap();
        assert_eq!(
            b.queue_from_document(&offering, &old, url("stale"), "")
                .unwrap(),
            None
        );
        let other_navigation = Navigation::default();
        assert_eq!(
            b.queue_from_document(&other_navigation, &document, url("stale"), "")
                .unwrap(),
            None
        );
        offering.native_request(url("new-load"));
        assert_eq!(
            b.queue_from_document(&offering, &document, url("stale"), "")
                .unwrap(),
            None
        );
        assert_eq!(b.snapshot().unwrap(), before);
    }

    #[test]
    fn queueing_keeps_cursor_and_pending_navigation() {
        let mut browser = memory();
        let parent = follow(&mut browser, "thread", NavigationTarget::Root);
        browser
            .navigate(url("other-root"), NavigationTarget::Root)
            .unwrap();
        let children: Vec<_> = (0..3)
            .map(|i| {
                browser
                    .queue_link(parent, url(&format!("article-{i}")), source("comment-one"))
                    .unwrap()
            })
            .collect();
        let snapshot = browser.snapshot().unwrap();
        assert_eq!(snapshot.current, Some(parent));
        assert_eq!(snapshot.visits.len(), 4);
        for child in children {
            let visit = browser.visit(child).unwrap();
            assert_eq!(visit.parent, Some(parent));
            assert_eq!(visit.state, VisitState::Queued);
            assert!(visit.opened_at.is_none());
            assert_eq!(visit.source, Some(source("comment-one")));
        }
        browser.started(url("other-root")).unwrap();
        browser.committed(url("other-root")).unwrap();
        assert!(browser
            .snapshot()
            .unwrap()
            .current_visit()
            .unwrap()
            .parent
            .is_none());
    }

    #[test]
    fn identical_destinations_from_different_comments_remain_distinct() {
        let mut browser = memory();
        let parent = follow(&mut browser, "thread", NavigationTarget::Root);
        let first = browser
            .queue_link(parent, url("article"), source("one"))
            .unwrap();
        let second = browser
            .queue_link(parent, url("article"), source("two"))
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(browser.visit(first).unwrap().source, Some(source("one")));
        assert_eq!(browser.visit(second).unwrap().source, Some(source("two")));
    }

    #[test]
    fn failed_queued_activation_preserves_queue_then_redirect_opens_same_row() {
        let mut browser = memory();
        let parent = follow(&mut browser, "thread", NavigationTarget::Root);
        let queued = browser
            .queue_link(parent, url("article"), source("one"))
            .unwrap();
        let request = browser.restore(queued).unwrap();
        browser.started(request.clone()).unwrap();
        browser.failed(&request, false);
        assert_eq!(browser.snapshot().unwrap().current, Some(parent));
        assert_eq!(browser.visit(queued).unwrap().state, VisitState::Queued);
        assert!(!browser.committed(request.clone()).unwrap());
        browser.restore(queued).unwrap();
        browser.started(request).unwrap();
        browser.redirected(url("final-article"));
        browser.committed(url("final-article")).unwrap();
        let visit = browser.visit(queued).unwrap();
        assert_eq!(browser.snapshot().unwrap().visits.len(), 2);
        assert_eq!(browser.snapshot().unwrap().current, Some(queued));
        assert_eq!(visit.url, url("final-article"));
        assert_eq!(visit.state, VisitState::Opened);
        assert_eq!(visit.source, Some(source("one")));
    }

    #[test]
    fn migration_18_adds_empty_dots_to_existing_visits() -> Result<()> {
        let mut browser = memory();
        let root = follow(&mut browser, "root", NavigationTarget::Root);
        browser.queue_link(root, url("queued"), source("queued"))?;
        let mut before = browser.snapshot()?;
        for visit in &mut before.visits {
            if visit.id == root {
                visit.seat = Some(SeatMark {
                    seat: Seat::Active,
                    since: visit.opened_at.unwrap(),
                });
            }
        }
        let db = browser.browser.connection;
        places::legacy_18(&db);
        db.execute_batch("ALTER TABLE visits DROP COLUMN later_at; PRAGMA user_version=17;")?;

        let mut browser = Browser::with_connection(db)?;
        assert_eq!(browser.snapshot()?, before);
        assert_eq!(
            browser
                .connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
            24
        );
        browser.set_later(root, true)?;
        assert_eq!(
            browser.visit(root)?.seat.map(|mark| mark.seat),
            Some(Seat::Pinned)
        );
        Ok(())
    }

    #[test]
    fn session_pin_unpin_archive_and_navigation_transitions() -> Result<()> {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let tree = TreeId(root);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(root),
            Some(Standing::Active)
        );

        // Advancing to a child archives the Active parent and seats the child Active.
        let child = follow_child(&mut b, "child");
        assert_eq!(b.visit(root)?.seat, None);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(root),
            Some(Standing::Archived)
        );
        assert_eq!(
            b.forest(ForestScope::All)?.standing(child),
            Some(Standing::Active)
        );

        // Silent Back from child with no busy children archives child and seats root Active.
        let back_url = b.back()?.unwrap();
        b.started(back_url.clone())?;
        assert!(b.committed(back_url)?);
        assert_eq!(b.visit(child)?.seat, None);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(root),
            Some(Standing::Active)
        );

        // Forward_to advances back to child, archiving root again.
        let fwd_url = b.forward_to(child)?;
        b.started(fwd_url.clone())?;
        assert!(b.committed(fwd_url)?);
        assert_eq!(b.visit(root)?.seat, None);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(child),
            Some(Standing::Active)
        );

        // Back while playing keeps child Active.
        let back_url = b.back_with_sound(Sound::Playing)?.unwrap();
        b.started(back_url.clone())?;
        assert!(b.committed(back_url)?);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(child),
            Some(Standing::Active)
        );
        assert_eq!(
            b.forest(ForestScope::All)?.standing(root),
            Some(Standing::Active)
        );

        // Silent Back from a page with a waiting child keeps it Active (busy_children).
        let queued = b.queue_link(child, url("queued"), source("queued"))?;
        let restore_child = b.restore(child)?;
        b.started(restore_child.clone())?;
        assert!(b.committed(restore_child)?);
        let back_url = b.back_with_sound(Sound::Silent)?.unwrap();
        b.started(back_url.clone())?;
        assert!(b.committed(back_url)?);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(child),
            Some(Standing::Active)
        );

        // Pinning an unread page preserves opened_at = None and never switches current_id.
        let pin_queued = b.session(SessionVerb::Pin(PageInTree { tree, page: queued }))?;
        assert!(pin_queued.changed);
        assert_eq!(pin_queued.landing, Landing::Unchanged);
        assert_eq!(b.current_id()?, Some(root));
        let queued_visit = b.visit(queued)?;
        assert_eq!(queued_visit.state, VisitState::Queued);
        assert_eq!(queued_visit.seat.map(|m| m.seat), Some(Seat::Pinned));
        // Pinning again is idempotent.
        assert!(
            !b.session(SessionVerb::Pin(PageInTree { tree, page: queued }))?
                .changed
        );

        // Unpinning an unread pinned page returns it to Waiting.
        let unpin_queued = b.session(SessionVerb::Unpin(PageInTree { tree, page: queued }))?;
        assert!(unpin_queued.changed);
        assert_eq!(b.visit(queued)?.seat, None);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(queued),
            Some(Standing::Waiting)
        );
        // Unpinning again is idempotent.
        assert!(
            !b.session(SessionVerb::Unpin(PageInTree { tree, page: queued }))?
                .changed
        );

        // Pin survives reload and return, and follow_link from Pinned returns LinkPlan::Beside
        // even when targeting an ancestor URL.
        assert!(
            b.session(SessionVerb::Pin(PageInTree { tree, page: child }))?
                .changed
        );
        let load_child = b.restore(child)?;
        b.started(load_child.clone())?;
        assert!(b.committed(load_child)?);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(child),
            Some(Standing::Pinned)
        );
        let reload_url = b.reload()?.unwrap();
        b.started(reload_url.clone())?;
        assert!(b.committed(reload_url)?);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(child),
            Some(Standing::Pinned)
        );
        let beside_plan = b.follow_link(child, url("root"), source("child"))?;
        let LinkPlan::Beside(beside_child) = beside_plan else {
            panic!("expected LinkPlan::Beside from pinned parent");
        };
        assert_ne!(beside_child, root, "pinned fork bypasses ancestor dedupe");
        assert_eq!(b.visit(beside_child)?.parent, Some(child));
        assert_eq!(b.visit(beside_child)?.state, VisitState::Queued);
        assert_eq!(b.current_id()?, Some(child));

        // Stale tree id is refused cleanly.
        let other_root = follow(&mut b, "other", NavigationTarget::Root);
        let stale = b.session(SessionVerb::Pin(PageInTree {
            tree: TreeId(other_root),
            page: child,
        }))?;
        assert_eq!(
            stale,
            SessionOutcome {
                changed: false,
                landing: Landing::Unchanged,
                receipt: None,
            }
        );

        // Archiving a page clears its seat and never touches descendants.
        let archive_child = b.session(SessionVerb::Archive(PageInTree { tree, page: child }))?;
        assert!(archive_child.changed);
        assert_eq!(b.visit(child)?.seat, None);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(queued),
            Some(Standing::Waiting),
            "archiving parent must not dismiss waiting descendant"
        );

        // Archiving a waiting page dismisses it without touching anything else.
        let archive_queued = b.session(SessionVerb::Archive(PageInTree { tree, page: queued }))?;
        assert!(archive_queued.changed);
        assert!(b.visit(queued)?.dismissed_at.is_some());
        assert!(
            !b.session(SessionVerb::Archive(PageInTree { tree, page: queued }))?
                .changed
        );

        // Archiving the sole root of the current open tree settles it to History and lands on
        // the other open tab.
        let archive_other = b.session(SessionVerb::Archive(PageInTree {
            tree: TreeId(other_root),
            page: other_root,
        }))?;
        assert!(archive_other.changed);
        assert!(matches!(archive_other.landing, Landing::Restore(_)));
        assert!(matches!(
            b.forest(ForestScope::All)?
                .tree(TreeId(other_root))
                .unwrap()
                .place,
            Place::History { .. }
        ));

        // Failed / cancelled / stale loads never mutate seats.
        let restore_root = b.restore(root)?;
        b.started(restore_root.clone())?;
        assert!(b.committed(restore_root)?);
        let before_seat = b.visit(root)?.seat;
        let stale_url = b.navigate(url("aborted"), NavigationTarget::ChildOf(root))?;
        let stale_ticket = b.navigation.pending_ticket().unwrap();
        b.navigation.started(stale_ticket);
        b.navigation.failed(stale_ticket);
        assert!(!b.browser.commit_load(
            &mut b.navigation,
            stale_ticket,
            stale_url,
            Visibility::Selected,
        )?);
        assert_eq!(b.visit(root)?.seat, before_seat);
        Ok(())
    }

    #[test]
    fn undo_archive_restores_pinned_active_waiting_and_is_idempotent() -> Result<()> {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let child = follow_child(&mut b, "child");
        let queued = b.queue_link(child, url("waiting"), source("waiting"))?;
        let tree = TreeId(root);

        b.session(SessionVerb::Pin(PageInTree { tree, page: root }))?;
        let pin_mark = b.visit(root)?.seat.expect("root pinned");
        assert_eq!(pin_mark.seat, Seat::Pinned);
        let active_mark = b.visit(child)?.seat.expect("child active");
        assert_eq!(active_mark.seat, Seat::Active);

        let archived_pin = b.session(SessionVerb::Archive(PageInTree { tree, page: root }))?;
        let pin_receipt = archived_pin.receipt.expect("pin archive receipt");
        assert_eq!(pin_receipt.page(), root);
        assert_eq!(pin_receipt.tree(), tree);
        assert!(!pin_receipt.tree_put_away());
        assert_eq!(b.visit(root)?.seat, None);

        assert_eq!(b.undo_archive(&pin_receipt)?, Landing::Unchanged);
        assert_eq!(b.visit(root)?.seat, Some(pin_mark));
        assert_eq!(
            b.undo_archive(&pin_receipt)?,
            Landing::Unchanged,
            "second undo_archive call must be an idempotent no-op"
        );
        assert_eq!(b.visit(root)?.seat, Some(pin_mark));

        let archived_active = b.session(SessionVerb::Archive(PageInTree { tree, page: child }))?;
        let active_receipt = archived_active.receipt.expect("active archive receipt");
        assert_eq!(archived_active.landing, Landing::Restore(root));
        assert_eq!(b.visit(child)?.seat, None);
        assert_eq!(
            b.forest(ForestScope::All)?.tree(tree).unwrap().last_visit,
            root
        );

        assert_eq!(b.undo_archive(&active_receipt)?, Landing::Restore(child));
        assert_eq!(b.visit(child)?.seat, Some(active_mark));
        assert_eq!(
            b.forest(ForestScope::All)?.tree(tree).unwrap().last_visit,
            child
        );
        assert_eq!(b.undo_archive(&active_receipt)?, Landing::Unchanged);

        let archived_waiting =
            b.session(SessionVerb::Archive(PageInTree { tree, page: queued }))?;
        let waiting_receipt = archived_waiting.receipt.expect("waiting archive receipt");
        assert!(b.visit(queued)?.dismissed_at.is_some());
        assert_eq!(
            b.forest(ForestScope::All)?.standing(queued),
            Some(Standing::Archived)
        );
        assert_eq!(b.undo_archive(&waiting_receipt)?, Landing::Unchanged);
        assert_eq!(b.visit(queued)?.dismissed_at, None);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(queued),
            Some(Standing::Waiting)
        );
        assert_eq!(b.undo_archive(&waiting_receipt)?, Landing::Unchanged);
        Ok(())
    }

    #[test]
    fn undo_archive_restores_put_away_tree_into_prior_pinned_and_unpinned_slots() -> Result<()> {
        let mut b = memory();
        let p1 = follow(&mut b, "p1", NavigationTarget::Root);
        let p2 = follow(&mut b, "p2", NavigationTarget::Root);
        let u1 = follow(&mut b, "u1", NavigationTarget::Root);
        let u2 = follow(&mut b, "u2", NavigationTarget::Root);
        let (tp1, tp2, tu1, tu2) = (TreeId(p1), TreeId(p2), TreeId(u1), TreeId(u2));

        b.place_tree(tp1, Move::Pin(true))?;
        b.place_tree(tp2, Move::Pin(true))?;

        let load_p1 = b.restore(p1)?;
        b.started(load_p1.clone())?;
        assert!(b.committed(load_p1)?);
        let archived_p1 = b.session(SessionVerb::Archive(PageInTree {
            tree: tp1,
            page: p1,
        }))?;
        let p1_receipt = archived_p1.receipt.expect("pinned last-page receipt");
        assert!(p1_receipt.tree_put_away());
        assert!(matches!(
            b.forest(ForestScope::All)?.tree(tp1).unwrap().place,
            Place::History { .. }
        ));

        assert_eq!(b.undo_archive(&p1_receipt)?, Landing::Restore(p1));
        let tabs: Vec<(TreeId, bool)> = b
            .tree_states()?
            .into_iter()
            .filter_map(|t| match t.spot {
                Spot::Tab { pinned, .. } => Some((t.root, pinned)),
                _ => None,
            })
            .collect();
        assert_eq!(
            tabs,
            vec![(tp1, true), (tp2, true), (tu1, false), (tu2, false)]
        );

        let load_u1 = b.restore(u1)?;
        b.started(load_u1.clone())?;
        assert!(b.committed(load_u1)?);
        let archived_u1 = b.session(SessionVerb::Archive(PageInTree {
            tree: tu1,
            page: u1,
        }))?;
        let u1_receipt = archived_u1.receipt.expect("unpinned last-page receipt");
        assert!(u1_receipt.tree_put_away());
        assert_eq!(b.undo_archive(&u1_receipt)?, Landing::Restore(u1));
        let tabs: Vec<(TreeId, bool)> = b
            .tree_states()?
            .into_iter()
            .filter_map(|t| match t.spot {
                Spot::Tab { pinned, .. } => Some((t.root, pinned)),
                _ => None,
            })
            .collect();
        assert_eq!(
            tabs,
            vec![(tp1, true), (tp2, true), (tu1, false), (tu2, false)]
        );
        Ok(())
    }

    #[test]
    fn undo_archive_respects_reseat_move_and_sync_ledger_guards() -> Result<()> {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let child = follow_child(&mut b, "child");
        let queued = b.queue_link(root, url("waiting"), source("waiting"))?;
        let other = follow(&mut b, "other", NavigationTarget::Root);
        let tree = TreeId(root);

        b.session(SessionVerb::Pin(PageInTree { tree, page: child }))?;
        let archived = b.session(SessionVerb::Archive(PageInTree { tree, page: child }))?;
        let receipt = archived.receipt.expect("receipt");

        b.session(SessionVerb::Pin(PageInTree { tree, page: child }))?;
        let newer_pin = b.visit(child)?.seat;
        assert_eq!(
            b.undo_archive(&receipt)?,
            Landing::Unchanged,
            "re-seated page makes cleared_seat CAS a no-op"
        );
        assert_eq!(b.visit(child)?.seat, newer_pin);

        let archived_again = b.session(SessionVerb::Archive(PageInTree { tree, page: child }))?;
        let moved_receipt = archived_again.receipt.expect("receipt");
        b.move_pages(MoveSet::Branch(child), MoveTo::Tree(TreeId(other)))?;
        assert_eq!(
            b.undo_archive(&moved_receipt)?,
            Landing::Unchanged,
            "moving page to another tree invalidates archive receipt"
        );
        assert_eq!(b.visit(child)?.seat, None);

        b.session(SessionVerb::Pin(PageInTree { tree, page: root }))?;
        let root_archived = b.session(SessionVerb::Archive(PageInTree { tree, page: root }))?;
        let root_receipt = root_archived.receipt.expect("root receipt");
        b.connection.execute(
            "UPDATE sync_ledger SET mine = 0 WHERE entity = 'p:' || ?1 AND field = 'seat'",
            [root.to_string()],
        )?;
        assert_eq!(
            b.undo_archive(&root_receipt)?,
            Landing::Unchanged,
            "remote-won seat ledger row blocks local undo"
        );
        assert_eq!(b.visit(root)?.seat, None);

        let wait_archived = b.session(SessionVerb::Archive(PageInTree { tree, page: queued }))?;
        let wait_receipt = wait_archived.receipt.expect("wait receipt");
        b.connection.execute(
            "UPDATE sync_ledger SET mine = 0 WHERE entity = 'p:' || ?1 AND field = 'dismissed'",
            [queued.to_string()],
        )?;
        assert_eq!(
            b.undo_archive(&wait_receipt)?,
            Landing::Unchanged,
            "remote-won dismissed ledger row blocks local undo"
        );
        assert!(b.visit(queued)?.dismissed_at.is_some());
        Ok(())
    }

    #[test]
    fn quick_close_stops_at_forks_pins_and_playing_pages() -> Result<()> {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let head = |b: &TestBrowser| -> Result<_> {
            Ok(b.forest(ForestScope::Open)?
                .closable_branch(&HashSet::new()))
        };
        assert_eq!(head(&b)?, None);
        let pivot = follow_child(&mut b, "pivot");
        let middle = follow_child(&mut b, "middle");
        let leaf = follow_child(&mut b, "leaf");
        assert_eq!(head(&b)?, Some(pivot));
        assert_eq!(
            b.forest(ForestScope::Open)?
                .closable_branch(&HashSet::from([middle])),
            Some(leaf)
        );

        let other = b.queue_link(pivot, url("other"), source("queued"))?;
        assert_eq!(head(&b)?, Some(middle));
        b.dismiss(other)?;
        assert_eq!(head(&b)?, Some(pivot));
        let tree = TreeId(root);
        b.session(SessionVerb::Pin(PageInTree { tree, page: pivot }))?;
        assert_eq!(head(&b)?, Some(middle));
        b.session(SessionVerb::Pin(PageInTree { tree, page: leaf }))?;
        assert_eq!(head(&b)?, None);
        Ok(())
    }

    #[test]
    fn quick_close_preserves_nested_work_and_stops_at_a_new_branch() -> Result<()> {
        let mut b = memory();
        let tree = TreeId(follow(&mut b, "root", NavigationTarget::Root));
        let start = follow(&mut b, "start", NavigationTarget::Branch(tree));
        let here = follow_child(&mut b, "here");
        let child = follow_child(&mut b, "child");
        let back = b.restore(here)?;
        b.started(back.clone())?;
        assert!(b.committed(back)?);
        b.session(SessionVerb::Pin(PageInTree { tree, page: child }))?;
        let head = |b: &TestBrowser| -> Result<_> {
            Ok(b.forest(ForestScope::Open)?
                .closable_branch(&HashSet::new()))
        };
        assert_eq!(head(&b)?, None);
        b.put_away_branches(&[child])?;
        assert_eq!(head(&b)?, Some(start));
        b.queue_link(here, url("unread"), source("queued"))?;
        assert_eq!(head(&b)?, None);
        Ok(())
    }

    #[test]
    fn put_away_clears_branch_seats_and_undo_restores_when_mine() -> Result<()> {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let branch = follow_child(&mut b, "branch");
        let leaf = follow_child(&mut b, "leaf");
        let tree = TreeId(root);
        b.session(SessionVerb::Pin(PageInTree { tree, page: branch }))?;
        let back_root = b.restore(root)?;
        b.started(back_root.clone())?;
        assert!(b.committed(back_root)?);
        let branch_seat = b.visit(branch)?.seat.unwrap();
        assert!(b.visit(leaf)?.seat.is_some());

        let put = b.put_away_branches(&[branch])?.unwrap();
        assert_eq!(b.visit(branch)?.seat, None);
        assert_eq!(b.visit(leaf)?.seat, None);

        // Simulate remote edit overwriting leaf's seat ledger row (`mine = 0`).
        b.connection.execute(
            "UPDATE sync_ledger SET mine = 0 WHERE entity = 'p:' || ?1 AND field = 'seat'",
            [leaf.to_string()],
        )?;

        let restored = b.undo_put_away(&put.batch)?;
        assert_eq!(restored, vec![branch]);
        assert_eq!(b.visit(branch)?.seat, Some(branch_seat));
        assert_eq!(
            b.visit(leaf)?.seat,
            None,
            "undo_put_away must not overwrite a seat whose ledger row is no longer mine"
        );
        Ok(())
    }

    #[test]
    fn select_document_applies_back_step_for_warm_traversal() -> Result<()> {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let child = follow_child(&mut b, "child");
        let mut warm = Navigation::default();
        warm.publish(root, url("root"));
        let doc = warm.current.clone().unwrap();

        // Warm Back while silent archives child and seats root Active.
        b.browser.select_document(
            &warm,
            &doc,
            Step::Back {
                left: Sound::Silent,
            },
        )?;
        assert_eq!(b.visit(child)?.seat, None);
        assert_eq!(
            b.forest(ForestScope::All)?.standing(root),
            Some(Standing::Active)
        );
        Ok(())
    }

    #[test]
    fn migration_17_removes_stale_route_captures_and_their_fts_rows() -> Result<()> {
        let db = memory().browser.connection;
        let visits = [1_u128, 2, 3, 4].map(|id| Ulid::from(id).to_string());
        for (index, path, title) in [
            (0, "home", "Home"),
            (1, "video", "Video"),
            (2, "same-title", "Home"),
            (3, "home", "Other title"),
        ] {
            let parent = (index != 0).then_some(&visits[0]);
            db.execute(
                "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,?4,1,1)",
                params![visits[index], parent, url(path).as_str(), title],
            )?;
        }
        for (id, visit, path, title, kind) in [
            (1, 1, "video", "Home", "page"),
            (2, 1, "video", "Home", "page"),
            (3, 1, "video", "Video", "page"),
            (4, 2, "same-title", "Home", "page"),
            (5, 3, "home", "Home", "page"),
            (6, 1, "video", "Home", "selection"),
            (7, 1, "video", "Unrelated title", "page"),
        ] {
            db.execute(
                "INSERT INTO captures(id,visit_id,document_url,title,body,captured_at,kind)
                 VALUES(?1,?2,?3,?4,'migrationneedle',?1,?5)",
                params![id, visits[visit], url(path).as_str(), title, kind],
            )?;
        }
        places::legacy_18(&db);
        db.execute_batch("ALTER TABLE visits DROP COLUMN later_at; PRAGMA user_version=16;")?;
        let fts_ids = |db: &Connection| -> Result<Vec<i64>> {
            Ok(db
                .prepare("SELECT rowid FROM captures_fts WHERE captures_fts MATCH 'migrationneedle' ORDER BY rowid")?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        };
        assert_eq!(fts_ids(&db)?, [1, 2, 3, 4, 5, 6, 7]);

        let browser = Browser::with_connection(db)?;
        let db = browser.connection;
        let stored = db
            .prepare("SELECT id FROM captures ORDER BY id")?
            .query_map([], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(stored, [3, 4, 5, 6, 7]);
        assert_eq!(fts_ids(&db)?, stored);
        assert_eq!(
            db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
            24
        );
        Ok(())
    }

    #[test]
    fn captures_keep_versions_and_selection_hits_are_individual() {
        let mut browser = memory();
        let visit = follow(&mut browser, "article", NavigationTarget::Root);
        let first = payload(
            "article",
            "The velvet orbital caching phrase is here.",
            CaptureKind::Page,
        );
        let id = browser
            .save_capture(visit, &url("article"), first.clone())
            .unwrap()
            .unwrap();
        assert_eq!(
            browser.save_capture(visit, &url("article"), first).unwrap(),
            Some(id)
        );
        let newer = browser
            .save_capture(
                visit,
                &url("article"),
                payload(
                    "article",
                    "The velvet orbital caching phrase changed today.",
                    CaptureKind::Page,
                ),
            )
            .unwrap()
            .unwrap();
        assert_ne!(newer, id);
        assert!(browser.capture(id).unwrap().text.ends_with("is here."));
        assert_eq!(browser.search("orbital caching").unwrap().len(), 2);
        assert_eq!(browser.search("\"orbital caching\"").unwrap().len(), 2);
        let selection = payload(
            "article",
            "A distinct saved selection",
            CaptureKind::Selection,
        );
        let saved_a = browser
            .save_capture(visit, &url("article"), selection.clone())
            .unwrap()
            .unwrap();
        let saved_b = browser
            .save_capture(visit, &url("article"), selection)
            .unwrap()
            .unwrap();
        assert_ne!(saved_a, saved_b);
        assert_eq!(browser.search("distinct saved selection").unwrap().len(), 2);
        assert_eq!(browser.captures(visit).unwrap().len(), 4);
        for query in ["%", "\"", "a\" OR captures_fts", "[]", "_"] {
            assert!(browser.search(query).is_ok(), "{query}");
        }
    }

    #[test]
    fn capture_search_uses_immutable_source_and_keeps_uncaptured_queue_hits() {
        let mut browser = memory();
        let parent = follow(&mut browser, "thread", NavigationTarget::Root);
        let mut origin = source("one");
        origin.excerpt = "commentcontextneedle from the original source".into();
        let LinkPlan::Navigate(article) = browser
            .follow_link(parent, url("article"), origin.clone())
            .unwrap()
        else {
            panic!("active parent navigates in place");
        };
        browser.started(article.clone()).unwrap();
        browser.committed(article).unwrap();
        let visit = browser.snapshot().unwrap().current.unwrap();
        let capture = browser
            .save_capture(
                visit,
                &url("article"),
                payload("article", "A searchable article body.", CaptureKind::Page),
            )
            .unwrap()
            .unwrap();
        browser
            .queue_link(parent, url("another"), origin.clone())
            .unwrap();
        let hits = browser.search("commentcontextneedle").unwrap();
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|hit| hit.capture_id == Some(capture)));
        assert!(hits.iter().any(|hit| hit.state == VisitState::Queued));
        let mut changed = origin.clone();
        changed.excerpt = "New DOM context".into();
        assert!(browser.set_source_context(visit, parent, changed).unwrap());
        assert_eq!(browser.capture(capture).unwrap().source, Some(origin));
        let enriched = browser
            .save_capture(
                visit,
                &url("article"),
                payload("article", "A searchable article body.", CaptureKind::Page),
            )
            .unwrap()
            .unwrap();
        assert_ne!(enriched, capture);
        assert_eq!(
            browser.capture(enriched).unwrap().source.unwrap().excerpt,
            "New DOM context"
        );
    }

    #[test]
    fn invalid_or_stale_capture_and_source_results_do_not_mutate_visits() {
        let mut browser = memory();
        let parent = follow(&mut browser, "thread", NavigationTarget::Root);
        let queued = browser
            .queue_link(parent, url("article"), source("one"))
            .unwrap();
        assert!(browser
            .save_capture(
                queued,
                &url("article"),
                payload("article", "not loaded", CaptureKind::Page)
            )
            .unwrap()
            .is_none());
        assert!(!browser
            .set_source_context(queued, queued, source("one"))
            .unwrap());
        let mut wrong_source = source("one");
        wrong_source.page_url = Url::parse("https://other.example/thread").unwrap();
        assert!(browser
            .queue_link(parent, url("article"), wrong_source)
            .is_err());
        let mut wrong_citation = source("one");
        wrong_citation.citation_url = Some(Url::parse("https://other.example/comment").unwrap());
        assert!(browser
            .queue_link(parent, url("article"), wrong_citation)
            .is_err());
        assert!(browser
            .save_capture(
                parent,
                &url("wrong"),
                payload("thread", "stale", CaptureKind::Page)
            )
            .unwrap()
            .is_none());
        let mut foreign = payload("thread", "foreign", CaptureKind::Page);
        foreign.document_url = Url::parse("https://other.example/").unwrap();
        assert!(browser
            .save_capture(parent, &url("thread"), foreign)
            .unwrap()
            .is_none());
        assert!(browser.captures(parent).unwrap().is_empty());
        assert_eq!(browser.snapshot().unwrap().current, Some(parent));
    }

    #[test]
    fn unicode_capture_cap_and_empty_capture_are_safe() {
        let mut browser = memory();
        let visit = follow(&mut browser, "article", NavigationTarget::Root);
        assert!(browser
            .save_capture(
                visit,
                &url("article"),
                payload("article", " \n ", CaptureKind::Page)
            )
            .unwrap()
            .is_none());
        let long = "é".repeat(200_001);
        let id = browser
            .save_capture(
                visit,
                &url("article"),
                payload("article", &long, CaptureKind::Page),
            )
            .unwrap()
            .unwrap();
        assert_eq!(browser.capture(id).unwrap().text.chars().count(), 200_000);
    }

    #[test]
    fn queues_captures_source_and_setting_survive_reopening() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("reading.sqlite3");
        let (snapshot, saved, parent) = {
            let mut browser = TestBrowser::open(&path).unwrap();
            let parent = follow(&mut browser, "thread", NavigationTarget::Root);
            browser
                .queue_link(parent, url("first"), source("one"))
                .unwrap();
            browser
                .queue_link(parent, url("second"), source("one"))
                .unwrap();
            assert!(browser.trees_help().unwrap());
            browser.set_trees_help(false).unwrap();
            browser.set_capture_enabled(false).unwrap();
            let id = browser
                .save_capture(
                    parent,
                    &url("thread"),
                    payload(
                        "thread",
                        "remembered crimson kestrel",
                        CaptureKind::Selection,
                    ),
                )
                .unwrap()
                .unwrap();
            (
                browser.snapshot().unwrap(),
                browser.capture(id).unwrap(),
                parent,
            )
        };
        let browser = TestBrowser::open(&path).unwrap();
        assert_eq!(browser.snapshot().unwrap(), snapshot);
        assert!(!browser.trees_help().unwrap());
        assert!(!browser.capture_enabled().unwrap());
        assert_eq!(browser.capture(saved.id).unwrap(), saved);
        let hits = browser.search("crimson kestrel").unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].visit, parent);
        assert_eq!(hits[0].capture_id, Some(saved.id));
    }

    #[test]
    fn source_citation_creates_child_without_replacing_parent_feed_url() {
        let mut browser = memory();
        let parent = follow(&mut browser, "thread", NavigationTarget::Root);
        let mut origin = source("one");
        origin.citation_url = Some(url("exact-comment#one"));
        let child = browser.queue_link(parent, url("article"), origin).unwrap();
        let request = browser.open_citation(child).unwrap().unwrap();
        browser.started(request.clone()).unwrap();
        browser.committed(request).unwrap();
        assert_eq!(browser.visit(parent).unwrap().url, url("thread"));
        assert_eq!(browser.visit(child).unwrap().url, url("article"));
        let snapshot = browser.snapshot().unwrap();
        assert_eq!(snapshot.current_visit().unwrap().parent, Some(parent));
        assert_eq!(
            snapshot.current_visit().unwrap().url,
            url("exact-comment#one")
        );
    }

    #[test]
    fn migration_preserves_handbuilt_mvp1_forest_and_cursor() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.sqlite3");
        let first = VisitId(Ulid::new());
        let second = VisitId(Ulid::new());
        {
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch("CREATE TABLE visits(id TEXT PRIMARY KEY NOT NULL,parent_id TEXT REFERENCES visits(id),url TEXT NOT NULL,title TEXT NOT NULL DEFAULT '',created_at INTEGER NOT NULL); CREATE TABLE session(singleton INTEGER PRIMARY KEY CHECK(singleton=1),current_id TEXT REFERENCES visits(id));").unwrap();
            connection
                .execute(
                    "INSERT INTO visits VALUES(?1,NULL,?2,'Old root',1234)",
                    params![first.to_string(), url("root").as_str()],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO visits VALUES(?1,?2,?3,'Old child',1235)",
                    params![second.to_string(), first.to_string(), url("child").as_str()],
                )
                .unwrap();
            connection
                .execute("INSERT INTO session VALUES(1,?1)", [second.to_string()])
                .unwrap();
        }
        let expected = {
            let browser = TestBrowser::open(&path).unwrap();
            let snapshot = browser.snapshot().unwrap();
            assert_eq!(snapshot.current, Some(second));
            assert_eq!(snapshot.visits.len(), 2);
            assert!(snapshot
                .visits
                .iter()
                .all(|visit| visit.state == VisitState::Opened));
            assert_eq!(browser.tree_target(TreeId(first)).unwrap(), second);
            assert_eq!(browser.visit(first).unwrap().opened_at, Some(1234));
            assert_eq!(browser.visit(second).unwrap().parent, Some(first));
            assert!(browser.capture_enabled().unwrap());
            assert_eq!(browser.search("Old child").unwrap().len(), 1);
            assert_eq!(
                events(&browser),
                [
                    (first, None, "new".to_owned()),
                    (second, Some(first), "new".to_owned())
                ]
            );
            snapshot
        };
        assert_eq!(
            TestBrowser::open(&path).unwrap().snapshot().unwrap(),
            expected
        );
    }

    #[test]
    fn three_link_exploration_is_searchable_after_restart_with_unopened_siblings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("exploration.sqlite3");
        let (parent, opened, queued) = {
            let mut browser = TestBrowser::open(&path).unwrap();
            let parent = follow(&mut browser, "thread", NavigationTarget::Root);
            let links: Vec<_> = (0..3)
                .map(|i| {
                    browser
                        .queue_link(parent, url(&format!("article-{i}")), source("comment-one"))
                        .unwrap()
                })
                .collect();
            let request = browser.restore(links[0]).unwrap();
            browser.started(request.clone()).unwrap();
            browser.committed(request).unwrap();
            browser
                .save_capture(
                    links[0],
                    &url("article-0"),
                    payload(
                        "article-0",
                        "A rare violet lighthouse describes the cache policy.",
                        CaptureKind::Page,
                    ),
                )
                .unwrap();
            (parent, links[0], links[1..].to_vec())
        };
        let browser = TestBrowser::open(&path).unwrap();
        let hits = browser.search("violet lighthouse").unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].visit, opened);
        let capture = browser.capture(hits[0].capture_id.unwrap()).unwrap();
        assert!(capture.text.contains("violet lighthouse"));
        assert_eq!(capture.source, Some(source("comment-one")));
        assert_eq!(browser.visit(opened).unwrap().parent, Some(parent));
        for sibling in queued {
            let visit = browser.visit(sibling).unwrap();
            assert_eq!(visit.parent, Some(parent));
            assert_eq!(visit.state, VisitState::Queued);
            assert_eq!(visit.source, Some(source("comment-one")));
        }
    }
    #[test]
    fn independent_branch_keeps_its_tree_but_starts_its_own_history() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("forest.db");
        let mut b = TestBrowser::open(&path)?;
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let child = follow_child(&mut b, "link");
        let tree = TreeId(root);
        let branch = follow(&mut b, "independent", NavigationTarget::Branch(tree));
        assert!(b.back()?.is_none());
        assert_eq!(b.tree_target(tree)?, branch);
        assert!(b.nearest_matching_visit(branch, &url("root"))?.is_none());
        let next = follow_child(&mut b, "link");
        assert_ne!(next, child);
        assert_eq!(b.visit(next)?.navigation_parent(), Some(branch));
        drop(b);

        let mut b = TestBrowser::open(&path)?;
        let forest = b.forest(ForestScope::Open)?;
        assert_eq!(forest.tabs().len(), 1);
        assert_eq!(forest.tree_of(branch), Some(tree));
        assert_eq!(forest.siblings(child), vec![child]);
        assert!(forest.siblings(root).contains(&branch));
        assert_eq!(b.forward(&forest, root)?, Some(child));
        assert_eq!(b.forward(&forest, branch)?, Some(next));
        assert_eq!(b.visit(branch)?.navigation_parent(), None);
        b.move_pages(MoveSet::Branch(branch), MoveTo::Page(child))?;
        assert_eq!(b.visit(branch)?.navigation_parent(), Some(child));
        assert_eq!(b.visit(next)?.navigation_parent(), Some(branch));
        Ok(())
    }

    #[test]
    fn tree_targets_survive_queue_failure_selection_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forest.db");
        let (a, child) = {
            let mut browser = TestBrowser::open(&path).unwrap();
            let a = follow(&mut browser, "thread", NavigationTarget::Root);
            let child = follow_child(&mut browser, "child");
            let b = follow(&mut browser, "b", NavigationTarget::Root);
            let queued = browser
                .queue_link(a, url("queued"), source("context"))
                .unwrap();
            assert_eq!(browser.tree_target(TreeId(a)).unwrap(), child);
            let request = browser.restore(queued).unwrap();
            browser.started(request.clone()).unwrap();
            browser.failed(&request, false);
            assert_eq!(browser.tree_target(TreeId(a)).unwrap(), child);
            assert_eq!(browser.snapshot().unwrap().current, Some(b));
            let request = browser
                .restore(browser.tree_target(TreeId(a)).unwrap())
                .unwrap();
            browser.started(request.clone()).unwrap();
            browser.committed(request).unwrap();
            assert_eq!(browser.snapshot().unwrap().current, Some(child));
            (a, child)
        };
        let browser = TestBrowser::open(&path).unwrap();
        assert_eq!(browser.tree_target(TreeId(a)).unwrap(), child);
        assert_eq!(browser.snapshot().unwrap().current, Some(child));
    }

    #[test]
    fn migration_from_v0_initializes_targets_and_preserves_theme_on_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v0.db");
        let a = VisitId(Ulid::new());
        let child = VisitId(Ulid::new());
        let b = VisitId(Ulid::new());
        {
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch("CREATE TABLE visits(id TEXT PRIMARY KEY NOT NULL,
                parent_id TEXT REFERENCES visits(id), url TEXT NOT NULL, title TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL);
                CREATE TABLE session(singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                current_id TEXT REFERENCES visits(id));").unwrap();
            for (id, parent) in [(a, None), (child, Some(a)), (b, None)] {
                connection
                    .execute(
                        "INSERT INTO visits VALUES(?1,?2,'https://example.org','',1)",
                        params![id.to_string(), parent.map(|id| id.to_string())],
                    )
                    .unwrap();
            }
            connection
                .execute("INSERT INTO session VALUES(1,?1)", [child.to_string()])
                .unwrap();
        }
        let expected = {
            let browser = TestBrowser::open(&path).unwrap();
            assert_eq!(browser.tree_target(TreeId(a)).unwrap(), child);
            assert_eq!(browser.tree_target(TreeId(b)).unwrap(), b);
            assert_eq!(browser.theme_mode().unwrap(), ThemeMode::Dark);
            browser
                .connection
                .execute("UPDATE session SET theme_mode='system'", [])
                .unwrap();
            assert!(browser
                .connection
                .execute("UPDATE session SET theme_mode='unknown'", [])
                .is_err());
            assert!(browser
                .connection
                .execute(
                    "UPDATE tree_state SET last_visit_id=?1 WHERE root_id=?2",
                    params![b.to_string(), a.to_string()]
                )
                .is_err());
            assert!(browser
                .connection
                .execute(
                    "INSERT INTO tree_state(root_id, last_visit_id) VALUES(?1,?1)",
                    [child.to_string()]
                )
                .is_err());
            browser.tree_states().unwrap()
        };
        let browser = TestBrowser::open(&path).unwrap();
        assert_eq!(browser.tree_states().unwrap(), expected);
        assert_eq!(
            browser.theme_mode().unwrap(),
            ThemeMode::System,
            "the dark migration runs once; a later System choice survives reopening"
        );
    }
    #[test]
    fn explicit_parent_is_validated_and_survives_cursor_changes_before_start() {
        let mut browser = memory();
        let a = follow(&mut browser, "thread", NavigationTarget::Root);
        let b = follow(&mut browser, "b", NavigationTarget::Root);
        let queued = browser
            .queue_link(a, url("queued"), source("context"))
            .unwrap();
        let missing = VisitId(Ulid::new());
        for parent in [queued, missing] {
            assert!(browser
                .navigate(url("bad"), NavigationTarget::ChildOf(parent))
                .is_err());
        }
        let request = browser
            .navigate(url("anchored"), NavigationTarget::ChildOf(a))
            .unwrap();
        browser
            .connection
            .execute("UPDATE session SET current_id=?1", [b.to_string()])
            .unwrap();
        browser.started(request.clone()).unwrap();
        browser.committed(request).unwrap();
        assert_eq!(
            browser.snapshot().unwrap().current_visit().unwrap().parent,
            Some(a)
        );
    }
    #[test]
    fn preview_is_bounded_prefers_source_and_uses_latest_capture() {
        let mut browser = memory();
        let root = follow(&mut browser, "thread", NavigationTarget::Root);
        assert_eq!(browser.preview(root).unwrap().snippet, "");
        browser
            .save_capture(
                root,
                &url("thread"),
                payload("thread", "old capture", CaptureKind::Page),
            )
            .unwrap();
        let body = "界".repeat(200_000);
        browser
            .save_capture(
                root,
                &url("thread"),
                payload("thread", &body, CaptureKind::Page),
            )
            .unwrap();
        assert_eq!(browser.preview(root).unwrap().snippet, "界".repeat(320));
        let queued = browser
            .queue_link(root, url("article"), source("context"))
            .unwrap();
        let excerpt = browser.visit(queued).unwrap().source.unwrap().excerpt;
        assert_eq!(browser.preview(queued).unwrap().snippet, excerpt);
        let request = browser.restore(queued).unwrap();
        browser.started(request.clone()).unwrap();
        browser.committed(request).unwrap();
        browser
            .save_capture(
                queued,
                &url("article"),
                payload(
                    "article",
                    "capture must not replace source",
                    CaptureKind::Page,
                ),
            )
            .unwrap();
        assert_eq!(browser.preview(queued).unwrap().snippet, excerpt);
        assert!(browser.preview(VisitId(Ulid::new())).is_err());
    }

    #[test]
    fn cursor_insert_and_tree_target_roll_back_together() {
        let mut browser = memory();
        let a = follow(&mut browser, "thread", NavigationTarget::Root);
        let queued = browser
            .queue_link(a, url("queued"), source("context"))
            .unwrap();
        let before = browser.snapshot().unwrap();
        let states = browser.tree_states().unwrap();
        assert!(browser
            .connection
            .execute(
                "UPDATE tree_state SET last_visit_id=?1 WHERE root_id=?2",
                params![queued.to_string(), a.to_string()]
            )
            .is_err());
        browser
            .connection
            .execute_batch(
                "CREATE TRIGGER reject_target BEFORE UPDATE ON tree_state
            BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
            )
            .unwrap();
        let request = browser
            .navigate(url("child"), NavigationTarget::ChildOf(a))
            .unwrap();
        browser.started(request.clone()).unwrap();
        assert!(browser.committed(request).is_err());
        let after = browser.snapshot().unwrap();
        assert_eq!(after, before);
        assert_eq!(browser.tree_states().unwrap(), states);
    }

    #[test]
    fn imported_pages_are_searchable_and_replaceable() {
        let dir = tempfile::tempdir().unwrap();
        let mut browser = TestBrowser::open(&dir.path().join("forest.sqlite3")).unwrap();
        let page = |url: &str, title: &str, visits| ImportedPage {
            url: Url::parse(url).unwrap(),
            title: title.into(),
            visits,
            typed: 0,
            last_visit: Some(1),
            source: None,
        };
        browser
            .replace_imported(
                "chrome:Default",
                &[
                    page("https://docs.rs/wry", "wry 100% docs", 3),
                    page("https://docs.rs/tao", "tao docs", 9),
                    page("https://servo.org/", "Servo", 0),
                ],
            )
            .unwrap();
        let hits = browser.search_imported("docs", 10).unwrap();
        assert_eq!(
            hits.iter().map(|p| p.url.path()).collect::<Vec<_>>(),
            ["/tao", "/wry"],
            "the most visited first"
        );
        assert_eq!(
            browser.search_imported("100%", 10).unwrap().len(),
            1,
            "LIKE wildcards are literal"
        );
        assert_eq!(
            browser.search_imported("o", 10).unwrap()[0].url.host_str(),
            Some("docs.rs"),
            "history stays ordered by visits"
        );
        assert!(
            browser.snapshot().unwrap().visits.is_empty(),
            "imports plant no trees"
        );
        browser
            .replace_imported("chrome:Default", &[page("https://servo.org/", "Servo", 1)])
            .unwrap();
        assert!(
            browser.search_imported("docs", 10).unwrap().is_empty(),
            "a re-import replaces its source"
        );
    }

    #[test]
    fn chrome_standard_and_custom_same_basename_profiles_stay_isolated() {
        let dir = tempfile::tempdir().unwrap();
        let mut browser = TestBrowser::open(&dir.path().join("forest.sqlite3")).unwrap();
        let page = |url: &str, title: &str, visits| ImportedPage {
            url: Url::parse(url).unwrap(),
            title: title.into(),
            visits,
            typed: 0,
            last_visit: Some(1),
            source: None,
        };

        let standard_a = "chrome:Default";
        let custom_b = "chrome:Default#1111111111111111";
        let custom_c = "chrome:Default#2222222222222222";

        browser
            .import_pages(
                standard_a,
                &[
                    page("https://kept.example/", "Kept page", 5),
                    page("https://deleted.example/", "Deleted page", 8),
                ],
                &[],
            )
            .unwrap();

        browser.import_pages(custom_b, &[], &[]).unwrap();
        assert_eq!(browser.search_imported("kept", 10).unwrap().len(), 1);
        assert_eq!(browser.search_imported("deleted", 10).unwrap().len(), 1);

        browser
            .import_pages(
                standard_a,
                &[page("https://kept.example/", "Kept page", 5)],
                &[],
            )
            .unwrap();
        let kept = browser.search_imported("kept", 10).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].visits, 5);
        assert!(browser.search_imported("deleted", 10).unwrap().is_empty());

        browser
            .import_pages(
                custom_b,
                &[page("https://second.example/", "Second profile", 4)],
                &[],
            )
            .unwrap();
        browser
            .import_pages(
                custom_c,
                &[page("https://third.example/", "Third profile", 3)],
                &[],
            )
            .unwrap();
        assert_eq!(browser.search_imported("kept", 10).unwrap().len(), 1);
        assert_eq!(browser.search_imported("second", 10).unwrap().len(), 1);
        assert_eq!(browser.search_imported("third", 10).unwrap().len(), 1);

        browser
            .import_pages(
                custom_b,
                &[page("https://second-updated.example/", "Second updated", 6)],
                &[],
            )
            .unwrap();
        assert_eq!(browser.search_imported("kept", 10).unwrap().len(), 1);
        assert_eq!(browser.search_imported("third", 10).unwrap().len(), 1);
        let second_rows = browser.search_imported("second", 10).unwrap();
        assert_eq!(second_rows.len(), 1);
        assert_eq!(
            second_rows[0].url.as_str(),
            "https://second-updated.example/"
        );
    }

    #[test]
    fn a_download_belongs_to_the_page_it_started_from() {
        let mut b = memory();
        assert_eq!(b.download_page(Some(&url("file"))).unwrap(), None);
        // A file address typed with no page open has no page to belong to.
        let file = b.navigate(url("file"), NavigationTarget::Root).unwrap();
        b.started(file.clone()).unwrap();
        assert_eq!(b.download_page(Some(&file)).unwrap(), None);
        b.failed(&file, false);

        let root = follow(&mut b, "a", NavigationTarget::Root);
        let page = follow_child(&mut b, "b");
        // Saved from the page on screen: a context menu, a script, a link marked `download`.
        assert_eq!(b.download_page(Some(&url("pic.png"))).unwrap(), Some(page));
        assert_eq!(b.download_page(None).unwrap(), Some(page));

        // A link followed from another page than the one on screen, which turns out to be
        // a file: the file belongs to the page the link was followed from.
        let file = b
            .navigate(url("file"), NavigationTarget::ChildOf(root))
            .unwrap();
        assert_eq!(b.download_page(Some(&file)).unwrap(), Some(page));
        b.started(file.clone()).unwrap();
        assert_eq!(b.download_page(Some(&file)).unwrap(), Some(root));
        // Meanwhile the page on screen still owns what it saves itself.
        assert_eq!(b.download_page(Some(&url("pic.png"))).unwrap(), Some(page));
        b.redirected(url("cdn/file"));
        assert_eq!(b.download_page(Some(&url("cdn/file"))).unwrap(), Some(root));
        b.failed(&url("cdn/file"), false);
        assert_eq!(b.download_page(Some(&url("cdn/file"))).unwrap(), Some(page));

        // A pending link that turns out to be a file: the file goes to the page the link
        // is on, whichever page is on screen when it is opened.
        let queued = b.queue_link(root, url("paper.pdf"), source("one")).unwrap();
        let request = b.restore(queued).unwrap();
        b.started(request.clone()).unwrap();
        assert_eq!(b.download_page(Some(&request)).unwrap(), Some(root));
        b.failed(&request, false);

        // A file address opened as a tree of its own came from no page, typed or handed
        // over by another app: its file falls back to the page on screen.
        let file = b.navigate(url("file"), NavigationTarget::Root).unwrap();
        b.started(file.clone()).unwrap();
        assert_eq!(b.download_page(Some(&file)).unwrap(), Some(page));
        b.failed(&file, false);
        let planted = b.add_roots(&[url("file")]).unwrap()[0];
        let request = b.restore(planted).unwrap();
        b.started(request.clone()).unwrap();
        assert_eq!(b.download_page(Some(&request)).unwrap(), Some(page));
        assert_eq!(b.snapshot().unwrap().current, Some(page));
    }

    #[test]
    fn downloads_stay_on_their_page_in_order_and_survive_reopening() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("forest.sqlite3");
        let (root, page, expected) = {
            let mut b = TestBrowser::open(&db).unwrap();
            let root = follow(&mut b, "a", NavigationTarget::Root);
            let page = follow_child(&mut b, "b");
            let before = b.snapshot().unwrap();
            let report = b
                .record_download(
                    page,
                    Path::new("/home/me/Downloads/report.pdf"),
                    1_234_567,
                    Some(&url("files/report.pdf")),
                )
                .unwrap();
            // A file a script built in the page has no web address.
            let export = b
                .record_download(
                    root,
                    Path::new("/home/me/Downloads/Résumé (1).csv"),
                    0,
                    None,
                )
                .unwrap();
            let again = b
                .record_download(
                    page,
                    Path::new("/home/me/Downloads/report (1).pdf"),
                    12,
                    None,
                )
                .unwrap();
            assert_eq!(
                b.snapshot().unwrap(),
                before,
                "a download is no page and moves no cursor"
            );
            let downloads = b.downloads().unwrap();
            assert_eq!(
                downloads.iter().map(|d| d.id).collect::<Vec<_>>(),
                [report, export, again]
            );
            assert_eq!(
                downloads.iter().map(Download::name).collect::<Vec<_>>(),
                ["report.pdf", "Résumé (1).csv", "report (1).pdf"]
            );
            assert_eq!(downloads[0].visit, page);
            assert_eq!(downloads[0].size, 1_234_567);
            assert_eq!(downloads[0].source, Some(url("files/report.pdf")));
            assert_eq!(downloads[1].visit, root);
            assert_eq!(downloads[1].source, None);
            assert_eq!(b.download(again).unwrap(), downloads[2]);
            (root, page, downloads)
        };
        let mut b = TestBrowser::open(&db).unwrap();
        assert_eq!(b.downloads().unwrap(), expected);

        let unknown: VisitId = Ulid::new().to_string().parse().unwrap();
        assert!(b
            .record_download(unknown, Path::new("/tmp/x"), 1, None)
            .is_err());
        assert!(b.download(expected[2].id + 1).is_err());
        use std::os::unix::ffi::OsStrExt;
        let odd = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/\xff"));
        assert!(b.record_download(page, odd, 1, None).is_err());
        assert_eq!(b.downloads().unwrap(), expected);

        // A page that goes takes its downloads' records with it, never the files.
        b.connection
            .execute("DELETE FROM visits WHERE id=?1", [page.to_string()])
            .unwrap_err();
        b.connection
            .execute_batch("DELETE FROM tree_state; UPDATE session SET current_id=NULL;")
            .unwrap();
        b.connection
            .execute("DELETE FROM visits WHERE id=?1", [page.to_string()])
            .unwrap();
        let left = b.downloads().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].visit, root);
    }

    #[test]
    fn a_forest_from_before_downloads_gains_the_table_and_keeps_its_version() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("forest.sqlite3");
        let version = |connection: &Connection| -> i64 {
            connection
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap()
        };
        let (page, before) = {
            let mut b = TestBrowser::open(&db).unwrap();
            let page = follow(&mut b, "a", NavigationTarget::Root);
            b.connection.execute_batch("DROP TABLE downloads").unwrap();
            (page, version(&b.connection))
        };
        let mut b = TestBrowser::open(&db).unwrap();
        assert_eq!(version(&b.connection), before);
        assert!(b.downloads().unwrap().is_empty());
        b.record_download(page, Path::new("/tmp/report.pdf"), 1, None)
            .unwrap();
        assert_eq!(b.downloads().unwrap().len(), 1);
    }

    #[test]
    fn remove_download_deletes_only_the_target_record() {
        let directory = tempfile::tempdir().unwrap();
        let mut b = TestBrowser::open(&directory.path().join("forest.sqlite3")).unwrap();
        let page = follow(&mut b, "a", NavigationTarget::Root);
        let first = b
            .record_download(page, Path::new("/tmp/first.pdf"), 10, None)
            .unwrap();
        let second = b
            .record_download(page, Path::new("/tmp/second.pdf"), 20, None)
            .unwrap();

        assert!(b.remove_download(first).unwrap());
        assert!(!b.remove_download(first).unwrap());
        assert!(!b.remove_download(second + 99).unwrap());

        let remaining = b.downloads().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, second);
        assert!(b.contains_visit(page).unwrap());
    }
    #[test]
    fn schema_twelve_upgrades_a_copy_of_seeded_eleven_without_data_loss() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("eleven.sqlite3");
        let copy = dir.path().join("copy.sqlite3");
        let (snapshot, states, log) = {
            let mut b = TestBrowser::open(&original).unwrap();
            let root = follow(&mut b, "root", NavigationTarget::Root);
            follow_child(&mut b, "child");
            b.queue_link(root, url("waiting"), source("queued"))
                .unwrap();
            b.rename_tree(TreeId(root), "Seeded tree").unwrap();
            let mut snapshot = b.snapshot().unwrap();
            let current = snapshot.current;
            for visit in &mut snapshot.visits {
                if Some(visit.id) == current {
                    visit.seat = Some(SeatMark {
                        seat: Seat::Active,
                        since: visit.opened_at.unwrap(),
                    });
                }
            }
            let states = b.tree_states().unwrap();
            places::legacy_14(&b.connection);
            b.connection
                .execute_batch(
                    "ALTER TABLE visits DROP COLUMN later_at; ALTER TABLE visits DROP COLUMN dismissed_at;
                ALTER TABLE visits DROP COLUMN branch_settled_at; DROP TABLE site_page_scale; ALTER TABLE session DROP COLUMN trees_help; PRAGMA user_version=11;",
                )
                .unwrap();
            (snapshot, states, events(&b))
        };
        std::fs::copy(&original, &copy).unwrap();
        let first = TestBrowser::open(&copy).unwrap();
        assert_eq!(first.snapshot().unwrap(), snapshot);
        assert_eq!(first.tree_states().unwrap(), states);
        assert_eq!(events(&first), log);
        let upgraded = first.snapshot().unwrap();
        drop(first);
        assert_eq!(
            TestBrowser::open(&copy).unwrap().snapshot().unwrap(),
            upgraded
        );
        let source = Connection::open(&original).unwrap();
        assert_eq!(
            source
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            11
        );
    }

    #[test]
    fn moving_a_waiting_head_uses_an_opened_target_and_repairs_both_trees() {
        let mut b = TestBrowser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let head = b
            .queue_link(root, url("waiting"), source("queued"))
            .unwrap();
        assert_eq!(
            b.move_pages(MoveSet::Branch(head), MoveTo::OwnTree(TabPlacement::End))
                .unwrap(),
            MoveOutcome::Unchanged
        );
        b.restore(head).unwrap();
        let u = b.visit(head).unwrap().url;
        b.started(u.clone()).unwrap();
        b.committed(u).unwrap();
        let leaf = follow_child(&mut b, "leaf");
        b.restore(root).unwrap();
        let u = b.visit(root).unwrap().url;
        b.started(u.clone()).unwrap();
        b.committed(u).unwrap();
        b.move_pages(MoveSet::Branch(head), MoveTo::OwnTree(TabPlacement::End))
            .unwrap();
        assert_eq!(b.visit(head).unwrap().parent, None);
        assert_eq!(b.visit(leaf).unwrap().parent, Some(head));
        assert_eq!(b.tree_target(TreeId(root)).unwrap(), root);
        assert_eq!(b.tree_target(TreeId(head)).unwrap(), leaf);
        assert_eq!(b.snapshot().unwrap().current, Some(root));
        crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn tidy_uses_the_current_path_dots_and_playing_pages_each_time() {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let here = follow_child(&mut b, "here");
        let next = follow_child(&mut b, "next");
        let dotted = follow(&mut b, "dotted", NavigationTarget::ChildOf(root));
        let kept = follow_child(&mut b, "kept");
        b.set_later(kept, true).unwrap();
        let sound = follow(&mut b, "sound", NavigationTarget::ChildOf(root));
        let player = follow_child(&mut b, "player");
        let playing = HashSet::from([player]);
        let u = b.restore(here).unwrap();
        b.started(u.clone()).unwrap();
        b.committed(u).unwrap();
        let scope = TidyScope {
            tree: TreeId(root),
            here,
        };
        let enabled =
            |b: &Browser| tidy_page_count(&forest_on(&b.connection).unwrap(), scope, &playing) > 0;

        assert!(enabled(&b));
        let stale = TidyScope {
            here: next,
            ..scope
        };
        assert!(b.tidy_current_tree(stale, &playing).unwrap().is_none());
        let tidy = b.tidy_current_tree(scope, &playing).unwrap().unwrap();
        assert_eq!(tidy.pages, 1);
        assert_eq!(tidy.batch.heads(), &[next]);
        assert_eq!(tidy.landing, Landing::Unchanged);
        for id in [root, here, dotted, kept, sound, player] {
            assert_eq!(b.visit(id).unwrap().branch_settled_at, None);
        }
        assert!(!enabled(&b));
        assert!(b.tidy_current_tree(scope, &playing).unwrap().is_none());
        assert_eq!(b.undo_put_away(&tidy.batch).unwrap(), [next]);
        assert!(enabled(&b));
    }

    #[test]
    fn putting_away_a_batch_keeps_nested_and_existing_marks_distinct() {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let head = follow_child(&mut b, "head");
        let nested = follow_child(&mut b, "nested");
        let other = follow(&mut b, "other", NavigationTarget::ChildOf(root));
        let old = follow(&mut b, "old", NavigationTarget::ChildOf(head));
        let first = b.put_away_at(&[old], 100).unwrap().unwrap();
        assert_eq!(first.batch.heads(), &[old]);
        assert_eq!(first.landing, Landing::Restore(head));

        let second = b
            .put_away_at(&[nested, head, old, other, head], 100)
            .unwrap()
            .unwrap();
        assert_eq!(second.batch.heads(), &[head, other]);
        assert_ne!(first.batch.mark(), second.batch.mark());
        assert_eq!(
            b.visit(head).unwrap().branch_settled_at,
            Some(second.batch.mark())
        );
        assert_eq!(
            b.visit(other).unwrap().branch_settled_at,
            Some(second.batch.mark())
        );
        assert_eq!(
            b.visit(old).unwrap().branch_settled_at,
            Some(first.batch.mark())
        );
        assert_eq!(b.visit(nested).unwrap().branch_settled_at, None);
        assert!(b.put_away_at(&[nested, old], 100).unwrap().is_none());
        assert_eq!(b.undo_put_away(&second.batch).unwrap(), [head, other]);
        assert!(b.undo_put_away(&second.batch).unwrap().is_empty());
        assert_eq!(
            b.visit(old).unwrap().branch_settled_at,
            Some(first.batch.mark())
        );
    }

    #[test]
    fn undo_skips_reopened_and_newly_put_away_heads() {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let reopened = follow(&mut b, "reopened", NavigationTarget::ChildOf(root));
        let put_away_again = follow(&mut b, "again", NavigationTarget::ChildOf(root));
        let left_alone = follow(&mut b, "other", NavigationTarget::ChildOf(root));
        let original = b
            .put_away_at(&[reopened, put_away_again, left_alone], 100)
            .unwrap()
            .unwrap();
        for id in [reopened, put_away_again] {
            let u = b.restore(id).unwrap();
            b.started(u.clone()).unwrap();
            b.committed(u).unwrap();
        }
        let newer = b.put_away_at(&[put_away_again], 100).unwrap().unwrap();
        assert_eq!(b.undo_put_away(&original.batch).unwrap(), [left_alone]);
        assert_eq!(b.visit(reopened).unwrap().branch_settled_at, None);
        assert_eq!(
            b.visit(put_away_again).unwrap().branch_settled_at,
            Some(newer.batch.mark())
        );
        assert_eq!(b.visit(left_alone).unwrap().branch_settled_at, None);
    }

    #[test]
    fn put_away_dormant_branches_rechecks_protection_atomically_and_undoes() {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let eligible_a = follow(&mut b, "a", NavigationTarget::ChildOf(root));
        let eligible_a_child = follow(&mut b, "a-child", NavigationTarget::ChildOf(eligible_a));
        let eligible_b = follow(&mut b, "b", NavigationTarget::ChildOf(root));
        let with_playing = follow(&mut b, "playing", NavigationTarget::ChildOf(root));
        let playing_leaf = follow(
            &mut b,
            "playing-leaf",
            NavigationTarget::ChildOf(with_playing),
        );
        let with_dot = follow(&mut b, "dot", NavigationTarget::ChildOf(root));
        b.set_later(with_dot, true).unwrap();
        let with_waiting = follow(&mut b, "waiting", NavigationTarget::ChildOf(root));
        b.queue_link(with_waiting, url("queued"), source("queued"))
            .unwrap();
        let prev_branch = follow(&mut b, "prev", NavigationTarget::ChildOf(root));
        let curr_branch = follow(&mut b, "curr", NavigationTarget::ChildOf(root));
        let other_root = follow(&mut b, "other", NavigationTarget::Root);
        let other_child = follow(&mut b, "other-child", NavigationTarget::ChildOf(other_root));
        let load = b.restore(prev_branch).unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();
        let load = b.restore(curr_branch).unwrap();
        b.started(load.clone()).unwrap();
        b.committed(load).unwrap();

        let playing = HashSet::from([playing_leaf]);
        let batch = DormantBatch {
            tree: TreeId(root),
            heads: vec![
                eligible_a,
                eligible_b,
                eligible_a_child,
                with_playing,
                with_dot,
                with_waiting,
                prev_branch,
                curr_branch,
                other_child,
            ],
            label: "Put away 2 Dec (2 branches)".into(),
        };
        let put = b
            .put_away_dormant_branches(&batch, &playing)
            .unwrap()
            .unwrap();
        assert_eq!(put.batch.heads(), &[eligible_a, eligible_b]);
        assert_eq!(put.pages, 3);
        assert_eq!(put.landing, Landing::Unchanged);
        for protected in [
            with_playing,
            with_dot,
            with_waiting,
            prev_branch,
            curr_branch,
            other_child,
        ] {
            assert_eq!(b.visit(protected).unwrap().branch_settled_at, None);
        }
        assert!(b.visit(eligible_a).unwrap().branch_settled_at.is_some());
        assert!(b.visit(eligible_b).unwrap().branch_settled_at.is_some());
        assert_eq!(
            b.undo_put_away(&put.batch).unwrap(),
            vec![eligible_a, eligible_b]
        );
        assert_eq!(b.visit(eligible_a).unwrap().branch_settled_at, None);
        assert_eq!(b.visit(eligible_b).unwrap().branch_settled_at, None);

        b.place_tree(TreeId(root), Move::History).unwrap();
        assert!(b
            .put_away_dormant_branches(&batch, &playing)
            .unwrap()
            .is_none());
    }

    #[test]
    fn opening_clears_dismissal_and_all_settled_ancestors() {
        let mut b = TestBrowser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let head = follow_child(&mut b, "head");
        let child = follow_child(&mut b, "child");
        let waiting = b
            .queue_link(child, url("waiting"), source("queued"))
            .unwrap();
        b.dismiss(head).unwrap();
        b.dismiss(head).unwrap();
        assert!(b.visit(waiting).unwrap().dismissed_at.is_some());
        b.put_away_branches(&[child]).unwrap();
        assert_eq!(
            b.put_away_branches(&[head]).unwrap().unwrap().landing,
            Landing::Restore(root)
        );
        b.restore(waiting).unwrap();
        let u = b.visit(waiting).unwrap().url;
        b.started(u.clone()).unwrap();
        b.committed(u).unwrap();
        assert!(b.visit(waiting).unwrap().dismissed_at.is_none());
        assert!(b.visit(head).unwrap().branch_settled_at.is_none());
        assert!(b.visit(child).unwrap().branch_settled_at.is_none());
    }
    #[test]
    fn a_waiting_branch_root_can_target_an_opened_descendant() {
        let mut b = TestBrowser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let head = b
            .queue_link(root, url("waiting"), source("queued"))
            .unwrap();
        let leaf = VisitId(Ulid::new());
        b.connection.execute("INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,'Seen child',1,1)",params![leaf.to_string(),head.to_string(),url("leaf").as_str()]).unwrap();
        b.move_pages(MoveSet::Branch(head), MoveTo::OwnTree(TabPlacement::End))
            .unwrap();
        assert_eq!(b.visit(head).unwrap().opened_at, None);
        assert_eq!(b.tree_target(TreeId(head)).unwrap(), leaf);
        assert_eq!(b.tree_target(TreeId(root)).unwrap(), root);
        crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
    }
    #[test]
    fn back_reopens_a_settled_ancestor_without_losing_waiting_links() {
        let mut b = TestBrowser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        follow(&mut b, "root", NavigationTarget::Root);
        let head = follow_child(&mut b, "head");
        let leaf = follow_child(&mut b, "leaf");
        let waiting = b
            .queue_link(leaf, url("waiting"), source("queued"))
            .unwrap();
        b.put_away_branches(&[head]).unwrap();
        let u = b.back().unwrap().unwrap();
        b.started(u.clone()).unwrap();
        b.committed(u).unwrap();
        assert_eq!(b.snapshot().unwrap().current, Some(head));
        assert!(b.visit(head).unwrap().branch_settled_at.is_none());
        assert_eq!(b.visit(waiting).unwrap().state, VisitState::Queued);
    }
    #[test]
    fn move_branch_reparents_preserves_current_and_repairs_targets() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let head = follow_child(&mut b, "head");
        let leaf = follow_child(&mut b, "leaf");
        let waiting = b
            .queue_link(head, url("waiting"), source("waiting"))
            .unwrap();
        let sibling = follow(&mut b, "sibling", NavigationTarget::ChildOf(a));
        assert_eq!(
            b.move_pages(MoveSet::Branch(head), MoveTo::Page(sibling))
                .unwrap(),
            MoveOutcome::BranchMoved { tree: TreeId(a) }
        );
        assert_eq!(b.visit(leaf).unwrap().parent, Some(head));
        assert_eq!(b.visit(waiting).unwrap().opened_at, None);
        assert_eq!(b.tree_target(TreeId(a)).unwrap(), sibling);
        let t = follow(&mut b, "t", NavigationTarget::Root);
        let request = b.restore(leaf).unwrap();
        b.started(request.clone()).unwrap();
        b.committed(request).unwrap();
        let events = b
            .connection
            .query_row("SELECT COUNT(*) FROM visit_events", [], |r| {
                r.get::<_, usize>(0)
            })
            .unwrap();
        assert_eq!(
            b.move_pages(MoveSet::Branch(head), MoveTo::Tree(TreeId(t)))
                .unwrap(),
            MoveOutcome::BranchMoved { tree: TreeId(t) }
        );
        assert_eq!(b.current_id().unwrap(), Some(leaf));
        assert_eq!(b.tree_target(TreeId(t)).unwrap(), leaf);
        assert_eq!(b.tree_target(TreeId(a)).unwrap(), sibling);
        assert_eq!(
            b.connection
                .query_row("SELECT COUNT(*) FROM visit_events", [], |r| r
                    .get::<_, usize>(0))
                .unwrap(),
            events
        );
        assert_eq!(
            forest_on(&b.connection).unwrap().tree_of(waiting),
            Some(TreeId(t))
        );
        let snapshot = b.snapshot().unwrap();
        let states = b.tree_states().unwrap();
        assert_eq!(
            b.move_pages(MoveSet::Branch(head), MoveTo::Tree(TreeId(t)))
                .unwrap(),
            MoveOutcome::Unchanged
        );
        assert_eq!(b.snapshot().unwrap(), snapshot);
        assert_eq!(b.tree_states().unwrap(), states);
    }

    #[test]
    fn move_branch_appends_a_tab_and_drops_source_state_when_merged() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let head = follow_child(&mut b, "head");
        let t = TreeId(follow(&mut b, "t", NavigationTarget::Root));
        b.rename_tree(TreeId(a), "Source name").unwrap();
        b.place_tree(TreeId(a), Move::Pin(true)).unwrap();
        assert_eq!(
            b.move_pages(MoveSet::Branch(head), MoveTo::OwnTree(TabPlacement::End))
                .unwrap(),
            MoveOutcome::BranchMoved { tree: TreeId(head) }
        );
        assert_eq!(tab_roots(&b), [TreeId(a), t, TreeId(head)]);
        assert_eq!(
            b.move_pages(
                MoveSet::Branch(head),
                MoveTo::OwnTree(TabPlacement::Before(t)),
            )
            .unwrap(),
            MoveOutcome::TabReordered
        );
        assert_eq!(tab_roots(&b), [TreeId(a), TreeId(head), t]);
        b.rename_tree(TreeId(head), "Discard me").unwrap();
        b.place_tree(TreeId(head), Move::Pin(true)).unwrap();
        b.connection
            .execute(
                "INSERT INTO declined_suggestions VALUES(?1)",
                [format!("tree {head}")],
            )
            .unwrap();
        b.connection
            .execute("INSERT INTO declined_suggestions VALUES('other key')", [])
            .unwrap();
        assert_eq!(
            b.move_pages(MoveSet::Branch(head), MoveTo::Tree(t))
                .unwrap(),
            MoveOutcome::BranchMoved { tree: t }
        );
        assert!(b
            .tree_states()
            .unwrap()
            .iter()
            .all(|s| s.root != TreeId(head) && s.name.as_deref() != Some("Discard me")));
        assert_eq!(tab_roots(&b), [TreeId(a), t]);
        assert_eq!(
            b.connection
                .query_row("SELECT COUNT(*) FROM declined_suggestions", [], |r| r
                    .get::<_, usize>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            b.move_pages(MoveSet::Branch(head), MoveTo::Tree(t))
                .unwrap(),
            MoveOutcome::Unchanged
        );
        b.move_pages(MoveSet::Branch(head), MoveTo::OwnTree(TabPlacement::End))
            .unwrap();
        let state = b
            .tree_states()
            .unwrap()
            .into_iter()
            .find(|s| s.root == TreeId(head))
            .unwrap();
        assert_eq!(state.name, None);
        assert_eq!(state.place(), Place::Tab { pinned: false });
        let states = b.tree_states().unwrap();
        assert_eq!(
            b.move_pages(MoveSet::Branch(head), MoveTo::OwnTree(TabPlacement::End))
                .unwrap(),
            MoveOutcome::Unchanged
        );
        assert_eq!(b.tree_states().unwrap(), states);
    }

    #[test]
    fn move_branch_refusals_and_choices_use_the_same_forest() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let head = follow_child(&mut b, "head");
        let leaf = follow_child(&mut b, "leaf");
        let waiting = b.queue_link(a, url("waiting"), source("waiting")).unwrap();
        let t = follow(&mut b, "t", NavigationTarget::Root);
        let settled = follow_child(&mut b, "settled");
        b.put_away_branches(&[settled]).unwrap();
        let put_away = follow(&mut b, "put-away", NavigationTarget::Root);
        b.place_tree(TreeId(put_away), Move::History).unwrap();
        let shelf = follow(&mut b, "shelf", NavigationTarget::Root);
        b.place_tree(TreeId(shelf), Move::Shelf(Slot::End)).unwrap();
        let gone = VisitId(Ulid::new());
        for (h, to) in [
            (gone, MoveTo::Page(t)),
            (head, MoveTo::Page(gone)),
            (head, MoveTo::Tree(TreeId(gone))),
            (head, MoveTo::Page(head)),
            (head, MoveTo::Page(leaf)),
            (head, MoveTo::Page(a)),
            (head, MoveTo::Page(waiting)),
            (head, MoveTo::Page(settled)),
            (head, MoveTo::Tree(TreeId(put_away))),
            (head, MoveTo::Tree(TreeId(shelf))),
            (waiting, MoveTo::OwnTree(TabPlacement::End)),
            (head, MoveTo::OwnTree(TabPlacement::Before(TreeId(gone)))),
            (t, MoveTo::OwnTree(TabPlacement::Before(TreeId(t)))),
        ] {
            let before = b.snapshot().unwrap();
            let states = b.tree_states().unwrap();
            assert_eq!(
                b.move_pages(MoveSet::Branch(h), to).unwrap(),
                MoveOutcome::Unchanged,
                "{h} {to:?}"
            );
            assert_eq!(b.snapshot().unwrap(), before);
            assert_eq!(b.tree_states().unwrap(), states);
        }
        let forest = forest_on(&b.connection).unwrap();
        let choices = forest.move_choices(MoveSet::Branch(head));
        assert_eq!(
            choices.trees[0].title,
            forest.tree(TreeId(t)).unwrap().title
        );
        assert!(matches!(
            forest.move_choices(MoveSet::Branch(t)).own_tree,
            Some(OwnTreeMove::Reorder(tree)) if tree == TreeId(t)
        ));
        assert_eq!(
            choices.trees.iter().map(|t| t.tree).collect::<Vec<_>>(),
            [TreeId(t)]
        );
        b.move_pages(MoveSet::Branch(t), MoveTo::Page(a)).unwrap();
        let before = b.snapshot().unwrap();
        assert_eq!(
            b.move_pages(MoveSet::Branch(head), MoveTo::Tree(TreeId(t)))
                .unwrap(),
            MoveOutcome::Unchanged
        );
        assert_eq!(b.snapshot().unwrap(), before);
        assert!(matches!(
            b.move_pages(MoveSet::Branch(head), MoveTo::Page(t))
                .unwrap(),
            MoveOutcome::BranchMoved { .. }
        ));
    }

    #[test]
    fn move_branch_waiting_root_requires_an_opened_survivor() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let waiting = b.queue_link(a, url("waiting"), source("waiting")).unwrap();
        let leaf = VisitId(Ulid::new());
        b.connection.execute("INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,'Seen',1,1)", params![leaf.to_string(),waiting.to_string(),url("leaf").as_str()]).unwrap();
        b.move_pages(MoveSet::Branch(waiting), MoveTo::OwnTree(TabPlacement::End))
            .unwrap();
        for to in [MoveTo::Page(a), MoveTo::OwnTree(TabPlacement::End)] {
            assert_eq!(
                b.move_pages(MoveSet::Branch(leaf), to).unwrap(),
                MoveOutcome::Unchanged
            );
        }
        assert!(!forest_on(&b.connection).unwrap().can_detach_branch(leaf));
        assert_eq!(b.tree_target(TreeId(waiting)).unwrap(), leaf);
        assert!(matches!(
            b.move_pages(MoveSet::Branch(waiting), MoveTo::Tree(TreeId(a)))
                .unwrap(),
            MoveOutcome::BranchMoved { .. }
        ));
    }

    #[test]
    fn move_branch_rolls_back_and_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forest.db");
        let mut b = TestBrowser::open(&path).unwrap();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let head = follow_child(&mut b, "head");
        let t = follow(&mut b, "t", NavigationTarget::Root);
        let before = b.snapshot().unwrap();
        let states = b.tree_states().unwrap();
        b.connection.execute_batch("CREATE TRIGGER reject_move BEFORE UPDATE ON tree_state BEGIN SELECT RAISE(ABORT, 'forced'); END;").unwrap();
        assert!(b
            .move_pages(MoveSet::Branch(head), MoveTo::Page(t))
            .is_err());
        assert_eq!(b.snapshot().unwrap(), before);
        assert_eq!(b.tree_states().unwrap(), states);
        b.connection
            .execute_batch("DROP TRIGGER reject_move")
            .unwrap();
        b.move_pages(MoveSet::Branch(head), MoveTo::Page(t))
            .unwrap();
        b.move_pages(MoveSet::Branch(a), MoveTo::Page(head))
            .unwrap();
        let snapshot = b.snapshot().unwrap();
        let states = b.tree_states().unwrap();
        drop(b);
        let b = Browser::open(&path).unwrap();
        assert_eq!(b.snapshot().unwrap(), snapshot);
        assert_eq!(b.tree_states().unwrap(), states);
        forest_on(&b.connection).unwrap();
    }

    #[test]
    fn seeded_move_sequences_keep_every_tree_state_valid() {
        let mut b = memory();
        let mut ids = Vec::new();
        for n in 0..5 {
            let root = follow(&mut b, &format!("root-{n}"), NavigationTarget::Root);
            ids.push(root);
            for i in 0..3 {
                ids.push(follow(
                    &mut b,
                    &format!("child-{n}-{i}"),
                    NavigationTarget::ChildOf(root),
                ));
            }
        }
        let waiting = b
            .queue_link(ids[0], url("waiting"), source("waiting"))
            .unwrap();
        let leaf = VisitId(Ulid::new());
        b.connection.execute("INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,'Seen',1,1)", params![leaf.to_string(),waiting.to_string(),url("leaf").as_str()]).unwrap();
        b.move_pages(MoveSet::Branch(waiting), MoveTo::OwnTree(TabPlacement::End))
            .unwrap();
        ids.extend([waiting, leaf]);
        b.place_tree(TreeId(ids[0]), Move::Pin(true)).unwrap();
        b.place_tree(TreeId(ids[16]), Move::Shelf(Slot::End))
            .unwrap();
        b.place_tree(TreeId(waiting), Move::History).unwrap();
        b.connection
            .execute(
                "UPDATE tree_state SET position=position+1 WHERE place='tab'",
                [],
            )
            .unwrap();
        assert!(matches!(
            b.move_pages(MoveSet::Branch(ids[1]), MoveTo::Tree(TreeId(ids[4])))
                .unwrap(),
            MoveOutcome::BranchMoved { .. }
        ));
        let mut seed = 0x726f6f74_u64;
        for _ in 0..400 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let head = ids[seed as usize % ids.len()];
            let target = ids[(seed >> 24) as usize % ids.len()];
            let to = match seed % 4 {
                0 => MoveTo::Page(target),
                1 => MoveTo::Tree(TreeId(target)),
                2 => MoveTo::OwnTree(TabPlacement::End),
                _ => MoveTo::OwnTree(TabPlacement::Before(TreeId(target))),
            };
            let what = if (seed >> 16).is_multiple_of(2) {
                MoveSet::Branch(head)
            } else {
                MoveSet::Page(head)
            };
            b.move_pages(what, to).unwrap();
            forest_on(&b.connection).unwrap();
            for (index, state) in b
                .tree_states()
                .unwrap()
                .into_iter()
                .filter(|state| state.place().is_tab())
                .enumerate()
            {
                assert!(
                    matches!(state.spot, Spot::Tab { position, .. } if position as usize == index)
                );
            }
            b.connection
                .execute("UPDATE tree_state SET last_visit_id=last_visit_id", [])
                .unwrap();
        }
    }
    #[test]
    fn moving_a_cited_branch_hides_stale_source_actions() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let mut origin = source("citation");
        origin.page_url = b.visit(a).unwrap().url;
        origin.citation_url = Some(url("comment"));
        let LinkPlan::Navigate(request) = b.follow_link(a, url("child"), origin.clone()).unwrap()
        else {
            panic!("active parent navigates in place");
        };
        b.started(request.clone()).unwrap();
        b.committed(request).unwrap();
        let child = b.current_id().unwrap().unwrap();
        assert!(forest_on(&b.connection)
            .unwrap()
            .citation_parent_matches(child));
        let t = follow(&mut b, "t", NavigationTarget::Root);
        b.move_pages(MoveSet::Branch(child), MoveTo::Page(t))
            .unwrap();
        assert!(!forest_on(&b.connection)
            .unwrap()
            .source_parent_matches(child));
        assert_eq!(b.open_citation(child).unwrap(), None);
        assert_eq!(b.visit(child).unwrap().source, Some(origin));
    }
    #[test]
    fn moving_pending_visits_keeps_committed_selection_until_commit() {
        for restore in [false, true] {
            let mut b = memory();
            let a = follow(&mut b, "a", NavigationTarget::Root);
            let head = follow_child(&mut b, "head");
            let t = follow(&mut b, "t", NavigationTarget::Root);
            let request = if restore {
                b.restore(head).unwrap()
            } else {
                b.navigate(url("pending-child"), NavigationTarget::ChildOf(head))
                    .unwrap()
            };
            let ticket = b.navigation.pending_ticket();
            b.move_pages(MoveSet::Branch(head), MoveTo::Tree(TreeId(t)))
                .unwrap();
            assert_eq!(b.current_id().unwrap(), Some(t));
            assert_eq!(b.tree_target(TreeId(t)).unwrap(), t);
            assert_eq!(b.tree_target(TreeId(a)).unwrap(), a);
            assert_eq!(b.navigation.pending_ticket(), ticket);
            b.started(request.clone()).unwrap();
            b.committed(request).unwrap();
            let committed = b.current_id().unwrap().unwrap();
            assert_eq!(
                forest_on(&b.connection).unwrap().tree_of(committed),
                Some(TreeId(t))
            );
            assert_eq!(b.tree_target(TreeId(t)).unwrap(), committed);
            if restore {
                assert_eq!(committed, head);
            } else {
                assert_eq!(b.visit(committed).unwrap().parent, Some(head));
            }
        }
    }

    #[test]
    fn move_branch_validates_untouched_tree_rows_before_commit() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let head = follow_child(&mut b, "head");
        let t = follow(&mut b, "t", NavigationTarget::Root);
        let unrelated = follow(&mut b, "unrelated", NavigationTarget::Root);
        b.connection.execute_batch(&format!("CREATE TRIGGER invalidate_unrelated AFTER UPDATE OF parent_id ON visits BEGIN DELETE FROM tree_state WHERE root_id='{unrelated}'; END;")).unwrap();
        let snapshot = b.snapshot().unwrap();
        let states = b.tree_states().unwrap();
        assert!(b
            .move_pages(MoveSet::Branch(head), MoveTo::Tree(TreeId(t)))
            .unwrap_err()
            .to_string()
            .contains("Missing tree state"));
        assert_eq!(b.snapshot().unwrap(), snapshot);
        assert_eq!(b.tree_states().unwrap(), states);
        assert_eq!(b.visit(head).unwrap().parent, Some(a));
    }

    #[test]
    fn move_single_page_lifts_children_carries_settled_fold_and_enforces_refusals() {
        let mut b = memory();
        let root = follow(&mut b, "root", NavigationTarget::Root);
        let mid = follow_child(&mut b, "mid");
        let child_a = follow_child(&mut b, "child-a");
        let child_b = follow(&mut b, "child-b", NavigationTarget::ChildOf(mid));
        let grand = follow_child(&mut b, "grand");
        let other = follow(&mut b, "other", NavigationTarget::Root);

        // Roots with >=1 child are refused for every destination, and move_choices is empty.
        for to in [
            MoveTo::Page(other),
            MoveTo::Tree(TreeId(other)),
            MoveTo::OwnTree(TabPlacement::End),
        ] {
            assert_eq!(
                b.move_pages(MoveSet::Page(root), to).unwrap(),
                MoveOutcome::Unchanged
            );
        }
        let root_choices = forest_on(&b.connection)
            .unwrap()
            .move_choices(MoveSet::Page(root));
        assert!(root_choices.parents.is_empty());
        assert!(root_choices.trees.is_empty());
        assert!(root_choices.own_tree.is_none());

        // Destination inside `mid`'s original subtree is refused (`IntoItself`).
        for target in [mid, child_a, child_b, grand] {
            assert_eq!(
                b.move_pages(MoveSet::Page(mid), MoveTo::Page(target))
                    .unwrap(),
                MoveOutcome::Unchanged
            );
        }

        // Put away `mid` so it carries `branch_settled_at = Some(mark)`, then pop out `mid` only.
        // Its lifted children inherit `branch_settled_at` so the settled fold stays intact, while
        // `mid` itself becomes unsettled and seated Active in the destination tree!
        let put = b.put_away_branches(&[mid]).unwrap().unwrap();
        let mark = put.batch.mark();
        assert_eq!(b.visit(mid).unwrap().seat, None);
        assert_eq!(
            b.move_pages(MoveSet::Page(mid), MoveTo::Page(other))
                .unwrap(),
            MoveOutcome::BranchMoved {
                tree: TreeId(other)
            }
        );
        assert_eq!(b.visit(mid).unwrap().parent, Some(other));
        assert_eq!(b.visit(mid).unwrap().branch_settled_at, None);
        assert_eq!(
            b.visit(mid).unwrap().seat.map(|m| m.seat),
            Some(Seat::Active)
        );
        assert_eq!(b.visit(child_a).unwrap().parent, Some(root));
        assert_eq!(b.visit(child_b).unwrap().parent, Some(root));
        assert_eq!(b.visit(grand).unwrap().parent, Some(child_b));
        assert_eq!(b.visit(child_a).unwrap().branch_settled_at, Some(mark));
        assert_eq!(b.visit(child_b).unwrap().branch_settled_at, Some(mark));

        // Pinned standing is preserved across MoveSet::Page detach to OwnTree, and current follows.
        b.session(SessionVerb::Pin(PageInTree {
            tree: TreeId(other),
            page: mid,
        }))
        .unwrap();
        let pinned_mark = b.visit(mid).unwrap().seat;
        let load = b.restore(mid).unwrap();
        b.started(load.clone()).unwrap();
        assert!(b.committed(load).unwrap());
        assert_eq!(
            b.move_pages(MoveSet::Page(mid), MoveTo::OwnTree(TabPlacement::End))
                .unwrap(),
            MoveOutcome::BranchMoved { tree: TreeId(mid) }
        );
        assert_eq!(b.visit(mid).unwrap().parent, None);
        assert_eq!(b.visit(mid).unwrap().seat, pinned_mark);
        assert_eq!(b.current_id().unwrap(), Some(mid));
        assert_eq!(b.tree_target(TreeId(mid)).unwrap(), mid);
        assert_eq!(b.tree_target(TreeId(other)).unwrap(), other);

        // A 0-child root can attach into another tree using whole-tree attach semantics.
        assert_eq!(
            b.move_pages(MoveSet::Page(mid), MoveTo::Page(other))
                .unwrap(),
            MoveOutcome::BranchMoved {
                tree: TreeId(other)
            }
        );
        assert_eq!(b.visit(mid).unwrap().parent, Some(other));
        assert!(b
            .tree_states()
            .unwrap()
            .iter()
            .all(|s| s.root != TreeId(mid)));
        assert_eq!(b.tree_target(TreeId(other)).unwrap(), mid);

        // Queued page cannot detach to OwnTree (`NotOpened`), but can attach under another opened page.
        let queued = b.queue_link(other, url("q"), source("other")).unwrap();
        assert_eq!(
            b.move_pages(MoveSet::Page(queued), MoveTo::OwnTree(TabPlacement::End))
                .unwrap(),
            MoveOutcome::Unchanged
        );
        assert_eq!(
            b.move_pages(MoveSet::Page(queued), MoveTo::Page(root))
                .unwrap(),
            MoveOutcome::BranchMoved { tree: TreeId(root) }
        );
        assert_eq!(b.visit(queued).unwrap().parent, Some(root));
        assert_eq!(b.visit(queued).unwrap().state, VisitState::Queued);
        assert_eq!(b.visit(queued).unwrap().seat, None);
    }

    #[test]
    fn move_single_page_counts_lifted_children_as_source_survivors_and_refuses_empty_source() {
        let mut b = memory();
        let a = follow(&mut b, "a", NavigationTarget::Root);
        let waiting = b.queue_link(a, url("waiting"), source("a")).unwrap();
        let p = VisitId(Ulid::new());
        let lifted = VisitId(Ulid::new());
        b.connection
            .execute(
                "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,'P',1,1)",
                params![p.to_string(), waiting.to_string(), url("p").as_str()],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,'Lifted',2,2)",
                params![lifted.to_string(), p.to_string(), url("lifted").as_str()],
            )
            .unwrap();
        // Detach `waiting` as its own tree: root `waiting` is Queued, `p` and `lifted` are Opened.
        b.move_pages(MoveSet::Branch(waiting), MoveTo::OwnTree(TabPlacement::End))
            .unwrap();
        // Branch move of `p` would leave 0 opened pages under `waiting` -> refused!
        assert_eq!(
            b.move_pages(MoveSet::Branch(p), MoveTo::OwnTree(TabPlacement::End))
                .unwrap(),
            MoveOutcome::Unchanged
        );
        // Single-page pop-out of `p` lifts `lifted` under `waiting`, leaving 1 opened survivor -> SUCCEEDS!
        assert_eq!(
            b.move_pages(MoveSet::Page(p), MoveTo::OwnTree(TabPlacement::End))
                .unwrap(),
            MoveOutcome::BranchMoved { tree: TreeId(p) }
        );
        assert_eq!(b.visit(lifted).unwrap().parent, Some(waiting));
        assert_eq!(b.tree_target(TreeId(waiting)).unwrap(), lifted);
        assert_eq!(b.tree_target(TreeId(p)).unwrap(), p);

        // Now `lifted` is the sole opened page under `waiting` -> single-page pop-out refused (`NothingLeft`).
        assert_eq!(
            b.move_pages(MoveSet::Page(lifted), MoveTo::OwnTree(TabPlacement::End))
                .unwrap(),
            MoveOutcome::Unchanged
        );
        assert_eq!(
            b.move_pages(MoveSet::Page(lifted), MoveTo::Page(a))
                .unwrap(),
            MoveOutcome::Unchanged
        );
    }

    #[test]
    fn matching_visits_keeps_captured_visits_and_excludes_capture_only_matches() {
        let mut b = memory();
        let both = follow(&mut b, "amber-page", NavigationTarget::Root);
        let both_url = b.visit(both).unwrap().url;
        b.title_changed(&both_url, "Amber Guide").unwrap();
        b.save_capture(
            both,
            &both_url,
            CapturePayload {
                document_url: both_url.clone(),
                citation_url: None,
                title: "Amber Guide".into(),
                text: "amber text and unique_capture_only_token".into(),
                kind: CaptureKind::Page,
            },
        )
        .unwrap();

        let capture_only = follow(&mut b, "plain-page", NavigationTarget::Root);
        let capture_only_url = b.visit(capture_only).unwrap().url;
        b.title_changed(&capture_only_url, "Plain Page").unwrap();
        b.save_capture(
            capture_only,
            &capture_only_url,
            CapturePayload {
                document_url: capture_only_url.clone(),
                citation_url: None,
                title: "Plain Page".into(),
                text: "contains secret_body_only_phrase".into(),
                kind: CaptureKind::Page,
            },
        )
        .unwrap();

        let literal_like = follow(&mut b, "percent_50", NavigationTarget::Root);
        let literal_url = b.visit(literal_like).unwrap().url;
        b.title_changed(&literal_url, "100% pure_match").unwrap();

        let visits = b.matching_visits("amber", 8).unwrap();
        assert_eq!(visits.len(), 1);
        assert_eq!(visits[0].id, both);

        let search_hits = b.search("amber").unwrap();
        let palette_hits = b.search_pages_and_captures("amber").unwrap();
        assert!(palette_hits
            .iter()
            .any(|h| h.visit == both && h.capture_id.is_none()));
        assert!(palette_hits
            .iter()
            .any(|h| h.visit == both && h.capture_id.is_some()));
        assert!(search_hits
            .iter()
            .any(|h| h.visit == both && h.capture_id.is_some()));
        assert!(!search_hits
            .iter()
            .any(|h| h.visit == both && h.capture_id.is_none()));

        assert!(b
            .matching_visits("secret_body_only_phrase", 8)
            .unwrap()
            .is_empty());
        assert!(b
            .matching_visits("unique_capture_only_token", 8)
            .unwrap()
            .is_empty());

        let escaped = b.matching_visits("100% pure_", 8).unwrap();
        assert_eq!(escaped.len(), 1);
        assert_eq!(escaped[0].id, literal_like);
        assert!(b.matching_visits("   ", 8).unwrap().is_empty());
        assert!(b.matching_visits("amber", 0).unwrap().is_empty());
    }
}
