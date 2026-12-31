use super::{
    lifecycle::undo_of,
    phase2::{both_paths, commit_page, open_first_page},
    *,
};
use crate::{
    browser::{NamedSession, TabKind},
    layout::Anchor,
};

const A: &str = "https://alpha.example/";
const A1: &str = "https://alpha.example/one";
const A2: &str = "https://alpha.example/two";
const A3: &str = "https://alpha.example/three";
const B: &str = "https://beta.example/";
const C: &str = "https://gamma.example/";
const D: &str = "https://delta.example/";

/// The pane as text: a line for each tree or session with its tabs, folds in brackets.
fn pane(phone: &mut Phone) -> Vec<String> {
    let tree = |group: &TabGroup| {
        let rows: Vec<_> = group.rows.iter().map(|row| row.page.name.clone()).collect();
        let line = rows.join(" + ");
        if group.folded {
            format!("[{line}]")
        } else {
            line
        }
    };
    let entries = phone.views.pane("").unwrap();
    entries
        .iter()
        .map(|entry| match entry {
            PaneEntry::Tree(group) => tree(group),
            PaneEntry::Session(session) => {
                let trees: Vec<_> = session.trees.iter().map(tree).collect();
                let line = format!("{}: {}", session.title, trees.join(", "));
                if session.folded {
                    format!("[{line}]")
                } else {
                    line
                }
            }
        })
        .collect()
}

fn session(phone: &mut Phone, title: &str) -> SessionId {
    let entries = phone.views.pane("").unwrap();
    entries
        .iter()
        .find_map(|entry| match entry {
            PaneEntry::Session(session) if session.title == title => Some(session.id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no session {title}"))
}

fn open(phone: &mut Phone, at: &str, scope: AddressScope, title: &str) -> VisitId {
    let view = phone.type_address(at, scope);
    phone.load(view, at);
    phone.title(view, at, title);
    phone.id(at)
}

fn garden() -> (Phone, [TreeId; 3]) {
    let mut phone = Phone::new();
    let trees = [(A, "Alpha"), (B, "Beta"), (C, "Gamma")]
        .map(|(at, title)| TreeId(open(&mut phone, at, AddressScope::NewTree, title)));
    assert_eq!(pane(&mut phone), ["Alpha", "Beta", "Gamma"]);
    (phone, trees)
}

fn act(phone: &mut Phone, action: PaneAction) -> Update {
    let before = phone.frame.as_ref().unwrap().revision;
    let update = phone.send(Input::Pane(action));
    let frame = update
        .frame
        .as_ref()
        .expect("the host reads the pane again");
    assert!(frame.revision > before);
    update
}

fn undo(phone: &mut Phone, update: &Update) {
    let undo = undo_of(update);
    phone.send(Input::Undo(undo.token));
}

fn branch(tree: TreeId) -> AddressScope {
    AddressScope::Branch { tree, parent: None }
}

#[test]
fn order_folds_and_names_stay_on_this_device_across_a_restart() {
    let (mut phone, [a, b, c]) = garden();
    let one = open(&mut phone, A1, branch(a), "One");
    let moved = act(
        &mut phone,
        PaneAction::PlaceTree {
            tree: c,
            beside: Anchor::Tree(a),
            after: false,
        },
    );
    assert!(moved.chrome.is_empty(), "a reorder has nothing to say");
    act(
        &mut phone,
        PaneAction::FoldTree {
            tree: a,
            folded: true,
        },
    );
    act(
        &mut phone,
        PaneAction::RenameTab {
            page: one,
            name: " First pick ".into(),
        },
    );
    act(
        &mut phone,
        PaneAction::RenameTab {
            page: b.root(),
            name: "Work".into(),
        },
    );
    let expected = ["Gamma", "[Alpha + First pick]", "Work"];
    assert_eq!(pane(&mut phone), expected);
    let mut phone = phone.restart();
    phone.ack();
    assert_eq!(pane(&mut phone), expected);
    assert_eq!(phone.views.browser.named_sessions().unwrap(), []);
    let entries = phone.views.pane("").unwrap();
    let PaneEntry::Tree(group) = &entries[1] else {
        panic!("a tree");
    };
    assert_eq!(group.rest, one, "a folded tree shows the tab it opens on");

    for page in [one, b.root()] {
        act(
            &mut phone,
            PaneAction::RenameTab {
                page,
                name: String::new(),
            },
        );
    }
    open(&mut phone, A2, branch(a), "Two");
    assert_eq!(
        pane(&mut phone),
        ["Gamma", "Alpha + One + Two", "Beta"],
        "a new branch unfolds its tree"
    );
}

#[test]
fn a_page_goes_by_its_given_name_on_top_and_on_the_map_too() {
    let (mut phone, [a, ..]) = garden();
    let one = open(&mut phone, A1, branch(a), "One");
    for (page, name) in [(a.root(), "Work"), (one, "First pick")] {
        let name = name.into();
        act(&mut phone, PaneAction::RenameTab { page, name });
    }
    let names = |phone: &mut Phone| {
        let room = crate::map::Room {
            width: 400.0,
            height: 600.0,
        };
        let map = phone.views.flow(room).unwrap()().unwrap().map;
        let top = phone.showing().page.as_ref().unwrap().name.clone();
        let cards = map.cards.into_iter().map(|card| card.label);
        (top, cards.collect::<Vec<_>>())
    };
    let cards = vec!["Work".to_owned(), "First pick".to_owned()];
    assert_eq!(names(&mut phone), ("First pick".into(), cards.clone()));
    phone.send(Input::SelectTab(a.root()));
    for (view, _) in phone.ack() {
        phone.load(view, A);
    }
    assert_eq!(names(&mut phone), ("Work".into(), cards));
}

#[test]
fn a_session_is_shared_and_its_closed_trees_come_back_to_it() {
    let (mut phone, [a, b, c]) = garden();
    let made = act(
        &mut phone,
        PaneAction::NewSession {
            tree: c,
            with: Some(a),
        },
    );
    assert_eq!(undo_of(&made).message, "Session created");
    assert_eq!(pane(&mut phone), ["New session: Alpha, Gamma", "Beta"]);
    undo(&mut phone, &made);
    assert_eq!(pane(&mut phone), ["Alpha", "Beta", "Gamma"]);

    act(
        &mut phone,
        PaneAction::NewSession {
            tree: a,
            with: None,
        },
    );
    let trip = session(&mut phone, "New session");
    act(
        &mut phone,
        PaneAction::RenameSession {
            session: trip,
            title: "Trip".into(),
        },
    );
    let joined = act(
        &mut phone,
        PaneAction::MoveTree {
            tree: c,
            session: Some(trip),
        },
    );
    assert_eq!(undo_of(&joined).message, "Moved to ‘Trip’");
    assert_eq!(pane(&mut phone), ["Trip: Alpha, Gamma", "Beta"]);

    let closed = phone.send(Input::CloseTab(a.root()));
    assert_eq!(undo_of(&closed).message, "Closed ‘Alpha’");
    assert_eq!(pane(&mut phone), ["Trip: Gamma", "Beta"]);
    act(
        &mut phone,
        PaneAction::FoldSession {
            session: trip,
            folded: true,
        },
    );
    let mut phone = phone.restart();
    assert_eq!(pane(&mut phone), ["[Trip: Gamma]", "Beta"]);
    let mut trees = phone.views.browser.named_sessions().unwrap()[0]
        .trees
        .clone();
    trees.sort_by_key(|tree| tree.root().to_string());
    assert_eq!(trees, [a, c], "a closed tree stays a member");

    phone.send(Input::SelectTab(b.root()));
    phone.send(Input::OpenTree {
        tree: a,
        page: None,
    });
    let [.., (view, _)] = phone.ack()[..] else {
        panic!("a restore");
    };
    phone.load(view, A);
    assert_eq!(
        pane(&mut phone),
        ["Trip: Alpha, Gamma", "Beta"],
        "it takes its place back, and its session unfolds"
    );

    let out = act(
        &mut phone,
        PaneAction::MoveTree {
            tree: a,
            session: None,
        },
    );
    assert_eq!(undo_of(&out).message, "Moved out of the session");
    assert_eq!(pane(&mut phone), ["Trip: Gamma", "Alpha", "Beta"]);
    let apart = act(&mut phone, PaneAction::Ungroup(trip));
    assert_eq!(pane(&mut phone), ["Gamma", "Alpha", "Beta"]);
    assert!(phone.views.browser.named_sessions().unwrap().is_empty());
    undo(&mut phone, &apart);
    assert_eq!(pane(&mut phone), ["Trip: Gamma", "Alpha", "Beta"]);
    assert!(matches!(
        phone.views.send(Input::Pane(PaneAction::MoveTree {
            tree: b,
            session: Some(SessionId::fresh()),
        })),
        Err(Error::Gone(_))
    ));
}

#[test]
fn whole_sessions_move_among_trees_and_a_drop_can_join_or_leave_one() {
    let (mut phone, [a, b, c]) = garden();
    act(
        &mut phone,
        PaneAction::NewSession {
            tree: a,
            with: None,
        },
    );
    let trip = session(&mut phone, "New session");
    act(
        &mut phone,
        PaneAction::PlaceSession {
            session: trip,
            beside: Anchor::Tree(c),
            after: true,
        },
    );
    assert_eq!(pane(&mut phone), ["Beta", "Gamma", "New session: Alpha"]);
    let joined = act(
        &mut phone,
        PaneAction::PlaceTree {
            tree: b,
            beside: Anchor::Tree(a),
            after: false,
        },
    );
    assert_eq!(undo_of(&joined).message, "Moved to ‘New session’");
    assert_eq!(pane(&mut phone), ["Gamma", "New session: Beta, Alpha"]);
    let left = act(
        &mut phone,
        PaneAction::PlaceTree {
            tree: a,
            beside: Anchor::Session(b),
            after: false,
        },
    );
    assert_eq!(undo_of(&left).message, "Moved out of the session");
    assert_eq!(pane(&mut phone), ["Gamma", "Alpha", "New session: Beta"]);
    undo(&mut phone, &left);
    assert_eq!(pane(&mut phone), ["Gamma", "New session: Beta, Alpha"]);
}

#[test]
fn a_new_page_lands_in_the_session_it_was_started_for() {
    let (mut phone, [a, ..]) = garden();
    act(
        &mut phone,
        PaneAction::NewSession {
            tree: a,
            with: None,
        },
    );
    let trip = session(&mut phone, "New session");
    let view = phone.type_address(D, AddressScope::InSession(trip));
    phone.start(view, D);
    phone.fail(view, D);
    phone.history_push(view, D);
    assert_eq!(pane(&mut phone), ["New session: Alpha", "Beta", "Gamma"]);
    phone.send(Input::Retry { view, url: url(D) });
    phone.ack();
    phone.load(view, D);
    phone.title(view, D, "Delta");
    assert_eq!(
        pane(&mut phone),
        ["New session: Alpha, Delta", "Beta", "Gamma"]
    );

    phone.send(Input::Workspace(WorkspaceAction::CreateNote(
        AddressScope::NewSession("Herbs".into()),
    )));
    assert_eq!(
        pane(&mut phone).last().unwrap(),
        "Herbs: New note",
        "{:?}",
        pane(&mut phone)
    );
    open(&mut phone, A1, AddressScope::NewSession("  ".into()), "One");
    assert_eq!(pane(&mut phone).last().unwrap(), "New session 2: One");

    let herbs = session(&mut phone, "Herbs");
    let view = phone.type_address(A2, AddressScope::InSession(herbs));
    phone.send(Input::Pane(PaneAction::Ungroup(herbs)));
    phone.load(view, A2);
    phone.title(view, A2, "Two");
    assert_eq!(
        pane(&mut phone).last().unwrap(),
        "Two",
        "a tree stands alone once its session is gone"
    );
}

#[test]
fn a_tab_moves_with_what_came_from_it_and_undo_brings_it_back() {
    let (mut phone, [a, b, _]) = garden();
    let view = phone.type_address(A1, branch(a));
    phone.load(view, A1);
    phone.tap(view, A2);
    phone.title(view, A2, "Two");
    let two = phone.id(A2);
    open(&mut phone, A3, branch(a), "Three");
    let before = ["Alpha + Two + Three", "Beta", "Gamma"];
    assert_eq!(pane(&mut phone), before);

    act(
        &mut phone,
        PaneAction::FoldTree {
            tree: b,
            folded: true,
        },
    );
    let moved = act(&mut phone, PaneAction::MoveTab { page: two, tree: b });
    assert_eq!(undo_of(&moved).message, "Moved to ‘Beta’");
    assert_eq!(
        pane(&mut phone),
        ["Alpha + Three", "Beta + Two", "Gamma"],
        "the tree it joins unfolds"
    );
    let parents = |phone: &Phone| {
        let pages = phone.pages();
        let parent = |at| pages.iter().find(|page| page.0 == at).unwrap().1.clone();
        (parent(A1).unwrap(), parent(A2).unwrap())
    };
    assert_eq!(parents(&phone), (B.into(), A1.into()));
    undo(&mut phone, &moved);
    assert_eq!(pane(&mut phone), before);
    assert_eq!(parents(&phone), (A.into(), A1.into()));

    let apart = act(
        &mut phone,
        PaneAction::DetachTab {
            page: two,
            beside: Some((Anchor::Tree(b), true)),
        },
    );
    assert_eq!(undo_of(&apart).message, "Now its own tree");
    assert_eq!(pane(&mut phone), ["Alpha + Three", "Beta", "Two", "Gamma"]);
    undo(&mut phone, &apart);
    assert_eq!(pane(&mut phone), before);

    act(
        &mut phone,
        PaneAction::NewSession {
            tree: b,
            with: None,
        },
    );
    let into = act(
        &mut phone,
        PaneAction::DetachTab {
            page: two,
            beside: Some((Anchor::Tree(b), false)),
        },
    );
    assert_eq!(undo_of(&into).message, "Moved to ‘New session’");
    assert_eq!(
        pane(&mut phone),
        ["Alpha + Three", "New session: Two, Beta", "Gamma"]
    );
    let mut phone = phone.restart();
    assert_eq!(
        pane(&mut phone),
        ["Alpha + Three", "New session: Two, Beta", "Gamma"]
    );
    assert!(matches!(
        phone.views.send(Input::Pane(PaneAction::MoveTab {
            page: a.root(),
            tree: b,
        })),
        Err(Error::Input(_))
    ));
}

#[test]
fn tabs_reorder_in_their_tree_but_the_first_stays_first() {
    let (mut phone, [a, b, _]) = garden();
    let one = open(&mut phone, A1, branch(a), "One");
    let two = open(&mut phone, A2, branch(a), "Two");
    let mut place = |page, beside, after| {
        phone.send(Input::Pane(PaneAction::PlaceTab {
            page,
            beside,
            after,
        }));
        pane(&mut phone).remove(0)
    };
    assert_eq!(place(two, one, false), "Alpha + Two + One");
    assert_eq!(place(two, one, true), "Alpha + One + Two");
    assert_eq!(place(two, a.root(), false), "Alpha + Two + One");
    assert_eq!(place(a.root(), one, true), "Alpha + Two + One");
    assert_eq!(place(two, b.root(), true), "Alpha + Two + One");
    let mut phone = phone.restart();
    assert_eq!(pane(&mut phone)[0], "Alpha + Two + One");
}

#[test]
fn a_note_goes_right_after_the_tab_it_was_made_from() {
    let (mut phone, [a, ..]) = garden();
    let one = open(&mut phone, A1, branch(a), "One");
    open(&mut phone, A2, branch(a), "Two");
    phone.send(Input::Workspace(WorkspaceAction::CreateNote(
        AddressScope::Branch {
            tree: a,
            parent: Some(one),
        },
    )));
    assert_eq!(pane(&mut phone)[0], "Alpha + One + New note + Two");
    phone.send(Input::Workspace(WorkspaceAction::CreateNote(branch(a))));
    assert_eq!(
        pane(&mut phone)[0],
        "Alpha + One + New note + Two + New note"
    );
    let entries = phone.views.pane("new n").unwrap();
    let [PaneEntry::Tree(group)] = &entries[..] else {
        panic!("one tree matches: {entries:?}");
    };
    assert_eq!(group.rows.len(), 2);
    assert!(group
        .rows
        .iter()
        .all(|row| tab_kind(&row.page.url) == TabKind::Note));
}

#[test]
fn a_change_from_another_device_keeps_the_order_here() {
    let (mut phone, [a, b, c]) = garden();
    act(
        &mut phone,
        PaneAction::PlaceTree {
            tree: c,
            beside: Anchor::Tree(a),
            after: false,
        },
    );
    let one = open(&mut phone, A1, branch(a), "One");
    let mut desktop = Browser::open(&phone.db).unwrap();
    let shared = NamedSession {
        id: SessionId::fresh(),
        title: "Reading".into(),
        trees: vec![a, c],
    };
    desktop.update_sessions(&[], &[shared]).unwrap();
    desktop.transfer_branch(one, Some(b)).unwrap().unwrap();
    phone.send(Input::Resume);
    phone.ack();
    assert_eq!(pane(&mut phone), ["Reading: Gamma, Alpha", "Beta + One"]);
    let found = phone.views.pane("READ").unwrap();
    assert!(matches!(&found[..], [PaneEntry::Session(found)] if found.trees.len() == 2));
}

#[test]
fn the_map_draws_the_whole_session_with_its_closed_trees() {
    let (mut phone, [a, b, c]) = garden();
    act(
        &mut phone,
        PaneAction::NewSession {
            tree: b,
            with: Some(a),
        },
    );
    phone.send(Input::CloseTab(a.root()));
    let room = crate::map::Room {
        width: 400.0,
        height: 600.0,
    };
    let cards = |phone: &mut Phone| {
        let SessionMap { session, map, tabs } = phone.views.flow(room).unwrap()().unwrap();
        let card = |card: &crate::map::FlowCard| (card.visit, tabs.contains(&card.visit));
        (session, map.cards.iter().map(card).collect::<Vec<_>>())
    };
    assert_eq!(cards(&mut phone), (None, vec![(c.root(), true)]));
    phone.send(Input::SelectTab(b.root()));
    for (view, _) in phone.ack() {
        phone.load(view, B);
    }
    let both = vec![(a.root(), false), (b.root(), true)];
    assert_eq!(cards(&mut phone), (Some("New session".into()), both));
}

#[test]
fn the_reader_stands_at_a_page_that_has_not_loaded_yet() {
    let (phone, [.., c]) = garden();
    let mut phone = phone.restart();
    let [(view, _)] = phone.ack()[..] else {
        panic!("one page comes back");
    };
    let stands = |phone: &mut Phone| {
        let room = crate::map::Room {
            width: 400.0,
            height: 600.0,
        };
        let map = phone.views.flow(room).unwrap()().unwrap().map;
        let here = map.cards.iter().find(|card| card.here);
        assert_eq!(here.map(|card| card.visit), Some(c.root()));
        let showing = phone.showing();
        assert_eq!(showing.tree.as_ref().map(|tree| tree.id), Some(c));
        (showing.page.as_ref().map(|page| page.id), showing.opening)
    };
    assert_eq!(stands(&mut phone), (None, Some(c.root())));
    phone.start(view, C);
    phone.fail(view, C);
    phone.history_push(view, C);
    assert!(matches!(phone.showing().status, Status::Failed(_)));
    assert_eq!(stands(&mut phone), (None, Some(c.root())));
    phone.send(Input::Retry { view, url: url(C) });
    phone.ack();
    phone.load(view, C);
    assert_eq!(stands(&mut phone), (Some(c.root()), None));
}

#[test]
fn pins_resume_within_their_linked_tree_or_session() {
    let (mut phone, [a, b, c]) = garden();
    act(
        &mut phone,
        PaneAction::NewSession {
            tree: c,
            with: Some(a),
        },
    );
    let group = session(&mut phone, "New session");
    assert_eq!(phone.views.session_pin_tree(group).unwrap(), Some(c));
    let one = open(&mut phone, A1, branch(a), "One");
    open(&mut phone, D, AddressScope::ThisTree, "Away");
    open(&mut phone, A2, branch(b), "Other tree");
    for (saved, page) in [(false, one), (true, a.root())] {
        let update = phone.send(site_pin(1, a, A, saved));
        assert_eq!(update.chrome, [ChromeEffect::Reading(page)]);
        if let [(view, Operation::LoadUrl(at))] = &phone.ack()[..] {
            phone.load(*view, at.as_str());
        }
        assert_eq!(phone.showing().page.as_ref().unwrap().id, page);
    }
    let (view, load) = issue_of(&phone.send(site_pin(1, a, A2, true)));
    assert_eq!(load, Operation::LoadUrl(url(A2)));
    phone.ack();
    phone.load(view, A2);
    assert_eq!(phone.showing().tree.as_ref().unwrap().id, a);
    assert_eq!(phone.views.session_pin_tree(group).unwrap(), Some(a));
    act(&mut phone, PaneAction::Ungroup(group));
    assert_eq!(phone.views.session_pin_tree(group).unwrap(), None);
}

fn site_pin(token: u64, tree: TreeId, at: &str, saved: bool) -> Input {
    Input::OpenSitePin {
        token,
        tree,
        address: url(at),
        saved,
    }
}

#[test]
fn saved_address_restores_the_live_route_without_copying_the_visit() {
    for (saved, route) in [
        (
            "https://alpha.example/#saved",
            "https://alpha.example/#details",
        ),
        (A, A1),
    ] {
        let mut phone = Phone::new();
        let view = open_first_page(&mut phone, saved);
        let tree = TreeId(phone.id(saved));
        phone.history_push(view, route);
        assert_eq!(phone.showing().address, Some(url(route)));
        assert!(phone.send(site_pin(2, tree, route, true)).engine.is_empty());
        assert!(phone
            .send(site_pin(1, tree, saved, false))
            .engine
            .is_empty());
        assert_eq!(phone.showing().address, Some(url(route)));
        assert_eq!(
            issue_of(&phone.send(site_pin(1, tree, saved, true))),
            (view, Operation::LoadUrl(url(saved)))
        );
        phone.ack();
        if saved == A {
            phone.load(view, saved);
        } else {
            phone.history_push(view, saved);
        }
        assert_eq!(phone.showing().address, Some(url(saved)));
        assert_eq!(phone.showing().status, Status::Ready);
        assert_eq!(phone.tab_ids(), [tree.root()]);
        assert_eq!(phone.rows().pages.len(), 1);
        assert!(phone.send(site_pin(1, tree, saved, true)).engine.is_empty());
    }
}

#[test]
fn hidden_pin_commits_relink_independently_and_resume_without_an_extra_tree() {
    for mut phone in both_paths() {
        let pin_a = site_pin(1, TreeId(unknown()), A, false);
        let pin_b = site_pin(2, TreeId(unknown()), B, false);
        let (a, _) = issue_of(&phone.send(pin_a.clone()));
        phone.ack();
        let (b, _) = issue_of(&phone.send(pin_b.clone()));
        phone.ack();
        assert_eq!(phone.send(pin_a).engine, [EngineEffect::Show(a)]);
        let hidden = commit_page(&mut phone, b, B, 2, 102);
        let tree_b = TreeId(phone.id(B));
        assert_eq!(
            hidden.site_link,
            Some(SiteLink {
                token: 2,
                tree: tree_b
            })
        );
        assert_eq!(phone.showing().view, a);
        let foreground = commit_page(&mut phone, a, A, 1, 101);
        assert_eq!(
            foreground.site_link,
            Some(SiteLink {
                token: 1,
                tree: TreeId(phone.id(A))
            })
        );
        let resume = phone.send(site_pin(2, tree_b, B, false));
        assert_eq!(resume.engine, [EngineEffect::Show(b)]);
        assert_eq!(phone.here(B).page, tree_b.root());
        assert_eq!(phone.rows().trees.len(), 2);
    }
}

#[test]
fn failed_pin_loads_and_unrelated_navigations_cannot_relink_a_site() {
    let mut phone = Phone::new();
    let pin = site_pin(1, TreeId(unknown()), A, false);
    let (failed, _) = issue_of(&phone.send(pin.clone()));
    phone.ack();
    phone.start(failed, A);
    phone.fail(failed, A);
    assert!(phone.history_push(failed, A).site_link.is_none());
    let other = phone.type_address(A, AddressScope::NewTree);
    assert!(commit_page(&mut phone, other, A, 1, 101)
        .site_link
        .is_none());
    let (redirected, _) = issue_of(&phone.send(pin));
    phone.ack();
    phone.request(redirected, B, true);
    assert!(commit_page(&mut phone, redirected, B, 2, 102)
        .site_link
        .is_none());
    phone.here(B);
}
