use super::{
    lifecycle::undo_of,
    phase2::{both_paths, commit_page, follow_link, open_first_page, DRIVER_LOAD},
    *,
};

fn finish_open(phone: &mut Phone, at: &str, nav: u64) -> ViewKey {
    let [(key, Operation::LoadUrl(target))] = &phone.ack()[..] else {
        panic!("expected one restore of {at}");
    };
    assert_eq!(target.as_str(), at);
    commit_page(phone, *key, at, nav, nav + 100);
    *key
}

fn fail_load(phone: &mut Phone, view: ViewKey, at: &str, nav: u64) {
    if phone.listener {
        phone.navigate(view, nav, at, DRIVER_LOAD);
        phone.complete(
            view,
            nav,
            at,
            DRIVER_LOAD,
            NavigationEnd::ErrorPage {
                page: Some(nav + 100),
                reason: None,
            },
            listener::Entry::Push,
        );
    } else {
        phone.start(view, at);
        phone.fail(view, at);
        phone.history_push(view, at);
    }
}

#[test]
fn map_reopens_history_once_even_after_failure_retry_and_a_link_to_an_open_ancestor() {
    for mut phone in both_paths() {
        let view = open_first_page(&mut phone, FIXTURE);
        let root = phone.id(FIXTURE);
        follow_link(&mut phone, view, SCRIPT, 2, 102);
        let child = phone.id(SCRIPT);
        assert_eq!(phone.tab_ids(), [child]);
        assert!(phone.send(Input::SelectTab(root)).engine.is_empty());
        phone.send(Input::OpenPage(root));
        phone.ack();
        fail_load(&mut phone, view, FIXTURE, 3);
        assert_eq!(phone.tab_ids(), [child]);
        phone.send(Input::Retry {
            view,
            url: url(FIXTURE),
        });
        finish_open(&mut phone, FIXTURE, 4);
        assert_eq!(phone.tab_ids(), [child, root]);
        phone.send(Input::SelectTab(child));
        finish_open(&mut phone, SCRIPT, 5);
        follow_link(&mut phone, view, FIXTURE, 6, 106);
        assert_eq!(phone.here(FIXTURE).page, root);
        assert_eq!(phone.tab_ids(), [child, root]);
        let edited = phone.type_address(SPA, AddressScope::ThisTree);
        commit_page(&mut phone, edited, SPA, 7, 107);
        assert_eq!(phone.tab_ids(), [child, phone.id(SPA)]);
        assert_eq!(
            phone.views.outline(Some(TreeId(root)), "").unwrap().len(),
            3
        );
    }
}

#[test]
fn branches_target_inactive_sessions_and_search_across_evicted_and_restored_tabs() {
    for mut phone in both_paths() {
        open_first_page(&mut phone, FIXTURE);
        let root = phone.id(FIXTURE);
        let tree = TreeId(root);
        phone.send(Input::TreeAct {
            tree,
            act: TreeAct::Rename {
                name: "Field Notes".into(),
            },
        });
        let other = phone.type_address(EXAMPLE, AddressScope::NewTree);
        commit_page(&mut phone, other, EXAMPLE, 2, 102);
        let second = phone.id(EXAMPLE);
        let branch = AddressScope::Branch { tree, parent: None };
        assert!(matches!(
            phone.views.send(Input::Address {
                text: BONSAI.into(),
                scope: AddressScope::Branch {
                    tree,
                    parent: Some(second)
                }
            }),
            Err(Error::Gone(_))
        ));
        phone.send(Input::LiveLimit(1));
        let view = phone.type_address(BONSAI, branch.clone());
        assert_eq!(phone.tab_ids(), [root, second]);
        let query = phone
            .views
            .omnibox(OmniboxQuery {
                text: CUTTING.into(),
                scope: branch.clone(),
            })
            .unwrap();
        assert!(
            matches!(query.default_pick, Some(OmniboxPick::Navigate { scope, .. }) if scope == branch)
        );
        commit_page(&mut phone, view, BONSAI, 3, 103);
        phone.title(view, BONSAI, "Tiny Trees");
        let leaf = phone.id(BONSAI);
        assert_eq!(phone.tab_ids(), [root, leaf, second]);
        let mut phone = phone.restart();
        assert_eq!(phone.tab_ids(), [root, leaf, second]);
        finish_open(&mut phone, BONSAI, 1);
        assert_eq!(phone.views.open_tabs("  FiELd ").unwrap()[0].rows.len(), 2);
        assert_eq!(
            phone.views.open_tabs("TIny").unwrap()[0].rows[0].page.id,
            leaf
        );
        assert_eq!(
            phone.views.open_tabs("EXAMPLE.ORG").unwrap()[0].rows[0]
                .page
                .id,
            second
        );
        assert!(phone.views.open_tabs("not present").unwrap().is_empty());
        phone.send(Input::SelectTab(second));
        finish_open(&mut phone, EXAMPLE, 2);
        assert_eq!(phone.tab_ids(), [root, leaf, second]);
    }
}

#[test]
fn hidden_navigation_replaces_its_source_and_a_warm_switch_keeps_the_order() {
    for mut phone in both_paths() {
        let first = open_first_page(&mut phone, FIXTURE);
        let tree = TreeId(phone.id(FIXTURE));
        let second = phone.type_address(EXAMPLE, AddressScope::Branch { tree, parent: None });
        commit_page(&mut phone, second, EXAMPLE, 2, 102);
        follow_link(&mut phone, first, SCRIPT, 3, 103);
        let child = phone.id(SCRIPT);
        let branch = phone.id(EXAMPLE);
        assert_eq!(phone.here(EXAMPLE).page, branch);
        assert_eq!(phone.tab_ids(), [child, branch]);
        let select = phone.send(Input::SelectTab(child));
        assert_eq!(select.engine, [EngineEffect::Show(first)]);
        assert_eq!(phone.tab_ids(), [child, branch]);
        let close = phone.send(Input::CloseTab(child));
        assert_eq!(
            close.engine,
            [EngineEffect::Retire(first), EngineEffect::Show(second)]
        );
        assert_eq!(phone.tab_ids(), [branch]);
        assert!(phone.start(first, SPA).frame.is_none());
        let token = undo_of(&close).token;
        phone.send(Input::Undo(token));
        finish_open(&mut phone, SCRIPT, 4);
        assert_eq!(phone.tab_ids(), [child, branch]);
        assert!(phone.send(Input::Undo(token)).engine.is_empty());
    }
}

#[test]
fn close_keeps_queue_pins_and_history_and_undo_respects_later_navigation() {
    let mut phone = Phone::new();
    open_first_page(&mut phone, FIXTURE);
    let root = phone.id(FIXTURE);
    let waiting = phone.later(FIXTURE, EXAMPLE, "Next item");
    phone.send(Input::PageAct {
        page: root,
        act: PageAct::Keep,
    });
    let groups = phone.views.open_tabs("").unwrap();
    assert!(groups[0].rows[0].pinned);
    assert!(groups[0].rows[1].waiting);
    let before = phone.frame.as_ref().unwrap().revision;
    let close = phone.send(Input::CloseTab(waiting));
    assert!(close.frame.as_ref().unwrap().revision > before);
    assert!(close.engine.is_empty());
    assert_eq!(phone.tab_ids(), [root]);
    assert_eq!(phone.showing().next.as_ref().unwrap().page.id, waiting);
    assert!(phone.send(Input::SelectTab(waiting)).chrome.is_empty());
    assert!(phone.send(Input::CloseTab(waiting)).chrome.is_empty());
    phone.send(Input::Undo(undo_of(&close).token));
    assert_eq!(phone.tab_ids(), [root, waiting]);
    let close = phone.send(Input::CloseTab(root));
    finish_open(&mut phone, EXAMPLE, 2);
    let other = phone.type_address(BONSAI, AddressScope::NewTree);
    phone.load(other, BONSAI);
    phone.send(Input::Undo(undo_of(&close).token));
    assert_eq!(phone.here(BONSAI).view, other);
    assert_eq!(phone.tab_ids(), [root, waiting, phone.id(BONSAI)]);
    assert!(phone.views.open_tabs("").unwrap()[0].rows[0].pinned);
}

#[test]
fn undo_restores_background_tabs_in_place_even_when_delete_copies_the_visit() {
    for act in [PageAct::PutAway, PageAct::Delete] {
        let mut phone = Phone::new();
        open_first_page(&mut phone, FIXTURE);
        let root = phone.id(FIXTURE);
        let scope = AddressScope::Branch {
            tree: TreeId(root),
            parent: None,
        };
        for url in [BONSAI, CUTTING] {
            let view = phone.type_address(url, scope.clone());
            phone.load(view, url);
        }
        let middle = phone.id(BONSAI);
        let last = phone.id(CUTTING);
        assert_eq!(phone.tab_ids(), [root, middle, last]);
        let removed = phone.send(Input::PageAct { page: middle, act });
        assert_eq!(phone.tab_ids(), [root, last]);
        phone.send(Input::Undo(undo_of(&removed).token));
        assert_eq!(phone.tab_ids(), [root, phone.id(BONSAI), last]);
        assert_eq!(phone.showing().page.as_ref().unwrap().id, last);
    }
}

#[test]
fn closing_the_last_tab_puts_its_session_in_history_and_preserves_dormant_rows() {
    let mut phone = Phone::new();
    open_first_page(&mut phone, FIXTURE);
    let root = phone.id(FIXTURE);
    let waiting = phone.later(FIXTURE, EXAMPLE, "Queued");
    phone.send(Input::CloseTab(waiting));
    let last = phone.send(Input::CloseTab(root));
    assert!(phone.tab_ids().is_empty());
    assert!(phone.shown.is_none());
    assert_eq!(phone.trees(), [tree(FIXTURE, FIXTURE, "history")]);
    phone.send(Input::Undo(undo_of(&last).token));
    finish_open(&mut phone, FIXTURE, 2);
    assert_eq!(phone.tab_ids(), [root]);
    phone.send(Input::CloseTab(root));
    let mut phone = phone.restart();
    assert!(phone.tab_ids().is_empty());
    let scope = AddressScope::Branch {
        tree: TreeId(root),
        parent: None,
    };
    assert!(matches!(
        phone.views.send(Input::Address {
            scope,
            text: SPA.into()
        }),
        Err(Error::Gone(_))
    ));
    phone.send(Input::OpenTree {
        tree: TreeId(root),
        page: None,
    });
    finish_open(&mut phone, FIXTURE, 1);
    assert_eq!(phone.tab_ids(), [root]);
    phone.send(Input::OpenPage(waiting));
    finish_open(&mut phone, EXAMPLE, 2);
    assert_eq!(phone.tab_ids(), [root, waiting]);
}

#[test]
fn a_restart_before_the_neighbor_load_commits_never_reopens_a_closed_page() {
    let mut phone = Phone::new();
    open_first_page(&mut phone, FIXTURE);
    let root = phone.id(FIXTURE);
    let tree = TreeId(root);
    let second = phone.type_address(EXAMPLE, AddressScope::Branch { tree, parent: None });
    phone.load(second, EXAMPLE);
    phone.send(Input::LiveLimit(1));
    phone.send(Input::CloseTab(phone.id(EXAMPLE)));
    assert_eq!(phone.current().as_deref(), Some(EXAMPLE));
    let mut phone = phone.restart();
    assert_eq!(phone.tab_ids(), [root]);
    finish_open(&mut phone, FIXTURE, 1);
    assert_eq!(phone.views.trees().unwrap()[0].resting.id, root);
}

#[test]
fn opening_beside_a_pin_waits_for_a_successful_commit() {
    for mut phone in both_paths() {
        open_first_page(&mut phone, FIXTURE);
        let root = phone.id(FIXTURE);
        phone.send(Input::PageAct {
            page: root,
            act: PageAct::Keep,
        });
        let offer = phone.send(Input::OfferLink {
            from: phone.here(FIXTURE),
            url: url(EXAMPLE),
            text: "Example".into(),
        });
        let [ChromeEffect::LinkSheet(link)] = &offer.chrome[..] else {
            panic!("missing offer")
        };
        phone.send(Input::ChooseLink {
            offer: link.id,
            choice: LinkChoice::Open,
        });
        let view = phone.ack()[0].0;
        assert_eq!(phone.tab_ids(), [root]);
        fail_load(&mut phone, view, EXAMPLE, 2);
        assert_eq!(phone.tab_ids(), [root]);
        phone.send(Input::Retry {
            view,
            url: url(EXAMPLE),
        });
        finish_open(&mut phone, EXAMPLE, 3);
        assert_eq!(phone.tab_ids(), [root, phone.id(EXAMPLE)]);
        assert!(phone.views.open_tabs("").unwrap()[0].rows[0].pinned);
    }
}

#[test]
fn closing_a_pending_selection_cancels_the_restore_and_keeps_the_queue() {
    for mut phone in both_paths() {
        let view = open_first_page(&mut phone, FIXTURE);
        let root = phone.id(FIXTURE);
        let waiting = phone.later(FIXTURE, EXAMPLE, "Next item");
        phone.send(Input::SelectTab(waiting));
        phone.ack();
        let close = phone.send(Input::CloseTab(waiting));
        assert!(close.engine.contains(&EngineEffect::Retire(view)));
        assert!(phone.start(view, EXAMPLE).frame.is_none());
        finish_open(&mut phone, FIXTURE, 3);
        assert_eq!(phone.tab_ids(), [root]);
        assert_eq!(phone.showing().next.as_ref().unwrap().page.id, waiting);
        let mut phone = phone.restart();
        assert_eq!(phone.tab_ids(), [root]);
        finish_open(&mut phone, FIXTURE, 1);
        phone.send(Input::Next { expected: waiting });
        finish_open(&mut phone, EXAMPLE, 2);
        assert_eq!(phone.tab_ids(), [root, waiting]);
    }
}

#[test]
fn selecting_a_fragment_tab_can_complete_without_a_new_document() {
    let fragment = "https://canopy-spike.invalid/#section";
    for mut phone in both_paths() {
        let view = open_first_page(&mut phone, FIXTURE);
        let root = phone.id(FIXTURE);
        let waiting = phone.later(FIXTURE, fragment, "Section");
        phone.send(Input::SelectTab(waiting));
        phone.ack();
        if phone.listener {
            let flags = NavigationFlags {
                same_document: true,
                ..DRIVER_LOAD
            };
            phone.navigate(view, 2, fragment, flags);
            phone.complete(
                view,
                2,
                fragment,
                flags,
                listener::committed(101),
                listener::Entry::Push,
            );
        } else {
            phone.history_push(view, fragment);
        }
        assert_eq!(phone.here(fragment).page, waiting);
        assert_eq!(phone.tab_ids(), [root, waiting]);
        assert!(!phone.views.open_tabs("").unwrap()[0].rows[1].waiting);
    }
}

#[test]
fn without_saved_rows_resume_seeds_only_the_resting_page_pins_and_queue() {
    let mut phone = Phone::new();
    let view = open_first_page(&mut phone, FIXTURE);
    let pin = phone.id(FIXTURE);
    phone.send(Input::PageAct {
        page: pin,
        act: PageAct::Keep,
    });
    phone.tap(view, SCRIPT);
    phone.tap(view, SPA);
    let rest = phone.id(SPA);
    let queued = phone.later(SPA, EXAMPLE, "Next item");
    std::fs::write(phone._dir.path().join("tabs-v1.json"), b"{").unwrap();
    let mut phone = phone.restart();
    assert_eq!(phone.tab_ids(), [rest, pin, queued]);
    finish_open(&mut phone, SPA, 1);
    assert_eq!(phone.tab_ids(), [rest, pin, queued]);
}

#[test]
fn closing_an_inactive_sessions_resting_page_affects_its_next_landing() {
    let mut phone = Phone::new();
    open_first_page(&mut phone, FIXTURE);
    let root = phone.id(FIXTURE);
    let branch = phone.type_address(
        EXAMPLE,
        AddressScope::Branch {
            tree: TreeId(root),
            parent: None,
        },
    );
    phone.load(branch, EXAMPLE);
    let other = phone.type_address(BONSAI, AddressScope::NewTree);
    phone.load(other, BONSAI);
    phone.send(Input::CloseTab(phone.id(EXAMPLE)));
    assert_eq!(phone.here(BONSAI).view, other);
    phone.send(Input::CloseTab(phone.id(BONSAI)));
    let pending = phone.ack()[0].0;
    phone.send(Input::ViewLost(pending));
    assert_eq!(phone.tab_ids(), [root]);
    finish_open(&mut phone, FIXTURE, 2);
    assert_eq!(phone.here(FIXTURE).page, root);
}
