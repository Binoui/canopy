use crate::{browser::BookmarkDraft, suggest::DAY};

use super::{
    listener::{committed, Entry},
    *,
};

const NOW: i64 = 100 * DAY;
const DOCS: &str = "https://docs.example.org/guide";
const DOCS_CHILD: &str = "https://docs.example.org/reference";
const NEWS: &str = "https://news.example.org/front";
const NEWS_STORY: &str = "https://news.example.org/story";
const FIRST_HOP: &str = "https://alpha.example.org/start";
const FIRST_HOP_REDIRECT: &str = "https://alpha.example.org/final";
const SECOND_HOP: &str = "https://beta.example.org/dest";

const TYPED_FLAGS: NavigationFlags = NavigationFlags {
    same_document: false,
    reload: false,
    history: false,
    initiated_by_page: false,
};

const PAGE_FLAGS: NavigationFlags = NavigationFlags {
    initiated_by_page: true,
    ..TYPED_FLAGS
};

fn add_bookmark(phone: &mut Phone, url_str: &str, title: &str, folder: Option<&str>) -> BookmarkId {
    let draft = BookmarkDraft::from_input(url_str, title, folder).unwrap();
    match phone.views.browser.add_bookmark(draft).unwrap() {
        crate::browser::AddBookmarkResult::Added(bm)
        | crate::browser::AddBookmarkResult::AlreadySaved(bm) => bm.id,
    }
}

fn seed_page_arrivals(phone: &mut Phone, url_str: &str, title: &str, timestamps: &[i64]) {
    for &at in timestamps {
        let view = phone.type_address(url_str, AddressScope::NewTree);
        phone.load(view, url_str);
        phone.title(view, url_str, title);
        let id = phone
            .frame
            .as_ref()
            .unwrap()
            .showing
            .as_ref()
            .unwrap()
            .page
            .as_ref()
            .unwrap()
            .id;
        phone.send(Input::TreeAct {
            tree: TreeId(id),
            act: TreeAct::Settle,
        });
        let conn = Connection::open(&phone.db).unwrap();
        conn.execute(
            "UPDATE visit_events SET at = ?1 WHERE visit_id = ?2",
            rusqlite::params![at, id.to_string()],
        )
        .unwrap();
    }
    phone.views.moved_places();
}

fn seed_path_arrivals(phone: &mut Phone, first: &str, second: &str, timestamps: &[i64]) {
    for &at in timestamps {
        let view = phone.type_address(first, AddressScope::NewTree);
        phone.load(view, first);
        let root_id = phone
            .frame
            .as_ref()
            .unwrap()
            .showing
            .as_ref()
            .unwrap()
            .page
            .as_ref()
            .unwrap()
            .id;
        phone.press(view);
        phone.request(view, second, false);
        phone.load(view, second);
        let child_id = phone
            .frame
            .as_ref()
            .unwrap()
            .showing
            .as_ref()
            .unwrap()
            .page
            .as_ref()
            .unwrap()
            .id;
        phone.send(Input::TreeAct {
            tree: TreeId(root_id),
            act: TreeAct::Settle,
        });
        let conn = Connection::open(&phone.db).unwrap();
        conn.execute(
            "UPDATE visit_events SET at = ?1 WHERE visit_id = ?2",
            rusqlite::params![at, root_id.to_string()],
        )
        .unwrap();
        conn.execute(
            "UPDATE visit_events SET at = ?1 WHERE visit_id = ?2",
            rusqlite::params![at + 1000, child_id.to_string()],
        )
        .unwrap();
    }
    phone.views.moved_places();
}

fn undo_token(update: &Update) -> UndoToken {
    update
        .chrome
        .iter()
        .find_map(|effect| match effect {
            ChromeEffect::Undoable(undo) => Some(undo.token),
            _ => None,
        })
        .expect("expected ChromeEffect::Undoable")
}

fn visit_title(phone: &Phone, id: VisitId) -> String {
    phone.views.browser.visit(id).unwrap().title
}

#[test]
fn empty_omnibox_shows_waiting_on_page_and_omits_it_on_start() {
    let mut phone = Phone::new();
    let bm = add_bookmark(&mut phone, "https://rust-lang.org/", "Rust", None);
    seed_page_arrivals(
        &mut phone,
        "https://frequent.example.org/",
        "Frequent",
        &[NOW - DAY, NOW - 2 * DAY],
    );

    let on_start = phone
        .views
        .omnibox_at(
            OmniboxQuery {
                text: String::new(),
                scope: AddressScope::NewTree,
            },
            NOW,
        )
        .unwrap();
    let start_groups: Vec<_> = on_start.sections.iter().map(|s| s.group).collect();
    assert_eq!(
        start_groups,
        vec![OmniboxGroup::Suggested, OmniboxGroup::Bookmarks]
    );
    assert_eq!(on_start.default_pick, None);
    assert_eq!(on_start.bookmark_count, 1);
    assert_eq!(on_start.sections[1].rows[0].pick, OmniboxPick::Bookmark(bm));

    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    let waiting_id = phone.later(EXAMPLE, DOCS, "Guide");

    let on_page = phone
        .views
        .omnibox_at(
            OmniboxQuery {
                text: "   ".into(),
                scope: AddressScope::ThisTree,
            },
            NOW,
        )
        .unwrap();
    let page_groups: Vec<_> = on_page.sections.iter().map(|s| s.group).collect();
    assert_eq!(
        page_groups,
        vec![
            OmniboxGroup::Waiting,
            OmniboxGroup::Suggested,
            OmniboxGroup::Bookmarks,
        ]
    );
    assert_eq!(on_page.default_pick, None);
    assert_eq!(
        on_page.sections[0].rows[0].pick,
        OmniboxPick::Waiting(waiting_id)
    );
    assert_eq!(
        on_page.sections[1].rows[0].subtitle.as_deref(),
        Some("2 times this week")
    );
}

#[test]
fn a_site_name_navigates_home_in_the_requested_scope() {
    let mut phone = Phone::new();
    let page = "https://www.reddit.com/r/gardening/?sort=new#today";
    let view = phone.type_address(page, AddressScope::NewTree);
    phone.load(view, page);
    let id = phone.id(page);
    for scope in [
        AddressScope::ThisTree,
        AddressScope::NewTree,
        AddressScope::Branch {
            tree: TreeId(id),
            parent: None,
        },
        AddressScope::InSession(SessionId::fresh()),
        AddressScope::NewSession("Garden".into()),
    ] {
        let results = phone
            .views
            .omnibox(OmniboxQuery {
                text: "reddit".into(),
                scope: scope.clone(),
            })
            .unwrap();
        assert_eq!(
            results.default_pick,
            Some(OmniboxPick::Navigate {
                url: url("https://www.reddit.com/"),
                scope,
            })
        );
        assert!(results.sections[0].rows[0].is_default);
        assert!(results
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .any(|row| row.pick == OmniboxPick::Visit(id) && !row.is_default));
    }
}

#[test]
fn a_note_closed_on_its_own_looks_like_a_note_in_history_and_in_search() {
    let mut phone = Phone::new();
    let note = WorkspaceAction::CreateNote(AddressScope::NewTree);
    phone.send(Input::Workspace(note));
    let page = phone.showing().page.as_ref().unwrap().id;
    let base = phone.views.note_versions(page).unwrap().remove(0);
    phone
        .views
        .save_note(page, &[base.revision], "Packing list")
        .unwrap();
    phone.send(Input::CloseTab(page));
    let history = phone
        .views
        .library(LibraryQuery {
            place: LibraryPlace::History,
            text: String::new(),
            limit: 10,
        })
        .unwrap()();
    assert_eq!(history.sections[0].rows[0].tree.kind, TabKind::Note);
    let found = phone
        .views
        .omnibox(OmniboxQuery {
            text: "packing".into(),
            scope: AddressScope::NewTree,
        })
        .unwrap();
    let rows = found.sections.iter().flat_map(|section| &section.rows);
    let icons: Vec<_> = rows
        .filter(|row| row.title == "Packing list")
        .map(|row| &row.icon)
        .collect();
    assert_eq!(icons, [&OmniboxIcon::Note]);
}

#[test]
fn typed_omnibox_respects_scope_url_named_bookmark_and_invalid_input() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    phone.title(view, EXAMPLE, "Example Guide");
    let example_id = phone.id(EXAMPLE);

    let reddit_bm = add_bookmark(
        &mut phone,
        "https://reddit.example/",
        "reddit",
        Some("Social"),
    );
    let guide_bm = add_bookmark(&mut phone, "https://guides.example/", "Guide Notes", None);

    let new_tree_words = phone
        .views
        .omnibox_at(
            OmniboxQuery {
                text: "reddit".into(),
                scope: AddressScope::NewTree,
            },
            NOW,
        )
        .unwrap();
    let groups: Vec<_> = new_tree_words.sections.iter().map(|s| s.group).collect();
    assert_eq!(groups, vec![OmniboxGroup::Web, OmniboxGroup::Bookmarks]);
    assert_eq!(
        new_tree_words.default_pick,
        Some(OmniboxPick::Bookmark(reddit_bm))
    );
    assert!(new_tree_words.sections[1].rows[0].is_default);
    assert!(!new_tree_words.sections[0].rows[0].is_default);
    assert_eq!(
        new_tree_words.sections[1].rows[0].subtitle.as_deref(),
        Some("Social")
    );

    let this_tree_words = phone
        .views
        .omnibox_at(
            OmniboxQuery {
                text: "guide".into(),
                scope: AddressScope::ThisTree,
            },
            NOW,
        )
        .unwrap();
    let this_groups: Vec<_> = this_tree_words.sections.iter().map(|s| s.group).collect();
    assert_eq!(
        this_groups,
        vec![
            OmniboxGroup::Forest,
            OmniboxGroup::Bookmarks,
            OmniboxGroup::Elsewhere,
        ]
    );
    assert_eq!(
        this_tree_words.default_pick,
        Some(OmniboxPick::Visit(example_id))
    );
    assert!(this_tree_words.sections[0].rows[0].is_default);
    assert_eq!(
        this_tree_words.sections[1].rows[0].pick,
        OmniboxPick::Bookmark(guide_bm)
    );

    let new_tree_url = phone
        .views
        .omnibox_at(
            OmniboxQuery {
                text: "example.org".into(),
                scope: AddressScope::NewTree,
            },
            NOW,
        )
        .unwrap();
    assert_eq!(
        new_tree_url.default_pick,
        Some(OmniboxPick::Navigate {
            url: url("https://example.org/"),
            scope: AddressScope::NewTree,
        })
    );
    assert_eq!(new_tree_url.sections[0].rows.len(), 2);

    let this_tree_url = phone
        .views
        .omnibox_at(
            OmniboxQuery {
                text: "example.org".into(),
                scope: AddressScope::ThisTree,
            },
            NOW,
        )
        .unwrap();
    assert_eq!(
        this_tree_url.default_pick,
        Some(OmniboxPick::Navigate {
            url: url("https://example.org/"),
            scope: AddressScope::ThisTree,
        })
    );

    let invalid = phone
        .views
        .omnibox_at(
            OmniboxQuery {
                text: "javascript:alert(1)".into(),
                scope: AddressScope::ThisTree,
            },
            NOW,
        )
        .unwrap();
    assert!(invalid.input_hint.is_some());
    assert!(invalid.sections.is_empty());
    assert_eq!(invalid.default_pick, None);
}

#[test]
fn picking_visit_reopens_exact_page_across_open_put_away_dismissed_shelf_and_history() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(DOCS, AddressScope::NewTree);
    phone.load(v1, DOCS);
    let root_id = phone.id(DOCS);

    phone.press(v1);
    phone.request(v1, DOCS_CHILD, false);
    phone.load(v1, DOCS_CHILD);
    let child_id = phone.id(DOCS_CHILD);

    let queued_keep = phone.later(DOCS_CHILD, NEWS, "News");
    let queued_dismiss = phone.later(DOCS_CHILD, NEWS_STORY, "Story");

    phone.send(Input::PageAct {
        page: queued_dismiss,
        act: PageAct::Dismiss,
    });
    assert!(!phone.views.forest().unwrap().is_drawn(queued_dismiss));

    let stale_waiting = phone.send(Input::Pick(OmniboxPick::Waiting(queued_dismiss)));
    assert!(stale_waiting.engine.is_empty());
    assert!(stale_waiting.chrome.is_empty());
    assert!(!phone.views.forest().unwrap().is_drawn(queued_dismiss));

    let reopen_dismissed = phone.send(Input::Pick(OmniboxPick::Visit(queued_dismiss)));
    assert!(reopen_dismissed
        .chrome
        .contains(&ChromeEffect::Reading(queued_dismiss)));
    let issued = phone.ack();
    assert_eq!(issued.len(), 1);
    phone.load(issued[0].0, NEWS_STORY);
    assert!(phone.views.forest().unwrap().is_drawn(queued_dismiss));
    assert!(phone.views.forest().unwrap().dot(queued_keep).is_some());

    phone.send(Input::OpenPage(root_id));
    let _ = phone.ack();
    phone.load(v1, DOCS);
    phone.send(Input::PageAct {
        page: child_id,
        act: PageAct::PutAway,
    });
    assert!(!phone.views.forest().unwrap().is_drawn(child_id));
    let reopen_put_away = phone.send(Input::Pick(OmniboxPick::Visit(child_id)));
    assert!(reopen_put_away
        .chrome
        .contains(&ChromeEffect::Reading(child_id)));
    let issued = phone.ack();
    assert_eq!(issued.len(), 1);
    phone.load(issued[0].0, DOCS_CHILD);
    assert!(phone.views.forest().unwrap().is_drawn(child_id));
    assert_eq!(
        phone
            .frame
            .as_ref()
            .unwrap()
            .showing
            .as_ref()
            .unwrap()
            .page
            .as_ref()
            .unwrap()
            .id,
        child_id
    );

    let tree = TreeId(root_id);
    phone.send(Input::TreeAct {
        tree,
        act: TreeAct::Shelve,
    });
    assert!(phone.views.forest().unwrap().tree(tree).is_none());
    let from_shelf = phone.send(Input::Pick(OmniboxPick::Visit(root_id)));
    assert!(from_shelf.chrome.contains(&ChromeEffect::Reading(root_id)));
    let issued = phone.ack();
    assert_eq!(issued.len(), 1);
    assert_eq!(issued[0].1, Operation::LoadUrl(url(DOCS)));
    phone.load(issued[0].0, DOCS);
    assert_eq!(
        phone
            .frame
            .as_ref()
            .unwrap()
            .showing
            .as_ref()
            .unwrap()
            .page
            .as_ref()
            .unwrap()
            .id,
        root_id
    );

    phone.send(Input::TreeAct {
        tree,
        act: TreeAct::Settle,
    });
    assert!(phone.views.forest().unwrap().tree(tree).is_none());
    let from_history = phone.send(Input::Pick(OmniboxPick::Visit(child_id)));
    assert!(from_history
        .chrome
        .contains(&ChromeEffect::Reading(child_id)));
    let issued = phone.ack();
    assert_eq!(issued.len(), 1);
    assert_eq!(issued[0].1, Operation::LoadUrl(url(DOCS_CHILD)));
    phone.load(issued[0].0, DOCS_CHILD);
    assert_eq!(
        phone
            .frame
            .as_ref()
            .unwrap()
            .showing
            .as_ref()
            .unwrap()
            .page
            .as_ref()
            .unwrap()
            .id,
        child_id
    );

    let gone = phone.send(Input::Pick(OmniboxPick::Visit(unknown())));
    assert!(gone.engine.is_empty());
    assert!(gone.chrome.is_empty());
}

#[test]
fn path_pick_classic_opens_two_hops_with_redirect_and_preserves_buffered_root_title() {
    let mut phone = Phone::new();
    let first_update = phone.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    assert_eq!(
        first_update
            .chrome
            .iter()
            .filter(|e| matches!(e, ChromeEffect::EnterPage))
            .count(),
        1
    );
    let issued = phone.ack();
    assert_eq!(issued.len(), 1);
    let view = issued[0].0;
    assert_eq!(issued[0].1, Operation::LoadUrl(url(FIRST_HOP)));

    phone.request(view, FIRST_HOP_REDIRECT, true);
    phone.start(view, FIRST_HOP_REDIRECT);
    phone.title(view, FIRST_HOP_REDIRECT, "Alpha Root Title");
    let commit_first = phone.history_push(view, FIRST_HOP_REDIRECT);
    assert!(
        !commit_first.chrome.contains(&ChromeEffect::EnterPage),
        "second hop must not emit EnterPage again"
    );

    let second_issued = phone.ack();
    assert_eq!(second_issued.len(), 1);
    assert_eq!(second_issued[0].0, view);
    assert_eq!(second_issued[0].1, Operation::LoadUrl(url(SECOND_HOP)));

    let root_id = phone.id(FIRST_HOP_REDIRECT);
    assert_eq!(visit_title(&phone, root_id), "Alpha Root Title");

    phone.load(view, SECOND_HOP);
    let child_id = phone.id(SECOND_HOP);
    assert_eq!(
        phone.views.browser.visit(child_id).unwrap().parent,
        Some(root_id)
    );
}

#[test]
fn path_pick_listener_opens_two_hops_with_redirect() {
    let mut phone = Phone::listening();
    let first_update = phone.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    assert_eq!(
        first_update
            .chrome
            .iter()
            .filter(|e| matches!(e, ChromeEffect::EnterPage))
            .count(),
        1
    );
    let issued = phone.ack();
    assert_eq!(issued.len(), 1);
    let view = issued[0].0;

    phone.navigate(view, 1, FIRST_HOP, TYPED_FLAGS);
    phone.redirect(view, 1, FIRST_HOP_REDIRECT);
    let commit_first = phone.complete(
        view,
        1,
        FIRST_HOP_REDIRECT,
        TYPED_FLAGS,
        committed(10),
        Entry::Push,
    );
    assert!(!commit_first.chrome.contains(&ChromeEffect::EnterPage));

    let second_issued = phone.ack();
    assert_eq!(second_issued.len(), 1);
    assert_eq!(second_issued[0].0, view);
    assert_eq!(second_issued[0].1, Operation::LoadUrl(url(SECOND_HOP)));

    phone.navigate(view, 2, SECOND_HOP, TYPED_FLAGS);
    phone.complete(view, 2, SECOND_HOP, TYPED_FLAGS, committed(11), Entry::Push);

    let root_id = phone.id(FIRST_HOP_REDIRECT);
    let child_id = phone.id(SECOND_HOP);
    assert_eq!(
        phone.views.browser.visit(child_id).unwrap().parent,
        Some(root_id)
    );
}

#[test]
fn path_pick_cancels_on_failure_and_retry_does_not_rearm_classic_and_listener() {
    let mut classic = Phone::new();
    classic.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    let view = classic.ack()[0].0;
    classic.start(view, FIRST_HOP);
    classic.observe(
        view,
        Observation::Failed {
            url: url(FIRST_HOP),
            reason: FailureReason::Offline,
        },
    );
    classic.history_push(view, FIRST_HOP);
    classic.send(Input::Retry {
        view,
        url: url(FIRST_HOP),
    });
    let retry_issued = classic.ack();
    assert_eq!(retry_issued.len(), 1);
    classic.load(view, FIRST_HOP);
    assert!(
        classic.ack().is_empty(),
        "retrying failed first hop must not fire abandoned second hop"
    );

    let mut listener = Phone::listening();
    listener.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    let view = listener.ack()[0].0;
    listener.navigate(view, 1, FIRST_HOP, TYPED_FLAGS);
    listener.complete(
        view,
        1,
        FIRST_HOP,
        TYPED_FLAGS,
        NavigationEnd::ErrorPage {
            page: Some(10),
            reason: Some(FailureReason::Offline),
        },
        Entry::Push,
    );
    listener.send(Input::Retry {
        view,
        url: url(FIRST_HOP),
    });
    assert_eq!(listener.ack().len(), 1);
    listener.navigate(view, 2, FIRST_HOP, TYPED_FLAGS);
    listener.complete(view, 2, FIRST_HOP, TYPED_FLAGS, committed(11), Entry::Same);
    assert!(listener.ack().is_empty());

    let mut not_committed = Phone::listening();
    not_committed.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    let view = not_committed.ack()[0].0;
    not_committed.navigate(view, 1, FIRST_HOP, TYPED_FLAGS);
    not_committed.complete(
        view,
        1,
        FIRST_HOP,
        TYPED_FLAGS,
        NavigationEnd::NotCommitted,
        Entry::Push,
    );
    assert!(not_committed.ack().is_empty());
}

#[test]
fn path_pick_cancels_on_stop_supersede_back_switch_and_detach() {
    let mut phone = Phone::new();
    phone.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    let view = phone.ack()[0].0;
    phone.send(Input::ViewAct {
        view,
        act: ViewAct::Stop,
    });
    assert!(phone.ack().is_empty());

    let mut phone = Phone::new();
    phone.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    let view = phone.ack()[0].0;
    phone.send(Input::Address {
        text: EXAMPLE.into(),
        scope: AddressScope::NewTree,
    });
    let new_view = phone.ack()[0].0;
    assert_ne!(new_view, view);
    phone.load(view, FIRST_HOP);
    assert!(phone.ack().is_empty());

    let mut phone = Phone::listening();
    phone.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    let view = phone.ack()[0].0;
    phone.navigate(view, 1, FIRST_HOP, TYPED_FLAGS);
    phone.navigate(view, 2, EXAMPLE, PAGE_FLAGS);
    phone.complete(view, 1, FIRST_HOP, TYPED_FLAGS, committed(10), Entry::Push);
    assert!(phone.ack().is_empty());

    let mut phone = Phone::new();
    phone.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    let view = phone.ack()[0].0;
    phone.send(Input::Back {
        view,
        history: None,
    });
    phone.load(view, FIRST_HOP);
    assert!(phone.ack().is_empty());

    let mut phone = Phone::new();
    let existing = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(existing, EXAMPLE);
    let existing_id = phone.id(EXAMPLE);
    phone.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    let path_view = phone.ack()[0].0;
    phone.send(Input::OpenPage(existing_id));
    let _ = phone.ack();
    phone.load(path_view, FIRST_HOP);
    assert!(phone.ack().is_empty());

    let mut phone = Phone::new();
    phone.send(Input::Pick(OmniboxPick::Path {
        first: url(FIRST_HOP),
        second: url(SECOND_HOP),
    }));
    let _ = phone.ack();
    phone.send(Input::DetachHost);
    assert!(phone.ack().is_empty());
}

#[test]
fn start_screen_shelf_bookmarks_undo_and_frozen_suggestions() {
    let mut phone = Phone::new();

    let v = phone.type_address(DOCS, AddressScope::NewTree);
    phone.load(v, DOCS);
    let docs_id = phone.id(DOCS);
    let docs_tree = TreeId(docs_id);
    phone.later(DOCS, DOCS_CHILD, "Reference");
    phone.send(Input::TreeAct {
        tree: docs_tree,
        act: TreeAct::Shelve,
    });

    let h = phone.type_address(NEWS, AddressScope::NewTree);
    phone.load(h, NEWS);
    let news_id = phone.id(NEWS);
    let news_tree = TreeId(news_id);
    phone.later(NEWS, NEWS_STORY, "Story");
    phone.send(Input::TreeAct {
        tree: news_tree,
        act: TreeAct::Settle,
    });
    Connection::open(&phone.db)
        .unwrap()
        .execute(
            "UPDATE visit_events SET at = ?1 WHERE visit_id = ?2",
            rusqlite::params![NOW - 1000, news_id.to_string()],
        )
        .unwrap();
    assert!(phone.frame.as_ref().unwrap().showing.is_none());

    seed_page_arrivals(
        &mut phone,
        "https://frequent.example.org/",
        "Frequent",
        &[NOW - 10 * DAY, NOW - 11 * DAY],
    );
    seed_path_arrivals(
        &mut phone,
        FIRST_HOP,
        SECOND_HOP,
        &[NOW - 12 * DAY, NOW - 13 * DAY],
    );

    let unfiled_bm = add_bookmark(
        &mut phone,
        "https://unfiled.example.org/",
        "Unfiled Site",
        None,
    );
    let work_bm = add_bookmark(
        &mut phone,
        "https://work.example.org/",
        "Work Portal",
        Some("Work"),
    );

    let grouped = phone.views.bookmarks("").unwrap();
    assert_eq!(grouped.total, 2);
    assert_eq!(grouped.empty, None);
    assert_eq!(grouped.sections.len(), 2);
    assert_eq!(grouped.sections[0].heading.as_deref(), Some("Unfiled"));
    assert_eq!(grouped.sections[1].heading.as_deref(), Some("Work"));

    let searched = phone.views.bookmarks("portal").unwrap();
    assert_eq!(searched.sections.len(), 1);
    assert_eq!(searched.sections[0].heading, None);
    assert_eq!(searched.sections[0].rows[0].id, work_bm);

    let shelf = |phone: &mut Phone| {
        let query = LibraryQuery {
            place: LibraryPlace::Shelf,
            text: String::new(),
            limit: 10,
        };
        let mut shelf = phone.views.library_at(query, NOW).unwrap()();
        shelf.sections.remove(0).rows
    };
    let saved = shelf(&mut phone);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].tree.id, docs_tree);
    assert_eq!((saved[0].pages, saved[0].waiting), (2, 1));

    let start = phone.views.start_at(NOW).unwrap();
    assert_eq!(start.bookmarks.len(), 2);
    assert_eq!(start.suggestions.len(), 3);

    let initial_keys: Vec<_> = start.suggestions.iter().map(|s| s.key.clone()).collect();
    let page_card = start
        .suggestions
        .iter()
        .find(|s| s.kind == SuggestionKind::Page)
        .unwrap()
        .clone();
    let path_card = start
        .suggestions
        .iter()
        .find(|s| s.kind == SuggestionKind::Path)
        .unwrap()
        .clone();
    let tree_card = start
        .suggestions
        .iter()
        .find(|s| s.kind == SuggestionKind::Tree)
        .unwrap()
        .clone();

    phone.send(Input::KeepSuggestion(page_card.keep.clone()));
    let after_keep_page = phone.views.start_at(NOW).unwrap();
    let remaining_keys: Vec<_> = after_keep_page
        .suggestions
        .iter()
        .map(|s| s.key.clone())
        .collect();
    assert_eq!(
        remaining_keys,
        initial_keys
            .iter()
            .filter(|k| **k != page_card.key)
            .cloned()
            .collect::<Vec<_>>()
    );
    assert!(!phone
        .views
        .bookmarks("frequent")
        .unwrap()
        .sections
        .is_empty());

    phone.send(Input::KeepSuggestion(path_card.keep.clone()));
    assert!(phone
        .views
        .browser
        .bookmarks()
        .unwrap()
        .iter()
        .any(|b| b.url.as_str() == FIRST_HOP));

    let shelve_update = phone.send(Input::KeepSuggestion(tree_card.keep.clone()));
    let shelve_token = undo_token(&shelve_update);
    assert_eq!(shelf(&mut phone).len(), 2);
    phone.send(Input::Undo(shelve_token));
    assert_eq!(shelf(&mut phone).len(), 1);

    phone.send(Input::DeclineSuggestion(tree_card.key.clone()));
    assert!(phone.views.start_at(NOW).unwrap().suggestions.is_empty());

    let open_view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(open_view, EXAMPLE);
    let rev_before = phone.frame.as_ref().unwrap().revision;
    let rm_update = phone.send(Input::RemoveBookmark(unfiled_bm));
    let rm_token = undo_token(&rm_update);
    assert!(phone.frame.as_ref().unwrap().revision > rev_before);
    assert!(phone.views.browser.bookmark(unfiled_bm).unwrap().is_none());

    let undo_rm = phone.send(Input::Undo(rm_token));
    assert!(
        !undo_rm
            .engine
            .iter()
            .any(|e| matches!(e, EngineEffect::Retire(_))),
        "bookmark undo must not retire open views"
    );
    assert!(phone
        .views
        .browser
        .bookmarks()
        .unwrap()
        .iter()
        .any(|b| b.url.as_str() == "https://unfiled.example.org/"));

    let rm_again = phone.send(Input::RemoveBookmark(work_bm));
    let rm_again_token = undo_token(&rm_again);
    let _readded = add_bookmark(&mut phone, "https://work.example.org/", "Work Again", None);
    let _ = phone.send(Input::Undo(rm_again_token));
    assert_eq!(
        phone
            .views
            .browser
            .bookmarks()
            .unwrap()
            .iter()
            .filter(|b| b.url.as_str() == "https://work.example.org/")
            .count(),
        1
    );

    let mut restarted = phone.restart();
    assert!(!restarted
        .views
        .start_at(NOW)
        .unwrap()
        .suggestions
        .iter()
        .any(|s| s.key == tree_card.key));

    let stale_bm = restarted.send(Input::Pick(OmniboxPick::Bookmark(BookmarkId::from_raw(
        999_999,
    ))));
    assert!(stale_bm.engine.is_empty());
    assert!(stale_bm.chrome.is_empty());
}

#[test]
fn bookmark_actions_cover_crud_folders_reorder_and_undo() {
    use crate::views::{
        Bookmark, BookmarkAction, BookmarkDraft, BookmarkSelection, BookmarkSlot, BookmarkUrl,
        FolderName,
    };

    let mut phone = Phone::new();

    let draft = |url: &str, title: &str, folder: Option<&str>| {
        BookmarkDraft::new(
            BookmarkUrl::parse(url).unwrap(),
            title,
            folder.and_then(FolderName::parse),
        )
    };

    let added = phone.send(Input::Bookmark(BookmarkAction::Add(draft(
        "https://alpha.example.org/",
        "Alpha",
        Some("Work"),
    ))));
    assert!(added
        .chrome
        .iter()
        .any(|e| matches!(e, ChromeEffect::Notice(m) if m == "Bookmark added")));

    let dup = phone.views.send(Input::Bookmark(BookmarkAction::Add(draft(
        "https://alpha.example.org/",
        "Alpha Duplicate",
        None,
    ))));
    assert!(matches!(dup, Err(crate::views::Error::Input(_))));

    phone.send(Input::Bookmark(BookmarkAction::Add(draft(
        "https://beta.example.org/",
        "Beta",
        Some("Work"),
    ))));
    phone.send(Input::Bookmark(BookmarkAction::Add(draft(
        "https://gamma.example.org/",
        "Gamma",
        None,
    ))));

    let list = phone.views.bookmarks("").unwrap();
    assert_eq!(list.total, 3);
    assert_eq!(list.folders, vec!["Work".to_owned()]);
    assert_eq!(list.sections.len(), 2);
    assert_eq!(list.sections[0].folder, None);
    assert_eq!(list.sections[1].folder.as_deref(), Some("Work"));
    assert_eq!(list.sections[1].rows[0].title, "Alpha");
    assert_eq!(list.sections[1].rows[1].title, "Beta");

    let alpha_id = list.sections[1].rows[0].id;
    let beta_id = list.sections[1].rows[1].id;
    let gamma_id = list.sections[0].rows[0].id;

    let stale_expected = Bookmark {
        added_at: None,
        id: alpha_id,
        url: url::Url::parse("https://alpha.example.org/").unwrap(),
        title: "Wrong Title".into(),
        folder: Some("Work".into()),
    };
    let conflict = phone.views.send(Input::Bookmark(BookmarkAction::Update {
        id: alpha_id,
        expected: Some(stale_expected),
        draft: draft("https://alpha.example.org/", "Alpha 2", Some("Work")),
    }));
    assert!(matches!(conflict, Err(crate::views::Error::Input(_))));

    let expected = Bookmark {
        added_at: None,
        id: alpha_id,
        url: url::Url::parse("https://alpha.example.org/").unwrap(),
        title: "Alpha".into(),
        folder: Some("Work".into()),
    };
    let updated = phone.send(Input::Bookmark(BookmarkAction::Update {
        id: alpha_id,
        expected: Some(expected),
        draft: draft("https://alpha.example.org/docs", "Alpha Docs", Some("Work")),
    }));
    assert!(updated
        .chrome
        .iter()
        .any(|e| matches!(e, ChromeEffect::Notice(m) if m == "Bookmark updated")));

    phone.send(Input::Bookmark(BookmarkAction::Place {
        what: BookmarkSelection::One(beta_id),
        to: BookmarkSlot::Before(alpha_id),
    }));
    let reordered = phone.views.bookmarks("").unwrap();
    assert_eq!(reordered.sections[1].rows[0].id, beta_id);
    assert_eq!(reordered.sections[1].rows[1].id, alpha_id);

    let moved = phone.send(Input::Bookmark(BookmarkAction::Place {
        what: BookmarkSelection::One(gamma_id),
        to: BookmarkSlot::End(FolderName::parse("Work")),
    }));
    assert!(moved
        .chrome
        .iter()
        .any(|e| matches!(e, ChromeEffect::Notice(m) if m.contains("Work"))));

    let renamed = phone.send(Input::Bookmark(BookmarkAction::Place {
        what: BookmarkSelection::Folder(FolderName::from_existing("Work").unwrap()),
        to: BookmarkSlot::End(FolderName::parse("Projects")),
    }));
    assert!(renamed
        .chrome
        .iter()
        .any(|e| matches!(e, ChromeEffect::Notice(m) if m == "Renamed Work to Projects")));
    let after_rename = phone.views.bookmarks("").unwrap();
    assert_eq!(after_rename.folders, vec!["Projects".to_owned()]);
    assert_eq!(after_rename.sections.len(), 1);
    assert_eq!(after_rename.sections[0].folder.as_deref(), Some("Projects"));
    assert_eq!(after_rename.sections[0].rows.len(), 3);

    let removed_folder = phone.send(Input::Bookmark(BookmarkAction::Remove(
        BookmarkSelection::Folder(FolderName::from_existing("Projects").unwrap()),
    )));
    let undo = undo_token(&removed_folder);
    assert_eq!(phone.views.bookmarks("").unwrap().total, 0);

    phone.send(Input::Undo(undo));
    let restored = phone.views.bookmarks("").unwrap();
    assert_eq!(restored.total, 3);
    assert_eq!(restored.folders, vec!["Projects".to_owned()]);
    assert_eq!(
        restored.sections[0]
            .rows
            .iter()
            .map(|r| r.id)
            .collect::<Vec<_>>(),
        vec![beta_id, alpha_id, gamma_id]
    );
}
