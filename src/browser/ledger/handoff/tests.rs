use crate::browser::ledger::exchange::{assert_converged, full_exchange, Device, Sim};
use crate::browser::ledger::{decode_outgoing, Disconnect, Field, Pass, Value};
use crate::browser::{DeviceId, Move, Slot, TreeId, VisitId};

fn tabs(device: &Device) -> Vec<(VisitId, bool, VisitId)> {
    device
        .b
        .tree_states()
        .unwrap()
        .into_iter()
        .filter(|tree| tree.place().is_tab())
        .map(|tree| (tree.root.root(), tree.place().pinned(), tree.last_visit))
        .collect()
}

#[test]
fn absent_cancelled_and_unbound_handoffs_do_nothing() {
    let pass = Pass::for_test();
    let sim = Sim::new();
    let mut profile = sim.device("profile", 0);
    profile.enroll();
    assert_eq!(profile.b.settle_tab_handoff(&pass).unwrap(), None);
    profile.b.cancel_tab_handoff(&pass).unwrap();
    assert!(!profile
        .b
        .connection
        .prepare("SELECT 1 FROM sqlite_schema WHERE name = 'sync_tab_handoff'")
        .unwrap()
        .exists([])
        .unwrap());
    assert_eq!(profile.b.prepare_tab_handoff(&pass).unwrap(), 0);
    let root = profile.add_root("https://open.test/");
    profile.push();
    assert_eq!(profile.b.prepare_tab_handoff(&pass).unwrap(), 1);
    profile.b.cancel_tab_handoff(&pass).unwrap();
    profile.b.cancel_tab_handoff(&pass).unwrap();
    let mut copy = profile.clone_as("cancelled");
    assert_eq!(copy.b.settle_tab_handoff(&pass).unwrap(), None);
    assert_eq!(copy.tree(root).unwrap().holder, Some(profile.id()));

    profile.b.prepare_tab_handoff(&pass).unwrap();
    profile
        .b
        .ledger_unbind(&pass, Disconnect::SignedOut)
        .unwrap();
    profile.enroll();
    assert_eq!(profile.b.settle_tab_handoff(&pass).unwrap(), None);
    assert_eq!(profile.tree(root).unwrap().holder, Some(profile.id()));
    profile.check();
}

#[test]
fn reenrollment_restores_order_pins_rests_and_selection_once_across_restarts() {
    let pass = Pass::for_test();
    let sim = Sim::new();
    let mut gtk = sim.device("gtk", 0);
    let first = gtk.commit_root("https://first.test/", "");
    let second = gtk.add_root("https://second.test/");
    let pinned = gtk.add_root("https://pinned.test/");
    let selected = gtk
        .commit_child(first, "https://first.test/child", "")
        .unwrap();
    gtk.b
        .place_tree(TreeId(first), Move::Tabs(Slot::End))
        .unwrap();
    gtk.b.place_tree(TreeId(pinned), Move::Pin(true)).unwrap();
    gtk.push();
    let original = gtk.tree_row(first, "holder").unwrap().1;
    let stream = sim.server(|s| s.streams[&gtk.id()].clone());
    assert_eq!(gtk.b.prepare_tab_handoff(&pass).unwrap(), 3);
    assert_eq!(gtk.b.settle_tab_handoff(&pass).unwrap(), None);
    assert!(gtk.quiet());

    let mut copy = gtk.clone_as("gpui");
    assert!(tabs(&copy).is_empty());
    copy.pull();
    copy.b.show_start().unwrap();
    copy.b
        .connection
        .execute(
            "UPDATE tree_state SET last_visit_id = root_id WHERE root_id = ?1",
            [first.to_string()],
        )
        .unwrap();
    let saved = copy.backup();
    drop(copy);
    let mut copy = sim.open_file("gpui", saved.path);
    assert_eq!(copy.b.settle_tab_handoff(&pass).unwrap(), Some((3, 0)));
    let expected = vec![
        (pinned, true, pinned),
        (second, false, second),
        (first, false, selected),
    ];
    assert_eq!(tabs(&copy), expected);
    assert_eq!(copy.b.snapshot().unwrap().current, Some(selected));
    assert!(copy.tree_row(first, "holder").unwrap().1 > original);
    let batch = copy.b.ledger_take_batch(&pass).unwrap().unwrap();
    let (device, seq, _, _, rows) = decode_outgoing(&batch).unwrap();
    assert_eq!((device, seq), (copy.id(), 1));
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert_eq!(row.field, Some(Field::Holder));
        assert_eq!(row.stamp.device, copy.id());
        assert_eq!(row.value, Value::Device(copy.id()));
    }
    let saved = copy.backup();
    drop(copy);
    let mut copy = sim.open_file("gpui", saved.path);
    assert_eq!(copy.b.settle_tab_handoff(&pass).unwrap(), None);
    assert_eq!(tabs(&copy), expected);
    assert_eq!(copy.b.ledger_unacked(&pass).unwrap(), vec![batch]);
    assert_eq!(copy.push(), 1);
    assert_eq!(sim.server(|s| s.streams[&gtk.id()].clone()), stream);
    gtk.pull();
    assert_converged(&[&gtk, &copy]);
    assert!(tabs(&gtk).is_empty());
    let later = gtk.add_root("https://gtk.test/new");
    gtk.push();
    copy.pull();
    assert_eq!(copy.tree(later).unwrap().holder, Some(gtk.id()));
    assert_eq!(tabs(&copy), expected);
}

#[test]
fn pull_skips_transferred_released_reclaimed_deleted_and_replaced_trees() {
    let pass = Pass::for_test();
    let sim = Sim::new();
    let mut gtk = sim.device("gtk", 0);
    let mut phone = sim.device("phone", 0);
    let moved = gtk.add_root("https://moved.test/");
    let closed = gtk.add_root("https://closed.test/");
    let reclaimed = gtk.add_root("https://reclaimed.test/");
    let deleted = gtk.add_root("https://deleted.test/");
    let replaced = gtk.add_root("https://replaced.test/");
    let kept = gtk.commit_root("https://kept.test/", "");
    let child = gtk
        .commit_child(kept, "https://kept.test/child", "")
        .unwrap();
    full_exchange(&mut [&mut gtk, &mut phone]);
    assert_eq!(gtk.b.prepare_tab_handoff(&pass).unwrap(), 6);
    let mut copy = gtk.clone_as("gpui");
    let local = copy.commit_root("https://gpui.test/", "");
    sim.advance(1000);
    assert!(phone.continue_here(moved));
    assert!(gtk.settle(closed));
    assert!(gtk.settle(reclaimed));
    assert!(gtk.open_tree(reclaimed));
    assert!(gtk.delete(deleted));
    assert!(gtk.attach(replaced, kept));
    assert!(gtk.detach(replaced));
    assert!(gtk.read(kept));
    assert!(gtk.delete(child));
    let later = gtk.add_root("https://later.test/");
    gtk.push();
    phone.push();
    copy.pull();
    assert_eq!(copy.b.settle_tab_handoff(&pass).unwrap(), Some((1, 5)));
    assert_eq!(
        tabs(&copy),
        vec![(local, false, local), (kept, false, kept)]
    );
    assert_eq!(copy.b.snapshot().unwrap().current, Some(local));
    assert_eq!(copy.tree(moved).unwrap().holder, Some(phone.id()));
    assert_eq!(copy.tree(closed).unwrap().holder, None);
    assert!(!copy.has(deleted));
    for root in [reclaimed, replaced, later] {
        assert_eq!(copy.tree(root).unwrap().holder, Some(gtk.id()));
    }
    assert_eq!(copy.b.settle_tab_handoff(&pass).unwrap(), None);
    full_exchange(&mut [&mut gtk, &mut copy, &mut phone]);
    assert_converged(&[&gtk, &copy, &phone]);
}

#[test]
fn a_different_account_consumes_the_handoff_without_claims() {
    let pass = Pass::for_test();
    let sim = Sim::new();
    let mut profile = sim.device("profile", 0);
    let root = profile.add_root("https://example.test/");
    profile.push();
    let source = profile.id();
    profile.b.prepare_tab_handoff(&pass).unwrap();
    profile
        .b
        .ledger_reenroll_bound(
            &pass,
            "other-account",
            None,
            DeviceId(ulid::Ulid::new()),
            false,
            None,
        )
        .unwrap();
    assert_eq!(profile.b.settle_tab_handoff(&pass).unwrap(), Some((0, 1)));
    assert_eq!(profile.b.settle_tab_handoff(&pass).unwrap(), None);
    assert_eq!(profile.tree(root).unwrap().holder, Some(source));
    assert!(profile.b.ledger_take_batch(&pass).unwrap().is_none());
    profile.check();
}

#[test]
fn failed_settlement_rolls_back_claims_and_keeps_the_handoff_for_retry() {
    let pass = Pass::for_test();
    let sim = Sim::new();
    let mut gtk = sim.device("gtk", 0);
    let root = gtk.commit_root("https://example.test/", "");
    gtk.push();
    gtk.b.prepare_tab_handoff(&pass).unwrap();
    let mut copy = gtk.clone_as("gpui");
    copy.pull();
    copy.b
        .connection
        .execute_batch(
            "CREATE TEMP TRIGGER fail_selection BEFORE UPDATE OF current_id ON session
             BEGIN SELECT RAISE(ABORT, 'selection interrupted'); END;",
        )
        .unwrap();
    assert!(copy.b.settle_tab_handoff(&pass).is_err());
    assert_eq!(copy.tree_row(root, "holder"), gtk.tree_row(root, "holder"));
    assert!(tabs(&copy).is_empty());
    assert!(copy.quiet());
    let saved = copy.backup();
    drop(copy);
    let mut copy = sim.open_file("gpui", saved.path);
    assert_eq!(copy.b.settle_tab_handoff(&pass).unwrap(), Some((1, 0)));
    assert_eq!(tabs(&copy), vec![(root, false, root)]);
    copy.check();
}
