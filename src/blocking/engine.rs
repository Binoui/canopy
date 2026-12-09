use std::{
    fs,
    path::{Path, PathBuf},
};

use adblock::{
    lists::{FilterSet, ParseOptions, RuleTypes},
    Engine,
};
use anyhow::Result;
use sha2::{Digest, Sha256};
use url::Url;

use crate::atomic_file;

const ENGINE_FORMAT: u32 = 1;
const ADBLOCK_VERSION: &str = "0.13.6";
const MAX_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const ENGINE_SUBDIR: &str = "engine";

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<Engine>;
};

pub fn cache_key(identifiers: &[&str]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(ENGINE_FORMAT.to_le_bytes());
    hasher.update(b"\0");
    hasher.update(ADBLOCK_VERSION.as_bytes());
    hasher.update(b"\0");
    for identifier in identifiers {
        hasher.update(identifier.as_bytes());
        hasher.update(b"\0");
    }
    let digest = format!("{:x}", hasher.finalize());
    digest[..16].to_owned()
}

pub fn cache_path(folder: &Path, key: &str) -> PathBuf {
    folder.join(ENGINE_SUBDIR).join(format!("{key}.dat"))
}

pub fn compile(lists: &[String]) -> Engine {
    let mut filters = FilterSet::new(false);
    let options = ParseOptions {
        rule_types: RuleTypes::NetworkOnly,
        ..ParseOptions::default()
    };
    for list in lists {
        filters.add_filter_list(list.clone(), options);
    }
    Engine::new_with_filter_set(filters)
}

pub fn save_cache(folder: &Path, key: &str, engine: &Engine) -> Result<()> {
    fs::create_dir_all(folder.join(ENGINE_SUBDIR))?;
    let bytes = engine.serialize();
    atomic_file::write(&cache_path(folder, key), bytes)?;
    Ok(())
}

pub fn load_cache(folder: &Path, key: &str) -> Option<Engine> {
    let path = cache_path(folder, key);
    let meta = fs::metadata(&path).ok()?;
    if meta.len() > MAX_CACHE_BYTES {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    let mut engine = Engine::default();
    engine.deserialize(&bytes).ok()?;
    Some(engine)
}

pub fn prune_stale_caches(folder: &Path, keep_key: Option<&str>) {
    let dir = folder.join(ENGINE_SUBDIR);
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let is_cache = path
            .extension()
            .is_some_and(|ext| ext == "dat" || ext == "tmp");
        if is_cache
            && path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| keep_key != Some(stem))
        {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn infer_resource_type(
    url: &str,
    sec_fetch_dest: Option<&str>,
    accept: Option<&str>,
) -> &'static str {
    if let Some(dest) = sec_fetch_dest
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if let Some(mapped) = map_sec_fetch_dest(&dest.to_ascii_lowercase()) {
            return mapped;
        }
    }
    if let Some(accept) = accept.map(str::trim).filter(|value| !value.is_empty()) {
        if let Some(mapped) = map_accept(accept) {
            return mapped;
        }
    }
    if let Some(mapped) = map_url_extension(url) {
        return mapped;
    }
    "other"
}

fn map_sec_fetch_dest(dest: &str) -> Option<&'static str> {
    match dest {
        "script" | "worker" | "sharedworker" | "serviceworker" => Some("script"),
        "style" => Some("stylesheet"),
        "image" => Some("image"),
        "font" => Some("font"),
        "audio" | "video" | "track" => Some("media"),
        "iframe" | "frame" | "fencedframe" => Some("subdocument"),
        "object" | "embed" => Some("object"),
        "empty" => Some("xmlhttprequest"),
        _ => None,
    }
}

fn map_accept(accept: &str) -> Option<&'static str> {
    let first = accept
        .split(',')
        .next()?
        .split(';')
        .next()?
        .trim()
        .to_ascii_lowercase();
    if first == "text/css" {
        Some("stylesheet")
    } else if first.starts_with("image/") {
        Some("image")
    } else if first.starts_with("font/") || first.starts_with("application/font-") {
        Some("font")
    } else if first == "text/html" || first == "application/xhtml+xml" {
        Some("subdocument")
    } else if first == "text/javascript" || first == "application/javascript" {
        Some("script")
    } else {
        None
    }
}

fn map_url_extension(url: &str) -> Option<&'static str> {
    let parsed = Url::parse(url).ok()?;
    let last = parsed.path_segments()?.next_back()?;
    let (_, ext) = last.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "js" | "mjs" | "cjs" => Some("script"),
        "css" => Some("stylesheet"),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "avif" | "bmp" => Some("image"),
        "woff" | "woff2" | "ttf" | "otf" | "eot" => Some("font"),
        "mp4" | "webm" | "m3u8" | "mpd" | "mp3" | "ogg" | "wav" | "m4a" | "aac" => Some("media"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use adblock::request::Request;

    use super::*;

    #[test]
    fn infer_resource_type_follows_sec_fetch_dest_accept_extension_and_fallback() {
        assert_eq!(
            infer_resource_type("https://a.test/x", Some("script"), None),
            "script"
        );
        assert_eq!(
            infer_resource_type("https://a.test/x", Some("ServiceWorker"), None),
            "script"
        );
        assert_eq!(
            infer_resource_type("https://a.test/x", Some("style"), None),
            "stylesheet"
        );
        assert_eq!(
            infer_resource_type("https://a.test/x", Some("image"), None),
            "image"
        );
        assert_eq!(
            infer_resource_type("https://a.test/x", Some("font"), None),
            "font"
        );
        assert_eq!(
            infer_resource_type("https://a.test/x", Some("video"), None),
            "media"
        );
        assert_eq!(
            infer_resource_type("https://a.test/x", Some("iframe"), None),
            "subdocument"
        );
        assert_eq!(
            infer_resource_type("https://a.test/x", Some("object"), None),
            "object"
        );
        assert_eq!(
            infer_resource_type("https://a.test/x", Some("empty"), None),
            "xmlhttprequest"
        );

        assert_eq!(
            infer_resource_type("https://a.test/x", None, Some("text/css,*/*;q=0.1")),
            "stylesheet"
        );
        assert_eq!(
            infer_resource_type("https://a.test/x", None, Some("image/avif,image/webp,*/*")),
            "image"
        );
        assert_eq!(
            infer_resource_type("https://a.test/x", None, Some("font/woff2,*/*")),
            "font"
        );
        assert_eq!(
            infer_resource_type(
                "https://a.test/frame",
                None,
                Some("text/html,application/xhtml+xml,image/avif,*/*;q=0.8")
            ),
            "subdocument"
        );

        assert_eq!(
            infer_resource_type("https://a.test/app.MJS?v=1", None, Some("*/*")),
            "script"
        );
        assert_eq!(
            infer_resource_type("https://a.test/theme.css#top", None, None),
            "stylesheet"
        );
        assert_eq!(
            infer_resource_type("https://a.test/pixel.png", None, None),
            "image"
        );
        assert_eq!(
            infer_resource_type("https://a.test/font.woff2", None, None),
            "font"
        );
        assert_eq!(
            infer_resource_type("https://a.test/api/collect", None, None),
            "other"
        );
    }

    #[test]
    fn cache_round_trip_digest_change_corrupt_fallback_and_prune() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let engine = compile(&["[Adblock Plus 2.0]\n||ads.test^\n".to_owned()]);
        let key_a = cache_key(&["list-a-1"]);
        let key_b = cache_key(&["list-a-2"]);
        assert_ne!(key_a, key_b);
        assert_eq!(key_a.len(), 16);

        save_cache(dir.path(), &key_a, &engine)?;
        let loaded = load_cache(dir.path(), &key_a).expect("cache hit");
        let req = Request::new(
            "https://ads.test/x.js",
            "https://news.test/",
            "script",
            "GET",
        )?;
        assert!(loaded.check_network_request(&req).should_block());

        assert!(load_cache(dir.path(), &key_b).is_none());

        fs::write(cache_path(dir.path(), &key_b), b"corrupt dat bytes")?;
        assert!(load_cache(dir.path(), &key_b).is_none());

        prune_stale_caches(dir.path(), Some(&key_a));
        assert!(cache_path(dir.path(), &key_a).exists());
        assert!(!cache_path(dir.path(), &key_b).exists());
        Ok(())
    }

    #[test]
    fn single_filter_set_supports_psl_third_party_script_and_cross_list_exceptions() -> Result<()> {
        let list_a = "[Adblock Plus 2.0]\n||tracker.co.uk^$third-party,script\n||ads.example^$script\n##.banner\n".to_owned();
        let list_b = "[Adblock Plus 2.0]\n@@||ads.example/allowed.js$script\n".to_owned();
        let engine = compile(&[list_a, list_b]);

        let third_party = Request::new(
            "https://tracker.co.uk/t.js",
            "https://news.co.uk/article",
            "script",
            "GET",
        )?;
        assert!(engine.check_network_request(&third_party).should_block());

        let same_site_psl = Request::new(
            "https://cdn.tracker.co.uk/t.js",
            "https://www.tracker.co.uk/home",
            "script",
            "GET",
        )?;
        assert!(!engine.check_network_request(&same_site_psl).should_block());

        let wrong_type = Request::new(
            "https://tracker.co.uk/pixel.png",
            "https://news.co.uk/article",
            "image",
            "GET",
        )?;
        assert!(!engine.check_network_request(&wrong_type).should_block());

        let blocked_script = Request::new(
            "https://ads.example/banner.js",
            "https://news.example/",
            "script",
            "GET",
        )?;
        assert!(engine.check_network_request(&blocked_script).should_block());

        let excepted_script = Request::new(
            "https://ads.example/allowed.js",
            "https://news.example/",
            "script",
            "GET",
        )?;
        assert!(!engine
            .check_network_request(&excepted_script)
            .should_block());
        Ok(())
    }
}
