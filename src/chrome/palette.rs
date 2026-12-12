//! The palette's results and what running one asks for. The HTML view draws the rows.

use url::Url;

use super::{ChromeIntent, PaletteScope};
use crate::{
    address::{destination_with, Destination, SearchEngine},
    browser::{
        match_bookmarks, Bookmark, ImportedPage, NavigationTarget, SearchHit, TreeId, VisitId,
    },
    forest::ForestProjection,
};

const GROUP_LIMIT: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PaletteItem {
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
pub(crate) enum ImportedSource {
    Chrome,
    Chromium,
    Brave,
    Firefox,
    Other,
}

impl ImportedSource {
    pub(crate) fn from_source(source: Option<&str>) -> Self {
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

    pub(crate) fn common(pages: &[ImportedPage]) -> Self {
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

    pub(crate) fn group_title(self) -> &'static str {
        match self {
            Self::Chrome => "From Chrome",
            Self::Chromium => "From Chromium",
            Self::Brave => "From Brave",
            Self::Firefox => "From Firefox",
            Self::Other => "Imported",
        }
    }

    pub(crate) fn browser_name(self) -> Option<&'static str> {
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
pub(crate) enum Group {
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
    pub(crate) fn title(self) -> &'static str {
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
pub(crate) fn results(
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

/// A branch always starts a fresh visit, even for an existing page or bookmark.
pub(super) fn branch_intent(
    item: &PaletteItem,
    tree: crate::browser::TreeId,
    scope: PaletteScope,
    forest: &ForestProjection,
) -> Option<ChromeIntent> {
    let current = forest.current()?;
    if forest.tree_of(current)? != tree || !forest.tree(tree)?.place.is_tab() {
        return None;
    }
    let target = match scope {
        PaletteScope::NewTree => NavigationTarget::Branch(tree),
        PaletteScope::From(id)
            if forest.tree_of(id)? == tree
                && forest.visit(id)?.state == crate::browser::VisitState::Opened
                && (id == current
                    || forest.standing(id) == Some(crate::browser::Standing::Pinned)) =>
        {
            NavigationTarget::ChildOf(id)
        }
        _ => return None,
    };
    match intent(item, scope, true, forest)? {
        ChromeIntent::Navigate { url, .. } => Some(ChromeIntent::Navigate { url, target }),
        _ => None,
    }
}

/// What running `item` asks for. Alt+Enter plants a new tree instead of a branch.
pub(crate) fn intent(
    item: &PaletteItem,
    scope: PaletteScope,
    new_tree: bool,
    forest: &ForestProjection,
) -> Option<ChromeIntent> {
    let target = match (new_tree, scope) {
        (true, _) | (_, PaletteScope::NewTree) => NavigationTarget::Root,
        (false, PaletteScope::From(parent)) => NavigationTarget::ChildOf(parent),
    };
    Some(match item {
        PaletteItem::Suggestion(s) => super::start::open(s),
        PaletteItem::Bookmark(b) => ChromeIntent::Navigate {
            url: b.url.clone(),
            target: NavigationTarget::Root,
        },
        PaletteItem::Tree(tree) if new_tree => ChromeIntent::Navigate {
            url: forest.visit(forest.tree(*tree)?.last_visit)?.url.clone(),
            target: NavigationTarget::Root,
        },
        PaletteItem::Tree(tree) => ChromeIntent::SelectTree(*tree),
        PaletteItem::Page(visit) if new_tree => ChromeIntent::Navigate {
            url: forest.visit(*visit)?.url.clone(),
            target: NavigationTarget::Root,
        },
        PaletteItem::Page(visit) => ChromeIntent::Restore(*visit),
        PaletteItem::Saved { capture, .. } => ChromeIntent::ReadCapture(*capture),
        PaletteItem::Go(url) | PaletteItem::WebSearch { url, .. } => ChromeIntent::Navigate {
            url: url.clone(),
            target,
        },
        PaletteItem::Imported(page) => ChromeIntent::Navigate {
            url: page.url.clone(),
            target,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Snapshot, TreeId, TreeState, Visit, VisitState};

    fn forest() -> (ForestProjection, VisitId, VisitId) {
        let id = || -> VisitId { ulid::Ulid::new().to_string().parse().unwrap() };
        let (root, queued) = (id(), id());
        let visit = |id, parent, state: VisitState, at| Visit {
            dismissed_at: None,
            branch_settled_at: None,
            branch_start: false,
            later_at: None,
            seat: None,
            id,
            parent,
            url: Url::parse("https://example.org/page").unwrap(),
            title: "Example".into(),
            created_at: at,
            opened_at: (state == VisitState::Opened).then_some(at),
            state,
            source: None,
        };
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits: vec![
                    visit(root, None, VisitState::Opened, 1),
                    visit(queued, Some(root), VisitState::Queued, 2),
                ],
                current: Some(root),
            },
            vec![TreeState {
                last_event_at: None,
                note: None,
                spot: crate::browser::Spot::Tab {
                    pinned: false,
                    position: 0,
                },
                root: TreeId(root),
                last_visit: root,
                name: None,
            }],
        )
        .unwrap();
        (forest, root, queued)
    }

    fn hit(visit: VisitId, capture: Option<i64>) -> SearchHit {
        SearchHit {
            visit,
            capture_id: capture,
            title: "Saved".into(),
            excerpt: "amber otter".into(),
            captured_at: capture,
            source: None,
            state: VisitState::Opened,
        }
    }

    /// Bookmarks titled and addressed as given, in that order.
    fn bookmarks(pages: &[(&str, &str)]) -> Vec<Bookmark> {
        let dir = tempfile::tempdir().unwrap();
        let mut b = crate::browser::Browser::open(&dir.path().join("db")).unwrap();
        for (title, url) in pages {
            b.add_bookmark(crate::browser::BookmarkDraft::new(
                crate::browser::BookmarkUrl::try_from_url(Url::parse(url).unwrap()).unwrap(),
                title,
                None,
            ))
            .unwrap();
        }
        b.bookmarks().unwrap()
    }

    fn imported(url: &str) -> ImportedPage {
        imported_from(url, Some("chrome:Default"))
    }

    fn imported_from(url: &str, source: Option<&str>) -> ImportedPage {
        ImportedPage {
            url: Url::parse(url).unwrap(),
            title: "Imported".into(),
            visits: 3,
            typed: 0,
            last_visit: None,
            source: source.map(str::to_owned),
        }
    }

    /// The row Enter runs for `query` in a new tree, and every row's group.
    fn new_tree(query: &str, bookmarks: &[Bookmark]) -> (PaletteItem, Vec<Group>) {
        let (forest, root, _) = forest();
        let engine = SearchEngine::default();
        let (items, first) = results(
            query,
            vec![hit(root, Some(7)), hit(root, None)],
            vec![imported("https://imported.example/")],
            bookmarks,
            &forest,
            PaletteScope::NewTree,
            &engine,
        );
        let groups = items.iter().map(|(group, _)| *group).collect();
        (items[first].1.clone(), groups)
    }

    #[test]
    fn pages_saved_text_then_address_then_web_search() {
        let (forest, root, _) = forest();
        let engine = SearchEngine::default();
        let (items, first) = results(
            "example.org",
            vec![hit(root, Some(7)), hit(root, None)],
            vec![
                imported("https://example.org/page"),
                imported("https://example.org/visited"),
                imported("https://example.org/bookmarked"),
            ],
            &bookmarks(&[("Example", "https://example.org/bookmarked")]),
            &forest,
            PaletteScope::From(root),
            &engine,
        );
        let kinds: Vec<_> = items.iter().map(|(group, _)| *group).collect();
        assert_eq!(
            kinds,
            [
                Group::Forest,
                Group::Bookmarks,
                Group::Saved,
                Group::Imported(ImportedSource::Chrome),
                Group::Elsewhere,
                Group::Elsewhere
            ],
            "an imported page already in the forest is left out"
        );
        assert_eq!(items[0].1, PaletteItem::Page(root));
        assert!(
            matches!(&items[1].1, PaletteItem::Bookmark(page) if page.url.path() == "/bookmarked")
        );
        assert_eq!(
            intent(&items[1].1, PaletteScope::From(root), false, &forest),
            Some(ChromeIntent::Navigate {
                url: Url::parse("https://example.org/bookmarked").unwrap(),
                target: NavigationTarget::Root
            })
        );
        assert!(matches!(items[2].1, PaletteItem::Saved { capture: 7, .. }));
        assert_eq!(
            items[4].1,
            PaletteItem::Go(Url::parse("https://example.org/").unwrap())
        );
        assert!(matches!(items[5].1, PaletteItem::WebSearch { .. }));
        assert_eq!(first, 4, "Enter goes to a typed address");
        let PaletteItem::Imported(page) = &items[3].1 else {
            panic!("an imported page")
        };
        assert_eq!(
            intent(&items[3].1, PaletteScope::From(root), false, &forest),
            Some(ChromeIntent::Navigate {
                url: page.url.clone(),
                target: NavigationTarget::ChildOf(root),
            }),
            "an imported page opens like a typed address"
        );
    }

    #[test]
    fn words_only_offer_a_web_search_and_select_the_first_hit() {
        let (forest, root, _) = forest();
        let from = PaletteScope::From(root);
        let engine = SearchEngine::default();
        let (items, first) = results(
            "otter",
            vec![hit(root, None)],
            vec![],
            &[],
            &forest,
            from,
            &engine,
        );
        assert_eq!(items.len(), 2);
        assert_eq!(first, 0);
        let (items, _) = results(
            "javascript:alert(1)",
            vec![],
            vec![],
            &[],
            &forest,
            from,
            &engine,
        );
        assert!(items.is_empty());
    }

    #[test]
    fn a_new_tree_lists_what_was_typed_first_and_enter_searches_the_web_for_words() {
        let mentions = bookmarks(&[("A page about the amber otter", "https://b.example/")]);
        let (enter, groups) = new_tree("amber otter", &mentions);
        assert_eq!(
            groups,
            [
                Group::Web,
                Group::Bookmarks,
                Group::Forest,
                Group::Saved,
                Group::Imported(ImportedSource::Chrome)
            ]
        );
        assert!(
            matches!(enter, PaletteItem::WebSearch { query, .. } if query == "amber otter"),
            "pages and bookmarks that mention the words do not take Enter"
        );
        let elsewhere = bookmarks(&[("example.org", "https://elsewhere.example/")]);
        let (enter, groups) = new_tree("example.org", &elsewhere);
        assert_eq!(groups[..3], [Group::Web, Group::Web, Group::Bookmarks]);
        assert_eq!(
            enter,
            PaletteItem::Go(Url::parse("https://example.org/").unwrap()),
            "a typed address goes there, whatever a bookmark is called"
        );
    }

    #[test]
    fn a_new_tree_opens_the_bookmark_the_words_name() {
        let mut saved = bookmarks(&[
            ("A list of assets", "https://assets.example/reddit"),
            ("All of it", "https://www.reddit.example/r/all"),
            ("reddit", "https://elsewhere.example/"),
        ]);
        saved[1].added_at = Some(i64::MAX);
        let title = |query: &str| match new_tree(query, &saved).0 {
            PaletteItem::Bookmark(b) => b.title,
            PaletteItem::WebSearch { .. } => "a web search".into(),
            other => panic!("Enter runs {other:?}"),
        };
        assert_eq!(title("Reddit"), "reddit", "a title outranks a site");
        assert_eq!(
            title("redd"),
            "All of it",
            "the most recently saved prefix wins over another prefix and a mention"
        );
        assert_eq!(title("a list"), "a web search", "a few words are a search");
        assert_eq!(title("a list of assets"), "A list of assets");
        assert_eq!(title("list"), "a web search", "a mention is not a name");
        let (items, first) = results(
            "reddit",
            vec![],
            vec![],
            &saved,
            &forest().0,
            PaletteScope::NewTree,
            &SearchEngine::default(),
        );
        let rows: Vec<_> = items
            .iter()
            .map(|(_, item)| match item {
                PaletteItem::Bookmark(b) => b.title.as_str(),
                PaletteItem::WebSearch { .. } => "a web search",
                other => panic!("an unexpected row {other:?}"),
            })
            .collect();
        assert_eq!(
            rows,
            ["a web search", "reddit", "All of it", "A list of assets"]
        );
        assert_eq!(rows[first], "reddit");
    }

    #[test]
    fn new_tree_search_lists_every_matching_bookmark_and_selects_the_name() {
        let mut pages: Vec<_> = (0..GROUP_LIMIT + 1)
            .map(|i| {
                (
                    "Notes on reddit".to_owned(),
                    format!("https://notes.example/{i}"),
                )
            })
            .collect();
        pages.push(("reddit".to_owned(), "https://elsewhere.example/".to_owned()));
        let pages: Vec<_> = pages
            .iter()
            .map(|(t, u)| (t.as_str(), u.as_str()))
            .collect();
        let (items, first) = results(
            "reddit",
            vec![],
            vec![],
            &bookmarks(&pages),
            &forest().0,
            PaletteScope::NewTree,
            &SearchEngine::default(),
        );
        let listed = items
            .iter()
            .filter(|(group, _)| *group == Group::Bookmarks)
            .count();
        assert_eq!(listed, pages.len());
        assert!(matches!(&items[first].1, PaletteItem::Bookmark(b) if b.title == "reddit"));
    }

    #[test]
    fn a_tree_name_can_be_found_without_a_page_hit() {
        let (forest, root, _) = forest();
        let tree = forest.tree(TreeId(root)).unwrap();
        for scope in [PaletteScope::NewTree, PaletteScope::From(root)] {
            let (items, _) = results(
                &tree.title,
                vec![],
                vec![],
                &[],
                &forest,
                scope,
                &SearchEngine::default(),
            );
            assert!(items.contains(&(Group::Trees, PaletteItem::Tree(tree.id))));
        }
        assert_eq!(
            intent(
                &PaletteItem::Tree(tree.id),
                PaletteScope::NewTree,
                false,
                &forest
            ),
            Some(ChromeIntent::SelectTree(tree.id))
        );
    }

    #[test]
    fn an_empty_query_lists_pending_pages_of_the_current_tree() {
        let (forest, _, queued) = forest();
        let engine = SearchEngine::default();
        for scope in [PaletteScope::From(queued), PaletteScope::NewTree] {
            let (items, _) = results("  ", vec![], vec![], &[], &forest, scope, &engine);
            assert_eq!(items, [(Group::Pending, PaletteItem::Page(queued))]);
        }
    }

    #[test]
    fn palette_uses_configured_search_engine_for_words_and_address_fallback() {
        let (forest, root, _) = forest();
        let kagi = SearchEngine::Preset(crate::address::SearchPreset::Kagi);
        let (items, first) = results(
            "rust & arbres",
            vec![],
            vec![],
            &[],
            &forest,
            PaletteScope::NewTree,
            &kagi,
        );
        assert_eq!(first, 0);
        let PaletteItem::WebSearch { url, query } = &items[0].1 else {
            panic!("expected web search item");
        };
        assert_eq!(query, "rust & arbres");
        assert_eq!(url.host_str(), Some("kagi.com"));
        assert_eq!(url.query_pairs().next().unwrap().1, "rust & arbres");

        let custom = SearchEngine::Custom(
            crate::address::CustomSearchTemplate::parse("https://search.example.org/find?q=%s")
                .unwrap(),
        );
        let (items, _) = results(
            "example.org",
            vec![],
            vec![],
            &[],
            &forest,
            PaletteScope::From(root),
            &custom,
        );
        let search_url = items
            .iter()
            .find_map(|(_, item)| match item {
                PaletteItem::WebSearch { url, .. } => Some(url),
                _ => None,
            })
            .expect("address query also offers a web search row");
        assert_eq!(
            search_url.as_str(),
            "https://search.example.org/find?q=example.org"
        );
    }

    #[test]
    fn branch_starts_fresh_and_rejects_stale_tree_or_unopened_anchor() {
        let (forest, root, queued) = forest();
        let tree = TreeId(root);
        let page = PaletteItem::Page(root);
        assert!(matches!(
            branch_intent(&page, tree, PaletteScope::NewTree, &forest),
            Some(ChromeIntent::Navigate {target: NavigationTarget::Branch(id), ..}) if id == tree
        ));
        assert!(matches!(
            branch_intent(&page, tree, PaletteScope::From(root), &forest),
            Some(ChromeIntent::Navigate {target: NavigationTarget::ChildOf(id), ..}) if id == root
        ));
        assert!(branch_intent(&page, tree, PaletteScope::From(queued), &forest).is_none());
        assert!(branch_intent(&page, TreeId(queued), PaletteScope::NewTree, &forest).is_none());
    }

    #[test]
    fn running_an_item_respects_scope_and_alt_enter() {
        let (forest, root, _) = forest();
        let go = PaletteItem::Go(Url::parse("https://example.org/next").unwrap());
        let branch = intent(&go, PaletteScope::From(root), false, &forest).unwrap();
        assert!(matches!(
            branch,
            ChromeIntent::Navigate { target: NavigationTarget::ChildOf(p), .. } if p == root
        ));
        let planted = intent(&go, PaletteScope::From(root), true, &forest).unwrap();
        assert!(matches!(
            planted,
            ChromeIntent::Navigate {
                target: NavigationTarget::Root,
                ..
            }
        ));
        let saved = PaletteItem::Saved {
            capture: 3,
            title: String::new(),
            excerpt: String::new(),
        };
        assert!(matches!(
            intent(&saved, PaletteScope::NewTree, false, &forest),
            Some(ChromeIntent::ReadCapture(3))
        ));
        assert!(matches!(
            intent(&PaletteItem::Page(root), PaletteScope::NewTree, false, &forest),
            Some(ChromeIntent::Restore(id)) if id == root
        ));
    }

    #[test]
    fn imported_history_group_labels_match_browser_source() {
        let (forest, root, _) = forest();
        let engine = SearchEngine::default();
        let label_for = |pages: Vec<ImportedPage>| -> &'static str {
            let (items, _) = results(
                "docs",
                vec![],
                pages,
                &[],
                &forest,
                PaletteScope::From(root),
                &engine,
            );
            items
                .into_iter()
                .find_map(|(group, item)| matches!(item, PaletteItem::Imported(_)).then_some(group))
                .expect("imported item")
                .title()
        };

        assert_eq!(
            label_for(vec![imported_from(
                "https://mozilla.org/",
                Some("firefox:default#abcd")
            )]),
            "From Firefox"
        );
        assert_eq!(
            label_for(vec![imported_from(
                "https://brave.com/",
                Some("brave:Default#abcd")
            )]),
            "From Brave"
        );
        assert_eq!(
            label_for(vec![imported_from(
                "https://chromium.org/",
                Some("chromium:Default#abcd")
            )]),
            "From Chromium"
        );
        assert_eq!(
            label_for(vec![
                imported_from("https://mozilla.org/", Some("firefox:default#abcd")),
                imported_from("https://brave.com/", Some("brave:Default#abcd")),
            ]),
            "Imported"
        );
    }
}
