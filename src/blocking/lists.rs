use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use ulid::Ulid;
use url::Url;

use crate::{address::web_url, atomic_file};

pub const DEFAULT_BLOCKLISTS: [&str; 3] = [
    "https://easylist.to/easylist/easylist.txt",
    "https://easylist.to/easylist/easyprivacy.txt",
    "https://easylist-downloads.adblockplus.org/liste_fr.txt",
];

pub const VARIABLE: &str = "CANOPY_BLOCKLISTS";
pub const MANIFEST_FILE: &str = "lists.json";
pub const OVERRIDE_FILE: &str = "blocklists-override";
pub const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
pub const MAX_REDIRECTS: usize = 3;
pub const MAX_LIST_BYTES: usize = 16 * 1024 * 1024;
pub const CONVERTER_VERSION: u64 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub url: Url,
}

impl Source {
    pub fn new(url: Url) -> Self {
        let stem = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .and_then(|file| Path::new(file).file_stem())
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("list");
        let stem: String = stem
            .chars()
            .take(40)
            .map(|c| match c {
                'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' => c,
                _ => '_',
            })
            .collect();
        let digest = format!("{:x}", Sha256::digest(url.as_str()));
        Self {
            id: format!("{stem}-{}", &digest[..8]),
            url,
        }
    }

    pub fn name(&self) -> &str {
        self.id.rsplit_once('-').unwrap().0
    }

    pub fn next_identifier(&self) -> String {
        format!("{}-{}", self.id, Ulid::new())
    }
}

pub fn configured() -> Vec<Source> {
    let value = std::env::var_os(VARIABLE);
    match parse_sources(value.as_deref().and_then(|value| value.to_str())) {
        Ok(sources) => sources,
        Err(error) => {
            eprintln!("Canopy: invalid {VARIABLE}: {error}");
            Vec::new()
        }
    }
}

pub fn default_sources() -> Vec<Source> {
    parse_sources(Some(&DEFAULT_BLOCKLISTS.join(" "))).expect("default blocklists are valid URLs")
}

pub fn sources_for_mobile(data_dir: &Path) -> Vec<Source> {
    match fs::read_to_string(data_dir.join(OVERRIDE_FILE)) {
        Ok(text) => match parse_sources(Some(&text)) {
            Ok(sources) => sources,
            Err(error) => {
                eprintln!("Canopy: invalid {OVERRIDE_FILE}: {error}");
                Vec::new()
            }
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => default_sources(),
        Err(error) => {
            eprintln!("Canopy: could not read {OVERRIDE_FILE}: {error}");
            default_sources()
        }
    }
}

pub fn parse_sources(value: Option<&str>) -> Result<Vec<Source>> {
    let mut seen = BTreeSet::new();
    let mut sources = Vec::new();
    for address in value.unwrap_or("").split_whitespace() {
        let mut url = web_url(address)?;
        anyhow::ensure!(
            url.username().is_empty() && url.password().is_none(),
            "List addresses cannot contain credentials."
        );
        url.set_fragment(None);
        if seen.insert(url.clone()) {
            sources.push(Source::new(url));
        }
    }
    Ok(sources)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub identifier: String,
    pub compiled_at: u64,
    pub converter: u64,
}

impl Record {
    pub fn new(identifier: String, now: SystemTime) -> Self {
        Self {
            identifier,
            compiled_at: now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
            converter: CONVERTER_VERSION,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest(pub BTreeMap<String, Record>);

impl Manifest {
    pub fn load(folder: &Path) -> Self {
        fs::read(folder.join(MANIFEST_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .as_ref()
            .and_then(Value::as_object)
            .map(|rows| {
                Self(
                    rows.iter()
                        .filter_map(|(source, row)| {
                            let identifier = row["identifier"].as_str()?;
                            let (prefix, stamp) = identifier.rsplit_once('-')?;
                            if prefix != source
                                || !prefix
                                    .bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                                || stamp.parse::<Ulid>().is_err()
                            {
                                return None;
                            }
                            Some((
                                source.clone(),
                                Record {
                                    identifier: identifier.to_owned(),
                                    compiled_at: row["compiled_at"].as_u64()?,
                                    converter: row["converter"].as_u64().unwrap_or(1),
                                },
                            ))
                        })
                        .collect(),
                )
            })
            .unwrap_or_default()
    }

    pub fn save(&self, folder: &Path) -> Result<()> {
        fs::create_dir_all(folder)?;
        let rows: BTreeMap<_, _> = self
            .0
            .iter()
            .map(|(source, row)| {
                (
                    source,
                    json!({
                        "identifier": row.identifier,
                        "compiled_at": row.compiled_at,
                        "converter": row.converter,
                    }),
                )
            })
            .collect();
        atomic_file::write(&folder.join(MANIFEST_FILE), serde_json::to_vec(&rows)?)?;
        Ok(())
    }
}

pub fn due(record: Option<&Record>, now: SystemTime) -> bool {
    record.is_none_or(|record| {
        if record.converter != CONVERTER_VERSION {
            return true;
        }
        let since_epoch = now.duration_since(UNIX_EPOCH).unwrap_or_default();
        since_epoch.saturating_sub(Duration::from_secs(record.compiled_at)) > MAX_AGE
    })
}

pub fn validate_adblock_text(body: Vec<u8>) -> Result<String> {
    let text = String::from_utf8(body).context("The list is not UTF-8.")?;
    anyhow::ensure!(
        text.trim_start_matches('\u{feff}')
            .lines()
            .next()
            .is_some_and(|line| line.starts_with("[Adblock") && line.trim_end().ends_with(']')),
        "The response has no Adblock list header."
    );
    Ok(text)
}

pub fn next_hop(
    from: &Url,
    status: u16,
    location: Option<&str>,
    redirects: usize,
) -> Result<Option<Url>> {
    match status {
        200 => Ok(None),
        301 | 302 | 303 | 307 | 308 => {
            anyhow::ensure!(redirects < MAX_REDIRECTS, "Too many list redirects.");
            let mut next = from.join(location.context("The list redirect has no address.")?)?;
            anyhow::ensure!(
                matches!(next.scheme(), "http" | "https")
                    && !(from.scheme() == "https" && next.scheme() == "http")
                    && next.username().is_empty()
                    && next.password().is_none(),
                "The list redirect used an unsupported address."
            );
            next.set_fragment(None);
            Ok(Some(next))
        }
        _ => bail!("HTTP {status}"),
    }
}

pub fn prune_orphan_sources(folder: &Path, keep: &BTreeSet<String>) {
    let sources_dir = folder.join("sources");
    for entry in fs::read_dir(sources_dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "txt")
            && path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|id| !keep.contains(id))
        {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn round_message(failures: &[String], has_filters: bool) -> String {
    let status = if has_filters {
        "Available lists stay in use."
    } else {
        "Pages load without blocking."
    };
    format!(
        "Could not update blocklists. {status} {}",
        failures.join(" · ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_and_empty_mean_no_lists() {
        assert!(parse_sources(None).unwrap().is_empty());
        assert!(parse_sources(Some(" \t\n ")).unwrap().is_empty());
    }

    #[test]
    fn invalid_sources_are_rejected() {
        for invalid in ["oops", "file:///a", "https://user:password@example.org/a"] {
            assert!(parse_sources(Some(&format!("https://example.org {invalid}"))).is_err());
        }
    }

    #[test]
    fn default_sources_match_constant() {
        let defaults = default_sources();
        assert_eq!(defaults.len(), DEFAULT_BLOCKLISTS.len());
        assert_eq!(defaults[0].url.as_str(), DEFAULT_BLOCKLISTS[0]);
    }

    #[test]
    fn mobile_sources_honor_override_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        assert_eq!(sources_for_mobile(dir.path()), default_sources());

        fs::write(
            dir.path().join(OVERRIDE_FILE),
            "http://127.0.0.1:8080/a.txt\nhttp://127.0.0.1:8080/b.txt\n",
        )?;
        let overridden = sources_for_mobile(dir.path());
        assert_eq!(overridden.len(), 2);
        assert_eq!(overridden[0].url.as_str(), "http://127.0.0.1:8080/a.txt");

        fs::write(dir.path().join(OVERRIDE_FILE), "   \n")?;
        assert!(sources_for_mobile(dir.path()).is_empty());
        Ok(())
    }

    #[test]
    fn list_ids_are_stable_and_safe() {
        let sources = parse_sources(Some(
            "http://a.test/-list.css http://a.test/-list.css#x https://b.test/-list.css",
        ))
        .unwrap();
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].name(), "-list");
        assert_ne!(sources[0].id, sources[1].id);
        assert_eq!(Source::new(sources[0].url.clone()).id, sources[0].id);
        assert_ne!(sources[0].next_identifier(), sources[0].next_identifier());
    }

    #[test]
    fn due_after_seven_days_or_unknown() {
        let compiled = UNIX_EPOCH + MAX_AGE;
        let item = Record::new("list".into(), compiled);
        assert!(due(None, compiled));
        assert!(!due(Some(&item), UNIX_EPOCH));
        assert!(!due(Some(&item), compiled + MAX_AGE));
        assert!(due(
            Some(&item),
            compiled + MAX_AGE + Duration::from_secs(1)
        ));
    }

    #[test]
    fn records_from_an_older_converter_are_due() {
        let mut item = Record::new("list".into(), UNIX_EPOCH);
        assert!(!due(Some(&item), UNIX_EPOCH));
        item.converter = CONVERTER_VERSION - 1;
        assert!(due(Some(&item), UNIX_EPOCH));
    }

    #[test]
    fn manifest_keeps_only_valid_records() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut manifest = Manifest::default();
        let source = Source::new(web_url("https://example.org/list.txt")?);
        let item = Record::new(source.next_identifier(), UNIX_EPOCH + MAX_AGE);
        manifest.0.insert(source.id.clone(), item.clone());
        manifest
            .0
            .insert("bad".into(), Record::new("../bad".into(), UNIX_EPOCH));
        manifest.save(dir.path())?;
        assert_eq!(
            Manifest::load(dir.path()).0,
            BTreeMap::from([(source.id, item)])
        );
        Ok(())
    }

    #[test]
    fn validate_adblock_text_requires_utf8_and_header() {
        assert!(
            validate_adblock_text(b"\xef\xbb\xbf[Adblock Plus 2.0]\n||ads.test^\n".to_vec())
                .is_ok()
        );
        for body in [
            b"<!doctype html><title>Page</title>".as_slice(),
            b"||ads.test^\n",
            b"\xff",
        ] {
            assert!(validate_adblock_text(body.to_vec()).is_err());
        }
    }

    #[test]
    fn redirects_follow_up_to_three_never_down_to_http() {
        let url = web_url("https://example.org/a").unwrap();
        assert_eq!(next_hop(&url, 200, None, 3).unwrap(), None);
        assert_eq!(
            next_hop(&url, 302, Some("new.txt"), 2)
                .unwrap()
                .unwrap()
                .as_str(),
            "https://example.org/new.txt"
        );
        for (status, to, redirects) in [
            (302, Some("http://example.org/to"), 0),
            (302, Some("file:///to"), 0),
            (302, Some("/to"), 3),
            (302, None, 0),
            (500, None, 0),
        ] {
            assert!(next_hop(&url, status, to, redirects).is_err());
        }
    }

    #[test]
    fn prune_orphan_sources_removes_only_unreferenced_txt_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let sources = dir.path().join("sources");
        fs::create_dir_all(&sources)?;
        fs::write(sources.join("keep-1.txt"), "ok")?;
        fs::write(sources.join("stale-1.txt"), "old")?;
        fs::write(sources.join("note.json"), "{}")?;

        prune_orphan_sources(dir.path(), &BTreeSet::from(["keep-1".to_owned()]));
        assert!(sources.join("keep-1.txt").exists());
        assert!(!sources.join("stale-1.txt").exists());
        assert!(sources.join("note.json").exists());
        Ok(())
    }

    #[test]
    fn one_line_per_round() {
        let errors = [
            "easylist: HTTP 500".to_owned(),
            "easyprivacy: HTTP 503".to_owned(),
        ];
        assert_eq!(
            round_message(&errors, true),
            "Could not update blocklists. Available lists stay in use. easylist: HTTP 500 · easyprivacy: HTTP 503"
        );
        assert_eq!(
            round_message(&errors, false),
            "Could not update blocklists. Pages load without blocking. easylist: HTTP 500 · easyprivacy: HTTP 503"
        );
    }
}
