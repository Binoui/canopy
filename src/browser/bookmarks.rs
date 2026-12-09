use super::{now_ms, Browser, ImportedPage, VisitId};
use crate::address::{destination, web_url, Destination};
use anyhow::Result;
use rusqlite::{params, OptionalExtension, Transaction};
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
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemovedBookmark {
    id: i64,
    url: Url,
    title: String,
    folder: Option<String>,
    position: i64,
    added_at: i64,
}

impl RemovedBookmark {
    pub fn label(&self) -> &str {
        let title = self.title.trim();
        if title.is_empty() {
            self.url.host_str().unwrap_or(self.url.as_str())
        } else {
            title
        }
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
    Removed(RemovedBookmark),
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
    Remove(BookmarkId),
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
    Removed { undo: BookmarkUndoId, label: String },
    Restored(Bookmark),
    NoPage,
    NoOp,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportedBookmark {
    pub url: Url,
    pub title: String,
    pub folder: String,
    pub visits: usize,
}

impl Browser {
    pub fn bookmarks(&self) -> Result<Vec<Bookmark>> {
        let mut stmt = self.connection.prepare(
            "SELECT id,url,title,folder FROM bookmarks
             ORDER BY folder IS NOT NULL,folder,position,id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get(2)?,
                r.get(3)?,
            ))
        })?;
        rows.map(|row| {
            let (id, url, title, folder) = row?;
            Ok(Bookmark {
                id: BookmarkId(id),
                url: Url::parse(&url)?,
                title,
                folder,
            })
        })
        .collect()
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
            }));
        }
        if same_url {
            if current.folder == new_folder {
                tx.execute(
                    "UPDATE bookmarks SET title=?2 WHERE id=?1",
                    params![id.0, &draft.title],
                )?;
            } else {
                tx.execute(
                    "UPDATE bookmarks
                     SET title=?2, folder=?3,
                         position=(SELECT COALESCE(MAX(position)+1,0) FROM bookmarks WHERE folder IS ?3)
                     WHERE id=?1",
                    params![id.0, &draft.title, new_folder.as_deref()],
                )?;
            }
        } else {
            if let Some(existing) = load_by_url(&tx, new_url.as_str())? {
                return Ok(UpdateBookmarkResult::AlreadySaved(existing));
            }
            let new_pos = if current.folder == new_folder {
                current.position
            } else {
                next_position(&tx, new_folder.as_deref())?
            };
            rekey_bookmark_url(
                &tx,
                id,
                &new_url,
                &draft.title,
                new_folder.as_deref(),
                new_pos,
                current.added_at,
            )?;
        }
        tx.commit()?;
        Ok(UpdateBookmarkResult::Updated(Bookmark {
            id,
            url: new_url,
            title: draft.title,
            folder: new_folder,
        }))
    }

    pub fn toggle_current_bookmark(&mut self) -> Result<BookmarkToggle> {
        let tx = self.connection.transaction()?;
        let Some((raw_url, title)) = current_page(&tx)? else {
            return Ok(BookmarkToggle::NoPage);
        };
        if let Some(removed) = load_full_by_url(&tx, &raw_url)? {
            tx.execute("DELETE FROM bookmarks WHERE id=?1", [removed.id])?;
            tx.commit()?;
            return Ok(BookmarkToggle::Removed(removed));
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

    pub fn remove_bookmark(&mut self, id: BookmarkId) -> Result<Option<RemovedBookmark>> {
        let tx = self.connection.transaction()?;
        let Some(removed) = load_full_by_id(&tx, id)? else {
            return Ok(None);
        };
        tx.execute("DELETE FROM bookmarks WHERE id=?1", [id.0])?;
        tx.commit()?;
        Ok(Some(removed))
    }

    pub fn restore_bookmark(&mut self, removed: &RemovedBookmark) -> Result<Option<Bookmark>> {
        let tx = self.connection.transaction()?;
        if load_by_url(&tx, removed.url.as_str())?.is_some() {
            return Ok(None);
        }
        let pos_taken: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM bookmarks WHERE folder IS ?1 AND position=?2)",
            params![removed.folder.as_deref(), removed.position],
            |r| r.get(0),
        )?;
        let position = if pos_taken {
            next_position(&tx, removed.folder.as_deref())?
        } else {
            removed.position
        };
        let id_taken: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM bookmarks WHERE id=?1)",
            [removed.id],
            |r| r.get(0),
        )?;
        let id = if id_taken {
            tx.execute(
                "INSERT INTO bookmarks(url,title,folder,position,added_at)
                 VALUES(?1,?2,?3,?4,?5)",
                params![
                    removed.url.as_str(),
                    &removed.title,
                    removed.folder.as_deref(),
                    position,
                    removed.added_at
                ],
            )?;
            BookmarkId(tx.last_insert_rowid())
        } else {
            tx.execute(
                "INSERT INTO bookmarks(id,url,title,folder,position,added_at)
                 VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    removed.id,
                    removed.url.as_str(),
                    &removed.title,
                    removed.folder.as_deref(),
                    position,
                    removed.added_at
                ],
            )?;
            BookmarkId(removed.id)
        };
        tx.commit()?;
        Ok(Some(Bookmark {
            id,
            url: removed.url.clone(),
            title: removed.title.clone(),
            folder: removed.folder.clone(),
        }))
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

fn rekey_bookmark_url(
    tx: &Transaction<'_>,
    id: BookmarkId,
    url: &Url,
    title: &str,
    folder: Option<&str>,
    position: i64,
    added_at: i64,
) -> Result<()> {
    tx.execute("DELETE FROM bookmarks WHERE id=?1", [id.0])?;
    tx.execute(
        "INSERT INTO bookmarks(id,url,title,folder,position,added_at)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![id.0, url.as_str(), title, folder, position, added_at],
    )?;
    Ok(())
}

fn next_position(tx: &Transaction<'_>, folder: Option<&str>) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM bookmarks WHERE folder IS ?1",
        params![folder],
        |r| r.get(0),
    )?)
}

fn insert_at_end(
    tx: &Transaction<'_>,
    url: Url,
    title: String,
    folder: Option<String>,
    now: i64,
) -> Result<Bookmark> {
    let pos = next_position(tx, folder.as_deref())?;
    tx.execute(
        "INSERT INTO bookmarks(url,title,folder,position,added_at) VALUES(?1,?2,?3,?4,?5)",
        params![url.as_str(), &title, folder.as_deref(), pos, now],
    )?;
    let id = BookmarkId(tx.last_insert_rowid());
    Ok(Bookmark {
        id,
        url,
        title,
        folder,
    })
}

fn load_by_url(tx: &Transaction<'_>, url: &str) -> Result<Option<Bookmark>> {
    let row = tx
        .query_row(
            "SELECT id,url,title,folder FROM bookmarks WHERE url=?1",
            [url],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                ))
            },
        )
        .optional()?;
    row.map(|(id, url, title, folder)| {
        Ok(Bookmark {
            id: BookmarkId(id),
            url: Url::parse(&url)?,
            title,
            folder,
        })
    })
    .transpose()
}

fn load_full_by_id(tx: &Transaction<'_>, id: BookmarkId) -> Result<Option<RemovedBookmark>> {
    let row = tx
        .query_row(
            "SELECT id,url,title,folder,position,added_at FROM bookmarks WHERE id=?1",
            [id.0],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?;
    row.map(|(id, url, title, folder, position, added_at)| {
        Ok(RemovedBookmark {
            id,
            url: Url::parse(&url)?,
            title,
            folder,
            position,
            added_at,
        })
    })
    .transpose()
}

fn load_full_by_url(tx: &Transaction<'_>, url: &str) -> Result<Option<RemovedBookmark>> {
    let row = tx
        .query_row(
            "SELECT id,url,title,folder,position,added_at FROM bookmarks WHERE url=?1",
            [url],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?;
    row.map(|(id, url, title, folder, position, added_at)| {
        Ok(RemovedBookmark {
            id,
            url: Url::parse(&url)?,
            title,
            folder,
            position,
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
            now,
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
    Ok(tx.execute("INSERT INTO bookmarks(url,title,folder,position,added_at) SELECT ?1,?2,?3,COALESCE(MAX(position)+1,0),?4 FROM bookmarks WHERE folder IS ?3 ON CONFLICT(url) DO NOTHING", params![url.as_str(),title,folder,now])? > 0)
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
            });
        }
    }
    drop(stmt);
    append_imported(tx, &old, now_ms()?)?;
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

        b.remove_bookmark(orig.id).unwrap();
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
        let removed = b.remove_bookmark(first.id).unwrap().unwrap();
        assert_eq!(removed.label(), "First");
        let restored = b.restore_bookmark(&removed).unwrap().unwrap();
        assert_eq!(restored, first);
        assert_eq!(b.bookmarks().unwrap(), vec![first, second]);
        assert_eq!(b.restore_bookmark(&removed).unwrap(), None);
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
}
