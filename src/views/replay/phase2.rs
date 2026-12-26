use super::*;

const A: &str = "https://example.org/a";
const A_REDIRECT: &str = "https://example.org/a-canonical";
const B: &str = "https://example.org/b";
const C: &str = "https://example.org/c";
const BAD_CERT: &str = "https://expired.badssl.invalid/";

pub(super) const DRIVER_LOAD: NavigationFlags = NavigationFlags {
    same_document: false,
    reload: false,
    history: false,
    initiated_by_page: false,
};

const DRIVER_RELOAD: NavigationFlags = NavigationFlags {
    reload: true,
    ..DRIVER_LOAD
};

const DRIVER_TRAVERSAL: NavigationFlags = NavigationFlags {
    history: true,
    ..DRIVER_LOAD
};

const PAGE_LINK: NavigationFlags = NavigationFlags {
    initiated_by_page: true,
    ..DRIVER_LOAD
};

pub(super) fn both_paths() -> [Phone; 2] {
    [Phone::new(), Phone::listening()]
}

pub(super) fn commit_page(phone: &mut Phone, view: ViewKey, at: &str, nav: u64, page: u64) {
    if phone.listener {
        phone.navigate(view, nav, at, DRIVER_LOAD);
        phone.complete(
            view,
            nav,
            at,
            DRIVER_LOAD,
            listener::committed(page),
            listener::Entry::Push,
        );
    } else {
        phone.load(view, at);
    }
}

pub(super) fn open_first_page(phone: &mut Phone, at: &str) -> ViewKey {
    let view = phone.type_address(at, AddressScope::NewTree);
    commit_page(phone, view, at, 1, 101);
    view
}

pub(super) fn follow_link(phone: &mut Phone, view: ViewKey, to: &str, nav: u64, page: u64) {
    if phone.listener {
        phone.press(view);
        phone.navigate(view, nav, to, PAGE_LINK);
        phone.complete(
            view,
            nav,
            to,
            PAGE_LINK,
            listener::committed(page),
            listener::Entry::Push,
        );
    } else {
        phone.tap(view, to);
    }
}

fn finish_reload(
    phone: &mut Phone,
    view: ViewKey,
    expected: &str,
    final_url: &str,
    nav: u64,
    page: u64,
) {
    if phone.listener {
        phone.navigate(view, nav, expected, DRIVER_RELOAD);
        if final_url != expected {
            phone.redirect(view, nav, final_url);
        }
        phone.complete(
            view,
            nav,
            final_url,
            DRIVER_RELOAD,
            listener::committed(page),
            listener::Entry::Same,
        );
    } else {
        if final_url != expected {
            phone.request(view, final_url, true);
        }
        phone.start(view, final_url);
        phone.history_replace(view, final_url);
    }
}

#[test]
fn reload_restores_same_visit_and_handles_redirect_on_both_paths() {
    for mut phone in both_paths() {
        let view = open_first_page(&mut phone, A);
        let original_id = phone.id(A);

        let update = phone.send(Input::ViewAct {
            view,
            act: ViewAct::Reload,
        });
        assert_eq!(
            issue_of(&update),
            (view, Operation::Reload { expected: url(A) }),
            "reload issues Operation::Reload for current address"
        );
        phone.ack();
        assert_eq!(phone.showing().status, Status::Loading(url(A)));

        finish_reload(&mut phone, view, A, A_REDIRECT, 2, 102);

        assert_eq!(phone.showing().status, Status::Ready);
        assert_eq!(
            phone.showing().page.as_ref().unwrap().id,
            original_id,
            "reload keeps the same visit id"
        );
        assert_eq!(
            phone.showing().address,
            Some(url(A_REDIRECT)),
            "redirected reload updates address"
        );
        assert_eq!(
            phone.rows().pages.len(),
            1,
            "reload must not create a duplicate visit row"
        );
    }
}

#[test]
fn reload_on_failed_screen_delegates_to_retry_on_both_paths() {
    for mut phone in both_paths() {
        let view = open_first_page(&mut phone, A);
        phone.send(Input::Address {
            text: NO_HOST.into(),
            scope: AddressScope::ThisTree,
        });
        phone.ack();
        if phone.listener {
            phone.navigate(view, 2, NO_HOST, DRIVER_LOAD);
            phone.complete(
                view,
                2,
                NO_HOST,
                DRIVER_LOAD,
                NavigationEnd::ErrorPage {
                    page: Some(102),
                    reason: Some(FailureReason::HostNotFound),
                },
                listener::Entry::Push,
            );
        } else {
            phone.start(view, NO_HOST);
            phone.fail_with(view, NO_HOST, FailureReason::HostNotFound);
            phone.history_push(view, NO_HOST);
        }
        assert_eq!(
            phone.showing().status,
            Status::Failed(Failure {
                url: url(NO_HOST),
                reason: FailureReason::HostNotFound,
            })
        );

        let update = phone.send(Input::ViewAct {
            view,
            act: ViewAct::Reload,
        });
        assert_eq!(
            issue_of(&update),
            (view, Operation::LoadUrl(url(NO_HOST))),
            "reload on a failed screen delegates to retry"
        );
        phone.ack();
        commit_page(&mut phone, view, NO_HOST, 3, 103);
        assert_eq!(phone.showing().status, Status::Ready);
        assert_eq!(phone.showing().page.as_ref().unwrap().url, url(NO_HOST));
    }
}

#[test]
fn stop_before_start_abandons_pending_load_and_ignores_racing_start_on_both_paths() {
    for mut phone in both_paths() {
        let view = open_first_page(&mut phone, A);
        let page_a = phone.id(A);

        phone.send(Input::Address {
            text: B.into(),
            scope: AddressScope::ThisTree,
        });
        phone.ack();
        assert_eq!(phone.showing().status, Status::Loading(url(B)));

        let stopped = phone.send(Input::ViewAct {
            view,
            act: ViewAct::Stop,
        });
        assert_eq!(stopped.engine, [EngineEffect::Stop(view)]);
        assert_eq!(phone.showing().status, Status::Ready);
        assert_eq!(phone.showing().page.as_ref().unwrap().id, page_a);

        let queued = phone.later(A, C, "Read later");
        assert_eq!(phone.showing().next.as_ref().unwrap().page.id, queued);

        if phone.listener {
            phone.navigate(view, 2, B, DRIVER_LOAD);
            phone.complete(
                view,
                2,
                B,
                DRIVER_LOAD,
                listener::committed(102),
                listener::Entry::Push,
            );
        } else {
            phone.load(view, B);
        }
        assert_eq!(
            phone.showing().page.as_ref().unwrap().id,
            page_a,
            "racing start after stop must not commit a new visit"
        );
        assert_eq!(
            phone.showing().document,
            None,
            "racing document becomes Foreign"
        );
        assert!(
            phone.rows().pages.iter().all(|(u, ..)| u != B),
            "stopped load writes no visit row"
        );
    }
}

#[test]
fn stop_in_flight_listener_navigation_drops_completion() {
    let mut phone = Phone::listening();
    let view = open_first_page(&mut phone, A);
    let page_a = phone.id(A);

    phone.send(Input::Address {
        text: B.into(),
        scope: AddressScope::ThisTree,
    });
    phone.ack();
    phone.navigate(view, 2, B, DRIVER_LOAD);

    let stopped = phone.send(Input::ViewAct {
        view,
        act: ViewAct::Stop,
    });
    assert_eq!(stopped.engine, [EngineEffect::Stop(view)]);
    assert_eq!(phone.showing().status, Status::Ready);

    phone.complete(
        view,
        2,
        B,
        DRIVER_LOAD,
        NavigationEnd::ErrorPage {
            page: Some(102),
            reason: Some(FailureReason::TimedOut),
        },
        listener::Entry::Push,
    );
    assert_eq!(phone.showing().status, Status::Ready);
    assert_eq!(phone.showing().page.as_ref().unwrap().id, page_a);
    assert!(phone.rows().pages.iter().all(|(u, ..)| u != B));
}

#[test]
fn stop_on_new_trees_first_load_retires_empty_view_and_reopens_previous_page_on_both_paths() {
    for mut phone in both_paths() {
        let first = open_first_page(&mut phone, A);
        let page_a = phone.id(A);

        let second = phone.type_address(B, AddressScope::NewTree);
        assert_ne!(second, first);
        assert_eq!(phone.showing().status, Status::Loading(url(B)));
        if phone.listener {
            phone.navigate(second, 2, B, DRIVER_LOAD);
        }

        let stopped = phone.send(Input::ViewAct {
            view: second,
            act: ViewAct::Stop,
        });
        assert!(
            stopped.engine.contains(&EngineEffect::Retire(second)),
            "empty first view is retired on stop: {:?}",
            stopped.engine
        );
        assert!(
            stopped.engine.contains(&EngineEffect::Show(first)),
            "previous warm view is shown again: {:?}",
            stopped.engine
        );
        assert_eq!(phone.showing().view, first);
        assert_eq!(phone.showing().page.as_ref().unwrap().id, page_a);
        assert_eq!(phone.showing().status, Status::Ready);
    }
}

#[test]
fn forward_traverses_bound_slot_falls_back_to_load_and_ignores_stale_target_on_both_paths() {
    for mut phone in both_paths() {
        let view = open_first_page(&mut phone, A);
        follow_link(&mut phone, view, B, 2, 102);
        let page_b = phone.id(B);
        assert_eq!(phone.tab_ids(), [page_b]);

        let back = phone.back();
        assert!(matches!(
            issue_of(&back).1,
            Operation::Traverse { index: 0, .. }
        ));
        phone.ack();
        if phone.listener {
            phone.navigate(view, 3, A, DRIVER_TRAVERSAL);
            phone.complete(
                view,
                3,
                A,
                DRIVER_TRAVERSAL,
                listener::committed(103),
                listener::Entry::At(0),
            );
        } else {
            phone.start(view, A);
            phone.history_go_to(view, 0);
        }
        assert_eq!(
            phone.showing().forward.as_ref().map(|badge| badge.id),
            Some(page_b),
            "showing.forward exposes the child we stepped back from"
        );

        assert_eq!(phone.tab_ids(), [phone.id(A)]);
        let forward = phone.send(Input::ViewAct {
            view,
            act: ViewAct::Forward { to: page_b },
        });
        assert!(
            matches!(issue_of(&forward).1, Operation::Traverse { index: 1, .. }),
            "bound later slot uses engine traversal: {:?}",
            forward.engine
        );
        let double_tap = phone.send(Input::ViewAct {
            view,
            act: ViewAct::Forward { to: page_b },
        });
        assert!(
            double_tap.engine.is_empty(),
            "double-tapped forward while pending is ignored"
        );
        phone.ack();
        if phone.listener {
            phone.navigate(view, 4, B, DRIVER_TRAVERSAL);
            phone.complete(
                view,
                4,
                B,
                DRIVER_TRAVERSAL,
                listener::committed(104),
                listener::Entry::At(1),
            );
        } else {
            phone.start(view, B);
            phone.history_go_to(view, 1);
        }
        assert_eq!(phone.showing().page.as_ref().unwrap().id, page_b);
        assert_eq!(phone.showing().forward, None);
        assert_eq!(phone.tab_ids(), [page_b]);

        let stale = phone.send(Input::ViewAct {
            view,
            act: ViewAct::Forward { to: page_b },
        });
        assert!(stale.engine.is_empty(), "stale forward target is a no-op");

        let back_again = phone.back();
        assert!(matches!(
            issue_of(&back_again).1,
            Operation::Traverse { index: 0, .. }
        ));
        phone.ack();
        if phone.listener {
            phone.navigate(view, 5, A, DRIVER_TRAVERSAL);
            phone.complete(
                view,
                5,
                A,
                DRIVER_TRAVERSAL,
                listener::committed(105),
                listener::Entry::At(0),
            );
        } else {
            phone.start(view, A);
            phone.history_go_to(view, 0);
        }

        let restarted = phone.restart();
        let mut phone = restarted;
        let restored_view = phone.ack()[0].0;
        commit_page(&mut phone, restored_view, A, 1, 201);
        assert_eq!(
            phone.showing().forward.as_ref().map(|badge| badge.id),
            Some(page_b),
            "forward target survives restart even without engine back-forward slots"
        );
        let fallback = phone.send(Input::ViewAct {
            view: restored_view,
            act: ViewAct::Forward { to: page_b },
        });
        assert_eq!(
            issue_of(&fallback),
            (restored_view, Operation::LoadUrl(url(B))),
            "without a bound later slot, forward falls back to restore LoadUrl"
        );
        phone.ack();
        commit_page(&mut phone, restored_view, B, 2, 202);
        assert_eq!(phone.tab_ids(), [page_b]);
    }
}

#[test]
fn set_bookmark_toggles_idempotently_and_updates_frame_on_both_paths() {
    for mut phone in both_paths() {
        let view = open_first_page(&mut phone, A);
        assert!(!phone.showing().bookmarked);

        phone.send(Input::ViewAct {
            view,
            act: ViewAct::SetBookmark { on: true },
        });
        assert!(phone.showing().bookmarked);

        let duplicate = phone.send(Input::ViewAct {
            view,
            act: ViewAct::SetBookmark { on: true },
        });
        assert_eq!(
            duplicate.frame, None,
            "setting bookmark true twice is a no-op"
        );
        assert!(phone.showing().bookmarked);

        phone.send(Input::ViewAct {
            view,
            act: ViewAct::SetBookmark { on: false },
        });
        assert!(!phone.showing().bookmarked);

        let duplicate_off = phone.send(Input::ViewAct {
            view,
            act: ViewAct::SetBookmark { on: false },
        });
        assert_eq!(
            duplicate_off.frame, None,
            "setting bookmark false twice is a no-op"
        );
    }
}

#[test]
fn desktop_site_configures_before_reload_and_reapplies_after_retirement_on_both_paths() {
    for mut phone in both_paths() {
        phone.send(Input::LiveLimit(1));
        let first = open_first_page(&mut phone, A);
        let page_a = phone.id(A);
        assert!(!phone.showing().desktop);

        let toggled = phone.send(Input::ViewAct {
            view: first,
            act: ViewAct::DesktopSite { on: true },
        });
        assert_eq!(toggled.engine.len(), 2);
        assert_eq!(
            toggled.engine[0],
            EngineEffect::Configure {
                view: first,
                desktop: true,
            }
        );
        assert!(matches!(
            &toggled.engine[1],
            EngineEffect::Issue {
                view,
                operation: Operation::Reload { expected },
                ..
            } if *view == first && *expected == url(A)
        ));
        assert!(phone.showing().desktop);

        phone.ack();
        finish_reload(&mut phone, first, A, A, 2, 102);
        assert_eq!(
            phone.rows().pages.len(),
            1,
            "desktop reload writes no duplicate row"
        );

        let second = phone.type_address(B, AddressScope::NewTree);
        commit_page(&mut phone, second, B, 3, 103);
        assert!(!phone.showing().desktop, "new tree starts with mobile site");

        let reopened = phone.send(Input::OpenPage(page_a));
        let configure_pos = reopened
            .engine
            .iter()
            .position(|effect| matches!(effect, EngineEffect::Configure { desktop: true, .. }))
            .expect("reopening retired desktop tree re-emits Configure(true)");
        let issue_pos = reopened
            .engine
            .iter()
            .position(|effect| matches!(effect, EngineEffect::Issue { .. }))
            .expect("reopening retired tree issues LoadUrl");
        assert!(
            configure_pos < issue_pos,
            "Configure must precede Issue on reopen: {:?}",
            reopened.engine
        );
        assert!(phone.showing().desktop);
    }
}

#[test]
fn theme_persists_across_restart_and_appears_on_start_screen() {
    let mut phone = Phone::new();
    assert_eq!(phone.frame.as_ref().unwrap().theme, ThemeMode::Dark);
    assert_eq!(phone.frame.as_ref().unwrap().showing, None);

    let updated = phone.send(Input::Theme(ThemeMode::Light));
    assert_eq!(updated.frame.as_ref().unwrap().theme, ThemeMode::Light);
    assert_eq!(updated.frame.as_ref().unwrap().showing, None);

    let phone = phone.restart();
    assert_eq!(phone.frame.as_ref().unwrap().theme, ThemeMode::Light);
    assert_eq!(phone.frame.as_ref().unwrap().showing, None);
}

#[test]
fn dns_failure_carries_host_not_found_and_listener_accepts_error_before_or_after_completion() {
    for mut phone in both_paths() {
        let view = open_first_page(&mut phone, A);
        phone.send(Input::Address {
            text: NO_HOST.into(),
            scope: AddressScope::ThisTree,
        });
        phone.ack();

        if phone.listener {
            phone.navigate(view, 2, NO_HOST, DRIVER_LOAD);
            phone.fail_with(view, NO_HOST, FailureReason::HostNotFound);
            phone.complete(
                view,
                2,
                NO_HOST,
                DRIVER_LOAD,
                NavigationEnd::ErrorPage {
                    page: Some(102),
                    reason: None,
                },
                listener::Entry::Push,
            );
        } else {
            phone.start(view, NO_HOST);
            phone.fail_with(view, NO_HOST, FailureReason::HostNotFound);
            phone.history_push(view, NO_HOST);
        }
        assert_eq!(
            phone.showing().status,
            Status::Failed(Failure {
                url: url(NO_HOST),
                reason: FailureReason::HostNotFound,
            })
        );
    }

    let mut phone = Phone::listening();
    let view = open_first_page(&mut phone, A);
    phone.send(Input::Address {
        text: NO_HOST.into(),
        scope: AddressScope::ThisTree,
    });
    phone.ack();
    phone.navigate(view, 2, NO_HOST, DRIVER_LOAD);
    phone.complete(
        view,
        2,
        NO_HOST,
        DRIVER_LOAD,
        NavigationEnd::ErrorPage {
            page: Some(102),
            reason: None,
        },
        listener::Entry::Push,
    );
    assert_eq!(
        phone.showing().status,
        Status::Failed(Failure {
            url: url(NO_HOST),
            reason: FailureReason::Unknown,
        })
    );
    phone.fail_with(view, NO_HOST, FailureReason::HostNotFound);
    assert_eq!(
        phone.showing().status,
        Status::Failed(Failure {
            url: url(NO_HOST),
            reason: FailureReason::HostNotFound,
        })
    );
}

#[test]
fn refused_certificate_enters_unreached_keeps_reason_and_dismisses_back_to_page_on_both_paths() {
    for mut phone in both_paths() {
        let view = open_first_page(&mut phone, A);
        let page_a = phone.id(A);

        phone.send(Input::Address {
            text: BAD_CERT.into(),
            scope: AddressScope::ThisTree,
        });
        phone.ack();
        if phone.listener {
            phone.navigate(view, 2, BAD_CERT, DRIVER_LOAD);
            phone.fail_with(
                view,
                BAD_CERT,
                FailureReason::Certificate(CertificateProblem::Expired),
            );
            phone.fail_with(view, BAD_CERT, FailureReason::CannotConnect);
            phone.complete(
                view,
                2,
                BAD_CERT,
                DRIVER_LOAD,
                NavigationEnd::NotCommitted,
                listener::Entry::Same,
            );
        } else {
            phone.fail_with(
                view,
                BAD_CERT,
                FailureReason::Certificate(CertificateProblem::Expired),
            );
            phone.fail_with(view, BAD_CERT, FailureReason::CannotConnect);
        }

        assert_eq!(
            phone.showing().status,
            Status::Failed(Failure {
                url: url(BAD_CERT),
                reason: FailureReason::Certificate(CertificateProblem::Expired),
            }),
            "generic network error must not overwrite certificate reason"
        );
        assert_eq!(phone.showing().page.as_ref().unwrap().id, page_a);
        assert_eq!(phone.showing().address, None);

        let retried = phone.send(Input::Retry {
            view,
            url: url(BAD_CERT),
        });
        assert_eq!(
            issue_of(&retried),
            (view, Operation::LoadUrl(url(BAD_CERT)))
        );
        phone.ack();
        if phone.listener {
            phone.navigate(view, 3, BAD_CERT, DRIVER_LOAD);
            phone.fail_with(
                view,
                BAD_CERT,
                FailureReason::Certificate(CertificateProblem::Expired),
            );
            phone.complete(
                view,
                3,
                BAD_CERT,
                DRIVER_LOAD,
                NavigationEnd::NotCommitted,
                listener::Entry::Same,
            );
        } else {
            phone.fail_with(
                view,
                BAD_CERT,
                FailureReason::Certificate(CertificateProblem::Expired),
            );
        }
        assert_eq!(
            phone.showing().status,
            Status::Failed(Failure {
                url: url(BAD_CERT),
                reason: FailureReason::Certificate(CertificateProblem::Expired),
            })
        );

        let back = phone.back();
        assert!(
            back.engine.is_empty(),
            "dismissing Unreached does not traverse engine"
        );
        assert!(
            back.chrome.is_empty(),
            "dismissing Unreached stays on the page underneath"
        );
        assert_eq!(phone.showing().status, Status::Ready);
        assert_eq!(phone.showing().page.as_ref().unwrap().id, page_a);
        assert_eq!(phone.showing().address, Some(url(A)));
    }
}

#[test]
fn incoming_plants_new_tree_emits_enter_page_and_rejects_non_web_urls_on_both_paths() {
    for mut phone in both_paths() {
        let first = open_first_page(&mut phone, A);
        let page_a = phone.id(A);

        let update = phone.send(Input::Incoming(url(B)));
        let [EngineEffect::Mount(second), EngineEffect::Issue {
            view,
            operation: Operation::LoadUrl(load_url),
            ..
        }, EngineEffect::Show(shown)] = &update.engine[..]
        else {
            panic!("expected mount, issue, show: {:?}", update.engine);
        };
        assert_ne!(*second, first);
        assert_eq!((*view, load_url, *shown), (*second, &url(B), *second));
        assert_eq!(update.chrome, [ChromeEffect::EnterPage]);

        phone.ack();
        commit_page(&mut phone, *second, B, 2, 102);

        let trees = phone.views.trees().unwrap();
        assert_eq!(trees.len(), 2, "incoming link plants a separate tree");
        assert_eq!(phone.showing().page.as_ref().unwrap().url, url(B));
        assert_ne!(phone.showing().page.as_ref().unwrap().id, page_a);

        for rejected in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "mailto:hello@example.org",
            "about:blank",
        ] {
            let err = phone
                .views
                .send(Input::Incoming(Url::parse(rejected).unwrap()))
                .unwrap_err();
            assert!(
                matches!(err, Error::Input(_)),
                "incoming must reject non-web url {rejected}: {err}"
            );
        }
    }
}

#[test]
fn address_emits_enter_page_only_after_valid_parse_on_both_paths() {
    for mut phone in both_paths() {
        let new_tree = phone.send(Input::Address {
            text: A.into(),
            scope: AddressScope::NewTree,
        });
        assert_eq!(new_tree.chrome, [ChromeEffect::EnterPage]);
        let view = phone.ack()[0].0;
        commit_page(&mut phone, view, A, 1, 101);

        let child = phone.send(Input::Address {
            text: B.into(),
            scope: AddressScope::ThisTree,
        });
        assert_eq!(child.chrome, [ChromeEffect::EnterPage]);
        phone.ack();
        commit_page(&mut phone, view, B, 2, 102);

        let invalid = phone.views.send(Input::Address {
            text: "javascript:alert(1)".into(),
            scope: AddressScope::ThisTree,
        });
        assert!(matches!(invalid, Err(Error::Input(_))));
    }
}

#[test]
fn page_asked_follows_child_for_active_document_and_ignores_stale_or_hidden_views_on_both_paths() {
    for mut phone in both_paths() {
        open_first_page(&mut phone, A);
        let first_doc = phone
            .showing()
            .document
            .expect("active document on first view");

        let second = phone.type_address(B, AddressScope::NewTree);
        commit_page(&mut phone, second, B, 2, 102);
        let second_doc = phone
            .showing()
            .document
            .expect("active document on second view");

        let from_hidden = phone.send(Input::PageAsked {
            from: first_doc,
            url: url(C),
        });
        assert!(
            from_hidden.engine.is_empty(),
            "hidden view must not trigger PageAsked: {:?}",
            from_hidden.engine
        );
        assert_eq!(phone.showing().view, second);

        let asked = phone.send(Input::PageAsked {
            from: second_doc,
            url: url(C),
        });
        assert_eq!(issue_of(&asked), (second, Operation::LoadUrl(url(C))));
        phone.ack();
        commit_page(&mut phone, second, C, 3, 103);

        let stale = phone.send(Input::PageAsked {
            from: second_doc,
            url: url("https://example.org/stale"),
        });
        assert!(
            stale.engine.is_empty(),
            "stale generation must not trigger PageAsked: {:?}",
            stale.engine
        );
        assert_eq!(phone.showing().page.as_ref().unwrap().url, url(C));

        let page_b = phone.id(B);
        let page_c = phone.id(C);
        let forest = phone.views.forest().unwrap();
        assert_eq!(
            forest.visit(page_c).unwrap().parent,
            Some(page_b),
            "PageAsked commits as a child of the active page"
        );
    }
}

#[test]
fn saved_download_records_once_and_ignores_deleted_visit() {
    let mut phone = Phone::new();
    open_first_page(&mut phone, A);
    let page_a = phone.id(A);
    let file = SavedFile {
        path: std::path::PathBuf::from("/storage/emulated/0/Download/paper.pdf"),
        size: 12_345,
        source: Some(url("https://example.org/files/paper.pdf")),
    };

    phone.send(Input::Saved {
        page: page_a,
        file: file.clone(),
    });
    let downloads = phone.views.browser.downloads().unwrap();
    assert_eq!(downloads.len(), 1);
    assert_eq!(downloads[0].visit, page_a);
    assert_eq!(downloads[0].path, file.path);
    assert_eq!(downloads[0].size, file.size);
    assert_eq!(downloads[0].source, file.source);

    phone.send(Input::Saved {
        page: page_a,
        file: file.clone(),
    });
    assert_eq!(
        phone.views.browser.downloads().unwrap().len(),
        1,
        "duplicate Saved for the same visit and path is idempotent"
    );

    phone.send(Input::PageAct {
        page: page_a,
        act: PageAct::Delete,
    });
    let after_delete = phone
        .views
        .send(Input::Saved {
            page: page_a,
            file: SavedFile {
                path: std::path::PathBuf::from("/storage/emulated/0/Download/after-delete.pdf"),
                size: 99,
                source: None,
            },
        })
        .expect("Saved for a deleted visit returns Ok");
    assert!(after_delete.engine.is_empty());
    assert!(after_delete.chrome.is_empty());
    assert!(
        phone
            .views
            .browser
            .downloads()
            .unwrap()
            .iter()
            .all(|d| d.path.to_str() != Some("/storage/emulated/0/Download/after-delete.pdf")),
        "deleted visit must not record a download row"
    );
}

#[test]
fn views_downloads_lists_newest_first_checks_disk_and_removes_records() {
    let dir = tempfile::tempdir().unwrap();
    let existing = dir.path().join("notes.pdf");
    std::fs::write(&existing, b"hello").unwrap();
    let missing = dir.path().join("gone.txt");

    let mut phone = Phone::new();
    open_first_page(&mut phone, A);
    let page_a = phone.id(A);

    let first_rev = phone.frame.as_ref().unwrap().revision;
    phone.send(Input::Saved {
        page: page_a,
        file: SavedFile {
            path: missing.clone(),
            size: 12,
            source: Some(url("https://example.org/gone.txt")),
        },
    });
    let after_first_rev = phone.frame.as_ref().unwrap().revision;
    assert!(after_first_rev > first_rev);

    phone.send(Input::Saved {
        page: page_a,
        file: SavedFile {
            path: existing.clone(),
            size: 5,
            source: Some(url("https://example.org/notes.pdf")),
        },
    });

    let listed = phone.views.downloads().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].filename, "notes.pdf");
    assert_eq!(listed[0].path, existing);
    assert_eq!(listed[0].size, 5);
    assert!(listed[0].file_exists);
    assert_eq!(listed[1].filename, "gone.txt");
    assert_eq!(listed[1].path, missing);
    assert!(!listed[1].file_exists);

    let before_remove_rev = phone.frame.as_ref().unwrap().revision;
    phone.send(Input::RemoveDownload(listed[1].id));
    let after_remove_rev = phone.frame.as_ref().unwrap().revision;
    assert!(after_remove_rev > before_remove_rev);

    let remaining = phone.views.downloads().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, listed[0].id);
    assert!(existing.is_file());
}

#[test]
fn offer_image_opens_child_or_new_tree_ignores_later_and_gates_on_active_document() {
    const IMG: &str = "https://example.org/image.png";
    const IMG2: &str = "https://example.org/image2.png";

    for mut phone in both_paths() {
        let first = open_first_page(&mut phone, A);
        let page_a = phone.id(A);
        let first_doc = phone
            .showing()
            .document
            .expect("active document on first view");

        let offered = phone.send(Input::OfferImage {
            from: first_doc,
            src: url(IMG),
        });
        let [ChromeEffect::ImageSheet(offer)] = &offered.chrome[..] else {
            panic!("expected ImageSheet: {:?}", offered.chrome);
        };
        assert_eq!(offer.page, page_a);
        assert_eq!(offer.url, url(IMG));

        let later = phone.send(Input::ChooseLink {
            offer: offer.id,
            choice: LinkChoice::Later,
        });
        assert!(later.engine.is_empty());
        assert!(
            later.chrome.is_empty(),
            "Later on image offer must not queue or emit LaterRefused: {:?}",
            later.chrome
        );
        assert_eq!(phone.showing().next, None);

        let offered = phone.send(Input::OfferImage {
            from: first_doc,
            src: url(IMG),
        });
        let [ChromeEffect::ImageSheet(offer)] = &offered.chrome[..] else {
            panic!("expected ImageSheet: {:?}", offered.chrome);
        };
        let open_child = phone.send(Input::ChooseLink {
            offer: offer.id,
            choice: LinkChoice::Open,
        });
        assert_eq!(issue_of(&open_child), (first, Operation::LoadUrl(url(IMG))));
        phone.ack();
        commit_page(&mut phone, first, IMG, 2, 102);
        let page_img = phone.id(IMG);
        assert_eq!(
            phone
                .views
                .forest()
                .unwrap()
                .visit(page_img)
                .unwrap()
                .parent,
            Some(page_a),
            "ChooseLink::Open on ImageOffer commits as child"
        );

        let stale = phone.send(Input::OfferImage {
            from: first_doc,
            src: url(IMG2),
        });
        assert!(
            stale.chrome.is_empty(),
            "stale generation must not emit ImageSheet"
        );

        let img_doc = phone
            .showing()
            .document
            .expect("active document on committed image page");
        let offered = phone.send(Input::OfferImage {
            from: img_doc,
            src: url(IMG2),
        });
        let [ChromeEffect::ImageSheet(offer)] = &offered.chrome[..] else {
            panic!("expected ImageSheet: {:?}", offered.chrome);
        };
        let open_tree = phone.send(Input::ChooseLink {
            offer: offer.id,
            choice: LinkChoice::NewTree,
        });
        let [EngineEffect::Mount(second), EngineEffect::Issue {
            view,
            operation: Operation::LoadUrl(load_url),
            ..
        }, EngineEffect::Show(shown)] = &open_tree.engine[..]
        else {
            panic!("expected mount, issue, show: {:?}", open_tree.engine);
        };
        assert_ne!(*second, first);
        assert_eq!((*view, load_url, *shown), (*second, &url(IMG2), *second));
        phone.ack();
        commit_page(&mut phone, *second, IMG2, 3, 103);
        assert_eq!(phone.views.trees().unwrap().len(), 2);

        let hidden = phone.send(Input::OfferImage {
            from: img_doc,
            src: url(B),
        });
        assert!(
            hidden.chrome.is_empty(),
            "hidden view must not emit ImageSheet"
        );
    }
}

#[test]
fn start_and_tree_switcher_keep_twenty_destinations_separate_on_both_paths() {
    for mut phone in both_paths() {
        for i in 0..20 {
            let at = format!("https://example.org/tree-{i}");
            let key = phone.type_address(&at, AddressScope::NewTree);
            commit_page(&mut phone, key, &at, i + 1, i + 101);
        }
        let tree = phone.showing().tree.as_ref().unwrap().id;
        let scope = AddressScope::Branch { tree, parent: None };
        let row = phone
            .views
            .omnibox(OmniboxQuery {
                text: B.into(),
                scope: scope.clone(),
            })
            .unwrap();
        let pick = row.default_pick.unwrap();
        assert_eq!(pick, OmniboxPick::Navigate { url: url(B), scope });
        phone.send(Input::Pick(pick));
        let key = phone.ack()[0].0;
        commit_page(&mut phone, key, B, 21, 121);
        let results = phone.views.outline(None, "tree-19").unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].tree, tree);
        assert_eq!(phone.views.trees().unwrap().len(), 20);
        assert_eq!(phone.frame.as_ref().unwrap().open_trees, 20);
        assert_eq!(phone.showing().pages, 2);
        let recent = phone.views.start().unwrap().recent;
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[0].id, results[0].page.id);
        assert_eq!(recent[1].url, url("https://example.org/tree-18"));
        assert!(phone.back().chrome.contains(&ChromeEffect::AtTreeStart));
    }
}
