use serde_json::{json, Value};

use super::{
    miniature::{self, Fit},
    ChromeFrame,
};

pub(super) fn value(frame: &ChromeFrame, frozen: &[crate::suggest::Suggestion]) -> Value {
    let shelf: Vec<_> = frame
        .forest
        .shelf()
        .into_iter()
        .map(|tree| {
            let open_on = match tree.place {
                crate::browser::Place::Shelf {
                    open_on: Some(dev), ..
                } => frame.sync_devices.get(&dev).map(|d| d.name.as_str()),
                _ => None,
            };
            super::tree_card::shelf_card(&frame.forest, tree, open_on)
        })
        .collect();
    json!({"shelfTitle":"Saved for later","shelfHint":"Save for later in a tab’s menu takes a tree off the bar and keeps it here.","shelf": shelf, "bookmarks": bookmarks(&frame.bookmarks), "suggested": suggested(frame, frozen)})
}

/// The chips still on offer, each in the place it had when the band was ranked, so the
/// ones that stay never slide under the pointer when one leaves.
fn suggested(frame: &ChromeFrame, frozen: &[crate::suggest::Suggestion]) -> Vec<Value> {
    frozen
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            crate::suggest::admits(&frame.forest, &frame.bookmarks, &frame.declined, s)
        })
        .map(|(slot, s)| {
            let mut chip = chip(&frame.forest, s);
            chip["slot"] = json!(slot);
            chip
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        browser::{Browser, ThemeMode},
        forest::ForestProjection,
    };

    #[test]
    fn a_chip_that_leaves_does_not_move_the_ones_that_stay() {
        let dir = tempfile::tempdir().unwrap();
        let browser = Browser::open(&dir.path().join("forest.sqlite3")).unwrap();
        let page = |path: &str| crate::suggest::Suggestion::Page {
            url: url::Url::parse(&format!("https://example.org/{path}")).unwrap(),
            title: path.into(),
            why: crate::suggest::PageWhy::ThisWeek(2),
        };
        let frozen = [page("a"), page("b"), page("c")];
        let frame = ChromeFrame {
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: crate::mail::Mail::default(),
            mail_view: Default::default(),
            forest: ForestProjection::from_snapshot(
                browser.snapshot().unwrap(),
                browser.tree_states().unwrap(),
            )
            .unwrap(),
            loaded: Default::default(),
            live: Default::default(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            capture_enabled: true,
            agent_writes: false,
            blocking: Default::default(),
            permissions: Vec::new(),
            search_engine: Default::default(),
            trees_help: true,
            theme: ThemeMode::Dark,
            declined: [frozen[0].key()].into(),
            bookmarks: vec![],
            reading: None,
            pending: None,
            page_area: Default::default(),
            files: vec![],
            sync_devices: Default::default(),
        };
        let start = value(&frame, &frozen);
        assert_eq!(start["suggested"].as_array().unwrap().len(), 2);
        assert_eq!(start["suggested"][0]["title"], "b");
        assert_eq!(start["suggested"][0]["slot"], 1);
        assert_eq!(start["suggested"][1]["slot"], 2);
    }

    #[test]
    fn cards_follow_shelf_order_and_roots_without_events_show_only_the_page_count() {
        let dir = tempfile::tempdir().unwrap();
        let mut browser = Browser::open(&dir.path().join("forest.sqlite3")).unwrap();
        let ids = browser
            .add_roots(&[
                url::Url::parse("https://example.org/a").unwrap(),
                url::Url::parse("https://example.org/b").unwrap(),
            ])
            .unwrap();
        let states = browser.tree_states().unwrap();
        browser
            .place_tree(
                states[1].root,
                crate::browser::Move::Shelf(crate::browser::Slot::End),
            )
            .unwrap();
        browser
            .place_tree(
                states[0].root,
                crate::browser::Move::Shelf(crate::browser::Slot::End),
            )
            .unwrap();
        let frame = ChromeFrame {
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: crate::mail::Mail::default(),
            mail_view: Default::default(),
            forest: ForestProjection::from_snapshot(
                browser.snapshot().unwrap(),
                browser.tree_states().unwrap(),
            )
            .unwrap(),
            loaded: Default::default(),
            live: Default::default(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            capture_enabled: true,
            agent_writes: false,
            blocking: Default::default(),
            permissions: Vec::new(),
            search_engine: Default::default(),
            trees_help: true,
            theme: ThemeMode::Dark,
            declined: Default::default(),
            bookmarks: vec![],
            reading: None,
            pending: None,
            page_area: Default::default(),
            files: vec![],
            sync_devices: Default::default(),
        };
        let start = value(&frame, &[]);
        assert_eq!(start["shelf"][0]["id"], ids[1].to_string());
        assert_eq!(start["shelf"][1]["id"], ids[0].to_string());
        assert_eq!(start["shelf"][0]["meta"], "1 page");
        assert_eq!(start["shelf"][0]["waiting"], 0);
        drop(browser);
        let reopened = Browser::open(&dir.path().join("forest.sqlite3")).unwrap();
        assert!(reopened
            .tree_states()
            .unwrap()
            .iter()
            .all(|t| matches!(t.spot.place(), crate::browser::Place::Shelf { .. })));
    }
}

pub(super) fn bookmark_label(b: &crate::browser::Bookmark) -> &str {
    if b.title.trim().is_empty() {
        super::view::short_host(&b.url)
    } else {
        &b.title
    }
}

pub(super) struct FolderSummary<'a> {
    pub name: &'a str,
    pub count: usize,
}

pub(super) fn bookmark_folders(bookmarks: &[crate::browser::Bookmark]) -> Vec<FolderSummary<'_>> {
    use std::collections::BTreeMap;
    let mut counts = BTreeMap::<&str, usize>::new();
    for b in bookmarks {
        if let Some(name) = b.folder.as_deref() {
            *counts.entry(name).or_insert(0) += 1;
        }
    }
    let mut folders: Vec<_> = counts
        .into_iter()
        .map(|(name, count)| FolderSummary { name, count })
        .collect();
    folders.sort_by(|a, b| b.count.cmp(&a.count).then(a.name.cmp(b.name)));
    folders
}

fn bookmarks(bookmarks: &[crate::browser::Bookmark]) -> Value {
    let folders = bookmark_folders(bookmarks);
    let unfiled_count = bookmarks.iter().filter(|b| b.folder.is_none()).count();
    json!({
        "empty": bookmarks.is_empty(),
        "total": bookmarks.len(),
        "unfiledCount": unfiled_count,
        "folders": folders.iter().map(|f| json!({"name": f.name, "count": f.count})).collect::<Vec<_>>(),
        "items": bookmarks.iter().map(super::view::bookmark_value).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod bookmark_tests {
    use super::*;
    use crate::browser::{Browser, ImportedBookmark};
    #[test]
    fn bookmark_band_returns_flat_items_and_sorted_folder_counts() {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Browser::open(&dir.path().join("db")).unwrap();
        let mut input = Vec::new();
        for i in 0..17 {
            input.push(ImportedBookmark {
                url: url::Url::parse(&format!("https://example.org/{i}")).unwrap(),
                title: String::new(),
                folder: "Bookmarks bar".into(),
                visits: 17 - i,
            });
        }
        for i in 0..3 {
            input.push(ImportedBookmark {
                url: url::Url::parse(&format!("https://docs.example.org/{i}")).unwrap(),
                title: format!("Doc {i}"),
                folder: "Bookmarks bar › Docs".into(),
                visits: 0,
            });
        }
        input.push(ImportedBookmark {
            url: url::Url::parse("https://work.example.org/0").unwrap(),
            title: "Work".into(),
            folder: "Bookmarks bar › Work".into(),
            visits: 0,
        });
        b.import_pages("test", &[], &input).unwrap();
        let rows = b.bookmarks().unwrap();
        let band = bookmarks(&rows);
        assert_eq!(band["empty"], false);
        assert_eq!(band["total"], 21);
        assert_eq!(band["unfiledCount"], 17);
        assert_eq!(band["items"].as_array().unwrap().len(), 21);
        assert_eq!(band["items"][0]["label"], "example.org");
        assert_eq!(band["items"][0]["host"], "example.org");
        assert_eq!(band["items"][0]["folder"], Value::Null);
        assert_eq!(band["folders"][0], json!({"name": "Docs", "count": 3}));
        assert_eq!(band["folders"][1], json!({"name": "Work", "count": 1}));
        assert_eq!(bookmarks(&[])["empty"], true);
        assert_eq!(bookmarks(&[])["total"], 0);
        b.remove_bookmarks(&crate::browser::BookmarkSelection::One(rows[16].id))
            .unwrap();
        let band = bookmarks(&b.bookmarks().unwrap());
        assert_eq!(band["unfiledCount"], 16);
        assert_eq!(band["total"], 20);
    }

    #[test]
    fn folder_only_bookmarks_still_populate_items_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Browser::open(&dir.path().join("db")).unwrap();
        b.import_pages(
            "test",
            &[],
            &[ImportedBookmark {
                url: url::Url::parse("https://rust-lang.org/").unwrap(),
                title: "Rust".into(),
                folder: "Other bookmarks › Reading".into(),
                visits: 1,
            }],
        )
        .unwrap();
        let band = bookmarks(&b.bookmarks().unwrap());
        assert_eq!(band["empty"], false);
        assert_eq!(band["unfiledCount"], 0);
        assert_eq!(band["items"].as_array().unwrap().len(), 1);
        assert_eq!(band["items"][0]["folder"], "Other bookmarks › Reading");
    }
}

pub(super) fn chip(
    forest: &crate::forest::ForestProjection,
    s: &crate::suggest::Suggestion,
) -> Value {
    use crate::suggest::{site, Suggestion};
    let (kind, title, tip, glyph) = match s {
        Suggestion::Page { url, title, .. } => {
            let label = if title.trim().is_empty() {
                site(url)
            } else {
                title
            };
            (
                "page",
                label.to_owned(),
                format!("{label}\n{url}"),
                json!({"url":url.as_str()}),
            )
        }
        Suggestion::Tree { tree, .. } => {
            let t = forest.trees().iter().find(|t| t.id == *tree).unwrap();
            (
                "tree",
                t.title.clone(),
                format!("{}\n{}", t.title, forest.visit(tree.root()).unwrap().url),
                json!({"mini":super::tree_card::mini_value(forest, &miniature::miniature(forest,t,Fit::CHIP))}),
            )
        }
        Suggestion::Path { first, second, .. } => (
            "path",
            format!("{}, then {}", site(first), site(second)),
            format!("{first}\n{second}"),
            json!({"first":first.as_str(),"second":second.as_str()}),
        ),
    };
    json!({"key":s.key().to_string(),"kind":kind,"title":title,"tip":tip,"why":s.why(),"glyph":glyph})
}

pub(super) fn open(s: &crate::suggest::Suggestion) -> super::ChromeIntent {
    use crate::suggest::Suggestion;
    match s {
        Suggestion::Page { url, .. } => super::ChromeIntent::Navigate {
            url: url.clone(),
            target: crate::browser::NavigationTarget::Root,
        },
        Suggestion::Tree { tree, .. } => super::ChromeIntent::SelectTree(*tree),
        Suggestion::Path { first, second, .. } => super::ChromeIntent::OpenPath {
            first: first.clone(),
            second: second.clone(),
        },
    }
}
pub(super) fn keep(s: &crate::suggest::Suggestion) -> Option<super::ChromeIntent> {
    use crate::browser::{BookmarkAction, BookmarkDraft, BookmarkUrl};
    use crate::suggest::{site, Suggestion};
    Some(match s {
        Suggestion::Page { url, title, .. } => super::ChromeIntent::Bookmark {
            action: BookmarkAction::Add(BookmarkDraft::new(
                BookmarkUrl::try_from_url(url.clone()).ok()?,
                title,
                None,
            )),
            editor_token: None,
        },
        Suggestion::Tree { tree, .. } => super::ChromeIntent::PlaceTree {
            tree: *tree,
            to: crate::browser::Move::Shelf(crate::browser::Slot::First),
        },
        Suggestion::Path { first, .. } => super::ChromeIntent::Bookmark {
            action: BookmarkAction::Add(BookmarkDraft::new(
                BookmarkUrl::try_from_url(first.clone()).ok()?,
                site(first),
                None,
            )),
            editor_token: None,
        },
    })
}

pub(super) fn help(keys: &crate::shortcuts::Presentation) -> Value {
    use crate::shortcuts::CommandId;

    let switch = keys.text(CommandId::Switch);
    let undo = keys.text(CommandId::UndoSettle);
    let show_tree = keys.text(CommandId::ShowTree);
    let column = if show_tree.is_empty() {
        "The column on the left shows the whole tree.".to_owned()
    } else {
        format!("The column on the left shows the whole tree. {show_tree} focuses the current page there.")
    };
    let mut waiting =
        "Middle-click a link to add it to Later. Press Later on the current tab to keep that page too.".to_owned();
    if !switch.is_empty() {
        waiting.push_str(&format!(" {switch} opens the first Later tab."));
    }
    if let Some(footer) = &keys.switcher {
        let (hold, next) = (&footer.hold, &footer.next);
        waiting.push_str(&format!(" Keep holding {hold} to see the filmstrip of waiting and read pages. Step with {next} or the arrow keys, then release {hold} to open the selected page."));
    }
    let mut settle =
        "Done with a tree? Settle it with the cross on its tab. Nothing is deleted".to_owned();
    if !undo.is_empty() {
        settle.push_str(&format!("; {undo} brings it back"));
    }
    settle.push('.');
    json!({
        "title": "How trees work",
        "lines": [
            {"mark": "tree", "text": "Each link you follow grows the tree. The strip shows Previous, Current, Next, and Later."},
            {"mark": "column", "text": column},
            {"mark": "waiting", "text": waiting},
            {"mark": "menu", "text": "Hover over a tab for a preview. Right-click a page to dismiss it, put its branch away, or move it to another tree."},
            {"mark": "settle", "text": settle}
        ],
        "legend": [
            [{"mark": "unread", "text": "to visit later"}],
            [{"mark": "waiting", "text": "to visit later, not in memory"}],
            [{"mark": "live", "text": "still open"}]
        ]
    })
}
