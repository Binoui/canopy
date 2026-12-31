use super::*;

const A: &str = "https://alpha.example/a";
const A1: &str = "https://alpha.example/a1";
const A2: &str = "https://alpha.example/a2";
const B: &str = "https://beta.example/b";
const C: &str = "https://gamma.example/c";

pub(super) fn undo_of(update: &Update) -> Undo {
    update
        .chrome
        .iter()
        .find_map(|effect| match effect {
            ChromeEffect::Undoable(undo) => Some(undo.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected Undoable, got {:?}", update.chrome))
}

fn actions_of(update: &Update) -> ActionSheet {
    update
        .chrome
        .iter()
        .find_map(|effect| match effect {
            ChromeEffect::Actions(sheet) => Some(sheet.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected Actions, got {:?}", update.chrome))
}

fn forgotten_of(update: &Update) -> Vec<VisitId> {
    update
        .engine
        .iter()
        .find_map(|effect| match effect {
            EngineEffect::ForgetPages(pages) => Some(pages.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected ForgetPages, got {:?}", update.engine))
}

fn reading_of(update: &Update) -> Option<VisitId> {
    update.chrome.iter().find_map(|effect| match effect {
        ChromeEffect::Reading(page) => Some(*page),
        _ => None,
    })
}

fn place_of(phone: &Phone, root: VisitId) -> String {
    phone
        .connection()
        .query_row(
            "SELECT place FROM tree_state WHERE root_id=?1",
            [root.to_string()],
            |row| row.get(0),
        )
        .unwrap()
}

fn utc_ms(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    (days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60) * 1000
}

#[test]
fn settle_shown_tree_with_warm_sibling_retires_shows_and_undoes_once() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    let tree_a = TreeId(phone.id(A));
    let v2 = phone.type_address(B, AddressScope::NewTree);
    phone.load(v2, B);
    let tree_b = TreeId(phone.id(B));

    let settle = phone.send(Input::TreeAct {
        tree: tree_b,
        act: TreeAct::Settle,
    });
    assert_eq!(
        settle.engine,
        [EngineEffect::Retire(v2), EngineEffect::Show(v1)]
    );
    assert_eq!(phone.showing().view, v1);
    assert_eq!(place_of(&phone, tree_b.root()), "history");
    let undo = undo_of(&settle);
    assert!(undo.message.starts_with("Closed ‘"));

    let restored = phone.send(Input::Undo(undo.token));
    assert_eq!(reading_of(&restored), Some(phone.id(B)));
    let (v3, op) = issue_of(&restored);
    assert_eq!(op, Operation::LoadUrl(url(B)));
    phone.ack();
    phone.load(v3, B);
    assert_eq!(place_of(&phone, tree_b.root()), "tab");
    assert_eq!(phone.showing().page.as_ref().unwrap().id, phone.id(B));
    assert_eq!(place_of(&phone, tree_a.root()), "tab");

    let second = phone.send(Input::Undo(undo.token));
    assert!(second.engine.is_empty());
    assert!(second.chrome.is_empty());
}

#[test]
fn settle_last_open_tree_lands_on_start_and_respects_navigation_before_undo() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    let page_a = phone.id(A);
    let tree_a = TreeId(page_a);

    let settle = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Settle,
    });
    assert_eq!(settle.engine, [EngineEffect::Retire(v1)]);
    assert!(phone.frame.as_ref().unwrap().showing.is_none());
    assert!(phone.views.queue().unwrap().is_none());
    let token = undo_of(&settle).token;

    let restored = phone.send(Input::Undo(token));
    assert_eq!(reading_of(&restored), Some(page_a));
    let (v2, op) = issue_of(&restored);
    assert_eq!(op, Operation::LoadUrl(url(A)));
    phone.ack();
    phone.load(v2, A);
    assert_eq!(phone.showing().page.as_ref().unwrap().id, page_a);

    let settle_again = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Settle,
    });
    let token2 = undo_of(&settle_again).token;
    assert!(phone.frame.as_ref().unwrap().showing.is_none());

    let v3 = phone.type_address(B, AddressScope::NewTree);
    phone.load(v3, B);
    let page_b = phone.id(B);

    let undo_after_move = phone.send(Input::Undo(token2));
    assert_eq!(place_of(&phone, page_a), "tab");
    assert!(reading_of(&undo_after_move).is_none());
    assert_eq!(phone.showing().page.as_ref().unwrap().id, page_b);
}

#[test]
fn tree_prior_restores_tab_shelf_and_history_on_undo() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    let tree_a = TreeId(phone.id(A));

    let shelve_from_tab = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Shelve,
    });
    assert_eq!(place_of(&phone, tree_a.root()), "shelf");
    let token = undo_of(&shelve_from_tab).token;
    let undo_tab = phone.send(Input::Undo(token));
    assert_eq!(place_of(&phone, tree_a.root()), "tab");
    assert_eq!(reading_of(&undo_tab), Some(tree_a.root()));
    let (v2, _) = issue_of(&undo_tab);
    phone.ack();
    phone.load(v2, A);

    phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Settle,
    });
    assert_eq!(place_of(&phone, tree_a.root()), "history");

    let shelve_from_history = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Shelve,
    });
    assert_eq!(place_of(&phone, tree_a.root()), "shelf");
    let token = undo_of(&shelve_from_history).token;
    let undo_history = phone.send(Input::Undo(token));
    assert_eq!(place_of(&phone, tree_a.root()), "history");
    assert!(reading_of(&undo_history).is_none());
    assert!(phone.frame.as_ref().unwrap().showing.is_none());

    phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Shelve,
    });
    assert_eq!(place_of(&phone, tree_a.root()), "shelf");

    let settle_from_shelf = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Settle,
    });
    assert_eq!(place_of(&phone, tree_a.root()), "history");
    let token = undo_of(&settle_from_shelf).token;
    let undo_shelf = phone.send(Input::Undo(token));
    assert_eq!(place_of(&phone, tree_a.root()), "shelf");
    assert!(reading_of(&undo_shelf).is_none());
}

#[test]
fn delete_tree_and_branch_emit_forget_pages_and_undo_restores_fresh_ids() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    phone.tap(v1, A1);
    let page_a = phone.id(A);
    let page_a1 = phone.id(A1);

    let del_branch = phone.send(Input::PageAct {
        page: page_a1,
        act: PageAct::Delete,
    });
    assert_eq!(forgotten_of(&del_branch), vec![page_a1]);
    let (v2, op) = issue_of(&del_branch);
    assert_eq!(op, Operation::LoadUrl(url(A)));
    let undo_branch = undo_of(&del_branch);
    assert!(undo_branch.message.starts_with("Deleted "));
    assert!(phone.ids(A1).is_empty());

    let restored = phone.send(Input::Undo(undo_branch.token));
    let new_a1 = phone.id(A1);
    assert_ne!(new_a1, page_a1);
    assert_eq!(reading_of(&restored), Some(new_a1));
    let (reused, op) = issue_of(&restored);
    assert_eq!(reused, v2);
    assert_eq!(op, Operation::LoadUrl(url(A1)));
    phone.ack();
    phone.load(v2, A1);

    let tree_a = TreeId(page_a);
    let del_tab = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Delete,
    });
    let forgotten = forgotten_of(&del_tab);
    assert_eq!(forgotten.len(), 2);
    assert!(forgotten.contains(&page_a));
    assert!(forgotten.contains(&new_a1));
    assert!(phone.frame.as_ref().unwrap().showing.is_none());
    let undo_tab = phone.send(Input::Undo(undo_of(&del_tab).token));
    let fresh_a1 = phone.id(A1);
    assert_ne!(fresh_a1, new_a1);
    assert_eq!(reading_of(&undo_tab), Some(fresh_a1));
    let (v3, _) = issue_of(&undo_tab);
    phone.ack();
    phone.load(v3, A1);
    let fresh_tree = TreeId(phone.id(A));
    assert_eq!(place_of(&phone, fresh_tree.root()), "tab");

    phone.send(Input::TreeAct {
        tree: fresh_tree,
        act: TreeAct::Shelve,
    });
    let del_shelf = phone.send(Input::TreeAct {
        tree: fresh_tree,
        act: TreeAct::Delete,
    });
    assert_eq!(forgotten_of(&del_shelf).len(), 2);
    let undo_shelf = phone.send(Input::Undo(undo_of(&del_shelf).token));
    assert!(reading_of(&undo_shelf).is_none());
    let shelf_tree = TreeId(phone.id(A));
    assert_ne!(shelf_tree, fresh_tree);
    assert_eq!(place_of(&phone, shelf_tree.root()), "shelf");

    phone.send(Input::TreeAct {
        tree: shelf_tree,
        act: TreeAct::Settle,
    });
    let del_hist = phone.send(Input::TreeAct {
        tree: shelf_tree,
        act: TreeAct::Delete,
    });
    assert_eq!(forgotten_of(&del_hist).len(), 2);
    let undo_hist = phone.send(Input::Undo(undo_of(&del_hist).token));
    assert!(reading_of(&undo_hist).is_none());
    let hist_tree = TreeId(phone.id(A));
    assert_ne!(hist_tree, shelf_tree);
    assert_eq!(place_of(&phone, hist_tree.root()), "history");
}

#[test]
fn put_away_branch_and_tidy_report_dots_undo_and_ignore_root_or_stale() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    let page_a = phone.id(A);
    let tree_a = TreeId(page_a);

    let noop_root = phone.send(Input::PageAct {
        page: page_a,
        act: PageAct::PutAway,
    });
    assert!(noop_root.engine.is_empty());
    assert!(noop_root.chrome.is_empty());

    phone.tap(v1, A1);
    let page_a1 = phone.id(A1);
    phone.later(A1, A2, "Waiting under a1");
    let put = phone.send(Input::PageAct {
        page: page_a1,
        act: PageAct::PutAway,
    });
    let undo = undo_of(&put);
    assert!(
        undo.message.contains("1 page with a dot"),
        "expected dot count in notice: {}",
        undo.message
    );
    let (v2, op) = issue_of(&put);
    assert_eq!(op, Operation::LoadUrl(url(A)));
    phone.ack();
    phone.load(v2, A);

    let stale_put = phone.send(Input::PageAct {
        page: page_a1,
        act: PageAct::PutAway,
    });
    assert!(stale_put.engine.is_empty());
    assert!(stale_put.chrome.is_empty());

    let restored = phone.send(Input::Undo(undo.token));
    assert_eq!(reading_of(&restored), Some(page_a1));
    let (_, op) = issue_of(&restored);
    assert_eq!(op, Operation::LoadUrl(url(A1)));
    phone.ack();
    phone.load(v2, A1);

    phone.send(Input::PageAct {
        page: page_a1,
        act: PageAct::Dismiss,
    });
    phone.send(Input::OpenPage(page_a));
    phone.ack();
    phone.load(v2, A);
    phone.tap(v2, B);
    let page_b = phone.id(B);

    let sheet = actions_of(&phone.send(Input::ShowActions(Subject::Tree(tree_a))));
    let ActionSheet::Tree { choices, .. } = sheet else {
        panic!("expected Tree action sheet");
    };
    assert!(choices.iter().any(|c| c.act == TreeAct::Tidy));

    let tidy = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Tidy,
    });
    let tidy_undo = undo_of(&tidy);
    assert_eq!(tidy_undo.message, "Put away 1 page");
    assert_eq!(phone.showing().page.as_ref().unwrap().id, page_b);

    let sheet_after = actions_of(&phone.send(Input::ShowActions(Subject::Tree(tree_a))));
    let ActionSheet::Tree { choices, .. } = sheet_after else {
        panic!("expected Tree action sheet");
    };
    assert!(!choices.iter().any(|c| c.act == TreeAct::Tidy));
    let noop_tidy = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Tidy,
    });
    assert!(noop_tidy.chrome.is_empty());

    phone.send(Input::Undo(tidy_undo.token));
    let sheet_restored = actions_of(&phone.send(Input::ShowActions(Subject::Tree(tree_a))));
    let ActionSheet::Tree { choices, .. } = sheet_restored else {
        panic!("expected Tree action sheet");
    };
    assert!(choices.iter().any(|c| c.act == TreeAct::Tidy));
}

#[test]
fn keep_unkeep_dismiss_and_show_actions_match_eligibility() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    let page_a = phone.id(A);
    phone.tap(v1, A1);
    let page_a1 = phone.id(A1);
    let queued = phone.later(A1, A2, "Queued");

    let ActionSheet::Page { choices, .. } =
        actions_of(&phone.send(Input::ShowActions(Subject::Page(queued))))
    else {
        panic!("expected Page sheet");
    };
    let acts: Vec<PageAct> = choices.iter().map(|c| c.act).collect();
    assert_eq!(acts, [PageAct::Dismiss, PageAct::Delete]);
    assert_eq!(choices[0].label, "Dismiss");
    assert_eq!(choices[1].label, "Delete page");
    assert!(choices[1].destructive);

    let ActionSheet::Page { choices, .. } =
        actions_of(&phone.send(Input::ShowActions(Subject::Page(page_a1))))
    else {
        panic!("expected Page sheet");
    };
    let acts: Vec<PageAct> = choices.iter().map(|c| c.act).collect();
    assert_eq!(
        acts,
        [
            PageAct::Keep,
            PageAct::Dismiss,
            PageAct::PutAway,
            PageAct::Delete
        ]
    );
    assert_eq!(choices[0].label, "Pin page");
    assert_eq!(choices[1].label, "Dismiss 1 waiting");
    assert_eq!(choices[2].detail.as_deref(), Some("And 1 page under it"));
    assert_eq!(choices[3].label, "Delete branch");

    phone.send(Input::PageAct {
        page: page_a1,
        act: PageAct::Keep,
    });
    let ActionSheet::Page { choices, .. } =
        actions_of(&phone.send(Input::ShowActions(Subject::Page(page_a1))))
    else {
        panic!("expected Page sheet");
    };
    assert_eq!(choices[0].act, PageAct::Unkeep);
    assert_eq!(choices[0].label, "Unpin page");

    phone.send(Input::PageAct {
        page: page_a1,
        act: PageAct::Dismiss,
    });
    let ActionSheet::Page { choices, .. } =
        actions_of(&phone.send(Input::ShowActions(Subject::Page(page_a1))))
    else {
        panic!("expected Page sheet");
    };
    assert!(!choices.iter().any(|c| c.act == PageAct::Dismiss));

    let stale_sheet = phone.send(Input::ShowActions(Subject::Page(queued)));
    assert!(stale_sheet.chrome.is_empty());

    phone.send(Input::PageAct {
        page: page_a1,
        act: PageAct::Unkeep,
    });
    let ActionSheet::Page { choices, .. } =
        actions_of(&phone.send(Input::ShowActions(Subject::Page(page_a1))))
    else {
        panic!("expected Page sheet");
    };
    assert_eq!(choices[0].act, PageAct::Keep);

    let ActionSheet::Page { choices, .. } =
        actions_of(&phone.send(Input::ShowActions(Subject::Page(page_a))))
    else {
        panic!("expected Page sheet");
    };
    assert_eq!(
        choices.iter().map(|c| c.act).collect::<Vec<_>>(),
        [PageAct::Keep, PageAct::Delete]
    );
    assert_eq!(choices[1].label, "Delete tree");
}

#[test]
fn surviving_view_unbinds_put_away_and_deleted_slots_so_back_skips_them() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    let page_a = phone.id(A);
    phone.tap(v1, A1);
    let page_a1 = phone.id(A1);
    phone.send(Input::OpenPage(page_a));
    phone.ack();
    phone.load(v1, A);
    phone.tap(v1, A2);
    let page_a2 = phone.id(A2);
    phone.send(Input::OpenPage(page_a1));
    phone.ack();
    phone.load(v1, A1);
    phone.send(Input::OpenPage(page_a2));
    phone.ack();
    phone.load(v1, A2);

    phone.send(Input::PageAct {
        page: page_a1,
        act: PageAct::PutAway,
    });
    assert_eq!(phone.showing().view, v1);
    assert_eq!(phone.showing().page.as_ref().unwrap().id, page_a2);

    let back = phone.back();
    let (_, op) = issue_of(&back);
    match op {
        Operation::Traverse { index, expected } => {
            assert_eq!(expected.entries()[index], url(A));
        }
        Operation::LoadUrl(target) => assert_eq!(target, url(A)),
        Operation::Reload { .. } => panic!("unexpected reload on back"),
    }
}

#[test]
fn forget_undo_drops_only_matching_token_and_detach_clears_undo() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    let tree_a = TreeId(phone.id(A));
    let v2 = phone.type_address(B, AddressScope::NewTree);
    phone.load(v2, B);
    let tree_b = TreeId(phone.id(B));

    let first = undo_of(&phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Settle,
    }))
    .token;
    let second = undo_of(&phone.send(Input::TreeAct {
        tree: tree_b,
        act: TreeAct::Settle,
    }))
    .token;

    phone.send(Input::ForgetUndo(first));
    phone.send(Input::Undo(second));
    assert_eq!(place_of(&phone, tree_b.root()), "tab");
    assert_eq!(place_of(&phone, tree_a.root()), "history");

    let third = undo_of(&phone.send(Input::TreeAct {
        tree: tree_b,
        act: TreeAct::Settle,
    }))
    .token;
    phone.send(Input::ForgetUndo(third));
    let after_forget = phone.send(Input::Undo(third));
    assert!(after_forget.engine.is_empty());
    assert!(after_forget.chrome.is_empty());
    assert_eq!(place_of(&phone, tree_b.root()), "history");

    let fourth = undo_of(&phone.send(Input::TreeAct {
        tree: tree_b,
        act: TreeAct::Shelve,
    }))
    .token;
    phone.send(Input::DetachHost);
    phone.send(Input::Resume);
    let after_detach = phone.send(Input::Undo(fourth));
    assert!(after_detach.engine.is_empty());
    assert_eq!(place_of(&phone, tree_b.root()), "shelf");
}

#[test]
fn library_groups_history_across_dst_searches_shelf_and_history_paginates_and_isolates_cache() {
    let mut phone = Phone::new();
    let paris = Transitions::new(3600, vec![(utc_ms(2026, 3, 29, 1, 0), 7200)]).unwrap();
    phone.send(Input::LocalZone(paris));

    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    phone.title(v1, A, "Alpine Guide");
    phone.tap(v1, A1);
    phone.title(v1, A1, "Glacier Crampons");
    let tree_a = TreeId(phone.id(A));
    let page_a1 = phone.id(A1);

    let v2 = phone.type_address(B, AddressScope::NewTree);
    phone.load(v2, B);
    phone.title(v2, B, "Baking Sourdough");
    let tree_b = TreeId(phone.id(B));

    let v3 = phone.type_address(C, AddressScope::NewTree);
    phone.load(v3, C);
    phone.title(v3, C, "Camping Gear");
    let tree_c = TreeId(phone.id(C));

    phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Settle,
    });
    phone.send(Input::TreeAct {
        tree: tree_b,
        act: TreeAct::Settle,
    });
    phone.send(Input::TreeAct {
        tree: tree_c,
        act: TreeAct::Shelve,
    });

    let conn = phone.connection();
    conn.execute(
        "UPDATE tree_state SET library_at=?1 WHERE root_id=?2",
        rusqlite::params![utc_ms(2026, 3, 28, 22, 30), tree_a.root().to_string()],
    )
    .unwrap();
    conn.execute(
        "UPDATE tree_state SET library_at=?1 WHERE root_id=?2",
        rusqlite::params![utc_ms(2026, 3, 29, 22, 15), tree_b.root().to_string()],
    )
    .unwrap();
    conn.execute(
        "UPDATE tree_state SET library_at=?1 WHERE root_id=?2",
        rusqlite::params![utc_ms(2026, 3, 29, 10, 0), tree_c.root().to_string()],
    )
    .unwrap();
    drop(conn);
    phone.send(Input::Resume);

    let now = utc_ms(2026, 3, 30, 12, 0);
    let hist = phone
        .views
        .library_at(
            LibraryQuery {
                place: LibraryPlace::History,
                text: String::new(),
                limit: 10,
            },
            now,
        )
        .unwrap()();
    assert_eq!(hist.total, 2);
    assert_eq!(hist.matched, 2);
    assert!(!hist.more);
    assert!(hist.empty.is_none());
    assert_eq!(hist.sections.len(), 2);
    assert_eq!(hist.sections[0].key, "2026-03-30");
    assert_eq!(hist.sections[0].heading.as_deref(), Some("Today"));
    assert_eq!(hist.sections[0].rows[0].when, "00:15");
    assert_eq!(hist.sections[0].rows[0].sites, "beta.example");
    assert_eq!(hist.sections[1].key, "2026-03-28");
    assert_eq!(hist.sections[1].heading.as_deref(), Some("Sat 28 Mar"));
    assert_eq!(hist.sections[1].rows[0].when, "23:30");

    let paged = phone
        .views
        .library_at(
            LibraryQuery {
                place: LibraryPlace::History,
                text: String::new(),
                limit: 1,
            },
            now,
        )
        .unwrap()();
    assert_eq!(paged.matched, 2);
    assert_eq!(paged.total, 2);
    assert!(paged.more);
    assert_eq!(paged.sections.len(), 1);

    let found = phone
        .views
        .library_at(
            LibraryQuery {
                place: LibraryPlace::History,
                text: "crampons".into(),
                limit: 10,
            },
            now,
        )
        .unwrap()();
    assert_eq!(found.matched, 1);
    let hit = found.sections[0].rows[0].hit.as_ref().unwrap();
    assert_eq!(hit.id, page_a1);

    let shelf = phone
        .views
        .library_at(
            LibraryQuery {
                place: LibraryPlace::Shelf,
                text: "gamma.example".into(),
                limit: 10,
            },
            now,
        )
        .unwrap()();
    assert_eq!(shelf.matched, 1);
    assert_eq!(shelf.sections.len(), 1);
    assert_eq!(shelf.sections[0].key, "shelf");
    assert_eq!(shelf.sections[0].heading, None);
    assert_eq!(shelf.sections[0].rows[0].when, "Saved yesterday");

    let empty_shelf = phone
        .views
        .library_at(
            LibraryQuery {
                place: LibraryPlace::Shelf,
                text: "does-not-exist".into(),
                limit: 10,
            },
            now,
        )
        .unwrap()();
    assert_eq!(empty_shelf.matched, 0);
    assert_eq!(empty_shelf.total, 1);
    assert!(empty_shelf.sections.is_empty());
    assert!(empty_shelf.empty.is_some());

    let reopen = phone.send(Input::OpenTree {
        tree: tree_a,
        page: Some(page_a1),
    });
    assert_eq!(reading_of(&reopen), Some(page_a1));
    let (v4, op) = issue_of(&reopen);
    assert_eq!(op, Operation::LoadUrl(url(A1)));
    phone.ack();
    phone.load(v4, A1);
    assert_eq!(place_of(&phone, tree_a.root()), "tab");

    let _ = phone
        .views
        .library_at(
            LibraryQuery {
                place: LibraryPlace::History,
                text: String::new(),
                limit: 10,
            },
            now,
        )
        .unwrap()();
    let builds_before = phone.views.library_builds;
    for i in 0..200 {
        phone.observe(
            v4,
            Observation::Title {
                url: url(A1),
                title: format!("Title {i}"),
            },
        );
    }
    let _ = phone
        .views
        .library_at(
            LibraryQuery {
                place: LibraryPlace::History,
                text: String::new(),
                limit: 10,
            },
            now,
        )
        .unwrap()();
    assert_eq!(phone.views.library_builds, builds_before);

    phone.send(Input::TreeAct {
        tree: tree_b,
        act: TreeAct::Rename {
            name: "Bread Notes".into(),
        },
    });
    let renamed = phone
        .views
        .library_at(
            LibraryQuery {
                place: LibraryPlace::History,
                text: "bread".into(),
                limit: 10,
            },
            now,
        )
        .unwrap()();
    assert_eq!(phone.views.library_builds, builds_before + 1);
    assert_eq!(renamed.matched, 1);
    assert_eq!(renamed.sections[0].rows[0].tree.name, "Bread Notes");
}

#[test]
fn queue_matches_waiting_order_and_below_split_with_quick_actions() {
    let mut phone = Phone::new();
    assert!(phone.views.queue().unwrap().is_none());

    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    let page_a = phone.id(A);
    phone.tap(v1, A1);
    let page_a1 = phone.id(A1);
    let queued_under = phone.later(A1, A2, "Under a1");

    phone.send(Input::OpenPage(page_a));
    phone.ack();
    phone.load(v1, A);
    phone.send(Input::PageAct {
        page: page_a,
        act: PageAct::Keep,
    });
    let queued_elsewhere = phone.later(A, B, "Under root");

    phone.send(Input::OpenPage(page_a1));
    phone.ack();
    phone.load(v1, A1);

    let queue = phone.views.queue().unwrap().expect("shown page has queue");
    assert_eq!(queue.tree.id, TreeId(page_a));
    assert_eq!(queue.below, 1);
    assert_eq!(queue.rows.len(), 3);
    assert_eq!(phone.showing().next.as_ref().unwrap().waiting, 2);
    assert_eq!(queue.rows[0].page.id, queued_under);
    assert!(!queue.rows[0].kept);
    assert_eq!(queue.rows[0].quick, PageAct::Dismiss);

    let kept_row = queue.rows[1..]
        .iter()
        .find(|row| row.page.id == page_a)
        .expect("kept page in queue");
    assert!(kept_row.kept);
    assert_eq!(kept_row.quick, PageAct::Unkeep);

    let elsewhere_row = queue.rows[1..]
        .iter()
        .find(|row| row.page.id == queued_elsewhere)
        .expect("elsewhere queued page in queue");
    assert!(!elsewhere_row.kept);
    assert_eq!(elsewhere_row.quick, PageAct::Dismiss);

    phone.send(Input::PageAct {
        page: queued_elsewhere,
        act: elsewhere_row.quick,
    });
    assert_eq!(phone.showing().next.as_ref().unwrap().waiting, 1);
    phone.send(Input::PageAct {
        page: queued_under,
        act: queue.rows[0].quick,
    });
    let after = phone.views.queue().unwrap().unwrap();
    assert!(phone.showing().next.is_none());
    assert_eq!(after.below, 0);
    assert_eq!(after.rows, std::slice::from_ref(kept_row));
    phone.send(Input::PageAct {
        page: page_a,
        act: after.rows[0].quick,
    });
    assert!(phone.views.queue().unwrap().unwrap().rows.is_empty());
}

#[test]
fn open_tree_uses_continue_when_held_elsewhere() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    let tree_a = TreeId(phone.id(A));
    phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Shelve,
    });

    let other_device = ulid::Ulid::new().to_string();
    phone
        .connection()
        .execute(
            "UPDATE tree_state SET holder=?1 WHERE root_id=?2",
            rusqlite::params![other_device, tree_a.root().to_string()],
        )
        .unwrap();
    phone.send(Input::Resume);

    let open = phone.send(Input::OpenTree {
        tree: tree_a,
        page: None,
    });
    assert_eq!(reading_of(&open), Some(tree_a.root()));
    assert_eq!(place_of(&phone, tree_a.root()), "tab");
}

#[test]
fn reconcile_retires_pending_anchor_view_and_clears_stale_offer() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    let page_a = phone.id(A);
    let tree_a = TreeId(page_a);

    let offered = phone.send(Input::OfferLink {
        from: phone.here(A),
        url: url(A1),
        text: "child".into(),
    });
    let [ChromeEffect::LinkSheet(offer)] = &offered.chrome[..] else {
        panic!("expected link sheet");
    };
    let offer_id = offer.id;

    let settled = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Settle,
    });
    assert_eq!(settled.engine, [EngineEffect::Retire(v1)]);
    let choose = phone.send(Input::ChooseLink {
        offer: offer_id,
        choice: LinkChoice::Later,
    });
    assert!(choose.chrome.is_empty());

    let reopened = phone.send(Input::OpenTree {
        tree: tree_a,
        page: None,
    });
    let (v2, _) = issue_of(&reopened);
    let settled_pending = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Settle,
    });
    assert_eq!(settled_pending.engine, [EngineEffect::Retire(v2)]);
    assert!(phone.frame.as_ref().unwrap().showing.is_none());
}

#[test]
fn tree_action_sheets_and_ineligible_acts_match_each_place() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    phone.title(v1, A, "Alpha Topic");
    let tree_a = TreeId(phone.id(A));

    let ActionSheet::Tree { place, choices, .. } =
        actions_of(&phone.send(Input::ShowActions(Subject::Tree(tree_a))))
    else {
        panic!("expected Tree sheet");
    };
    assert_eq!(place, "Open");
    assert_eq!(
        choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(),
        [
            "Save for later",
            "Close tree",
            "Rename",
            "Add a note",
            "Delete tree"
        ]
    );
    assert_eq!(
        choices[2].act,
        TreeAct::Rename {
            name: "Alpha Topic".into()
        }
    );

    phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Shelve,
    });
    let ActionSheet::Tree { place, choices, .. } =
        actions_of(&phone.send(Input::ShowActions(Subject::Tree(tree_a))))
    else {
        panic!("expected Tree sheet");
    };
    assert_eq!(place, "Saved for later");
    assert_eq!(
        choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(),
        ["Move to History", "Rename", "Add a note", "Delete tree"]
    );
    let noop_shelve = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Shelve,
    });
    assert!(noop_shelve.chrome.is_empty());

    phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Settle,
    });
    let ActionSheet::Tree { place, choices, .. } =
        actions_of(&phone.send(Input::ShowActions(Subject::Tree(tree_a))))
    else {
        panic!("expected Tree sheet");
    };
    assert_eq!(place, "History");
    assert_eq!(
        choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(),
        ["Save for later", "Rename", "Add a note", "Delete"]
    );
    let noop_settle = phone.send(Input::TreeAct {
        tree: tree_a,
        act: TreeAct::Settle,
    });
    assert!(noop_settle.chrome.is_empty());

    assert!(matches!(
        phone.views.send(Input::OpenTree {
            tree: TreeId(unknown()),
            page: None,
        }),
        Err(Error::Gone(_))
    ));
}

#[test]
fn delete_branch_undo_does_not_hijack_after_navigating_away_from_ancestor() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(A, AddressScope::NewTree);
    phone.load(v1, A);
    phone.tap(v1, A1);
    let page_a1 = phone.id(A1);

    let deleted = phone.send(Input::PageAct {
        page: page_a1,
        act: PageAct::Delete,
    });
    let token = undo_of(&deleted).token;
    let (v2, _) = issue_of(&deleted);
    phone.ack();
    phone.load(v2, A);

    phone.tap(v2, A2);
    let page_a2 = phone.id(A2);

    let undone = phone.send(Input::Undo(token));
    assert!(reading_of(&undone).is_none());
    assert_eq!(phone.showing().page.as_ref().unwrap().id, page_a2);
    assert_eq!(phone.ids(A1).len(), 1);
    assert_ne!(phone.id(A1), page_a1);
}
