use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use url::Url;

const SEARCH_ENGINE_FILE: &str = "search_engine.json";
const SEARCH_ENGINE_FORMAT_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SearchPreset {
    DuckDuckGo,
    Google,
    Kagi,
    Brave,
    Startpage,
}

impl SearchPreset {
    pub const ALL: [Self; 5] = [
        Self::DuckDuckGo,
        Self::Google,
        Self::Kagi,
        Self::Brave,
        Self::Startpage,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "duckduckgo",
            Self::Google => "google",
            Self::Kagi => "kagi",
            Self::Brave => "brave",
            Self::Startpage => "startpage",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "duckduckgo" => Some(Self::DuckDuckGo),
            "google" => Some(Self::Google),
            "kagi" => Some(Self::Kagi),
            "brave" => Some(Self::Brave),
            "startpage" => Some(Self::Startpage),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Google => "Google",
            Self::Kagi => "Kagi",
            Self::Brave => "Brave",
            Self::Startpage => "Startpage",
        }
    }

    pub fn template(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "https://duckduckgo.com/?q=%s",
            Self::Google => "https://www.google.com/search?q=%s",
            Self::Kagi => "https://kagi.com/search?q=%s",
            Self::Brave => "https://search.brave.com/search?q=%s",
            Self::Startpage => "https://www.startpage.com/sp/search?q=%s",
        }
    }
}

/// Validated `https://` search URL template containing at least one `%s` placeholder outside the origin.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomSearchTemplate {
    template: String,
    host: String,
}

impl CustomSearchTemplate {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            bail!("Enter an https:// search URL template containing %s.");
        }
        if trimmed.chars().any(char::is_whitespace) {
            bail!("Search URL template cannot contain spaces.");
        }
        let Some((scheme, after_scheme)) = trimmed.split_once("://") else {
            bail!("Search URL template must start with https://.");
        };
        if !scheme.eq_ignore_ascii_case("https") {
            bail!("Search URL template must start with https://.");
        }
        if after_scheme.is_empty()
            || after_scheme.starts_with('/')
            || after_scheme.starts_with('?')
            || after_scheme.starts_with('#')
        {
            bail!("Search URL template must include a valid host.");
        }
        let normalized = format!("https://{after_scheme}");
        if !normalized.contains("%s") {
            bail!("Search URL template must include %s where the query goes.");
        }
        let probe_a = normalized.replace("%s", "canopy");
        let probe_b = normalized.replace("%s", "canopy%20%26%20probe");
        let url_a = Url::parse(&probe_a)
            .map_err(|_| anyhow!("Search URL template is not a valid https:// URL."))?;
        let url_b = Url::parse(&probe_b)
            .map_err(|_| anyhow!("Search URL template is not a valid https:// URL."))?;
        if url_a.scheme() != "https" || url_b.scheme() != "https" {
            bail!("Search URL template must start with https://.");
        }
        if !url_a.username().is_empty()
            || url_a.password().is_some()
            || !url_b.username().is_empty()
            || url_b.password().is_some()
        {
            bail!("Search URL template cannot include credentials.");
        }
        let Some(host) = url_a.host_str().filter(|host| !host.is_empty()) else {
            bail!("Search URL template must include a valid host.");
        };
        if url_a.origin() != url_b.origin() {
            bail!("Place %s in the path or query of the search URL, not in the host.");
        }
        if url_a == url_b {
            bail!("Search URL template must preserve %s in the resulting URL.");
        }
        Ok(Self {
            template: normalized,
            host: host.to_owned(),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.template
    }

    pub fn host(&self) -> &str {
        &self.host
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SearchEngine {
    Preset(SearchPreset),
    Custom(CustomSearchTemplate),
}

impl Default for SearchEngine {
    fn default() -> Self {
        Self::Preset(SearchPreset::DuckDuckGo)
    }
}

impl SearchEngine {
    pub fn preset(&self) -> Option<SearchPreset> {
        match self {
            Self::Preset(preset) => Some(*preset),
            Self::Custom(_) => None,
        }
    }

    pub fn template(&self) -> &str {
        match self {
            Self::Preset(preset) => preset.template(),
            Self::Custom(custom) => custom.as_str(),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Preset(preset) => preset.label().to_owned(),
            Self::Custom(custom) => custom.host().to_owned(),
        }
    }

    pub fn search_url(&self, query: &str) -> Url {
        let formatted = substitute_search_template(self.template(), query.trim());
        Url::parse(&formatted).expect("validated search template always yields a valid URL")
    }
}

fn substitute_search_template(template: &str, trimmed_query: &str) -> String {
    let encoded = percent_encode_query(trimmed_query);
    let path_end = template.find(['?', '#']).unwrap_or(template.len());
    let (before_query, query_and_fragment) = template.split_at(path_end);
    let mut out = String::with_capacity(template.len() + encoded.len());

    for (index, segment) in before_query.split('/').enumerate() {
        if index > 0 {
            out.push('/');
        }
        if segment.contains("%s") {
            let expanded = segment.replace("%s", &encoded);
            out.push_str(&expanded);
            if is_dot_segment(&expanded) {
                out.push_str("%20");
            }
        } else {
            out.push_str(segment);
        }
    }
    out.push_str(&query_and_fragment.replace("%s", &encoded));
    out
}

fn is_dot_segment(segment: &str) -> bool {
    segment.eq_ignore_ascii_case(".")
        || segment.eq_ignore_ascii_case("..")
        || segment.eq_ignore_ascii_case("%2e")
        || segment.eq_ignore_ascii_case("%2e%2e")
        || segment.eq_ignore_ascii_case(".%2e")
        || segment.eq_ignore_ascii_case("%2e.")
}

fn percent_encode_query(input: &str) -> String {
    if input == "." {
        return "%2E".to_owned();
    }
    if input == ".." {
        return "%2E%2E".to_owned();
    }
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if matches!(
            byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~'
        ) {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

#[derive(Serialize, Deserialize)]
struct StoredSearchEngine {
    version: u32,
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<String>,
}

pub struct SearchEngineStore {
    path: Option<PathBuf>,
    engine: SearchEngine,
}

impl SearchEngineStore {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(SEARCH_ENGINE_FILE);
        let engine = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| parse_stored_search_engine(&raw))
            .unwrap_or_default();
        Self {
            path: Some(path),
            engine,
        }
    }

    pub fn in_memory() -> Self {
        Self {
            path: None,
            engine: SearchEngine::default(),
        }
    }

    pub fn get(&self) -> &SearchEngine {
        &self.engine
    }

    pub fn set(&mut self, engine: SearchEngine) -> Result<()> {
        if let Some(path) = &self.path {
            let stored = match &engine {
                SearchEngine::Preset(preset) => StoredSearchEngine {
                    version: SEARCH_ENGINE_FORMAT_VERSION,
                    kind: "preset".to_owned(),
                    preset: Some(preset.id().to_owned()),
                    template: None,
                },
                SearchEngine::Custom(custom) => StoredSearchEngine {
                    version: SEARCH_ENGINE_FORMAT_VERSION,
                    kind: "custom".to_owned(),
                    preset: None,
                    template: Some(custom.as_str().to_owned()),
                },
            };
            let encoded = serde_json::to_vec_pretty(&stored)
                .context("Could not encode search engine setting.")?;
            crate::atomic_file::write(path, encoded)
                .context("Could not save search engine setting.")?;
        }
        self.engine = engine;
        Ok(())
    }
}

fn parse_stored_search_engine(raw: &str) -> Option<SearchEngine> {
    let parsed: StoredSearchEngine = serde_json::from_str(raw).ok()?;
    if parsed.version != SEARCH_ENGINE_FORMAT_VERSION {
        return None;
    }
    match parsed.kind.as_str() {
        "preset" => SearchPreset::parse(parsed.preset.as_deref()?).map(SearchEngine::Preset),
        "custom" => CustomSearchTemplate::parse(parsed.template.as_deref()?)
            .ok()
            .map(SearchEngine::Custom),
        _ => None,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Destination {
    Address(Url),
    Search(Url),
}

pub fn destination(input: &str) -> Result<Destination> {
    destination_with(input, &SearchEngine::default())
}

pub fn destination_with(input: &str, engine: &SearchEngine) -> Result<Destination> {
    let input = input.trim();
    if input.is_empty() {
        bail!("Type an address or a few words to search for.");
    }
    if input.contains("://") {
        return web_url(input).map(Destination::Address);
    }
    if let Some((scheme, rest)) = input.split_once(':') {
        if scheme != "localhost"
            && !scheme.contains('.')
            && !scheme.starts_with('[')
            && !scheme.is_empty()
            && scheme.bytes().enumerate().all(|(i, c)| {
                c.is_ascii_alphabetic() || (i > 0 && (c.is_ascii_digit() || b"+-.".contains(&c)))
            })
            && !rest.starts_with(' ')
        {
            bail!("Only HTTP and HTTPS addresses are supported.");
        }
    }
    let host_like = !input.chars().any(char::is_whitespace)
        && (input.starts_with("localhost")
            || input.starts_with('[')
            || input
                .split('/')
                .next()
                .is_some_and(|host| host.contains('.')));
    if host_like && !input.contains("://") {
        let scheme = if input.starts_with("localhost")
            || input.starts_with("127.")
            || input.starts_with("[::1]")
        {
            "http"
        } else {
            "https"
        };
        return web_url(&format!("{scheme}://{input}")).map(Destination::Address);
    }
    Ok(Destination::Search(engine.search_url(input)))
}

/// The address a word of a command line names. Words that would be a search are refused.
pub fn from_command_line(word: &str) -> Result<Url> {
    match destination(word) {
        Ok(Destination::Address(url)) => Ok(url),
        Ok(Destination::Search(_)) => bail!("Cannot open {word}. It is not a web address."),
        Err(error) => bail!("Cannot open {word}. {error}"),
    }
}

pub fn web_search(query: &str) -> Url {
    SearchEngine::default().search_url(query)
}

pub fn web_url(input: &str) -> Result<Url> {
    let url = Url::parse(input)?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        bail!("Only HTTP and HTTPS addresses are supported.");
    }
    Ok(url)
}

pub(crate) fn same_resource(left: &Url, right: &Url) -> bool {
    let mut left = left.clone();
    let mut right = right.clone();
    left.set_fragment(None);
    right.set_fragment(None);
    left == right
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_searches_have_distinct_destinations() {
        assert_eq!(
            destination(" example.org/docs ").unwrap(),
            Destination::Address(Url::parse("https://example.org/docs").unwrap())
        );
        assert_eq!(
            destination("localhost:8080/a").unwrap(),
            Destination::Address(Url::parse("http://localhost:8080/a").unwrap())
        );
        let Destination::Search(query) = destination("rust & arbres + web").unwrap() else {
            panic!("words are a search");
        };
        assert_eq!(query.query_pairs().next().unwrap().1, "rust & arbres + web");
        assert_eq!(
            web_search(" example.org ").query_pairs().next().unwrap().1,
            "example.org"
        );
    }

    #[test]
    fn unsupported_or_empty_destinations_do_not_navigate() {
        for input in [
            "",
            "   ",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "mailto:hello@example.org",
            "data:text/html,hello",
            "https://",
        ] {
            assert!(destination(input).is_err(), "{input}");
        }
    }

    #[test]
    fn presets_build_valid_search_urls_and_round_trip_ids() {
        let expected = [
            (
                SearchPreset::DuckDuckGo,
                "duckduckgo",
                "DuckDuckGo",
                "duckduckgo.com",
            ),
            (SearchPreset::Google, "google", "Google", "www.google.com"),
            (SearchPreset::Kagi, "kagi", "Kagi", "kagi.com"),
            (SearchPreset::Brave, "brave", "Brave", "search.brave.com"),
            (
                SearchPreset::Startpage,
                "startpage",
                "Startpage",
                "www.startpage.com",
            ),
        ];
        assert_eq!(SearchPreset::ALL.len(), expected.len());
        for (preset, id, label, host) in expected {
            assert_eq!(preset.id(), id);
            assert_eq!(SearchPreset::parse(id), Some(preset));
            assert_eq!(preset.label(), label);
            let engine = SearchEngine::Preset(preset);
            assert_eq!(engine.label(), label);
            let url = engine.search_url("  rust canopy  ");
            assert_eq!(url.scheme(), "https");
            assert_eq!(url.host_str(), Some(host));
            assert_eq!(
                url.query_pairs().find(|(k, _)| k == "q").unwrap().1,
                "rust canopy"
            );
        }
        assert_eq!(SearchPreset::parse("unknown"), None);
        assert_eq!(
            SearchEngine::default(),
            SearchEngine::Preset(SearchPreset::DuckDuckGo)
        );
    }

    #[test]
    fn custom_template_validation_enforces_https_host_and_placeholder() {
        let valid =
            CustomSearchTemplate::parse("  HTTPS://search.example.org/find?hl=en&q=%s&safe=off  ")
                .unwrap();
        assert_eq!(
            valid.as_str(),
            "https://search.example.org/find?hl=en&q=%s&safe=off"
        );
        assert_eq!(valid.host(), "search.example.org");
        let engine = SearchEngine::Custom(valid);
        assert_eq!(engine.label(), "search.example.org");

        let path_template =
            CustomSearchTemplate::parse("https://en.wikipedia.org/wiki/%s").unwrap();
        assert_eq!(
            SearchEngine::Custom(path_template)
                .search_url("Rust language")
                .as_str(),
            "https://en.wikipedia.org/wiki/Rust%20language"
        );

        let port_template =
            CustomSearchTemplate::parse("https://search.example.org:8443/q?s=%s").unwrap();
        assert_eq!(port_template.host(), "search.example.org");

        for invalid in [
            "",
            "   ",
            "http://example.org/search?q=%s",
            "ftp://example.org/search?q=%s",
            "javascript:alert(%s)",
            "example.org/search?q=%s",
            "https://",
            "https:///?q=%s",
            "https:///search?q=%s",
            "https://?q=%s",
            "https://example.org/search",
            "https://example.org/search?q=%d",
            "https://%s.example.org/search",
            "https://%s/search",
            "https://example.org:%s/search",
            "https://example.org/search?q=%s extra",
            "https://example.org/%s/../fixed",
            "https://user:pass@example.org/?q=%s",
            "https://user@example.org/?q=%s",
        ] {
            let err = CustomSearchTemplate::parse(invalid).expect_err(invalid);
            assert!(!err.to_string().is_empty(), "{invalid}");
        }
    }

    #[test]
    fn dot_only_queries_stay_within_path_segment_templates() {
        let path_template = CustomSearchTemplate::parse("https://example.org/search/%s").unwrap();
        let engine = SearchEngine::Custom(path_template);

        let double_dot = engine.search_url("..");
        assert_eq!(double_dot.as_str(), "https://example.org/search/%2E%2E%20");
        assert!(double_dot.path().starts_with("/search/"));

        let single_dot = engine.search_url(".");
        assert_eq!(single_dot.as_str(), "https://example.org/search/%2E%20");
        assert!(single_dot.path().starts_with("/search/"));

        assert_eq!(
            engine.search_url("rust 1.80").as_str(),
            "https://example.org/search/rust%201.80"
        );
        assert_eq!(
            engine.search_url("example.org").as_str(),
            "https://example.org/search/example.org"
        );

        let query_template =
            CustomSearchTemplate::parse("https://example.org/search?q=%s").unwrap();
        let query_engine = SearchEngine::Custom(query_template);
        assert_eq!(
            query_engine.search_url("..").as_str(),
            "https://example.org/search?q=%2E%2E"
        );
        assert_eq!(
            query_engine.search_url(".").as_str(),
            "https://example.org/search?q=%2E"
        );

        let prefixed_segment = CustomSearchTemplate::parse("https://example.org/find-%s").unwrap();
        let prefixed_engine = SearchEngine::Custom(prefixed_segment);
        assert_eq!(
            prefixed_engine.search_url(".").as_str(),
            "https://example.org/find-%2E"
        );
        assert_eq!(
            prefixed_engine.search_url("..").as_str(),
            "https://example.org/find-%2E%2E"
        );

        let dot_prefixed_segment =
            CustomSearchTemplate::parse("https://example.org/search/.%s").unwrap();
        let dot_prefixed_engine = SearchEngine::Custom(dot_prefixed_segment);
        let dot_prefixed_url = dot_prefixed_engine.search_url(".");
        assert_eq!(
            dot_prefixed_url.as_str(),
            "https://example.org/search/.%2E%20"
        );
        assert!(dot_prefixed_url.path().starts_with("/search/"));

        let mixed_template = CustomSearchTemplate::parse("https://example.org/s/%s?q=%s").unwrap();
        let mixed_engine = SearchEngine::Custom(mixed_template);
        let mixed_url = mixed_engine.search_url("..");
        assert_eq!(
            mixed_url.as_str(),
            "https://example.org/s/%2E%2E%20?q=%2E%2E"
        );
        assert!(mixed_url.path().starts_with("/s/"));
        assert_eq!(
            mixed_url.query_pairs().find(|(k, _)| k == "q").unwrap().1,
            ".."
        );
    }

    #[test]
    fn search_url_percent_encodes_special_characters_and_preserves_other_params() {
        let template =
            CustomSearchTemplate::parse("https://search.example.org/search?hl=en&q=%s&safe=active")
                .unwrap();
        let engine = SearchEngine::Custom(template);
        let raw_query = "  rust & arbres + web #1 100% ?café 日本語 🌳 %s  ";
        let url = engine.search_url(raw_query);

        let pairs: Vec<(String, String)> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("hl".to_owned(), "en".to_owned()),
                ("q".to_owned(), raw_query.trim().to_owned()),
                ("safe".to_owned(), "active".to_owned()),
            ]
        );
        assert!(
            url.fragment().is_none(),
            "# in query must be percent-encoded"
        );
        assert!(url.as_str().contains("%26"));
        assert!(url.as_str().contains("%2B"));
        assert!(url.as_str().contains("%23"));
        assert!(url.as_str().contains("%25"));
        assert!(url.as_str().contains("%3F"));
        assert!(url.as_str().contains("%20"));
    }

    #[test]
    fn destination_with_uses_configured_engine_for_searches_only() {
        let kagi = SearchEngine::Preset(SearchPreset::Kagi);
        assert_eq!(
            destination_with("example.org/docs", &kagi).unwrap(),
            Destination::Address(Url::parse("https://example.org/docs").unwrap())
        );
        let Destination::Search(url) = destination_with("canopy trees", &kagi).unwrap() else {
            panic!("expected search destination");
        };
        assert_eq!(url.host_str(), Some("kagi.com"));
        assert_eq!(url.query_pairs().next().unwrap().1, "canopy trees");
    }

    #[test]
    fn search_engine_store_persists_validates_and_recovers_from_corrupt_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            *SearchEngineStore::load(dir.path()).get(),
            SearchEngine::Preset(SearchPreset::DuckDuckGo)
        );

        let mut store = SearchEngineStore::load(dir.path());
        store.set(SearchEngine::Preset(SearchPreset::Kagi)).unwrap();
        assert_eq!(
            *SearchEngineStore::load(dir.path()).get(),
            SearchEngine::Preset(SearchPreset::Kagi)
        );

        let custom = SearchEngine::Custom(
            CustomSearchTemplate::parse("https://search.example.org/?q=%s&lang=en").unwrap(),
        );
        store.set(custom.clone()).unwrap();
        assert_eq!(*SearchEngineStore::load(dir.path()).get(), custom);

        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let err = store.set(SearchEngine::Preset(SearchPreset::Brave));
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(err.is_err());
        assert_eq!(*store.get(), custom);

        let path = dir.path().join(SEARCH_ENGINE_FILE);
        for corrupt in [
            "{not json",
            r#"{"version":2,"kind":"preset","preset":"kagi"}"#,
            r#"{"version":1,"kind":"preset","preset":"unknown"}"#,
            r#"{"version":1,"kind":"custom","template":"http://insecure.example/?q=%s"}"#,
            r#"{"version":1,"kind":"custom","template":"https://example.org/no-placeholder"}"#,
        ] {
            std::fs::write(&path, corrupt).unwrap();
            assert_eq!(
                *SearchEngineStore::load(dir.path()).get(),
                SearchEngine::Preset(SearchPreset::DuckDuckGo),
                "{corrupt}"
            );
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct WebOrigin(String);

impl WebOrigin {
    pub fn of(url: &Url) -> Option<Self> {
        (matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
            .then(|| Self(url.origin().ascii_serialization()))
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Url::parse(raw).ok().and_then(|url| Self::of(&url))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}
