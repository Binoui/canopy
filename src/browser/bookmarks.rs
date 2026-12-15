mod netscape;
mod order;

pub use netscape::{export_netscape_html, parse_netscape_html, NetscapeBookmark};

use super::{now_ms, places, Browser, ImportedPage, VisitId};
use crate::address::{destination, web_url, Destination};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use std::collections::{HashMap, HashSet};
use std::fmt;
use url::Url;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct BookmarkId(i64);
impl BookmarkId {
    pub fn from_raw(id: i64) -> Self {
        Self(id)
    }

    pub fn get(self) -> i64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct BookmarkUndoId(u64);
impl BookmarkUndoId {
    pub fn new(id: u64) -> Self {
        Self(id)
    }

    pub fn parse(value: &str) -> Option<Self> {
        value.parse().ok().map(Self)
    }

    pub fn wire_id(self) -> String {
        self.0.to_string()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BookmarkUrl(Url);
impl BookmarkUrl {
    pub fn parse(raw: &str) -> std::result::Result<Self, BookmarkError> {
        match destination(raw) {
            Ok(Destination::Address(url)) => Ok(Self(url)),
            _ => Err(BookmarkError::InvalidUrl),
        }
    }

    pub fn try_from_url(url: Url) -> std::result::Result<Self, BookmarkError> {
        web_url(url.as_str())
            .map(Self)
            .map_err(|_| BookmarkError::InvalidUrl)
    }

    pub fn as_url(&self) -> &Url {
        &self.0
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn into_url(self) -> Url {
        self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FolderName(String);
impl FolderName {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| Self(trimmed.to_owned()))
    }

    pub fn from_existing(raw: &str) -> Option<Self> {
        (!raw.trim().is_empty()).then(|| Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BookmarkDraft {
    pub url: BookmarkUrl,
    pub title: String,
    pub folder: Option<FolderName>,
}

impl BookmarkDraft {
    pub fn new(url: BookmarkUrl, title: &str, folder: Option<FolderName>) -> Self {
        Self {
            url,
            title: title.trim().to_owned(),
            folder,
        }
    }

    pub fn from_input(
        raw_url: &str,
        raw_title: &str,
        raw_folder: Option<&str>,
    ) -> std::result::Result<Self, BookmarkError> {
        let url = BookmarkUrl::parse(raw_url)?;
        let folder = raw_folder.and_then(FolderName::parse);
        Ok(Self::new(url, raw_title, folder))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BookmarkError {
    InvalidUrl,
    DuplicateUrl,
    NotFound,
    ChangedElsewhere,
    FolderGone,
    Stale,
}

impl BookmarkError {
    pub fn field(self) -> &'static str {
        match self {
            Self::InvalidUrl | Self::DuplicateUrl => "url",
            Self::NotFound | Self::ChangedElsewhere | Self::FolderGone | Self::Stale => "form",
        }
    }
}

impl fmt::Display for BookmarkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl => write!(f, "Enter a valid HTTP or HTTPS address."),
            Self::DuplicateUrl => write!(f, "This address is already bookmarked."),
            Self::NotFound => write!(f, "This bookmark no longer exists."),
            Self::ChangedElsewhere => {
                write!(f, "This bookmark changed elsewhere. Reopen to edit.")
            }
            Self::FolderGone => write!(f, "This folder no longer exists."),
            Self::Stale => write!(f, "Bookmarks changed while you were dragging. Try again."),
        }
    }
}

impl std::error::Error for BookmarkError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bookmark {
    pub id: BookmarkId,
    pub url: Url,
    pub title: String,
    pub folder: Option<String>,
    /// Milliseconds since the epoch. Editor snapshots only carry the editable fields.
    pub added_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum BookmarkMatch {
    Named,
    Starts,
    Mentions,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BookmarkMatches<'a> {
    pub rows: Vec<&'a Bookmark>,
    pub opens_first_in_new_tree: bool,
}

pub fn match_bookmarks<'a>(
    bookmarks: &'a [Bookmark],
    query: &str,
    limit: usize,
) -> BookmarkMatches<'a> {
    let query = query.trim();
    if query.is_empty() || limit == 0 {
        return BookmarkMatches {
            rows: Vec::new(),
            opens_first_in_new_tree: false,
        };
    }
    let needle = query.to_lowercase();
    let mut matched: Vec<_> = bookmarks
        .iter()
        .filter_map(|b| Some((b.match_query(&needle)?, b)))
        .collect();
    matched.sort_by_key(|(rank, b)| (*rank, std::cmp::Reverse(b.added_at)));
    matched.truncate(limit);
    let single_word = !query.contains(char::is_whitespace);
    let opens_first_in_new_tree = matched.first().is_some_and(|(rank, _)| match rank {
        BookmarkMatch::Named => true,
        BookmarkMatch::Starts => single_word,
        BookmarkMatch::Mentions => false,
    });
    BookmarkMatches {
        rows: matched.into_iter().map(|(_, b)| b).collect(),
        opens_first_in_new_tree,
    }
}

impl Bookmark {
    pub fn label(&self) -> &str {
        let title = self.title.trim();
        if title.is_empty() {
            self.url.host_str().unwrap_or(self.url.as_str())
        } else {
            title
        }
    }

    pub fn match_query(&self, needle: &str) -> Option<BookmarkMatch> {
        if needle.is_empty() {
            return None;
        }
        let title = self.title.trim().to_lowercase();
        if title == needle {
            Some(BookmarkMatch::Named)
        } else if title.starts_with(needle)
            || crate::naming::site_key(&self.url).starts_with(needle)
        {
            Some(BookmarkMatch::Starts)
        } else if title.contains(needle)
            || self.url.as_str().to_lowercase().contains(needle)
            || self
                .folder
                .as_ref()
                .is_some_and(|folder| folder.to_lowercase().contains(needle))
        {
            Some(BookmarkMatch::Mentions)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BookmarkSelection {
    One(BookmarkId),
    Folder(FolderName),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BookmarkSlot {
    Before(BookmarkId),
    After(BookmarkId),
    End(Option<FolderName>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Placed {
    One(Bookmark),
    Folder { from: FolderName, count: usize },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Placement {
    pub what: Placed,
    pub folder: Option<FolderName>,
    pub joined: bool,
    pub refiled: usize,
}

impl Placement {
    pub fn notice(&self) -> Option<String> {
        match &self.what {
            Placed::One(bm) if self.refiled > 0 => {
                let dest = self.folder.as_ref().map_or("Unfiled", FolderName::as_str);
                Some(format!("Moved {} to {dest}", bm.label()))
            }
            Placed::Folder { count, .. } if self.folder.is_none() => {
                Some(format!("Moved {} to Unfiled", bookmark_count(*count)))
            }
            Placed::Folder { count, .. } if self.joined => {
                let target = self.folder.as_ref().map_or("Unfiled", FolderName::as_str);
                Some(format!("Moved {} into {target}", bookmark_count(*count)))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlaceResult {
    Placed(Placement),
    Unchanged,
    Refused(BookmarkError),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum RemovalScope {
    One,
    Folder(FolderName),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RemovedRow {
    id: i64,
    url: Url,
    title: String,
    folder: Option<String>,
    position: i64,
    order_key: String,
    added_at: i64,
}

impl RemovedRow {
    fn label(&self) -> &str {
        let title = self.title.trim();
        if title.is_empty() {
            self.url.host_str().unwrap_or(self.url.as_str())
        } else {
            title
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemovedBookmarks {
    scope: RemovalScope,
    rows: Vec<RemovedRow>,
}

impl RemovedBookmarks {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn label(&self) -> String {
        match &self.scope {
            RemovalScope::One => self
                .rows
                .first()
                .map_or_else(String::new, |row| row.label().to_owned()),
            RemovalScope::Folder(name) => {
                format!(
                    "folder {} ({})",
                    name.as_str(),
                    bookmark_count(self.rows.len())
                )
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Restored {
    pub restored: usize,
    pub skipped: usize,
}

fn bookmark_count(count: usize) -> String {
    if count == 1 {
        "1 bookmark".to_owned()
    } else {
        format!("{count} bookmarks")
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AddBookmarkResult {
    Added(Bookmark),
    AlreadySaved(Bookmark),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdateBookmarkResult {
    Updated(Bookmark),
    Unchanged(Bookmark),
    AlreadySaved(Bookmark),
    ChangedElsewhere,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BookmarkToggle {
    Added(Bookmark),
    Removed(RemovedBookmarks),
    NoPage,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BookmarkAction {
    Add(BookmarkDraft),
    BookmarkCurrent,
    ToggleCurrent,
    Update {
        id: BookmarkId,
        expected: Option<Bookmark>,
        draft: BookmarkDraft,
    },
    Place {
        what: BookmarkSelection,
        to: BookmarkSlot,
    },
    Remove(BookmarkSelection),
    UndoRemove(BookmarkUndoId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BookmarkOutcome {
    Added(Bookmark),
    CurrentReady(Bookmark),
    Updated(Bookmark),
    Unchanged(Bookmark),
    AlreadySaved(Bookmark),
    ChangedElsewhere,
    Placed(Placement),
    Refused(BookmarkError),
    Removed { undo: BookmarkUndoId, label: String },
    Restored(Restored),
    NoPage,
    NoOp,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportedBookmark {
    pub url: Url,
    pub title: String,
    pub folder: String,
    pub visits: usize,
    /// Time saved in the source browser, in Unix milliseconds when available.
    pub added_at: Option<i64>,
}

impl Browser {
    pub fn bookmarks(&self) -> Result<Vec<Bookmark>> {
        let mut stmt = self.connection.prepare(
            "SELECT id,url,title,folder,added_at FROM bookmarks
             ORDER BY folder IS NOT NULL,folder,position,id",
        )?;
        let rows = stmt.query_map([], bookmark_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn bookmark(&self, id: BookmarkId) -> Result<Option<Bookmark>> {
        load_by_id(&self.connection, id)
    }

    pub fn add_bookmark(&mut self, draft: BookmarkDraft) -> Result<AddBookmarkResult> {
        let tx = self.connection.transaction()?;
        if let Some(existing) = load_by_url(&tx, draft.url.as_str())? {
            return Ok(AddBookmarkResult::AlreadySaved(existing));
        }
        let folder = draft.folder.map(FolderName::into_string);
        let url = draft.url.into_url();
        let bookmark = insert_at_end(&tx, url, draft.title, folder, now_ms()?)?;
        tx.commit()?;
        Ok(AddBookmarkResult::Added(bookmark))
    }

    pub fn is_bookmarked(&self, visit: VisitId) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM bookmarks b JOIN visits v ON v.url = b.url WHERE v.id = ?1)",
            [visit.to_string()],
            |row| row.get(0),
        )?)
    }

    pub fn bookmark_current(&mut self) -> Result<Option<Bookmark>> {
        let tx = self.connection.transaction()?;
        let Some((raw_url, title)) = current_page(&tx)? else {
            return Ok(None);
        };
        let Ok(parsed) = Url::parse(&raw_url)
            .ok()
            .and_then(|u| BookmarkUrl::try_from_url(u).ok())
            .ok_or(())
        else {
            return Ok(None);
        };
        if let Some(existing) = load_by_url(&tx, parsed.as_str())? {
            return Ok(Some(existing));
        }
        let bookmark = insert_at_end(
            &tx,
            parsed.into_url(),
            title.trim().to_owned(),
            None,
            now_ms()?,
        )?;
        tx.commit()?;
        Ok(Some(bookmark))
    }

    pub fn update_bookmark(
        &mut self,
        id: BookmarkId,
        expected: Option<&Bookmark>,
        draft: BookmarkDraft,
    ) -> Result<UpdateBookmarkResult> {
        let tx = self.connection.transaction()?;
        let Some(current) = load_full_by_id(&tx, id)? else {
            return Ok(UpdateBookmarkResult::ChangedElsewhere);
        };
        if let Some(exp) = expected {
            if current.url != exp.url || current.title != exp.title || current.folder != exp.folder
            {
                return Ok(UpdateBookmarkResult::ChangedElsewhere);
            }
        }
        let new_url = draft.url.into_url();
        let new_folder = draft.folder.map(FolderName::into_string);
        let same_url = current.url == new_url;
        if same_url && current.title == draft.title && current.folder == new_folder {
            return Ok(UpdateBookmarkResult::Unchanged(Bookmark {
                id,
                url: current.url,
                title: current.title,
                folder: current.folder,
                added_at: Some(current.added_at),
            }));
        }
        if same_url {
            if current.folder == new_folder {
                tx.execute(
                    "UPDATE bookmarks SET title=?2 WHERE id=?1",
                    params![id.0, &draft.title],
                )?;
            } else {
                let new_key = next_order_key(&tx, new_folder.as_deref())?;
                tx.execute(
                    "UPDATE bookmarks
                     SET title=?2, folder=?3, order_key=?4,
                         position=(SELECT COALESCE(MAX(position)+1,0) FROM bookmarks WHERE folder IS ?3)
                     WHERE id=?1",
                    params![id.0, &draft.title, new_folder.as_deref(), new_key],
                )?;
            }
        } else {
            if let Some(existing) = load_by_url(&tx, new_url.as_str())? {
                return Ok(UpdateBookmarkResult::AlreadySaved(existing));
            }
            let (new_pos, new_key) = if current.folder == new_folder {
                (current.position, current.order_key)
            } else {
                (
                    next_position(&tx, new_folder.as_deref())?,
                    next_order_key(&tx, new_folder.as_deref())?,
                )
            };
            rekey_bookmark_url(
                &tx,
                &RemovedRow {
                    id: id.0,
                    url: new_url.clone(),
                    title: draft.title.clone(),
                    folder: new_folder.clone(),
                    position: new_pos,
                    order_key: new_key,
                    added_at: current.added_at,
                },
            )?;
        }
        tx.commit()?;
        Ok(UpdateBookmarkResult::Updated(Bookmark {
            id,
            url: new_url,
            title: draft.title,
            folder: new_folder,
            added_at: Some(current.added_at),
        }))
    }

    pub fn toggle_current_bookmark(&mut self) -> Result<BookmarkToggle> {
        self.toggle_bookmark_at(None)
    }

    pub fn toggle_bookmark(&mut self, visit: VisitId) -> Result<BookmarkToggle> {
        self.toggle_bookmark_at(Some(visit))
    }

    fn toggle_bookmark_at(&mut self, visit: Option<VisitId>) -> Result<BookmarkToggle> {
        let tx = self.connection.transaction()?;
        let page = match visit {
            None => current_page(&tx)?,
            Some(id) => tx
                .query_row(
                    "SELECT url,title FROM visits WHERE id=?1",
                    [id.to_string()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?,
        };
        let Some((raw_url, title)) = page else {
            return Ok(BookmarkToggle::NoPage);
        };
        if let Some(removed) = load_full_by_url(&tx, &raw_url)? {
            tx.execute("DELETE FROM bookmarks WHERE id=?1", [removed.id])?;
            tx.commit()?;
            return Ok(BookmarkToggle::Removed(RemovedBookmarks {
                scope: RemovalScope::One,
                rows: vec![removed],
            }));
        }
        let Ok(parsed) = Url::parse(&raw_url)
            .ok()
            .and_then(|u| BookmarkUrl::try_from_url(u).ok())
            .ok_or(())
        else {
            return Ok(BookmarkToggle::NoPage);
        };
        let bookmark = insert_at_end(
            &tx,
            parsed.into_url(),
            title.trim().to_owned(),
            None,
            now_ms()?,
        )?;
        tx.commit()?;
        Ok(BookmarkToggle::Added(bookmark))
    }

    pub fn place_bookmarks(
        &mut self,
        what: &BookmarkSelection,
        to: &BookmarkSlot,
    ) -> Result<PlaceResult> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let order = order::Order::load(&tx)?;
        let write_plan = match order::plan(&order, what, to) {
            order::Plan::Unchanged => return Ok(PlaceResult::Unchanged),
            order::Plan::Refused(err) => return Ok(PlaceResult::Refused(err)),
            order::Plan::Write(write_plan) => write_plan,
        };
        order::write(&tx, &order, &write_plan)?;
        let placed = match what {
            BookmarkSelection::One(id) => {
                let Some(bm) = load_by_id(&tx, *id)? else {
                    return Ok(PlaceResult::Refused(BookmarkError::NotFound));
                };
                Placed::One(bm)
            }
            BookmarkSelection::Folder(from) => Placed::Folder {
                from: from.clone(),
                count: write_plan.moving_count,
            },
        };
        let folder = write_plan
            .target
            .as_deref()
            .and_then(FolderName::from_existing);
        tx.commit()?;
        Ok(PlaceResult::Placed(Placement {
            what: placed,
            folder,
            joined: write_plan.joined,
            refiled: write_plan.refiled,
        }))
    }

    pub fn remove_bookmarks(
        &mut self,
        what: &BookmarkSelection,
    ) -> Result<Option<RemovedBookmarks>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = match what {
            BookmarkSelection::One(id) => {
                let Some(row) = load_full_by_id(&tx, *id)? else {
                    return Ok(None);
                };
                tx.execute("DELETE FROM bookmarks WHERE id=?1", [id.0])?;
                RemovedBookmarks {
                    scope: RemovalScope::One,
                    rows: vec![row],
                }
            }
            BookmarkSelection::Folder(name) => {
                let rows = load_full_by_folder(&tx, name.as_str())?;
                if rows.is_empty() {
                    return Ok(None);
                }
                tx.execute("DELETE FROM bookmarks WHERE folder=?1", [name.as_str()])?;
                RemovedBookmarks {
                    scope: RemovalScope::Folder(name.clone()),
                    rows,
                }
            }
        };
        tx.commit()?;
        Ok(Some(removed))
    }

    pub fn restore_bookmarks(&mut self, removed: &RemovedBookmarks) -> Result<Restored> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut eligible = Vec::new();
        let mut skipped = 0usize;
        for row in &removed.rows {
            if load_by_url(&tx, row.url.as_str())?.is_some() {
                skipped += 1;
            } else {
                eligible.push(row);
            }
        }
        if eligible.is_empty() {
            return Ok(Restored {
                restored: 0,
                skipped,
            });
        }

        let planned = plan_restore_slots(&tx, &eligible)?;
        for entry in &planned {
            if entry.reclaim_id {
                tx.execute(
                    "INSERT INTO bookmarks(id,url,title,folder,position,order_key,added_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![
                        entry.row.id,
                        entry.row.url.as_str(),
                        &entry.row.title,
                        entry.row.folder.as_deref(),
                        entry.position,
                        &entry.order_key,
                        entry.row.added_at
                    ],
                )?;
            }
        }
        for entry in &planned {
            if !entry.reclaim_id {
                tx.execute(
                    "INSERT INTO bookmarks(url,title,folder,position,order_key,added_at)
                     VALUES(?1,?2,?3,?4,?5,?6)",
                    params![
                        entry.row.url.as_str(),
                        &entry.row.title,
                        entry.row.folder.as_deref(),
                        entry.position,
                        &entry.order_key,
                        entry.row.added_at
                    ],
                )?;
            }
        }

        tx.commit()?;
        Ok(Restored {
            restored: planned.len(),
            skipped,
        })
    }

    pub fn import_pages(
        &mut self,
        source: &str,
        pages: &[ImportedPage],
        bookmarks: &[ImportedBookmark],
    ) -> Result<usize> {
        let tx = self.connection.transaction()?;
        tx.execute("DELETE FROM imported_pages WHERE source=?1", [source])?;
        for page in pages {
            tx.execute("INSERT INTO imported_pages(source,url,title,visits,typed,last_visit) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(source,url) DO UPDATE SET title=excluded.title,visits=excluded.visits,typed=excluded.typed,last_visit=excluded.last_visit", params![source,page.url.as_str(),page.title,page.visits as i64,page.typed as i64,page.last_visit])?;
        }
        let added = append_imported(&tx, bookmarks, now_ms()?)?;
        tx.commit()?;
        Ok(added)
    }

    pub fn export_bookmarks_html(&self) -> Result<String> {
        let mut statement = self.connection.prepare(
            "SELECT url, title, folder, added_at FROM bookmarks
             ORDER BY folder IS NOT NULL, folder, position, id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?;
        let mut entries = Vec::new();
        for row in rows {
            let (raw_url, title, folder, added_at) = row?;
            let Ok(url) = Url::parse(&raw_url) else {
                continue;
            };
            entries.push(NetscapeBookmark {
                url,
                title,
                folder,
                added_at: (added_at > 0).then_some(added_at),
            });
        }
        Ok(export_netscape_html(&entries))
    }

    pub fn import_bookmarks_html(&mut self, html: &str) -> Result<usize> {
        let entries = parse_netscape_html(html);
        if entries.is_empty() {
            return Ok(0);
        }
        let fallback_now = now_ms()?;
        let tx = self.connection.transaction()?;
        let mut added = 0usize;
        for entry in &entries {
            let folder = entry
                .folder
                .as_deref()
                .map(str::trim)
                .filter(|f| !f.is_empty());
            let added_at = entry.added_at.unwrap_or(fallback_now);
            added += usize::from(append(&tx, &entry.url, &entry.title, folder, added_at)?);
        }
        tx.commit()?;
        Ok(added)
    }
}

fn current_page(tx: &Transaction<'_>) -> Result<Option<(String, String)>> {
    Ok(tx
        .query_row(
            "SELECT v.url,v.title FROM session s JOIN visits v ON v.id=s.current_id",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?)
}

fn rekey_bookmark_url(tx: &Transaction<'_>, row: &RemovedRow) -> Result<()> {
    tx.execute("DELETE FROM bookmarks WHERE id=?1", [row.id])?;
    tx.execute(
        "INSERT INTO bookmarks(id,url,title,folder,position,order_key,added_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            row.id,
            row.url.as_str(),
            &row.title,
            row.folder.as_deref(),
            row.position,
            &row.order_key,
            row.added_at
        ],
    )?;
    Ok(())
}

struct PlannedRestore<'a> {
    row: &'a RemovedRow,
    reclaim_id: bool,
    position: i64,
    order_key: String,
}

fn plan_restore_slots<'a>(
    tx: &Transaction<'_>,
    eligible: &[&'a RemovedRow],
) -> Result<Vec<PlannedRestore<'a>>> {
    let mut reserved_ids = HashSet::new();
    let mut reserved_positions: HashMap<Option<String>, HashSet<i64>> = HashMap::new();
    let mut reserved_max: HashMap<Option<String>, i64> = HashMap::new();
    let mut staged: Vec<(&'a RemovedRow, bool, Option<i64>)> = Vec::with_capacity(eligible.len());

    for &row in eligible {
        let id_taken: bool = reserved_ids.contains(&row.id)
            || tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM bookmarks WHERE id=?1)",
                [row.id],
                |r| r.get(0),
            )?;
        let reclaim_id = !id_taken;
        if reclaim_id {
            reserved_ids.insert(row.id);
        }

        let folder_reserved = reserved_positions.entry(row.folder.clone()).or_default();
        let pos_taken: bool = folder_reserved.contains(&row.position)
            || tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM bookmarks WHERE folder IS ?1 AND position=?2)",
                params![row.folder.as_deref(), row.position],
                |r| r.get(0),
            )?;
        let claimed = if pos_taken {
            None
        } else {
            folder_reserved.insert(row.position);
            reserved_max
                .entry(row.folder.clone())
                .and_modify(|max| *max = (*max).max(row.position))
                .or_insert(row.position);
            Some(row.position)
        };
        staged.push((row, reclaim_id, claimed));
    }

    let mut live_max_cache: HashMap<Option<String>, i64> = HashMap::new();
    let mut folder_keys: HashMap<Option<String>, Vec<(i64, String)>> = HashMap::new();
    let mut planned = Vec::with_capacity(staged.len());
    for (row, reclaim_id, claimed) in staged {
        let position = match claimed {
            Some(pos) => pos,
            None => {
                let live_max = match live_max_cache.get(&row.folder) {
                    Some(&val) => val,
                    None => {
                        let val: i64 = tx.query_row(
                            "SELECT COALESCE(MAX(position), -1) FROM bookmarks WHERE folder IS ?1",
                            params![row.folder.as_deref()],
                            |r| r.get(0),
                        )?;
                        live_max_cache.insert(row.folder.clone(), val);
                        val
                    }
                };
                let pos = live_max.max(reserved_max.get(&row.folder).copied().unwrap_or(-1)) + 1;
                reserved_max.insert(row.folder.clone(), pos);
                pos
            }
        };
        let entries = match folder_keys.get_mut(&row.folder) {
            Some(entries) => entries,
            None => {
                let mut stmt = tx.prepare(
                    "SELECT position, order_key FROM bookmarks WHERE folder IS ?1 ORDER BY position, id",
                )?;
                let loaded = stmt
                    .query_map(params![row.folder.as_deref()], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                folder_keys.entry(row.folder.clone()).or_insert(loaded)
            }
        };
        let insert_idx = entries.partition_point(|(pos, _)| *pos < position);
        let left_key = entries[..insert_idx]
            .iter()
            .rev()
            .find_map(|(_, k)| places::is_valid_order_key(k).then_some(k.as_str()));
        let right_key = entries[insert_idx..]
            .iter()
            .find_map(|(_, k)| places::is_valid_order_key(k).then_some(k.as_str()));
        let order_key = if places::is_valid_order_key(&row.order_key)
            && left_key.is_none_or(|l| l < row.order_key.as_str())
            && right_key.is_none_or(|r| row.order_key.as_str() < r)
        {
            row.order_key.clone()
        } else {
            let bounded_right = right_key.filter(|r| left_key.is_none_or(|l| l < *r));
            places::order_key(left_key, bounded_right)
        };
        entries.insert(insert_idx, (position, order_key.clone()));
        planned.push(PlannedRestore {
            row,
            reclaim_id,
            position,
            order_key,
        });
    }
    Ok(planned)
}

fn next_position(tx: &Transaction<'_>, folder: Option<&str>) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM bookmarks WHERE folder IS ?1",
        params![folder],
        |r| r.get(0),
    )?)
}

fn next_order_key(tx: &Transaction<'_>, folder: Option<&str>) -> Result<String> {
    let last: Option<String> = tx
        .query_row(
            "SELECT MAX(order_key) FROM bookmarks WHERE folder IS ?1 AND order_key <> ''",
            params![folder],
            |r| r.get::<_, Option<String>>(0),
        )?
        .filter(|k| places::is_valid_order_key(k));
    Ok(places::order_key(last.as_deref(), None))
}

fn insert_at_end(
    tx: &Transaction<'_>,
    url: Url,
    title: String,
    folder: Option<String>,
    now: i64,
) -> Result<Bookmark> {
    let pos = next_position(tx, folder.as_deref())?;
    let key = next_order_key(tx, folder.as_deref())?;
    tx.execute(
        "INSERT INTO bookmarks(url,title,folder,position,order_key,added_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![url.as_str(), &title, folder.as_deref(), pos, key, now],
    )?;
    let id = BookmarkId(tx.last_insert_rowid());
    Ok(Bookmark {
        id,
        url,
        title,
        folder,
        added_at: Some(now),
    })
}

fn bookmark_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Bookmark> {
    let url = Url::parse(&row.get::<_, String>(1)?).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(error))
    })?;
    Ok(Bookmark {
        id: BookmarkId(row.get(0)?),
        url,
        title: row.get(2)?,
        folder: row.get(3)?,
        added_at: row.get(4)?,
    })
}

fn load_by_url(tx: &Transaction<'_>, url: &str) -> Result<Option<Bookmark>> {
    Ok(tx
        .query_row(
            "SELECT id,url,title,folder,added_at FROM bookmarks WHERE url=?1",
            [url],
            bookmark_row,
        )
        .optional()?)
}

fn load_by_id(conn: &Connection, id: BookmarkId) -> Result<Option<Bookmark>> {
    Ok(conn
        .query_row(
            "SELECT id,url,title,folder,added_at FROM bookmarks WHERE id=?1",
            [id.0],
            bookmark_row,
        )
        .optional()?)
}

fn load_full_by_id(tx: &Transaction<'_>, id: BookmarkId) -> Result<Option<RemovedRow>> {
    let row = tx
        .query_row(
            "SELECT id,url,title,folder,position,order_key,added_at FROM bookmarks WHERE id=?1",
            [id.0],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )
        .optional()?;
    row.map(|(id, url, title, folder, position, order_key, added_at)| {
        Ok(RemovedRow {
            id,
            url: Url::parse(&url)?,
            title,
            folder,
            position,
            order_key,
            added_at,
        })
    })
    .transpose()
}

fn load_full_by_folder(tx: &Transaction<'_>, folder: &str) -> Result<Vec<RemovedRow>> {
    let mut stmt = tx.prepare(
        "SELECT id,url,title,folder,position,order_key,added_at FROM bookmarks
         WHERE folder=?1 ORDER BY position,id",
    )?;
    let rows = stmt.query_map([folder], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
        ))
    })?;
    rows.map(|row| {
        let (id, url, title, folder, position, order_key, added_at) = row?;
        Ok(RemovedRow {
            id,
            url: Url::parse(&url)?,
            title,
            folder,
            position,
            order_key,
            added_at,
        })
    })
    .collect()
}

fn load_full_by_url(tx: &Transaction<'_>, url: &str) -> Result<Option<RemovedRow>> {
    let row = tx
        .query_row(
            "SELECT id,url,title,folder,position,order_key,added_at FROM bookmarks WHERE url=?1",
            [url],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )
        .optional()?;
    row.map(|(id, url, title, folder, position, order_key, added_at)| {
        Ok(RemovedRow {
            id,
            url: Url::parse(&url)?,
            title,
            folder,
            position,
            order_key,
            added_at,
        })
    })
    .transpose()
}

fn folder_from_chrome(path: &str) -> Option<String> {
    let path = if path == "Bookmarks bar" {
        ""
    } else {
        path.strip_prefix("Bookmarks bar › ").unwrap_or(path)
    };
    (!path.trim().is_empty()).then(|| path.to_owned())
}

fn append_imported(
    tx: &Transaction<'_>,
    bookmarks: &[ImportedBookmark],
    now: i64,
) -> Result<usize> {
    let mut ordered: Vec<_> = bookmarks.iter().collect();
    ordered.sort_by_key(|b| (folder_from_chrome(&b.folder), std::cmp::Reverse(b.visits)));
    let mut added = 0;
    for b in ordered {
        added += usize::from(append(
            tx,
            &b.url,
            &b.title,
            folder_from_chrome(&b.folder).as_deref(),
            b.added_at.unwrap_or(now),
        )?);
    }
    Ok(added)
}

fn append(
    tx: &Transaction<'_>,
    url: &Url,
    title: &str,
    folder: Option<&str>,
    now: i64,
) -> Result<bool> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM bookmarks WHERE url=?1)",
        [url.as_str()],
        |r| r.get(0),
    )?;
    if exists {
        return Ok(false);
    }
    let pos = next_position(tx, folder)?;
    let key = next_order_key(tx, folder)?;
    Ok(tx.execute(
        "INSERT INTO bookmarks(url,title,folder,position,order_key,added_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![url.as_str(), title, folder, pos, key, now],
    )? > 0)
}

fn append_imported_v10(
    tx: &Transaction<'_>,
    bookmarks: &[ImportedBookmark],
    now: i64,
) -> Result<usize> {
    let mut ordered: Vec<_> = bookmarks.iter().collect();
    ordered.sort_by_key(|b| (folder_from_chrome(&b.folder), std::cmp::Reverse(b.visits)));
    let mut added = 0;
    for b in ordered {
        let folder = folder_from_chrome(&b.folder);
        added += usize::from(
            tx.execute(
                "INSERT INTO bookmarks(url,title,folder,position,added_at) SELECT ?1,?2,?3,COALESCE(MAX(position)+1,0),?4 FROM bookmarks WHERE folder IS ?3 ON CONFLICT(url) DO NOTHING",
                params![b.url.as_str(), &b.title, folder.as_deref(), now],
            )? > 0,
        );
    }
    Ok(added)
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE bookmarks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            url TEXT NOT NULL UNIQUE,
            title TEXT NOT NULL,
            folder TEXT CHECK(folder IS NULL OR length(trim(folder)) > 0),
            position INTEGER NOT NULL CHECK(position >= 0),
            added_at INTEGER NOT NULL
        );
        CREATE UNIQUE INDEX bookmarks_folder_position ON bookmarks(COALESCE(folder,''),position);",
    )?;
    let mut stmt = tx.prepare("SELECT url,MAX(title),MAX(folder),SUM(visits) FROM imported_pages WHERE folder IS NOT NULL GROUP BY url ORDER BY url")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    let mut old = Vec::new();
    let mut copied = Vec::new();
    for row in rows {
        let (raw, title, folder, visits) = row?;
        if let Ok(url) = crate::address::web_url(&raw) {
            copied.push(raw);
            old.push(ImportedBookmark {
                url,
                title,
                folder,
                visits: visits.max(0) as usize,
                added_at: None,
            });
        }
    }
    drop(stmt);
    append_imported_v10(tx, &old, now_ms()?)?;
    // Only a row that became a bookmark may go: a bookmark that is not a web address has
    // no place in the new table, and its imported row is all that is left of it.
    for raw in &copied {
        tx.execute(
            "DELETE FROM imported_pages
             WHERE url=?1 AND visits=0 AND typed=0 AND last_visit IS NULL",
            [raw],
        )?;
    }
    tx.execute_batch("ALTER TABLE imported_pages DROP COLUMN folder; PRAGMA user_version=10;")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Navigation, NavigationTarget, Visibility};

    #[test]
    fn is_bookmarked_tracks_toggle_current_bookmark() {
        let dir = tempfile::tempdir().unwrap();
        let mut browser = Browser::open(&dir.path().join("forest.sqlite3")).unwrap();
        let mut navigation = Navigation::default();
        let url = Url::parse("https://example.org/article").unwrap();
        browser
            .navigate(&mut navigation, url.clone(), NavigationTarget::Root)
            .unwrap();
        let ticket = navigation.pending_ticket().unwrap();
        navigation.started(ticket);
        assert!(browser
            .commit_load(&mut navigation, ticket, url, Visibility::Selected)
            .unwrap());
        let visit = navigation.current.as_ref().unwrap().visit;

        assert!(!browser.is_bookmarked(visit).unwrap());
        assert!(matches!(
            browser.toggle_current_bookmark().unwrap(),
            BookmarkToggle::Added(_)
        ));
        assert!(browser.is_bookmarked(visit).unwrap());
        assert!(matches!(
            browser.toggle_current_bookmark().unwrap(),
            BookmarkToggle::Removed(_)
        ));
        assert!(!browser.is_bookmarked(visit).unwrap());
    }

    fn memory() -> Browser {
        let dir = tempfile::tempdir().unwrap();
        Browser::open(&dir.path().join("db")).unwrap()
    }

    fn draft(raw_url: &str, title: &str, folder: Option<&str>) -> BookmarkDraft {
        BookmarkDraft::from_input(raw_url, title, folder).unwrap()
    }

    #[test]
    fn bookmark_url_and_folder_validation() {
        assert_eq!(
            BookmarkUrl::parse("example.org/docs").unwrap().as_str(),
            "https://example.org/docs"
        );
        assert_eq!(
            BookmarkUrl::parse("localhost:8080/a").unwrap().as_str(),
            "http://localhost:8080/a"
        );
        for bad in [
            "",
            "   ",
            "rust books",
            "javascript:alert(1)",
            "file:///etc/hosts",
        ] {
            assert_eq!(
                BookmarkUrl::parse(bad),
                Err(BookmarkError::InvalidUrl),
                "{bad}"
            );
        }
        assert_eq!(FolderName::parse("   "), None);
        assert_eq!(
            FolderName::parse("  Reading  ").unwrap().as_str(),
            "Reading"
        );
    }

    #[test]
    fn add_bookmark_handles_duplicates_and_folder_positions() {
        let mut b = memory();
        let AddBookmarkResult::Added(first) = b
            .add_bookmark(draft("https://one.test/", "  One  ", None))
            .unwrap()
        else {
            panic!("expected Added");
        };
        assert_eq!(first.title, "One");
        assert_eq!(first.folder, None);

        let AddBookmarkResult::AlreadySaved(dup) = b
            .add_bookmark(draft("https://one.test/", "Other", Some("Work")))
            .unwrap()
        else {
            panic!("expected AlreadySaved");
        };
        assert_eq!(dup, first);

        let AddBookmarkResult::Added(second) = b
            .add_bookmark(draft("https://two.test/", "Two", Some("Work")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        assert_eq!(second.folder.as_deref(), Some("Work"));
        assert_eq!(b.bookmarks().unwrap(), vec![first, second]);
    }

    #[test]
    fn update_bookmark_noop_emits_no_ledger_event() {
        let mut b = memory();
        let AddBookmarkResult::Added(bm) = b
            .add_bookmark(draft("https://noop.test/", "Noop", Some("Work")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let before: i64 = b
            .connection
            .query_row("SELECT COUNT(*) FROM sync_outbox", [], |r| r.get(0))
            .unwrap();
        let res = b
            .update_bookmark(
                bm.id,
                Some(&bm),
                draft("https://noop.test/", "Noop", Some("Work")),
            )
            .unwrap();
        assert_eq!(res, UpdateBookmarkResult::Unchanged(bm));
        let after: i64 = b
            .connection
            .query_row("SELECT COUNT(*) FROM sync_outbox", [], |r| r.get(0))
            .unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn update_bookmark_in_place_title_and_folder_move() {
        let mut b = memory();
        let AddBookmarkResult::Added(first) = b
            .add_bookmark(draft("https://a.test/", "A", Some("Work")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let AddBookmarkResult::Added(second) =
            b.add_bookmark(draft("https://b.test/", "B", None)).unwrap()
        else {
            panic!("expected Added");
        };
        let UpdateBookmarkResult::Updated(renamed) = b
            .update_bookmark(
                first.id,
                Some(&first),
                draft("https://a.test/", "A Renamed", Some("Work")),
            )
            .unwrap()
        else {
            panic!("expected Updated");
        };
        assert_eq!(renamed.id, first.id);
        assert_eq!(renamed.title, "A Renamed");
        assert_eq!(renamed.added_at, first.added_at);

        let UpdateBookmarkResult::Updated(moved) = b
            .update_bookmark(
                second.id,
                Some(&second),
                draft("https://b.test/", "B Moved", Some("Work")),
            )
            .unwrap()
        else {
            panic!("expected Updated");
        };
        assert_eq!(moved.folder.as_deref(), Some("Work"));
        assert_eq!(moved.added_at, second.added_at);
        assert_eq!(b.bookmarks().unwrap(), vec![renamed, moved]);
        b.ledger_check().unwrap();
    }

    #[test]
    fn update_bookmark_url_edit_preserves_id_position_and_checks_collision() {
        let mut b = memory();
        let AddBookmarkResult::Added(a) = b
            .add_bookmark(draft("https://a.test/", "A", Some("Work")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let AddBookmarkResult::Added(second) = b
            .add_bookmark(draft("https://b.test/", "B", Some("Work")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let collision = b
            .update_bookmark(a.id, Some(&a), draft("https://b.test/", "A", Some("Work")))
            .unwrap();
        assert_eq!(
            collision,
            UpdateBookmarkResult::AlreadySaved(second.clone())
        );

        let UpdateBookmarkResult::Updated(edited) = b
            .update_bookmark(
                a.id,
                Some(&a),
                draft("https://a2.test/", "A2", Some("Work")),
            )
            .unwrap()
        else {
            panic!("expected Updated");
        };
        assert_eq!(edited.id, a.id);
        assert_eq!(edited.added_at, a.added_at);
        assert_eq!(edited.url.as_str(), "https://a2.test/");
        assert_eq!(b.bookmarks().unwrap(), vec![edited, second]);
        b.ledger_check().unwrap();
    }

    #[test]
    fn update_bookmark_optimistic_concurrency_returns_changed_elsewhere() {
        let mut b = memory();
        let AddBookmarkResult::Added(orig) = b
            .add_bookmark(draft("https://race.test/", "Orig", None))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let UpdateBookmarkResult::Updated(_) = b
            .update_bookmark(
                orig.id,
                Some(&orig),
                draft("https://race.test/", "Other", None),
            )
            .unwrap()
        else {
            panic!("expected Updated");
        };
        let stale = b
            .update_bookmark(
                orig.id,
                Some(&orig),
                draft("https://race.test/", "Stale", None),
            )
            .unwrap();
        assert_eq!(stale, UpdateBookmarkResult::ChangedElsewhere);

        b.remove_bookmarks(&BookmarkSelection::One(orig.id))
            .unwrap();
        let missing = b
            .update_bookmark(orig.id, None, draft("https://race.test/", "Gone", None))
            .unwrap();
        assert_eq!(missing, UpdateBookmarkResult::ChangedElsewhere);
    }

    #[test]
    fn remove_and_restore_reclaims_position_and_is_idempotent() {
        let mut b = memory();
        let AddBookmarkResult::Added(first) = b
            .add_bookmark(draft("https://first.test/", "First", Some("Docs")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let AddBookmarkResult::Added(second) = b
            .add_bookmark(draft("https://second.test/", "Second", Some("Docs")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let removed = b
            .remove_bookmarks(&BookmarkSelection::One(first.id))
            .unwrap()
            .unwrap();
        assert_eq!(removed.label(), "First");
        let restored = b.restore_bookmarks(&removed).unwrap();
        assert_eq!(
            restored,
            Restored {
                restored: 1,
                skipped: 0
            }
        );
        assert_eq!(b.bookmarks().unwrap(), vec![first, second]);
        assert_eq!(
            b.restore_bookmarks(&removed).unwrap(),
            Restored {
                restored: 0,
                skipped: 1
            }
        );
        b.ledger_check().unwrap();
    }

    #[test]
    fn place_bookmarks_avoids_unique_hazard_and_preserves_order() {
        let mut b = memory();
        let AddBookmarkResult::Added(b0) = b
            .add_bookmark(draft("https://b0.test/", "B0", Some("B")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let AddBookmarkResult::Added(_b1) = b
            .add_bookmark(draft("https://b1.test/", "B1", Some("B")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let AddBookmarkResult::Added(_b2) = b
            .add_bookmark(draft("https://b2.test/", "B2", Some("B")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let AddBookmarkResult::Added(a0) = b
            .add_bookmark(draft("https://a0.test/", "A0", Some("A")))
            .unwrap()
        else {
            panic!("expected Added");
        };

        let PlaceResult::Placed(placed) = b
            .place_bookmarks(&BookmarkSelection::One(a0.id), &BookmarkSlot::Before(b0.id))
            .unwrap()
        else {
            panic!("expected Placed");
        };
        assert_eq!(placed.refiled, 1);
        assert_eq!(placed.notice().as_deref(), Some("Moved A0 to B"));
        let urls: Vec<_> = b
            .bookmarks()
            .unwrap()
            .into_iter()
            .map(|bm| (bm.url.to_string(), bm.folder))
            .collect();
        assert_eq!(
            urls,
            vec![
                ("https://a0.test/".into(), Some("B".into())),
                ("https://b0.test/".into(), Some("B".into())),
                ("https://b1.test/".into(), Some("B".into())),
                ("https://b2.test/".into(), Some("B".into())),
            ]
        );
        assert_eq!(
            b.place_bookmarks(&BookmarkSelection::One(a0.id), &BookmarkSlot::Before(b0.id))
                .unwrap(),
            PlaceResult::Unchanged
        );
        b.ledger_check().unwrap();
    }

    #[test]
    fn folder_rename_merge_unfile_and_padded_imported_folder() {
        let mut b = memory();
        b.connection
            .execute(
                "INSERT INTO bookmarks(url,title,folder,position,added_at)
                 VALUES('https://pad.test/','Pad',' Work ',0,1)",
                [],
            )
            .unwrap();
        let AddBookmarkResult::Added(existing) = b
            .add_bookmark(draft("https://docs.test/", "Docs", Some("Docs")))
            .unwrap()
        else {
            panic!("expected Added");
        };

        let padded = FolderName::from_existing(" Work ").unwrap();
        assert_eq!(padded.as_str(), " Work ");
        let PlaceResult::Placed(renamed) = b
            .place_bookmarks(
                &BookmarkSelection::Folder(padded),
                &BookmarkSlot::End(FolderName::parse("Team")),
            )
            .unwrap()
        else {
            panic!("expected Placed");
        };
        assert!(!renamed.joined);
        assert_eq!(renamed.notice(), None);
        assert_eq!(
            renamed.folder.as_ref().map(FolderName::as_str),
            Some("Team")
        );

        let PlaceResult::Placed(merged) = b
            .place_bookmarks(
                &BookmarkSelection::Folder(FolderName::from_existing("Team").unwrap()),
                &BookmarkSlot::End(FolderName::parse("Docs")),
            )
            .unwrap()
        else {
            panic!("expected Placed");
        };
        assert!(merged.joined);
        assert_eq!(
            merged.notice().as_deref(),
            Some("Moved 1 bookmark into Docs")
        );
        let docs_urls: Vec<_> = b
            .bookmarks()
            .unwrap()
            .into_iter()
            .map(|bm| (bm.url.to_string(), bm.folder))
            .collect();
        assert_eq!(
            docs_urls,
            vec![
                (existing.url.to_string(), Some("Docs".into())),
                ("https://pad.test/".into(), Some("Docs".into())),
            ]
        );

        let PlaceResult::Placed(unfiled) = b
            .place_bookmarks(
                &BookmarkSelection::Folder(FolderName::from_existing("Docs").unwrap()),
                &BookmarkSlot::End(None),
            )
            .unwrap()
        else {
            panic!("expected Placed");
        };
        assert_eq!(
            unfiled.notice().as_deref(),
            Some("Moved 2 bookmarks to Unfiled")
        );
        assert!(b.bookmarks().unwrap().iter().all(|bm| bm.folder.is_none()));
        assert_eq!(
            b.place_bookmarks(
                &BookmarkSelection::Folder(FolderName::from_existing("Docs").unwrap()),
                &BookmarkSlot::End(None),
            )
            .unwrap(),
            PlaceResult::Refused(BookmarkError::FolderGone)
        );
        b.ledger_check().unwrap();
    }

    #[test]
    fn folder_remove_and_restore_handles_contested_ids_and_positions() {
        let mut b = memory();
        let AddBookmarkResult::Added(first) = b
            .add_bookmark(draft("https://f1.test/", "F1", Some("Read")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let AddBookmarkResult::Added(second) = b
            .add_bookmark(draft("https://f2.test/", "F2", Some("Read")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        let AddBookmarkResult::Added(third) = b
            .add_bookmark(draft("https://f3.test/", "F3", Some("Read")))
            .unwrap()
        else {
            panic!("expected Added");
        };

        let removed = b
            .remove_bookmarks(&BookmarkSelection::Folder(
                FolderName::from_existing("Read").unwrap(),
            ))
            .unwrap()
            .unwrap();
        assert_eq!(removed.len(), 3);
        assert_eq!(removed.label(), "folder Read (3 bookmarks)");
        assert!(b.bookmarks().unwrap().is_empty());

        b.connection
            .execute(
                "INSERT INTO bookmarks(id,url,title,folder,position,added_at)
                 VALUES(?1,'https://contest.test/','Contest','Read',0,1)",
                [first.id.get()],
            )
            .unwrap();
        b.add_bookmark(draft("https://f3.test/", "F3 New", Some("Other")))
            .unwrap();

        let res = b.restore_bookmarks(&removed).unwrap();
        assert_eq!(
            res,
            Restored {
                restored: 2,
                skipped: 1
            }
        );

        let read_rows: Vec<(BookmarkId, String, i64)> = b
            .connection
            .prepare(
                "SELECT id, url, position FROM bookmarks WHERE folder='Read' ORDER BY position",
            )
            .unwrap()
            .query_map([], |r| {
                Ok((BookmarkId::from_raw(r.get(0)?), r.get(1)?, r.get(2)?))
            })
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(read_rows[0].1, "https://contest.test/");
        assert_eq!(read_rows[0].2, 0);
        assert_eq!(read_rows[1], (second.id, "https://f2.test/".into(), 1));
        assert_eq!(read_rows[2].1, "https://f1.test/");
        assert_eq!(read_rows[2].2, 2);
        assert_ne!(read_rows[2].0, first.id);
        assert_ne!(read_rows[2].0, second.id);
        assert_eq!(third.url.as_str(), "https://f3.test/");
        b.ledger_check().unwrap();
    }

    #[test]
    fn bookmark_current_adds_or_returns_existing() {
        let mut b = memory();
        assert_eq!(b.bookmark_current().unwrap(), None);
        let root = b
            .add_roots(&[Url::parse("https://cur.test/").unwrap()])
            .unwrap()[0];
        b.connection
            .execute(
                "UPDATE session SET current_id=?1 WHERE singleton=1",
                [root.to_string()],
            )
            .unwrap();
        let added = b.bookmark_current().unwrap().unwrap();
        assert_eq!(added.url.as_str(), "https://cur.test/");
        let again = b.bookmark_current().unwrap().unwrap();
        assert_eq!(again, added);
    }

    #[test]
    fn match_bookmarks_ranks_named_starts_mentions_and_preserves_ties() {
        let mut b = memory();
        let add = |b: &mut Browser, title: &str, url: &str| {
            let AddBookmarkResult::Added(bm) = b.add_bookmark(draft(url, title, None)).unwrap()
            else {
                panic!("expected Added");
            };
            bm
        };
        let mention_first = add(&mut b, "Notes on rust", "https://notes.test/1");
        let mention_second = add(&mut b, "More rust links", "https://notes.test/2");
        let site_start = add(&mut b, "Documentation", "https://www.rust-lang.org/learn");
        let title_start = add(&mut b, "Rust Book", "https://doc.example.org/book");
        let exact = add(&mut b, "Rust", "https://elsewhere.example/");
        let mut all = b.bookmarks().unwrap();
        for bookmark in &mut all {
            bookmark.added_at = Some(100);
        }
        all[1].added_at = Some(200);
        all[1].folder = Some("Reference".into());

        let single = match_bookmarks(&all, "rust", 8);
        let ids: Vec<_> = single.rows.iter().map(|bm| bm.id).collect();
        assert_eq!(
            ids,
            vec![
                exact.id,
                site_start.id,
                title_start.id,
                mention_second.id,
                mention_first.id,
            ]
        );
        assert!(single.opens_first_in_new_tree);

        let one_word_start = match_bookmarks(&all, "rus", 8);
        assert_eq!(one_word_start.rows[0].id, site_start.id);
        assert!(one_word_start.opens_first_in_new_tree);

        let multi_word_start = match_bookmarks(&all, "notes on", 8);
        assert_eq!(multi_word_start.rows[0].id, mention_first.id);
        assert!(!multi_word_start.opens_first_in_new_tree);

        let multi_word_exact = match_bookmarks(&all, "rust book", 8);
        assert_eq!(multi_word_exact.rows[0].id, title_start.id);
        assert!(multi_word_exact.opens_first_in_new_tree);

        let mention_only = match_bookmarks(&all, "links", 8);
        assert_eq!(mention_only.rows[0].id, mention_second.id);
        assert!(!mention_only.opens_first_in_new_tree);

        let folder = match_bookmarks(&all, "reference", 8);
        assert_eq!(folder.rows, [&all[1]]);
        assert!(!folder.opens_first_in_new_tree);

        assert_eq!(
            match_bookmarks(&all, "   ", 8),
            BookmarkMatches {
                rows: Vec::new(),
                opens_first_in_new_tree: false,
            }
        );
        assert_eq!(
            match_bookmarks(&all, "rust", 0),
            BookmarkMatches {
                rows: Vec::new(),
                opens_first_in_new_tree: false,
            }
        );
        assert_eq!(exact.match_query(""), None);
    }

    #[test]
    fn bookmark_lookup_by_id_returns_present_or_none() {
        let mut b = memory();
        let AddBookmarkResult::Added(saved) = b
            .add_bookmark(draft("https://lookup.test/", "Lookup", Some("Work")))
            .unwrap()
        else {
            panic!("expected Added");
        };
        assert_eq!(b.bookmark(saved.id).unwrap(), Some(saved.clone()));
        b.remove_bookmarks(&BookmarkSelection::One(saved.id))
            .unwrap();
        assert_eq!(b.bookmark(saved.id).unwrap(), None);
        assert_eq!(b.bookmark(BookmarkId::from_raw(999_999)).unwrap(), None);
    }

    #[test]
    fn netscape_html_db_import_preserves_nested_folders_and_decodes_entities() {
        let html = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DL><p>
  <DT><A HREF="https://root.example/" ADD_DATE="1700000000">Root &copy; 2026 &mdash; Guide</A>
  <DT><H3>Bookmarks bar</H3>
  <DL><p>
    <DT><A HREF="https://bar.example/">Bar &nbsp; Link</A>
    <DT><H3>R&amp;D</H3>
    <DL><p>
      <DT><A HREF="https://rd.example/" ADD_DATE="1700000010">Notes &#x2013; &#169; Lab&trade;</A>
    </DL><p>
  </DL><p>
</DL><p>"#;

        let mut db = memory();
        assert_eq!(db.import_bookmarks_html(html).unwrap(), 3);

        let all = db.bookmarks().unwrap();
        assert_eq!(all.len(), 3);

        let by_url = |url: &str| {
            all.iter()
                .find(|bm| bm.url.as_str() == url)
                .unwrap_or_else(|| panic!("missing {url}"))
        };
        assert_eq!(by_url("https://root.example/").folder, None);
        assert_eq!(by_url("https://root.example/").title, "Root © 2026 — Guide");
        assert_eq!(
            by_url("https://bar.example/").folder.as_deref(),
            Some("Bookmarks bar")
        );
        assert_eq!(by_url("https://bar.example/").title, "Bar \u{00a0} Link");
        assert_eq!(
            by_url("https://rd.example/").folder.as_deref(),
            Some("Bookmarks bar › R&D")
        );
        assert_eq!(by_url("https://rd.example/").title, "Notes – © Lab™");

        let exported = db.export_bookmarks_html().unwrap();
        let mut round_trip = memory();
        assert_eq!(round_trip.import_bookmarks_html(&exported).unwrap(), 3);
        let rt_all = round_trip.bookmarks().unwrap();
        let rt_rd = rt_all
            .iter()
            .find(|bm| bm.url.as_str() == "https://rd.example/")
            .unwrap();
        assert_eq!(rt_rd.folder.as_deref(), Some("Bookmarks bar › R&D"));
        assert_eq!(rt_rd.title, "Notes – © Lab™");
    }
}
