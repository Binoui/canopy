use crate::blocking::{MobileBlocking, RequestBlocker, Settings, SETTINGS_FILE};

use super::*;

fn phone_with_blocking() -> (Phone, RequestBlocker) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forest.sqlite3");
    let (prefs, blocker, _refresher) =
        MobileBlocking::open_with_sources(dir.path(), Vec::new()).into_parts();
    let mut phone = Phone {
        views: Views::new(Browser::open(&db).unwrap()).with_blocking(prefs),
        db,
        _dir: dir,
        lists: BTreeMap::new(),
        pending: Vec::new(),
        shown: None,
        frame: None,
        clock: 1_000,
        listener: false,
    };
    phone.send(Input::Resume);
    (phone, blocker)
}

#[test]
fn set_blocking_persists_without_reloading() {
    let (mut phone, _blocker) = phone_with_blocking();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);

    let frame = phone.frame.as_ref().unwrap();
    assert!(frame.blocking.on);
    assert_eq!(frame.showing.as_ref().unwrap().site_blocking, Some(true));

    let off = phone.send(Input::SetBlocking(false));
    assert!(off.engine.is_empty(), "global toggle must not reload");
    let frame = off
        .frame
        .expect("frame updates when global blocking turns off");
    assert!(!frame.blocking.on);
    assert_eq!(frame.showing.as_ref().unwrap().site_blocking, None);
    assert!(!Settings::load(&phone._dir.path().join(SETTINGS_FILE)).on);

    let on = phone.send(Input::SetBlocking(true));
    assert!(on.engine.is_empty(), "global toggle must not reload");
    let frame = on
        .frame
        .expect("frame updates when global blocking turns on");
    assert!(frame.blocking.on);
    assert_eq!(frame.showing.as_ref().unwrap().site_blocking, Some(true));
}

#[test]
fn set_site_blocking_reloads_with_guard_and_rejects_stale_document() {
    let (mut phone, _blocker) = phone_with_blocking();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);

    let doc = phone.showing().document.expect("committed document");
    let update = phone.send(Input::SetSiteBlocking {
        document: doc,
        on: false,
    });
    assert_eq!(
        update
            .frame
            .as_ref()
            .unwrap()
            .showing
            .as_ref()
            .unwrap()
            .site_blocking,
        Some(false)
    );
    assert!(
        update.engine.iter().any(|effect| matches!(
            effect,
            EngineEffect::Issue {
                view: target,
                operation: Operation::Reload { expected },
                ..
            } if *target == view && expected.as_str() == EXAMPLE
        )),
        "expected guarded reload after site blocking change: {:?}",
        update.engine
    );

    let issued = phone.ack();
    assert_eq!(issued.len(), 1);
    phone.start(view, EXAMPLE);
    phone.history_changed(view);
    phone.finish(view, EXAMPLE);
    let refreshed_doc = phone.showing().document.expect("new document generation");
    assert_ne!(refreshed_doc, doc);

    let stale = phone.send(Input::SetSiteBlocking {
        document: doc,
        on: true,
    });
    assert!(stale.engine.is_empty(), "stale document must not reload");
    assert!(
        stale.frame.is_none(),
        "stale document must not change prefs"
    );
    assert_eq!(phone.showing().site_blocking, Some(false));

    let noop = phone.send(Input::SetSiteBlocking {
        document: refreshed_doc,
        on: false,
    });
    assert!(
        noop.engine.is_empty(),
        "unchanged site setting must not reload"
    );
    assert!(noop.frame.is_none());

    let reenabled = phone.send(Input::SetSiteBlocking {
        document: refreshed_doc,
        on: true,
    });
    assert_eq!(
        reenabled
            .frame
            .as_ref()
            .unwrap()
            .showing
            .as_ref()
            .unwrap()
            .site_blocking,
        Some(true)
    );
    assert!(reenabled.engine.iter().any(|effect| matches!(
        effect,
        EngineEffect::Issue {
            operation: Operation::Reload { expected },
            ..
        } if expected.as_str() == EXAMPLE
    )));
}

#[test]
fn set_site_blocking_is_ignored_while_global_blocking_is_off() {
    let (mut phone, _blocker) = phone_with_blocking();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    let doc = phone.showing().document.expect("committed document");

    phone.send(Input::SetBlocking(false));
    let ignored = phone.send(Input::SetSiteBlocking {
        document: doc,
        on: false,
    });
    assert!(ignored.engine.is_empty());
    assert!(ignored.frame.is_none());
    assert!(Settings::load(&phone._dir.path().join(SETTINGS_FILE))
        .unblocked
        .is_empty());
}
