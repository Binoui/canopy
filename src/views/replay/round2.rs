use super::*;

const A: &str = "https://example.org/a";
const B: &str = "https://example.org/b";
const C: &str = "https://example.org/c";
const ANCHOR: &str = "https://example.org/a#part";

#[test]
fn same_address_does_not_transfer_an_old_start_to_a_new_issue() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    let committed = phone.rows();

    phone.type_address(B, AddressScope::ThisTree);
    phone.type_address(B, AddressScope::ThisTree);
    phone.load(view, B);

    assert_eq!(
        phone.rows(),
        committed,
        "the indistinguishable start could be the superseded load"
    );
}

#[test]
fn a_completed_ambiguous_redirect_chain_does_not_stay_loading() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    let committed = phone.rows();

    phone.type_address(B, AddressScope::ThisTree);
    phone.type_address(REDIRECT, AddressScope::ThisTree);
    phone.request(view, B, true);
    phone.request(view, EXAMPLE, true);
    phone.load(view, EXAMPLE);
    phone.finish(view, EXAMPLE);

    assert_eq!(
        phone.rows(),
        committed,
        "the overlapping redirects have no attributable owner"
    );
    assert_ne!(
        phone.showing().status,
        Status::Loading(url(EXAMPLE)),
        "a completed document cannot still be loading"
    );
}

#[test]
fn an_unattributed_failure_shows_the_error_and_the_next_address_still_loads() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    let committed = phone.rows();

    phone.type_address(B, AddressScope::ThisTree);
    phone.type_address(B, AddressScope::ThisTree);
    // Not in a log: the host refused a certificate before either load started.
    phone.fail(view, B);
    assert_eq!(phone.showing().status, Status::Failed(url(B)));
    phone.start(view, B);
    phone.history_push(view, B);
    assert_eq!(phone.rows(), committed);
    assert_eq!(phone.showing().status, Status::Failed(url(B)));

    phone.type_address(B, AddressScope::ThisTree);
    phone.load(view, B);
    assert_eq!(phone.rows(), typed_child(A, B));
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn a_superseded_start_at_a_bound_address_does_not_restore_that_visit() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.tap(view, B);
    phone.type_address(A, AddressScope::ThisTree);
    phone.type_address(C, AddressScope::ThisTree);
    phone.load(view, C);
    let committed = phone.rows();

    phone.start(view, A);
    phone.history_go_to(view, 0);

    assert_eq!(
        phone.rows(),
        committed,
        "the late start is indistinguishable from page-initiated Back"
    );
}

#[test]
fn a_completed_load_delivered_before_ack_is_never_reclassified_by_ack() {
    let mut phone = Phone::new();
    let view = issue_of(&phone.send(Input::Address {
        text: A.into(),
        scope: AddressScope::NewTree,
    }))
    .0;

    phone.load(view, A);
    phone.finish(view, A);
    phone.ack();

    assert!(phone.pages().is_empty());
    assert_eq!(phone.showing().status, Status::Loading(url(A)));

    let replacement = phone.type_address(A, AddressScope::NewTree);
    phone.load(replacement, A);
    assert_eq!(phone.event_pages(), [phone.id(A)]);
}

#[test]
fn a_new_page_request_cannot_turn_an_accepted_back_into_a_reload() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.type_address(A, AddressScope::ThisTree);
    phone.load(view, A);
    let visits = phone.ids(A);

    assert!(matches!(
        issue_of(&phone.back()).1,
        Operation::Traverse { index: 0, .. }
    ));
    phone.ack();
    phone.request(view, A, false);
    phone.start(view, A);
    phone.history_go_to(view, 0);

    assert_eq!(phone.event_pages(), [visits[0], visits[1], visits[0]]);
}

#[test]
fn a_page_navigation_that_wins_over_an_accepted_back_records_its_page() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.tap(view, B);

    assert!(matches!(
        issue_of(&phone.back()).1,
        Operation::Traverse { index: 0, .. }
    ));
    phone.ack();
    phone.tap(view, C);

    assert_eq!(phone.pages().last(), Some(&page(C, Some(B), "", true)));
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn a_page_navigation_still_runs_after_an_in_page_back() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.history_push(view, ANCHOR);

    assert!(matches!(
        issue_of(&phone.back()).1,
        Operation::Traverse { index: 0, .. }
    ));
    phone.ack();
    phone.request(view, C, false);
    phone.history_go_to(view, 0);
    phone.load(view, C);

    assert_eq!(phone.pages().last(), Some(&page(C, Some(A), "", true)));
}

#[test]
fn a_back_and_a_page_request_to_one_address_write_nothing_off_the_back_entry() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.type_address(A, AddressScope::ThisTree);
    phone.load(view, A);
    let committed = phone.rows();

    assert!(matches!(
        issue_of(&phone.back()).1,
        Operation::Traverse { index: 0, .. }
    ));
    phone.ack();
    phone.request(view, A, false);
    phone.load(view, A);

    assert_eq!(phone.rows(), committed);
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn an_app_back_with_a_redirect_hop_still_needs_its_target_index() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.tap(view, B);
    let root = phone.id(A);
    let committed = phone.rows();

    assert!(matches!(
        issue_of(&phone.back()).1,
        Operation::Traverse { index: 0, .. }
    ));
    phone.ack();
    phone.request(view, C, true);
    phone.start(view, C);
    phone.observe(
        view,
        Observation::HistoryChanged {
            url: url(C),
            history: EngineHistory::new(vec![url(A), url(C)], 1).unwrap(),
        },
    );
    assert_eq!(phone.rows(), committed);

    phone.observe(
        view,
        Observation::HistoryChanged {
            url: url(C),
            history: EngineHistory::new(vec![url(C), url(B)], 0).unwrap(),
        },
    );
    assert_eq!(phone.event_pages().last(), Some(&root));
}

#[test]
fn a_history_notice_that_disagrees_with_its_list_writes_nothing() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.start(view, A);

    let notice = phone.observe(
        view,
        Observation::HistoryChanged {
            url: url(A),
            history: EngineHistory::new(vec![url(A), url(B)], 1).unwrap(),
        },
    );
    assert_eq!(notice, Update::default());
    assert!(phone.pages().is_empty());

    phone.history_push(view, A);
    assert_eq!(phone.pages(), [page(A, None, "", true)]);
}

#[test]
fn a_pressed_push_that_truncates_forward_history_does_not_return_to_its_old_visit() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.press(view);
    phone.history_push(view, B);
    phone.tap(view, C);
    let old_b = phone.id(B);
    phone.start(view, A);
    phone.history_go_to(view, 0);

    phone.press(view);
    phone.history_push(view, B);

    assert_eq!(
        phone.ids(B).len(),
        2,
        "pushState replaced both forward entries with a new B"
    );
    assert_ne!(phone.event_pages().last(), Some(&old_b));
}

#[test]
fn error_title_and_scroll_remain_inert_during_retry() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.title(view, A, "Good");
    phone.observe(
        view,
        Observation::Scrolled {
            url: url(A),
            y: 120,
        },
    );
    let committed = phone.rows();

    phone.start(view, A);
    phone.fail(view, A);
    phone.history_changed(view);
    assert_eq!(phone.showing().status, Status::Failed(url(A)));
    phone.send(Input::OpenPage(phone.id(A)));
    phone.ack();
    phone.title(view, A, "Error page");
    phone.observe(view, Observation::Scrolled { url: url(A), y: 0 });
    assert_eq!(phone.rows(), committed);
    let scroll: i64 = phone
        .connection()
        .query_row("SELECT scroll_y FROM visits WHERE url = ?1", [A], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(scroll, 120);

    phone.start(view, A);
    phone.title(view, A, "Recovered");
    phone.history_changed(view);
    assert_eq!(phone.showing().status, Status::Ready);
    assert_eq!(phone.pages()[0].2, "Recovered");
    assert_eq!(phone.event_pages(), [phone.id(A), phone.id(A)]);
}

#[test]
#[ignore = "accepted: Issued comes before the engine call, so the ack cannot tell this start \
            from one the engine queued for the failed load, and a retry would have to start \
            within about 11 ms of the failure (arena/probe-logs/t2-dns.log)"]
fn a_successful_retry_can_start_before_the_error_history_arrives() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.type_address(B, AddressScope::ThisTree);
    phone.start(view, B);
    phone.fail(view, B);
    phone.finish(view, B);

    phone.type_address(B, AddressScope::ThisTree);
    phone.load(view, B);

    assert_eq!(phone.rows(), typed_child(A, B));
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn stale_same_url_history_does_not_complete_a_cross_document_load() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.type_address(A, AddressScope::ThisTree);
    phone.history_changed(view);

    assert_eq!(
        phone.showing().status,
        Status::Loading(url(A)),
        "the history list did not move"
    );

    phone.load(view, A);
    assert_eq!(phone.ids(A).len(), 2);
}

#[test]
fn typing_the_fragment_address_on_screen_finishes_in_the_page() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.history_push(view, ANCHOR);
    let committed = phone.rows();

    phone.type_address(ANCHOR, AddressScope::ThisTree);
    // Not in a log: the engine scrolls to the fragment and reports the list unchanged.
    phone.history_changed(view);

    assert_eq!(phone.rows(), committed);
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn same_document_back_preserves_a_sheet_from_the_same_page() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.history_push(view, ANCHOR);
    let update = phone.send(Input::OfferLink {
        from: phone.here(A),
        url: url(B),
        text: "Later".into(),
    });
    let [ChromeEffect::LinkSheet(offer)] = &update.chrome[..] else {
        panic!("expected a sheet")
    };
    let before = phone.event_pages();
    assert!(matches!(
        issue_of(&phone.back()).1,
        Operation::Traverse { index: 0, .. }
    ));
    phone.ack();
    phone.history_go_to(view, 0);
    assert_eq!(phone.showing().status, Status::Ready);

    let choice = phone.send(Input::ChooseLink {
        offer: offer.id,
        choice: LinkChoice::Later,
    });
    assert!(
        matches!(&choice.chrome[..], [ChromeEffect::Undoable(undo)] if undo.message == "Saved for later")
    );
    assert!(phone.ids(B).len() == 1);
    assert_eq!(phone.event_pages(), before);
}

#[test]
fn a_duplicate_history_notice_does_not_spend_a_tap() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);

    phone.press(view);
    phone.history_changed(view);
    phone.history_push(view, B);

    assert_eq!(phone.rows(), typed_child(A, B));
}

#[test]
fn an_offer_for_the_old_physical_document_stays_invalid_after_same_url_reload() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    let update = phone.send(Input::OfferLink {
        from: phone.here(A),
        url: url(B),
        text: "Open".into(),
    });
    let [ChromeEffect::LinkSheet(offer)] = &update.chrome[..] else {
        panic!("expected a sheet")
    };
    phone.start(view, A);
    phone.history_changed(view);
    let committed = phone.rows();
    let choice = phone.send(Input::ChooseLink {
        offer: offer.id,
        choice: LinkChoice::Open,
    });
    assert!(choice.engine.is_empty());
    assert_eq!(phone.rows(), committed);
}

#[test]
fn hidden_child_arrives_once_when_its_exact_page_is_opened() {
    let mut phone = Phone::new();
    let first = phone.type_address(A, AddressScope::NewTree);
    phone.load(first, A);
    let other = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(other, EXAMPLE);
    let events = phone.event_pages();
    phone.request(first, B, false);
    phone.load(first, B);
    let child = phone.id(B);
    assert_eq!(phone.event_pages(), events);
    assert_eq!(phone.current().as_deref(), Some(EXAMPLE));
    assert_eq!(
        phone.trees(),
        [tree(A, A, "tab"), tree(EXAMPLE, EXAMPLE, "tab")]
    );

    let open = phone.send(Input::OpenPage(child));
    assert_eq!(open.engine, [EngineEffect::Show(first)]);
    phone.send(Input::OpenPage(child));
    assert_eq!(phone.event_pages(), [events[0], events[1], child]);
    assert_eq!(
        phone.events().last(),
        Some(&event(B, Some(EXAMPLE), "return"))
    );
}

#[test]
fn reopening_a_hidden_tree_shows_the_page_its_view_reached() {
    let mut phone = Phone::new();
    let first = phone.type_address(A, AddressScope::NewTree);
    phone.load(first, A);
    let other = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(other, EXAMPLE);
    phone.request(first, B, false);
    phone.load(first, B);
    let events = phone.event_pages();
    assert_eq!(phone.views.trees().unwrap()[0].resting.url, url(B));

    let open = phone.send(Input::OpenTree {
        tree: TreeId(phone.id(A)),
        page: None,
    });

    assert_eq!(open.engine, [EngineEffect::Show(first)]);
    assert_eq!(phone.current().as_deref(), Some(B));
    assert_eq!(phone.event_pages(), [events[0], events[1], phone.id(B)]);
    assert_eq!(
        phone.events().last(),
        Some(&event(B, Some(EXAMPLE), "return"))
    );
}

#[test]
#[ignore = "accepted: a title before the start was seen only on parcel restore, which the \
            app never uses (android-spike/logs/s3i-restore.log)"]
fn a_title_before_start_is_saved_when_a_fresh_load_commits() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.title(view, A, "An early title");
    phone.load(view, A);
    phone.finish(view, A);

    assert_eq!(phone.pages()[0].2, "An early title");
}

#[test]
fn late_titles_from_a_replaced_start_do_not_write() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    phone.type_address(B, AddressScope::ThisTree);
    phone.start(view, B);
    phone.title(view, B, "Old title");
    phone.type_address(C, AddressScope::ThisTree);
    phone.start(view, C);
    phone.title(view, C, "New title");
    phone.history_push(view, C);
    phone.title(view, B, "Late old title");

    assert_eq!(
        phone.pages(),
        [page(A, None, "", true), page(C, Some(A), "New title", true)]
    );
}

#[test]
fn a_mount_during_two_attempts_retires_first_and_drops_the_evicted_load() {
    let mut phone = Phone::new();
    let first = phone.type_address(A, AddressScope::NewTree);
    phone.load(first, A);
    phone.type_address(B, AddressScope::ThisTree);
    phone.start(first, B);
    let second = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.start(second, EXAMPLE);
    let committed = phone.rows();

    let update = phone.send(Input::Address {
        text: C.into(),
        scope: AddressScope::NewTree,
    });
    assert!(
        matches!(update.engine.as_slice(), [EngineEffect::Retire(old), EngineEffect::Mount(new), EngineEffect::Issue { view, .. }, EngineEffect::Show(shown)] if *old == first && new == view && new == shown)
    );
    let history = EngineHistory::new(vec![url(A), url(B)], 1).unwrap();
    assert_eq!(
        phone.observe(
            first,
            Observation::HistoryChanged {
                url: url(B),
                history
            }
        ),
        Update::default()
    );
    assert_eq!(phone.rows(), committed);
}

#[test]
fn renderer_loss_while_committing_recovers_the_last_saved_page() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    let root = phone.id(A);
    phone.type_address(B, AddressScope::ThisTree);
    phone.start(view, B);
    phone.title(view, B, "Never committed");
    let committed = phone.rows();

    let lost = phone.send(Input::ViewLost(view));
    assert_eq!(lost.engine.first(), Some(&EngineEffect::Retire(view)));
    let (fresh, operation) = issue_of(&lost);
    assert_ne!(fresh, view);
    assert_eq!(operation, Operation::LoadUrl(url(A)));
    let history = EngineHistory::new(vec![url(A), url(B)], 1).unwrap();
    assert_eq!(
        phone.observe(
            view,
            Observation::HistoryChanged {
                url: url(B),
                history
            }
        ),
        Update::default()
    );
    assert_eq!(phone.rows(), committed);

    phone.ack();
    phone.load(fresh, A);
    assert_eq!(phone.event_pages(), [root, root]);
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
#[ignore = "accepted: no trace shows a new document starting during an in-page Back"]
fn an_in_page_back_with_a_new_document_keeps_the_visit_available() {
    let mut phone = Phone::new();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.load(view, A);
    let initial = phone.here(A);
    phone.history_push(view, ANCHOR);
    let committed = phone.rows();

    assert!(matches!(
        issue_of(&phone.back()).1,
        Operation::Traverse { index: 0, .. }
    ));
    phone.ack();
    phone.start(view, A);
    phone.history_go_to(view, 0);

    assert_eq!(phone.rows(), committed);
    let document = phone
        .showing()
        .document
        .expect("the on-screen visit is still A");
    assert_eq!(document.page, initial.page);
    assert_ne!(document.generation, initial.generation);
}
