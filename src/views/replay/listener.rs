//! Navigation listener events replayed against a real `Browser`.
//!
//! The phone cases follow `.cache/android-build/navlistener-logs/phone-*.log` (WebView 158):
//! their order, addresses, `Navigation` and `Page` numbers and times. The other cases are the
//! sequences the classic callbacks cannot settle, in the order the listener reports them.

use super::*;

const A: &str = "https://example.org/a";
const B: &str = "https://example.org/b";
const C: &str = "https://example.org/c";
const BONSAI_HISTORY_MOBILE: &str = "https://en.m.wikipedia.org/wiki/Bonsai#History";
const BONSAI_HISTORY: &str = "https://en.wikipedia.org/wiki/Bonsai#History";
const BONSAI_EMPTY_FRAGMENT: &str = "https://en.wikipedia.org/wiki/Bonsai#";

const TYPED: NavigationFlags = NavigationFlags {
    same_document: false,
    reload: false,
    history: false,
    initiated_by_page: false,
};
const LINK: NavigationFlags = NavigationFlags {
    initiated_by_page: true,
    ..TYPED
};
const TRAVERSAL: NavigationFlags = NavigationFlags {
    history: true,
    ..TYPED
};
const PAGE_TRAVERSAL: NavigationFlags = NavigationFlags {
    history: true,
    initiated_by_page: true,
    ..TYPED
};
const PAGE_RELOAD: NavigationFlags = NavigationFlags {
    reload: true,
    initiated_by_page: true,
    ..TYPED
};
const IN_PAGE: NavigationFlags = NavigationFlags {
    same_document: true,
    initiated_by_page: true,
    ..TYPED
};
const IN_PAGE_TRAVERSAL: NavigationFlags = NavigationFlags {
    same_document: true,
    history: true,
    ..TYPED
};

/// Where the committed entry sits in the engine's list.
pub(super) enum Entry {
    /// After the current one, which drops the entries after it.
    Push,
    /// At the index a traversal went to.
    At(usize),
    /// In place of the current one.
    Same,
}

pub(super) fn committed(page: u64) -> NavigationEnd {
    NavigationEnd::Committed { page: Some(page) }
}

fn error_page(page: u64) -> NavigationEnd {
    NavigationEnd::ErrorPage {
        page: Some(page),
        reason: None,
    }
}

impl Phone {
    pub(super) fn listening() -> Self {
        let mut phone = Self::new();
        phone.listener = true;
        phone
    }

    pub(super) fn navigate(
        &mut self,
        view: ViewKey,
        navigation: u64,
        to: &str,
        flags: NavigationFlags,
    ) {
        let url = url(to);
        self.observe(
            view,
            Observation::NavigationStarted {
                navigation,
                url,
                flags,
            },
        );
    }

    pub(super) fn redirect(&mut self, view: ViewKey, navigation: u64, to: &str) {
        let url = url(to);
        self.observe(view, Observation::NavigationRedirected { navigation, url });
    }

    /// The engine's list moves for a committed end, then the host reads it.
    pub(super) fn complete(
        &mut self,
        view: ViewKey,
        navigation: u64,
        at: &str,
        flags: NavigationFlags,
        end: NavigationEnd,
        entry: Entry,
    ) -> Update {
        let at = url(at);
        if end != NavigationEnd::NotCommitted {
            let (entries, index) = self.lists.get_mut(&view).expect("a mounted view");
            match entry {
                Entry::Push => {
                    if !entries.is_empty() {
                        entries.truncate(*index + 1);
                    }
                    entries.push(at.clone());
                    *index = entries.len() - 1;
                }
                Entry::At(to) => *index = to,
                Entry::Same => entries[*index] = at.clone(),
            }
        }
        let history = self.history(view);
        self.observe(
            view,
            Observation::NavigationCompleted {
                navigation,
                url: at,
                flags,
                end,
                history,
            },
        )
    }

    /// A navigation that starts and commits a new entry at `at`.
    fn listener_load(
        &mut self,
        view: ViewKey,
        navigation: u64,
        at: &str,
        flags: NavigationFlags,
        page: u64,
    ) {
        self.navigate(view, navigation, at, flags);
        self.complete(view, navigation, at, flags, committed(page), Entry::Push);
    }
}

#[test]
fn the_phone_session_records_one_page_per_committed_navigation() {
    let mut phone = Phone::listening();

    // phone-wiki.log: a mobile address that redirects to the desktop one.
    let view = phone.type_address(BONSAI_MOBILE, AddressScope::NewTree);
    phone.at(4_990).navigate(view, 1, BONSAI_MOBILE, TYPED);
    phone.at(5_191).redirect(view, 1, BONSAI);
    assert_eq!(phone.showing().status, Status::Loading(url(BONSAI)));
    phone
        .at(5_259)
        .complete(view, 1, BONSAI, TYPED, committed(2), Entry::Push);
    phone.at(5_265).title(view, BONSAI, "Bonsai - Wikipedia");
    phone.at(5_557).finish(view, BONSAI);
    let bonsai = rows(
        &[page(BONSAI, None, "Bonsai - Wikipedia", true)],
        &[event(BONSAI, None, "new")],
        &[tree(BONSAI, BONSAI, "tab")],
        Some(BONSAI),
    );
    assert_eq!(phone.rows(), bonsai);
    assert_eq!(phone.showing().status, Status::Ready);

    // phone-dns.log: the error page commits on the navigation itself and writes nothing.
    assert_eq!(phone.type_address(NO_HOST, AddressScope::ThisTree), view);
    phone.at(27_802).navigate(view, 3, NO_HOST, TYPED);
    phone
        .at(27_848)
        .complete(view, 3, NO_HOST, TYPED, error_page(4), Entry::Push);
    phone
        .at(27_851)
        .title(view, NO_HOST, "Web page not available");
    assert_eq!(phone.rows(), bonsai);
    assert_eq!(phone.showing().status, failed(NO_HOST));
    assert_eq!(phone.showing().document, None);
    assert_eq!(phone.showing().page.as_ref().unwrap().id, phone.id(BONSAI));

    // phone-superseded.log: the slow load completes without a commit before the next starts.
    phone.type_address(SLOW, AddressScope::ThisTree);
    phone.at(36_230).navigate(view, 5, SLOW, TYPED);
    assert_eq!(phone.showing().status, Status::Loading(url(SLOW)));
    phone
        .at(39_308)
        .type_address(EXAMPLE, AddressScope::ThisTree);
    phone.at(39_361).complete(
        view,
        5,
        SLOW,
        TYPED,
        NavigationEnd::NotCommitted,
        Entry::Same,
    );
    assert_eq!(phone.showing().status, Status::Loading(url(EXAMPLE)));
    phone.at(39_364).navigate(view, 6, EXAMPLE, TYPED);
    phone
        .at(39_460)
        .complete(view, 6, EXAMPLE, TYPED, committed(7), Entry::Push);
    phone.at(39_468).title(view, EXAMPLE, "Example Domain");
    let example = rows(
        &[
            page(BONSAI, None, "Bonsai - Wikipedia", true),
            page(EXAMPLE, Some(BONSAI), "Example Domain", true),
        ],
        &[
            event(BONSAI, None, "new"),
            event(EXAMPLE, Some(BONSAI), "new"),
        ],
        &[tree(BONSAI, EXAMPLE, "tab")],
        Some(EXAMPLE),
    );
    assert_eq!(phone.rows(), example);
    assert_eq!(phone.showing().status, Status::Ready);

    // phone-back.log: the probe's own goBack, which Canopy did not issue, to the error entry.
    phone.at(48_118).navigate(view, 8, NO_HOST, TRAVERSAL);
    phone
        .at(48_148)
        .complete(view, 8, NO_HOST, TRAVERSAL, error_page(9), Entry::At(1));
    assert_eq!(phone.rows(), example);
    assert_eq!(phone.showing().status, failed(NO_HOST));

    // phone-fragment.log: typed over the error page, so a child of the page under it. Then
    // the page moves between two fragments of its own document, page 11, with no tap.
    phone.type_address(BONSAI_HISTORY_MOBILE, AddressScope::ThisTree);
    phone
        .at(56_476)
        .navigate(view, 10, BONSAI_HISTORY_MOBILE, TYPED);
    phone.at(56_477).redirect(view, 10, BONSAI_HISTORY);
    phone
        .at(56_489)
        .complete(view, 10, BONSAI_HISTORY, TYPED, committed(11), Entry::Push);
    phone
        .at(56_490)
        .title(view, BONSAI_HISTORY, "Bonsai - Wikipedia");
    let document = phone.here(BONSAI_HISTORY);
    phone
        .at(56_811)
        .navigate(view, 12, BONSAI_EMPTY_FRAGMENT, IN_PAGE);
    phone.at(56_812).complete(
        view,
        12,
        BONSAI_EMPTY_FRAGMENT,
        IN_PAGE,
        committed(11),
        Entry::Push,
    );
    phone.at(56_812).navigate(view, 13, BONSAI_HISTORY, IN_PAGE);
    phone.at(56_813).complete(
        view,
        13,
        BONSAI_HISTORY,
        IN_PAGE,
        committed(11),
        Entry::Push,
    );

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(BONSAI, None, "Bonsai - Wikipedia", true),
                page(EXAMPLE, Some(BONSAI), "Example Domain", true),
                page(BONSAI_HISTORY, Some(EXAMPLE), "Bonsai - Wikipedia", true),
            ],
            &[
                event(BONSAI, None, "new"),
                event(EXAMPLE, Some(BONSAI), "new"),
                event(BONSAI_HISTORY, Some(EXAMPLE), "new"),
            ],
            &[tree(BONSAI, BONSAI_HISTORY, "tab")],
            Some(BONSAI_HISTORY),
        )
    );
    assert_eq!(
        phone.showing().document,
        Some(document),
        "fragments keep the document, so a long-press on it still counts"
    );
}

#[test]
fn a_link_is_one_child_and_back_returns_to_its_exact_entry() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    phone.press(view);
    phone.listener_load(view, 3, B, LINK, 4);

    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 0, .. }));
    phone.ack();
    phone.navigate(view, 5, A, TRAVERSAL);
    // The back-forward cache brings back the same document.
    phone.complete(view, 5, A, TRAVERSAL, committed(2), Entry::At(0));
    let update = phone.back();
    assert_eq!(update.chrome, [ChromeEffect::ShowIslands]);

    assert_eq!(
        phone.rows(),
        rows(
            &[page(A, None, "", true), page(B, Some(A), "", true)],
            &[
                event(A, None, "new"),
                event(B, Some(A), "new"),
                event(A, Some(B), "return"),
            ],
            &[tree(A, A, "tab")],
            Some(A),
        )
    );
}

#[test]
fn two_loads_to_the_same_address_record_the_one_that_commits() {
    for first_commits in [false, true] {
        let mut phone = Phone::listening();
        let view = phone.type_address(A, AddressScope::NewTree);
        phone.listener_load(view, 1, A, TYPED, 2);
        phone.type_address(B, AddressScope::ThisTree);
        phone.type_address(B, AddressScope::ThisTree);

        phone.navigate(view, 3, B, TYPED);
        if first_commits {
            phone.complete(view, 3, B, TYPED, committed(4), Entry::Push);
            assert_eq!(phone.ids(B), [], "the second load replaced its request");
            assert_eq!(phone.showing().status, Status::Loading(url(B)));
        } else {
            phone.complete(view, 3, B, TYPED, NavigationEnd::NotCommitted, Entry::Same);
        }
        phone.navigate(view, 5, B, TYPED);
        phone.complete(view, 5, B, TYPED, committed(6), Entry::Push);

        assert_eq!(
            phone.rows(),
            rows(
                &[page(A, None, "", true), page(B, Some(A), "", true)],
                &[event(A, None, "new"), event(B, Some(A), "new")],
                &[tree(A, B, "tab")],
                Some(B),
            ),
            "first commits: {first_commits}"
        );
        assert_eq!(phone.showing().status, Status::Ready);
    }
}

#[test]
fn a_replaced_load_that_completes_late_writes_nothing() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    phone.press(view);
    phone.listener_load(view, 3, B, LINK, 4);

    phone.type_address(A, AddressScope::ThisTree);
    phone.type_address(C, AddressScope::ThisTree);
    phone.navigate(view, 5, A, TYPED);
    phone.navigate(view, 6, C, TYPED);
    phone.complete(view, 6, C, TYPED, committed(7), Entry::Push);
    phone.complete(view, 5, A, TYPED, NavigationEnd::NotCommitted, Entry::Same);

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(A, None, "", true),
                page(B, Some(A), "", true),
                page(C, Some(B), "", true),
            ],
            &[
                event(A, None, "new"),
                event(B, Some(A), "new"),
                event(C, Some(B), "new"),
            ],
            &[tree(A, C, "tab")],
            Some(C),
        )
    );
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn a_traversal_racing_a_page_request_lands_on_the_exact_page() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    phone.type_address(A, AddressScope::ThisTree);
    phone.listener_load(view, 3, A, TYPED, 4);
    let [first, second] = phone.ids(A)[..] else {
        panic!("two pages at A");
    };

    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 0, .. }));
    phone.ack();
    phone.navigate(view, 5, A, LINK);
    phone.navigate(view, 6, A, TRAVERSAL);
    phone.complete(view, 5, A, LINK, NavigationEnd::NotCommitted, Entry::Same);
    phone.complete(view, 6, A, TRAVERSAL, committed(2), Entry::At(0));

    assert_eq!(phone.event_pages(), [first, second, first]);
    assert_eq!(phone.showing().page.as_ref().unwrap().id, first);
}

#[test]
fn a_page_request_that_wins_over_a_traversal_records_its_page() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    phone.press(view);
    phone.listener_load(view, 3, B, LINK, 4);

    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 0, .. }));
    phone.ack();
    phone.navigate(view, 5, A, TRAVERSAL);
    phone.press(view);
    phone.navigate(view, 6, C, LINK);
    phone.complete(
        view,
        5,
        A,
        TRAVERSAL,
        NavigationEnd::NotCommitted,
        Entry::Same,
    );
    phone.complete(view, 6, C, LINK, committed(7), Entry::Push);

    assert_eq!(phone.rows().pages.last(), Some(&page(C, Some(B), "", true)));
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn a_push_to_the_address_of_the_only_forward_entry_is_a_new_route() {
    let mut phone = Phone::listening();
    let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
    phone.listener_load(view, 1, YOUTUBE, TYPED, 2);
    phone.at(43_000).press(view);
    phone.at(43_272).listener_load(view, 3, SHORT, IN_PAGE, 2);
    let first_short = phone.id(SHORT);
    assert_eq!(phone.tab_ids(), [first_short]);

    phone.back();
    phone.ack();
    phone.navigate(view, 4, YOUTUBE, IN_PAGE_TRAVERSAL);
    phone.complete(
        view,
        4,
        YOUTUBE,
        IN_PAGE_TRAVERSAL,
        committed(2),
        Entry::At(0),
    );
    assert_eq!(phone.showing().page.as_ref().unwrap().id, phone.id(YOUTUBE));

    // The list is [YOUTUBE, SHORT] at 1 again, as a forward traversal would leave it.
    phone.at(50_000).press(view);
    phone.at(50_300).listener_load(view, 5, SHORT, IN_PAGE, 2);

    let shorts = phone.ids(SHORT);
    assert_eq!(shorts.len(), 2, "a second visit, not the old one");
    assert_eq!(shorts[0], first_short);
    assert_eq!(phone.showing().page.as_ref().unwrap().id, shorts[1]);
    assert_eq!(phone.tab_ids(), [shorts[1]]);
    assert_eq!(
        phone.rows().events,
        [
            event(YOUTUBE, None, "new"),
            event(SHORT, Some(YOUTUBE), "new"),
            event(YOUTUBE, Some(SHORT), "return"),
            event(SHORT, Some(YOUTUBE), "new"),
        ]
    );
}

#[test]
fn a_failed_new_tree_plants_its_root_when_it_is_retried() {
    let mut phone = Phone::listening();
    let view = phone.type_address(NO_HOST, AddressScope::NewTree);
    phone.navigate(view, 1, NO_HOST, TYPED);
    phone.complete(view, 1, NO_HOST, TYPED, error_page(2), Entry::Push);
    assert_eq!(phone.rows().pages, []);
    assert_eq!(phone.showing().status, failed(NO_HOST));

    phone.send(Input::Retry {
        view,
        url: url(NO_HOST),
    });
    phone.ack();
    phone.navigate(view, 3, NO_HOST, TYPED);
    phone.complete(view, 3, NO_HOST, TYPED, committed(4), Entry::Same);

    assert_eq!(
        phone.rows(),
        rows(
            &[page(NO_HOST, None, "", true)],
            &[event(NO_HOST, None, "new")],
            &[tree(NO_HOST, NO_HOST, "tab")],
            Some(NO_HOST),
        )
    );
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn back_from_an_error_page_returns_to_the_page_under_it() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    phone.type_address(NO_HOST, AddressScope::ThisTree);
    phone.navigate(view, 3, NO_HOST, TYPED);
    phone.complete(view, 3, NO_HOST, TYPED, error_page(4), Entry::Push);

    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 0, .. }));
    phone.ack();
    phone.navigate(view, 5, A, TRAVERSAL);
    phone.complete(view, 5, A, TRAVERSAL, committed(2), Entry::At(0));

    assert_eq!(
        phone.rows(),
        rows(
            &[page(A, None, "", true)],
            &[event(A, None, "new"), event(A, Some(A), "reload")],
            &[tree(A, A, "tab")],
            Some(A),
        )
    );
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn a_history_step_or_reload_the_page_began_returns_to_the_bound_page() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    phone.press(view);
    phone.listener_load(view, 3, B, LINK, 4);

    phone.navigate(view, 5, A, PAGE_TRAVERSAL);
    phone.complete(view, 5, A, PAGE_TRAVERSAL, committed(6), Entry::At(0));
    phone.navigate(view, 7, A, PAGE_RELOAD);
    phone.complete(view, 7, A, PAGE_RELOAD, committed(8), Entry::Same);

    assert_eq!(
        phone.rows(),
        rows(
            &[page(A, None, "", true), page(B, Some(A), "", true)],
            &[
                event(A, None, "new"),
                event(B, Some(A), "new"),
                event(A, Some(B), "return"),
                event(A, Some(A), "reload"),
            ],
            &[tree(A, A, "tab")],
            Some(A),
        )
    );
}

#[test]
fn a_page_navigation_during_a_typed_load_writes_nothing() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    let before = phone.rows();

    phone.type_address(C, AddressScope::ThisTree);
    phone.listener_load(view, 3, B, LINK, 4);
    assert_eq!(phone.rows(), before, "the typed load replaces it");
    assert_eq!(phone.showing().status, Status::Loading(url(C)));
    assert_eq!(phone.showing().document, None);

    phone.listener_load(view, 5, C, TYPED, 6);
    assert_eq!(phone.rows().pages[1], page(C, Some(A), "", true));
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn a_form_post_is_a_new_child_even_at_the_same_address() {
    let mut phone = Phone::listening();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.listener_load(view, 1, FIXTURE, TYPED, 2);
    phone.observe(view, Observation::FormPost);
    phone.listener_load(view, 3, FIXTURE, LINK, 4);

    assert_eq!(
        phone.rows().pages,
        [
            page(FIXTURE, None, "", true),
            page(FIXTURE, Some(FIXTURE), "", true),
        ]
    );
}

#[test]
fn a_listening_view_ignores_the_classic_navigation_callbacks() {
    let mut phone = Phone::listening();
    let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
    phone.listener_load(view, 1, YOUTUBE, TYPED, 2);
    let before = phone.rows();

    phone.at(10_000).press(view);
    phone.request(view, B, false);
    phone.load(view, B);
    phone.fail(view, C);
    phone.start(view, C);
    assert_eq!(phone.rows(), before);
    assert_eq!(phone.showing().status, Status::Ready);
    assert!(phone.showing().document.is_some());

    // A classic notice for a route before its completion leaves the slots to the listener.
    phone.at(10_100).history_push(view, SHORT);
    phone.at(10_100).navigate(view, 3, SHORT, IN_PAGE);
    phone
        .at(10_101)
        .complete(view, 3, SHORT, IN_PAGE, committed(2), Entry::Same);
    assert_eq!(
        phone.rows().pages.last(),
        Some(&page(SHORT, Some(YOUTUBE), "", true))
    );
}

#[test]
fn an_app_history_navigation_no_issue_explains_does_not_take_a_typed_load() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    phone.press(view);
    phone.listener_load(view, 3, B, LINK, 4);
    phone.type_address(C, AddressScope::ThisTree);

    phone.navigate(view, 5, A, TRAVERSAL);
    phone.complete(view, 5, A, TRAVERSAL, committed(6), Entry::At(0));
    assert_eq!(phone.ids(C), []);
    phone.listener_load(view, 7, C, TYPED, 8);

    assert_eq!(phone.rows().pages.last(), Some(&page(C, Some(B), "", true)));
}

#[test]
fn a_list_that_moved_on_before_the_host_read_it() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    phone.press(view);

    // The page pushed a second entry before the host read the list for the first.
    phone.navigate(view, 3, B, LINK);
    phone.lists.get_mut(&view).unwrap().0.push(url(B));
    phone.lists.get_mut(&view).unwrap().0.push(url(C));
    phone.lists.get_mut(&view).unwrap().1 = 2;
    let history = phone.history(view);
    phone.observe(
        view,
        Observation::NavigationCompleted {
            navigation: 3,
            url: url(B),
            flags: LINK,
            end: committed(4),
            history,
        },
    );
    assert_eq!(phone.rows().pages[1], page(B, Some(A), "", true));

    let before = phone.rows();

    // Its entry is unknown, so no entry names it: a step back to A by the page is not B.
    phone.navigate(view, 5, A, PAGE_TRAVERSAL);
    phone.complete(view, 5, A, PAGE_TRAVERSAL, committed(6), Entry::At(0));
    assert_eq!(phone.rows(), before);
    assert_eq!(phone.showing().document, None);
}

#[test]
fn a_traversal_that_lands_on_another_entry_selects_that_entry_page() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    phone.press(view);
    phone.listener_load(view, 3, B, LINK, 4);
    phone.press(view);
    phone.listener_load(view, 5, C, LINK, 6);

    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 1, .. }));
    phone.ack();
    phone.navigate(view, 7, B, TRAVERSAL);
    phone.complete(view, 7, A, TRAVERSAL, committed(2), Entry::At(0));

    assert_eq!(phone.showing().page.as_ref().unwrap().id, phone.id(A));
    assert_eq!(
        phone.rows().events.last(),
        Some(&event(A, Some(C), "return"))
    );
}

#[test]
fn a_same_document_change_of_another_document_writes_nothing() {
    let mut phone = Phone::listening();
    let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
    phone.listener_load(view, 1, YOUTUBE, TYPED, 2);
    let before = phone.rows();
    let document = phone.here(YOUTUBE);

    phone.at(10_000).press(view);
    phone.at(10_200).listener_load(view, 3, SHORT, IN_PAGE, 9);

    assert_eq!(phone.rows(), before);
    assert_eq!(phone.showing().document, Some(document));
}

#[test]
fn a_load_that_ends_without_a_commit_leaves_the_page_usable() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);
    let before = phone.rows();

    // A download or a 204: the navigation completes with no commit.
    phone.type_address(C, AddressScope::ThisTree);
    phone.navigate(view, 3, C, TYPED);
    phone.complete(view, 3, C, TYPED, NavigationEnd::NotCommitted, Entry::Same);

    assert_eq!(phone.rows(), before);
    assert_eq!(phone.showing().status, Status::Ready);
    phone.later(A, B, "B");
    assert_eq!(
        phone.rows().pages.last(),
        Some(&page(B, Some(A), "B", false))
    );
}

#[test]
fn an_issue_whose_navigation_never_starts_does_not_hold_the_view() {
    let mut phone = Phone::listening();
    let view = phone.type_address(A, AddressScope::NewTree);
    phone.listener_load(view, 1, A, TYPED, 2);

    phone.type_address(B, AddressScope::ThisTree);
    phone.type_address(C, AddressScope::ThisTree);
    phone.listener_load(view, 3, C, TYPED, 4);
    assert_eq!(phone.showing().status, Status::Ready);

    phone.press(view);
    phone.listener_load(view, 5, B, LINK, 6);
    assert_eq!(phone.rows().pages.last(), Some(&page(B, Some(C), "", true)));
}
