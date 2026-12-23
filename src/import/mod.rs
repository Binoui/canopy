use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{bail, Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::{
    address::web_url,
    browser::{ImportedBookmark, ImportedPage},
};

mod linux;
use crate::{
    address::WebOrigin,
    cookies::{Cookie, CookieDomain, SameSite},
    logins::Login,
    secret::Secret,
};
use linux::ChromeKeys;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// Chrome counts microseconds from 1601-01-01; this is that epoch in Unix milliseconds.
const CHROME_EPOCH_MS: i64 = -11_644_473_600_000;

/// Chrome's microseconds since 1601 as Unix milliseconds. Zero, never used, stays zero.
fn chrome_ms(value: i64) -> i64 {
    if value > 0 {
        value / 1000 + CHROME_EPOCH_MS
    } else {
        0
    }
}

/// Every web page in the profile's history, one entry per URL.
fn read_pages(profile: &Path) -> Result<Vec<ImportedPage>> {
    let history = profile.join("History");
    if !["History", "Bookmarks", "Cookies", "Login Data"]
        .iter()
        .any(|name| profile.join(name).is_file())
    {
        bail!(
            "{} has no Chrome History or Bookmarks file.",
            profile.display()
        );
    }
    let mut pages = HashMap::new();
    if history.is_file() {
        read_history(&history, &mut pages)
            .with_context(|| format!("Could not read {}", history.display()))?;
    }
    let mut pages: Vec<_> = pages.into_values().collect();
    pages.sort_by(|a, b| a.url.as_str().cmp(b.url.as_str()));
    Ok(pages)
}

fn read_history(path: &Path, pages: &mut HashMap<String, ImportedPage>) -> Result<()> {
    let (_snapshot, connection) = open_chrome_db(path)?;
    let mut statement = connection.prepare(
        "SELECT url, title, visit_count, typed_count, last_visit_time FROM urls WHERE hidden = 0",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let url: String = row.get(0)?;
        let Ok(url) = web_url(&url) else { continue };
        let last: i64 = row.get(4)?;
        pages.insert(
            url.to_string(),
            ImportedPage {
                url,
                title: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                visits: row.get::<_, i64>(2)?.max(0) as usize,
                typed: row.get::<_, i64>(3)?.max(0) as usize,
                last_visit: (last > 0).then(|| last / 1000 + CHROME_EPOCH_MS),
                source: None,
            },
        );
    }
    Ok(())
}

/// Reads Chrome's bookmarks separately, retaining history counts for the initial order.
fn read_bookmarks(path: &Path, pages: &[ImportedPage]) -> Result<Vec<ImportedBookmark>> {
    let mut bookmarks = Vec::new();
    let visits: HashMap<_, _> = pages.iter().map(|p| (&p.url, p.visits)).collect();
    let mut seen = HashSet::new();
    let json: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let roots = json["roots"]
        .as_object()
        .context("The Bookmarks file has no roots.")?;
    for (key, root) in roots {
        let name = match key.as_str() {
            "bookmark_bar" => "Bookmarks bar",
            "other" => "Other bookmarks",
            "synced" => "Mobile bookmarks",
            _ => continue,
        };
        let mut stack = vec![(root, name.to_owned())];
        while let Some((node, folder)) = stack.pop() {
            match node["type"].as_str() {
                Some("url") => {
                    let Some(Ok(url)) = node["url"].as_str().map(web_url) else {
                        continue;
                    };
                    let title = node["name"].as_str().unwrap_or_default().to_owned();
                    let visits = visits.get(&url).copied().unwrap_or(0);
                    if seen.insert(url.clone()) {
                        let date = &node["date_added"];
                        let added_at = date
                            .as_i64()
                            .or_else(|| date.as_str()?.parse().ok())
                            .map(chrome_ms)
                            .filter(|&ms| ms > 0);
                        bookmarks.push(ImportedBookmark {
                            url,
                            title,
                            visits,
                            folder,
                            added_at,
                        });
                    }
                }
                Some("folder") => {
                    let path = if std::ptr::eq(node, root) {
                        folder
                    } else {
                        format!("{folder} › {}", node["name"].as_str().unwrap_or_default())
                    };
                    for child in node["children"].as_array().into_iter().flatten().rev() {
                        stack.push((child, path.clone()));
                    }
                }
                _ => {}
            }
        }
    }
    Ok(bookmarks)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportError {
    SourceBusy,
    Storage,
    KeyringUnavailable,
    Undecryptable,
}
impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SourceBusy => "Chrome is writing this database. Run the import again.",
            Self::Storage => "Could not read the Chrome database.",
            Self::KeyringUnavailable => {
                "Chrome Safe Storage is unavailable. Unlock the system keyring and retry."
            }
            Self::Undecryptable => "Could not decrypt this Chrome value.",
        })
    }
}
impl std::error::Error for ImportError {}
impl From<rusqlite::Error> for ImportError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SkipReason {
    Expired,
    Partitioned,
    InsecureSameSite,
    InvalidCookie,
    Undecryptable,
    Blacklisted,
    NonHtml,
    InvalidOrigin,
    RealmMismatch,
    EmptyPassword,
    Duplicate,
}
impl SkipReason {
    /// How the import report names rows skipped for this reason.
    pub fn label(self) -> &'static str {
        match self {
            Self::Expired => "expired",
            Self::Partitioned => "partitioned third-party",
            Self::InsecureSameSite => "insecure cross-site",
            Self::InvalidCookie => "invalid",
            Self::Undecryptable => "unreadable",
            Self::Blacklisted => "never-save",
            Self::NonHtml => "not from a web form",
            Self::InvalidOrigin => "not a web address",
            Self::RealmMismatch => "for another realm",
            Self::EmptyPassword => "empty",
            Self::Duplicate => "duplicate",
        }
    }
}

pub type Section<T> = std::result::Result<Decrypted<T>, ImportError>;
pub struct Decrypted<T> {
    pub items: Vec<T>,
    pub skipped: BTreeMap<SkipReason, usize>,
}
impl<T> Default for Decrypted<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            skipped: BTreeMap::new(),
        }
    }
}
impl<T> Decrypted<T> {
    fn skip(&mut self, why: SkipReason) {
        *self.skipped.entry(why).or_default() += 1;
    }
}
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum BrowserKind {
    Chrome,
    Chromium,
    Brave,
    Firefox,
}

impl BrowserKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chrome => "Google Chrome",
            Self::Chromium => "Chromium",
            Self::Brave => "Brave",
            Self::Firefox => "Firefox",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Chromium => "chromium",
            Self::Brave => "brave",
            Self::Firefox => "firefox",
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        match raw {
            "chrome" => Some(Self::Chrome),
            "chromium" => Some(Self::Chromium),
            "brave" => Some(Self::Brave),
            "firefox" => Some(Self::Firefox),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveredProfile {
    pub browser: BrowserKind,
    pub name: String,
    pub path: PathBuf,
}

pub fn discover_profiles() -> Vec<DiscoveredProfile> {
    linux::discover_profiles()
}

pub struct ChromeProfile {
    pub bookmarks: Vec<ImportedBookmark>,
    pub name: String,
    pub source: String,
    pub pages: Vec<ImportedPage>,
    pub cookies: Section<Cookie>,
    pub logins: Section<Login>,
}

pub struct FirefoxProfile {
    pub bookmarks: Vec<ImportedBookmark>,
    pub name: String,
    pub source: String,
    pub pages: Vec<ImportedPage>,
}

pub fn chrome_profile(profile: &Path) -> Result<ChromeProfile> {
    chromium_profile(BrowserKind::Chrome, profile)
}

fn canonical_or_self(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn profile_source_id(browser: BrowserKind, profile: &Path) -> String {
    let chrome_root = (browser == BrowserKind::Chrome)
        .then(linux::standard_chrome_root)
        .flatten();
    profile_source_id_with_chrome_root(browser, profile, chrome_root.as_deref())
}

fn profile_source_id_with_chrome_root(
    browser: BrowserKind,
    profile: &Path,
    standard_chrome_root: Option<&Path>,
) -> String {
    let canonical = canonical_or_self(profile);
    let name = canonical.file_name().unwrap_or_default().to_string_lossy();
    if browser == BrowserKind::Chrome {
        if let (Some(parent), Some(root)) = (canonical.parent(), standard_chrome_root) {
            if parent == canonical_or_self(root) {
                return format!("chrome:{name}");
            }
        }
    }
    let digest = Sha256::digest(canonical.as_os_str().as_encoded_bytes());
    let mut tag = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(&mut tag, "{byte:02x}");
    }
    format!("{}:{name}#{tag}", browser.id())
}

pub fn chromium_profile(browser: BrowserKind, profile: &Path) -> Result<ChromeProfile> {
    let chrome_root = (browser == BrowserKind::Chrome)
        .then(linux::standard_chrome_root)
        .flatten();
    chromium_profile_with_chrome_root(browser, profile, chrome_root.as_deref())
}

fn chromium_profile_with_chrome_root(
    browser: BrowserKind,
    profile: &Path,
    standard_chrome_root: Option<&Path>,
) -> Result<ChromeProfile> {
    let pages = read_pages(profile)?;
    let bookmarks = if profile.join("Bookmarks").is_file() {
        read_bookmarks(&profile.join("Bookmarks"), &pages)?
    } else {
        vec![]
    };
    let name = profile
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let keys = ChromeKeys::for_browser(browser);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs() as i64;
    Ok(ChromeProfile {
        bookmarks,
        source: profile_source_id_with_chrome_root(browser, profile, standard_chrome_root),
        name,
        pages,
        cookies: read_cookies(&profile.join("Cookies"), &keys, now),
        logins: read_logins(&profile.join("Login Data"), &keys),
    })
}

pub fn firefox_profile(profile: &Path) -> Result<FirefoxProfile> {
    let places = profile.join("places.sqlite");
    if !places.is_file() {
        bail!("{} has no Firefox places.sqlite file.", profile.display());
    }
    let (_snapshot, db) = open_wal_snapshot(&places)
        .with_context(|| format!("Could not read {}", places.display()))?;
    let mut pages_map: HashMap<String, ImportedPage> = HashMap::new();
    let mut visit_counts: HashMap<i64, usize> = HashMap::new();
    {
        let mut stmt = db.prepare(
            "SELECT id, url, title, visit_count, typed, last_visit_date
             FROM moz_places
             WHERE hidden = 0",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let raw_url: String = row.get(1)?;
            let visits = row.get::<_, Option<i64>>(3)?.unwrap_or(0).max(0) as usize;
            visit_counts.insert(id, visits);
            if visits == 0 {
                continue;
            }
            let Ok(url) = web_url(&raw_url) else {
                continue;
            };
            let title = row.get::<_, Option<String>>(2)?.unwrap_or_default();
            let typed = row.get::<_, Option<i64>>(4)?.unwrap_or(0).max(0) as usize;
            let last_us = row.get::<_, Option<i64>>(5)?.unwrap_or(0);
            pages_map.insert(
                url.to_string(),
                ImportedPage {
                    url,
                    title,
                    visits,
                    typed,
                    last_visit: (last_us > 0).then_some(last_us / 1000),
                    source: None,
                },
            );
        }
    }

    let bookmarks = read_firefox_bookmarks(&db, &visit_counts)?;
    let mut pages: Vec<_> = pages_map.into_values().collect();
    pages.sort_by(|a, b| a.url.as_str().cmp(b.url.as_str()));
    let name = profile
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Ok(FirefoxProfile {
        bookmarks,
        source: profile_source_id(BrowserKind::Firefox, profile),
        name,
        pages,
    })
}

struct PrivateTempDir {
    path: PathBuf,
}

impl PrivateTempDir {
    fn create() -> std::io::Result<Self> {
        let base = std::env::temp_dir();
        let pid = std::process::id();
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        for _ in 0..64 {
            let path = base.join(format!("canopy-import-{pid}-{}", ulid::Ulid::new()));
            match builder.create(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not allocate a unique temporary directory",
        ))
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PrivateTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn create_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

fn copy_private_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    let mut reader = std::fs::File::open(src)?;
    let mut writer = create_private_file(dst)?;
    std::io::copy(&mut reader, &mut writer)?;
    Ok(())
}

fn copy_optional_private_file(src: &Path, dst: &Path) -> std::io::Result<bool> {
    let mut reader = match std::fs::File::open(src) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    let mut writer = create_private_file(dst)?;
    std::io::copy(&mut reader, &mut writer)?;
    Ok(true)
}

fn file_stamp(path: &Path) -> std::io::Result<Option<(u64, Option<std::time::SystemTime>)>> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(Some((meta.len(), meta.modified().ok()))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn open_wal_snapshot(
    path: &Path,
) -> std::result::Result<(PrivateTempDir, Connection), ImportError> {
    if !path.is_file() {
        return Err(ImportError::Storage);
    }
    let sidecar = |suffix: &str| {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        PathBuf::from(name)
    };
    let wal_src = sidecar("-wal");
    let shm_src = sidecar("-shm");

    for attempt in 0..5 {
        let snapshot = PrivateTempDir::create().map_err(|_| ImportError::Storage)?;
        let copy = snapshot.path().join("snapshot.sqlite3");
        let before = (
            file_stamp(path).map_err(|_| ImportError::Storage)?,
            file_stamp(&wal_src).map_err(|_| ImportError::Storage)?,
        );
        copy_private_file(path, &copy).map_err(|_| ImportError::Storage)?;
        copy_optional_private_file(&wal_src, &snapshot.path().join("snapshot.sqlite3-wal"))
            .map_err(|_| ImportError::Storage)?;
        copy_optional_private_file(&shm_src, &snapshot.path().join("snapshot.sqlite3-shm"))
            .map_err(|_| ImportError::Storage)?;
        let after = (
            file_stamp(path).map_err(|_| ImportError::Storage)?,
            file_stamp(&wal_src).map_err(|_| ImportError::Storage)?,
        );
        if before == after {
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE;
            if let Ok(connection) = Connection::open_with_flags(&copy, flags) {
                if connection
                    .query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
                    .is_ok_and(|s| s == "ok")
                {
                    return Ok((snapshot, connection));
                }
            }
        }
        if attempt < 4 {
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    Err(ImportError::SourceBusy)
}

fn read_firefox_bookmarks(
    db: &Connection,
    visit_counts: &HashMap<i64, usize>,
) -> Result<Vec<ImportedBookmark>> {
    struct MozFolder {
        parent: i64,
        title: String,
    }
    let mut folders: HashMap<i64, MozFolder> = HashMap::new();
    {
        let mut stmt = db.prepare("SELECT id, parent, title FROM moz_bookmarks WHERE type = 2")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let parent: i64 = row.get(1)?;
            let title = row.get::<_, Option<String>>(2)?.unwrap_or_default();
            folders.insert(id, MozFolder { parent, title });
        }
    }

    let resolve_folder = |start_parent: i64| -> String {
        let mut segments = Vec::new();
        let mut current = start_parent;
        let mut guard = 0usize;
        while current > 1 && guard < 64 {
            guard += 1;
            let Some(folder) = folders.get(&current) else {
                break;
            };
            let normalized = match folder.title.as_str() {
                "toolbar" | "Bookmarks Toolbar" => "Bookmarks bar",
                "menu" | "Bookmarks Menu" => "Bookmarks Menu",
                "unfiled" | "Other Bookmarks" => "Other bookmarks",
                "mobile" | "Mobile Bookmarks" => "Mobile bookmarks",
                other => other.trim(),
            };
            if !normalized.is_empty() && normalized != "places" {
                segments.push(normalized.to_owned());
            }
            if folder.parent == current {
                break;
            }
            current = folder.parent;
        }
        segments.reverse();
        segments.join(" › ")
    };

    let mut bookmarks = Vec::new();
    let mut seen = HashSet::new();
    let mut stmt = db.prepare(
        "SELECT b.parent, b.title, p.id, p.url, p.title, b.dateAdded
         FROM moz_bookmarks b
         JOIN moz_places p ON p.id = b.fk
         WHERE b.type = 1
         ORDER BY b.parent, b.position, b.id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let parent: i64 = row.get(0)?;
        let raw_url: String = row.get(3)?;
        let Ok(url) = web_url(&raw_url) else {
            continue;
        };
        if !seen.insert(url.clone()) {
            continue;
        }
        let place_id: i64 = row.get(2)?;
        let bm_title = row.get::<_, Option<String>>(1)?.unwrap_or_default();
        let place_title = row.get::<_, Option<String>>(4)?.unwrap_or_default();
        let title = if bm_title.trim().is_empty() {
            place_title
        } else {
            bm_title
        };
        bookmarks.push(ImportedBookmark {
            url,
            title,
            visits: visit_counts.get(&place_id).copied().unwrap_or(0),
            folder: resolve_folder(parent),
            added_at: row
                .get::<_, Option<i64>>(5)?
                .map(|us| us / 1000)
                .filter(|&ms| ms > 0),
        });
    }
    Ok(bookmarks)
}

/// The first eight bytes of a SQLite rollback journal that holds an unfinished write.
const JOURNAL_MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];

fn open_chrome_db(path: &Path) -> std::result::Result<(PrivateTempDir, Connection), ImportError> {
    if !path.is_file() {
        return Err(ImportError::Storage);
    }
    let sidecar = |suffix: &str| {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        std::path::PathBuf::from(name)
    };
    // SQLite's own hot-journal rule: a rollback journal holds an unfinished write only while
    // its header starts with the journal magic. Chrome keeps committed journals around with
    // a zeroed header (persistent journal mode), and those are safe to copy past.
    let busy = || {
        let hot_journal = std::fs::read(sidecar("-journal"))
            .is_ok_and(|journal| journal.starts_with(&JOURNAL_MAGIC));
        let wal = std::fs::metadata(sidecar("-wal")).is_ok_and(|m| m.len() > 0);
        hot_journal || wal
    };
    for attempt in 0..10 {
        let snapshot = PrivateTempDir::create().map_err(|_| ImportError::Storage)?;
        let copy = snapshot.path().join("snapshot.sqlite3");
        if !busy() && copy_private_file(path, &copy).is_ok() && !busy() {
            if let Ok(connection) =
                Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY)
            {
                if connection
                    .query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
                    .is_ok_and(|s| s == "ok")
                {
                    return Ok((snapshot, connection));
                }
            }
        }
        if attempt < 9 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    Err(ImportError::SourceBusy)
}

fn read_cookies(path: &Path, keys: &ChromeKeys, now: i64) -> Section<Cookie> {
    if !path.try_exists().map_err(|_| ImportError::Storage)? {
        return Ok(Decrypted::default());
    }
    let (_snapshot, db) = open_chrome_db(path)?;
    let version: i64 = db
        .query_row("SELECT value FROM meta WHERE key='version'", [], |r| {
            r.get::<_, String>(0)
        })?
        .parse()
        .map_err(|_| ImportError::Storage)?;
    let partitioned = db
        .prepare("PRAGMA table_info(cookies)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<std::result::Result<Vec<_>, _>>()?
        .iter()
        .any(|s| s == "top_frame_site_key");
    let sql = format!("SELECT host_key,name,path,expires_utc,is_secure,is_httponly,samesite,encrypted_value,value,{} FROM cookies",
        if partitioned { "top_frame_site_key" } else { "''" });
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    let mut out = Decrypted::default();
    while let Some(row) = rows.next()? {
        if !row.get::<_, String>(9)?.is_empty() {
            out.skip(SkipReason::Partitioned);
            continue;
        }
        let expiry: i64 = row.get(3)?;
        let expires = (expiry != 0).then_some(expiry / 1_000_000 - 11_644_473_600);
        if expires.is_some_and(|e| e <= now) {
            out.skip(SkipReason::Expired);
            continue;
        }
        let host: String = row.get(0)?;
        let encrypted: Vec<u8> = row.get(7)?;
        let value = if encrypted.is_empty() {
            Secret::new(row.get(8)?)
        } else {
            let bytes = match keys.decrypt(&encrypted) {
                Ok(bytes) => bytes,
                Err(ImportError::KeyringUnavailable) => {
                    return Err(ImportError::KeyringUnavailable)
                }
                Err(_) => {
                    out.skip(SkipReason::Undecryptable);
                    continue;
                }
            };
            let bytes = if version >= 24 {
                if bytes.get(..32) != Some(Sha256::digest(host.as_bytes()).as_slice()) {
                    out.skip(SkipReason::Undecryptable);
                    continue;
                }
                Zeroizing::new(bytes[32..].to_vec())
            } else {
                bytes
            };
            let Some(value) = Secret::from_utf8(bytes) else {
                out.skip(SkipReason::Undecryptable);
                continue;
            };
            value
        };
        let Some(domain) = CookieDomain::parse(&host) else {
            out.skip(SkipReason::InvalidCookie);
            continue;
        };
        let same_site = match row.get::<_, i64>(6)? {
            -1 | 1 => SameSite::Lax,
            2 => SameSite::Strict,
            0 => SameSite::None,
            _ => {
                out.skip(SkipReason::InvalidCookie);
                continue;
            }
        };
        let cookie = Cookie {
            domain,
            name: row.get(1)?,
            path: row.get(2)?,
            value,
            expires,
            secure: row.get(4)?,
            http_only: row.get(5)?,
            same_site,
        };
        if same_site == SameSite::None && !cookie.secure {
            out.skip(SkipReason::InsecureSameSite);
        } else if !cookie.valid() {
            out.skip(SkipReason::InvalidCookie);
        } else {
            out.items.push(cookie);
        }
    }
    Ok(out)
}

fn read_logins(path: &Path, keys: &ChromeKeys) -> Section<Login> {
    if !path.try_exists().map_err(|_| ImportError::Storage)? {
        return Ok(Decrypted::default());
    }
    let (_snapshot, db) = open_chrome_db(path)?;
    let mut stmt = db.prepare("SELECT origin_url,signon_realm,username_value,password_value,date_last_used,date_created,blacklisted_by_user,scheme FROM logins")?;
    let mut rows = stmt.query([])?;
    let mut out = Decrypted::default();
    let mut accounts = BTreeMap::new();
    while let Some(row) = rows.next()? {
        if row.get::<_, bool>(6)? {
            out.skip(SkipReason::Blacklisted);
            continue;
        }
        if row.get::<_, i64>(7)? != 0 {
            out.skip(SkipReason::NonHtml);
            continue;
        }
        let origin = url::Url::parse(&row.get::<_, String>(0)?)
            .ok()
            .and_then(|url| WebOrigin::of(&url));
        let Some(origin) = origin else {
            out.skip(SkipReason::InvalidOrigin);
            continue;
        };
        if row.get::<_, String>(1)? != format!("{}/", origin.as_str()) {
            out.skip(SkipReason::RealmMismatch);
            continue;
        }
        let encrypted: Vec<u8> = row.get(3)?;
        if encrypted.is_empty() {
            out.skip(SkipReason::EmptyPassword);
            continue;
        }
        let password = match keys
            .decrypt(&encrypted)
            .and_then(|bytes| Secret::from_utf8(bytes).ok_or(ImportError::Undecryptable))
        {
            Ok(password) => password,
            Err(ImportError::KeyringUnavailable) => return Err(ImportError::KeyringUnavailable),
            Err(_) => {
                out.skip(SkipReason::Undecryptable);
                continue;
            }
        };
        if password.expose().is_empty() {
            out.skip(SkipReason::EmptyPassword);
            continue;
        }
        let username: String = row.get(2)?;
        let rank = (row.get::<_, i64>(4)?, row.get::<_, i64>(5)?);
        let login = Login {
            origin: origin.clone(),
            username: username.clone(),
            password,
            last_used: chrome_ms(rank.0),
        };
        let key = (origin, username);
        if let Some((old, _)) = accounts.get(&key) {
            out.skip(SkipReason::Duplicate);
            if old > &rank {
                continue;
            }
        }
        accounts.insert(key, (rank, login));
    }
    out.items = accounts.into_values().map(|(_, login)| login).collect();
    Ok(out)
}

#[cfg(test)]
mod encrypted_tests {
    use super::*;
    use rusqlite::params;

    #[test]
    fn synthetic_chrome_filters_and_decrypts() {
        let dir = tempfile::tempdir().unwrap();
        let cookie_path = dir.path().join("Cookies");
        let db = Connection::open(&cookie_path).unwrap();
        db.execute_batch("CREATE TABLE meta(key TEXT,value TEXT); INSERT INTO meta VALUES('version','24');
            CREATE TABLE cookies(host_key TEXT,name TEXT,path TEXT,expires_utc INTEGER,is_secure INTEGER,is_httponly INTEGER,samesite INTEGER,encrypted_value BLOB,value TEXT,top_frame_site_key TEXT);").unwrap();
        let keys = ChromeKeys::with_v11_password(b"fake-key");
        for (name, host, expiry, secure, same_site, partition, valid_hash, tag) in [
            ("session", ".example.test", 0, true, -1, "", true, "v10"),
            (
                "persistent",
                "example.test",
                13_000_000_000_000_000_i64,
                true,
                2,
                "",
                true,
                "v11",
            ),
            ("none", "example.test", 0, true, 0, "", true, "v10"),
            ("expired", "example.test", 1, true, 1, "", true, "v10"),
            (
                "partitioned",
                "example.test",
                0,
                true,
                1,
                "https://other.test",
                true,
                "v10",
            ),
            ("insecure", "example.test", 0, false, 0, "", true, "v10"),
            ("__Host-bad", ".example.test", 0, true, 1, "", true, "v10"),
            ("hash", "example.test", 0, true, 1, "", false, "v10"),
        ] {
            let mut plain = if valid_hash {
                Sha256::digest(host.as_bytes()).to_vec()
            } else {
                vec![0; 32]
            };
            plain.extend(b"fake-cookie");
            let encrypted = linux::encrypt(
                if tag == "v10" {
                    b"peanuts"
                } else {
                    b"fake-key"
                },
                tag.as_bytes(),
                &plain,
            );
            db.execute(
                "INSERT INTO cookies VALUES(?1,?2,'/',?3,?4,1,?5,?6,'never-fallback',?7)",
                params![host, name, expiry, secure, same_site, encrypted, partition],
            )
            .unwrap();
        }
        drop(db);
        let out = read_cookies(&cookie_path, &keys, 1).unwrap();
        assert_eq!(out.items.len(), 3);
        assert!(out.items[0].value.expose() == "fake-cookie");
        assert_eq!(out.items[0].domain.dotted(), ".example.test");
        assert_eq!(out.items[0].expires, None);
        assert_eq!(out.items[0].same_site, SameSite::Lax);
        assert!(out.items[1].expires.is_some());
        assert_eq!(out.items[1].same_site, SameSite::Strict);
        assert_eq!(out.items[2].same_site, SameSite::None);
        for reason in [
            SkipReason::Expired,
            SkipReason::Partitioned,
            SkipReason::InsecureSameSite,
            SkipReason::InvalidCookie,
            SkipReason::Undecryptable,
        ] {
            assert_eq!(out.skipped.get(&reason), Some(&1));
        }

        let path = dir.path().join("Login Data");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE logins(origin_url TEXT,signon_realm TEXT,username_value TEXT,password_value BLOB,date_last_used INTEGER,date_created INTEGER,blacklisted_by_user INTEGER,scheme INTEGER)").unwrap();
        for (origin, realm, name, password, used, blacklisted, scheme, tag) in [
            (
                "https://example.test/a",
                "https://example.test/",
                "alice",
                "old-fake",
                1,
                false,
                0,
                "v10",
            ),
            (
                "https://example.test/b",
                "https://example.test/",
                "alice",
                "new-fake",
                2,
                false,
                0,
                "v11",
            ),
            (
                "https://example.test/",
                "https://example.test/",
                "bob",
                "bob-fake",
                0,
                false,
                0,
                "v10",
            ),
            (
                "https://example.test/",
                "https://example.test/",
                "blocked",
                "fake",
                0,
                true,
                0,
                "v10",
            ),
            (
                "https://example.test/",
                "https://example.test/",
                "auth",
                "fake",
                0,
                false,
                1,
                "v10",
            ),
            (
                "android://example",
                "android://example",
                "android",
                "fake",
                0,
                false,
                0,
                "v10",
            ),
            (
                "https://example.test/",
                "https://other.test/",
                "realm",
                "fake",
                0,
                false,
                0,
                "v10",
            ),
            (
                "https://example.test/",
                "https://example.test/",
                "empty",
                "",
                0,
                false,
                0,
                "v10",
            ),
        ] {
            let encrypted = linux::encrypt(
                if tag == "v10" {
                    b"peanuts"
                } else {
                    b"fake-key"
                },
                tag.as_bytes(),
                password.as_bytes(),
            );
            db.execute(
                "INSERT INTO logins VALUES(?1,?2,?3,?4,?5,0,?6,?7)",
                params![origin, realm, name, encrypted, used, blacklisted, scheme],
            )
            .unwrap();
        }
        drop(db);
        let out = read_logins(&path, &keys).unwrap();
        assert_eq!(out.items.len(), 2);
        assert!(out.items[0].password.expose() == "new-fake");
        assert!(!format!("{:?}", out.items[0]).contains("new-fake"));
        for reason in [
            SkipReason::Duplicate,
            SkipReason::Blacklisted,
            SkipReason::NonHtml,
            SkipReason::InvalidOrigin,
            SkipReason::RealmMismatch,
            SkipReason::EmptyPassword,
        ] {
            assert_eq!(out.skipped.get(&reason), Some(&1));
        }
    }

    #[test]
    fn snapshot_waits_for_a_hot_journal_or_wal_but_not_a_committed_journal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("History");
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE test(id)")
            .unwrap();
        let journal = dir.path().join("History-journal");
        let mut hot = JOURNAL_MAGIC.to_vec();
        hot.extend([0; 504]);
        std::fs::write(&journal, &hot).unwrap();
        assert!(matches!(
            open_chrome_db(&path),
            Err(ImportError::SourceBusy)
        ));
        std::fs::write(&journal, [0; 512]).unwrap();
        assert!(
            open_chrome_db(&path).is_ok(),
            "Chrome's persistent journal with a zeroed header is committed"
        );
        std::fs::remove_file(&journal).unwrap();
        let wal = dir.path().join("History-wal");
        std::fs::write(&wal, b"frames").unwrap();
        assert!(matches!(
            open_chrome_db(&path),
            Err(ImportError::SourceBusy)
        ));
        std::fs::remove_file(wal).unwrap();
        assert!(open_chrome_db(&path).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile with Chrome's `urls` schema and a Bookmarks file.
    fn profile() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let history = Connection::open(dir.path().join("History")).unwrap();
        history
            .execute_batch(
                "CREATE TABLE urls(id INTEGER PRIMARY KEY, url LONGVARCHAR, title LONGVARCHAR,
                    visit_count INTEGER DEFAULT 0 NOT NULL, typed_count INTEGER DEFAULT 0 NOT NULL,
                    last_visit_time INTEGER NOT NULL, hidden INTEGER DEFAULT 0 NOT NULL);
                 INSERT INTO urls(url, title, visit_count, typed_count, last_visit_time, hidden) VALUES
                    ('https://docs.rs/wry', 'wry - Rust', 12, 3, 13438991510813493, 0),
                    ('https://news.ycombinator.com/', 'Hacker News', 40, 9, 13438991510813493, 0),
                    ('chrome://settings/', 'Settings', 5, 5, 13438991510813493, 0),
                    ('https://hidden.example/', 'Hidden', 1, 0, 13438991510813493, 1);",
            )
            .unwrap();
        std::fs::write(
            dir.path().join("Bookmarks"),
            r#"{"roots":{
                "bookmark_bar":{"type":"folder","name":"Bookmarks bar","children":[
                    {"type":"url","name":"Rust docs: wry","url":"https://docs.rs/wry","date_added":"13344473600000000"},
                    {"type":"folder","name":"Reading","children":[
                        {"type":"url","name":"Servo","url":"https://servo.org/"},
                        {"type":"url","name":"Bad","url":"javascript:alert(1)"}]},
                    {"type":"folder","name":"Work","children":[{"type":"folder","name":"Rust","children":[{"type":"url","name":"Nested","url":"https://example.org/nested"}]}]}]},
                "other":{"type":"folder","name":"Other bookmarks","children":[{"type":"folder","name":"Y","children":[{"type":"url","name":"Other","url":"https://example.org/other"}]}]},
                "synced":{"type":"folder","name":"Mobile bookmarks","children":[{"type":"url","name":"Mobile","url":"https://example.org/mobile"}]}},
              "version":1}"#,
        )
        .unwrap();
        dir
    }

    #[test]
    fn history_only_profiles_allow_absent_but_not_invalid_optional_databases() {
        let dir = profile();
        std::fs::remove_file(dir.path().join("Bookmarks")).unwrap();
        let profile = chrome_profile(dir.path()).unwrap();
        assert_eq!(profile.pages.len(), 2);
        assert!(profile.cookies.unwrap().items.is_empty());
        assert!(profile.logins.unwrap().items.is_empty());

        for file in ["Cookies", "Login Data"] {
            Connection::open(dir.path().join(file)).unwrap();
        }
        let profile = chrome_profile(dir.path()).unwrap();
        assert_eq!(profile.pages.len(), 2);
        assert!(matches!(profile.cookies, Err(ImportError::Storage)));
        assert!(matches!(profile.logins, Err(ImportError::Storage)));
    }

    #[test]
    fn bookmarks_are_read_apart_from_history() {
        let dir = profile();
        let profile = chrome_profile(dir.path()).unwrap();
        let pages = profile.pages;
        let bookmarks = profile.bookmarks;
        let urls: Vec<_> = pages.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(
            urls,
            ["https://docs.rs/wry", "https://news.ycombinator.com/"]
        );
        let wry = &pages[0];
        assert_eq!(bookmarks[0].title, "Rust docs: wry");
        assert_eq!(bookmarks[0].added_at, Some(1_700_000_000_000));
        assert_eq!(bookmarks[1].added_at, None);
        assert_eq!((wry.visits, wry.typed), (12, 3));
        assert_eq!(bookmarks[0].folder, "Bookmarks bar");
        assert_eq!(wry.last_visit, Some(1_794_517_910_813));
        assert_eq!(bookmarks[1].folder, "Bookmarks bar › Reading");
        assert_eq!(bookmarks.len(), 5);
        assert_eq!(bookmarks[2].folder, "Bookmarks bar › Work › Rust");
        assert_eq!(bookmarks[3].folder, "Other bookmarks › Y");
        assert_eq!(bookmarks[4].folder, "Mobile bookmarks");
        assert_eq!(bookmarks[0].visits, 12);
    }

    #[test]
    fn an_empty_directory_is_not_a_profile() {
        let dir = tempfile::tempdir().unwrap();
        assert!(chrome_profile(dir.path()).is_err());
        assert!(firefox_profile(dir.path()).is_err());
    }

    #[test]
    fn firefox_places_sqlite_imports_history_and_nested_bookmarks_in_wal_mode() {
        let dir = tempfile::tempdir().unwrap();
        let places = Connection::open(dir.path().join("places.sqlite")).unwrap();
        places
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE moz_places(
                    id INTEGER PRIMARY KEY,
                    url LONGVARCHAR,
                    title LONGVARCHAR,
                    visit_count INTEGER DEFAULT 0,
                    hidden INTEGER DEFAULT 0 NOT NULL,
                    typed INTEGER DEFAULT 0 NOT NULL,
                    last_visit_date INTEGER
                 );
                 CREATE TABLE moz_bookmarks(
                    id INTEGER PRIMARY KEY,
                    type INTEGER,
                    fk INTEGER,
                    parent INTEGER,
                    position INTEGER,
                    dateAdded INTEGER,
                    title LONGVARCHAR
                 );
                 INSERT INTO moz_places(id, url, title, visit_count, hidden, typed, last_visit_date) VALUES
                    (1, 'https://mozilla.org/', 'Mozilla', 7, 0, 1, 1700000000000000),
                    (2, 'https://rust-lang.org/', 'Rust', 0, 0, 0, NULL),
                    (3, 'about:preferences', 'Settings', 3, 0, 1, 1700000000000000),
                    (4, 'https://hidden.example/', 'Hidden', 2, 1, 0, 1700000000000000);
                 INSERT INTO moz_bookmarks(id, type, fk, parent, position, title) VALUES
                    (1, 2, NULL, 0, 0, 'places'),
                    (2, 2, NULL, 1, 0, 'toolbar'),
                    (3, 2, NULL, 2, 0, 'Dev'),
                    (4, 1, 1, 2, 0, 'Mozilla Home'),
                    (5, 1, 2, 3, 0, ''),
                    (6, 1, 3, 2, 1, 'Prefs');
                 UPDATE moz_bookmarks SET dateAdded = 1600000000123456 WHERE id = 4;",
            )
            .unwrap();
        let imported = firefox_profile(dir.path()).unwrap();
        assert!(imported.source.starts_with("firefox:"));
        assert_eq!(imported.pages.len(), 1);
        assert_eq!(imported.pages[0].url.as_str(), "https://mozilla.org/");
        assert_eq!(imported.pages[0].visits, 7);
        assert_eq!(imported.pages[0].last_visit, Some(1_700_000_000_000));

        assert_eq!(imported.bookmarks.len(), 2);
        assert_eq!(imported.bookmarks[0].title, "Mozilla Home");
        assert_eq!(imported.bookmarks[0].folder, "Bookmarks bar");
        assert_eq!(imported.bookmarks[0].visits, 7);
        assert_eq!(imported.bookmarks[0].added_at, Some(1_600_000_000_123));
        assert_eq!(imported.bookmarks[1].added_at, None);
        assert_eq!(imported.bookmarks[1].title, "Rust");
        assert_eq!(imported.bookmarks[1].folder, "Bookmarks bar › Dev");
        drop(places);
    }

    #[test]
    fn chromium_and_brave_profiles_use_distinct_sources() {
        let dir = profile();
        let dir_name = dir.path().file_name().unwrap().to_string_lossy();
        let chrome = chrome_profile(dir.path()).unwrap();
        assert!(chrome.source.starts_with(&format!("chrome:{dir_name}#")));
        let brave = chromium_profile(BrowserKind::Brave, dir.path()).unwrap();
        assert!(brave.source.starts_with(&format!("brave:{dir_name}#")));
        assert_eq!(brave.bookmarks.len(), 5);
        let chromium = chromium_profile(BrowserKind::Chromium, dir.path()).unwrap();
        assert!(chromium
            .source
            .starts_with(&format!("chromium:{dir_name}#")));
        assert_eq!(chromium.pages.len(), 2);
    }

    #[test]
    fn discovers_chrome_chromium_brave_and_firefox_profiles() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".config");

        let chrome_default = config.join("google-chrome/Default");
        std::fs::create_dir_all(&chrome_default).unwrap();
        std::fs::write(chrome_default.join("Bookmarks"), "{}").unwrap();

        let chromium_p1 = config.join("chromium/Profile 1");
        std::fs::create_dir_all(&chromium_p1).unwrap();
        std::fs::write(chromium_p1.join("History"), "").unwrap();

        let brave_default = config.join("BraveSoftware/Brave-Browser/Default");
        std::fs::create_dir_all(&brave_default).unwrap();
        std::fs::write(brave_default.join("Bookmarks"), "{}").unwrap();

        let ff_root = home.path().join(".mozilla/firefox");
        let ff_prof = ff_root.join("abcd1234.default-release");
        std::fs::create_dir_all(&ff_prof).unwrap();
        std::fs::write(ff_prof.join("places.sqlite"), "").unwrap();
        std::fs::write(
            ff_root.join("profiles.ini"),
            "[Profile0]\nName=default-release\nIsRelative=1\nPath=abcd1234.default-release\n",
        )
        .unwrap();

        let found = linux::discover_profiles_in(Some(home.path()), Some(&config));
        assert_eq!(found.len(), 4);
        assert_eq!(found[0].browser, BrowserKind::Chrome);
        assert_eq!(found[0].name, "Default");
        assert_eq!(found[1].browser, BrowserKind::Chromium);
        assert_eq!(found[1].name, "Profile 1");
        assert_eq!(found[2].browser, BrowserKind::Brave);
        assert_eq!(found[2].name, "Default");
        assert_eq!(found[3].browser, BrowserKind::Firefox);
        assert_eq!(found[3].name, "default-release");
    }

    #[test]
    fn firefox_discovery_prefers_install_default_and_profile_default_over_alphabetical() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".config");
        let ff_root = home.path().join(".mozilla/firefox");

        let a_unused = ff_root.join("aaaa1111.a-unused");
        let z_active = ff_root.join("zzzz9999.z-active");
        let m_install = ff_root.join("mmmm5555.m-install");
        for dir in [&a_unused, &z_active, &m_install] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("places.sqlite"), "").unwrap();
        }

        std::fs::write(
            ff_root.join("profiles.ini"),
            "[Profile0]\nName=a-unused\nIsRelative=1\nPath=aaaa1111.a-unused\n\n\
             [Profile1]\nName=z-active\nIsRelative=1\nPath=zzzz9999.z-active\nDefault=1\n\n\
             [Profile2]\nName=m-install\nIsRelative=1\nPath=mmmm5555.m-install\n",
        )
        .unwrap();

        let found = linux::discover_profiles_in(Some(home.path()), Some(&config));
        let names: Vec<_> = found.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["z-active", "a-unused", "m-install"]);

        std::fs::write(
            ff_root.join("profiles.ini"),
            "[Install4F96D1932A9F858E]\nDefault=mmmm5555.m-install\nLocked=1\n\n\
             [Profile0]\nName=a-unused\nIsRelative=1\nPath=aaaa1111.a-unused\n\n\
             [Profile1]\nName=z-active\nIsRelative=1\nPath=zzzz9999.z-active\nDefault=1\n\n\
             [Profile2]\nName=m-install\nIsRelative=1\nPath=mmmm5555.m-install\n",
        )
        .unwrap();

        let found = linux::discover_profiles_in(Some(home.path()), Some(&config));
        let names: Vec<_> = found.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["m-install", "z-active", "a-unused"]);
    }

    #[test]
    fn same_basename_profiles_in_different_roots_get_distinct_source_ids() {
        let root_a = tempfile::tempdir().unwrap();
        let root_b = tempfile::tempdir().unwrap();
        let prof_a = root_a.path().join("default-release");
        let prof_b = root_b.path().join("default-release");
        std::fs::create_dir_all(&prof_a).unwrap();
        std::fs::create_dir_all(&prof_b).unwrap();

        let src_a = profile_source_id(BrowserKind::Firefox, &prof_a);
        let src_b = profile_source_id(BrowserKind::Firefox, &prof_b);
        assert_ne!(src_a, src_b);
        assert_eq!(src_a, profile_source_id(BrowserKind::Firefox, &prof_a));
        assert!(src_a.starts_with("firefox:default-release#"));
        assert!(src_b.starts_with("firefox:default-release#"));
    }

    #[test]
    fn standard_chrome_root_keeps_legacy_id_while_other_roots_hash() {
        let standard_root = tempfile::tempdir().unwrap();
        let other_root_a = tempfile::tempdir().unwrap();
        let other_root_b = tempfile::tempdir().unwrap();

        let std_default = standard_root.path().join("Default");
        let other_default_a = other_root_a.path().join("Default");
        let other_default_b = other_root_b.path().join("Default");
        for dir in [&std_default, &other_default_a, &other_default_b] {
            std::fs::create_dir_all(dir).unwrap();
        }

        let std_id = profile_source_id_with_chrome_root(
            BrowserKind::Chrome,
            &std_default,
            Some(standard_root.path()),
        );
        assert_eq!(std_id, "chrome:Default");

        let custom_a = profile_source_id_with_chrome_root(
            BrowserKind::Chrome,
            &other_default_a,
            Some(standard_root.path()),
        );
        let custom_b = profile_source_id_with_chrome_root(
            BrowserKind::Chrome,
            &other_default_b,
            Some(standard_root.path()),
        );
        assert!(custom_a.starts_with("chrome:Default#"));
        assert!(custom_b.starts_with("chrome:Default#"));
        assert_ne!(custom_a, custom_b);
        assert_ne!(custom_a, std_id);

        let chromium_id = profile_source_id_with_chrome_root(
            BrowserKind::Chromium,
            &std_default,
            Some(standard_root.path()),
        );
        assert!(chromium_id.starts_with("chromium:Default#"));
        let brave_id = profile_source_id_with_chrome_root(
            BrowserKind::Brave,
            &std_default,
            Some(standard_root.path()),
        );
        assert!(brave_id.starts_with("brave:Default#"));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_into_standard_chrome_root_uses_canonical_profile_basename() {
        let standard_root = tempfile::tempdir().unwrap();
        let other_root = tempfile::tempdir().unwrap();

        let real_profile = standard_root.path().join("Profile 1");
        std::fs::create_dir_all(&real_profile).unwrap();

        let alias_default = other_root.path().join("Default");
        std::os::unix::fs::symlink(&real_profile, &alias_default).unwrap();

        let id = profile_source_id_with_chrome_root(
            BrowserKind::Chrome,
            &alias_default,
            Some(standard_root.path()),
        );
        assert_eq!(id, "chrome:Profile 1");
    }

    #[test]
    fn xdg_config_home_without_home_resolves_standard_chrome_root_and_source_id() {
        struct EnvGuard {
            home: Option<std::ffi::OsString>,
            xdg: Option<std::ffi::OsString>,
        }
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match &self.home {
                    Some(v) => std::env::set_var("HOME", v),
                    None => std::env::remove_var("HOME"),
                }
                match &self.xdg {
                    Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
                    None => std::env::remove_var("XDG_CONFIG_HOME"),
                }
            }
        }

        let _guard = EnvGuard {
            home: std::env::var_os("HOME"),
            xdg: std::env::var_os("XDG_CONFIG_HOME"),
        };

        let xdg = tempfile::tempdir().unwrap();
        let chrome_root = xdg.path().join("google-chrome");
        let default_profile = chrome_root.join("Default");
        std::fs::create_dir_all(&default_profile).unwrap();
        std::fs::write(default_profile.join("Bookmarks"), "{}").unwrap();

        std::env::set_var("XDG_CONFIG_HOME", xdg.path());
        std::env::remove_var("HOME");

        assert_eq!(linux::standard_chrome_root(), Some(chrome_root));
        assert_eq!(
            profile_source_id(BrowserKind::Chrome, &default_profile),
            "chrome:Default"
        );
        let discovered = linux::discover_profiles();
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].browser, BrowserKind::Chrome);
        assert_eq!(discovered[0].name, "Default");
        assert_eq!(discovered[0].path, default_profile);
    }

    #[test]
    fn empty_custom_default_profile_leaves_standard_chrome_default_history_intact() {
        let standard_root = tempfile::tempdir().unwrap();
        let other_root = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();

        let std_default = standard_root.path().join("Default");
        let other_default = other_root.path().join("Default");
        std::fs::create_dir_all(&std_default).unwrap();
        std::fs::create_dir_all(&other_default).unwrap();

        let write_history = |dir: &Path, rows: &[(&str, &str, i64)]| {
            let path = dir.join("History");
            let _ = std::fs::remove_file(&path);
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE urls(id INTEGER PRIMARY KEY, url LONGVARCHAR, title LONGVARCHAR,
                    visit_count INTEGER DEFAULT 0 NOT NULL, typed_count INTEGER DEFAULT 0 NOT NULL,
                    last_visit_time INTEGER NOT NULL, hidden INTEGER DEFAULT 0 NOT NULL);",
            )
            .unwrap();
            for (url, title, visits) in rows {
                conn.execute(
                    "INSERT INTO urls(url, title, visit_count, typed_count, last_visit_time, hidden)
                     VALUES(?1, ?2, ?3, 0, 13438991510813493, 0)",
                    rusqlite::params![url, title, visits],
                )
                .unwrap();
            }
        };

        write_history(
            &std_default,
            &[
                ("https://kept.example/", "Kept", 5),
                ("https://removed.example/", "Removed", 3),
            ],
        );
        write_history(&other_default, &[]);

        let mut browser =
            crate::browser::Browser::open(&data_dir.path().join("forest.sqlite3")).unwrap();

        let std_before = chromium_profile_with_chrome_root(
            BrowserKind::Chrome,
            &std_default,
            Some(standard_root.path()),
        )
        .unwrap();
        assert_eq!(std_before.source, "chrome:Default");
        browser
            .import_pages(&std_before.source, &std_before.pages, &std_before.bookmarks)
            .unwrap();

        let other = chromium_profile_with_chrome_root(
            BrowserKind::Chrome,
            &other_default,
            Some(standard_root.path()),
        )
        .unwrap();
        assert!(other.source.starts_with("chrome:Default#"));
        assert!(other.pages.is_empty());
        browser
            .import_pages(&other.source, &other.pages, &other.bookmarks)
            .unwrap();

        assert_eq!(browser.search_imported("kept", 10).unwrap().len(), 1);
        assert_eq!(browser.search_imported("removed", 10).unwrap().len(), 1);

        write_history(&std_default, &[("https://kept.example/", "Kept", 5)]);
        let std_after = chromium_profile_with_chrome_root(
            BrowserKind::Chrome,
            &std_default,
            Some(standard_root.path()),
        )
        .unwrap();
        assert_eq!(std_after.source, "chrome:Default");
        browser
            .import_pages(&std_after.source, &std_after.pages, &std_after.bookmarks)
            .unwrap();

        let kept = browser.search_imported("kept", 10).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].visits, 5);
        assert!(browser.search_imported("removed", 10).unwrap().is_empty());
    }

    #[test]
    fn wal_snapshot_enforces_private_permissions_and_propagates_sidecar_errors() {
        let dir = tempfile::tempdir().unwrap();
        let places = dir.path().join("places.sqlite");
        let conn = Connection::open(&places).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(x); INSERT INTO t VALUES(1);")
            .unwrap();

        let (snapshot, _db) = open_wal_snapshot(&places).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(snapshot.path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            let db_mode = std::fs::metadata(snapshot.path().join("snapshot.sqlite3"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(db_mode, 0o600);
            let wal_copy = snapshot.path().join("snapshot.sqlite3-wal");
            if wal_copy.exists() {
                let wal_mode = std::fs::metadata(&wal_copy).unwrap().permissions().mode() & 0o777;
                assert_eq!(wal_mode, 0o600);
            }
        }
        let wal_dir_path = snapshot.path().to_path_buf();
        drop(_db);
        drop(snapshot);
        assert!(!wal_dir_path.exists());
        drop(conn);

        let chrome_db_path = dir.path().join("History");
        Connection::open(&chrome_db_path)
            .unwrap()
            .execute_batch("CREATE TABLE t(x); INSERT INTO t VALUES(1);")
            .unwrap();
        let (chrome_snapshot, chrome_conn) = open_chrome_db(&chrome_db_path).unwrap();
        let chrome_dir_path = chrome_snapshot.path().to_path_buf();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(chrome_snapshot.path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            let db_mode = std::fs::metadata(chrome_snapshot.path().join("snapshot.sqlite3"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(db_mode, 0o600);
        }
        drop(chrome_conn);
        drop(chrome_snapshot);
        assert!(!chrome_dir_path.exists());

        let broken = tempfile::tempdir().unwrap();
        let broken_places = broken.path().join("places.sqlite");
        Connection::open(&broken_places)
            .unwrap()
            .execute_batch("CREATE TABLE t(x);")
            .unwrap();
        std::fs::create_dir(broken.path().join("places.sqlite-wal")).unwrap();
        assert!(matches!(
            open_wal_snapshot(&broken_places),
            Err(ImportError::Storage)
        ));
    }
}
