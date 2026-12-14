use serde_json::{json, Value};

use super::{
    miniature::{self, Fit},
    ChromeFrame,
};

fn continue_page(page: &crate::views::PageBadge) -> Value {
    json!({"id": page.id.to_string(), "name": page.name, "url": page.url.as_str()})
}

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
    let continuations: Vec<_> =
        crate::views::continuations(&frame.forest, &frame.sync_devices, crate::days::now_ms())
            .into_iter()
            .map(|card| {
                let tree = frame
                    .forest
                    .tree(card.tree.id)
                    .expect("a continuation belongs to the forest");
                let mini = miniature::miniature(&frame.forest, tree, Fit::CHIP);
                json!({
                    "id": tree.id.root().to_string(),
                    "name": card.tree.name,
                    "when": card.when,
                    "device": card.device,
                    "note": card.note,
                    "excerpt": card.excerpt,
                    "source": card.source.as_ref().map(continue_page),
                    "resume": continue_page(&card.resume),
                    "related": card.related.iter().map(continue_page).collect::<Vec<_>>(),
                    "other": card.other.iter().map(continue_page).collect::<Vec<_>>(),
                    "waiting": card.waiting,
                    "mini": super::tree_card::mini_value(&frame.forest, &mini),
                })
            })
            .collect();
    json!({"continuations":continuations,"shelf": shelf, "bookmarks": bookmarks(&frame.bookmarks), "suggested": suggested(frame, frozen)})
}

pub(super) fn google(query: &str) -> Option<super::PaletteItem> {
    use crate::address::{SearchEngine, SearchPreset};
    let query = query.trim();
    (!query.is_empty()).then(|| super::PaletteItem::WebSearch {
        url: SearchEngine::Preset(SearchPreset::Google).search_url(query),
        query: query.to_owned(),
    })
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
    fn google_search_keeps_the_query_intact_even_for_an_address() {
        assert!(google("  ").is_none());
        let query = "https://example.org/a?q=red&lang=fr#résumé";
        let Some(super::super::PaletteItem::WebSearch { url, .. }) = google(query) else {
            panic!("expected a Google search");
        };
        assert_eq!(url.host_str(), Some("www.google.com"));
        assert_eq!(url.query_pairs().next().unwrap().1, query);
    }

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
            panes: None,
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: crate::mail::Mail::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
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
            page_windows: false,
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
            panes: None,
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: crate::mail::Mail::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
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
            page_windows: false,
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
    // Keep the user's order within folders, including for imports with identical dates.
    let mut recent: Vec<_> = bookmarks.iter().enumerate().collect();
    recent.sort_by_key(|(_, b)| std::cmp::Reverse(b.added_at));
    let items: Vec<_> = recent
        .into_iter()
        .map(|(order, bookmark)| {
            let mut item = super::view::bookmark_value(bookmark);
            item["order"] = json!(order);
            item
        })
        .collect();
    json!({
        "empty": bookmarks.is_empty(),
        "total": bookmarks.len(),
        "unfiledCount": unfiled_count,
        "folders": folders.iter().map(|f| json!({"name": f.name, "count": f.count})).collect::<Vec<_>>(),
        "items": items,
    })
}

#[cfg(test)]
mod bookmark_tests {
    use super::*;
    use crate::browser::{Browser, ImportedBookmark};

    #[test]
    fn newest_saved_first_across_folders_without_reordering_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mut browser = Browser::open(&dir.path().join("db")).unwrap();
        browser
            .import_bookmarks_html(
                r#"<DL><p>
            <DT><A HREF="https://middle.example/" ADD_DATE="1600000000">Middle</A>
            <DT><A HREF="https://old.example/" ADD_DATE="1500000000">Old</A>
            <DT><H3>Notes</H3>
            <DL><p>
                <DT><A HREF="https://new.example/" ADD_DATE="1700000000">New</A>
            </DL><p>
        </DL><p>"#,
            )
            .unwrap();
        let rows = browser.bookmarks().unwrap();
        let band = bookmarks(&rows);
        assert_eq!(band["items"][0]["label"], "New");
        assert_eq!(band["items"][0]["folder"], "Notes");
        assert_eq!(band["items"][1]["label"], "Middle");
        assert_eq!(band["items"][2]["label"], "Old");
        assert_eq!(band["items"][2]["order"], 1);
        assert_eq!(rows[0].title, "Middle");
    }

    #[test]
    fn bookmark_band_returns_flat_items_and_sorted_folder_counts() {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Browser::open(&dir.path().join("db")).unwrap();
        let mut input = Vec::new();
        for i in 0..17 {
            input.push(ImportedBookmark {
                added_at: None,
                url: url::Url::parse(&format!("https://example.org/{i}")).unwrap(),
                title: String::new(),
                folder: "Bookmarks bar".into(),
                visits: 17 - i,
            });
        }
        for i in 0..3 {
            input.push(ImportedBookmark {
                added_at: None,
                url: url::Url::parse(&format!("https://docs.example.org/{i}")).unwrap(),
                title: format!("Doc {i}"),
                folder: "Bookmarks bar › Docs".into(),
                visits: 0,
            });
        }
        input.push(ImportedBookmark {
            added_at: None,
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
                added_at: None,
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
    use crate::window_layout::ChromeMode;

    json!({
        "left": card(keys, ChromeMode::Left),
        "top": card(keys, ChromeMode::Top),
    })
}

fn card(keys: &crate::shortcuts::Presentation, mode: crate::window_layout::ChromeMode) -> Value {
    use crate::{shortcuts::CommandId, window_layout::ChromeMode};

    let switch = keys.text(CommandId::Switch);
    let undo = keys.text(CommandId::UndoSettle);
    let show_tree = keys.text(CommandId::ShowTree);

    let (first_mark, first_text) = match mode {
        ChromeMode::Left => (
            "tree",
            "Each link you follow grows the tree. The sidebar shows your current tree. Pin a page to keep it in place, or choose New branch to start another path.",
        ),
        ChromeMode::Top => (
            "row",
            "Each link you follow grows the tree. Open trees sit along the top bar, and the row below shows pinned and active pages with › for deeper steps.",
        ),
    };

    let mut column = match mode {
        ChromeMode::Left => {
            "Choose Open trees to search across trees. Show whole tree reveals skipped pages."
                .to_owned()
        }
        ChromeMode::Top => {
            "Open Whole tree at the right of the page row to view every page as a map.".to_owned()
        }
    };
    if !show_tree.is_empty() {
        let target = match mode {
            ChromeMode::Left => "the current page in the sidebar",
            ChromeMode::Top => "the page row",
        };
        column.push_str(&format!(" {show_tree} focuses {target}."));
    }

    let mut waiting = match mode {
        ChromeMode::Left => "Middle-click a link to add it to Later; a green dot marks a page waiting for you. Pin a page to keep it at the top.".to_owned(),
        ChromeMode::Top => "Middle-click a link to add it to Later; a green dot marks a page waiting for you. Pin a page to keep it at the front of the row.".to_owned(),
    };
    if !switch.is_empty() {
        waiting.push_str(&format!(" {switch} opens the next waiting page."));
    }
    if let Some(footer) = &keys.switcher {
        let (hold, next) = (&footer.hold, &footer.next);
        waiting.push_str(&format!(" Keep holding {hold} to see the filmstrip of waiting and read pages. Step with {next} or the arrow keys, then release {hold} to open the selected page."));
    }

    let menu = match mode {
        ChromeMode::Left => "Right-click a page to pin, put away, or move it to another tree. Right-click a tree header to pin, mute, rename, or save it for later.",
        ChromeMode::Top => "Hover a tab for a preview. Right-click a page to pin, put away, or move it to another tree. Switch between Left and Top layouts in Settings.",
    };

    let mut settle = match mode {
        ChromeMode::Left => "Done with a page or tree? Put it away. Nothing is deleted".to_owned(),
        ChromeMode::Top => {
            "Done with a page or tree? Put it away with its cross or menu. Nothing is deleted"
                .to_owned()
        }
    };
    if !undo.is_empty() {
        settle.push_str(&format!("; {undo} brings it back"));
    }
    settle.push('.');

    json!({
        "title": "How trees work",
        "lines": [
            {"mark": first_mark, "text": first_text},
            {"mark": "column", "text": column},
            {"mark": "waiting", "text": waiting},
            {"mark": "menu", "text": menu},
            {"mark": "settle", "text": settle}
        ],
        "legend": [
            [{"mark": "unread", "text": "waiting, loaded"}],
            [{"mark": "waiting", "text": "waiting, not loaded"}]
        ]
    })
}

#[cfg(test)]
mod help_tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::shortcuts::{CommandId, Labels, Presentation, SwitcherFooter};

    fn bound_keys() -> Presentation {
        let mut labels = BTreeMap::new();
        for (id, text) in [
            (CommandId::Switch, "Ctrl+Tab"),
            (CommandId::UndoSettle, "Ctrl+Shift+T"),
            (CommandId::ShowTree, "Ctrl+Shift+B"),
        ] {
            labels.insert(
                id.stable_id(),
                Labels {
                    chip: text.into(),
                    text: text.into(),
                },
            );
        }
        Presentation {
            labels,
            digit_labels: Vec::new(),
            switcher: Some(SwitcherFooter {
                next: "Tab".into(),
                previous: "Shift+Tab".into(),
                alternate: None,
                hold: "Ctrl".into(),
            }),
            editor: None,
            revision: 1,
        }
    }

    fn unbound_keys() -> Presentation {
        Presentation {
            labels: BTreeMap::new(),
            digit_labels: Vec::new(),
            switcher: None,
            editor: None,
            revision: 0,
        }
    }

    #[test]
    fn help_cards_cover_both_modes_with_clean_copy_and_two_item_legend() {
        let bound = help(&bound_keys());
        let unbound = help(&unbound_keys());

        for (mode, first_mark) in [("left", "tree"), ("top", "row")] {
            let b_card = &bound[mode];
            let u_card = &unbound[mode];

            let b_lines = b_card["lines"].as_array().unwrap();
            let u_lines = u_card["lines"].as_array().unwrap();
            assert_eq!(b_lines.len(), 5);
            assert_eq!(u_lines.len(), 5);
            assert_eq!(b_lines[0]["mark"], first_mark);
            assert_eq!(u_lines[0]["mark"], first_mark);

            assert!(b_lines[1]["text"]
                .as_str()
                .unwrap()
                .contains("Ctrl+Shift+B"));
            assert!(!u_lines[1]["text"].as_str().unwrap().contains("focuses"));

            assert!(b_lines[2]["text"].as_str().unwrap().contains("Ctrl+Tab"));
            assert!(b_lines[2]["text"].as_str().unwrap().contains("filmstrip"));
            assert!(!u_lines[2]["text"]
                .as_str()
                .unwrap()
                .contains("opens the next"));
            assert!(!u_lines[2]["text"].as_str().unwrap().contains("filmstrip"));

            assert!(b_lines[4]["text"]
                .as_str()
                .unwrap()
                .contains("Ctrl+Shift+T"));
            assert!(!u_lines[4]["text"]
                .as_str()
                .unwrap()
                .contains("brings it back"));
            assert!(u_lines[4]["text"]
                .as_str()
                .unwrap()
                .ends_with("Nothing is deleted."));

            for card in [b_card, u_card] {
                let legend = card["legend"].as_array().unwrap();
                assert_eq!(legend.len(), 2);
                assert_eq!(legend[0][0]["mark"], "unread");
                assert_eq!(legend[0][0]["text"], "waiting, loaded");
                assert_eq!(legend[1][0]["mark"], "waiting");
                assert_eq!(legend[1][0]["text"], "waiting, not loaded");

                let combined: String = card["lines"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|l| l["text"].as_str().unwrap())
                    .chain(
                        legend
                            .iter()
                            .flat_map(|g| g.as_array().unwrap())
                            .map(|m| m["text"].as_str().unwrap()),
                    )
                    .collect::<Vec<_>>()
                    .join(" ");
                let words: Vec<String> = combined
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| !w.is_empty())
                    .map(str::to_lowercase)
                    .collect();
                assert!(
                    !words.iter().any(|w| w == "strip" || w == "settle"),
                    "stale word in {mode} help card: {combined}"
                );
                for phrase in ["Archive to Tree", "cross on its tab", "still open"] {
                    assert!(
                        !combined.contains(phrase),
                        "stale phrase {phrase:?} in {mode} help card: {combined}"
                    );
                }
            }
        }
    }
}
