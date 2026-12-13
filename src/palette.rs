//! Palette results in display order and the default selection.

use url::Url;

use crate::{
    address::{destination_with, Destination, SearchEngine},
    browser::{match_bookmarks, Bookmark, ImportedPage, SearchHit, TreeId, VisitId},
    forest::ForestProjection,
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

/// The palette's results for `query`, in display order, and the item Enter runs first.
/// Pages and saved text stay distinct: a saved-text hit opens the local reader. Imported
/// pages already in the forest are left out, so the forest's own visit wins.
///
/// Enter runs a typed address, or else the first row. From a page, the palette finds what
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
    let matched = match_bookmarks(bookmarks, query, bookmarks.len());
    let named = matched.opens_first_in_new_tree;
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
    let (order, typed) = match scope {
        PaletteScope::NewTree => (
            [
                Group::Web,
                Group::Bookmarks,
                Group::Trees,
                Group::Forest,
                Group::Saved,
                imported_group,
            ],
            Group::Web,
        ),
        PaletteScope::From(_) => (
            [
                Group::Forest,
                Group::Bookmarks,
                Group::Trees,
                Group::Saved,
                imported_group,
                Group::Elsewhere,
            ],
            Group::Elsewhere,
        ),
    };
    let enter = match destination_with(query, engine) {
        Ok(Destination::Address(url)) => {
            items.push((typed, PaletteItem::Go(url)));
            items.push((
                typed,
                PaletteItem::WebSearch {
                    url: engine.search_url(query),
                    query: query.to_owned(),
                },
            ));
            Some(typed)
        }
        Ok(Destination::Search(url)) => {
            items.push((
                typed,
                PaletteItem::WebSearch {
                    url,
                    query: query.to_owned(),
                },
            ));
            (named && scope == PaletteScope::NewTree).then_some(Group::Bookmarks)
        }
        Err(_) => None,
    };
    items.sort_by_key(|(group, _)| order.iter().position(|listed| listed == group));
    let first = enter
        .and_then(|group| items.iter().position(|(listed, _)| *listed == group))
        .unwrap_or(0);
    (items, first)
}
