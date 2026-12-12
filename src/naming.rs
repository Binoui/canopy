//! Names a tree from its own pages. No model: the words the user searched for when there
//! are some, otherwise the root page's title without the site's name around it. A root that
//! is an error or sign-in page says nothing about the tree, so the first real page under it
//! names the tree instead.

use url::Url;

use crate::browser::Visit;

/// Title separators that set a site's name apart from the page's own title.
const SEPARATORS: [&str; 7] = [" - ", " | ", " · ", " — ", " – ", " • ", " : "];
/// Query parameters search pages keep the typed words in.
const QUERY_KEYS: [&str; 7] = [
    "q",
    "query",
    "search_query",
    "k",
    "keywords",
    "field-keywords",
    "term",
];
const MAX_QUERY: usize = 60;

/// The name of the tree rooted at `root`, whose direct children are `children` in creation
/// order.
pub fn tree_name<'a>(root: &Visit, children: impl IntoIterator<Item = &'a Visit>) -> String {
    if let Some(query) = search_query(&root.url) {
        return query;
    }
    let children: Vec<&Visit> = children.into_iter().collect();
    // A tree started on a site's front page is about what was searched for there.
    if root.url.path() == "/" {
        if let Some(query) = children.iter().find_map(|v| search_query(&v.url)) {
            return query;
        }
    }
    if is_error_page(&root.title, &root.url) {
        let real = children
            .iter()
            .find(|v| !v.title.trim().is_empty() && !is_error_page(&v.title, &v.url));
        if let Some(child) = real {
            return search_query(&child.url).unwrap_or_else(|| page_name(&child.title, &child.url));
        }
    }
    page_name(&root.title, &root.url)
}

/// Titles of pages that stand in for the one asked for: "Page not found · GitHub",
/// "404 Not Found", "Sign in - Google Accounts", "Just a moment...".
pub fn is_error_page(title: &str, url: &Url) -> bool {
    const PHRASES: [&str; 18] = [
        "page not found",
        "not found",
        "file not found",
        "page unavailable",
        "access denied",
        "forbidden",
        "unauthorized",
        "server error",
        "internal server error",
        "bad gateway",
        "service unavailable",
        "gateway timeout",
        "error",
        "sign in",
        "log in",
        "login",
        "just a moment",
        "attention required",
    ];
    let looks_like = |piece: &str| {
        let words: Vec<String> = piece
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect();
        let status = |word: &String| {
            word.len() == 3
                && (word.starts_with('4') || word.starts_with('5'))
                && word.bytes().all(|b| b.is_ascii_digit())
        };
        let coded = words.iter().any(status);
        let rest = words
            .iter()
            .filter(|word| !status(word))
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        (coded && (rest.is_empty() || rest == "error" || PHRASES.contains(&rest.as_str())))
            || PHRASES.contains(&rest.as_str())
            || ["sign in to ", "log in to ", "login to "]
                .iter()
                .any(|lead| rest.starts_with(lead) && rest.split(' ').count() <= 5)
    };
    let first = SEPARATORS
        .iter()
        .filter_map(|separator| title.find(separator))
        .min()
        .map_or(title, |at| &title[..at]);
    looks_like(first) || looks_like(&page_name(title, url))
}

/// The words typed into a search box, when `url` is a page of search results.
pub fn search_query(url: &Url) -> Option<String> {
    let path = url.path();
    let results_page = path == "/"
        || path
            .split('/')
            .any(|part| part.starts_with("search") || matches!(part, "results" | "s" | "scholar"));
    if !results_page {
        return None;
    }
    url.query_pairs()
        .filter(|(key, _)| QUERY_KEYS.contains(&key.as_ref()))
        .find_map(|(_, value)| {
            let words = value.split_whitespace().collect::<Vec<_>>().join(" ");
            // Redirects and sign-in pages reuse `q` for addresses and tokens.
            let typed = !words.is_empty()
                && !words.contains("://")
                && words.split(' ').all(|word| word.chars().count() <= 32);
            typed.then(|| match words.char_indices().nth(MAX_QUERY) {
                Some((end, _)) => format!("{}…", words[..end].trim_end()),
                None => words,
            })
        })
}

/// A page's title without its site's name, or the site's name alone for a front page.
pub fn page_name(title: &str, url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host);
    let title = title.trim();
    // "(84) kanjicoder" counts unread items; the count is not part of the name.
    let title = title
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(") "))
        .filter(|(count, _)| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
        .map_or(title, |(_, rest)| rest.trim_start());
    if title.is_empty() {
        return if host.is_empty() { url.as_str() } else { host }.to_owned();
    }
    let brands = brands(host);
    let is_brand = |piece: &str| {
        let key = key(piece);
        !key.is_empty() && brands.contains(&key)
    };

    let mut pieces = Vec::new();
    let mut start = 0;
    while let Some((at, separator)) = SEPARATORS
        .iter()
        .filter_map(|separator| Some((start + title[start..].find(separator)?, separator)))
        .min_by_key(|&(at, _)| at)
    {
        pieces.push((start, at));
        start = at + separator.len();
    }
    pieces.push((start, title.len()));
    // "Amazon.fr: books, DVDs…" leads with the site too.
    let (first_start, first_end) = pieces[0];
    if let Some(colon) = title[first_start..first_end].find(": ") {
        if is_brand(&title[first_start..first_start + colon]) {
            pieces[0] = (first_start + colon + 2, first_end);
            pieces.insert(0, (first_start, first_start + colon));
        }
    }

    let piece = |&(start, end): &(usize, usize)| title[start..end].trim();
    let brand = pieces.iter().map(piece).find(|piece| is_brand(piece));
    if let (Some(brand), "/") = (brand, url.path()) {
        return brand.to_owned();
    }
    let (mut first, mut last) = (0, pieces.len());
    while first < last && is_brand(piece(&pieces[first])) {
        first += 1;
    }
    while first < last && is_brand(piece(&pieces[last - 1])) {
        last -= 1;
    }
    if first == last {
        return piece(&pieces[0]).to_owned();
    }
    let name = title[pieces[first].0..pieces[last - 1].1].trim();
    // "owner/repository: what it does" is named by its path.
    match name.split_once(": ") {
        Some((path, _)) if path.contains('/') && !path.contains(' ') => path,
        _ => name,
    }
    .to_owned()
}

/// The ways a site may write its own name in a title: "battle", "battlenet", "accountbattlenet".
fn brands(host: &str) -> Vec<String> {
    let (label, domain) = site_label(host);
    vec![key(label), key(&domain.replace('.', "")), key(host)]
}

fn site_label(host: &str) -> (&str, &str) {
    let Some((name, _)) = host.rsplit_once('.') else {
        return (host, host);
    };
    let (prefix, label) = name.rsplit_once('.').unwrap_or(("", name));
    if !prefix.is_empty() && matches!(label, "co" | "com" | "org" | "net" | "ac" | "gov") {
        let label = prefix.rsplit('.').next().unwrap_or(prefix);
        return (label, &host[prefix.len() - label.len()..]);
    }
    (label, &host[name.len() - label.len()..])
}

/// Letters and digits only, lowercase and unaccented, so "Wikipédia" matches wikipedia.org.
fn key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à'..='å' => 'a',
            'ç' => 'c',
            'è'..='ë' => 'e',
            'ì'..='ï' => 'i',
            'ñ' => 'n',
            'ò'..='ö' => 'o',
            'ù'..='ü' => 'u',
            _ => c,
        })
        .collect()
}

/// The page name with any parts it shares with its parent's name removed.
pub fn short_name(forest: &crate::forest::ForestProjection, id: crate::browser::VisitId) -> String {
    let v = forest.visit(id).unwrap();
    let name = page_name(&v.title, &v.url);
    v.navigation_parent()
        .and_then(|id| forest.visit(id))
        .map_or_else(
            || name.clone(),
            |parent| distinct_name(&name, &page_name(&parent.title, &parent.url)),
        )
}

/// `name` without the separated pieces it shares with `related`, or all of it when every
/// piece is shared or none is.
pub fn distinct_name(name: &str, related: &str) -> String {
    for sep in [" · ", " - ", " | ", " — ", " – ", " : "] {
        let pieces: Vec<_> = name.split(sep).collect();
        let parent_pieces: Vec<_> = related.split(sep).collect();
        let unique: Vec<_> = pieces
            .iter()
            .filter(|p| !parent_pieces.contains(p))
            .copied()
            .collect();
        if !unique.is_empty() && unique.len() < pieces.len() {
            return unique.join(sep);
        }
    }
    name.to_owned()
}

/// The site a page belongs to, as both apps show it: the host without a leading `www.`.
/// Icons are stored per site, so this is also the key of a site's icon.
pub fn site_key(url: &Url) -> &str {
    let host = url.host_str().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host)
}

/// The initial for a site's icon when the engine has no favicon.
pub fn site_initial(site: &str) -> String {
    let site = site.trim_end_matches('.');
    let host = site.trim_start_matches('[').trim_end_matches(']');
    let name = if host.parse::<std::net::IpAddr>().is_ok() {
        host
    } else {
        site_label(site).0
    };
    name.chars()
        .next()
        .filter(|c| c.is_alphanumeric())
        .and_then(|c| c.to_uppercase().next())
        .unwrap_or('?')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_initial_comes_from_the_site_without_subdomains() {
        for (site, initial) in [
            ("www.example.org", "E"),
            ("m.youtube.com", "Y"),
            ("mobile.en.wikipedia.org", "W"),
            ("en.wikipedia.org", "W"),
            ("www.bbc.co.uk.", "B"),
            ("localhost", "L"),
            ("127.0.0.1", "1"),
            ("[::1]", "?"),
            ("", "?"),
        ] {
            assert_eq!(site_initial(site), initial, "{site}");
        }
    }

    #[test]
    fn distinct_name_removes_shared_parts_when_some_are_unique() {
        assert_eq!(distinct_name("Guide · Setup", "Guide · Home"), "Setup");
        assert_eq!(
            distinct_name("Guide · Setup", "Guide · Setup"),
            "Guide · Setup"
        );
        assert_eq!(
            distinct_name("Other · Topic", "Guide · Home"),
            "Other · Topic"
        );
    }

    use crate::browser::VisitState;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    fn visit(address: &str, title: &str) -> Visit {
        Visit {
            dismissed_at: None,
            branch_settled_at: None,
            branch_start: false,
            later_at: None,
            seat: None,
            id: ulid::Ulid::new().to_string().parse().unwrap(),
            parent: None,
            url: url(address),
            title: title.into(),
            created_at: 0,
            opened_at: Some(0),
            state: VisitState::Opened,
            source: None,
        }
    }

    #[test]
    fn search_pages_give_the_typed_words() {
        for (address, query) in [
            ("https://duckduckgo.com/?q=tauri", Some("tauri")),
            ("https://www.google.com/search?q=cr%C3%A8me++br%C3%BBl%C3%A9e+recipe", Some("crème brûlée recipe")),
            ("https://www.youtube.com/results?search_query=rust+gtk", Some("rust gtk")),
            ("https://www.amazon.fr/s/ref=nb_sb_noss_2?url=search-alias%3Daps&field-keywords=lamp", Some("lamp")),
            ("https://www.amazon.fr/s?k=lagostina+pan", Some("lagostina pan")),
            ("https://www.reddit.com/r/starcraft/search/?q=harmstem", Some("harmstem")),
            // Not searches: a redirect, a token, a filter, a product reached from a search.
            ("https://www.google.com/url?q=http://example.org", None),
            ("https://example.org/?q=http://example.org", None),
            ("https://auth.example.org/search?q=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9eyJhbGci", None),
            ("https://github.com/Binoui/canopy/issues?q=is%3Aissue", None),
            ("https://www.amazon.fr/-/en/Lamp/dp/B0?keywords=lamp", None),
            ("https://duckduckgo.com/?q=+", None),
        ] {
            assert_eq!(search_query(&url(address)).as_deref(), query, "{address}");
        }
        let long = search_query(&url(&format!(
            "https://duckduckgo.com/?q={}",
            "word ".repeat(30)
        )));
        assert_eq!(long.unwrap().chars().count(), MAX_QUERY);
    }

    #[test]
    fn page_names_drop_the_site_around_the_title() {
        for (title, address, name) in [
            (
                "Reddit - The heart of the internet",
                "https://www.reddit.com/",
                "Reddit",
            ),
            (
                "Amazon.fr: books, DVDs, video games",
                "https://www.amazon.fr/",
                "Amazon.fr",
            ),
            ("Tauri 2.0 | Tauri", "https://tauri.app/", "Tauri"),
            (
                "Battle.net Account",
                "https://account.battle.net/?utm_source=app",
                "Battle.net Account",
            ),
            (
                "GitHub - tauri-apps/tauri: Build smaller apps",
                "https://github.com/tauri-apps/tauri",
                "tauri-apps/tauri",
            ),
            (
                "(84) kanjicoder - Twitch",
                "https://www.twitch.tv/kanjicoder",
                "kanjicoder",
            ),
            (
                "Compare · tauri-apps/tauri · GitHub",
                "https://github.com/tauri-apps/tauri/compare",
                "Compare · tauri-apps/tauri",
            ),
            (
                "Rust — Wikipédia",
                "https://fr.wikipedia.org/wiki/Rust",
                "Rust",
            ),
            ("Amazon.fr : lamp", "https://www.amazon.fr/gp/x", "lamp"),
            (
                "Shop | Amazon.co.uk",
                "https://www.amazon.co.uk/shop",
                "Shop",
            ),
            // A trailing name that is not the host's stays: it may be part of the title.
            (
                "Catseye Draught - Item - WoW Forever",
                "https://www.wowhead.com/forever/item=1",
                "Catseye Draught - Item - WoW Forever",
            ),
            (
                "Fire in Paris XIII ? : r/paris",
                "https://www.reddit.com/r/paris/comments/1",
                "Fire in Paris XIII ? : r/paris",
            ),
            ("GitHub", "https://github.com/login", "GitHub"),
            ("  ", "https://www.example.org/a", "example.org"),
            (
                "Notes: day one",
                "http://localhost:8080/notes",
                "Notes: day one",
            ),
        ] {
            assert_eq!(page_name(title, &url(address)), name, "{title}");
        }
    }

    #[test]
    fn trees_are_named_after_a_search_before_the_root_title() {
        let search = visit("https://duckduckgo.com/?q=tauri", "tauri at DuckDuckGo");
        let page = visit("https://tauri.app/", "Tauri 2.0 | Tauri");
        assert_eq!(tree_name(&search, [&page]), "tauri");

        let front = visit("https://www.amazon.fr/", "Amazon.fr: books, DVDs");
        let results = visit("https://www.amazon.fr/s?k=lamp", "Amazon.fr : lamp");
        assert_eq!(tree_name(&front, [&page, &results]), "lamp");
        assert_eq!(tree_name(&front, [&page]), "Amazon.fr");

        // Only a front page takes its name from a later search.
        let repository = visit(
            "https://github.com/tauri-apps/tauri",
            "GitHub - tauri-apps/tauri",
        );
        assert_eq!(tree_name(&repository, [&results]), "tauri-apps/tauri");
    }

    #[test]
    fn error_and_sign_in_pages_are_recognised() {
        for (address, title, error) in [
            (
                "https://github.com/Binoui/canopy/pull/32",
                "Page not found · GitHub · GitHub",
                true,
            ),
            ("https://example.org/missing", "404 Not Found", true),
            ("https://example.org/missing", "Error 404", true),
            ("https://example.org/broken", "502 Bad Gateway", true),
            (
                "https://www.reddit.com/r/x",
                "Reddit - Page not found",
                true,
            ),
            (
                "https://accounts.google.com/v3/signin",
                "Sign in - Google Accounts",
                true,
            ),
            (
                "https://github.com/login",
                "Sign in to GitHub · GitHub",
                true,
            ),
            ("https://example.org/", "Just a moment...", true),
            // Pages about errors, codes or signing in are real pages.
            (
                "https://doc.rust-lang.org/book/ch09-00-error-handling.html",
                "Error Handling - The Rust Programming Language",
                false,
            ),
            ("https://example.org/", "Route 404 road trip", false),
            (
                "https://www.wowhead.com/classic",
                "WoW Classic News and Guides",
                false,
            ),
            ("https://example.org/", "Login screens that work", false),
            (
                "https://example.org/",
                "Sign in to your account without a password: a guide",
                false,
            ),
            // A page about a status reads like one; it only loses its name to a real page under it.
            (
                "https://developer.mozilla.org/en-US/docs/Web/HTTP/Status/404",
                "404 Not Found - HTTP | MDN",
                true,
            ),
        ] {
            assert_eq!(is_error_page(title, &url(address)), error, "{title}");
        }
    }

    #[test]
    fn an_error_root_is_named_by_its_first_real_page() {
        let missing = visit(
            "https://github.com/Binoui/canopy/pull/32",
            "Page not found · GitHub · GitHub",
        );
        let sign_in = visit("https://github.com/session", "Sign in · GitHub");
        let pull = visit(
            "https://github.com/Binoui/canopy/pull/32",
            "Keep logins in a password manager · Pull Request #32 · Binoui/canopy",
        );
        assert_eq!(
            tree_name(&missing, [&sign_in, &pull]),
            "Keep logins in a password manager · Pull Request #32 · Binoui/canopy"
        );
        // Nothing better under it: the error page still names the tree.
        assert_eq!(tree_name(&missing, [&sign_in]), "Page not found");
        assert_eq!(tree_name(&missing, []), "Page not found");
        // A real root keeps its name whatever comes after it.
        let wowhead = visit(
            "https://www.wowhead.com/classic",
            "WoW Classic News and Guides",
        );
        assert_eq!(tree_name(&wowhead, [&pull]), "WoW Classic News and Guides");
    }
}
