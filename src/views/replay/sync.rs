use std::collections::HashSet;

use crate::browser::ledger::Applied;

use super::*;

fn register_device(phone: &Phone, id: DeviceId, name: &str, kind: &str, last_seen: Option<i64>) {
    let conn = Connection::open(&phone.db).unwrap();
    conn.execute(
        "INSERT INTO sync_devices(device_id, name, kind, last_seen, retired)
         VALUES (?1, ?2, ?3, ?4, 0)",
        rusqlite::params![id.to_string(), name, kind, last_seen],
    )
    .unwrap();
}

fn mark_tree_elsewhere(phone: &mut Phone, tree: TreeId, holder: DeviceId) {
    let conn = Connection::open(&phone.db).unwrap();
    conn.execute(
        "UPDATE tree_state
         SET holder = ?2, place = 'elsewhere', position = NULL, pinned = 0
         WHERE root_id = ?1",
        rusqlite::params![tree.root().to_string(), holder.to_string()],
    )
    .unwrap();
    phone.views.moved_places();
}

fn mark_shelf_open_on(phone: &mut Phone, tree: TreeId, holder: DeviceId) {
    let conn = Connection::open(&phone.db).unwrap();
    conn.execute(
        "UPDATE tree_state
         SET holder = ?2, place = 'shelf', library = 'saved',
             position = 0, shelf_key = 'm', library_at = 1700000000000, pinned = 0
         WHERE root_id = ?1",
        rusqlite::params![tree.root().to_string(), holder.to_string()],
    )
    .unwrap();
    phone.views.moved_places();
}

fn remove_visit_from_db(phone: &Phone, id: VisitId) {
    let conn = Connection::open(&phone.db).unwrap();
    conn.execute("PRAGMA foreign_keys = OFF", []).unwrap();
    conn.execute(
        "UPDATE session SET current_id = NULL WHERE current_id = ?1",
        [id.to_string()],
    )
    .unwrap();
    conn.execute(
        "DELETE FROM tree_state WHERE root_id = ?1",
        [id.to_string()],
    )
    .unwrap();
    conn.execute("DELETE FROM visits WHERE id = ?1", [id.to_string()])
        .unwrap();
}

#[test]
fn applied_removed_retires_shown_view_forgets_pages_bumps_revision_and_lands_on_start() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(BONSAI, AddressScope::NewTree);
    phone.load(v1, BONSAI);
    let page_id = phone.id(BONSAI);
    let rev_before = phone.frame.as_ref().unwrap().revision;

    remove_visit_from_db(&phone, page_id);
    let mut removed = HashSet::new();
    removed.insert(page_id);
    let update = phone
        .views
        .apply_sync(Applied {
            removed,
            forest_changed: true,
            ..Applied::default()
        })
        .unwrap();

    assert!(update.engine.contains(&EngineEffect::Retire(v1)));
    assert!(update
        .engine
        .contains(&EngineEffect::ForgetPages(vec![page_id])));
    let frame = update.frame.expect("apply_sync publishes a new frame");
    assert_eq!(frame.open_tabs, 0);
    assert!(phone.views.open_tabs("").unwrap().is_empty());
    assert!(frame.revision > rev_before);
    assert!(
        frame.showing.is_none(),
        "lands cleanly on Start when no open current page remains"
    );
    assert!(phone.views.trees().unwrap().is_empty());
}

#[test]
fn applied_removed_retires_shown_view_and_lands_on_surviving_current_page() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(BONSAI, AddressScope::NewTree);
    phone.load(v1, BONSAI);
    let bonsai_id = phone.id(BONSAI);

    let v2 = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(v2, EXAMPLE);
    let example_id = phone.id(EXAMPLE);

    // Simulate remote delete of EXAMPLE while BONSAI remains open and is current.
    remove_visit_from_db(&phone, example_id);
    {
        let conn = Connection::open(&phone.db).unwrap();
        conn.execute(
            "UPDATE session SET current_id = ?1 WHERE singleton = 1",
            [bonsai_id.to_string()],
        )
        .unwrap();
    }

    let mut removed = HashSet::new();
    removed.insert(example_id);
    let update = phone
        .views
        .apply_sync(Applied {
            removed,
            forest_changed: true,
            ..Applied::default()
        })
        .unwrap();

    assert!(update.engine.contains(&EngineEffect::Retire(v2)));
    assert!(update.engine.contains(&EngineEffect::Show(v1)));
    let frame = update.frame.expect("frame published");
    assert_eq!(frame.open_tabs, 1);
    assert_eq!(
        frame
            .showing
            .as_ref()
            .and_then(|s| s.page.as_ref())
            .map(|p| p.id),
        Some(bonsai_id)
    );
}

#[test]
fn applied_removed_retires_hidden_view_without_disrupting_foreground() {
    let mut phone = Phone::new();
    let v1 = phone.type_address(BONSAI, AddressScope::NewTree);
    phone.load(v1, BONSAI);
    let bonsai_id = phone.id(BONSAI);

    let v2 = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(v2, EXAMPLE);
    let example_id = phone.id(EXAMPLE);

    remove_visit_from_db(&phone, bonsai_id);
    let mut removed = HashSet::new();
    removed.insert(bonsai_id);
    let update = phone
        .views
        .apply_sync(Applied {
            removed,
            forest_changed: true,
            ..Applied::default()
        })
        .unwrap();

    assert!(update.engine.contains(&EngineEffect::Retire(v1)));
    assert!(!update.engine.contains(&EngineEffect::Retire(v2)));
    let frame = update.frame.expect("frame published");
    assert_eq!(frame.open_tabs, 1);
    assert_eq!(
        frame
            .showing
            .as_ref()
            .and_then(|s| s.page.as_ref())
            .map(|p| p.id),
        Some(example_id)
    );
}

#[test]
fn applied_left_here_keeps_foreground_view_with_metadata_and_retires_hidden_view() {
    let mut phone = Phone::new();
    let other = DeviceId(ulid::Ulid::new());
    register_device(&phone, other, "Padman", "desktop", Some(1_700_000_000_000));

    let v1 = phone.type_address(BONSAI, AddressScope::NewTree);
    phone.load(v1, BONSAI);
    phone.title(v1, BONSAI, "Bonsai");
    let bonsai_id = phone.id(BONSAI);

    let v2 = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(v2, EXAMPLE);
    phone.title(v2, EXAMPLE, "Example");
    let example_id = phone.id(EXAMPLE);

    // Move both trees to another device remotely without deleting their pages.
    mark_tree_elsewhere(&mut phone, TreeId(bonsai_id), other);
    mark_tree_elsewhere(&mut phone, TreeId(example_id), other);

    let update = phone
        .views
        .apply_sync(Applied {
            left_here: vec![TreeId(bonsai_id), TreeId(example_id)],
            forest_changed: true,
            ..Applied::default()
        })
        .unwrap();

    assert!(
        update.engine.contains(&EngineEffect::Retire(v1)),
        "hidden view of tree that left here is retired"
    );
    assert!(
        !update.engine.contains(&EngineEffect::Retire(v2)),
        "foreground view stays undisturbed when its pages still exist"
    );
    let frame = update.frame.expect("frame published");
    assert_eq!(frame.open_tabs, 0);
    assert!(phone.views.open_tabs("").unwrap().is_empty());
    let showing = frame.showing.expect("foreground stays shown");
    assert_eq!(showing.page.as_ref().map(|p| p.id), Some(example_id));
    assert_eq!(
        showing.page.as_ref().map(|p| p.name.as_str()),
        Some("Example")
    );
    assert_eq!(
        showing.tree.as_ref().map(|t| t.id),
        Some(TreeId(example_id))
    );
}

#[test]
fn elsewhere_groups_by_device_and_continue_here_claims_tree_to_local_tabs() {
    let mut phone = Phone::new();
    let desktop = DeviceId(ulid::Ulid::new());
    let laptop = DeviceId(ulid::Ulid::new());
    register_device(
        &phone,
        desktop,
        "Workstation",
        "desktop",
        Some(1_700_000_200_000),
    );
    register_device(
        &phone,
        laptop,
        "ThinkPad",
        "desktop",
        Some(1_700_000_100_000),
    );

    let v1 = phone.type_address(BONSAI, AddressScope::NewTree);
    phone.load(v1, BONSAI);
    phone.title(v1, BONSAI, "Bonsai");
    let bonsai_id = phone.id(BONSAI);
    let doc = phone
        .frame
        .as_ref()
        .unwrap()
        .showing
        .as_ref()
        .unwrap()
        .document
        .unwrap();
    phone.send(Input::OfferLink {
        from: doc,
        url: url(CUTTING),
        text: "Cutting".into(),
    });
    phone.send(Input::ChooseLink {
        offer: phone.views.serial,
        choice: LinkChoice::Later,
    });
    let cutting_id = phone.id(CUTTING);

    let v2 = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(v2, EXAMPLE);
    phone.title(v2, EXAMPLE, "Example");
    let example_id = phone.id(EXAMPLE);

    mark_tree_elsewhere(&mut phone, TreeId(bonsai_id), desktop);
    mark_tree_elsewhere(&mut phone, TreeId(example_id), laptop);

    let start = phone.views.start().unwrap();
    let bonsai = start
        .continuations
        .iter()
        .find(|c| c.tree.id == TreeId(bonsai_id))
        .unwrap();
    assert_eq!(bonsai.device.as_deref(), Some("Workstation"));
    assert_eq!(bonsai.resume.id, bonsai_id);
    assert_eq!(bonsai.related[0].id, cutting_id);
    phone.send(Input::TreeAct {
        tree: TreeId(bonsai_id),
        act: TreeAct::Note {
            text: "Check soil moisture".into(),
        },
    });
    let start = phone.views.start().unwrap();
    assert_eq!(
        start
            .continuations
            .iter()
            .find(|c| c.tree.id == TreeId(bonsai_id))
            .unwrap()
            .note
            .as_deref(),
        Some("Check soil moisture")
    );
    let results = phone
        .views
        .omnibox(OmniboxQuery {
            text: "SOIL".into(),
            scope: AddressScope::NewTree,
        })
        .unwrap();
    assert!(results
        .sections
        .iter()
        .flat_map(|s| &s.rows)
        .any(|r| r.pick == OmniboxPick::Tree(TreeId(bonsai_id))));

    // Neither previewing nor annotating moves a tree to this device.
    let groups = phone.views.elsewhere().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].device_name, "Workstation");
    assert_eq!(groups[0].device_kind, Some(DeviceKind::Desktop));
    assert_eq!(groups[0].trees.len(), 1);
    assert_eq!(groups[0].trees[0].tree.id, TreeId(bonsai_id));
    assert_eq!(groups[0].trees[0].waiting, 1);
    assert_eq!(groups[0].trees[0].waiting_pages.len(), 1);
    assert_eq!(groups[0].trees[0].waiting_pages[0].id, cutting_id);
    assert_eq!(groups[1].device_name, "ThinkPad");
    assert_eq!(groups[1].trees[0].tree.id, TreeId(example_id));

    // Action sheet for an elsewhere tree shows device name and offers Continue here first.
    let sheet_update = phone.send(Input::ShowActions(Subject::Tree(TreeId(bonsai_id))));
    match sheet_update.chrome.last() {
        Some(ChromeEffect::Actions(ActionSheet::Tree { place, choices, .. })) => {
            assert_eq!(place, "On Workstation");
            assert_eq!(choices[0].act, TreeAct::ContinueHere);
            assert_eq!(choices[0].label, "Continue here");
        }
        other => panic!("expected tree action sheet, got {other:?}"),
    }

    // Continue here claims the tree via Move::Continue and opens its resting page.
    let cont = phone.send(Input::ContinueTree(TreeId(bonsai_id)));
    assert!(cont.chrome.contains(&ChromeEffect::Reading(bonsai_id)));
    let local_trees = phone.views.trees().unwrap();
    assert!(local_trees.iter().any(|t| t.tree.id == TreeId(bonsai_id)));
    assert_eq!(phone.views.elsewhere().unwrap().len(), 1);

    // Direct page opening of a waiting page from another elsewhere tree claims and opens that page.
    let v3 = phone.type_address(BONSAI_MOBILE, AddressScope::NewTree);
    phone.load(v3, BONSAI_MOBILE);
    let doc3 = phone
        .frame
        .as_ref()
        .unwrap()
        .showing
        .as_ref()
        .unwrap()
        .document
        .unwrap();
    phone.send(Input::OfferLink {
        from: doc3,
        url: url(FIXTURE),
        text: "Fixture".into(),
    });
    phone.send(Input::ChooseLink {
        offer: phone.views.serial,
        choice: LinkChoice::Later,
    });
    let mobile_root = phone.id(BONSAI_MOBILE);
    let fixture_waiting = phone.id(FIXTURE);
    mark_tree_elsewhere(&mut phone, TreeId(mobile_root), desktop);

    let open_waiting = phone.send(Input::OpenTree {
        tree: TreeId(mobile_root),
        page: Some(fixture_waiting),
    });
    assert!(open_waiting
        .chrome
        .contains(&ChromeEffect::Reading(fixture_waiting)));
    let issued = phone.ack();
    assert!(issued
        .iter()
        .any(|(_, op)| matches!(op, Operation::LoadUrl(u) if u.as_str() == FIXTURE)));
}

#[test]
fn shelf_cards_in_library_and_start_expose_open_on_device_name() {
    let mut phone = Phone::new();
    let desktop = DeviceId(ulid::Ulid::new());
    register_device(
        &phone,
        desktop,
        "Padman",
        "desktop",
        Some(1_700_000_000_000),
    );

    let v1 = phone.type_address(BONSAI, AddressScope::NewTree);
    phone.load(v1, BONSAI);
    phone.title(v1, BONSAI, "Bonsai");
    let bonsai_id = phone.id(BONSAI);

    let v2 = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(v2, EXAMPLE);
    phone.title(v2, EXAMPLE, "Example");
    let example_id = phone.id(EXAMPLE);

    // Shelve EXAMPLE locally (open_on = None), and mark BONSAI as shelved + open on Padman.
    phone.send(Input::TreeAct {
        tree: TreeId(example_id),
        act: TreeAct::Shelve,
    });
    mark_shelf_open_on(&mut phone, TreeId(bonsai_id), desktop);

    let shelf = phone
        .views
        .library(LibraryQuery {
            place: LibraryPlace::Shelf,
            text: String::new(),
            limit: 50,
        })
        .unwrap()();
    let rows = &shelf.sections[0].rows;
    let bonsai_row = rows
        .iter()
        .find(|r| r.tree.id == TreeId(bonsai_id))
        .unwrap();
    let example_row = rows
        .iter()
        .find(|r| r.tree.id == TreeId(example_id))
        .unwrap();
    assert_eq!(bonsai_row.open_on.as_deref(), Some("Padman"));
    assert_eq!(example_row.open_on, None);

    let start = phone.views.start().unwrap();
    let bonsai_card = start
        .shelf
        .iter()
        .find(|c| c.tree.id == TreeId(bonsai_id))
        .unwrap();
    assert_eq!(bonsai_card.open_on.as_deref(), Some("Padman"));
    assert_eq!(start.elsewhere.len(), 1);
    assert_eq!(start.elsewhere[0].device_name, "Padman");
    assert!(start.elsewhere[0].trees[0].saved);
}

#[cfg(feature = "sync")]
#[test]
fn installation_from_id_hashes_platform_id_and_rejects_blank() {
    let dir = tempfile::tempdir().unwrap();
    assert!(crate::sync::Installation::from_id("", dir.path()).is_none());
    assert!(crate::sync::Installation::from_id("   ", dir.path()).is_none());
    let a1 = crate::sync::Installation::from_id("android-abc", dir.path()).unwrap();
    let a2 = crate::sync::Installation::from_id("  android-abc ", dir.path()).unwrap();
    let b = crate::sync::Installation::from_id("android-xyz", dir.path()).unwrap();
    assert_eq!(a1, a2);
    assert_ne!(a1, b);
}

#[cfg(all(feature = "sync", not(target_os = "android")))]
#[test]
fn views_with_sync_pulls_elsewhere_continues_here_and_retires_remote_delete() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use canopy_sync_server::config::{Config, ConfigFile, ServerHashParams, SignupMode};
    use canopy_sync_server::crypto::ServerSecret;
    use canopy_sync_server::routes::AppState;
    use canopy_sync_server::store::Store;

    use crate::secret::Secret;
    use crate::sync::{DeviceLabel, FileSecret, Installation, Request, Start, State, Sync};

    let server_dir = tempfile::tempdir().unwrap();
    let mut config = Config::from_parts(
        server_dir.path().to_path_buf(),
        ConfigFile {
            signup: SignupMode::Open,
            ..Default::default()
        },
    );
    config.server_hash = ServerHashParams {
        m_kib: 256,
        t: 1,
        p: 1,
    };
    let store = Store::open(&server_dir.path().join("sync.sqlite3")).unwrap();
    let secret = ServerSecret::load_or_create(&server_dir.path().join("server.secret")).unwrap();
    let app_state = AppState::new(config, store, secret).unwrap();
    let (addr_tx, addr_rx) = std::sync::mpsc::channel();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let server_handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let _ = addr_tx.send(addr);
            let _ = canopy_sync_server::serve(listener, app_state, async {
                let _ = stop_rx.await;
            })
            .await;
        });
    });
    let server_url = Url::parse(&format!("http://{}", addr_rx.recv().unwrap())).unwrap();

    // Desktop device creates a tree with a root page and signs up.
    let desktop_dir = tempfile::tempdir().unwrap();
    let mut desktop_browser = Browser::open(&desktop_dir.path().join("forest.sqlite3")).unwrap();
    let mut nav = crate::browser::Navigation::default();
    let root_url = url(BONSAI);
    desktop_browser
        .navigate(&mut nav, root_url.clone(), NavigationTarget::Root)
        .unwrap();
    let ticket = nav.pending_ticket().unwrap();
    nav.started(ticket);
    desktop_browser
        .commit_load(&mut nav, ticket, root_url, Visibility::Selected)
        .unwrap();
    let doc = nav.current.clone().unwrap();
    let root_id = doc.visit;
    desktop_browser
        .title_for_document(&nav, &doc, "Desktop Bonsai")
        .unwrap();

    let desktop_woke = Arc::new(AtomicBool::new(false));
    let dw = desktop_woke.clone();
    let desktop_sync = Sync::start(Start {
        device: DeviceLabel {
            name: "Desktop Box".into(),
            kind: DeviceKind::Desktop,
        },
        secrets: Box::new(FileSecret::for_data_dir(desktop_dir.path())),
        wake: Arc::new(move || dw.store(true, Ordering::SeqCst)),
        installation: Installation::from_id("desktop-1", desktop_dir.path()),
    });
    desktop_sync.request(Request::SignUp {
        server: server_url.clone(),
        email: "alice@example.org".into(),
        password: Secret::new("correct-horse-battery".into()),
        invite: None,
    });

    let wait_desktop =
        |pred: &dyn Fn(&Sync, &mut Browser) -> bool, sync: &Sync, browser: &mut Browser| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                sync.pump(browser);
                if pred(sync, browser) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("desktop timed out, status={:?}", sync.status());
        };
    wait_desktop(
        &|s, _| matches!(s.status().state, State::UpToDate { .. }),
        &desktop_sync,
        &mut desktop_browser,
    );

    // Phone (`Views::with_sync`) signs in and pulls the desktop tree.
    let phone_dir = tempfile::tempdir().unwrap();
    let phone_db = phone_dir.path().join("forest.sqlite3");
    let phone_woke = Arc::new(AtomicBool::new(false));
    let pw = phone_woke.clone();
    let mut phone = Phone {
        views: Views::with_sync(
            Browser::open(&phone_db).unwrap(),
            Start {
                device: DeviceLabel {
                    name: "Pixel 8".into(),
                    kind: DeviceKind::Phone,
                },
                secrets: Box::new(FileSecret::for_data_dir(phone_dir.path())),
                wake: Arc::new(move || pw.store(true, Ordering::SeqCst)),
                installation: Installation::from_id("android-1", phone_dir.path()),
            },
        )
        .unwrap(),
        db: phone_db,
        _dir: phone_dir,
        lists: BTreeMap::new(),
        pending: Vec::new(),
        shown: None,
        frame: None,
        clock: 1_000,
        listener: false,
    };
    phone.send(Input::Resume);
    phone.views.sync_request(Request::SignIn {
        server: server_url,
        email: "alice@example.org".into(),
        password: Secret::new("correct-horse-battery".into()),
    });

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        assert!(
            Instant::now() < deadline,
            "phone timed out waiting for elsewhere tree, status={:?}",
            phone.views.sync_status()
        );
        let _ = phone.views.sync_pump().unwrap();
        if !phone.views.elsewhere().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    let groups = phone.views.elsewhere().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].device_name, "Desktop Box");
    assert_eq!(groups[0].trees[0].tree.id, TreeId(root_id));

    // Phone continues the tree here and loads its page into a live WebView.
    phone.send(Input::ContinueTree(TreeId(root_id)));
    let issued = phone.ack();
    assert_eq!(issued.len(), 1);
    let phone_view = issued[0].0;
    phone.load(phone_view, BONSAI);
    assert_eq!(phone.shown, Some(phone_view));
    phone.views.sync_request(Request::SyncNow);

    // Desktop deletes the tree and pushes immediately.
    desktop_browser.delete_branch(root_id).unwrap();
    desktop_sync.poke();
    desktop_sync.request(Request::SyncNow);
    let mut retired = false;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        desktop_sync.pump(&mut desktop_browser);
        let pumped = phone.views.sync_pump().unwrap();
        if pumped
            .update
            .engine
            .contains(&EngineEffect::Retire(phone_view))
        {
            assert!(pumped
                .update
                .engine
                .contains(&EngineEffect::ForgetPages(vec![root_id])));
            assert!(pumped
                .update
                .frame
                .as_ref()
                .is_some_and(|f| f.showing.is_none()));
            retired = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        retired,
        "remote deletion retires the live WebView via Applied.removed"
    );

    drop(desktop_sync);
    drop(phone);
    let _ = stop_tx.send(());
    let _ = server_handle.join();
}
