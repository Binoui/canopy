//! Palette results in display order and the default selection.

use url::Url;

use crate::{
    address::{destination_with, Destination, SearchEngine},
    browser::{
        match_bookmarks, Bookmark, BookmarkMatches, ImportedPage, SearchHit, TreeId, VisitId,
    },
    forest::ForestProjection,
    naming::site_key,
};

pub(crate) const GROUP_LIMIT: usize = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaletteScope {
    NewTree,
    From(VisitId),
}

#[derive(Clone, Debug, PartialEq)]
pub enum PaletteItem {
    Page(VisitId),
    Tree(TreeId),
    Saved {
        capture: i64,
        title: String,
        excerpt: String,
    },
    Go(Url),
    Suggestion(crate::suggest::Suggestion),
    /// A page from imported browser history.
    Imported(ImportedPage),
    Bookmark(Bookmark),
    WebSearch {
        url: Url,
        query: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportedSource {
    Chrome,
    Chromium,
    Brave,
    Firefox,
    Other,
}

impl ImportedSource {
    pub fn from_source(source: Option<&str>) -> Self {
        let prefix = source
            .and_then(|value| value.split(':').next())
            .unwrap_or_default();
        match prefix {
            "chrome" => Self::Chrome,
            "chromium" => Self::Chromium,
            "brave" => Self::Brave,
            "firefox" => Self::Firefox,
            _ => Self::Other,
        }
    }

    fn common(pages: &[ImportedPage]) -> Self {
        let mut iter = pages
            .iter()
            .take(GROUP_LIMIT)
            .map(|page| Self::from_source(page.source.as_deref()));
        let Some(first) = iter.next() else {
            return Self::Other;
        };
        if iter.all(|source| source == first) {
            first
        } else {
            Self::Other
        }
    }

    fn group_title(self) -> &'static str {
        match self {
            Self::Chrome => "From Chrome",
            Self::Chromium => "From Chromium",
            Self::Brave => "From Brave",
            Self::Firefox => "From Firefox",
            Self::Other => "Imported",
        }
    }

    pub fn browser_name(self) -> Option<&'static str> {
        match self {
            Self::Chrome => Some("Chrome"),
            Self::Chromium => Some("Chromium"),
            Self::Brave => Some("Brave"),
            Self::Firefox => Some("Firefox"),
            Self::Other => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Group {
    Suggested,
    Pending,
    Web,
    Trees,
    Forest,
    Bookmarks,
    Saved,
    Imported(ImportedSource),
    Elsewhere,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Suggested => "Suggested",
            Group::Pending => "Waiting in this tree",
            Group::Web => "On the web",
            Group::Trees => "Trees",
            Group::Forest => "Pages",
            Group::Bookmarks => "Bookmarks",
            Group::Saved => "Saved text",
            Group::Imported(source) => source.group_title(),
            Group::Elsewhere => "Elsewhere",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum DefaultRow {
    First,
    Bookmark,
    TypedAddress,
    SiteOrSearch,
}

pub(crate) struct WebResults {
    pub go: Option<Url>,
    pub search: Url,
    pub default: DefaultRow,
}

pub(crate) fn web_results<'a>(
    query: &str,
    engine: &SearchEngine,
    pages: impl Iterator<Item = &'a Url>,
    bookmarks: &BookmarkMatches<'a>,
    new_tree: bool,
) -> anyhow::Result<WebResults> {
    let search = match destination_with(query, engine)? {
        Destination::Address(url) => {
            return Ok(WebResults {
                go: Some(url),
                search: engine.search_url(query),
                default: DefaultRow::TypedAddress,
            })
        }
        Destination::Search(url) => url,
    };
    let mut results = WebResults {
        go: None,
        search,
        default: if new_tree && bookmarks.opens_first_in_new_tree {
            DefaultRow::Bookmark
        } else {
            DefaultRow::First
        },
    };
    if !query
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || (new_tree
            && bookmarks
                .rows
                .first()
                .is_some_and(|b| b.title.trim().eq_ignore_ascii_case(query)))
    {
        return Ok(results);
    }

    let mut best: Option<(&str, &Url)> = None;
    for url in pages.chain(bookmarks.rows.iter().map(|b| &b.url)) {
        let Some(domain) = url.domain().and_then(psl::domain_str) else {
            continue;
        };
        if !domain
            .split_once('.')
            .is_some_and(|(name, _)| name.eq_ignore_ascii_case(query))
        {
            continue;
        }
        results.default = DefaultRow::SiteOrSearch;
        if let Some((previous_domain, previous)) = best {
            if previous_domain != domain {
                return Ok(results);
            }
            let rank = |u: &Url| (site_key(u) == domain, u.scheme() == "https");
            if rank(previous) >= rank(url) {
                continue;
            }
        }
        best = Some((domain, url));
    }
    if let Some((_, url)) = best {
        // The origin excludes the visit's path, query, fragment and credentials.
        results.go = Some(Url::parse(&url.origin().ascii_serialization())?);
    }
    Ok(results)
}

/// The palette's results for `query`, in display order, and the item Enter runs first.
/// Pages and saved text stay distinct: a saved-text hit opens the local reader. Imported
/// pages already in the forest are left out, so the forest's own visit wins.
///
/// Enter runs a typed address or a known site's home page. From a page, the palette finds what
/// the forest already holds, so its pages come first. A new tree starts from what was typed,
/// so the address or the web search comes first, and words that name a bookmark open it.
pub fn results(
    query: &str,
    hits: Vec<SearchHit>,
    imported: Vec<ImportedPage>,
    bookmarks: &[Bookmark],
    forest: &ForestProjection,
    scope: PaletteScope,
    engine: &SearchEngine,
) -> (Vec<(Group, PaletteItem)>, usize) {
    let query = query.trim();
    let mut items = Vec::new();
    if query.is_empty() {
        let tree = forest.current().and_then(|id| forest.tree_of(id));
        let mut stack: Vec<_> = tree.map(|tree| tree.root()).into_iter().collect();
        while let Some(id) = stack.pop() {
            if forest.dot(id).is_some() && Some(id) != forest.current() {
                items.push((Group::Pending, PaletteItem::Page(id)));
            }
            stack.extend(forest.children(id).iter().rev());
        }
        items.truncate(GROUP_LIMIT);
        return (items, 0);
    }
    let (pages, saved): (Vec<_>, Vec<_>) = hits.into_iter().partition(|h| h.capture_id.is_none());
    let matched = match_bookmarks(bookmarks, query, bookmarks.len());
    let web = web_results(
        query,
        engine,
        pages
            .iter()
            .filter_map(|hit| forest.visit(hit.visit).map(|v| &v.url))
            .chain(imported.iter().map(|p| &p.url)),
        &matched,
        scope == PaletteScope::NewTree,
    )
    .ok();
    items.extend(
        pages
            .into_iter()
            .filter(|hit| forest.visit(hit.visit).is_some())
            .take(GROUP_LIMIT)
            .map(|hit| (Group::Forest, PaletteItem::Page(hit.visit))),
    );
    let mut shown: std::collections::HashSet<&Url> = items
        .iter()
        .filter_map(|(_, item)| match item {
            PaletteItem::Page(id) => forest.visit(*id).map(|visit| &visit.url),
            _ => None,
        })
        .collect();
    shown.extend(matched.rows.iter().map(|b| &b.url));
    let history: Vec<_> = imported
        .into_iter()
        .filter(|p| !shown.contains(&p.url))
        .collect();
    let needle = query.to_lowercase();
    // A named tree can match even when none of its pages contain the words.
    let trees: Vec<_> = forest
        .trees()
        .iter()
        .filter(|tree| tree.title.to_lowercase().contains(&needle) || tree.matches_note(&needle))
        .filter(|tree| {
            !items.contains(&(Group::Forest, PaletteItem::Page(tree.last_visit)))
                || forest
                    .visit(tree.last_visit)
                    .is_some_and(|v| v.label() != tree.title)
        })
        .take(GROUP_LIMIT)
        .map(|tree| (Group::Trees, PaletteItem::Tree(tree.id)))
        .collect();
    items.extend(trees);
    items.extend(
        matched
            .rows
            .into_iter()
            .map(|b| (Group::Bookmarks, PaletteItem::Bookmark(b.clone()))),
    );
    items.extend(saved.into_iter().take(GROUP_LIMIT).map(|hit| {
        (
            Group::Saved,
            PaletteItem::Saved {
                capture: hit.capture_id.unwrap(),
                title: hit.title,
                excerpt: hit.excerpt,
            },
        )
    }));
    let imported_group = Group::Imported(ImportedSource::common(&history));
    items.extend(
        history
            .into_iter()
            .take(GROUP_LIMIT)
            .map(|page| (imported_group, PaletteItem::Imported(page))),
    );
    let site_query = web
        .as_ref()
        .is_some_and(|w| w.default == DefaultRow::SiteOrSearch);
    let (order, typed) = if scope == PaletteScope::NewTree || site_query {
        (
            [
                Group::Web,
                Group::Bookmarks,
                Group::Trees,
                Group::Forest,
                Group::Saved,
                imported_group,
            ],
            Group::Web,
        )
    } else {
        (
            [
                Group::Forest,
                Group::Bookmarks,
                Group::Trees,
                Group::Saved,
                imported_group,
                Group::Elsewhere,
            ],
            Group::Elsewhere,
        )
    };
    let enter = web.and_then(|web| {
        if let Some(url) = web.go {
            items.push((typed, PaletteItem::Go(url)));
        }
        items.push((
            typed,
            PaletteItem::WebSearch {
                url: web.search,
                query: query.to_owned(),
            },
        ));
        match web.default {
            DefaultRow::TypedAddress => Some(typed),
            DefaultRow::Bookmark => Some(Group::Bookmarks),
            DefaultRow::First | DefaultRow::SiteOrSearch => None,
        }
    });
    items.sort_by_key(|(group, _)| order.iter().position(|listed| listed == group));
    let first = enter
        .and_then(|group| items.iter().position(|(listed, _)| *listed == group))
        .unwrap_or(0);
    (items, first)
}
