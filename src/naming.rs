//! Names a tree from its own pages. No model: the words the user searched for when there
//! are some, otherwise the tree's topic or real content pages when the root is a hub or
//! error page, and the root page's title without site or boilerplate noise around it.

use std::collections::{HashMap, HashSet};

use url::Url;

use crate::browser::{Visit, VisitState};

/// Title separators that set a site's name or boilerplate apart from a page's own title.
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
const MAX_SUGGESTION_CHARS: usize = 52;
const MAX_NOTE_LEAD_CHARS: usize = 48;

/// Whole-tree inputs used to pick an automatic tree name or rename suggestions.
pub struct TreeNamingContext<'a> {
    pub root: &'a Visit,
    pub visits: Vec<&'a Visit>,
    pub pinned: Vec<&'a Visit>,
    pub last_visit: &'a Visit,
    pub note: Option<&'a str>,
}

/// The name of the tree rooted at `root`, whose direct children are `children` in creation
/// order.
pub fn tree_name<'a>(root: &'a Visit, children: impl IntoIterator<Item = &'a Visit>) -> String {
    let mut visits = vec![root];
    visits.extend(children);
    name_tree(&TreeNamingContext {
        root,
        visits,
        pinned: Vec::new(),
        last_visit: root,
        note: None,
    })
}

/// Names a tree from its full set of visits, pins, and active page.
pub fn name_tree(ctx: &TreeNamingContext<'_>) -> String {
    if let Some(query) = search_query(&ctx.root.url) {
        return query;
    }

    let root_id = ctx.root.id;
    let direct_children: Vec<&Visit> = ctx
        .visits
        .iter()
        .copied()
        .filter(|v| v.id != root_id && (v.parent == Some(root_id) || v.parent.is_none()))
        .collect();
    let other_visits: Vec<&Visit> = ctx
        .visits
        .iter()
        .copied()
        .filter(|v| v.id != root_id)
        .collect();

    let hub = is_hub_page(&ctx.root.title, &ctx.root.url);
    let error = is_error_page(&ctx.root.title, &ctx.root.url);

    // A tree started on a hub/front page is first about what was searched for there.
    if hub {
        if let Some(query) = direct_children
            .iter()
            .chain(other_visits.iter())
            .find_map(|v| search_query(&v.url))
        {
            return query;
        }
    }

    let is_real_for_hub = |v: &&Visit| {
        v.id != root_id
            && has_meaningful_identity(v)
            && !is_error_page(&v.title, &v.url)
            && !is_hub_page(&v.title, &v.url)
    };
    let is_real_for_error = |v: &&Visit| {
        v.id != root_id && has_meaningful_identity(v) && !is_error_page(&v.title, &v.url)
    };

    if hub {
        let real = prefer_opened(&other_visits, is_real_for_hub);
        if let Some(topic) = tree_topic(&real) {
            return topic;
        }
        if let Some(pin) = ctx.pinned.iter().copied().find(|v| is_real_for_hub(v)) {
            return visit_label_for_tree(pin);
        }
        if is_real_for_hub(&ctx.last_visit) {
            return visit_label_for_tree(ctx.last_visit);
        }
        if let Some(child) = direct_children.iter().copied().find(|v| is_real_for_hub(v)) {
            return visit_label_for_tree(child);
        }
        if let Some(first) = real.first().copied() {
            return visit_label_for_tree(first);
        }
        return page_name(&ctx.root.title, &ctx.root.url);
    }

    if error {
        let real = prefer_opened(&other_visits, is_real_for_error);
        if let Some(topic) = tree_topic(&real) {
            return topic;
        }
        if let Some(pin) = ctx.pinned.iter().copied().find(|v| is_real_for_error(v)) {
            return visit_label_for_tree(pin);
        }
        if is_real_for_error(&ctx.last_visit) {
            return visit_label_for_tree(ctx.last_visit);
        }
        if let Some(child) = direct_children
            .iter()
            .copied()
            .find(|v| is_real_for_error(v))
        {
            return visit_label_for_tree(child);
        }
        if let Some(first) = real.first().copied() {
            return visit_label_for_tree(first);
        }
        return page_name(&ctx.root.title, &ctx.root.url);
    }

    let root_name = page_name(&ctx.root.title, &ctx.root.url);
    let real_all = prefer_opened(&ctx.visits, |v| {
        has_meaningful_identity(v) && !is_error_page(&v.title, &v.url)
    });
    if real_all.len() >= 2 {
        if let Some(shared) = shared_title_segment(&real_all) {
            let root_pieces = split_title_pieces(&root_name);
            if root_pieces.len() >= 2
                && root_pieces
                    .iter()
                    .any(|piece| piece.eq_ignore_ascii_case(&shared))
            {
                return shared;
            }
        }
    }
    root_name
}

fn prefer_opened<'a>(visits: &[&'a Visit], predicate: impl Fn(&&Visit) -> bool) -> Vec<&'a Visit> {
    let opened: Vec<&Visit> = visits
        .iter()
        .copied()
        .filter(|v| v.state == VisitState::Opened && predicate(v))
        .collect();
    if !opened.is_empty() {
        return opened;
    }
    visits.iter().copied().filter(|v| predicate(v)).collect()
}

fn has_meaningful_identity(visit: &Visit) -> bool {
    !visit.title.trim().is_empty() || search_query(&visit.url).is_some()
}

fn visit_label_for_tree(visit: &Visit) -> String {
    search_query(&visit.url).unwrap_or_else(|| page_name(&visit.title, &visit.url))
}

/// Front pages, feeds, dashboards and launcher routes that start a session without being
/// its lasting topic once real content pages open under them.
pub fn is_hub_page(title: &str, url: &Url) -> bool {
    if title.trim().is_empty() || search_query(url).is_some() || is_error_page(title, url) {
        return false;
    }
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|part| !part.is_empty()).collect())
        .unwrap_or_default();

    // Strip a leading locale prefix such as /en/ or /en-US/.
    let tail = match segments.first() {
        Some(first) if is_locale_segment(first) => &segments[1..],
        _ => &segments[..],
    };

    if tail.is_empty() {
        // A bare root `/` is a hub when its title matches the site brand or is a
        // generic site landing page.
        let host = site_key(url);
        let brands = brands(host);
        let cleaned = page_name(title, url);
        let cleaned_key = key(&cleaned);
        return (!cleaned_key.is_empty() && brands.contains(&cleaned_key))
            || is_generic_hub_title(&cleaned);
    }

    const HUB_SEGMENTS: [&str; 20] = [
        "home",
        "feed",
        "explore",
        "discover",
        "popular",
        "all",
        "trending",
        "top",
        "newest",
        "front",
        "news",
        "inbox",
        "notifications",
        "dashboard",
        "portal",
        "index",
        "index.html",
        "index.htm",
        "start",
        "new",
    ];
    if tail.len() == 1 {
        let lower = tail[0].to_ascii_lowercase();
        return HUB_SEGMENTS.contains(&lower.as_str());
    }
    // Gmail-style /mail/u/0/ inbox roots.
    tail.len() == 3
        && tail[0].eq_ignore_ascii_case("mail")
        && tail[1].eq_ignore_ascii_case("u")
        && tail[2].bytes().all(|b| b.is_ascii_digit())
}

fn is_locale_segment(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    match bytes.len() {
        2 => bytes.iter().all(u8::is_ascii_alphabetic),
        5 => {
            bytes[2] == b'-'
                && bytes[0..2].iter().all(u8::is_ascii_alphabetic)
                && bytes[3..5].iter().all(u8::is_ascii_alphabetic)
        }
        _ => false,
    }
}

fn is_generic_hub_title(name: &str) -> bool {
    const HUB_TITLES: [&str; 12] = [
        "hacker news",
        "home",
        "feed",
        "explore",
        "dashboard",
        "inbox",
        "notifications",
        "new tab",
        "start",
        "portal",
        "news",
        "front page",
    ];
    let lower = name.trim().to_ascii_lowercase();
    HUB_TITLES.contains(&lower.as_str())
}

/// Extracts a concise shared topic across multiple real pages in a tree without any model.
pub fn tree_topic(visits: &[&Visit]) -> Option<String> {
    if visits.len() < 2 {
        return None;
    }
    if let Some(segment) = shared_title_segment(visits) {
        return Some(segment);
    }
    shared_ngram_topic(visits)
}

fn shared_title_segment(visits: &[&Visit]) -> Option<String> {
    let total = visits.len();
    if total < 2 {
        return None;
    }
    let mut counts: HashMap<String, (usize, usize, String)> = HashMap::new();
    for (page_idx, visit) in visits.iter().enumerate() {
        let name = page_name(&visit.title, &visit.url);
        let mut seen_in_page = HashSet::new();
        for piece in split_title_pieces(&name) {
            let trimmed = piece.trim();
            let norm = key(trimmed);
            if norm.len() < 3
                || trimmed.chars().count() > 48
                || is_wrapper_piece(trimmed)
                || !seen_in_page.insert(norm.clone())
            {
                continue;
            }
            counts
                .entry(norm)
                .and_modify(|(count, _, _)| *count += 1)
                .or_insert_with(|| (1, page_idx, trimmed.to_owned()));
        }
    }

    counts
        .into_values()
        .filter(|(count, _, _)| {
            if total == 2 {
                *count == 2
            } else {
                *count >= 2 && *count * 2 >= total
            }
        })
        .max_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.2.chars().count().cmp(&b.2.chars().count()))
        })
        .map(|(_, _, text)| text)
}

fn shared_ngram_topic(visits: &[&Visit]) -> Option<String> {
    let total = visits.len();
    if total < 2 {
        return None;
    }
    let distinct_hosts: HashSet<&str> = visits.iter().map(|v| site_key(&v.url)).collect();
    // Require either 3+ pages or 2+ pages across different sites so two unrelated pages on
    // the same host don't collapse to a single accidental word.
    if total < 3 && distinct_hosts.len() < 2 {
        return None;
    }

    // Map normalized phrase -> (doc_freq, word_count, first_page_idx, best_surface)
    let mut stats: HashMap<String, (usize, usize, usize, String)> = HashMap::new();
    for (page_idx, visit) in visits.iter().enumerate() {
        let name = page_name(&visit.title, &visit.url);
        let mut tokens = tokenize_for_topic(&name);
        if let Some(slug) = url_slug_name(&visit.url) {
            let slug_tokens = tokenize_for_topic(&slug);
            if !slug_tokens.is_empty() {
                // Separate title and slug with a boundary so n-grams don't bridge them.
                tokens.push((String::new(), String::new()));
                tokens.extend(slug_tokens);
            }
        }
        let mut seen = HashSet::new();
        for n in 1..=3 {
            if tokens.len() < n {
                continue;
            }
            for window in tokens.windows(n) {
                if window.iter().any(|(norm, _)| norm.is_empty()) {
                    continue;
                }
                // For single words, require at least 3 chars (or 2+ uppercase like "AI", "UI").
                if n == 1 {
                    let (ref norm, ref surf) = window[0];
                    let is_acronym =
                        surf.len() >= 2 && surf.chars().all(|c| c.is_ascii_uppercase());
                    if norm.chars().count() < 3 && !is_acronym {
                        continue;
                    }
                }
                let norm = window
                    .iter()
                    .map(|(n, _)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let surface = window
                    .iter()
                    .map(|(_, s)| s.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                if surface.chars().count() > 40 || !seen.insert(norm.clone()) {
                    continue;
                }
                stats
                    .entry(norm)
                    .and_modify(|(df, _, _, best)| {
                        *df += 1;
                        if uppercase_score(&surface) > uppercase_score(best) {
                            *best = surface.clone();
                        }
                    })
                    .or_insert_with(|| (1, n, page_idx, surface));
            }
        }
    }

    stats
        .into_values()
        .filter(|(df, n, _, _)| {
            if *df < 2 {
                return false;
            }
            if total == 2 {
                // With only 2 pages (across different hosts), require a 2+ word phrase.
                *n >= 2 && *df == 2
            } else if *n == 1 {
                *df * 2 >= total
            } else {
                *df * 3 >= total
            }
        })
        .max_by(|a, b| {
            // Prefer longer phrases (3-gram > 2-gram > 1-gram) when document frequency matches.
            let score = |item: &(usize, usize, usize, String)| -> usize {
                let len_bonus = match item.1 {
                    3 => 3,
                    2 => 2,
                    _ => 0,
                };
                item.0 * 4 + len_bonus
            };
            score(a)
                .cmp(&score(b))
                .then_with(|| a.0.cmp(&b.0))
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| b.2.cmp(&a.2))
        })
        .map(|(_, _, _, surface)| surface)
}

fn uppercase_score(text: &str) -> usize {
    text.chars().filter(|c| c.is_uppercase()).count()
}

fn tokenize_for_topic(text: &str) -> Vec<(String, String)> {
    const STOPWORDS: [&str; 64] = [
        "the",
        "and",
        "for",
        "with",
        "from",
        "that",
        "this",
        "how",
        "what",
        "why",
        "when",
        "where",
        "into",
        "about",
        "your",
        "you",
        "are",
        "was",
        "were",
        "have",
        "has",
        "not",
        "but",
        "can",
        "all",
        "new",
        "get",
        "use",
        "using",
        "guide",
        "docs",
        "documentation",
        "page",
        "home",
        "part",
        "overview",
        "introduction",
        "intro",
        "article",
        "post",
        "blog",
        "wiki",
        "best",
        "top",
        "more",
        "out",
        "our",
        "its",
        "one",
        "two",
        "les",
        "des",
        "une",
        "pour",
        "dans",
        "avec",
        "sur",
        "par",
        "est",
        "qui",
        "que",
        "plus",
        "tout",
        "aux",
    ];
    let mut out = Vec::new();
    for raw in text.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_') {
        let trimmed = raw.trim_matches(|c: char| c == '-' || c == '_');
        if trimmed.is_empty() {
            continue;
        }
        let norm = key(trimmed);
        if norm.len() < 2
            || norm.bytes().all(|b| b.is_ascii_digit())
            || STOPWORDS.contains(&norm.as_str())
        {
            out.push((String::new(), String::new()));
            continue;
        }
        out.push((norm, trimmed.to_owned()));
    }
    out
}

fn split_title_pieces(title: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    while let Some((at, separator)) = SEPARATORS
        .iter()
        .filter_map(|separator| Some((start + title[start..].find(separator)?, separator)))
        .min_by_key(|&(at, _)| at)
    {
        pieces.push(title[start..at].trim());
        start = at + separator.len();
    }
    pieces.push(title[start..].trim());
    pieces
}

/// Shortens automatically-named open tab titles that share a separated prefix or suffix
/// with sibling open tabs, without ever creating a collision or touching manual names.
pub fn disambiguate_open_tree_titles(entries: &[(String, bool)]) -> Vec<String> {
    // Split each title on its first matching separator and count piece frequency across tabs.
    let parsed: Vec<Option<(&'static str, Vec<&str>)>> = entries
        .iter()
        .map(|(title, _)| {
            [" · ", " - ", " | ", " — ", " – ", " : "]
                .into_iter()
                .find_map(|sep| {
                    let pieces: Vec<&str> = title.split(sep).map(str::trim).collect();
                    (pieces.len() >= 2).then_some((sep, pieces))
                })
        })
        .collect();

    let mut piece_tabs: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, item) in parsed.iter().enumerate() {
        let Some((_, pieces)) = item else {
            continue;
        };
        let mut seen = HashSet::new();
        for piece in pieces {
            let norm = piece.to_lowercase();
            if seen.insert(norm.clone()) {
                piece_tabs.entry(norm).or_default().push(i);
            }
        }
    }

    let has_unique_piece: Vec<bool> = parsed
        .iter()
        .map(|item| {
            item.as_ref().is_some_and(|(_, pieces)| {
                pieces.iter().any(|piece| {
                    piece_tabs
                        .get(&piece.to_lowercase())
                        .is_some_and(|tabs| tabs.len() == 1)
                })
            })
        })
        .collect();

    // A shared piece is safely droppable only if every tab containing it keeps at least one
    // unique piece (or is manually named and therefore untouched).
    let droppable: HashSet<String> = piece_tabs
        .iter()
        .filter(|(_, tabs)| {
            tabs.len() >= 2
                && tabs
                    .iter()
                    .all(|&idx| entries[idx].1 || has_unique_piece[idx])
        })
        .map(|(norm, _)| norm.clone())
        .collect();

    let mut proposed: Vec<Option<String>> = vec![None; entries.len()];
    for (i, (title, custom)) in entries.iter().enumerate() {
        if *custom {
            continue;
        }
        let Some((sep, pieces)) = &parsed[i] else {
            continue;
        };
        let kept: Vec<&str> = pieces
            .iter()
            .copied()
            .filter(|piece| !droppable.contains(&piece.to_lowercase()))
            .collect();
        if !kept.is_empty() && kept.len() < pieces.len() {
            let candidate = kept.join(sep);
            if candidate != *title {
                proposed[i] = Some(candidate);
            }
        }
    }

    // Count collisions across proposed and unchanged titles before committing.
    let mut freq: HashMap<String, usize> = HashMap::new();
    for (i, (orig, _)) in entries.iter().enumerate() {
        let final_title = proposed[i].as_deref().unwrap_or(orig.as_str());
        *freq.entry(final_title.to_lowercase()).or_default() += 1;
    }

    entries
        .iter()
        .enumerate()
        .map(|(i, (orig, _))| match &proposed[i] {
            Some(cand) if freq.get(&cand.to_lowercase()).copied().unwrap_or(0) == 1 => {
                let hits_other_orig = entries
                    .iter()
                    .enumerate()
                    .any(|(j, (other, _))| j != i && other.eq_ignore_ascii_case(cand));
                if hits_other_orig {
                    orig.clone()
                } else {
                    cand.clone()
                }
            }
            _ => orig.clone(),
        })
        .collect()
}

/// Extracts a concise leading phrase from a tree note for rename suggestions.
pub fn note_lead(note: &str) -> Option<String> {
    let first_line = note.lines().map(str::trim).find(|line| !line.is_empty())?;
    let sentence = first_line
        .split_once(". ")
        .map_or(first_line, |(head, _)| head)
        .trim()
        .trim_end_matches(['.', ':', ';', ',']);
    if sentence.is_empty() {
        return None;
    }
    Some(trim_on_word_boundary(sentence, MAX_NOTE_LEAD_CHARS))
}

fn trim_on_word_boundary(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let cut = text
        .char_indices()
        .nth(max_chars)
        .map_or(text.len(), |(idx, _)| idx);
    let prefix = &text[..cut];
    let trimmed = prefix
        .rfind(char::is_whitespace)
        .filter(|&space| space > prefix.len() / 2)
        .map_or(prefix, |space| &prefix[..space])
        .trim_end();
    format!("{trimmed}…")
}

/// One-click rename suggestions for a session/tree, ordered from most specific intent to
/// broadest fallback, deduplicated and excluding the current title.
pub fn tree_name_suggestions(
    ctx: &TreeNamingContext<'_>,
    bookmark_title: Option<&str>,
    current_title: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let current_norm = current_title.trim().to_lowercase();
    if !current_norm.is_empty() {
        seen.insert(current_norm);
    }

    let mut push = |candidate: Option<String>| {
        if out.len() >= 4 {
            return;
        }
        let Some(raw) = candidate else {
            return;
        };
        let cleaned = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            return;
        }
        let capped = trim_on_word_boundary(&cleaned, MAX_SUGGESTION_CHARS);
        if seen.insert(capped.to_lowercase()) {
            out.push(capped);
        }
    };

    // 1. Automatic tree name (especially handy when currently custom-renamed or shortened).
    push(Some(name_tree(ctx)));

    // 2. Leading phrase of the tree's note.
    push(ctx.note.and_then(note_lead));

    // 3. Matching bookmark title.
    push(
        bookmark_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
    );

    // 4. Search query anywhere in the tree.
    push(ctx.visits.iter().find_map(|v| search_query(&v.url)));

    // 5. Whole-tree consensus topic across real content pages (excluding search results).
    let real: Vec<&Visit> = ctx
        .visits
        .iter()
        .copied()
        .filter(|v| {
            search_query(&v.url).is_none()
                && !is_error_page(&v.title, &v.url)
                && !is_hub_page(&v.title, &v.url)
        })
        .collect();
    push(tree_topic(&real));

    // 6. Active (`last_visit`) page name.
    if !is_error_page(&ctx.last_visit.title, &ctx.last_visit.url) {
        push(Some(page_name(&ctx.last_visit.title, &ctx.last_visit.url)));
    }

    // 7. First pinned page name.
    if let Some(pin) = ctx
        .pinned
        .iter()
        .copied()
        .find(|v| !is_error_page(&v.title, &v.url))
    {
        push(Some(page_name(&pin.title, &pin.url)));
    }

    // 8. Root page name.
    if !is_error_page(&ctx.root.title, &ctx.root.url) {
        push(Some(page_name(&ctx.root.title, &ctx.root.url)));
    }

    // 9. Readable URL slug of the active or root page.
    push(url_slug_name(&ctx.last_visit.url).or_else(|| url_slug_name(&ctx.root.url)));

    out
}

/// One-click rename suggestions for an individual page in the sidebar.
pub fn page_name_suggestions(
    forest: &crate::forest::ForestProjection,
    id: crate::browser::VisitId,
    bookmark_title: Option<&str>,
    current_label: &str,
) -> Vec<String> {
    let Some(visit) = forest.visit(id) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let current_norm = current_label.trim().to_lowercase();
    if !current_norm.is_empty() {
        seen.insert(current_norm);
    }

    let mut push = |candidate: Option<String>| {
        if out.len() >= 3 {
            return;
        }
        let Some(raw) = candidate else {
            return;
        };
        let cleaned = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            return;
        }
        let capped = trim_on_word_boundary(&cleaned, MAX_SUGGESTION_CHARS);
        if seen.insert(capped.to_lowercase()) {
            out.push(capped);
        }
    };

    push(
        bookmark_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
    );
    push(search_query(&visit.url));
    push(Some(short_name(forest, id)));
    push(Some(page_name(&visit.title, &visit.url)));
    push(url_slug_name(&visit.url));

    out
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

/// A readable fallback name extracted from a descriptive URL path slug, skipping IDs,
/// hashes, locales and auth utility paths.
pub fn url_slug_name(url: &Url) -> Option<String> {
    const SKIP: [&str; 22] = [
        "index",
        "index.html",
        "index.htm",
        "home",
        "login",
        "signin",
        "sign-in",
        "logout",
        "auth",
        "oauth",
        "session",
        "callback",
        "redirect",
        "docs",
        "doc",
        "wiki",
        "blog",
        "posts",
        "articles",
        "pages",
        "watch",
        "results",
    ];
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    for raw in segments.iter().rev() {
        let stripped = raw
            .strip_suffix(".html")
            .or_else(|| raw.strip_suffix(".htm"))
            .or_else(|| raw.strip_suffix(".md"))
            .or_else(|| raw.strip_suffix(".php"))
            .unwrap_or(raw);
        let decoded = url::form_urlencoded::parse(format!("x={stripped}").as_bytes())
            .next()
            .map(|(_, v)| v.into_owned())
            .unwrap_or_else(|| stripped.to_owned());
        let lower = decoded.to_ascii_lowercase();
        if decoded.chars().count() < 3
            || is_locale_segment(&decoded)
            || SKIP.contains(&lower.as_str())
            || looks_like_id(&decoded)
        {
            continue;
        }
        let words: Vec<&str> = decoded
            .split(['-', '_', '+'])
            .filter(|w| !w.is_empty())
            .collect();
        if words.is_empty() {
            continue;
        }
        let joined = words.join(" ");
        let formatted = if joined.chars().all(|c| !c.is_uppercase()) {
            let mut chars = joined.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => continue,
            }
        } else {
            joined
        };
        return Some(trim_on_word_boundary(&formatted, MAX_SUGGESTION_CHARS));
    }
    None
}

fn looks_like_id(segment: &str) -> bool {
    // Pure digits, version tags (v1, v2), hex hashes (>= 8 hex chars), or UUIDs.
    if segment.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if segment.len() <= 4
        && (segment.starts_with('v') || segment.starts_with('V'))
        && segment[1..]
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.')
    {
        return true;
    }
    let hex_only = segment.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    if hex_only && segment.bytes().filter(|b| b.is_ascii_hexdigit()).count() >= 8 {
        return true;
    }
    // Opaque mixed-case tokens without separators (e.g. YouTube video IDs, base64 tokens).
    if segment.len() >= 10
        && !segment.contains('-')
        && !segment.contains('_')
        && segment.bytes().any(|b| b.is_ascii_digit())
        && segment.bytes().any(|b| b.is_ascii_uppercase())
        && segment.bytes().any(|b| b.is_ascii_lowercase())
    {
        return true;
    }
    false
}

/// A page's title without its site's name or web boilerplate, or the site's name alone
/// for a front page.
pub fn page_name(title: &str, url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host);
    let title = strip_leading_badges(title.trim());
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
        // The title was just the site's brand on a deep descriptive page.
        if let Some(slug) = descriptive_slug(url) {
            return slug;
        }
        return piece(&pieces[0]).to_owned();
    }

    // Strip trailing Pull Request / Issue / Merge Request metadata (and trailing repo slug
    // that follows it, e.g. "Fix bug · Pull Request #32 · owner/repo").
    if let Some(pr_idx) = (first + 1..last).find(|&idx| is_pr_or_issue_piece(piece(&pieces[idx]))) {
        last = pr_idx;
    }

    // Strip trailing email addresses and any webmail brand after them
    // (e.g. "Inbox - alice@example.com - Gmail").
    if let Some(email_idx) = (first + 1..last).find(|&idx| is_email_piece(piece(&pieces[idx]))) {
        last = email_idx;
    }

    // Strip generic wrapper pieces at the edges when a real title remains.
    while last > first + 1 && is_wrapper_piece(piece(&pieces[first])) {
        first += 1;
    }
    while last > first + 1 && is_wrapper_piece(piece(&pieces[last - 1])) {
        last -= 1;
    }

    let name = title[pieces[first].0..pieces[last - 1].1].trim();
    // "owner/repository: what it does" is named by its path.
    let name = match name.split_once(": ") {
        Some((path, _)) if path.contains('/') && !path.contains(' ') => path,
        _ => name,
    };

    if is_generic_title(name) {
        if let Some(slug) = url_slug_name(url) {
            return slug;
        }
    }

    name.to_owned()
}

fn strip_leading_badges(mut title: &str) -> &str {
    loop {
        // "(84) kanjicoder" or "[3] Inbox" counts unread items; not part of the name.
        if let Some(rest) = title
            .strip_prefix('(')
            .and_then(|rest| rest.split_once(") "))
            .filter(|(count, _)| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
            .map(|(_, rest)| rest.trim_start())
        {
            title = rest;
            continue;
        }
        if let Some(rest) = title
            .strip_prefix('[')
            .and_then(|rest| rest.split_once("] "))
            .filter(|(count, _)| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
            .map(|(_, rest)| rest.trim_start())
        {
            title = rest;
            continue;
        }
        if let Some(rest) = title
            .strip_prefix("• ")
            .or_else(|| title.strip_prefix("● "))
            .map(str::trim_start)
        {
            title = rest;
            continue;
        }
        return title;
    }
}

fn is_pr_or_issue_piece(piece: &str) -> bool {
    let lower = piece.trim().to_ascii_lowercase();
    for prefix in [
        "pull request #",
        "issue #",
        "merge request !",
        "discussion #",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
        }
    }
    false
}

fn is_email_piece(piece: &str) -> bool {
    let piece = piece.trim();
    if piece.contains(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = piece.split_once('@') else {
        return false;
    };
    !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

fn is_wrapper_piece(piece: &str) -> bool {
    const WRAPPERS: [&str; 7] = [
        "home",
        "overview",
        "documentation",
        "docs",
        "welcome",
        "index",
        "main",
    ];
    WRAPPERS.contains(&piece.trim().to_ascii_lowercase().as_str())
}

fn is_generic_title(name: &str) -> bool {
    const GENERIC: [&str; 9] = [
        "loading",
        "loading...",
        "loading…",
        "untitled",
        "new tab",
        "dashboard",
        "app",
        "document",
        "index",
    ];
    GENERIC.contains(&name.trim().to_ascii_lowercase().as_str())
}

/// Only replaces a brand-only title with a URL slug when the slug has multiple words
/// (hyphen/underscore separated), so short paths like `/login` keep the brand name.
fn descriptive_slug(url: &Url) -> Option<String> {
    let slug = url_slug_name(url)?;
    slug.contains(' ').then_some(slug)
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
            "Keep logins in a password manager"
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

    #[test]
    fn page_names_strip_web_boilerplate_and_use_slug_for_generic_titles() {
        for (title, address, expected) in [
            (
                "Keep logins in a password manager · Pull Request #32 · Binoui/canopy",
                "https://github.com/Binoui/canopy/pull/32",
                "Keep logins in a password manager",
            ),
            (
                "Frame pacing drops · Issue #209 · Binoui/canopy",
                "https://github.com/Binoui/canopy/issues/209",
                "Frame pacing drops",
            ),
            (
                "Add Vulkan import · Merge Request !44 · group/proj",
                "https://gitlab.com/group/proj/-/merge_requests/44",
                "Add Vulkan import",
            ),
            (
                "[3] Inbox - alice@example.com - Gmail",
                "https://mail.google.com/mail/u/0/#inbox",
                "Inbox",
            ),
            (
                "• Drafts - bob@work.org - Fastmail",
                "https://app.fastmail.com/mail/Drafts",
                "Drafts",
            ),
            (
                "Home - Rust Reference",
                "https://doc.rust-lang.org/reference/",
                "Rust Reference",
            ),
            (
                "Vulkan Guide | Documentation",
                "https://vulkan.org/guide",
                "Vulkan Guide",
            ),
            (
                "Dashboard",
                "https://docs.example.org/guides/vulkan-dma-buf",
                "Vulkan dma buf",
            ),
            (
                "Loading...",
                "https://example.org/docs/async-io.html",
                "Async io",
            ),
            (
                "GitHub",
                "https://github.com/orgs/canopy/vulkan-dma-buf",
                "Vulkan dma buf",
            ),
        ] {
            assert_eq!(page_name(title, &url(address)), expected, "{title}");
        }
    }

    #[test]
    fn hub_roots_promote_real_content_pins_and_topics() {
        let reddit = visit(
            "https://www.reddit.com/",
            "Reddit - The heart of the internet",
        );
        let post = visit(
            "https://www.reddit.com/r/rust/comments/1/gpui_frame_pacing/",
            "GPUI frame pacing on Linux : r/rust",
        );
        assert_eq!(
            name_tree(&TreeNamingContext {
                root: &reddit,
                visits: vec![&reddit],
                pinned: vec![],
                last_visit: &reddit,
                note: None,
            }),
            "Reddit"
        );
        assert_eq!(
            name_tree(&TreeNamingContext {
                root: &reddit,
                visits: vec![&reddit, &post],
                pinned: vec![],
                last_visit: &post,
                note: None,
            }),
            "GPUI frame pacing on Linux : r/rust"
        );

        // Pinned real page beats a hub dashboard root and unpinned children.
        let dashboard = visit("https://github.com/notifications", "Notifications · GitHub");
        let issue = visit(
            "https://github.com/Binoui/canopy/issues/12",
            "Vulkan swapchain sync · Issue #12 · Binoui/canopy",
        );
        let pinned_pr = visit(
            "https://github.com/Binoui/canopy/pull/15",
            "Per-pane session navigation · Pull Request #15 · Binoui/canopy",
        );
        assert_eq!(
            name_tree(&TreeNamingContext {
                root: &dashboard,
                visits: vec![&dashboard, &issue, &pinned_pr],
                pinned: vec![&pinned_pr],
                last_visit: &issue,
                note: None,
            }),
            "Per-pane session navigation"
        );

        // Multi-host shared phrase under a hub root extracts the common topic.
        let hn = visit("https://news.ycombinator.com/", "Hacker News");
        let p1 = visit(
            "https://blog.example.org/vulkan-dma-buf-export",
            "Vulkan DMA-BUF export in Linux",
        );
        let p2 = visit(
            "https://docs.other.org/linux-vulkan-dma-buf",
            "Importing Vulkan DMA-BUF textures",
        );
        let p3 = visit(
            "https://mesa.example.net/fences",
            "Debugging Vulkan DMA-BUF fences",
        );
        assert_eq!(
            name_tree(&TreeNamingContext {
                root: &hn,
                visits: vec![&hn, &p1, &p2, &p3],
                pinned: vec![],
                last_visit: &p3,
                note: None,
            }),
            "Vulkan DMA-BUF"
        );

        // Unrelated pages do not invent a bogus topic.
        let u1 = visit("https://a.example.org/pie", "Apple pie recipe");
        let u2 = visit("https://b.example.org/rust", "Rust borrow checker");
        let u3 = visit("https://c.example.org/weather", "Paris weather");
        assert_eq!(tree_topic(&[&u1, &u2, &u3]), None);

        // Shared separated title segment collapses a multi-page docs tree to its umbrella name.
        let t1 = visit(
            "https://tokio.rs/tutorial/hello",
            "Tokio tutorial · Hello Tokio",
        );
        let t2 = visit(
            "https://tokio.rs/tutorial/spawning",
            "Tokio tutorial · Spawning",
        );
        let t3 = visit(
            "https://tokio.rs/tutorial/shared",
            "Tokio tutorial · Shared state",
        );
        assert_eq!(
            name_tree(&TreeNamingContext {
                root: &t1,
                visits: vec![&t1, &t2, &t3],
                pinned: vec![],
                last_visit: &t3,
                note: None,
            }),
            "Tokio tutorial"
        );
    }

    #[test]
    fn disambiguate_open_tree_titles_shortens_shared_parts_without_collisions() {
        let out = disambiguate_open_tree_titles(&[
            ("Guide · Setup".into(), false),
            ("Guide · Reference".into(), false),
        ]);
        assert_eq!(out, vec!["Setup", "Reference"]);

        // Manual custom names stay untouched.
        let out = disambiguate_open_tree_titles(&[
            ("Guide · Setup".into(), true),
            ("Guide · Reference".into(), false),
        ]);
        assert_eq!(out, vec!["Guide · Setup", "Reference"]);

        // Never strip ambiguous shared parts when a tab would lose its distinguishing repo.
        let out = disambiguate_open_tree_titles(&[
            ("Binoui/canopy · Issues".into(), false),
            ("Binoui/canopy · Pull requests".into(), false),
            ("serde-rs/serde · Issues".into(), false),
        ]);
        assert_eq!(
            out,
            vec![
                "Binoui/canopy · Issues",
                "Binoui/canopy · Pull requests",
                "serde-rs/serde · Issues",
            ]
        );

        // Never collide with another tab's already-short title.
        let out = disambiguate_open_tree_titles(&[
            ("Guide · Setup".into(), false),
            ("Setup".into(), false),
        ]);
        assert_eq!(out, vec!["Guide · Setup", "Setup"]);
    }

    #[test]
    fn tree_name_suggestions_ranks_note_bookmark_search_topic_and_deduplicates() {
        let root = visit("https://news.ycombinator.com/", "Hacker News");
        let search = visit(
            "https://duckduckgo.com/?q=vulkan+dma+buf",
            "vulkan dma buf at DuckDuckGo",
        );
        let p1 = visit(
            "https://docs.example.org/guides/vulkan-dma-buf",
            "Vulkan DMA-BUF import",
        );
        let ctx = TreeNamingContext {
            root: &root,
            visits: vec![&root, &search, &p1],
            pinned: vec![&p1],
            last_visit: &p1,
            note: Some("Check Linux frame import path. Follow up after tests."),
        };

        let suggestions = tree_name_suggestions(&ctx, Some("Vulkan Graphics"), "Custom name");
        assert_eq!(suggestions.len(), 4);
        assert_eq!(suggestions[0], "vulkan dma buf");
        assert_eq!(suggestions[1], "Check Linux frame import path");
        assert_eq!(suggestions[2], "Vulkan Graphics");
        assert_eq!(suggestions[3], "Vulkan DMA-BUF import");

        // The current title is excluded from suggestions.
        let without_current =
            tree_name_suggestions(&ctx, Some("Vulkan Graphics"), "vulkan dma buf");
        assert!(!without_current
            .iter()
            .any(|s| s.eq_ignore_ascii_case("vulkan dma buf")));
        assert_eq!(without_current[0], "Check Linux frame import path");
    }
}
