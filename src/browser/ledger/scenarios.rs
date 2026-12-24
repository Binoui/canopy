//! `design/model/scenarios.py` on the real store: one test per scenario, under the same name,
//! plus the hard cases of `merge.md` the model does not script.
//!
//! Already ported in PR 2, where the scenario is one device and SQL: `hlc_in_sql`
//! (columns.rs), the SQL halves of `gpt_migration_arrivals` and `gemini_1_close_reopen`
//! (columns.rs), `gpt_delete_open` and `sync_off_identity` (places.rs). Not ported:
//! `gemini_8_protocol`, which checks the server's endpoint list against its flows (PR 5).

use super::exchange::{
    assert_converged, full_exchange, live_ledger, pair, rows_of, synced_view, Device, Legacy,
    LegacyPage, LegacyTree, Rng, Sim, DAY, HOUR,
};
use std::path::Path;

use url::Url;

use super::{Incoming, Pass, Stamp, StreamHold, Value};
use crate::browser::places::{midpoint, shelf_key};
use crate::browser::{CaptureKind, CapturePayload, ForestScope, TreeId, VisitId};

fn only(d: &Device, address: &str) -> VisitId {
    let found = d.find(address);
    assert_eq!(
        found.len(),
        1,
        "{}: one page at {address}, got {found:?}",
        d.name
    );
    found[0]
}

fn titles(d: &Device, address: &str) -> Vec<String> {
    d.find(address)
        .into_iter()
        .map(|p| d.title(p).unwrap())
        .collect()
}

fn stamp_value(raw: &str) -> Stamp {
    match Value::decode("released", raw).unwrap().1 {
        Value::Stamp(s) => s,
        other => panic!("not a stamp: {other:?}"),
    }
}

fn same_stamp(a: Stamp, b: Stamp) -> bool {
    (a.ms, a.n, a.device) == (b.ms, b.n, b.device)
}

fn two_trees_legacy(sim: &Sim) -> Legacy {
    let page =
        |key: &str, parent: Option<&str>, address: &str, title: &str, created, opened| LegacyPage {
            key: key.to_owned(),
            parent: parent.map(str::to_owned),
            url: address.to_owned(),
            title: title.to_owned(),
            created,
            opened,
        };
    let tab = |root: &str| LegacyTree {
        root: root.to_owned(),
        place: "tab",
        at: 1000,
        name: None,
    };
    Legacy::build(
        sim,
        &[
            page("s", None, "https://s.test/", "S", 1000, Some(1000)),
            page("q", None, "https://q.test/", "Q", 1000, Some(1001)),
            page("p", Some("s"), "https://p.test/", "P", 2000, Some(2000)),
        ],
        &[tab("s"), tab("q")],
        &[("s".into(), 1000), ("q".into(), 1001), ("p".into(), 2000)],
    )
}

// ---- R1: undo restores a fresh copy; a gone id is gone for good. ---------------------------

#[test]
fn gpt_birth_undo() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let r = a.commit_root("https://root.test/", "Root");
    a.push();
    b.pull();
    let p = a.commit_child(r, "https://new.test/", "new page").unwrap();
    assert!(a.delete(p));
    a.push();
    assert!(a.undo());
    a.push();
    b.pull();
    for d in [&a, &b] {
        assert!(!d.has(p), "{}: the old id stays gone", d.name);
        assert_eq!(d.row(&format!("p:{p}"), "gone").unwrap().0, "true");
    }
    let p2 = only(&a, "https://new.test/");
    for field in ["born", "parent", "url"] {
        assert!(
            a.row(&format!("p:{p2}"), field).is_some(),
            "the copy carries {field}"
        );
    }
    assert_eq!(b.find("https://new.test/"), vec![p2]);
    assert_eq!(b.parent(p2), Some(r));
    assert_eq!(b.title(p2).unwrap(), "new page");
    assert_converged(&[&a, &b]);
}

#[test]
fn gpt_two_undos() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let r = a.commit_root("https://root.test/", "");
    let p = a.commit_child(r, "https://page.test/", "page").unwrap();
    a.read(r);
    full_exchange(&mut [&mut a, &mut b]);
    assert!(a.delete(p) && b.delete(p));
    a.push();
    b.push();
    a.pull();
    b.pull();
    assert!(a.undo() && b.undo(), "each device undoes its own delete");
    full_exchange(&mut [&mut a, &mut b]);
    for d in [&a, &b] {
        let copies = d.find("https://page.test/");
        assert_eq!(
            copies.len(),
            2,
            "{}: both restored copies are visible",
            d.name
        );
        assert!(!copies.contains(&p), "{}: the old id is gone", d.name);
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn gpt_compact_undo() {
    let (sim, mut a, mut b) = pair((0, 0));
    let r = a.commit_root("https://root.test/", "");
    let p = a.commit_child(r, "https://page.test/", "original").unwrap();
    a.read(r);
    full_exchange(&mut [&mut a, &mut b]);
    assert!(a.delete(p));
    a.push();
    assert!(b.set_title(p, "updated"));
    b.push();
    b.pull();
    b.take_snapshot();
    a.pull();
    assert!(a.undo());
    let mut c = sim.device("C", 0);
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    for d in [&a, &b, &c] {
        let copy = only(d, "https://page.test/");
        assert_ne!(copy, p);
        assert_eq!(
            d.title(copy).unwrap(),
            "original",
            "{}: the restored copy is what the deleter deleted",
            d.name
        );
    }
    assert_converged(&[&a, &b, &c]);
}

#[test]
fn gemini_3b_snapshot_undo() {
    let (sim, mut a, mut b) = pair((0, 0));
    let r = a.commit_root("https://p1.test/", "Old");
    a.push();
    b.pull();
    let q = a.commit_child(r, "https://p1child.test/", "Old").unwrap();
    a.read(r);
    full_exchange(&mut [&mut a, &mut b]);
    assert!(b.set_title(q, "New"));
    b.push();
    assert!(a.delete(q));
    a.push();
    b.pull();
    b.take_snapshot();
    a.pull();
    assert!(a.undo());
    a.push();
    let mut c = sim.device("C", 0);
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    for d in [&a, &b, &c] {
        assert_eq!(
            titles(d, "https://p1child.test/"),
            vec!["Old"],
            "{}",
            d.name
        );
    }
    assert_converged(&[&a, &b, &c]);
}

#[test]
fn gemini_4_delete_stamp_undo() {
    let (sim, mut a, mut b) = pair((0, 0));
    let r = a.commit_root("https://p1.test/", "Original");
    a.push();
    b.pull();
    sim.advance(10);
    assert!(a.set_title(r, "EditedBeforeDelete"));
    assert!(a.delete(r));
    a.push();
    assert!(a.undo());
    a.check();
    full_exchange(&mut [&mut a, &mut b]);
    assert_eq!(titles(&a, "https://p1.test/"), vec!["EditedBeforeDelete"]);
    assert_converged(&[&a, &b]);

    let (_sim, mut a, mut b) = pair((0, 0));
    let p = a.commit_root("https://pnew.test/", "BrandNew");
    assert!(a.delete(p));
    a.push();
    assert!(a.undo());
    a.check();
    full_exchange(&mut [&mut a, &mut b]);
    assert_eq!(titles(&b, "https://pnew.test/"), vec!["BrandNew"]);
    assert_converged(&[&a, &b]);
}

#[test]
fn gemini_5b_undo_keeps_remote_records() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let u = a.commit_root("https://u.test/", "U");
    full_exchange(&mut [&mut a, &mut b]);
    assert!(b.rename(u, Some("named on B")));
    assert!(b.continue_here(u));
    full_exchange(&mut [&mut a, &mut b]);
    let old_life = a.tree(u).unwrap().life;
    let records = |d: &Device| -> Vec<String> {
        live_ledger(d)
            .into_iter()
            .filter(|l| l.starts_with(&format!("t:{old_life} ")))
            .collect()
    };
    let before = records(&a);
    assert!(a.delete(u));
    assert!(a.undo());
    assert_eq!(
        records(&a),
        before,
        "the undo writes a new life and leaves the old one's records alone"
    );
    full_exchange(&mut [&mut a, &mut b]);
    let u2 = only(&b, "https://u.test/");
    let tree = b.tree(u2).unwrap();
    assert_eq!(tree.name.as_deref(), Some("named on B"));
    assert_ne!(tree.life, old_life);
    assert_converged(&[&a, &b]);

    // Enrolled between the delete and the undo: the restored tab is held by the new id.
    let sim = Sim::new();
    let mut a = sim.device("A", 0);
    let w = a.commit_root("https://w.test/", "W");
    assert!(a.delete(w));
    let provisional = a.id();
    a.push();
    assert_ne!(
        a.id(),
        provisional,
        "enrolled between the delete and the undo"
    );
    assert!(a.undo());
    let w2 = only(&a, "https://w.test/");
    let tree = a.tree(w2).unwrap();
    assert_eq!(tree.holder, Some(a.id()));
    assert_eq!(tree.place, "tab");
    a.check();
}

// ---- R2: a live page whose parent is gone becomes a root. ----------------------------------

#[test]
fn gpt_migration_born() {
    let sim = Sim::new();
    let legacy = two_trees_legacy(&sim);
    let moved = legacy.with_parent(&sim, "p", "q");
    let (p, q) = (legacy.ids["p"], legacy.ids["q"]);
    let mut a = sim.migrate("A", &legacy);
    let mut b = sim.migrate("B", &moved);
    a.push();
    b.push();
    assert!(a.delete(q));
    a.push();
    let mut c1 = sim.device("C1", 0);
    let mut c2 = sim.device("C2", 0);
    c1.pull_only(&[a.id()]);
    c1.pull();
    c2.pull_only(&[b.id()]);
    c2.pull();
    assert_eq!(
        synced_view(&c1),
        synced_view(&c2),
        "both delivery orders show the same forest"
    );
    full_exchange(&mut [&mut a, &mut b, &mut c1, &mut c2]);
    for d in [&a, &b, &c1, &c2] {
        assert!(d.has(p), "{}: the page survives", d.name);
    }
    assert_converged(&[&a, &b, &c1, &c2]);
}

/// Rust takes a drag only into a tree that is a tab here (moves.rs:180), so B presses
/// Continue here on G before dragging X into it.
#[test]
fn gemini_3a_snapshot_orphan() {
    let (sim, mut a, mut b) = pair((0, 0));
    let g = a.commit_root("https://g.test/", "ToBeDeleted");
    let x = a.commit_root("https://x.test/", "ImportantWork");
    a.push();
    b.pull();
    assert!(a.delete(g));
    a.take_snapshot();
    assert!(b.continue_here(g), "a drag lands only in a tab here");
    assert!(b.attach(x, g));
    b.push();
    a.pull();
    b.pull();
    let mut c = sim.device("C", 0);
    c.pull();
    for d in [&a, &b, &c] {
        assert!(d.has(x), "{}: X survives", d.name);
        assert_eq!(d.parent(x), None, "{}: X is its own tree", d.name);
    }
    assert!(
        c.row(&format!("p:{g}"), "born").is_none(),
        "C never saw G's birth and still agrees"
    );
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert_converged(&[&a, &b, &c]);
}

/// B presses Continue here on G first, as in `gemini_3a_snapshot_orphan`.
#[test]
fn gemini_7_rescue_chain() {
    let (sim, mut a, mut b) = pair((0, 0));
    let g = a.commit_root("https://g.test/", "");
    let x = a.commit_root("https://x.test/", "");
    let y = a.commit_root("https://y.test/", "");
    a.push();
    b.pull();
    assert!(a.delete(g));
    a.push();
    assert!(b.continue_here(g), "a drag lands only in a tab here");
    assert!(b.attach(x, g));
    assert!(b.attach(y, x));
    b.push();
    let mut c = sim.device("C", 0);
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    for d in [&a, &b, &c] {
        assert_eq!(d.parent(x), None, "{}: X rooted", d.name);
        assert_eq!(d.parent(y), Some(x), "{}: Y kept under X", d.name);
    }
    let rows = a.ledger_rows();
    for i in 0..20 {
        let mut shuffled = rows.clone();
        Rng::new(i).shuffle(&mut shuffled);
        let mut fresh = sim.device(&format!("S{i}"), 0);
        fresh.remerge(&shuffled);
        assert_eq!(fresh.parent(y), Some(x), "any order gives the same forest");
        assert_eq!(fresh.parent(x), None, "any order gives the same forest");
    }
    assert_converged(&[&a, &b, &c]);
}

// ---- R3: close then reopen within one pump. ------------------------------------------------

#[test]
fn gpt_reopens() {
    let (sim, mut a, mut b) = pair((0, 0));
    let r = a.commit_root("https://t.test/", "");
    a.push();
    b.pull();
    let claim1 = a.tree_row(r, "holder").unwrap().1;
    sim.advance(10);
    assert!(a.settle(r));
    sim.advance(1);
    assert!(a.open_tree(r));
    a.check();
    a.push();
    b.pull();
    for d in [&a, &b] {
        let claim = d.tree_row(r, "holder").unwrap().1;
        let released = stamp_value(&d.tree_row(r, "released").unwrap().0);
        assert!(
            same_stamp(released, claim1),
            "the release names the old claim"
        );
        assert!(claim > claim1);
        assert_eq!(d.tree(r).unwrap().holder, Some(a.id()));
    }
    assert_eq!(a.tree(r).unwrap().place, "tab");
    assert_eq!(b.tree(r).unwrap().place, "elsewhere");
    assert_converged(&[&a, &b]);
}

#[test]
fn gemini_1_close_reopen() {
    for first in ["settle", "save"] {
        let (_sim, mut a, mut b) = pair((0, 0));
        let r = a.commit_root("https://t.test/", "");
        a.push();
        b.pull();
        assert!(match first {
            "settle" => a.settle(r),
            _ => a.save(r, None),
        });
        assert!(a.open_tree(r));
        a.check();
        assert_eq!(a.tree(r).unwrap().place, "tab", "{first} then reopen");
        a.push();
        b.pull();
        a.check();
        b.check();
        assert_eq!(
            b.tree(r).unwrap().holder,
            Some(a.id()),
            "{first} then reopen"
        );
    }
}

// ---- R4: a proper HLC. Receive always advances; far-future items wait. ----------------------

#[test]
fn gpt_future_clock() {
    let (sim, mut a, mut b) = pair((9 * DAY, 0));
    let r = a.commit_root("https://t.test/", "old");
    a.push();
    b.pull();
    assert!(!b.has(r), "a far-future item waits");
    assert!(
        matches!(b.status.get(&a.id()), Some(StreamHold::ClockAhead { .. })),
        "and says so"
    );
    let first = sim.server(|s| s.streams[&a.id()][0].clone());
    let first_rows = rows_of(&first);
    sim.advance(8 * DAY + HOUR);
    b.pull();
    assert_eq!(b.title(r).unwrap(), "old");
    assert!(b.set_title(r, "new"));
    let newest = first_rows.iter().map(|a| a.stamp).max().unwrap();
    assert!(b.row(&format!("p:{r}"), "title").unwrap().1 > newest);
    b.push();
    a.pull();
    b.remerge(&first_rows);
    assert_eq!(a.title(r).unwrap(), "new");
    assert_eq!(
        b.title(r).unwrap(),
        "new",
        "the edit made after reading wins everywhere"
    );
    assert_converged(&[&a, &b]);

    let (sim, mut a, mut b) = pair((20 * HOUR, 0));
    let r = a.commit_root("https://t.test/", "old");
    a.push();
    b.pull();
    assert_eq!(b.title(r).unwrap(), "old");
    assert!(b.hlc().0 >= a.hlc().0, "receiving advances the clock");
    assert!(b.set_title(r, "new"));
    b.push();
    a.pull();
    let first = sim.server(|s| s.streams[&a.id()][0].clone());
    b.remerge(&rows_of(&first));
    assert_eq!(a.title(r).unwrap(), "new");
    assert_eq!(b.title(r).unwrap(), "new");
    assert_converged(&[&a, &b]);
}

#[test]
fn gemini_2_clock_skew() {
    let sim = Sim::new();
    let mut a = sim.device("A", 0);
    let mut b = sim.device("B", 8 * DAY);
    let mut c = sim.device("C", 0);
    let p = a.commit_root("https://p1.test/", "Original");
    a.push();
    b.pull();
    c.pull();
    assert!(b.set_title(p, "From B"));
    b.push();
    a.pull();
    assert!(matches!(
        a.status.get(&b.id()),
        Some(StreamHold::ClockAhead { .. })
    ));
    assert_eq!(a.title(p).unwrap(), "Original");
    assert!(a.set_title(p, "From A"));
    a.push();
    c.pull();
    b.pull();
    assert!(matches!(
        c.status.get(&b.id()),
        Some(StreamHold::ClockAhead { .. })
    ));
    sim.advance(7 * DAY + HOUR);
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    let seen: std::collections::BTreeSet<String> =
        [&a, &b, &c].iter().map(|d| d.title(p).unwrap()).collect();
    assert_eq!(seen.len(), 1);
    assert_converged(&[&a, &b, &c]);
    assert!(a.set_title(p, "From A, after seeing B"));
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    for d in [&a, &b, &c] {
        assert_eq!(
            d.title(p).unwrap(),
            "From A, after seeing B",
            "a later edit wins everywhere"
        );
    }
    assert_converged(&[&a, &b, &c]);
}

// ---- R5: sync off. The SQL halves are in places.rs. --------------------------------------

/// The forest a person sees, without ids: pages with their parent's address, and trees with
/// their place, order, name and resting page.
fn signature(d: &Device) -> Vec<String> {
    let url_of = |p: Option<VisitId>| p.map(|p| d.page(p).unwrap().url);
    let mut out: Vec<String> = d
        .pages()
        .into_iter()
        .map(|p| {
            let v = d.page(p).unwrap();
            format!(
                "page {} {:?} {} {:?} {:?} {:?} under {:?}",
                v.url,
                v.title,
                v.created_at,
                v.opened_at,
                v.later_at,
                v.dismissed_at,
                url_of(v.parent)
            )
        })
        .collect();
    let position = |r: VisitId| -> Option<i64> {
        d.b.connection
            .query_row(
                "SELECT position FROM tree_state WHERE root_id = ?1",
                [r.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    };
    out.extend(d.roots().into_iter().map(|r| {
        let t = d.tree(r).unwrap();
        format!(
            "tree {} {:?} {} {} at {:?} rests on {:?}",
            d.page(r).unwrap().url,
            t.name,
            t.library,
            t.place,
            position(r),
            url_of(Some(d.rest(r)))
        )
    }));
    out.sort();
    out
}

#[test]
fn gpt_delete_open() {
    let sim = Sim::new();
    let mut a = sim.device("A", 0);
    let r = a.commit_root("https://p.test/", "P");
    let before = signature(&a);
    assert!(a.delete(r));
    assert!(!a.has(r));
    assert!(a.undo());
    a.check();
    assert_eq!(
        signature(&a),
        before,
        "sync off: undo brings back the same forest"
    );
    assert!(!a.enrolled() && sim.server(|s| s.streams.is_empty()));
}

#[test]
fn gemini_5a_delete_any_place() {
    for place in ["tab", "shelf", "elsewhere"] {
        let (_sim, mut a, mut b) = pair((0, 0));
        let p = match place {
            "tab" => a.commit_root("https://p.test/", "P"),
            "shelf" => {
                let p = a.commit_root("https://p.test/", "P");
                assert!(a.save(p, None));
                p
            }
            _ => {
                let p = b.commit_root("https://p.test/", "P");
                full_exchange(&mut [&mut a, &mut b]);
                p
            }
        };
        assert_eq!(a.tree(p).unwrap().place, place);
        assert!(a.delete(p), "delete from {place}");
        assert!(!a.has(p));
        assert!(a.undo(), "undo from {place}");
        assert_eq!(a.find("https://p.test/").len(), 1);
        a.check();
    }
}

// ---- R6 to R11 -----------------------------------------------------------------------------

#[test]
fn gpt_no_rest() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let r = a.add_root("https://example.test/");
    a.push();
    b.pull();
    b.check();
    assert_eq!(b.rest(r), r, "the opened root is the resting page");
    assert_eq!(b.tree(r).unwrap().place, "elsewhere");
}

/// The exchange half; the SQL half (one uid across copies) is `columns::tests`.
#[test]
fn gpt_migration_arrivals() {
    let sim = Sim::new();
    let legacy = two_trees_legacy(&sim);
    let mut a = sim.migrate("A", &legacy);
    let mut b = sim.migrate("B", &legacy);
    full_exchange(&mut [&mut a, &mut b]);
    let arrivals = synced_view(&a)
        .into_iter()
        .filter(|l| l.starts_with("arrival: "))
        .count();
    assert_eq!(arrivals, 3, "each legacy arrival appears once");
    assert_converged(&[&a, &b]);
}

#[test]
fn gpt_tied_shelf() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let ta = a.commit_root("https://ta.test/", "");
    let tb = b.commit_root("https://tb.test/", "");
    let z = a.commit_root("https://z.test/", "");
    full_exchange(&mut [&mut a, &mut b]);
    assert!(a.save(ta, None) && b.save(tb, None));
    full_exchange(&mut [&mut a, &mut b]);
    let shelf = a.shelf();
    let (first, second) = (shelf[0], shelf[1]);
    assert_ne!(
        a.tree(first).unwrap().shelf_key,
        a.tree(second).unwrap().shelf_key,
        "concurrent saves never tie"
    );
    assert!(a.save(z, Some(1)));
    full_exchange(&mut [&mut a, &mut b]);
    for d in [&a, &b] {
        assert_eq!(
            d.shelf(),
            vec![first, z, second],
            "{}: Z lands between",
            d.name
        );
    }
    let mut rng = Rng::new(0);
    for _round in 0..30 {
        let mut keys: Vec<String> = Vec::new();
        for _ in 0..200 {
            let slot = rng.range(0, keys.len());
            let left = slot.checked_sub(1).map(|i| keys[i].clone());
            let right = keys.get(slot).cloned();
            let k = shelf_key(left.as_deref(), right.as_deref()).0;
            assert!(left.as_ref().is_none_or(|l| *l < k));
            assert!(right.as_ref().is_none_or(|r| k < *r));
            assert!(!k.ends_with('0'));
            let m = midpoint(left.as_deref().unwrap_or(""), right.as_deref());
            assert!(
                right.as_ref().is_none_or(|r| !r.starts_with(&m)),
                "a midpoint is never a prefix of its upper bound"
            );
            keys.insert(slot, k);
        }
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn gpt_aged_stream() {
    let sim = Sim::new();
    let mut old = sim.device("O", 0);
    let mut offline = sim.device("N", 0);
    offline.push();
    let r = old.commit_root("https://kept.test/", "kept");
    old.take_snapshot();
    sim.retire(old.id());
    sim.advance(32 * DAY);
    assert!(
        sim.server(|s| !s.streams[&old.id()].is_empty()),
        "a retired stream is still there"
    );
    offline.pull();
    assert_eq!(offline.title(r).unwrap(), "kept");
    assert_eq!(offline.tree(r).unwrap().place, "history");
    offline.check();
}

#[test]
fn gemini_6_batch_split_url() {
    let (sim, mut a, mut b) = pair((0, 0));
    let r = a.commit_root("https://split.test/", "split");
    a.push_with(6, None, false);
    let first = sim.server(|s| s.streams[&a.id()][0].clone());
    let fields: Vec<(String, String)> = rows_of(&first)
        .into_iter()
        .map(|a| (a.entity.encode(), a.raw_field))
        .collect();
    let page = format!("p:{r}");
    assert!(
        !fields.contains(&(page.clone(), "url".into())),
        "the cut falls before url"
    );
    assert!(fields.contains(&(page, "born".into())));
    b.pull_with(None, Some(1), None);
    b.check();
    assert!(!b.has(r), "a page without its url waits");
    b.pull();
    b.check();
    assert_eq!(b.page(r).unwrap().url, "https://split.test/");
}

// ---- merge.md hard cases the model scripts --------------------------------------------------

/// Rust takes a drag only into a tree that is a tab here (moves.rs:180), so B makes X and A
/// makes Y, and each drags the other's tree into its own.
#[test]
fn cycle_cut_sticks() {
    let sim = Sim::new();
    let mut a = sim.device("A", 0);
    let mut b = sim.device("B", 0);
    let mut c = sim.device("C", 0);
    let x = b.commit_root("https://x.test/", "");
    let y = a.commit_root("https://y.test/", "");
    let x1 = b.commit_child(x, "https://x1.test/", "").unwrap();
    let y1 = a.commit_child(y, "https://y1.test/", "").unwrap();
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert!(a.attach(x, y1));
    sim.advance(5);
    assert!(b.attach(y, x1));
    a.push();
    b.push();
    c.pull();
    assert_eq!(c.parent(x), Some(y1), "A's earlier drag stands");
    assert_eq!(c.parent(y), None, "the later drag is undone");
    assert!(
        c.row(&format!("p:{y}"), "parent").unwrap().1.cut,
        "the cut is written back"
    );
    assert!(
        c.detach(x),
        "an unrelated move takes X out of the old cycle"
    );
    c.push();
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    for d in [&a, &b, &c] {
        assert_eq!(
            d.parent(y),
            None,
            "{}: the undone drag stays undone",
            d.name
        );
        assert_eq!(d.parent(x), None, "{}", d.name);
    }
    assert_converged(&[&a, &b, &c]);
}

/// Device ids are random here, while the model's sort by name, so B's claim is made a
/// millisecond later instead of winning a tie on the id. B settles and saves a tree it does
/// not hold, which Rust allows from its group or shelf.
#[test]
fn continue_race_and_close() {
    let (sim, mut a, mut b) = pair((0, 0));
    let t = a.commit_root("https://t.test/", "");
    full_exchange(&mut [&mut a, &mut b]);
    assert!(a.continue_here(t));
    sim.advance(1);
    assert!(b.continue_here(t));
    full_exchange(&mut [&mut a, &mut b]);
    assert_eq!(
        a.tree(t).unwrap().holder,
        Some(b.id()),
        "the later claim wins"
    );
    assert!(a.continue_here(t));
    a.push();
    assert!(b.settle(t));
    full_exchange(&mut [&mut a, &mut b]);
    assert_eq!(
        a.tree(t).unwrap().holder,
        Some(a.id()),
        "a stale close never ends a newer claim"
    );
    assert!(b.save(t, None));
    full_exchange(&mut [&mut a, &mut b]);
    assert_eq!(a.tree(t).unwrap().place, "tab", "open on A");
    assert_eq!(b.tree(t).unwrap().place, "shelf", "saved for everyone");
    assert_converged(&[&a, &b]);
}

#[test]
fn retired_holder() {
    let (sim, mut a, mut b) = pair((0, 0));
    let t = a.commit_root("https://t.test/", "");
    let s = a.commit_root("https://s.test/", "");
    assert!(a.save(s, None));
    assert!(a.open_tree(s));
    full_exchange(&mut [&mut a, &mut b]);
    sim.retire(a.id());
    b.pull();
    assert_eq!(b.tree(t).unwrap().place, "history");
    assert_eq!(b.tree(s).unwrap().place, "shelf");
    b.check();
}

#[test]
fn restore_rebinds() {
    let (sim, mut a, mut b) = pair((0, 0));
    let t = a.commit_root("https://t.test/", "");
    full_exchange(&mut [&mut a, &mut b]);
    let backup = a.backup();
    let u = a.commit_root("https://lost.test/", "");
    a.push();
    let old = a.id();
    a.restore(&backup);
    assert_ne!(a.id(), old);
    assert!(sim.server(|s| s.retired.contains(&old)));
    full_exchange(&mut [&mut a, &mut b]);
    assert_eq!(a.tree(t).unwrap().place, "tab", "its tabs stay its tabs");
    assert_eq!(
        a.find("https://lost.test/"),
        vec![u],
        "what the restore lost comes back from the old stream"
    );
    assert_converged(&[&a, &b]);
}

#[test]
fn clone_is_a_new_device() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let t = a.commit_root("https://t.test/", "");
    full_exchange(&mut [&mut a, &mut b]);
    let mut c = a.clone_as("C");
    assert_ne!(c.id(), a.id());
    assert_eq!(
        c.tree(t).unwrap().place,
        "elsewhere",
        "the copy shows the original's tabs in its group"
    );
    c.commit_root("https://c.test/", "");
    a.commit_root("https://a.test/", "");
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert_eq!(a.tree(t).unwrap().place, "tab");
    assert_converged(&[&a, &b, &c]);
}

// ---- merge.md hard cases the model does not script ------------------------------------------

/// A drags R into S; B, later, renames R. The name lands on a life no page names, and a later
/// detach gives R's old root a fresh life with no name.
#[test]
fn remote_preview_and_continue_use_the_latest_arrival_not_the_local_cursor() {
    let (sim, mut desktop, mut phone) = pair((0, 0));
    let root = desktop.commit_root("https://reading.test/", "Reading");
    full_exchange(&mut [&mut desktop, &mut phone]);
    sim.advance(1000);
    assert!(phone.continue_here(root));
    let child = phone
        .commit_child(root, "https://reading.test/next", "Next")
        .unwrap();
    full_exchange(&mut [&mut desktop, &mut phone]);
    let tree = TreeId(root);
    assert_eq!(desktop.b.tree_target(tree).unwrap(), root);
    let forest = desktop.b.forest(ForestScope::All).unwrap();
    let cards = crate::views::continuations(&forest, &Default::default(), 0);
    assert!(cards[0].device.is_some());
    assert_eq!(cards[0].resume.id, child);
    assert_eq!(cards[0].source.as_ref().unwrap().id, root);
    assert!(desktop.continue_here(root));
    assert_eq!(desktop.b.tree_target(tree).unwrap(), child);
}

#[test]
fn undoing_tree_deletion_keeps_the_note_on_the_new_tree() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let root = a.commit_root("https://trip.test/", "Trip");
    a.b.set_tree_note(TreeId(root), "Verify dates").unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    assert!(a.delete(root));
    assert!(a.undo());
    full_exchange(&mut [&mut a, &mut b]);
    let copy = b.b.tree_states().unwrap().pop().unwrap();
    assert_ne!(copy.root, TreeId(root));
    assert_eq!(copy.note.as_deref(), Some("Verify dates"));
    assert_converged(&[&a, &b]);
}

#[test]
fn tree_note_syncs_independently_of_rename_and_can_be_cleared() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let root = a.commit_root("https://root.test/", "Root");
    let tree = TreeId(root);
    full_exchange(&mut [&mut a, &mut b]);
    a.b.set_tree_note(tree, "  Compare\n the  return fares ")
        .unwrap();
    assert!(b.rename(root, Some("Weekend")));
    full_exchange(&mut [&mut a, &mut b]);
    for d in [&a, &b] {
        let state = d.b.tree_states().unwrap().pop().unwrap();
        assert_eq!(state.note.as_deref(), Some("Compare the return fares"));
        assert_eq!(state.name.as_deref(), Some("Weekend"));
    }
    assert_converged(&[&a, &b]);
    b.b.set_tree_note(tree, "  ").unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    assert_eq!(a.b.tree_states().unwrap()[0].note, None);
    assert_converged(&[&a, &b]);
}

#[test]
fn rename_vs_attach() {
    let (sim, mut a, mut b) = pair((0, 0));
    let r = a.commit_root("https://r.test/", "");
    let s = a.commit_root("https://s.test/", "");
    a.commit_child(r, "https://r1.test/", "").unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    let old_life = a.tree(r).unwrap().life;
    assert!(a.attach(r, s));
    sim.advance(5);
    assert!(b.rename(r, Some("late name")));
    full_exchange(&mut [&mut a, &mut b]);
    for d in [&a, &b] {
        assert_eq!(d.parent(r), Some(s), "{}: the attach stands", d.name);
        assert!(d.tree(r).is_none(), "{}: R is no tree", d.name);
        assert_eq!(
            d.tree(s).unwrap().name,
            None,
            "{}: S keeps its own name",
            d.name
        );
        assert_eq!(
            d.row(&format!("t:{old_life}"), "name").unwrap().0,
            "\"late name\"",
            "{}: the name is dormant on the retired life",
            d.name
        );
    }
    assert!(a.detach(r));
    full_exchange(&mut [&mut a, &mut b]);
    for d in [&a, &b] {
        let tree = d.tree(r).unwrap();
        assert_ne!(tree.life, old_life, "{}: a fresh life", d.name);
        assert_eq!(tree.name, None, "{}: with no name", d.name);
    }
    assert_converged(&[&a, &b]);
}

/// A and B both detach x. The later detach wins: one tree with B's life, held by B.
#[test]
fn concurrent_detach() {
    let (sim, mut a, mut b) = pair((0, 0));
    let r = a.commit_root("https://r.test/", "");
    let x = a.commit_child(r, "https://x.test/", "").unwrap();
    a.commit_child(x, "https://x1.test/", "").unwrap();
    a.read(r);
    full_exchange(&mut [&mut a, &mut b]);
    assert!(a.detach(x));
    sim.advance(1);
    assert!(b.detach(x));
    let b_life = b.tree(x).unwrap().life;
    full_exchange(&mut [&mut a, &mut b]);
    for d in [&a, &b] {
        assert_eq!(d.parent(x), None, "{}", d.name);
        let tree = d.tree(x).unwrap();
        assert_eq!(tree.life, b_life, "{}: the later detach's life", d.name);
        assert_eq!(tree.holder, Some(b.id()), "{}: held by B", d.name);
    }
    assert_eq!(
        a.tree(x).unwrap().place,
        "elsewhere",
        "A's tab moves to B's group"
    );
    assert_eq!(b.tree(x).unwrap().place, "tab");
    assert_converged(&[&a, &b]);
}

/// B reads a waiting page of A's tree: the read mark and the arrival travel, the tree stays
/// A's tab.
#[test]
fn marks_on_an_elsewhere_tree() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let t = a.commit_root("https://t.test/", "");
    let w = a.queue(t, "https://waiting.test/", "W").unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    let arrivals = |d: &Device| {
        synced_view(d)
            .into_iter()
            .filter(|l| l.starts_with("arrival: "))
            .count()
    };
    let before = arrivals(&a);
    assert_eq!(b.tree(t).unwrap().place, "elsewhere");
    assert!(b.read(w));
    full_exchange(&mut [&mut a, &mut b]);
    let opened = b.page(w).unwrap().opened_at;
    assert!(opened.is_some());
    assert_eq!(
        a.page(w).unwrap().opened_at,
        opened,
        "the read mark travels"
    );
    assert_eq!(arrivals(&a), before + 1, "the arrival travels");
    assert_eq!(a.tree(t).unwrap().holder, Some(a.id()));
    assert_eq!(a.tree(t).unwrap().place, "tab", "still A's tab");
    assert_eq!(b.tree(t).unwrap().place, "elsewhere");
    assert_converged(&[&a, &b]);
}

/// A, an hour ahead, dismisses a waiting page; B, not yet told, reads it. B's clock is
/// behind A's dismissal (B last saw A's stamps 10 ms earlier), so B's NULL loses by stamp, and
/// the projection still stores no dismissal on an opened page.
#[test]
fn read_vs_dismiss_with_the_dismissers_clock_ahead() {
    let (sim, mut a, mut b) = pair((HOUR, 0));
    let t = a.commit_root("https://t.test/", "");
    let w = a.queue(t, "https://waiting.test/", "W").unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    sim.advance(10);
    assert!(a.dismiss(w));
    assert!(b.read(w));
    full_exchange(&mut [&mut a, &mut b]);
    let (dismissed, stamp) = a.row(&format!("p:{w}"), "dismissed").unwrap();
    assert_ne!(
        dismissed, "null",
        "the dismisser's later stamp wins the register"
    );
    assert_eq!(stamp.device, a.id());
    for d in [&a, &b] {
        let page = d.page(w).unwrap();
        assert!(page.opened_at.is_some(), "{}: read", d.name);
        assert_eq!(
            page.dismissed_at, None,
            "{}: never opened and dismissed",
            d.name
        );
    }
    assert_converged(&[&a, &b]);
}

/// A puts a branch away. A read under it by a device that saw the put-away unsettles it; one
/// by a device that had not seen it leaves it put away. A's undo leaves B's newer row alone.
#[test]
fn put_away_vs_read_and_undo() {
    for b_saw_it in [true, false] {
        let (_sim, mut a, mut b) = pair((0, 0));
        let r = a.commit_root("https://r.test/", "");
        let head = a.commit_child(r, "https://head.test/", "").unwrap();
        let leaf = a.commit_child(head, "https://leaf.test/", "").unwrap();
        a.read(r);
        full_exchange(&mut [&mut a, &mut b]);
        assert!(a.put_away(head));
        assert!(a.page(head).unwrap().settled_at.is_some());
        if b_saw_it {
            full_exchange(&mut [&mut a, &mut b]);
        }
        assert!(b.read(leaf));
        full_exchange(&mut [&mut a, &mut b]);
        for d in [&a, &b] {
            assert_eq!(
                d.page(head).unwrap().settled_at.is_some(),
                !b_saw_it,
                "{}: put away unless the reader saw it",
                d.name
            );
        }
        if b_saw_it {
            let before = a.row(&format!("p:{head}"), "settled").unwrap();
            assert_eq!(before.1.device, b.id(), "B's read unsettled it");
            a.undo_put_away();
            assert_eq!(
                a.row(&format!("p:{head}"), "settled").unwrap(),
                before,
                "the undo leaves B's row alone"
            );
            full_exchange(&mut [&mut a, &mut b]);
            assert!(a.page(head).unwrap().settled_at.is_none());
        }
        assert_converged(&[&a, &b]);
    }
}

// ---- PR 3 review: the reviewer's probes ------------------------------------------------------

/// A's page X waits on A for a parent A has not received: B moved it under C's new root Y, and
/// A hears from B before C. X leaves A's forest meanwhile, and its capture, download, scroll
/// position and local arrival come back with it once Y arrives. A page A opens meanwhile gets
/// a newer id, and the arrival comes back under its own, before it.
#[test]
fn waiting_page_keeps_local_records() {
    let (sim, mut a, mut b) = pair((0, 0));
    let mut c = sim.device("C", 0);
    let u = Url::parse("https://work.example/").unwrap();
    let x = a.commit_root(u.as_str(), "Work");
    let payload = CapturePayload {
        document_url: u.clone(),
        citation_url: None,
        title: "Selection".into(),
        text: "Keep this".into(),
        kind: CaptureKind::Selection,
    };
    a.b.save_capture(x, &u, payload).unwrap().unwrap();
    a.b.record_download(x, Path::new("record.pdf"), 12, None)
        .unwrap();
    a.b.set_scroll(x, 640).unwrap();
    let records = |d: &Device| {
        (
            d.b.captures(x).unwrap().len(),
            d.b.downloads().unwrap().len(),
            d.b.scroll(x).ok().flatten(),
            local_arrival_ids(d, x).len(),
        )
    };
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    let before = records(&a);
    assert_eq!(before, (1, 1, Some(640), 1));
    let held_id = local_arrival_ids(&a, x)[0];
    let y = c.commit_root("https://destination.example/", "Destination");
    c.push();
    b.pull_only(&[c.id()]);
    b.continue_here(y);
    assert!(b.attach(x, y));
    b.push();
    let first = a.pull_only(&[b.id()]);
    assert!(first.removed.contains(&x), "X waits for Y");
    assert!(!a.has(x));
    a.check();
    let z = a.commit_root("https://meanwhile.example/", "Meanwhile");
    assert!(local_arrival_ids(&a, z)[0] > held_id);
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert_converged(&[&a, &b, &c]);
    assert_eq!(a.parent(x), Some(y));
    assert_eq!(records(&a), before, "X's local records came back with it");
    assert_eq!(local_arrival_ids(&a, x), [held_id]);
}

/// The same wait, then B deletes X: the winning `gone` takes A's held records with it.
#[test]
fn held_records_go_with_a_winning_delete() {
    let (sim, mut a, mut b) = pair((0, 0));
    let mut c = sim.device("C", 0);
    let u = Url::parse("https://work.example/").unwrap();
    let x = a.commit_root(u.as_str(), "Work");
    a.b.record_download(x, Path::new("record.pdf"), 12, None)
        .unwrap();
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    let y = c.commit_root("https://destination.example/", "Destination");
    c.push();
    b.pull_only(&[c.id()]);
    b.continue_here(y);
    assert!(b.attach(x, y));
    b.push();
    a.pull_only(&[b.id()]);
    assert!(!a.has(x));
    assert!(b.delete(x));
    b.push();
    a.pull_only(&[b.id()]);
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert_converged(&[&a, &b, &c]);
    assert!(!a.has(x));
    assert!(a.b.downloads().unwrap().is_empty());
    let held: i64 =
        a.b.connection
            .query_row("SELECT count(*) FROM sync_held", [], |r| r.get(0))
            .unwrap();
    assert_eq!(held, 0, "nothing waits for a gone page");
}

fn local_arrival_ids(d: &Device, page: VisitId) -> Vec<i64> {
    let mut stmt = d
        .b
        .connection
        .prepare("SELECT id FROM visit_events WHERE visit_id = ?1 AND device IS NULL ORDER BY id")
        .unwrap();
    stmt.query_map([page.to_string()], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// A copy of A's database re-enrolls as B while A goes on. A child A opens afterwards reaches
/// B as A's arrival, never as one of B's own, so it stays out of B's Ctrl+Tab history.
#[test]
fn copied_device_history_stays_remote() {
    let sim = Sim::new();
    let mut a = sim.device("A", 0);
    let r = a.commit_root("https://root.example/", "R");
    a.push();
    let mut b = a.clone_as("B");
    let child = a
        .commit_child(r, "https://original-only.example/", "A only")
        .unwrap();
    a.push();
    b.pull();
    assert!(b.has(child));
    assert!(
        local_arrival_ids(&b, child).is_empty(),
        "A's arrival is A's"
    );
    assert!(
        !local_arrival_ids(&b, r).is_empty(),
        "the shared history stays B's own"
    );
    let forest = b.b.forest(ForestScope::All).unwrap();
    assert!(!b.b.recent_pages(&forest, 20).unwrap().contains(&child));
    b.check();
}

/// A migrates a schema-18 profile and uploads a snapshot; B, a fresh device, imports it. A's
/// legacy arrivals are A's on B, so a page B never read stays out of B's Ctrl+Tab history.
#[test]
fn legacy_snapshot_arrivals_are_remote() {
    let sim = Sim::new();
    let legacy = Legacy::build(
        &sim,
        &["r", "c"].map(|k| LegacyPage {
            key: k.into(),
            parent: (k == "c").then(|| "r".into()),
            url: format!("https://{k}.example/"),
            title: k.into(),
            created: 10,
            opened: Some(20),
        }),
        &[LegacyTree {
            root: "r".into(),
            place: "tab",
            at: 20,
            name: None,
        }],
        &[("r".into(), 20), ("c".into(), 22)],
    );
    let mut a = sim.migrate("A", &legacy);
    let mut b = sim.device("B", 0);
    a.take_snapshot();
    b.pull();
    let c = legacy.ids["c"];
    assert!(
        !local_arrival_ids(&a, c).is_empty(),
        "A's legacy arrival is A's own"
    );
    assert!(local_arrival_ids(&b, c).is_empty(), "and A's on B");
    b.read(legacy.ids["r"]);
    let forest = b.b.forest(ForestScope::All).unwrap();
    assert!(!b.b.recent_pages(&forest, 20).unwrap().contains(&c));
    b.check();
}

/// A copy B and its still-active original A put the same branch away in the same millisecond,
/// and A's later logical stamp wins. B's Undo is for B's own put-away, so A's mark stays.
#[test]
fn copy_undo_leaves_the_originals_put_away() {
    let sim = Sim::new();
    let mut a = sim.device("A", 0);
    let r = a.commit_root("https://root.example/", "R");
    let child = a.commit_child(r, "https://child.example/", "C").unwrap();
    a.read(r);
    a.push();
    let mut b = a.clone_as("B");
    sim.advance(1000);
    assert!(b.put_away(child));
    for i in 0..5 {
        a.set_title(r, &format!("edit {i}"));
    }
    assert!(a.put_away(child));
    a.push();
    b.pull();
    let (value, stamp) = b.row(&format!("p:{child}"), "settled").unwrap();
    assert_eq!(stamp.device, a.id());
    assert_eq!(value, sim.now().to_string(), "the same mark from both");
    b.undo_put_away();
    assert!(
        b.page(child).unwrap().settled_at.is_some(),
        "the original's put-away survives B's Undo"
    );
    full_exchange(&mut [&mut a, &mut b]);
    assert!(a.page(child).unwrap().settled_at.is_some());
    assert_converged(&[&a, &b]);
}

/// A and B make opposite moves; C sees both, cuts B's newer drag and publishes the repair in a
/// snapshot. B receives the repair with A's move: B's own drag was undone, so B gets the
/// notice, once.
#[test]
fn received_repair_of_own_move_notifies() {
    let (sim, mut a, mut b) = pair((0, 0));
    let mut c = sim.device("C", 0);
    let x = b.commit_root("https://x.example/", "X");
    let y = a.commit_root("https://y.example/", "Y");
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert!(a.attach(x, y));
    sim.advance(5);
    assert!(b.attach(y, x));
    a.push();
    b.push();
    c.pull();
    c.take_snapshot();
    let first = b.pull();
    assert_eq!(b.parent(y), None);
    let (_, stamp) = b.row(&format!("p:{y}"), "parent").unwrap();
    assert!(stamp.cut && stamp.device == b.id());
    assert_eq!(first.cut, vec![TreeId(y)], "B's drag was undone");
    assert!(b.pull().cut.is_empty(), "no second notice");
    let rows = sim.server(|s| s.archive.iter().flat_map(rows_of).collect::<Vec<_>>());
    assert!(
        b.b.ledger_remerge(&rows).unwrap().cut.is_empty(),
        "nor on a replay"
    );
    let a_first = a.pull();
    assert!(a_first.cut.is_empty(), "A's drag stands");
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert_converged(&[&a, &b, &c]);
}

/// The server retires A with no new stream items. B's copy of A's tree goes from A's group to
/// History, and the poll says the forest changed.
#[test]
fn retirement_only_poll_changes_the_forest() {
    let (sim, mut a, mut b) = pair((0, 0));
    let root = a.commit_root("https://root.example/", "Root");
    a.push();
    b.pull();
    assert_eq!(b.tree(root).unwrap().place, "elsewhere");
    sim.retire(a.id());
    let received = b.pull();
    assert_eq!(b.tree(root).unwrap().place, "history");
    assert!(received.forest_changed);
    assert!(!b.pull().forest_changed, "once");
}

/// An apply that brings no new winner writes nothing: a delivery already applied, a stream held
/// at a gap, an empty poll.
#[test]
fn apply_without_new_winners_writes_nothing() {
    let (sim, mut a, mut b) = pair((0, 0));
    let r = b.commit_root("https://r.example/", "R");
    b.push();
    a.pull();
    b.set_title(r, "renamed");
    b.push();
    let id = b.id();
    let last = sim.server(|s| s.streams[&id].last().unwrap().clone());
    let item = Incoming::from_outgoing(&last).unwrap();
    let pass = Pass::for_test();
    let wall = a.wall();
    let applied =
        a.b.ledger_apply_at(&pass, vec![item.clone()], wall)
            .unwrap();
    assert!(applied.forest_changed);
    let mut held = item.clone();
    held.seq += 2;
    for (case, input) in [
        ("already applied", vec![item]),
        ("held at a gap", vec![held]),
        ("empty", vec![]),
    ] {
        let before = a.b.connection.total_changes();
        let out = a.b.ledger_apply_at(&pass, input, wall).unwrap();
        assert!(!out.forest_changed, "{case}");
        assert_eq!(
            a.b.connection.total_changes(),
            before,
            "{case}: no row written"
        );
        assert_eq!(
            out.held.contains_key(&id),
            case == "held at a gap",
            "{case}"
        );
    }
    a.check();
}

/// The reviewer's timing of `ledger_apply_at` on a private copy of a real forest, 31 samples
/// per case: `CANOPY_APPLY_TIMING=<copy> cargo test --release apply_latency -- --ignored`.
#[test]
#[ignore = "timing: set CANOPY_APPLY_TIMING to a private copy of a forest"]
fn apply_latency() {
    let sim = Sim::new();
    let path = std::env::var("CANOPY_APPLY_TIMING").expect("CANOPY_APPLY_TIMING");
    let mut a = sim.open_file("A", path.into());
    let mut b = sim.device("B", 0);
    let r = b.commit_root("https://timing.example/", "Timing");
    b.push();
    a.pull();
    a.b.connection
        .execute_batch("PRAGMA synchronous=FULL")
        .unwrap();
    for mode in ["one title", "already applied", "all held", "empty"] {
        let mut times = vec![];
        for i in 0..31 {
            b.set_title(r, &format!("{mode}{i}"));
            b.push();
            let id = b.id();
            let last = sim.server(|s| s.streams[&id].last().unwrap().clone());
            let mut item = Incoming::from_outgoing(&last).unwrap();
            let pass = Pass::for_test();
            if mode != "one title" {
                a.b.ledger_apply_at(&pass, vec![item.clone()], a.wall())
                    .unwrap();
            }
            if mode == "all held" {
                item.seq += 1;
                item.min_reader = 99;
            }
            let input = if mode == "empty" { vec![] } else { vec![item] };
            let start = std::time::Instant::now();
            let out = a.b.ledger_apply_at(&pass, input, a.wall()).unwrap();
            times.push(start.elapsed().as_micros());
            assert_eq!(out.held.len(), usize::from(mode == "all held"));
            assert_eq!(out.forest_changed, mode == "one title");
        }
        times.sort_unstable();
        eprintln!(
            "{mode} n={} p50={} us p95={} us",
            times.len(),
            times[15],
            times[29]
        );
    }
}

/// `design/model/scenarios.py` `equal_stamp_titles`: an original and an offline restored copy
/// issue one stamp twice, for two titles. The larger wire encoding wins on both, in the model
/// and here: `"can't"` sorts after `"able"`.
#[test]
fn equal_stamp_titles() {
    let sim = Sim::new();
    let mut a = sim.device("A", 0);
    let p = a.commit_root("https://title.example/", "Base");
    a.push();
    let backup = a.backup();
    let mut restored = sim.open_file("restored", backup.path.clone());
    sim.advance(1000);
    assert!(a.set_title(p, "can't"));
    assert!(restored.set_title(p, "able"));
    let key = format!("p:{p}");
    assert_eq!(
        a.row(&key, "title").unwrap().1,
        restored.row(&key, "title").unwrap().1
    );
    a.push();
    let mut b = restored.clone_as("B");
    drop(restored);
    full_exchange(&mut [&mut a, &mut b]);
    assert_converged(&[&a, &b]);
    for d in [&a, &b] {
        assert_eq!(d.title(p).unwrap(), "can't", "{}", d.name);
    }
}

// ---- Found by the convergence fuzz (seed 9960) ------------------------------------------------

/// An undo puts back the `from` its delete nulled on a surviving page's arrival. That arrival
/// can be gone by then (here another device deletes its page), and the row id it had goes to
/// the next insert: the undo's own copy of the deleted page's arrival. Re-pointing by row id
/// made that copy come from itself.
#[test]
fn undo_repoints_only_the_arrivals_its_delete_nulled() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let p = a.commit_root("https://p.example/", "P");
    let q = a.commit_child(p, "https://q.example/", "Q").unwrap();
    assert!(a.detach(q));
    full_exchange(&mut [&mut a, &mut b]);
    assert!(a.delete(p));
    assert!(b.delete(q));
    b.push();
    a.pull();
    assert!(!a.has(q));
    a.commit_root("https://z.example/", "Z");
    assert!(a.undo());
    a.check();
    let looped: i64 =
        a.b.connection
            .query_row(
                "SELECT COUNT(*) FROM visit_events WHERE from_visit_id = visit_id",
                [],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(looped, 0, "no arrival comes from its own page");
    full_exchange(&mut [&mut a, &mut b]);
    assert_converged(&[&a, &b]);
}

// ---- PR 3 second review: the re-checker's probes ---------------------------------------------

/// B moves A's page `x` under C's new root, and A hears from B before C, so `x` waits on A.
/// Returns the root it waits for.
fn hold_on_a(a: &mut Device, b: &mut Device, c: &mut Device, x: VisitId) -> VisitId {
    let y = c.commit_root("https://destination.example/", "Destination");
    c.push();
    b.pull_only(&[c.id()]);
    b.continue_here(y);
    assert!(b.attach(x, y));
    b.push();
    assert!(a.pull_only(&[b.id()]).removed.contains(&x), "x waits for y");
    assert!(!a.has(x));
    y
}

/// A device's local records on one page, each with its id.
#[derive(Debug, PartialEq)]
struct Records {
    captures: Vec<(i64, String)>,
    downloads: Vec<(i64, String)>,
    arrivals: Vec<i64>,
}

fn local_records(d: &Device, page: VisitId) -> Records {
    Records {
        captures: (d.b.captures(page).unwrap().into_iter())
            .map(|c| (c.id, c.text))
            .collect(),
        downloads: (d.b.downloads().unwrap().into_iter())
            .filter(|d| d.visit == page)
            .map(|d| (d.id, d.path.display().to_string()))
            .collect(),
        arrivals: local_arrival_ids(d, page),
    }
}

/// Two of A's pages wait at once for the same root, each with a saved selection, a download
/// and its arrival. When the root arrives both come back with their own records, and the
/// delivery advances C's cursor.
#[test]
fn two_waiting_pages_return_together() {
    let (sim, mut a, mut b) = pair((0, 0));
    let mut c = sim.device("C", 0);
    let keep = |d: &mut Device, page: VisitId, address: &str, text: &str| {
        let u = Url::parse(address).unwrap();
        let payload = CapturePayload {
            document_url: u.clone(),
            citation_url: None,
            title: "Selection".into(),
            text: text.into(),
            kind: CaptureKind::Selection,
        };
        d.b.save_capture(page, &u, payload).unwrap().unwrap();
        d.b.record_download(page, Path::new(text), 1, None).unwrap();
    };
    let x = a.commit_root("https://first.example/", "First");
    keep(&mut a, x, "https://first.example/", "first");
    let first = local_records(&a, x);
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    let y = hold_on_a(&mut a, &mut b, &mut c, x);
    let z = a.commit_root("https://second.example/", "Second");
    keep(&mut a, z, "https://second.example/", "second");
    let second = local_records(&a, z);
    a.push();
    b.pull_only(&[a.id()]);
    assert!(b.attach(z, y));
    b.push();
    assert!(
        a.pull_only(&[b.id()]).removed.contains(&z),
        "z waits for y too"
    );
    a.check();
    a.pull_only(&[c.id()]);
    let head = sim.server(|s| s.head(c.id()));
    assert!(a
        .b
        .ledger_cursors(&Pass::for_test())
        .unwrap()
        .contains(&(c.id(), head)));
    assert!(a.has(x) && a.has(z));
    assert_eq!(
        local_records(&a, x),
        first,
        "x's own records, under their ids"
    );
    assert_eq!(
        local_records(&a, z),
        second,
        "z's own records, under their ids"
    );
    a.check();
}

/// While `x` waits, A opens `z` and saves a selection there. When `x` returns, the handle of
/// `x`'s selection still opens `x`'s text, and `z` stays the tree A read last.
#[test]
fn a_waiting_page_keeps_its_handles_and_history_order() {
    let (sim, mut a, mut b) = pair((0, 0));
    let mut c = sim.device("C", 0);
    let selection = |u: &Url, text: &str| CapturePayload {
        document_url: u.clone(),
        citation_url: None,
        title: text.into(),
        text: text.into(),
        kind: CaptureKind::Selection,
    };
    let u = Url::parse("https://older.example/").unwrap();
    let x = a.commit_root(u.as_str(), "Older");
    let older =
        a.b.save_capture(x, &u, selection(&u, "olderneedle"))
            .unwrap()
            .unwrap();
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    hold_on_a(&mut a, &mut b, &mut c, x);
    let v = Url::parse("https://newer.example/").unwrap();
    let z = a.commit_root(v.as_str(), "Newer");
    let newer =
        a.b.save_capture(z, &v, selection(&v, "newerneedle"))
            .unwrap()
            .unwrap();
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert_converged(&[&a, &b, &c]);
    assert!(a.has(x));
    let back = a.b.capture(older).unwrap();
    assert_eq!((back.visit, back.text.as_str()), (x, "olderneedle"));
    let kept = a.b.capture(newer).unwrap();
    assert_eq!((kept.visit, kept.text.as_str()), (z, "newerneedle"));
    let forest = a.b.forest(ForestScope::All).unwrap();
    assert_eq!(a.b.last_event_tree(&forest).unwrap(), Some(TreeId(z)));
    a.check();
}

/// An offline copy of A's file and A put the same branch away in the same millisecond, before
/// the copy learns it is a copy. A's stamp wins, and it is below the clock the copy had when it
/// re-enrolled. The copy's Undo is for its own put-away only, so A's mark stays on both.
#[test]
fn offline_copy_undo_leaves_the_originals_put_away() {
    let sim = Sim::new();
    let mut a = sim.device("A", 0);
    let r = a.commit_root("https://x.example/", "X");
    let child = a
        .commit_child(r, "https://child.example/", "Child")
        .unwrap();
    a.read(r);
    a.push();
    let mut copy = sim.open_file("offline copy", a.backup().path);
    sim.advance(1000);
    assert!(copy.put_away(child));
    let key = format!("p:{child}");
    let (copys_mark, copys) = copy.row(&key, "settled").unwrap();
    for i in 0..4 {
        a.set_title(r, &format!("original {i}"));
    }
    assert!(a.put_away(child));
    let (originals_mark, originals) = a.row(&key, "settled").unwrap();
    assert!(originals > copys);
    assert_eq!(originals_mark, copys_mark, "the same mark from both");
    for i in 0..12 {
        copy.set_title(r, &format!("copy {i}"));
    }
    assert!((originals.ms, originals.n) <= copy.hlc());
    let fresh = super::DeviceId(ulid::Ulid::new());
    sim.server_mut(|s| s.streams.insert(fresh, vec![]));
    let wall = copy.wall();
    copy.b
        .ledger_reenroll_at(&Pass::for_test(), fresh, false, wall)
        .unwrap();
    a.push();
    copy.pull();
    assert_eq!(copy.row(&key, "settled").unwrap().1, originals);
    assert!(copy.undo_put_away());
    assert!(
        copy.page(child).unwrap().settled_at.is_some(),
        "A's put-away survives the copy's Undo"
    );
    copy.push();
    a.pull();
    assert!(a.page(child).unwrap().settled_at.is_some());
    assert_converged(&[&a, &copy]);
}

/// A and B make opposite moves and C cuts B's drag. An offline copy of B's file from before
/// the drag only edits a title, then re-enrolls. Whatever order the copy hears C's repair,
/// B's drag and A's move in (A's move then B's drag makes the copy find the cycle itself), the
/// cut undoes B's drag, not anything the copy wrote, so the notice goes to B alone.
#[test]
fn offline_copy_gets_no_notice_for_the_originals_drag() {
    for order in ["CAB", "BCA", "BAC"] {
        let (sim, mut a, mut b) = pair((0, 0));
        let mut c = sim.device("C", 0);
        let x = b.commit_root("https://x.example/", "X");
        let y = a.commit_root("https://y.example/", "Y");
        full_exchange(&mut [&mut a, &mut b, &mut c]);
        let mut offline = sim.open_file("offline copy", b.backup().path);
        assert!(a.attach(x, y));
        sim.advance(5);
        assert!(b.attach(y, x));
        a.push();
        b.push();
        c.pull();
        c.take_snapshot();
        sim.advance(5000);
        assert!(offline.set_title(x, "Only edit on the copy"));
        let mut copy = offline.clone_as("copy");
        drop(offline);
        for name in order.chars() {
            let stream = match name {
                'A' => a.id(),
                'B' => b.id(),
                _ => c.id(),
            };
            let got = copy.pull_only(&[stream]);
            assert!(got.cut.is_empty(), "{order}: the copy dragged nothing");
        }
        assert_eq!(b.pull().cut, vec![TreeId(y)], "B's drag was undone");
    }
}

/// C cuts B's drag of Y, then A, having heard the repair, moves Y under Z. B hears the repair
/// and A's move in one delivery: Y ends under Z, no tree was made of B's drag, so no notice.
#[test]
fn a_later_move_in_the_same_delivery_leaves_no_notice() {
    let (sim, mut a, mut b) = pair((0, 0));
    let mut c = sim.device("C", 0);
    let x = b.commit_root("https://x.example/", "X");
    let y = a.commit_root("https://y.example/", "Y");
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert!(a.attach(x, y));
    sim.advance(5);
    assert!(b.attach(y, x));
    a.push();
    b.push();
    c.pull();
    c.take_snapshot();
    a.pull();
    assert_eq!(a.parent(y), None, "A heard the repair");
    let z = a.commit_root("https://z.example/", "Z");
    assert!(a.attach(y, z));
    a.push();
    let got = b.pull();
    assert_eq!(b.parent(y), Some(z));
    assert!(got.cut.is_empty(), "Y is not a tree made of B's drag");
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert_converged(&[&a, &b, &c]);
}

/// A follows P to Q, moves Q to a tree of its own and deletes P, so Q's arrival loses its
/// `from`. Q waits on A meanwhile, before or after the delete. Undoing the delete re-points the
/// arrival at P's restored copy whether Q is back, still waiting, or started waiting after the
/// delete.
#[test]
fn undo_repoints_a_waiting_arrival() {
    for order in [
        "undo after return",
        "undo while waiting",
        "delete while waiting",
    ] {
        let (sim, mut a, mut b) = pair((0, 0));
        let mut c = sim.device("C", 0);
        let p = a.commit_root("https://source.example/", "Source");
        let q = a.commit_child(p, "https://q.example/", "Follower").unwrap();
        assert!(a.detach(q));
        full_exchange(&mut [&mut a, &mut b, &mut c]);
        let uid: String =
            a.b.connection
                .query_row(
                    "SELECT uid FROM visit_events WHERE visit_id = ?1 AND from_visit_id = ?2",
                    [q.to_string(), p.to_string()],
                    |r| r.get(0),
                )
                .unwrap();
        if order == "delete while waiting" {
            hold_on_a(&mut a, &mut b, &mut c, q);
            assert!(a.delete(p));
        } else {
            assert!(a.delete(p));
            hold_on_a(&mut a, &mut b, &mut c, q);
        }
        if order == "undo after return" {
            a.pull_only(&[c.id()]);
        }
        assert!(a.undo(), "{order}");
        a.pull_only(&[c.id()]);
        full_exchange(&mut [&mut a, &mut b, &mut c]);
        assert_converged(&[&a, &b, &c]);
        let fresh = only(&a, "https://source.example/");
        assert_ne!(p, fresh);
        let from: Option<String> =
            a.b.connection
                .query_row(
                    "SELECT from_visit_id FROM visit_events WHERE uid = ?1",
                    [uid],
                    |r| r.get(0),
                )
                .unwrap();
        assert_eq!(from, Some(fresh.to_string()), "{order}");
        a.check();
    }
}

/// `sync_held` keeps rows of waiting pages only. A held row of a page in the forest, of a gone
/// page, or of a page the ledger never had fails the next apply, which keeps the cursor, and
/// the debug checker. The test-only teardown drops the table.
#[test]
fn held_rows_belong_to_waiting_pages() {
    let (sim, mut a, mut b) = pair((0, 0));
    let mut c = sim.device("C", 0);
    let x = a.commit_root("https://x.example/", "X");
    let z = a.commit_root("https://z.example/", "Z");
    let g = a.commit_root("https://g.example/", "G");
    a.b.record_download(x, Path::new("private.pdf"), 1, None)
        .unwrap();
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    hold_on_a(&mut a, &mut b, &mut c, x);
    assert!(a.delete(g));
    a.check();
    let pass = Pass::for_test();
    let unknown = VisitId(ulid::Ulid::new());
    for (i, (name, page)) in [("in the forest", z), ("gone", g), ("unknown", unknown)]
        .into_iter()
        .enumerate()
    {
        a.b.connection
            .execute(
                "INSERT INTO sync_held(visit_id, tbl, row) VALUES (?1, 'visits', '{}')",
                [page.to_string()],
            )
            .unwrap();
        assert!(
            a.b.ledger_check().is_err(),
            "checker: held row of a page {name}"
        );
        assert!(b.set_title(z, &format!("Z {i}")));
        b.push();
        let cursors = a.b.ledger_cursors(&pass).unwrap();
        let from = cursors.iter().find(|e| e.0 == b.id()).map_or(0, |e| e.1);
        let items = sim
            .server(|s| s.fetch(b.id(), from))
            .iter()
            .map(|o| Incoming::from_outgoing(o).unwrap())
            .collect::<Vec<_>>();
        let wall = a.wall();
        assert!(
            a.b.ledger_apply_at(&pass, items, wall).is_err(),
            "apply: held row of a page {name}"
        );
        assert_eq!(a.b.ledger_cursors(&pass).unwrap(), cursors);
        a.b.connection
            .execute(
                "DELETE FROM sync_held WHERE visit_id = ?1",
                [page.to_string()],
            )
            .unwrap();
    }
    a.pull_only(&[b.id()]);
    a.check();
    super::drop_for_legacy_18(&a.b.connection).unwrap();
    let kept: bool =
        a.b.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'sync_held')",
                [],
                |r| r.get(0),
            )
            .unwrap();
    assert!(!kept);
}

/// A received assertion with a newer clock that still loses (B's stamp on A's `opened`, with
/// an older value order) changes no row, yet A's clock observes it and B's cursor moves past it.
#[test]
fn a_losing_newer_assertion_moves_the_cursor_and_the_clock() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let x = a.commit_root("https://sample.example/", "Sample");
    full_exchange(&mut [&mut a, &mut b]);
    let mut row = a
        .ledger_rows()
        .into_iter()
        .find(|r| r.entity == super::Entity::Page(x) && r.field == Some(super::Field::Opened))
        .unwrap();
    let kept = a.row(&format!("p:{x}"), "opened").unwrap();
    row.stamp.device = b.id();
    row.stamp.ms = a.hlc().0 + 500;
    let observed = (row.stamp.ms, row.stamp.n);
    let pass = Pass::for_test();
    let seq =
        a.b.ledger_cursors(&pass)
            .unwrap()
            .into_iter()
            .find(|e| e.0 == b.id())
            .map_or(1, |e| e.1 + 1);
    let item = Incoming {
        device: b.id(),
        seq,
        snapshot: false,
        min_reader: 1,
        assertions: vec![row],
    };
    let wall = a.wall();
    let applied = a.b.ledger_apply_at(&pass, vec![item], wall).unwrap();
    assert!(!applied.forest_changed && applied.held.is_empty());
    assert_eq!(a.row(&format!("p:{x}"), "opened").unwrap(), kept);
    assert_eq!(a.hlc(), observed);
    assert!(a.b.ledger_cursors(&pass).unwrap().contains(&(b.id(), seq)));
    a.check();
}

/// The debug checker rejects an arrival A received from B but counts as its own.
#[test]
fn checker_rejects_a_received_arrival_counted_as_local() {
    let (_sim, mut a, mut b) = pair((0, 0));
    let x = b.commit_root("https://remote.example/", "Remote");
    full_exchange(&mut [&mut a, &mut b]);
    a.check();
    let relabeled =
        a.b.connection
            .execute(
                "UPDATE visit_events SET device = NULL WHERE visit_id = ?1",
                [x.to_string()],
            )
            .unwrap();
    assert!(relabeled > 0);
    let error = a.b.ledger_check().unwrap_err();
    assert!(error.to_string().contains("arrival device mismatch"));
}

/// B's move is undone by A's earlier conflicting one, received alone or beside an unrelated
/// device's items. Returns the notice's sender and A's id.
#[cfg(feature = "sync")]
fn move_undone_sender(with_unrelated: bool) -> (Option<super::DeviceId>, super::DeviceId) {
    let (sim, mut a, mut b) = pair((0, 0));
    let mut c = sim.device("C", 0);
    let x = b.commit_root("https://x.example/", "X");
    let y = a.commit_root("https://y.example/", "Y");
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    assert!(a.attach(x, y));
    sim.advance(5);
    assert!(b.attach(y, x));
    a.push();
    b.push();
    c.commit_root("https://unrelated.example/", "Unrelated");
    c.push();
    let mut outgoing = sim.server(|s| s.fetch(a.id(), 0));
    if with_unrelated {
        outgoing.extend(sim.server(|s| s.fetch(c.id(), 0)));
    }
    let incoming = outgoing
        .iter()
        .map(|o| Incoming::from_outgoing(o).unwrap())
        .collect();
    let notice = crate::sync::Sync::pump_received(&mut b.b, incoming)
        .status
        .and_then(|s| s.notice);
    match notice {
        Some(crate::sync::Notice::MoveUndone { other, trees }) => {
            assert_eq!(trees, vec![TreeId(y)]);
            (other, a.id())
        }
        other => panic!("expected a move-undone notice, got {other:?}"),
    }
}

#[cfg(feature = "sync")]
#[test]
fn move_undone_names_a_single_sender() {
    let (sender, a) = move_undone_sender(false);
    assert_eq!(sender, Some(a));
}

#[cfg(feature = "sync")]
#[test]
fn move_undone_names_nobody_when_senders_mix() {
    let (sender, _) = move_undone_sender(true);
    assert_eq!(sender, None);
}

#[test]
fn workspace_sessions_survive_import_concurrent_edits_and_ungroup() {
    use crate::browser::{NamedSession, SessionId};
    let (_sim, mut a, mut b) = pair((0, 0));
    let one = TreeId(a.commit_root("https://a.test/", "A"));
    let two = TreeId(a.commit_root("https://b.test/", "B"));
    let mut group = NamedSession {
        id: SessionId::fresh(),
        title: "Trip".into(),
        trees: vec![one, two],
    };
    a.b.import_sessions(&[group.clone()]).unwrap();
    a.b.import_sessions(&[NamedSession {
        id: SessionId::fresh(),
        ..group.clone()
    }])
    .unwrap();
    a.push();
    assert!(b.pull().forest_changed);
    let initial = b.b.named_sessions().unwrap();
    assert_eq!(initial, vec![group.clone()]);
    group.title = "Holiday".into();
    a.b.update_sessions(&initial, &[group.clone()]).unwrap();
    let mut moved = initial.clone();
    moved[0].trees.remove(0);
    b.b.update_sessions(&initial, &moved).unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    group.trees = vec![two];
    for d in [&a, &b] {
        assert_eq!(d.b.named_sessions().unwrap(), vec![group.clone()]);
    }
    b.b.update_sessions(&[group], &[]).unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    assert!(a.b.named_sessions().unwrap().is_empty());
    assert!(a.has(one.root()) && a.has(two.root()));
}

#[test]
fn workspace_notes_keep_both_offline_edits_and_resolve_explicitly() {
    use crate::browser::{tab_kind, NavigationTarget, TabKind};
    let (_sim, mut a, mut b) = pair((0, 0));
    let parent = a.commit_root("https://a.test/", "A");
    let id =
        a.b.create_note(NavigationTarget::ChildOf(parent), "List\n\n  red")
            .unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    let v = b.b.visit(id).unwrap();
    assert_eq!(v.parent, Some(parent));
    assert_eq!(tab_kind(&v.url), TabKind::Note);
    let start = b.b.note_versions(id).unwrap().remove(0);
    assert_eq!(start.text, "List\n\n  red");
    let av = a.b.save_note(id, &start.revision, "List\nblue").unwrap();
    b.b.save_note(id, &start.revision, "List\ngreen").unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    let versions = a.b.note_versions(id).unwrap();
    assert_eq!(versions, b.b.note_versions(id).unwrap());
    assert_eq!(versions.len(), 2);
    assert!(versions.contains(&av));
    let ids = versions
        .iter()
        .map(|n| n.revision.clone())
        .collect::<Vec<_>>();
    b.b.resolve_note(id, &ids, "List\nblue\ngreen").unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    let merged = a.b.note_versions(id).unwrap();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].text, "List\nblue\ngreen");
    assert_eq!(merged, b.b.note_versions(id).unwrap());
}

#[test]
fn workspace_undo_restores_group_and_note_after_snapshot() {
    use crate::browser::{NamedSession, NavigationTarget, SessionId};
    let (sim, mut a, mut b) = pair((0, 0));
    let note =
        a.b.create_note(NavigationTarget::Root, "Title\nLossless 100%")
            .unwrap();
    let group = NamedSession {
        id: SessionId::fresh(),
        title: "One".into(),
        trees: vec![TreeId(note)],
    };
    a.b.update_sessions(&[], &[group]).unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    assert_eq!(b.b.matching_visits("100%", 1).unwrap()[0].id, note);
    let v = b.b.note_versions(note).unwrap().remove(0);
    b.b.save_note(note, &v.revision, "Adjusted").unwrap();
    assert_eq!(b.b.note_history(note).unwrap(), [v.text]);
    full_exchange(&mut [&mut a, &mut b]);
    assert!(a.delete(note));
    a.take_snapshot();
    b.pull();
    assert!(b.b.named_sessions().unwrap().is_empty());
    assert!(b.b.note_versions(note).is_err());
    let count: i64 =
        b.b.connection
            .query_row("SELECT count(*) FROM note_history", [], |row| row.get(0))
            .unwrap();
    assert_eq!(count, 0);
    assert!(a.undo());
    a.take_snapshot();
    let mut c = sim.device("C", 0);
    full_exchange(&mut [&mut a, &mut b, &mut c]);
    for d in [&a, &b, &c] {
        let sessions = d.b.named_sessions().unwrap();
        assert_eq!(sessions.len(), 1);
        let id = sessions[0].trees[0].root();
        assert_ne!(id, note);
        assert_eq!(d.b.note_versions(id).unwrap()[0].text, "Adjusted");
    }
}

#[test]
fn workspace_note_stale_editor_forks_once_and_rejects_oversize_atomically() {
    use crate::browser::{Navigation, NavigationTarget, Visibility};
    let (_sim, mut a, mut b) = pair((0, 0));
    let id = a.b.create_note(NavigationTarget::Root, "one").unwrap();
    let mut nav = Navigation::default();
    a.b.select_native(&mut nav, id, Visibility::Selected)
        .unwrap();
    assert_eq!(a.b.current_id().unwrap(), Some(id));
    let base = a.b.note_versions(id).unwrap()[0].revision.clone();
    a.b.save_note(id, &base, "two").unwrap();
    let mut fork = a.b.save_note(id, &base, "three").unwrap();
    for i in 0..15 {
        fork =
            a.b.save_note(id, &fork.revision, &format!("edit {i}"))
                .unwrap();
    }
    assert!(a
        .b
        .save_note(id, &fork.revision, &"x".repeat(128 * 1024 + 1))
        .is_err());
    assert_eq!(a.b.note_history(id).unwrap().len(), 10);
    full_exchange(&mut [&mut a, &mut b]);
    assert_eq!(b.b.note_versions(id).unwrap().len(), 2);
    assert!(b.b.note_versions(id).unwrap().contains(&fork));
    assert_converged(&[&a, &b]);
}

#[test]
fn workspace_large_initial_library_uses_batches_and_does_not_replace_a_stream() {
    use crate::browser::NavigationTarget;
    let (_sim, mut a, mut b) = pair((0, 0));
    let mut ids = Vec::new();
    for n in 0..31 {
        ids.push(
            a.b.create_note(
                NavigationTarget::Root,
                &format!("Note {n}\n{}", "x".repeat(128 * 1024 - 12)),
            )
            .unwrap(),
        );
    }
    let pass = Pass::for_test();
    assert!(a
        .b
        .ledger_plan_snapshot(&pass, false, true)
        .unwrap()
        .is_none());
    assert!(a.push() >= 4);
    b.pull();
    assert!(a
        .b
        .ledger_plan_snapshot(&pass, false, false)
        .unwrap()
        .is_none());
    assert_eq!(a.push(), 0);
    for id in ids {
        assert_eq!(
            a.b.note_versions(id).unwrap(),
            b.b.note_versions(id).unwrap()
        );
    }
}

#[test]
fn workspace_links_and_native_destinations_survive_reopening() {
    use crate::browser::{Navigation, NavigationTarget, Visibility};
    let (_sim, mut a, mut b) = pair((0, 0));
    let note =
        a.b.create_note(NavigationTarget::Root, "Kitchen\nTry this one")
            .unwrap();
    let mut nav = Navigation::default();
    a.b.select_native(&mut nav, note, Visibility::Selected)
        .unwrap();
    assert_eq!(a.b.preview(note).unwrap().snippet, "Try this one");
    let child =
        a.b.plant(Some(note), &[Url::parse("https://wood.example/").unwrap()])
            .unwrap()[0]
            .id;
    let addr = a.b.restore(&mut nav, note).unwrap();
    assert!(a
        .b
        .navigate(&mut nav, addr, NavigationTarget::Root)
        .is_err());
    let ticket = nav.pending_ticket().unwrap();
    nav.started(ticket);
    assert!(a
        .b
        .commit_load(
            &mut nav,
            ticket,
            Url::parse("https://wood.example/").unwrap(),
            Visibility::Selected
        )
        .is_err());
    full_exchange(&mut [&mut a, &mut b]);
    assert_eq!(b.b.visit(child).unwrap().parent, Some(note));
    assert_eq!(b.b.preview(note).unwrap().title, "Kitchen");
    assert_converged(&[&a, &b]);
}
