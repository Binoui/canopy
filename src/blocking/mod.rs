pub mod engine;
pub mod fetch;
pub mod lists;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, RwLock,
    },
    time::SystemTime,
};

use adblock::Engine;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use url::Url;

use crate::{
    address::{web_url, WebOrigin},
    atomic_file,
};

pub use lists::{Manifest, Record, Source, DEFAULT_BLOCKLISTS};

pub const SETTINGS_FILE: &str = "content-blocking";
pub const LISTS_FOLDER: &str = "blocklists";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub on: bool,
    pub unblocked: BTreeSet<WebOrigin>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            on: true,
            unblocked: BTreeSet::new(),
        }
    }
}

impl Settings {
    pub fn load(file: &Path) -> Self {
        let value: Value = fs::read(file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let unblocked = value["unblocked"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|site| {
                let raw = site.as_str()?;
                let origin = WebOrigin::of(&web_url(raw).ok()?)?;
                (origin.as_str() == raw).then_some(origin)
            })
            .collect();
        Self {
            on: value["on"].as_bool().unwrap_or(true),
            unblocked,
        }
    }

    pub fn save(&self, file: &Path) -> Result<()> {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        let unblocked: Vec<_> = self.unblocked.iter().map(WebOrigin::as_str).collect();
        let bytes = serde_json::to_vec(&json!({"on": self.on, "unblocked": unblocked}))?;
        atomic_file::write(file, bytes).context("Could not save content blocking preferences.")
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum Site {
    Web(WebOrigin),
    #[default]
    Other,
}

impl Site {
    pub fn of(url: Option<&Url>) -> Self {
        url.and_then(WebOrigin::of).map_or(Self::Other, Self::Web)
    }
}

#[derive(Default)]
pub struct TopSite {
    committed: Site,
    loading: Option<Site>,
}

pub enum Top {
    Loading(Site),
    Committed(Site),
    Ended,
}

impl TopSite {
    pub fn report(&mut self, top: Top) {
        match top {
            Top::Loading(site) => self.loading = Some(site),
            Top::Committed(site) => {
                self.committed = site;
                self.loading = None;
            }
            Top::Ended => self.loading = None,
        }
    }

    pub fn effective(&self) -> &Site {
        self.loading.as_ref().unwrap_or(&self.committed)
    }
}

pub fn wanted(settings: &Settings, available: bool, site: &Site) -> bool {
    settings.on
        && available
        && !matches!(site, Site::Web(origin) if settings.unblocked.contains(origin))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockingStatus {
    pub on: bool,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshOutcome {
    Disabled,
    AlreadyRunning,
    NotDue,
    Updated { lists: usize },
    Failed { message: String, has_filters: bool },
}

pub struct BlockingPrefs {
    settings_file: PathBuf,
    settings: Arc<RwLock<Arc<Settings>>>,
    engine: Arc<RwLock<Option<Arc<Engine>>>>,
    refreshing: Arc<AtomicBool>,
}

impl BlockingPrefs {
    pub fn status(&self) -> BlockingStatus {
        let on = read_settings(&self.settings).on;
        let has_engine = read_engine(&self.engine).is_some();
        let detail = (on && !has_engine && self.refreshing.load(Ordering::Acquire))
            .then(|| "Preparing lists…".to_owned());
        BlockingStatus { on, detail }
    }

    pub fn site_blocking(&self, url: &Url) -> Option<bool> {
        let settings = read_settings(&self.settings);
        if !settings.on {
            return None;
        }
        let origin = WebOrigin::of(url)?;
        Some(!settings.unblocked.contains(&origin))
    }

    pub fn set_on(&mut self, on: bool) -> Result<bool> {
        let current = read_settings(&self.settings);
        if current.on == on {
            return Ok(false);
        }
        let next = Settings {
            on,
            unblocked: current.unblocked.clone(),
        };
        next.save(&self.settings_file)?;
        *self
            .settings
            .write()
            .unwrap_or_else(|poison| poison.into_inner()) = Arc::new(next);
        Ok(true)
    }

    pub fn set_site(&mut self, origin: WebOrigin, on: bool) -> Result<bool> {
        let current = read_settings(&self.settings);
        if !current.on {
            return Ok(false);
        }
        let mut next = (*current).clone();
        let changed = if on {
            next.unblocked.remove(&origin)
        } else {
            next.unblocked.insert(origin)
        };
        if !changed {
            return Ok(false);
        }
        next.save(&self.settings_file)?;
        *self
            .settings
            .write()
            .unwrap_or_else(|poison| poison.into_inner()) = Arc::new(next);
        Ok(true)
    }
}

/// Read-only subresource matcher safe to call directly on Chromium's IO thread.
#[derive(Clone)]
pub struct RequestBlocker {
    settings: Arc<RwLock<Arc<Settings>>>,
    engine: Arc<RwLock<Option<Arc<Engine>>>>,
}

impl RequestBlocker {
    pub fn blocks_subresource(
        &self,
        top_url: &str,
        url: &str,
        method: &str,
        sec_fetch_dest: Option<&str>,
        accept: Option<&str>,
    ) -> bool {
        let settings = read_settings(&self.settings);
        if !settings.on {
            return false;
        }
        let Ok(parsed_top) = web_url(top_url) else {
            return false;
        };
        let Some(origin) = WebOrigin::of(&parsed_top) else {
            return false;
        };
        if settings.unblocked.contains(&origin) {
            return false;
        }
        let Some(engine) = read_engine(&self.engine) else {
            return false;
        };
        if web_url(url).is_err() {
            return false;
        }
        let rtype = engine::infer_resource_type(url, sec_fetch_dest, accept);
        adblock::request::Request::new(url, top_url, rtype, method)
            .map(|request| engine.check_network_request(&request).should_block())
            .unwrap_or(false)
    }
}

pub struct BlocklistRefresher {
    folder: PathBuf,
    sources: Vec<Source>,
    settings: Arc<RwLock<Arc<Settings>>>,
    engine: Arc<RwLock<Option<Arc<Engine>>>>,
    refreshing: Arc<AtomicBool>,
}

struct RefreshingGuard(Arc<AtomicBool>);

impl Drop for RefreshingGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl BlocklistRefresher {
    pub fn load_cached(&self) -> bool {
        if !read_settings(&self.settings).on || self.sources.is_empty() {
            return false;
        }
        let manifest = Manifest::load(&self.folder);
        let identifiers: Vec<&str> = self
            .sources
            .iter()
            .filter_map(|source| {
                manifest
                    .0
                    .get(&source.id)
                    .map(|record| record.identifier.as_str())
            })
            .collect();
        if identifiers.is_empty() {
            return false;
        }
        let key = engine::cache_key(&identifiers);
        let Some(compiled) = engine::load_cache(&self.folder, &key) else {
            return false;
        };
        *self
            .engine
            .write()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(Arc::new(compiled));
        engine::prune_stale_caches(&self.folder, Some(&key));
        true
    }

    pub fn refresh_if_due(&self, now: SystemTime) -> RefreshOutcome {
        if !read_settings(&self.settings).on || self.sources.is_empty() {
            return RefreshOutcome::Disabled;
        }
        if self
            .refreshing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return RefreshOutcome::AlreadyRunning;
        }
        let _guard = RefreshingGuard(self.refreshing.clone());

        let mut manifest = Manifest::load(&self.folder);
        let had_engine = read_engine(&self.engine).is_some();
        let sources_dir = self.folder.join("sources");

        let mut due_sources = Vec::new();
        for source in &self.sources {
            let current = manifest.0.get(&source.id);
            let missing_file = current.is_none_or(|record| {
                !sources_dir
                    .join(format!("{}.txt", record.identifier))
                    .is_file()
            });
            if lists::due(current, now) || missing_file {
                due_sources.push(source.clone());
            }
        }

        if due_sources.is_empty() && (had_engine || self.load_cached()) {
            return RefreshOutcome::NotDue;
        }

        let mut fetched_texts: BTreeMap<String, String> = BTreeMap::new();
        let mut fetched_records: BTreeMap<String, Record> = BTreeMap::new();
        let mut failures = Vec::new();

        for source in &due_sources {
            if !read_settings(&self.settings).on {
                return RefreshOutcome::Disabled;
            }
            match fetch_and_store(&sources_dir, source, now) {
                Ok((record, text)) => {
                    fetched_texts.insert(record.identifier.clone(), text);
                    fetched_records.insert(source.id.clone(), record);
                }
                Err(error) => failures
                    .push(format!("{}: {error:#}", source.name()).replace(['\n', '\r'], " ")),
            }
        }

        let updated_any = !fetched_records.is_empty();
        if updated_any {
            let mut next_manifest = manifest.clone();
            for (source_id, record) in fetched_records {
                next_manifest.0.insert(source_id, record);
            }
            if let Err(error) = next_manifest.save(&self.folder) {
                failures.push(format!("Could not save the list catalog: {error:#}"));
            } else {
                manifest = next_manifest;
            }
        }

        let mut active_ids = Vec::new();
        let mut active_texts = Vec::new();
        for source in &self.sources {
            let Some(record) = manifest.0.get(&source.id) else {
                continue;
            };
            if let Some(text) = fetched_texts.get(&record.identifier) {
                active_ids.push(record.identifier.as_str());
                active_texts.push(text.clone());
            } else {
                let path = sources_dir.join(format!("{}.txt", record.identifier));
                match fs::read(&path).and_then(|bytes| {
                    lists::validate_adblock_text(bytes)
                        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))
                }) {
                    Ok(text) => {
                        active_ids.push(record.identifier.as_str());
                        active_texts.push(text);
                    }
                    Err(error) => failures
                        .push(format!("{}: {error:#}", source.name()).replace(['\n', '\r'], " ")),
                }
            }
        }

        let active_count = active_texts.len();
        if active_count > 0 && (updated_any || !had_engine) {
            let compiled = engine::compile(&active_texts);
            let key = engine::cache_key(&active_ids);
            if let Err(error) = engine::save_cache(&self.folder, &key, &compiled) {
                eprintln!("Canopy: could not cache compiled blocklists: {error:#}");
            }
            *self
                .engine
                .write()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(Arc::new(compiled));
            engine::prune_stale_caches(&self.folder, Some(&key));
            let keep_sources: BTreeSet<String> = manifest
                .0
                .values()
                .map(|record| record.identifier.clone())
                .collect();
            lists::prune_orphan_sources(&self.folder, &keep_sources);
        }

        let has_filters = read_engine(&self.engine).is_some();
        if !failures.is_empty() {
            RefreshOutcome::Failed {
                message: lists::round_message(&failures, has_filters),
                has_filters,
            }
        } else if active_count > 0 {
            RefreshOutcome::Updated {
                lists: active_count,
            }
        } else {
            RefreshOutcome::NotDue
        }
    }
}

fn fetch_and_store(
    sources_dir: &Path,
    source: &Source,
    now: SystemTime,
) -> Result<(Record, String)> {
    let body = fetch::fetch_list(&source.url)?;
    let text = lists::validate_adblock_text(body)?;
    fs::create_dir_all(sources_dir)?;
    let identifier = source.next_identifier();
    let path = sources_dir.join(format!("{identifier}.txt"));
    atomic_file::write(&path, text.as_bytes()).context("Could not save the list source")?;
    Ok((Record::new(identifier, now), text))
}

pub struct MobileBlocking {
    pub prefs: BlockingPrefs,
    pub blocker: RequestBlocker,
    pub refresher: BlocklistRefresher,
}

impl MobileBlocking {
    pub fn open(data_dir: &Path) -> Self {
        Self::open_with_sources(data_dir, lists::sources_for_mobile(data_dir))
    }

    pub fn open_with_sources(data_dir: &Path, sources: Vec<Source>) -> Self {
        let settings_file = data_dir.join(SETTINGS_FILE);
        let initial = Settings::load(&settings_file);
        let settings = Arc::new(RwLock::new(Arc::new(initial)));
        let engine = Arc::new(RwLock::new(None));
        let refreshing = Arc::new(AtomicBool::new(false));
        Self {
            prefs: BlockingPrefs {
                settings_file,
                settings: settings.clone(),
                engine: engine.clone(),
                refreshing: refreshing.clone(),
            },
            blocker: RequestBlocker {
                settings: settings.clone(),
                engine: engine.clone(),
            },
            refresher: BlocklistRefresher {
                folder: data_dir.join(LISTS_FOLDER),
                sources,
                settings,
                engine,
                refreshing,
            },
        }
    }

    pub fn into_parts(self) -> (BlockingPrefs, RequestBlocker, BlocklistRefresher) {
        (self.prefs, self.blocker, self.refresher)
    }
}

fn read_settings(slot: &RwLock<Arc<Settings>>) -> Arc<Settings> {
    slot.read()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

fn read_engine(slot: &RwLock<Option<Arc<Engine>>>) -> Option<Arc<Engine>> {
    slot.read()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
        time::UNIX_EPOCH,
    };

    use super::*;

    fn serve_lists(count: usize, body: &'static str) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for _ in 0..count {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    if line == "\r\n" {
                        break;
                    }
                    line.clear();
                }
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/fixture.txt"), handle)
    }

    #[test]
    fn settings_missing_or_unreadable_mean_on() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join(SETTINGS_FILE);
        assert!(Settings::load(&file).on);
        fs::create_dir(&file)?;
        assert!(Settings::load(&file).on);
        fs::remove_dir(&file)?;
        for text in ["false", "not JSON", r#"{"on":"invalid"}"#] {
            fs::write(&file, text)?;
            assert!(Settings::load(&file).on);
        }
        Ok(())
    }

    #[test]
    fn settings_round_trip_and_failed_save() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join(SETTINGS_FILE);
        let origin = WebOrigin::of(&web_url("https://example.org:8080")?).unwrap();
        let off = Settings {
            on: false,
            unblocked: BTreeSet::from([origin]),
        };
        off.save(&file)?;
        assert_eq!(Settings::load(&file), off);
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500))?;
        let save_result = Settings {
            on: true,
            unblocked: BTreeSet::new(),
        }
        .save(&file);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
        assert!(save_result.is_err());
        assert_eq!(Settings::load(&file), off);
        Ok(())
    }

    #[test]
    fn settings_drop_non_canonical_sites() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join(SETTINGS_FILE);
        fs::write(
            &file,
            r#"{"on":true,"unblocked":["https://example.org","https://example.org:443","https://example.org/path","file:///tmp",7]}"#,
        )?;
        let settings = Settings::load(&file);
        assert_eq!(settings.unblocked.len(), 1);
        assert_eq!(
            settings.unblocked.first().unwrap().as_str(),
            "https://example.org"
        );
        Ok(())
    }

    #[test]
    fn top_site_falls_back_to_the_committed_site() -> Result<()> {
        let a = web_url("http://a.test/page")?;
        let b = web_url("http://b.test/elsewhere")?;
        let mut top = TopSite::default();
        top.report(Top::Loading(Site::of(Some(&a))));
        top.report(Top::Committed(Site::of(Some(&a))));
        top.report(Top::Loading(Site::of(Some(&b))));
        assert_eq!(top.effective(), &Site::of(Some(&b)));
        top.report(Top::Ended);
        assert_eq!(top.effective(), &Site::of(Some(&a)));
        Ok(())
    }

    #[test]
    fn only_an_exact_top_origin_is_excepted() -> Result<()> {
        let excepted = web_url("https://example.org")?;
        let mut settings = Settings {
            on: true,
            unblocked: BTreeSet::from([WebOrigin::of(&excepted).unwrap()]),
        };
        assert!(!wanted(&settings, true, &Site::of(Some(&excepted))));
        for address in [
            "http://example.org",
            "https://www.example.org",
            "https://example.org:8080",
        ] {
            assert!(wanted(&settings, true, &Site::of(Some(&web_url(address)?))));
        }
        assert!(!wanted(&settings, false, &Site::Other));
        settings.on = false;
        assert!(!wanted(&settings, true, &Site::Other));
        Ok(())
    }

    #[test]
    fn request_blocker_respects_engine_global_toggle_and_exact_origin_exceptions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut prefs, blocker, refresher) =
            MobileBlocking::open_with_sources(dir.path(), Vec::new()).into_parts();

        assert!(!blocker.blocks_subresource(
            "https://news.co.uk/story",
            "https://tracker.co.uk/ad.js",
            "GET",
            Some("script"),
            None,
        ));

        let compiled = engine::compile(&[
            "[Adblock Plus 2.0]\n||tracker.co.uk^$third-party,script\n||ads.test/a.js$script\n"
                .to_owned(),
            "[Adblock Plus 2.0]\n@@||ads.test/a.js$script\n".to_owned(),
        ]);
        *refresher.engine.write().unwrap() = Some(Arc::new(compiled));

        assert!(blocker.blocks_subresource(
            "https://news.co.uk/story",
            "https://tracker.co.uk/ad.js",
            "GET",
            Some("script"),
            None,
        ));
        assert!(!blocker.blocks_subresource(
            "https://news.co.uk/story",
            "https://ads.test/a.js",
            "GET",
            Some("script"),
            None,
        ));

        let origin = WebOrigin::of(&web_url("https://news.co.uk")?).unwrap();
        assert!(prefs.set_site(origin, false)?);
        assert!(!blocker.blocks_subresource(
            "https://news.co.uk/story",
            "https://tracker.co.uk/ad.js",
            "GET",
            Some("script"),
            None,
        ));
        for other_origin in [
            "http://news.co.uk/story",
            "https://sub.news.co.uk/story",
            "https://news.co.uk:8443/story",
        ] {
            assert!(blocker.blocks_subresource(
                other_origin,
                "https://tracker.co.uk/ad.js",
                "GET",
                Some("script"),
                None,
            ));
        }

        assert!(prefs.set_on(false)?);
        assert!(!blocker.blocks_subresource(
            "https://other.co.uk/story",
            "https://tracker.co.uk/ad.js",
            "GET",
            Some("script"),
            None,
        ));
        Ok(())
    }

    #[test]
    fn refresher_fetches_caches_loads_warm_and_rebuilds_from_corrupt_dat() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (url, handle) = serve_lists(1, "[Adblock Plus 2.0]\n||ads.test^$script\n");
        let sources = lists::parse_sources(Some(&url))?;
        let now = UNIX_EPOCH + lists::MAX_AGE;

        let (_, blocker, refresher) =
            MobileBlocking::open_with_sources(dir.path(), sources.clone()).into_parts();
        assert!(!refresher.load_cached());
        assert_eq!(
            refresher.refresh_if_due(now),
            RefreshOutcome::Updated { lists: 1 }
        );
        handle.join().unwrap();
        assert!(blocker.blocks_subresource(
            "https://site.test/",
            "https://ads.test/s.js",
            "GET",
            Some("script"),
            None,
        ));
        assert_eq!(refresher.refresh_if_due(now), RefreshOutcome::NotDue);

        let (_, warm_blocker, warm_refresher) =
            MobileBlocking::open_with_sources(dir.path(), sources.clone()).into_parts();
        assert!(warm_refresher.load_cached());
        assert!(warm_blocker.blocks_subresource(
            "https://site.test/",
            "https://ads.test/s.js",
            "GET",
            Some("script"),
            None,
        ));

        let engine_dir = dir.path().join(LISTS_FOLDER).join("engine");
        for entry in fs::read_dir(&engine_dir)? {
            fs::write(entry?.path(), b"corrupted")?;
        }
        let (_, rebuilt_blocker, rebuilt_refresher) =
            MobileBlocking::open_with_sources(dir.path(), sources).into_parts();
        assert!(!rebuilt_refresher.load_cached());
        assert_eq!(
            rebuilt_refresher.refresh_if_due(now),
            RefreshOutcome::Updated { lists: 1 }
        );
        assert!(rebuilt_blocker.blocks_subresource(
            "https://site.test/",
            "https://ads.test/s.js",
            "GET",
            Some("script"),
            None,
        ));
        Ok(())
    }
}
