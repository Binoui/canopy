use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection};
use url::Url;

use super::*;
use crate::browser::settle::BranchBatch;
use crate::browser::MoveSet;
use crate::browser::{
    Browser, DeleteId, Deleted, DeviceId, Move, MoveTo, Navigation, NavigationTarget, Slot,
    SourceContext, TabPlacement, TreeId, Visibility, VisitId, VisitState,
};

fn browser() -> Browser {
    Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap()
}

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }
    fn usize(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound
    }
    fn pick<'a, T>(&mut self, slice: &'a [T]) -> Option<&'a T> {
        if slice.is_empty() {
            None
        } else {
            Some(&slice[self.usize(slice.len())])
        }
    }
}

#[test]
fn hlc_issue_and_observe_are_monotonic() {
    let me = DeviceId(ulid::Ulid::new());
    let other = DeviceId(ulid::Ulid::new());
    let mut hlc = Hlc::new(0, 0, me);
    let s1 = hlc.issue(1000);
    let s2 = hlc.issue(1000);
    let s3 = hlc.issue(900);
    assert!(s1 < s2 && s2 < s3);
    assert_eq!((s1.ms, s1.n), (1000, 0));
    assert_eq!((s2.ms, s2.n), (1000, 1));
    assert_eq!((s3.ms, s3.n), (1000, 2));

    hlc.observe(Stamp {
        ms: 5000,
        n: 7,
        device: other,
        cut: false,
    });
    let s4 = hlc.issue(1001);
    assert_eq!((s4.ms, s4.n, s4.device, s4.cut), (5000, 8, me, false));
    assert_eq!(s4.repair(), Stamp { cut: true, ..s4 });
    assert!(s4 < s4.repair());
}

#[test]
fn pages_planted_by_a_command_are_recorded_as_the_owners_own_actions_are() {
    let mut b = browser();
    let pass = Pass::for_test();
    let recorded = |b: &mut Browser| {
        let batch = b.ledger_take_batch(&pass).unwrap().unwrap();
        b.ledger_acked(&pass, batch.seq).unwrap();
        let (.., rows) = decode_outgoing(&batch).unwrap();
        let address: HashMap<VisitId, String> = rows
            .iter()
            .filter_map(|row| match (&row.entity, row.field, &row.value) {
                (Entity::Page(id), Some(Field::Url), Value::Text(url)) => Some((*id, url.clone())),
                _ => None,
            })
            .collect();
        let mut rows: Vec<String> = rows
            .into_iter()
            .map(|row| {
                // Ids, times and stamps differ from one action to the next.
                let entity = match row.entity {
                    Entity::Page(id) => address[&id].clone(),
                    Entity::Tree(_) => "tree".into(),
                    other => panic!("{other:?}"),
                };
                let value = match row.value {
                    Value::Born(_) => "born".into(),
                    Value::Parent(ParentValue::Root(_)) => "a first page".into(),
                    Value::Parent(ParentValue::Child(parent)) => address[&parent].clone(),
                    Value::Time(at) => at.map_or("no time", |_| "a time").into(),
                    Value::Seat(mark) => mark.map_or("no seat", |m| m.seat.as_str()).into(),
                    other => format!("{other:?}"),
                };
                format!("{entity} {} = {value}", row.raw_field)
            })
            .collect();
        rows.sort();
        rows
    };
    let link = |b: &mut Browser, parent: VisitId, address: &str| {
        let source = SourceContext {
            page_url: url("https://a.test/"),
            citation_url: None,
            link_text: String::new(),
            excerpt: String::new(),
        };
        b.queue_link(parent, url(address), source).unwrap()
    };
    b.add_roots(&[url("https://first.test/")]).unwrap();
    recorded(&mut b);

    let root = b.add_roots(&[url("https://a.test/")]).unwrap()[0];
    b.set_later(root, true).unwrap();
    link(&mut b, root, "https://a.test/1");
    link(&mut b, root, "https://a.test/2");
    let by_hand = recorded(&mut b);
    assert!(by_hand.contains(&"https://a.test/ seat = pinned".to_owned()));
    assert!(by_hand.contains(&"https://a.test/1 opened = no time".to_owned()));

    let root = b.plant(None, &[url("https://a.test/")]).unwrap()[0].id;
    let waiting = [url("https://a.test/1"), url("https://a.test/2")];
    assert!(b.plant(Some(root), &waiting).unwrap().iter().all(|p| p.new));
    assert_eq!(recorded(&mut b), by_hand);

    assert!(b
        .plant(Some(root), &waiting)
        .unwrap()
        .iter()
        .all(|p| !p.new));
    assert!(b.ledger_take_batch(&pass).unwrap().is_none());
    b.ledger_check().unwrap();
}

#[test]
fn batch_take_ack_reedit_and_cap() {
    let mut b = browser();
    let pass = Pass::for_test();
    assert!(b.ledger_take_batch(&pass).unwrap().is_none());

    let root = b.add_roots(&[url("https://a.test/")]).unwrap()[0];
    let batch1 = b.ledger_take_batch(&pass).unwrap().unwrap();
    assert_eq!(batch1.seq, 1);
    assert_eq!(batch1.kind, OutKind::Batch);
    assert_eq!(b.ledger_unacked(&pass).unwrap(), vec![batch1.clone()]);
    assert!(b.ledger_take_batch(&pass).unwrap().is_none());

    let (dev, seq, kind, min_reader, rows) = decode_outgoing(&batch1).unwrap();
    assert_eq!(dev, b.ledger_device_id().unwrap());
    assert_eq!(seq, 1);
    assert_eq!(kind, OutKind::Batch);
    assert_eq!(min_reader, 1);
    assert!(rows
        .iter()
        .any(|a| a.entity == Entity::Page(root) && a.field == Some(Field::Url)));

    b.rename_tree(TreeId(root), "In Flight Rename").unwrap();
    b.ledger_acked(&pass, 1).unwrap();
    b.ledger_acked(&pass, 1).unwrap();
    assert!(b.ledger_unacked(&pass).unwrap().is_empty());

    let batch2 = b.ledger_take_batch(&pass).unwrap().unwrap();
    assert_eq!(batch2.seq, 2);
    let (_, _, _, _, rows2) = decode_outgoing(&batch2).unwrap();
    assert_eq!(rows2.len(), 1);
    assert_eq!(rows2[0].field, Some(Field::Name));
    assert_eq!(
        rows2[0].value,
        Value::Name(Some("In Flight Rename".to_owned()))
    );
    b.ledger_acked(&pass, 2).unwrap();

    let urls: Vec<Url> = (0..300)
        .map(|i| url(&format!("https://cap.test/{i}")))
        .collect();
    b.add_roots(&urls).unwrap();
    let big1 = b.ledger_take_batch(&pass).unwrap().unwrap();
    let (_, _, _, _, big1_rows) = decode_outgoing(&big1).unwrap();
    assert_eq!(big1_rows.len(), BATCH_CAP);
    let big2 = b.ledger_take_batch(&pass).unwrap().unwrap();
    let (_, _, _, _, big2_rows) = decode_outgoing(&big2).unwrap();
    assert!(!big2_rows.is_empty() && big2_rows.len() <= BATCH_CAP);
    assert!(b.ledger_take_batch(&pass).unwrap().is_none());
    b.ledger_acked(&pass, big1.seq).unwrap();
    b.ledger_acked(&pass, big2.seq).unwrap();
    b.ledger_check().unwrap();
}

#[test]
fn a_tree_stowed_by_a_command_is_recorded_as_the_owners_own_move_is() {
    use crate::browser::Stow;
    let mut b = browser();
    let pass = Pass::for_test();
    let roots: Vec<TreeId> = (0..4)
        .map(|i| url(&format!("https://{i}.test/")))
        .map(|address| TreeId(b.add_roots(&[address]).unwrap()[0]))
        .collect();
    let recorded = |b: &mut Browser| {
        let batch = b.ledger_take_batch(&pass).unwrap().unwrap();
        b.ledger_acked(&pass, batch.seq).unwrap();
        let (.., rows) = decode_outgoing(&batch).unwrap();
        let mut rows: Vec<(bool, Option<Field>, &str)> = rows
            .into_iter()
            .map(|row| {
                // Times, stamps and the shelf key differ from one move to the next.
                let value = match row.value {
                    Value::Library(LibraryValue::Settled { .. }) => "settled",
                    Value::Library(LibraryValue::Saved { .. }) => "saved",
                    _ => "",
                };
                (matches!(row.entity, Entity::Tree(_)), row.field, value)
            })
            .collect();
        rows.sort_by_key(|row| format!("{row:?}"));
        rows
    };
    recorded(&mut b);
    b.place_tree(roots[0], Move::History).unwrap();
    let closed = recorded(&mut b);
    assert!(closed.iter().all(|(tree, ..)| *tree) && closed.len() >= 2);
    b.stow_tree(roots[1], Stow::History, &[]).unwrap().unwrap();
    assert_eq!(recorded(&mut b), closed);
    b.place_tree(roots[2], Move::Shelf(Slot::First)).unwrap();
    let saved = recorded(&mut b);
    assert_ne!(saved, closed);
    b.stow_tree(roots[3], Stow::Saved, &[]).unwrap().unwrap();
    assert_eq!(recorded(&mut b), saved);
    assert!(b.stow_tree(roots[3], Stow::Saved, &[]).unwrap().is_none());
    assert!(b.ledger_take_batch(&pass).unwrap().is_none());
    b.ledger_check().unwrap();
}

#[test]
fn snapshot_filters_gone_pages_and_respects_authors_and_repairs() {
    let mut b = browser();
    let pass = Pass::for_test();
    let me = b.ledger_device_id().unwrap();
    let former = DeviceId(ulid::Ulid::new());
    let remote = DeviceId(ulid::Ulid::new());

    let roots = b
        .add_roots(&[url("https://keep.test/"), url("https://drop.test/")])
        .unwrap();
    let keep = roots[0];
    let drop_root = roots[1];
    b.connection
        .execute(
            "INSERT INTO visit_events(visit_id, kind, at) VALUES (?1, 'new', 100)",
            [drop_root.to_string()],
        )
        .unwrap();
    let drop_event_uid: String = b
        .connection
        .query_row(
            "SELECT uid FROM visit_events WHERE visit_id = ?1",
            [drop_root.to_string()],
            |r| r.get(0),
        )
        .unwrap();

    b.delete_branch(drop_root).unwrap().unwrap();

    let batch = b.ledger_take_batch(&pass).unwrap().unwrap();
    assert!(b.ledger_take_snapshot(&pass, false).is_err());
    b.ledger_acked(&pass, batch.seq).unwrap();

    b.connection
        .execute(
            "INSERT INTO sync_former(device_id) VALUES (?1)",
            [former.to_string()],
        )
        .unwrap();
    b.connection
        .execute(
            "UPDATE sync_ledger SET stamp_dev = ?1 WHERE entity = ?2 AND field = 'title'",
            params![former.to_string(), format!("p:{keep}")],
        )
        .unwrap();
    b.connection
        .execute(
            "UPDATE sync_ledger SET stamp_dev = ?1, mine = 0 WHERE entity = ?2 AND field = 'url'",
            params![remote.to_string(), format!("p:{keep}")],
        )
        .unwrap();
    b.connection
        .execute(
            "UPDATE sync_ledger SET stamp_dev = ?1, stamp_cut = 1, mine = 0 WHERE entity = ?2 AND field = 'parent'",
            params![remote.to_string(), format!("p:{keep}")],
        )
        .unwrap();

    let snap_mine = b.ledger_take_snapshot(&pass, false).unwrap();
    assert_eq!(snap_mine.kind, OutKind::Snapshot);
    let (dev, _, kind, _, rows_mine) = decode_outgoing(&snap_mine).unwrap();
    assert_eq!(dev, me);
    assert_eq!(kind, OutKind::Snapshot);

    assert!(rows_mine
        .iter()
        .any(|a| a.entity == Entity::Page(drop_root) && a.field == Some(Field::Gone)));
    assert!(!rows_mine
        .iter()
        .any(|a| a.entity == Entity::Page(drop_root) && a.field != Some(Field::Gone)));
    assert!(!rows_mine
        .iter()
        .any(|a| a.entity == Entity::Event(EventUid(drop_event_uid.clone()))));

    let title_row = rows_mine
        .iter()
        .find(|a| a.entity == Entity::Page(keep) && a.field == Some(Field::Title))
        .expect("former device row must be in snapshot");
    assert_eq!(title_row.stamp.device, former);
    let repair_row = rows_mine
        .iter()
        .find(|a| a.entity == Entity::Page(keep) && a.field == Some(Field::Parent))
        .expect("cycle repair row must be in snapshot");
    assert_eq!(repair_row.stamp.device, remote);
    assert!(repair_row.stamp.cut);
    assert!(
        !rows_mine
            .iter()
            .any(|a| a.entity == Entity::Page(keep) && a.field == Some(Field::Url)),
        "another device's ordinary row stays out of all=false snapshot"
    );

    b.ledger_acked(&pass, snap_mine.seq).unwrap();

    let snap_all = b.ledger_take_snapshot(&pass, true).unwrap();
    let (_, _, _, _, rows_all) = decode_outgoing(&snap_all).unwrap();
    assert!(rows_all
        .iter()
        .any(|a| a.entity == Entity::Page(keep) && a.field == Some(Field::Url)));
    assert!(!rows_all
        .iter()
        .any(|a| a.entity == Entity::Page(drop_root) && a.field != Some(Field::Gone)));
    b.ledger_acked(&pass, snap_all.seq).unwrap();
}

#[test]
fn property_10000_random_browser_operations_pass_ledger_check() {
    let mut rng = Rng::new(0xC0FF_EE42_9876_5432);
    let pass = Pass::for_test();
    let mut total_ops = 0usize;
    let mut op_counts = [0usize; 17];

    for session in 0..100usize {
        let mut b = browser();
        let mut nav = Navigation::default();
        let mut last_delete: Option<(DeleteId, Deleted)> = None;
        let mut last_put_away: Option<BranchBatch> = None;
        let mut url_seq = 0usize;

        let seed_roots = b
            .add_roots(&[
                url(&format!("https://s{session}.test/r0")),
                url(&format!("https://s{session}.test/r1")),
            ])
            .unwrap();
        b.ledger_check().unwrap();
        let _ = seed_roots;

        for _step in 0..100usize {
            let snap = b.snapshot().unwrap();
            let trees = b.tree_states().unwrap();
            let opened: Vec<VisitId> = snap
                .visits
                .iter()
                .filter(|v| v.state == VisitState::Opened)
                .map(|v| v.id)
                .collect();
            let queued: Vec<VisitId> = snap
                .visits
                .iter()
                .filter(|v| v.state == VisitState::Queued)
                .map(|v| v.id)
                .collect();
            let all_visits: Vec<VisitId> = snap.visits.iter().map(|v| v.id).collect();
            let non_roots: Vec<VisitId> = snap
                .visits
                .iter()
                .filter(|v| v.parent.is_some())
                .map(|v| v.id)
                .collect();
            let tree_ids: Vec<TreeId> = trees.iter().map(|t| t.root).collect();

            let op = rng.usize(17);
            op_counts[op] += 1;
            match op {
                0 => {
                    url_seq += 1;
                    let u = url(&format!("https://s{session}.test/new-root-{url_seq}"));
                    b.navigate(&mut nav, u.clone(), NavigationTarget::Root)
                        .unwrap();
                    let ticket = nav.pending_ticket().unwrap();
                    nav.started(ticket);
                    let vis = if rng.usize(4) == 0 {
                        Visibility::Hidden
                    } else {
                        Visibility::Selected
                    };
                    b.commit_load(&mut nav, ticket, u, vis).unwrap();
                }
                1 => {
                    if let Some(&parent) = rng.pick(&opened) {
                        url_seq += 1;
                        let u = url(&format!("https://s{session}.test/child-{url_seq}"));
                        b.navigate(&mut nav, u.clone(), NavigationTarget::ChildOf(parent))
                            .unwrap();
                        let ticket = nav.pending_ticket().unwrap();
                        nav.started(ticket);
                        b.commit_load(&mut nav, ticket, u, Visibility::Selected)
                            .unwrap();
                    }
                }
                2 => {
                    if let Some(&parent) = rng.pick(&opened) {
                        url_seq += 1;
                        let parent_url = b.visit(parent).unwrap().url;
                        let u = url(&format!("https://s{session}.test/q-{url_seq}"));
                        let _ = b.queue_link(
                            parent,
                            u,
                            SourceContext {
                                page_url: parent_url,
                                citation_url: None,
                                link_text: format!("Link {url_seq}"),
                                excerpt: format!("Excerpt {url_seq}"),
                            },
                        );
                    }
                }
                3 => {
                    let target = rng.pick(&queued).or_else(|| rng.pick(&all_visits)).copied();
                    if let Some(id) = target {
                        let u = b.restore(&mut nav, id).unwrap();
                        let ticket = nav.pending_ticket().unwrap();
                        nav.started(ticket);
                        let commit_url = if rng.usize(3) == 0 {
                            url_seq += 1;
                            url(&format!("https://s{session}.test/redir-{url_seq}"))
                        } else {
                            u
                        };
                        b.commit_load(&mut nav, ticket, commit_url, Visibility::Selected)
                            .unwrap();
                    }
                }
                4 => {
                    if let Some(doc) = nav.current.clone() {
                        url_seq += 1;
                        b.title_for_document(&nav, &doc, &format!("Title {url_seq}"))
                            .unwrap();
                    }
                }
                5 => {
                    if let Some(&id) = rng.pick(&opened) {
                        b.set_later(id, rng.usize(2) == 0).unwrap();
                    }
                }
                6 => {
                    if let Some(&id) = rng.pick(&queued) {
                        b.dismiss(id).unwrap();
                    }
                }
                7 => {
                    if let Some(&head) = rng.pick(&non_roots) {
                        if let Ok(Some(put)) = b.put_away_branches(&[head]) {
                            last_put_away = Some(put.batch);
                        }
                    }
                }
                8 => {
                    if let Some(batch) = last_put_away.take() {
                        let _ = b.undo_put_away(&batch).unwrap();
                    }
                }
                9 => {
                    if let Some(&t) = rng.pick(&tree_ids) {
                        let name = if rng.usize(3) == 0 {
                            String::new()
                        } else {
                            url_seq += 1;
                            format!("Tree {url_seq}")
                        };
                        b.rename_tree(t, &name).unwrap();
                    }
                }
                10 => {
                    if let Some(&t) = rng.pick(&tree_ids) {
                        let slot = match rng.usize(3) {
                            0 => Slot::First,
                            1 => Slot::End,
                            _ => rng.pick(&tree_ids).copied().map_or(Slot::End, Slot::Before),
                        };
                        let mv = match rng.usize(6) {
                            0 => Move::Open,
                            1 => Move::Continue,
                            2 => Move::Tabs(slot),
                            3 => Move::Pin(rng.usize(2) == 0),
                            4 => Move::Shelf(slot),
                            _ => Move::History,
                        };
                        b.place_tree(t, mv).unwrap();
                    }
                }
                11 => {
                    if let Some(&head) = rng.pick(&all_visits) {
                        let to = match rng.usize(3) {
                            0 => rng
                                .pick(&opened)
                                .copied()
                                .map(MoveTo::Page)
                                .unwrap_or(MoveTo::OwnTree(TabPlacement::End)),
                            1 => rng
                                .pick(&tree_ids)
                                .copied()
                                .map(MoveTo::Tree)
                                .unwrap_or(MoveTo::OwnTree(TabPlacement::End)),
                            _ => MoveTo::OwnTree(TabPlacement::End),
                        };
                        let _ = b.move_pages(MoveSet::Branch(head), to).unwrap();
                    }
                }
                12 => {
                    if rng.usize(3) == 0 {
                        let hist: Vec<TreeId> = trees
                            .iter()
                            .filter(|t| matches!(t.place(), crate::browser::Place::History { .. }))
                            .map(|t| t.root)
                            .collect();
                        if let Some(&t) = rng.pick(&hist) {
                            if let Some((id, del, _)) = b.delete_trees(&[t]).unwrap() {
                                last_delete = Some((id, del));
                            }
                        }
                    } else if let Some(&head) = rng.pick(&all_visits) {
                        if let Some((id, del, _)) = b.delete_branch(head).unwrap() {
                            last_delete = Some((id, del));
                        }
                    }
                }
                13 => {
                    if let Some((id, del)) = last_delete.take() {
                        let copies = b.undo_delete(id, &del).unwrap();
                        if let Some(batch) = last_put_away.as_mut() {
                            batch.remap(&copies);
                        }
                    }
                }
                14 => {
                    let bms = b.bookmarks().unwrap();
                    match rng.usize(3) {
                        0 => {
                            url_seq += 1;
                            let draft = crate::browser::BookmarkDraft::new(
                                crate::browser::BookmarkUrl::try_from_url(url(&format!(
                                    "https://bm{session}.test/{url_seq}"
                                )))
                                .unwrap(),
                                &format!("BM {url_seq}"),
                                None,
                            );
                            b.add_bookmark(draft).unwrap();
                        }
                        1 => {
                            b.toggle_current_bookmark().unwrap();
                        }
                        _ => {
                            if let Some(bm) = rng.pick(&bms) {
                                b.remove_bookmarks(&crate::browser::BookmarkSelection::One(bm.id))
                                    .unwrap();
                            }
                        }
                    }
                }
                15 => {
                    if let Some(&t) = rng.pick(&tree_ids) {
                        b.decline(&format!("tree {}", t.root()).parse().unwrap())
                            .unwrap();
                    }
                    if let Some(doc) = nav.current.clone() {
                        let _ = b.scroll_for_document(&nav, &doc, (rng.usize(2000)) as i64);
                    }
                }
                _ => {
                    while let Some(out) = b.ledger_take_batch(&pass).unwrap() {
                        let (_, _, _, _, assertions) = decode_outgoing(&out).unwrap();
                        assert!(!assertions.is_empty());
                        b.ledger_acked(&pass, out.seq).unwrap();
                    }
                    if rng.usize(3) == 0 {
                        let snap_out = b.ledger_take_snapshot(&pass, false).unwrap();
                        let (_, _, kind, _, _) = decode_outgoing(&snap_out).unwrap();
                        assert_eq!(kind, OutKind::Snapshot);
                        b.ledger_acked(&pass, snap_out.seq).unwrap();
                    }
                }
            }

            b.ledger_check().unwrap_or_else(|err| {
                panic!(
                    "ledger_check failed at session {session} op {total_ops} (kind {op}): {err:#}"
                )
            });
            total_ops += 1;
        }
    }

    assert_eq!(total_ops, 10_000);
    for (op, count) in op_counts.iter().enumerate() {
        assert!(*count > 0, "op {op} never ran");
    }
    let _ = HashSet::<VisitId>::new();
}

#[test]
fn ledger_check_passes_after_schema_18_migration_and_catches_drift() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forest.sqlite3");
    let mut b = Browser::open(&path).unwrap();
    let roots = b
        .add_roots(&[
            url("https://tab.test/"),
            url("https://shelf.test/"),
            url("https://hist.test/"),
        ])
        .unwrap();
    let child = b
        .queue_link(
            roots[0],
            url("https://queued.test/"),
            SourceContext {
                page_url: url("https://tab.test/"),
                citation_url: Some(url("https://tab.test/#ref")),
                link_text: "Link".to_owned(),
                excerpt: "Quote".to_owned(),
            },
        )
        .unwrap();
    b.dismiss(child).unwrap();
    b.rename_tree(TreeId(roots[1]), "Saved Tree").unwrap();
    b.place_tree(TreeId(roots[1]), Move::Shelf(Slot::End))
        .unwrap();
    b.place_tree(TreeId(roots[2]), Move::History).unwrap();
    b.add_bookmark(crate::browser::BookmarkDraft::new(
        crate::browser::BookmarkUrl::try_from_url(url("https://bm.test/")).unwrap(),
        "Bookmark",
        None,
    ))
    .unwrap();
    b.decline(&format!("tree {}", roots[0]).parse().unwrap())
        .unwrap();
    b.connection
        .execute(
            "INSERT INTO visit_events(visit_id, kind, at) VALUES (?1, 'new', 1234)",
            [roots[0].to_string()],
        )
        .unwrap();
    crate::browser::places::legacy_18(&b.connection);
    drop(b);

    let b = Browser::open(&path).unwrap();
    b.ledger_check().unwrap();

    b.connection
        .execute("UPDATE sync_state SET applying = 1 WHERE singleton = 1", [])
        .unwrap();
    b.connection
        .execute(
            "UPDATE visits SET title = 'drifted' WHERE id = ?1",
            [roots[0].to_string()],
        )
        .unwrap();
    b.connection
        .execute("UPDATE sync_state SET applying = 0 WHERE singleton = 1", [])
        .unwrap();
    assert!(b.ledger_check().is_err());
}

#[test]
#[ignore = "timing: wall-clock microbenchmark sensitive to debug and CI load; run with --release -- --ignored"]
fn commit_load_trigger_overhead() {
    use std::time::Instant;

    // Alone: the simulated exchanges' SQLite work beside it would be measured too.
    let _alone = super::exchange::HEAVY
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    fn run_commits(b: &mut Browser, n: usize, prefix: &str) -> f64 {
        let mut nav = Navigation::default();
        let root = b
            .add_roots(&[url(&format!("https://{prefix}.test/root"))])
            .unwrap()[0];
        let mut parent = root;
        for i in 0..10usize {
            let u = url(&format!("https://{prefix}.test/warm/{i}"));
            b.navigate(&mut nav, u.clone(), NavigationTarget::ChildOf(parent))
                .unwrap();
            let t = nav.pending_ticket().unwrap();
            nav.started(t);
            b.commit_load(&mut nav, t, u, Visibility::Selected).unwrap();
            parent = nav.current.as_ref().unwrap().visit;
        }
        let start = Instant::now();
        for i in 0..n {
            let u = url(&format!("https://{prefix}.test/p/{i}"));
            b.navigate(&mut nav, u.clone(), NavigationTarget::ChildOf(parent))
                .unwrap();
            let t = nav.pending_ticket().unwrap();
            nav.started(t);
            b.commit_load(&mut nav, t, u, Visibility::Selected).unwrap();
            if i % 8 == 0 {
                parent = nav.current.as_ref().unwrap().visit;
            }
        }
        start.elapsed().as_secs_f64() * 1_000_000.0 / (n as f64)
    }

    fn drop_capture_triggers(c: &Connection) {
        let names: Vec<String> = {
            let mut stmt = c
                .prepare("SELECT name FROM sqlite_master WHERE type='trigger' AND name LIKE 'sync_capture_%'")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        for name in names {
            c.execute(&format!("DROP TRIGGER \"{name}\""), []).unwrap();
        }
    }

    let mut mem_with = Vec::new();
    let mut mem_without = Vec::new();
    for trial in 0..5usize {
        let mut b_on = browser();
        mem_with.push(run_commits(&mut b_on, 200, &format!("mon{trial}")));
        let mut b_off = browser();
        drop_capture_triggers(&b_off.connection);
        mem_without.push(run_commits(&mut b_off, 200, &format!("moff{trial}")));
    }
    mem_with.sort_by(f64::total_cmp);
    mem_without.sort_by(f64::total_cmp);

    let base_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = tempfile::tempdir_in(&base_dir).unwrap();
    let mut disk_with = Vec::new();
    let mut disk_without = Vec::new();
    for trial in 0..5usize {
        let p_on = dir.path().join(format!("on-{trial}.sqlite3"));
        let mut b_on = Browser::open(&p_on).unwrap();
        disk_with.push(run_commits(&mut b_on, 60, &format!("don{trial}")));
        let p_off = dir.path().join(format!("off-{trial}.sqlite3"));
        let mut b_off = Browser::open(&p_off).unwrap();
        drop_capture_triggers(&b_off.connection);
        disk_without.push(run_commits(&mut b_off, 60, &format!("doff{trial}")));
    }
    disk_with.sort_by(f64::total_cmp);
    disk_without.sort_by(f64::total_cmp);

    eprintln!(
        "commit_load in-memory (us/op, 5x200): without={:.1} [{:.1}..{:.1}], with={:.1} [{:.1}..{:.1}], delta={:+.1} us",
        mem_without[2],
        mem_without[0],
        mem_without[4],
        mem_with[2],
        mem_with[0],
        mem_with[4],
        mem_with[2] - mem_without[2],
    );
    eprintln!(
        "commit_load on-disk WAL (us/op, 5x60): without={:.1} [{:.1}..{:.1}], with={:.1} [{:.1}..{:.1}], delta={:+.1} us",
        disk_without[2],
        disk_without[0],
        disk_without[4],
        disk_with[2],
        disk_with[0],
        disk_with[4],
        disk_with[2] - disk_without[2],
    );
    assert!(
        mem_with[2] - mem_without[2] < 2_000.0,
        "trigger CPU overhead too high: {:.1} us",
        mem_with[2] - mem_without[2]
    );
}

#[test]
#[ignore]
fn real_forest_seed_from_env() {
    use std::time::Instant;

    let path = std::path::PathBuf::from(
        std::env::var("CANOPY_SEED_FOREST_COPY")
            .expect("set CANOPY_SEED_FOREST_COPY to a copy of forest.sqlite3"),
    );
    let size_before = std::fs::metadata(&path).unwrap().len();
    let start = Instant::now();
    let b = Browser::open(&path).unwrap();
    let elapsed = start.elapsed();
    b.ledger_check().unwrap();

    let count = |table: &str| -> i64 {
        b.connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    let visits = count("visits");
    let trees = count("tree_state");
    let events = count("visit_events");
    let origins = count("origins");
    let bookmarks = count("bookmarks");
    let declined = count("declined_suggestions");
    let ledger = count("sync_ledger");
    b.connection
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    drop(b);
    let size_after = std::fs::metadata(&path).unwrap().len();
    let growth = size_after as i64 - size_before as i64;
    eprintln!(
        "real_forest_seed: visits={visits} trees={trees} events={events} origins={origins} bookmarks={bookmarks} declined={declined}"
    );
    eprintln!(
        "real_forest_seed: ledger_rows={ledger} seed_ms={:.1} size_before={size_before} size_after={size_after} growth_bytes={growth} ({:.2} MiB) ledger_check=ok",
        elapsed.as_secs_f64() * 1000.0,
        growth as f64 / (1024.0 * 1024.0),
    );
}

#[test]
fn snapshot_marks_a_gone_pages_rows_sent() {
    let mut b = browser();
    let pass = Pass::for_test();
    let mut nav = Navigation::default();
    let u = url("https://r.test/");
    b.navigate(&mut nav, u.clone(), NavigationTarget::Root)
        .unwrap();
    let t = nav.pending_ticket().unwrap();
    nav.started(t);
    b.commit_load(&mut nav, t, u, Visibility::Selected).unwrap();
    let r = nav.current.as_ref().unwrap().visit;
    while let Some(out) = b.ledger_take_batch(&pass).unwrap() {
        b.ledger_acked(&pass, out.seq).unwrap();
    }
    let q = b
        .queue_link(
            r,
            url("https://r.test/q"),
            SourceContext {
                page_url: url("https://r.test/"),
                citation_url: None,
                link_text: "Q".into(),
                excerpt: String::new(),
            },
        )
        .unwrap();
    b.delete_branch(q).unwrap().unwrap();
    let rows_of_q = |o: &Outgoing| -> Vec<String> {
        decode_outgoing(o)
            .unwrap()
            .4
            .into_iter()
            .filter(|a| a.entity.encode() == format!("p:{q}"))
            .map(|a| a.raw_field)
            .collect()
    };
    let snap = b.ledger_take_snapshot(&pass, false).unwrap();
    assert_eq!(rows_of_q(&snap), ["gone"]);
    b.ledger_acked(&pass, snap.seq).unwrap();
    let next = b.ledger_take_batch(&pass).unwrap();
    assert!(next.map(|o| rows_of_q(&o)).unwrap_or_default().is_empty());
}

/// A test that shadows its world holds two at once. With a timing test queued for the lock
/// alone, the second world must not wait behind it, or neither ever runs.
#[test]
fn a_second_world_on_one_thread_does_not_wait_behind_a_timing_test() {
    use super::exchange::{Sim, HEAVY};
    let first = Sim::new();
    let timing = std::thread::spawn(|| drop(HEAVY.write()));
    // Give the writer time to queue behind the first world's hold.
    std::thread::sleep(std::time::Duration::from_millis(50));
    let second = Sim::new();
    drop((first, second));
    timing.join().unwrap();
}

/// A rule that orphans a page breaks `forest_on` inside the apply: everything rolls back,
/// cursors included, and the file is byte-identical.
#[test]
fn a_rule_that_orphans_a_page_rolls_the_apply_back_byte_for_byte() {
    use super::exchange::Sim;
    use super::merge::Structure;
    use super::project::FAULT;

    fn orphan_one(st: &mut Structure) {
        let child = st
            .parent
            .iter()
            .find_map(|(p, v)| matches!(v, ParentValue::Child(_)).then_some(*p))
            .expect("a child page");
        st.parent
            .insert(child, ParentValue::Child(VisitId(ulid::Ulid::new())));
    }

    let sim = Sim::new();
    let mut a = sim.device("A", 0);
    let mut b = sim.device("B", 0);
    let r = a.commit_root("https://root.test/", "Root");
    a.commit_child(r, "https://child.test/", "Child").unwrap();
    a.push();
    b.enroll();
    let items = sim.server(|s| s.fetch(a.id(), 0));
    let incoming = || {
        items
            .iter()
            .map(|o| Incoming::from_outgoing(o).unwrap())
            .collect::<Vec<_>>()
    };

    let before = b.file_bytes();
    FAULT.set(Some(orphan_one));
    let result = b.b.ledger_apply_at(&Pass::for_test(), incoming(), b.wall());
    FAULT.set(None);
    let err = result.expect_err("the broken projection must not commit");
    assert_eq!(b.file_bytes(), before, "rolled back byte for byte: {err:#}");
    assert!(b.b.ledger_cursors(&Pass::for_test()).unwrap().is_empty());

    b.apply(items.clone());
    assert!(b.has(r));
    b.check();
}

/// Two copies of a real forest as two devices with distinct ids: a few edits on each, an
/// initial snapshot each way, then a full exchange. Set `CANOPY_REAL_FOREST_A` and
/// `CANOPY_REAL_FOREST_B` to two copies of forest.sqlite3, never the original.
#[test]
#[ignore]
fn real_forest_two_devices_exchange() {
    use super::exchange::{assert_converged, full_exchange, synced_view, Sim};
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    let copy = |var: &str| {
        std::path::PathBuf::from(std::env::var(var).unwrap_or_else(|_| panic!("set {var}")))
    };
    let sim = Sim::new();
    let real_now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    sim.advance(real_now - sim.now());
    let started = Instant::now();
    let mut a = sim.open_file("A", copy("CANOPY_REAL_FOREST_A"));
    let open_ms = started.elapsed().as_secs_f64() * 1000.0;
    let mut b = sim.open_file("B", copy("CANOPY_REAL_FOREST_B"));
    a.check();
    b.check();

    // A few edits on each, on pages both copies share.
    let opened = a.opened_pages();
    let child = *opened
        .iter()
        .find(|&&p| a.page(p).unwrap().parent.is_some())
        .expect("a child page");
    let roots = a.roots();
    assert!(a.set_title(child, "Retitled on A"));
    assert!(a.rename(roots[0], Some("Renamed on A")));
    a.commit_root("https://sync-test.example/a", "New on A");
    let leaf = *opened
        .iter()
        .rev()
        .find(|&&p| a.subtree(p).len() == 1 && a.page(p).unwrap().parent.is_some())
        .expect("a leaf");
    assert!(a.delete(leaf));
    let parent = *b.opened_pages().last().unwrap();
    b.commit_child(parent, "https://sync-test.example/b", "New on B")
        .unwrap();
    assert!(b.save(roots[roots.len() - 1], None));
    assert!(b.set_later(child, true) || b.set_later(parent, true));

    a.take_snapshot();
    b.take_snapshot();
    assert_ne!(a.id(), b.id(), "distinct device ids");
    let rows = |d: &super::exchange::Device| {
        sim.server(|s| {
            s.streams[&d.id()]
                .iter()
                .map(|i| (super::exchange::rows_of(i).len(), i.body.len()))
                .collect::<Vec<_>>()
        })
    };
    let (a_items, b_items) = (rows(&a), rows(&b));
    let started = Instant::now();
    a.pull();
    let a_apply = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    b.pull();
    let b_apply = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    full_exchange(&mut [&mut a, &mut b]);
    let exchange_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_converged(&[&a, &b]);

    let count = |d: &super::exchange::Device, table: &str| -> i64 {
        d.b.connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(a.title(child).unwrap(), "Retitled on A");
    assert!(!b.has(leaf));
    assert_eq!(b.find("https://sync-test.example/a").len(), 1);
    assert_eq!(a.find("https://sync-test.example/b").len(), 1);
    eprintln!(
        "real_forest_exchange: visits={} trees={} arrivals={} ledger_rows={} synced_lines={}",
        count(&a, "visits"),
        count(&a, "tree_state"),
        count(&a, "visit_events"),
        count(&a, "sync_ledger"),
        synced_view(&a).len(),
    );
    eprintln!(
        "real_forest_exchange: migrate_ms={open_ms:.0} A_stream(rows,bytes)={a_items:?} B_stream={b_items:?}"
    );
    eprintln!(
        "real_forest_exchange: A applies B's snapshot in {a_apply:.0} ms, B applies A's in {b_apply:.0} ms, full exchange {exchange_ms:.0} ms; synced columns equal, forest_on ok on both"
    );
}

#[test]
fn binding_checks_and_device_directory_and_plain_decode() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Browser::open(&dir.path().join("forest.sqlite3")).unwrap();
    let pass = Pass::for_test();

    assert_eq!(
        b.ledger_check_binding(&pass, VaultBinding::Empty, Some("here"), None, false)
            .unwrap(),
        Binding::Unbound
    );

    let dev1 = DeviceId(ulid::Ulid::new());
    b.ledger_bind_succeeding(
        &pass,
        "https://sync.example|acct1",
        Some("here"),
        dev1,
        None,
    )
    .unwrap();
    assert_eq!(
        b.ledger_check_binding(
            &pass,
            VaultBinding::Present(dev1),
            Some("here"),
            None,
            false
        )
        .unwrap(),
        Binding::Ok
    );
    assert_eq!(
        b.ledger_check_binding(&pass, VaultBinding::Empty, Some("here"), None, false)
            .unwrap(),
        Binding::Reenroll {
            rebind: false,
            old: dev1
        }
    );
    let other = DeviceId(ulid::Ulid::new());
    assert_eq!(
        b.ledger_check_binding(
            &pass,
            VaultBinding::Present(other),
            Some("here"),
            None,
            false
        )
        .unwrap(),
        Binding::Reenroll {
            rebind: false,
            old: dev1
        }
    );
    assert_eq!(
        b.ledger_check_binding(
            &pass,
            VaultBinding::Present(dev1),
            Some("here"),
            Some(&OwnStream {
                head: 1,
                digests: vec![]
            }),
            false
        )
        .unwrap(),
        Binding::Reenroll {
            rebind: true,
            old: dev1
        }
    );
    assert_eq!(
        b.ledger_check_binding(&pass, VaultBinding::Present(dev1), Some("here"), None, true)
            .unwrap(),
        Binding::Reenroll {
            rebind: true,
            old: dev1
        }
    );
    assert_eq!(
        b.ledger_check_binding(&pass, VaultBinding::Unavailable, Some("here"), None, false)
            .unwrap(),
        Binding::Ok
    );
    let copy = Binding::Reenroll {
        rebind: false,
        old: dev1,
    };
    for (vault, installation) in [
        (VaultBinding::Present(dev1), Some("another machine")),
        (VaultBinding::Unavailable, Some("another machine")),
        (VaultBinding::Unavailable, None),
    ] {
        assert_eq!(
            b.ledger_check_binding(&pass, vault, installation, None, false)
                .unwrap(),
            copy,
            "{vault:?} on {installation:?} is a copy"
        );
    }

    let snap = b.ledger_take_snapshot(&pass, false).unwrap();
    let decoded = Incoming::decode_plain(dev1, snap.seq, true, &snap.body).unwrap();
    assert_eq!(decoded.device, dev1);
    assert_eq!(decoded.seq, snap.seq);
    assert!(decoded.snapshot);
    assert!(Incoming::decode_plain(other, snap.seq, true, &snap.body).is_err());
    assert!(Incoming::decode_plain(dev1, snap.seq + 1, true, &snap.body).is_err());
    assert!(Incoming::decode_plain(dev1, snap.seq, false, &snap.body).is_err());

    let future_reader = OUR_READER_VERSION + 1;
    let future_body = serde_json::json!({
        "format": 99,
        "min_reader": future_reader,
        "device": dev1.to_string(),
        "seq": 2,
        "kind": "batch",
        "rows": [["z:unknown_future_entity", "future_field", [1, 0], {"unsupported": true}]]
    });
    let future =
        Incoming::decode_plain(dev1, 2, false, &serde_json::to_vec(&future_body).unwrap()).unwrap();
    assert_eq!(future.min_reader, future_reader);
    assert!(future.assertions.is_empty());

    let devices = vec![
        SyncDeviceInfo {
            id: dev1,
            name: "Robofix".into(),
            kind: DeviceKind::Desktop,
            last_seen_ms: Some(1_700_000_000_000),
            retired: false,
        },
        SyncDeviceInfo {
            id: other,
            name: "Phone".into(),
            kind: DeviceKind::Phone,
            last_seen_ms: Some(1_700_000_050_000),
            retired: true,
        },
    ];
    b.ledger_sync_devices(&pass, &devices).unwrap();
    let loaded = b.sync_devices().unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].name, "Phone");
    assert!(loaded[0].retired);
    assert_eq!(loaded[1].name, "Robofix");
    assert!(!loaded[1].retired);
}

#[test]
fn bookmark_url_edit_syncs_tombstone_and_live_entry_and_rolls_back_on_error() {
    use crate::browser::{AddBookmarkResult, BookmarkDraft, UpdateBookmarkResult};
    let dir = tempfile::tempdir().unwrap();
    let mut b = Browser::open(&dir.path().join("db")).unwrap();
    let AddBookmarkResult::Added(bm) = b
        .add_bookmark(BookmarkDraft::from_input("https://old.test/", "Old", Some("Docs")).unwrap())
        .unwrap()
    else {
        panic!("expected Added");
    };
    let UpdateBookmarkResult::Updated(edited) = b
        .update_bookmark(
            bm.id,
            Some(&bm),
            BookmarkDraft::from_input("https://new.test/", "New", Some("Docs")).unwrap(),
        )
        .unwrap()
    else {
        panic!("expected Updated");
    };
    assert_eq!(edited.id, bm.id);
    b.ledger_check().unwrap();
    let old_value: String = b
        .connection
        .query_row(
            "SELECT value FROM sync_ledger WHERE entity='b:https://old.test/' AND field='bookmark'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let new_value: String = b
        .connection
        .query_row(
            "SELECT value FROM sync_ledger WHERE entity='b:https://new.test/' AND field='bookmark'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(old_value, "null");
    assert_ne!(new_value, "null");
    assert!(new_value.contains("\"New\""));

    b.connection
        .execute_batch(
            "CREATE TRIGGER abort_bm_insert BEFORE INSERT ON bookmarks
             WHEN NEW.url = 'https://fail.test/'
             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .unwrap();
    assert!(b
        .update_bookmark(
            edited.id,
            Some(&edited),
            BookmarkDraft::from_input("https://fail.test/", "Fail", Some("Docs")).unwrap(),
        )
        .is_err());
    assert_eq!(b.bookmarks().unwrap(), vec![edited]);
    b.ledger_check().unwrap();
}

#[test]
fn bookmark_restore_supersedes_tombstone_in_sync_ledger() {
    use crate::browser::{AddBookmarkResult, BookmarkDraft, BookmarkSelection, Restored};
    let dir = tempfile::tempdir().unwrap();
    let mut b = Browser::open(&dir.path().join("db")).unwrap();
    let AddBookmarkResult::Added(bm) = b
        .add_bookmark(
            BookmarkDraft::from_input("https://undo.test/", "Undo", Some("Work")).unwrap(),
        )
        .unwrap()
    else {
        panic!("expected Added");
    };
    let removed = b
        .remove_bookmarks(&BookmarkSelection::One(bm.id))
        .unwrap()
        .unwrap();
    let value_after_remove: String = b
        .connection
        .query_row(
            "SELECT value FROM sync_ledger WHERE entity='b:https://undo.test/' AND field='bookmark'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(value_after_remove, "null");

    let restored = b.restore_bookmarks(&removed).unwrap();
    assert_eq!(
        restored,
        Restored {
            restored: 1,
            skipped: 0
        }
    );
    assert_eq!(b.bookmarks().unwrap(), vec![bm]);
    let value_after_restore: String = b
        .connection
        .query_row(
            "SELECT value FROM sync_ledger WHERE entity='b:https://undo.test/' AND field='bookmark'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(value_after_restore, "null");
    assert!(value_after_restore.contains("\"Undo\""));
    b.ledger_check().unwrap();
}

#[test]
fn bookmark_placement_and_folder_ops_emit_exact_ledger_writes() {
    use crate::browser::{
        AddBookmarkResult, BookmarkDraft, BookmarkSelection, BookmarkSlot, FolderName, PlaceResult,
        Restored,
    };

    let dir = tempfile::tempdir().unwrap();
    let mut b = Browser::open(&dir.path().join("db")).unwrap();
    let add = |b: &mut Browser, url: &str, title: &str, folder: Option<&str>| {
        let AddBookmarkResult::Added(bm) = b
            .add_bookmark(BookmarkDraft::from_input(url, title, folder).unwrap())
            .unwrap()
        else {
            panic!("expected Added");
        };
        bm
    };

    let a1 = add(&mut b, "https://a1.test/", "A1", Some("Alpha"));
    let a2 = add(&mut b, "https://a2.test/", "A2", Some("Alpha"));
    let a3 = add(&mut b, "https://a3.test/", "A3", Some("Alpha"));
    let b1 = add(&mut b, "https://b1.test/", "B1", Some("Beta"));

    b.connection
        .execute_batch(
            "CREATE TEMP TABLE ledger_writes(entity TEXT);
             CREATE TEMP TRIGGER track_ledger_ins AFTER INSERT ON main.sync_ledger
             BEGIN INSERT INTO ledger_writes(entity) VALUES (NEW.entity); END;
             CREATE TEMP TRIGGER track_ledger_upd AFTER UPDATE ON main.sync_ledger
             BEGIN INSERT INTO ledger_writes(entity) VALUES (NEW.entity); END;",
        )
        .unwrap();

    let take_writes = |b: &Browser| -> Vec<String> {
        let mut stmt = b
            .connection
            .prepare("SELECT entity FROM ledger_writes ORDER BY rowid")
            .unwrap();
        let rows: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        b.connection
            .execute("DELETE FROM ledger_writes", [])
            .unwrap();
        rows
    };

    assert!(matches!(
        b.place_bookmarks(&BookmarkSelection::One(a3.id), &BookmarkSlot::Before(a1.id))
            .unwrap(),
        PlaceResult::Placed(_)
    ));
    assert_eq!(take_writes(&b), vec!["b:https://a3.test/"]);

    assert_eq!(
        b.place_bookmarks(&BookmarkSelection::One(a3.id), &BookmarkSlot::Before(a1.id))
            .unwrap(),
        PlaceResult::Unchanged
    );
    assert_eq!(take_writes(&b).len(), 0);

    assert!(matches!(
        b.place_bookmarks(&BookmarkSelection::One(a2.id), &BookmarkSlot::Before(b1.id))
            .unwrap(),
        PlaceResult::Placed(_)
    ));
    assert_eq!(take_writes(&b), vec!["b:https://a2.test/"]);

    assert!(matches!(
        b.place_bookmarks(
            &BookmarkSelection::Folder(FolderName::from_existing("Alpha").unwrap()),
            &BookmarkSlot::End(FolderName::parse("Gamma")),
        )
        .unwrap(),
        PlaceResult::Placed(_)
    ));
    assert_eq!(take_writes(&b).len(), 2);

    assert!(matches!(
        b.place_bookmarks(
            &BookmarkSelection::Folder(FolderName::from_existing("Gamma").unwrap()),
            &BookmarkSlot::End(FolderName::parse("Beta")),
        )
        .unwrap(),
        PlaceResult::Placed(_)
    ));
    assert_eq!(take_writes(&b).len(), 2);

    assert!(matches!(
        b.place_bookmarks(
            &BookmarkSelection::Folder(FolderName::from_existing("Beta").unwrap()),
            &BookmarkSlot::End(None),
        )
        .unwrap(),
        PlaceResult::Placed(_)
    ));
    assert_eq!(take_writes(&b).len(), 4);

    b.place_bookmarks(
        &BookmarkSelection::One(a1.id),
        &BookmarkSlot::End(FolderName::parse("Keep")),
    )
    .unwrap();
    b.place_bookmarks(
        &BookmarkSelection::One(a3.id),
        &BookmarkSlot::End(FolderName::parse("Keep")),
    )
    .unwrap();
    let _ = take_writes(&b);

    let removed = b
        .remove_bookmarks(&BookmarkSelection::Folder(
            FolderName::from_existing("Keep").unwrap(),
        ))
        .unwrap()
        .unwrap();
    assert_eq!(take_writes(&b).len(), 2);

    let restored = b.restore_bookmarks(&removed).unwrap();
    assert_eq!(
        restored,
        Restored {
            restored: 2,
            skipped: 0
        }
    );
    assert_eq!(take_writes(&b).len(), 2);
    b.ledger_check().unwrap();
}

#[test]
fn bookmark_folder_placement_rolls_back_on_mid_transaction_abort() {
    use crate::browser::{BookmarkDraft, BookmarkSelection, BookmarkSlot, FolderName};

    let dir = tempfile::tempdir().unwrap();
    let mut b = Browser::open(&dir.path().join("db")).unwrap();
    b.add_bookmark(BookmarkDraft::from_input("https://b1.test/", "B1", Some("Src")).unwrap())
        .unwrap();
    b.add_bookmark(BookmarkDraft::from_input("https://b2.test/", "B2", Some("Src")).unwrap())
        .unwrap();
    let before_bookmarks = b.bookmarks().unwrap();

    b.connection
        .execute_batch(
            "CREATE TRIGGER abort_second_folder_row BEFORE UPDATE ON bookmarks
             WHEN NEW.url = 'https://b2.test/' AND NEW.folder = 'Dst'
             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .unwrap();

    assert!(b
        .place_bookmarks(
            &BookmarkSelection::Folder(FolderName::from_existing("Src").unwrap()),
            &BookmarkSlot::End(FolderName::parse("Dst")),
        )
        .is_err());
    assert_eq!(b.bookmarks().unwrap(), before_bookmarks);
    b.ledger_check().unwrap();
}

#[test]
fn bookmark_folder_ops_converge_across_two_devices() {
    use super::exchange::{synced_view, Sim};
    use crate::browser::{BookmarkDraft, BookmarkSelection, BookmarkSlot, FolderName};

    let sim = Sim::new();
    let mut a = sim.device("a", 0);
    let mut b = sim.device("b", 0);

    a.b.add_bookmark(BookmarkDraft::from_input("https://one.test/", "One", Some("Work")).unwrap())
        .unwrap();
    a.b.add_bookmark(BookmarkDraft::from_input("https://two.test/", "Two", Some("Work")).unwrap())
        .unwrap();
    a.push();
    b.pull();
    assert_eq!(synced_view(&a), synced_view(&b));

    sim.advance(10);
    a.b.place_bookmarks(
        &BookmarkSelection::Folder(FolderName::from_existing("Work").unwrap()),
        &BookmarkSlot::End(FolderName::parse("Team")),
    )
    .unwrap();
    a.push();
    b.pull();
    assert_eq!(synced_view(&a), synced_view(&b));
    assert!(b
        .b
        .bookmarks()
        .unwrap()
        .iter()
        .all(|bm| bm.folder.as_deref() == Some("Team")));

    sim.advance(10);
    let removed =
        b.b.remove_bookmarks(&BookmarkSelection::Folder(
            FolderName::from_existing("Team").unwrap(),
        ))
        .unwrap()
        .unwrap();
    b.push();
    a.pull();
    assert!(a.b.bookmarks().unwrap().is_empty());
    assert_eq!(synced_view(&a), synced_view(&b));

    sim.advance(10);
    b.b.restore_bookmarks(&removed).unwrap();
    b.push();
    a.pull();
    assert_eq!(a.b.bookmarks().unwrap().len(), 2);
    assert_eq!(synced_view(&a), synced_view(&b));
    a.b.ledger_check().unwrap();
    b.b.ledger_check().unwrap();
}

fn test_sealed_id(byte: u8) -> SealedId {
    SealedId([byte; 16])
}

fn test_sealed_value(account_tag: u32, epoch: u32, fill: char, len: usize) -> SealedValue {
    let ct: String = std::iter::repeat_n(fill, len).collect();
    SealedValue::from_sealed_parts(account_tag, epoch, &ct).unwrap()
}

#[test]
fn sealed_value_and_id_validation_rejects_plaintext_and_bad_shapes() {
    let min_ct = "A".repeat(SEALED_CT_MIN);
    let max_ct = "Z".repeat(SEALED_CT_MAX);
    let alphabet_ct = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

    let valid_min = SealedValue::parse(&format!("0123456789abcdef.{min_ct}")).unwrap();
    assert_eq!(valid_min.tag(), (0x0123_4567, 0x89ab_cdef));
    assert_eq!(valid_min.ciphertext_b64(), min_ct);
    assert_eq!(valid_min.as_str(), format!("0123456789abcdef.{min_ct}"));

    let valid_max = SealedValue::parse(&format!("0000000100000002.{max_ct}")).unwrap();
    assert_eq!(valid_max.tag(), (1, 2));
    assert_eq!(valid_max.ciphertext_b64().len(), SEALED_CT_MAX);

    let from_parts = SealedValue::from_sealed_parts(0xdead_beef, 42, alphabet_ct).unwrap();
    assert_eq!(from_parts.tag(), (0xdead_beef, 42));
    assert_eq!(from_parts.ciphertext_b64(), alphabet_ct);
    assert_eq!(
        from_parts.as_str(),
        format!("deadbeef0000002a.{alphabet_ct}")
    );

    let (field, decoded) =
        Value::decode("sealed", &Value::Sealed(from_parts.clone()).encode()).unwrap();
    assert_eq!(field, Some(Field::Sealed));
    assert_eq!(decoded, Value::Sealed(from_parts));

    let too_short = format!("0123456789abcdef.{}", "a".repeat(SEALED_CT_MIN - 1));
    let too_long = format!("0123456789abcdef.{}", "a".repeat(SEALED_CT_MAX + 1));
    let padded_json = format!("{{\"p\":\"secret\",\"pad\":\"{}\"}}", "x".repeat(60));
    let uppercase_hex = format!("0123456789ABCDEF.{min_ct}");
    let short_tag = format!("0123456789abcde.{min_ct}");
    let long_tag = format!("0123456789abcdef0.{min_ct}");
    let missing_dot = format!("0123456789abcdef_{min_ct}");
    let bad_b64_plus = format!("0123456789abcdef.+{}", "a".repeat(SEALED_CT_MIN - 1));
    let bad_b64_slash = format!("0123456789abcdef./{}", "a".repeat(SEALED_CT_MIN - 1));
    let bad_b64_pad = format!("0123456789abcdef.{}=", "a".repeat(SEALED_CT_MIN - 1));
    let bad_b64_space = format!("0123456789abcdef. {}", "a".repeat(SEALED_CT_MIN - 1));

    for bad in [
        r#"{"p":"secret"}"#,
        &padded_json,
        &too_short,
        &too_long,
        &uppercase_hex,
        &short_tag,
        &long_tag,
        &missing_dot,
        &bad_b64_plus,
        &bad_b64_slash,
        &bad_b64_pad,
        &bad_b64_space,
    ] {
        assert!(SealedValue::parse(bad).is_err(), "should reject {bad:?}");
    }

    assert!(Value::decode("sealed", r#"{"p":"secret"}"#).is_err());
    assert!(Value::decode("sealed", r#""{\"p\":\"secret\"}""#).is_err());
    assert!(SealedValue::from_sealed_parts(1, 1, "short").is_err());
    assert!(SealedValue::from_sealed_parts(1, 1, &format!("{min_ct}=")).is_err());

    let id = SealedId([
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ]);
    let encoded = Entity::Sealed(id).encode();
    assert_eq!(encoded, "s:00112233445566778899aabbccddeeff");
    assert_eq!(Entity::decode(&encoded).unwrap(), Entity::Sealed(id));
    assert!(Entity::decode("s:00112233445566778899AABBCCDDEEFF").is_err());
    assert!(Entity::decode("s:001122").is_err());
    assert!(Entity::decode("s:zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz").is_err());

    let dev = DeviceId(ulid::Ulid::new());
    let mismatched_field = serde_json::json!({
        "format": 1,
        "min_reader": 2,
        "device": dev.to_string(),
        "seq": 1,
        "kind": "batch",
        "rows": [[encoded, "title", [100, 0], "nope"]]
    });
    assert!(decode_plain_body(&serde_json::to_vec(&mismatched_field).unwrap()).is_err());

    let mismatched_entity = serde_json::json!({
        "format": 1,
        "min_reader": 2,
        "device": dev.to_string(),
        "seq": 1,
        "kind": "batch",
        "rows": [[format!("p:{}", VisitId(ulid::Ulid::new())), "sealed", [100, 0], valid_min.as_str()]]
    });
    assert!(decode_plain_body(&serde_json::to_vec(&mismatched_entity).unwrap()).is_err());
}

#[test]
fn dynamic_min_reader_and_simulated_v1_hold() {
    let pass = Pass::for_test();
    let mut sender = browser();
    let sender_id = sender.ledger_device_id().unwrap();
    let mut receiver = browser();

    sender.add_roots(&[url("https://v1.test/")]).unwrap();
    let forest_batch = sender.ledger_take_batch(&pass).unwrap().unwrap();
    sender.ledger_acked(&pass, forest_batch.seq).unwrap();
    let (_, _, _, forest_min_reader, _) = decode_outgoing(&forest_batch).unwrap();
    assert_eq!(forest_min_reader, 1);

    let forest_snap = sender.ledger_take_snapshot(&pass, false).unwrap();
    sender.ledger_acked(&pass, forest_snap.seq).unwrap();
    let (snap_dev, snap_seq, snap_kind, snap_min_reader, snap_rows) =
        decode_plain_body_with_reader(&forest_snap.body, 1).unwrap();
    assert_eq!(snap_min_reader, 1);

    let (dev, seq, kind, mr, rows) = decode_plain_body_with_reader(&forest_batch.body, 1).unwrap();
    assert_eq!(mr, 1);
    let applied_v1 = receiver
        .ledger_apply_at_with_reader(
            &pass,
            vec![
                Incoming {
                    device: dev,
                    seq,
                    snapshot: kind == OutKind::Snapshot,
                    min_reader: mr,
                    assertions: rows,
                },
                Incoming {
                    device: snap_dev,
                    seq: snap_seq,
                    snapshot: snap_kind == OutKind::Snapshot,
                    min_reader: snap_min_reader,
                    assertions: snap_rows,
                },
            ],
            i64::MAX / 2,
            1,
        )
        .unwrap();
    assert!(applied_v1.held.is_empty());
    assert!(applied_v1.forest_changed);
    assert!(!applied_v1.sealed);
    assert_eq!(
        receiver.ledger_cursors(&pass).unwrap(),
        vec![(sender_id, forest_snap.seq)]
    );

    let sealed_row = SealedRow {
        id: test_sealed_id(0x42),
        stamp: Stamp {
            ms: 2_000_000,
            n: 0,
            device: sender_id,
            cut: false,
        },
        value: test_sealed_value(0x1122_3344, 1, 'A', 48),
    };
    sender
        .ledger_put_sealed(&pass, std::slice::from_ref(&sealed_row))
        .unwrap();
    let sealed_batch = sender.ledger_take_batch(&pass).unwrap().unwrap();
    sender.ledger_acked(&pass, sealed_batch.seq).unwrap();
    let (_, _, _, sealed_min_reader, _) = decode_outgoing(&sealed_batch).unwrap();
    assert_eq!(sealed_min_reader, 2);

    let sealed_snap = sender.ledger_take_snapshot(&pass, false).unwrap();
    sender.ledger_acked(&pass, sealed_snap.seq).unwrap();
    let (_, _, _, sealed_snap_min_reader, _) = decode_outgoing(&sealed_snap).unwrap();
    assert_eq!(sealed_snap_min_reader, 2);

    let (dev, seq, kind, mr, v1_rows) =
        decode_plain_body_with_reader(&sealed_batch.body, 1).unwrap();
    assert_eq!(mr, 2);
    assert!(v1_rows.is_empty());
    let held_v1 = receiver
        .ledger_apply_at_with_reader(
            &pass,
            vec![Incoming {
                device: dev,
                seq,
                snapshot: kind == OutKind::Snapshot,
                min_reader: mr,
                assertions: v1_rows,
            }],
            i64::MAX / 2,
            1,
        )
        .unwrap();
    assert_eq!(
        held_v1.held.get(&sender_id),
        Some(&StreamHold::NeedsUpdate { min_reader: 2 })
    );
    assert!(!held_v1.sealed);
    assert_eq!(
        receiver.ledger_cursors(&pass).unwrap(),
        vec![(sender_id, forest_snap.seq)]
    );

    let future_reader = OUR_READER_VERSION + 1;
    let future_body = serde_json::to_vec(&serde_json::json!({
        "format": 99,
        "min_reader": future_reader,
        "device": sender_id.to_string(),
        "seq": forest_snap.seq + 1,
        "kind": "batch",
        "rows": [["x:not_a_v2_entity", "future", [1, 0], {"a": 1}]]
    }))
    .unwrap();
    let future_item =
        Incoming::decode_plain(sender_id, forest_snap.seq + 1, false, &future_body).unwrap();
    assert_eq!(future_item.min_reader, future_reader);
    assert!(future_item.assertions.is_empty());
    let held_v2 = receiver
        .ledger_apply_at(&pass, vec![future_item], i64::MAX / 2)
        .unwrap();
    assert_eq!(
        held_v2.held.get(&sender_id),
        Some(&StreamHold::NeedsUpdate {
            min_reader: future_reader
        })
    );
    assert_eq!(
        receiver.ledger_cursors(&pass).unwrap(),
        vec![(sender_id, forest_snap.seq)]
    );
}

#[test]
fn sealed_equal_stamp_tie_break_prefers_higher_epoch() {
    let id = test_sealed_id(0xab);
    let dev = DeviceId(ulid::Ulid::new());
    let stamp = Stamp {
        ms: 5000,
        n: 3,
        device: dev,
        cut: false,
    };
    let lower_epoch = test_sealed_value(0x0000_0001, 1, 'z', 48);
    let higher_epoch = test_sealed_value(0x0000_0001, 2, 'A', 48);

    let a_low = Assertion {
        entity: Entity::Sealed(id),
        field: Some(Field::Sealed),
        raw_field: Field::Sealed.name().to_owned(),
        stamp,
        value: Value::Sealed(lower_epoch.clone()),
    };
    let a_high = Assertion {
        entity: Entity::Sealed(id),
        field: Some(Field::Sealed),
        raw_field: Field::Sealed.name().to_owned(),
        stamp,
        value: Value::Sealed(higher_epoch.clone()),
    };

    let low_row = merge::Row {
        value: a_low.value.clone(),
        stamp,
    };
    let high_row = merge::Row {
        value: a_high.value.clone(),
        stamp,
    };

    assert_eq!(
        merge::merge_row(Some(&low_row), &a_high),
        Some(high_row.clone())
    );
    assert_eq!(merge::merge_row(Some(&high_row), &a_low), None);
    assert_eq!(merge::merge_row(Some(&high_row), &a_high), None);

    let pass = Pass::for_test();
    let mut b1 = browser();
    let mut b2 = browser();
    let d_low = DeviceId(ulid::Ulid::new());
    let d_high = DeviceId(ulid::Ulid::new());

    let item_low = Incoming {
        device: d_low,
        seq: 1,
        snapshot: false,
        min_reader: 2,
        assertions: vec![a_low],
    };
    let item_high = Incoming {
        device: d_high,
        seq: 1,
        snapshot: false,
        min_reader: 2,
        assertions: vec![a_high],
    };

    let ap1 = b1
        .ledger_apply_at(&pass, vec![item_low.clone(), item_high.clone()], 10_000)
        .unwrap();
    let ap2 = b2
        .ledger_apply_at(&pass, vec![item_high, item_low], 10_000)
        .unwrap();
    assert!(ap1.sealed);
    assert!(ap2.sealed);

    let expected = vec![SealedRow {
        id,
        stamp,
        value: higher_epoch,
    }];
    assert_eq!(b1.ledger_sealed(&pass).unwrap(), expected);
    assert_eq!(b2.ledger_sealed(&pass).unwrap(), expected);
}

#[test]
fn snapshot_includes_foreign_authored_sealed_rows_across_devices() {
    let pass = Pass::for_test();
    let mut dev_a = browser();
    let mut dev_b = browser();
    let mut dev_c = browser();

    let id_a = dev_a.ledger_device_id().unwrap();
    let id_b = dev_b.ledger_device_id().unwrap();
    let foreign_author = DeviceId(ulid::Ulid::new());

    let foreign_sealed = SealedRow {
        id: test_sealed_id(0x01),
        stamp: Stamp {
            ms: 10_000,
            n: 2,
            device: foreign_author,
            cut: false,
        },
        value: test_sealed_value(0xaaaa_bbbb, 3, 'M', 64),
    };
    let a_sealed = SealedRow {
        id: test_sealed_id(0x02),
        stamp: Stamp {
            ms: 10_500,
            n: 0,
            device: id_a,
            cut: false,
        },
        value: test_sealed_value(0xaaaa_bbbb, 3, 'N', 64),
    };

    dev_a.add_roots(&[url("https://from-a.test/")]).unwrap();
    dev_a
        .ledger_put_sealed(&pass, &[foreign_sealed.clone(), a_sealed.clone()])
        .unwrap();
    let batch_a = dev_a.ledger_take_batch(&pass).unwrap().unwrap();
    dev_a.ledger_acked(&pass, batch_a.seq).unwrap();

    let applied_b = dev_b
        .ledger_apply_at(
            &pass,
            vec![Incoming::from_outgoing(&batch_a).unwrap()],
            i64::MAX / 2,
        )
        .unwrap();
    assert!(applied_b.sealed);
    assert!(applied_b.forest_changed);
    assert_eq!(
        dev_b.ledger_sealed(&pass).unwrap(),
        vec![foreign_sealed.clone(), a_sealed.clone()]
    );

    dev_b.add_roots(&[url("https://from-b.test/")]).unwrap();
    let batch_b = dev_b.ledger_take_batch(&pass).unwrap().unwrap();
    dev_b.ledger_acked(&pass, batch_b.seq).unwrap();

    let snap_b = dev_b.ledger_take_snapshot(&pass, false).unwrap();
    dev_b.ledger_acked(&pass, snap_b.seq).unwrap();
    let (snap_dev, _, snap_kind, snap_mr, snap_rows) = decode_outgoing(&snap_b).unwrap();
    assert_eq!(snap_dev, id_b);
    assert_eq!(snap_kind, OutKind::Snapshot);
    assert_eq!(snap_mr, 2);
    assert!(snap_rows.iter().any(|r| {
        r.entity == Entity::Sealed(foreign_sealed.id) && r.stamp == foreign_sealed.stamp
    }));
    assert!(snap_rows
        .iter()
        .any(|r| r.entity == Entity::Sealed(a_sealed.id) && r.stamp == a_sealed.stamp));

    let applied_c = dev_c
        .ledger_apply_at(
            &pass,
            vec![Incoming::from_outgoing(&snap_b).unwrap()],
            i64::MAX / 2,
        )
        .unwrap();
    assert!(applied_c.sealed);
    assert_eq!(
        dev_c.ledger_sealed(&pass).unwrap(),
        vec![foreign_sealed, a_sealed]
    );
    dev_a.ledger_check().unwrap();
    dev_b.ledger_check().unwrap();
    dev_c.ledger_check().unwrap();
}

#[test]
fn sealed_exchange_primitives_applied_flag_and_projection_isolation() {
    let pass = Pass::for_test();
    let mut writer = browser();
    let mut reader = browser();
    let writer_id = writer.ledger_device_id().unwrap();

    reader.add_roots(&[url("https://local.test/")]).unwrap();
    let reader_batch = reader.ledger_take_batch(&pass).unwrap().unwrap();
    reader.ledger_acked(&pass, reader_batch.seq).unwrap();

    let count_domain_rows = |b: &Browser| -> (i64, i64, i64, i64, i64, i64) {
        let count = |table: &str| -> i64 {
            b.connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        (
            count("visits"),
            count("tree_state"),
            count("visit_events"),
            count("origins"),
            count("bookmarks"),
            count("declined_suggestions"),
        )
    };
    let domain_before = count_domain_rows(&reader);

    let row1 = SealedRow {
        id: test_sealed_id(0x10),
        stamp: Stamp {
            ms: 9_000_000_000_000,
            n: 5,
            device: writer_id,
            cut: false,
        },
        value: test_sealed_value(0x0000_00aa, 1, 'B', 50),
    };
    let row2 = SealedRow {
        id: test_sealed_id(0x20),
        stamp: Stamp {
            ms: 9_000_000_000_001,
            n: 0,
            device: writer_id,
            cut: false,
        },
        value: test_sealed_value(0x0000_00bb, 1, 'C', 50),
    };
    writer
        .ledger_put_sealed(&pass, &[row2.clone(), row1.clone()])
        .unwrap();
    assert_eq!(writer.ledger_pending_count(&pass).unwrap(), 2);
    assert_eq!(
        writer.ledger_sealed(&pass).unwrap(),
        vec![row1.clone(), row2.clone()]
    );
    let hlc: (i64, u32) = writer
        .connection
        .query_row(
            "SELECT hlc_ms, hlc_n FROM sync_state WHERE singleton = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(hlc >= (row2.stamp.ms, row2.stamp.n));
    writer.ledger_check().unwrap();

    let bad_cut = SealedRow {
        stamp: row1.stamp.repair(),
        ..row1.clone()
    };
    assert!(writer.ledger_put_sealed(&pass, &[bad_cut]).is_err());

    let batch1 = writer.ledger_take_batch(&pass).unwrap().unwrap();
    writer.ledger_acked(&pass, batch1.seq).unwrap();

    let applied_sealed = reader
        .ledger_apply_at(
            &pass,
            vec![Incoming::from_outgoing(&batch1).unwrap()],
            9_000_000_000_010,
        )
        .unwrap();
    assert!(applied_sealed.sealed);
    assert!(!applied_sealed.forest_changed);
    assert!(applied_sealed.removed.is_empty());
    assert!(applied_sealed.left_here.is_empty());
    assert!(applied_sealed.cut.is_empty());
    assert_eq!(count_domain_rows(&reader), domain_before);
    assert_eq!(
        reader.ledger_sealed(&pass).unwrap(),
        vec![row1.clone(), row2.clone()]
    );
    reader.ledger_check().unwrap();

    let stale_item = Incoming {
        device: writer_id,
        seq: batch1.seq + 1,
        snapshot: false,
        min_reader: 2,
        assertions: vec![Assertion {
            entity: Entity::Sealed(row1.id),
            field: Some(Field::Sealed),
            raw_field: Field::Sealed.name().to_owned(),
            stamp: Stamp {
                ms: row1.stamp.ms - 10,
                n: 0,
                device: writer_id,
                cut: false,
            },
            value: Value::Sealed(test_sealed_value(0x0000_00aa, 1, 'D', 50)),
        }],
    };
    let applied_stale = reader
        .ledger_apply_at(&pass, vec![stale_item], 9_000_000_000_010)
        .unwrap();
    assert!(!applied_stale.sealed);
    assert!(!applied_stale.forest_changed);

    writer
        .add_roots(&[url("https://forest-only.test/")])
        .unwrap();
    let forest_only = writer.ledger_take_batch(&pass).unwrap().unwrap();
    writer.ledger_acked(&pass, forest_only.seq).unwrap();
    let mut forest_incoming = Incoming::from_outgoing(&forest_only).unwrap();
    forest_incoming.seq = batch1.seq + 2;
    let applied_forest = reader
        .ledger_apply_at(&pass, vec![forest_incoming], 9_000_000_000_010)
        .unwrap();
    assert!(!applied_forest.sealed);
    assert!(applied_forest.forest_changed);

    reader.ledger_forget_sealed(&pass, &[row2.id]).unwrap();
    assert_eq!(reader.ledger_sealed(&pass).unwrap(), vec![row1.clone()]);
    let snap_after_one_forget = reader.ledger_take_snapshot(&pass, true).unwrap();
    reader
        .ledger_acked(&pass, snap_after_one_forget.seq)
        .unwrap();
    let (_, _, _, mr1, snap_rows1) = decode_outgoing(&snap_after_one_forget).unwrap();
    assert_eq!(mr1, 2);
    assert!(!snap_rows1
        .iter()
        .any(|r| r.entity == Entity::Sealed(row2.id)));
    assert!(snap_rows1
        .iter()
        .any(|r| r.entity == Entity::Sealed(row1.id)));

    reader.ledger_forget_sealed(&pass, &[row1.id]).unwrap();
    assert!(reader.ledger_sealed(&pass).unwrap().is_empty());
    let snap_after_all_forget = reader.ledger_take_snapshot(&pass, false).unwrap();
    reader
        .ledger_acked(&pass, snap_after_all_forget.seq)
        .unwrap();
    let (_, _, _, mr2, snap_rows2) = decode_outgoing(&snap_after_all_forget).unwrap();
    assert_eq!(mr2, 1);
    assert!(!snap_rows2
        .iter()
        .any(|r| matches!(r.entity, Entity::Sealed(_))));

    reader.ledger_check().unwrap();
}

#[test]
fn snapshot_absorbs_retired_peer_rows_and_reports_atomic_covers() {
    let pass = Pass::for_test();
    let mut b = browser();
    let me = b.ledger_device_id().unwrap();
    let retired_peer = DeviceId(ulid::Ulid::from(201));
    let active_peer = DeviceId(ulid::Ulid::from(202));

    let root = b.add_roots(&[url("https://example.test/absorb")]).unwrap()[0];
    let initial_batch = b.ledger_take_batch(&pass).unwrap().unwrap();
    assert_eq!(initial_batch.device, me);
    assert!(initial_batch.covers.is_empty());
    b.ledger_acked(&pass, initial_batch.seq).unwrap();

    b.connection
        .execute(
            "UPDATE sync_ledger SET stamp_dev = ?1, mine = 0 WHERE entity = ?2 AND field = 'title'",
            params![retired_peer.to_string(), format!("p:{root}")],
        )
        .unwrap();
    b.connection
        .execute(
            "UPDATE sync_ledger SET stamp_dev = ?1, mine = 0 WHERE entity = ?2 AND field = 'url'",
            params![active_peer.to_string(), format!("p:{root}")],
        )
        .unwrap();
    b.connection
        .execute(
            "INSERT INTO sync_cursors(device_id, seq) VALUES (?1, 7), (?2, 9), (?3, 4)",
            params![
                retired_peer.to_string(),
                active_peer.to_string(),
                me.to_string()
            ],
        )
        .unwrap();

    b.ledger_retired(&pass, &[retired_peer]).unwrap();

    let snap = b.ledger_take_snapshot(&pass, false).unwrap();
    assert_eq!(snap.device, me);
    assert_eq!(snap.covers, vec![(retired_peer, 7)]);

    let (_, _, _, _, rows) = decode_outgoing(&snap).unwrap();
    assert!(
        rows.iter()
            .any(|a| a.entity == Entity::Page(root) && a.field == Some(Field::Title)),
        "retired peer winning row must be absorbed into all=false snapshot"
    );
    assert!(
        !rows
            .iter()
            .any(|a| a.entity == Entity::Page(root) && a.field == Some(Field::Url)),
        "active peer winning row must stay out of all=false snapshot"
    );

    let unacked = b.ledger_unacked(&pass).unwrap();
    assert_eq!(unacked.len(), 1);
    assert_eq!(unacked[0].device, me);
    assert!(unacked[0].covers.is_empty());

    b.ledger_acked(&pass, snap.seq).unwrap();
    b.ledger_check().unwrap();
}

#[test]
fn baseline_seat_seed_loses_to_remote_explicit_edit() {
    use super::exchange::{assert_converged, full_exchange, Legacy, LegacyPage, LegacyTree, Sim};
    use crate::browser::{Seat, SeatMark};

    let sim = Sim::new();
    let legacy = Legacy::build(
        &sim,
        &[
            LegacyPage {
                key: "r".into(),
                parent: None,
                url: "https://root.test/".into(),
                title: "Root".into(),
                created: 1000,
                opened: Some(1000),
            },
            LegacyPage {
                key: "c".into(),
                parent: Some("r".into()),
                url: "https://child.test/".into(),
                title: "Child".into(),
                created: 1100,
                opened: Some(1100),
            },
        ],
        &[LegacyTree {
            root: "r".into(),
            place: "tab",
            at: 1000,
            name: None,
        }],
        &[("r".into(), 1000), ("c".into(), 1100)],
    );
    let r = legacy.ids["r"];
    let c = legacy.ids["c"];

    let mut a = sim.migrate("A", &legacy);
    let mut b = sim.migrate("B", &legacy);
    assert_eq!(
        a.page(r).unwrap().seat,
        Some(SeatMark {
            seat: Seat::Active,
            since: 1000,
        })
    );
    let (_, a_seed_stamp) = a.row(&format!("p:{r}"), "seat").unwrap();
    assert_eq!((a_seed_stamp.ms, a_seed_stamp.n), (0, 0));

    sim.advance(5_000);
    b.b.connection
        .execute(
            "UPDATE visits SET seat = 'pinned', seat_at = 9000 WHERE id = ?1",
            [r.to_string()],
        )
        .unwrap();
    b.b.connection
        .execute(
            "UPDATE visits SET seat = NULL, seat_at = NULL WHERE id = ?1",
            [c.to_string()],
        )
        .unwrap();

    full_exchange(&mut [&mut a, &mut b]);
    assert_converged(&[&a, &b]);
    assert_eq!(
        a.page(r).unwrap().seat,
        Some(SeatMark {
            seat: Seat::Pinned,
            since: 9000,
        })
    );
    assert_eq!(a.page(c).unwrap().seat, None);
}

#[test]
fn two_device_seat_round_trip_and_unknown_seat_kind() {
    use super::exchange::{assert_converged, full_exchange, pair};
    use crate::browser::{Seat, SeatMark};

    let (sim, mut a, mut b) = pair((0, 0));
    let root = a.commit_root("https://seat.test/", "Seat Root");
    let child = a
        .commit_child(root, "https://seat.test/child", "Seat Child")
        .unwrap();

    sim.advance(1_000);
    a.b.connection
        .execute(
            "UPDATE visits SET seat = 'active', seat_at = 2000 WHERE id = ?1",
            [child.to_string()],
        )
        .unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    assert_converged(&[&a, &b]);
    assert_eq!(
        b.page(child).unwrap().seat,
        Some(SeatMark {
            seat: Seat::Active,
            since: 2000,
        })
    );

    sim.advance(1_000);
    b.b.connection
        .execute(
            "UPDATE visits SET seat = 'pinned', seat_at = 3000 WHERE id = ?1",
            [child.to_string()],
        )
        .unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    assert_converged(&[&a, &b]);
    assert_eq!(
        a.page(child).unwrap().seat,
        Some(SeatMark {
            seat: Seat::Pinned,
            since: 3000,
        })
    );

    sim.advance(1_000);
    a.b.connection
        .execute(
            "UPDATE visits SET seat = NULL, seat_at = NULL WHERE id = ?1",
            [child.to_string()],
        )
        .unwrap();
    full_exchange(&mut [&mut a, &mut b]);
    assert_converged(&[&a, &b]);
    assert_eq!(b.page(child).unwrap().seat, None);

    let pass = Pass::for_test();
    let future_peer = DeviceId(ulid::Ulid::new());
    let now = b.wall() + 1_000;
    let body = serde_json::to_vec(&serde_json::json!({
        "format": 1u32,
        "min_reader": 1u32,
        "device": future_peer.to_string(),
        "seq": 1u64,
        "kind": "batch",
        "rows": [[
            format!("p:{child}"),
            "seat",
            [now, 0],
            ["snoozed", 4000]
        ]]
    }))
    .unwrap();
    let incoming = Incoming::decode_plain(future_peer, 1, false, &body).unwrap();
    let applied = b.b.ledger_apply_at(&pass, vec![incoming], now).unwrap();
    assert!(applied.held.is_empty());
    assert_eq!(b.page(child).unwrap().seat, None);
    assert_eq!(
        b.row(&format!("p:{child}"), "seat").unwrap().0,
        "[\"snoozed\",4000]"
    );
    b.check();
}

#[test]
fn held_page_rematerializes_with_synced_seat_and_local_scroll() {
    use super::exchange::{full_exchange, pair};
    use crate::browser::{Seat, SeatMark};

    let (sim, mut a, mut b) = pair((0, 0));
    let root = a.commit_root("https://held.test/", "Held Root");
    let child = a
        .commit_child(root, "https://held.test/child", "Held Child")
        .unwrap();
    full_exchange(&mut [&mut a, &mut b]);

    b.b.connection
        .execute(
            "UPDATE visits SET scroll_y = 240 WHERE id = ?1",
            [child.to_string()],
        )
        .unwrap();

    let missing_parent = VisitId(ulid::Ulid::new());
    let peer = DeviceId(ulid::Ulid::new());
    let pass = Pass::for_test();
    sim.advance(2_000);
    let t1 = b.wall();
    b.b.ledger_apply_at(
        &pass,
        vec![Incoming {
            device: peer,
            seq: 1,
            snapshot: false,
            min_reader: 1,
            assertions: vec![
                Assertion {
                    entity: Entity::Page(child),
                    field: Some(Field::Parent),
                    raw_field: "parent".to_owned(),
                    stamp: Stamp {
                        ms: t1,
                        n: 1,
                        device: peer,
                        cut: false,
                    },
                    value: Value::Parent(ParentValue::Child(missing_parent)),
                },
                Assertion {
                    entity: Entity::Page(child),
                    field: Some(Field::Seat),
                    raw_field: "seat".to_owned(),
                    stamp: Stamp {
                        ms: t1,
                        n: 2,
                        device: peer,
                        cut: false,
                    },
                    value: Value::Seat(Some(SeatMark {
                        seat: Seat::Pinned,
                        since: 7777,
                    })),
                },
            ],
        }],
        t1,
    )
    .unwrap();
    assert!(
        !b.has(child),
        "child must wait in sync_held until parent arrives"
    );

    let t2 = t1 + 1_000;
    b.b.ledger_apply_at(
        &pass,
        vec![Incoming {
            device: peer,
            seq: 2,
            snapshot: false,
            min_reader: 1,
            assertions: vec![
                Assertion {
                    entity: Entity::Page(missing_parent),
                    field: Some(Field::Born),
                    raw_field: "born".to_owned(),
                    stamp: Stamp {
                        ms: t2,
                        n: 1,
                        device: peer,
                        cut: false,
                    },
                    value: Value::Born(Born { created_at: t2 }),
                },
                Assertion {
                    entity: Entity::Page(missing_parent),
                    field: Some(Field::Parent),
                    raw_field: "parent".to_owned(),
                    stamp: Stamp {
                        ms: t2,
                        n: 2,
                        device: peer,
                        cut: false,
                    },
                    value: Value::Parent(ParentValue::Child(root)),
                },
                Assertion {
                    entity: Entity::Page(missing_parent),
                    field: Some(Field::Url),
                    raw_field: "url".to_owned(),
                    stamp: Stamp {
                        ms: t2,
                        n: 3,
                        device: peer,
                        cut: false,
                    },
                    value: Value::Text("https://held.test/bridge".to_owned()),
                },
                Assertion {
                    entity: Entity::Page(missing_parent),
                    field: Some(Field::Opened),
                    raw_field: "opened".to_owned(),
                    stamp: Stamp {
                        ms: t2,
                        n: 4,
                        device: peer,
                        cut: false,
                    },
                    value: Value::Time(Some(t2)),
                },
            ],
        }],
        t2,
    )
    .unwrap();

    assert_eq!(
        b.page(child).unwrap().seat,
        Some(SeatMark {
            seat: Seat::Pinned,
            since: 7777,
        })
    );
    let scroll_y: Option<i64> =
        b.b.connection
            .query_row(
                "SELECT scroll_y FROM visits WHERE id = ?1",
                [child.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(scroll_y, Some(240));
    b.check();
}

#[test]
fn single_page_pop_out_sync_converges_head_first_and_children_first_with_zero_cycles() {
    for detach_to_own_tree in [false, true] {
        let sim = super::exchange::Sim::new();
        let mut a = sim.device("A", 0);
        let mut b_head_first = sim.device("B-head", 1_000);
        let mut b_children_first = sim.device("B-children", 2_000);

        let root = a.commit_root("https://pop.test/root", "Root");
        let mid = a.commit_child(root, "https://pop.test/mid", "Mid").unwrap();
        let child_1 = a
            .commit_child(mid, "https://pop.test/c1", "Child 1")
            .unwrap();
        let grand = a
            .commit_child(child_1, "https://pop.test/grand", "Grand")
            .unwrap();
        let child_2 = a
            .commit_child(mid, "https://pop.test/c2", "Child 2")
            .unwrap();
        let other = a.commit_root("https://other.test/root", "Other");
        a.push();
        b_head_first.pull();
        b_children_first.pull();
        assert_eq!(
            super::exchange::synced_view(&a),
            super::exchange::synced_view(&b_head_first)
        );
        assert_eq!(
            super::exchange::synced_view(&a),
            super::exchange::synced_view(&b_children_first)
        );

        let to = if detach_to_own_tree {
            MoveTo::OwnTree(TabPlacement::End)
        } else {
            MoveTo::Page(other)
        };
        assert!(a.move_page(mid, to));

        let pass = Pass::for_test();
        let batch = a.b.ledger_take_batch(&pass).unwrap().unwrap();
        let seq = batch.seq;
        a.b.ledger_acked(&pass, seq).unwrap();
        let (.., rows) = decode_outgoing(&batch).unwrap();

        let (head_rows, child_rows): (Vec<_>, Vec<_>) = rows.into_iter().partition(
            |row| !matches!(row.entity, Entity::Page(id) if id == child_1 || id == child_2),
        );
        assert!(!head_rows.is_empty());
        assert!(!child_rows.is_empty());

        let sender = a.id();
        let now = b_children_first.wall() + 5_000;

        // Order 1: head's move arrives BEFORE lifted children's reparenting.
        let first = b_head_first
            .b
            .ledger_apply_at(
                &pass,
                vec![Incoming {
                    device: sender,
                    seq,
                    snapshot: false,
                    min_reader: 1,
                    assertions: head_rows.clone(),
                }],
                now,
            )
            .unwrap();
        assert!(
            first.cut.is_empty(),
            "head-first delivery must create zero cycles (detach={detach_to_own_tree})"
        );
        let second = b_head_first
            .b
            .ledger_apply_at(
                &pass,
                vec![Incoming {
                    device: sender,
                    seq: seq + 1,
                    snapshot: false,
                    min_reader: 1,
                    assertions: child_rows.clone(),
                }],
                now + 1,
            )
            .unwrap();
        assert!(second.cut.is_empty());

        // Order 2: lifted children arrive BEFORE head's move.
        let first = b_children_first
            .b
            .ledger_apply_at(
                &pass,
                vec![Incoming {
                    device: sender,
                    seq,
                    snapshot: false,
                    min_reader: 1,
                    assertions: child_rows,
                }],
                now,
            )
            .unwrap();
        assert!(
            first.cut.is_empty(),
            "children-first delivery must create zero cycles (detach={detach_to_own_tree})"
        );
        let second = b_children_first
            .b
            .ledger_apply_at(
                &pass,
                vec![Incoming {
                    device: sender,
                    seq: seq + 1,
                    snapshot: false,
                    min_reader: 1,
                    assertions: head_rows,
                }],
                now + 1,
            )
            .unwrap();
        assert!(second.cut.is_empty());

        for peer in [&b_head_first, &b_children_first] {
            assert_eq!(
                super::exchange::synced_view(peer),
                super::exchange::synced_view(&a)
            );
            assert_eq!(peer.page(child_1).unwrap().parent, Some(root));
            assert_eq!(peer.page(child_2).unwrap().parent, Some(root));
            assert_eq!(peer.page(grand).unwrap().parent, Some(child_1));
            assert_eq!(
                peer.page(mid).unwrap().parent,
                if detach_to_own_tree {
                    None
                } else {
                    Some(other)
                }
            );
            peer.check();
        }
        a.check();
    }
}

#[test]
fn bookmark_order_converges_across_reorders_concurrent_edits_and_v2_legacy_keys() {
    use super::exchange::{assert_converged, full_exchange, Sim};
    use crate::browser::{AddBookmarkResult, BookmarkDraft, BookmarkSelection, BookmarkSlot};

    let sim = Sim::new();
    let mut desktop = sim.device("desktop", 0);
    let mut phone = sim.device("phone", 0);

    let add = |d: &mut super::exchange::Device, raw: &str, title: &str, folder: Option<&str>| {
        let AddBookmarkResult::Added(bm) =
            d.b.add_bookmark(BookmarkDraft::from_input(raw, title, folder).unwrap())
                .unwrap()
        else {
            panic!("expected Added");
        };
        bm
    };

    let a1 = add(&mut desktop, "https://one.test/", "One", Some("Work"));
    let _a2 = add(&mut desktop, "https://two.test/", "Two", Some("Work"));
    let a3 = add(&mut desktop, "https://three.test/", "Three", Some("Work"));
    let _u1 = add(&mut desktop, "https://unfiled.test/", "Unfiled", None);
    full_exchange(&mut [&mut desktop, &mut phone]);
    assert_converged(&[&desktop, &phone]);

    let urls = |d: &super::exchange::Device| -> Vec<(Option<String>, String)> {
        d.b.bookmarks()
            .unwrap()
            .into_iter()
            .map(|b| (b.folder, b.url.into()))
            .collect()
    };
    assert_eq!(urls(&desktop), urls(&phone));

    sim.advance(10);
    desktop
        .b
        .place_bookmarks(&BookmarkSelection::One(a3.id), &BookmarkSlot::Before(a1.id))
        .unwrap();
    full_exchange(&mut [&mut desktop, &mut phone]);
    assert_converged(&[&desktop, &phone]);
    assert_eq!(
        urls(&phone),
        vec![
            (None, "https://unfiled.test/".into()),
            (Some("Work".into()), "https://three.test/".into()),
            (Some("Work".into()), "https://one.test/".into()),
            (Some("Work".into()), "https://two.test/".into()),
        ]
    );

    sim.advance(10);
    let d_two = desktop
        .b
        .bookmarks()
        .unwrap()
        .into_iter()
        .find(|b| b.url.as_str() == "https://two.test/")
        .unwrap();
    let d_three = desktop
        .b
        .bookmarks()
        .unwrap()
        .into_iter()
        .find(|b| b.url.as_str() == "https://three.test/")
        .unwrap();
    desktop
        .b
        .place_bookmarks(
            &BookmarkSelection::One(d_two.id),
            &BookmarkSlot::Before(d_three.id),
        )
        .unwrap();

    let p_one = phone
        .b
        .bookmarks()
        .unwrap()
        .into_iter()
        .find(|b| b.url.as_str() == "https://one.test/")
        .unwrap();
    let p_three = phone
        .b
        .bookmarks()
        .unwrap()
        .into_iter()
        .find(|b| b.url.as_str() == "https://three.test/")
        .unwrap();
    phone
        .b
        .place_bookmarks(
            &BookmarkSelection::One(p_one.id),
            &BookmarkSlot::Before(p_three.id),
        )
        .unwrap();

    full_exchange(&mut [&mut desktop, &mut phone]);
    assert_converged(&[&desktop, &phone]);
    let work_order: Vec<String> = phone
        .b
        .bookmarks()
        .unwrap()
        .into_iter()
        .filter(|b| b.folder.as_deref() == Some("Work"))
        .map(|b| b.url.into())
        .collect();
    assert_eq!(work_order.len(), 3);
    assert_eq!(work_order[2], "https://three.test/");

    let legacy_peer = DeviceId(ulid::Ulid::new());
    let now = desktop.wall();
    let legacy_body = serde_json::to_vec(&serde_json::json!({
        "format": 1,
        "min_reader": 1,
        "device": legacy_peer.to_string(),
        "seq": 1,
        "kind": "batch",
        "rows": [
            [
                "b:https://legacy-a.test/",
                "bookmark",
                [now + 100, 0],
                {"added_at": 100, "folder": "Legacy", "key": "", "title": "Legacy A"}
            ],
            [
                "b:https://legacy-b.test/",
                "bookmark",
                [now + 101, 0],
                {"added_at": 200, "folder": "Legacy", "title": "Legacy B"}
            ]
        ]
    }))
    .unwrap();
    let incoming = Incoming::decode_plain(legacy_peer, 1, false, &legacy_body).unwrap();
    assert_eq!(incoming.min_reader, 1);
    let pass = Pass::for_test();
    desktop
        .b
        .ledger_apply_at(&pass, vec![incoming.clone()], now + 200)
        .unwrap();
    phone
        .b
        .ledger_apply_at(&pass, vec![incoming], now + 200)
        .unwrap();
    assert_converged(&[&desktop, &phone]);
    let legacy_bms: Vec<_> = desktop
        .b
        .bookmarks()
        .unwrap()
        .into_iter()
        .filter(|b| b.folder.as_deref() == Some("Legacy"))
        .collect();
    assert_eq!(legacy_bms[0].url.as_str(), "https://legacy-a.test/");
    assert_eq!(legacy_bms[1].url.as_str(), "https://legacy-b.test/");

    sim.advance(500);
    desktop
        .b
        .place_bookmarks(
            &BookmarkSelection::One(legacy_bms[1].id),
            &BookmarkSlot::Before(legacy_bms[0].id),
        )
        .unwrap();
    full_exchange(&mut [&mut desktop, &mut phone]);
    assert_converged(&[&desktop, &phone]);
    let legacy_after: Vec<String> = phone
        .b
        .bookmarks()
        .unwrap()
        .into_iter()
        .filter(|b| b.folder.as_deref() == Some("Legacy"))
        .map(|b| b.url.into())
        .collect();
    assert_eq!(
        legacy_after,
        vec!["https://legacy-b.test/", "https://legacy-a.test/"]
    );
}

#[test]
fn migration_21_backfills_bookmark_order_and_seeds_capped_captures() {
    use crate::browser::{
        AddBookmarkResult, BookmarkDraft, BookmarkSelection, BookmarkSlot, CaptureKind,
        CapturePayload,
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v20.sqlite3");
    let mut b = Browser::open(&path).unwrap();
    let root = b.add_roots(&[url("https://article.test/")]).unwrap()[0];

    let AddBookmarkResult::Added(bm1) = b
        .add_bookmark(
            BookmarkDraft::from_input("https://first.test/", "First", Some("Docs")).unwrap(),
        )
        .unwrap()
    else {
        panic!("expected Added");
    };
    let AddBookmarkResult::Added(bm2) = b
        .add_bookmark(
            BookmarkDraft::from_input("https://second.test/", "Second", Some("Docs")).unwrap(),
        )
        .unwrap()
    else {
        panic!("expected Added");
    };
    b.place_bookmarks(
        &BookmarkSelection::One(bm2.id),
        &BookmarkSlot::Before(bm1.id),
    )
    .unwrap();

    b.save_capture(
        root,
        &url("https://article.test/"),
        CapturePayload {
            document_url: url("https://article.test/"),
            citation_url: None,
            title: "Small".into(),
            text: "unique small needle".into(),
            kind: CaptureKind::Selection,
        },
    )
    .unwrap();
    b.save_capture(
        root,
        &url("https://article.test/"),
        CapturePayload {
            document_url: url("https://article.test/"),
            citation_url: None,
            title: "Huge".into(),
            text: "x".repeat(MAX_SYNC_CAPTURE_BYTES + 2048),
            kind: CaptureKind::Page,
        },
    )
    .unwrap();

    crate::browser::places::legacy_20(&b.connection);
    assert_eq!(
        b.connection
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        20
    );
    drop(b);

    let upgraded = Browser::open(&path).unwrap();
    assert_eq!(
        upgraded
            .connection
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        24
    );
    let ordered: Vec<String> = upgraded
        .bookmarks()
        .unwrap()
        .into_iter()
        .map(|bm| bm.url.into())
        .collect();
    assert_eq!(ordered, vec!["https://second.test/", "https://first.test/"]);

    let keys: Vec<String> = {
        let mut stmt = upgraded
            .connection
            .prepare("SELECT order_key FROM bookmarks ORDER BY position")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert!(!keys[0].is_empty() && !keys[1].is_empty() && keys[0] < keys[1]);

    let synced_captures: i64 = upgraded
        .connection
        .query_row(
            "SELECT COUNT(*) FROM sync_ledger WHERE entity >= 'c:' AND entity < 'c;'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(synced_captures, 1);
    assert_eq!(upgraded.captures(root).unwrap().len(), 2);
    assert_eq!(
        upgraded.search_captures("small needle", 10).unwrap().len(),
        1
    );
    upgraded.ledger_check().unwrap();

    let enrolled_path = dir.path().join("v20-enrolled.sqlite3");
    let mut eb = Browser::open(&enrolled_path).unwrap();
    let pass = Pass::for_test();
    eb.ledger_bind(&pass, "acct", DeviceId(ulid::Ulid::new()))
        .unwrap();
    eb.add_bookmark(BookmarkDraft::from_input("https://enrolled.test/", "Keep", None).unwrap())
        .unwrap();
    crate::browser::places::legacy_20(&eb.connection);
    let stamp_before: (i64, u32) = eb
        .connection
        .query_row(
            "SELECT stamp_ms, stamp_n FROM sync_ledger WHERE entity='b:https://enrolled.test/'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    drop(eb);

    let eb_upgraded = Browser::open(&enrolled_path).unwrap();
    let (stamp_after, key_after): ((i64, u32), String) = eb_upgraded
        .connection
        .query_row(
            "SELECT stamp_ms, stamp_n, json_extract(value, '$.key')
             FROM sync_ledger WHERE entity='b:https://enrolled.test/'",
            [],
            |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)),
        )
        .unwrap();
    assert_eq!(stamp_after, stamp_before);
    assert_eq!(key_after, "");
    eb_upgraded.ledger_check().unwrap();
}

#[test]
fn enrolled_v20_upgrade_preserves_manual_bookmark_order_across_remerge_and_converges_after_reorder()
{
    use super::exchange::{assert_converged, full_exchange, Sim};
    use crate::browser::{AddBookmarkResult, BookmarkDraft, BookmarkSelection, BookmarkSlot};

    let sim = Sim::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("enrolled-v20.sqlite3");

    let mut dev = sim.open_file("upgraded", path.clone());
    dev.enroll();

    let add = |d: &mut super::exchange::Device, raw: &str, title: &str| {
        let AddBookmarkResult::Added(bm) =
            d.b.add_bookmark(BookmarkDraft::from_input(raw, title, Some("Docs")).unwrap())
                .unwrap()
        else {
            panic!("expected Added");
        };
        bm
    };

    let a = add(&mut dev, "https://a.test/", "A");
    sim.advance(10);
    let _b = add(&mut dev, "https://b.test/", "B");
    sim.advance(10);
    let c = add(&mut dev, "https://c.test/", "C");
    sim.advance(10);

    dev.b
        .place_bookmarks(&BookmarkSelection::One(c.id), &BookmarkSlot::Before(a.id))
        .unwrap();

    let urls = |d: &super::exchange::Device| -> Vec<String> {
        d.b.bookmarks()
            .unwrap()
            .into_iter()
            .filter(|bm| bm.folder.as_deref() == Some("Docs"))
            .map(|bm| bm.url.into())
            .collect()
    };
    assert_eq!(
        urls(&dev),
        vec!["https://c.test/", "https://a.test/", "https://b.test/"]
    );

    crate::browser::places::legacy_20(&dev.b.connection);
    drop(dev);

    let mut upgraded = sim.open_file("upgraded", path);
    assert_eq!(
        urls(&upgraded),
        vec!["https://c.test/", "https://a.test/", "https://b.test/"]
    );

    upgraded.b.ledger_remerge(&[]).unwrap();
    assert_eq!(
        urls(&upgraded),
        vec!["https://c.test/", "https://a.test/", "https://b.test/"],
        "first remerge after enrolled v20 upgrade must preserve manual bookmark order"
    );
    upgraded.b.ledger_remerge(&[]).unwrap();
    assert_eq!(
        urls(&upgraded),
        vec!["https://c.test/", "https://a.test/", "https://b.test/"],
        "repeated remerge must remain idempotent"
    );
    upgraded.check();

    let mut peer = sim.device("peer", 0);
    sim.advance(10);
    add(&mut peer, "https://d.test/", "D");
    peer.push();
    upgraded.pull();
    assert_eq!(
        urls(&upgraded),
        vec![
            "https://c.test/",
            "https://a.test/",
            "https://b.test/",
            "https://d.test/",
        ],
        "incoming keyed bookmark must land after preserved local unkeyed order"
    );
    upgraded.check();

    sim.advance(10);
    let bms: Vec<_> = upgraded
        .b
        .bookmarks()
        .unwrap()
        .into_iter()
        .filter(|bm| bm.folder.as_deref() == Some("Docs"))
        .collect();
    upgraded
        .b
        .place_bookmarks(
            &BookmarkSelection::One(bms[2].id),
            &BookmarkSlot::Before(bms[0].id),
        )
        .unwrap();
    assert_eq!(
        urls(&upgraded),
        vec![
            "https://b.test/",
            "https://c.test/",
            "https://a.test/",
            "https://d.test/",
        ]
    );

    full_exchange(&mut [&mut upgraded, &mut peer]);
    assert_converged(&[&upgraded, &peer]);
    assert_eq!(
        urls(&peer),
        vec![
            "https://b.test/",
            "https://c.test/",
            "https://a.test/",
            "https://d.test/",
        ]
    );
}

#[test]
fn reading_memory_capture_sync_converges_and_indexes_fts_across_devices() {
    use super::exchange::{assert_converged, full_exchange, pair};
    use crate::browser::{CaptureKind, CapturePayload};

    let (sim, mut desktop, mut phone) = pair((0, 0));
    let u = url("https://reading.example/essay");
    let page = desktop.commit_root(u.as_str(), "Essay");
    full_exchange(&mut [&mut desktop, &mut phone]);

    sim.advance(50);
    desktop
        .b
        .save_capture(
            page,
            &u,
            CapturePayload {
                document_url: u.clone(),
                citation_url: Some(url("https://reading.example/essay#p2")),
                title: "Essay".into(),
                text: "Desktop captured botanical fern notes.".into(),
                kind: CaptureKind::Page,
            },
        )
        .unwrap()
        .unwrap();
    phone
        .b
        .save_capture(
            page,
            &u,
            CapturePayload {
                document_url: u.clone(),
                citation_url: None,
                title: "Essay".into(),
                text: "Phone highlighted alpine lichen passage.".into(),
                kind: CaptureKind::Selection,
            },
        )
        .unwrap()
        .unwrap();

    full_exchange(&mut [&mut desktop, &mut phone]);
    assert_converged(&[&desktop, &phone]);
    assert_eq!(desktop.b.captures(page).unwrap().len(), 2);
    assert_eq!(phone.b.captures(page).unwrap().len(), 2);
    assert_eq!(
        phone.b.search_captures("botanical fern", 10).unwrap().len(),
        1
    );
    assert_eq!(
        desktop
            .b
            .search_captures("alpine lichen", 10)
            .unwrap()
            .len(),
        1
    );

    sim.advance(50);
    assert!(desktop.delete(page));
    full_exchange(&mut [&mut desktop, &mut phone]);
    assert_converged(&[&desktop, &phone]);
    assert!(phone.b.captures(page).unwrap().is_empty());
    assert!(phone.b.search_captures("botanical", 10).unwrap().is_empty());

    let snap = desktop
        .b
        .ledger_take_snapshot(&Pass::for_test(), false)
        .unwrap();
    let (.., snap_rows) = decode_outgoing(&snap).unwrap();
    assert!(
        snap_rows
            .iter()
            .all(|row| !matches!(row.entity, Entity::Capture(_))),
        "snapshot must omit captures belonging to gone visits"
    );
}

#[test]
fn reading_memory_per_capture_and_total_byte_caps_and_batch_splitting() {
    use super::exchange::{assert_converged, full_exchange, pair};
    use crate::browser::{CaptureKind, CapturePayload};

    let (sim, mut a, mut b) = pair((0, 0));
    let u = url("https://caps.example/doc");
    let page = a.commit_root(u.as_str(), "Doc");
    full_exchange(&mut [&mut a, &mut b]);

    sim.advance(10);
    a.b.save_capture(
        page,
        &u,
        CapturePayload {
            document_url: u.clone(),
            citation_url: None,
            title: "Huge".into(),
            text: "A".repeat(MAX_SYNC_CAPTURE_BYTES + 4096),
            kind: CaptureKind::Page,
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(a.b.captures(page).unwrap().len(), 1);
    let synced_after_huge: i64 =
        a.b.connection
            .query_row(
                "SELECT COUNT(*) FROM sync_ledger WHERE entity >= 'c:' AND entity < 'c;'",
                [],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(synced_after_huge, 0);
    full_exchange(&mut [&mut a, &mut b]);
    assert_converged(&[&a, &b]);
    assert!(b.b.captures(page).unwrap().is_empty());

    let peer = DeviceId(ulid::Ulid::new());
    let now = b.wall();
    let mixed_wire = serde_json::to_vec(&serde_json::json!({
        "format": 1,
        "min_reader": 3,
        "device": peer.to_string(),
        "seq": 1,
        "kind": "batch",
        "rows": [
            [
                "c:oversize-wire-cap",
                "capture",
                [now + 10, 0],
                {
                    "body": "Z".repeat(MAX_SYNC_CAPTURE_BYTES + 1024),
                    "captured_at": now + 10,
                    "citation_url": null,
                    "document_url": u.as_str(),
                    "kind": "selection",
                    "source_citation_url": null,
                    "source_excerpt": null,
                    "source_link_text": null,
                    "source_page_url": null,
                    "title": "Too big",
                    "visit": page.to_string()
                }
            ],
            [
                "c:valid-sibling-cap",
                "capture",
                [now + 11, 0],
                {
                    "body": "Valid sibling text",
                    "captured_at": now + 11,
                    "citation_url": null,
                    "document_url": u.as_str(),
                    "kind": "selection",
                    "source_citation_url": null,
                    "source_excerpt": null,
                    "source_link_text": null,
                    "source_page_url": null,
                    "title": "Valid",
                    "visit": page.to_string()
                }
            ]
        ]
    }))
    .unwrap();
    let decoded = Incoming::decode_plain(peer, 1, false, &mixed_wire).unwrap();
    assert_eq!(decoded.min_reader, 3);
    assert_eq!(decoded.assertions.len(), 1);
    let applied =
        b.b.ledger_apply_at(&Pass::for_test(), vec![decoded], now + 20)
            .unwrap();
    assert!(applied.held.is_empty());
    assert_eq!(b.b.captures(page).unwrap().len(), 1);
    assert_eq!(b.b.captures(page).unwrap()[0].text, "Valid sibling text");

    let (sim2, mut d1, mut d2) = pair((0, 0));
    let u2 = url("https://budget.example/page");
    let root1 = d1.commit_root(u2.as_str(), "Budget 1");
    let root2 = d1.commit_root("https://budget.example/page2", "Budget 2");
    full_exchange(&mut [&mut d1, &mut d2]);

    let body_chunk = "B".repeat(30 * 1024);
    for i in 0..80 {
        sim2.advance(5);
        let target = if i < 70 { root1 } else { root2 };
        let target_url = if i < 70 {
            u2.clone()
        } else {
            url("https://budget.example/page2")
        };
        d1.b.save_capture(
            target,
            &target_url,
            CapturePayload {
                document_url: target_url.clone(),
                citation_url: None,
                title: format!("Cap {i}"),
                text: format!("{i:04}:{body_chunk}"),
                kind: CaptureKind::Selection,
            },
        )
        .unwrap()
        .unwrap();
    }

    let head_before = sim2.server(|s| s.head(d1.id()));
    full_exchange(&mut [&mut d1, &mut d2]);
    let uploaded = sim2.server(|s| s.fetch(d1.id(), head_before));
    let batch_count = uploaded.len();
    let max_batch_bytes = uploaded.iter().map(|o| o.body.len()).max().unwrap_or(0);
    assert!(
        batch_count >= 2,
        "expected multiple batches under BATCH_MAX_BYTES, got {batch_count}"
    );
    assert!(
        max_batch_bytes <= BATCH_MAX_BYTES + MAX_SYNC_CAPTURE_BYTES + 4096,
        "batch exceeded expected byte budget: {max_batch_bytes}"
    );

    let live_bytes = |d: &super::exchange::Device| -> (usize, usize, usize) {
        let mut stmt =
            d.b.connection
                .prepare(
                    "SELECT value FROM sync_ledger
                 WHERE entity >= 'c:' AND entity < 'c;' AND field = 'capture'",
                )
                .unwrap();
        let vals: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut live_count = 0;
        let mut pruned_count = 0;
        let mut bytes = 0;
        for v in vals {
            match Value::decode("capture", &v).unwrap().1 {
                Value::Capture(CaptureValue::Live(_)) => {
                    live_count += 1;
                    bytes += v.len();
                }
                Value::Capture(CaptureValue::Pruned { .. }) => pruned_count += 1,
                other => panic!("unexpected {other:?}"),
            }
        }
        (live_count, pruned_count, bytes)
    };

    let (live_d1, pruned_d1, bytes_d1) = live_bytes(&d1);
    let (live_d2, pruned_d2, bytes_d2) = live_bytes(&d2);
    assert!(bytes_d1 <= MAX_SYNC_CAPTURES_TOTAL_BYTES);
    assert!(
        pruned_d1 > 0,
        "oldest captures must be pruned over 2 MiB cap"
    );
    assert_eq!(
        (live_d1, pruned_d1, bytes_d1),
        (live_d2, pruned_d2, bytes_d2)
    );
    d1.check();
    d2.check();

    sim2.advance(10);
    assert!(d1.delete(root2));
    full_exchange(&mut [&mut d1, &mut d2]);
    assert_converged(&[&d1, &d2]);
}

#[test]
fn mixed_version_v2_reader_reads_bookmarks_and_holds_v3_captures() {
    use crate::browser::{BookmarkDraft, CaptureKind, CapturePayload};

    let pass = Pass::for_test();
    let mut sender = browser();
    let sender_id = sender.ledger_device_id().unwrap();
    let mut receiver = browser();

    let root = sender.add_roots(&[url("https://mixed.test/")]).unwrap()[0];
    sender
        .add_bookmark(
            BookmarkDraft::from_input("https://bm-v3.test/", "V3 BM", Some("Work")).unwrap(),
        )
        .unwrap();
    let bm_batch = sender.ledger_take_batch(&pass).unwrap().unwrap();
    sender.ledger_acked(&pass, bm_batch.seq).unwrap();
    let (dev, seq, kind, mr, rows) = decode_plain_body_with_reader(&bm_batch.body, 2).unwrap();
    assert_eq!(mr, 1);
    let applied_v2 = receiver
        .ledger_apply_at_with_reader(
            &pass,
            vec![Incoming {
                device: dev,
                seq,
                snapshot: kind == OutKind::Snapshot,
                min_reader: mr,
                assertions: rows,
            }],
            i64::MAX / 2,
            2,
        )
        .unwrap();
    assert!(applied_v2.held.is_empty());
    assert_eq!(receiver.bookmarks().unwrap().len(), 1);

    sender
        .save_capture(
            root,
            &url("https://mixed.test/"),
            CapturePayload {
                document_url: url("https://mixed.test/"),
                citation_url: None,
                title: "Mixed".into(),
                text: "Reading memory v3 record".into(),
                kind: CaptureKind::Selection,
            },
        )
        .unwrap()
        .unwrap();
    let cap_batch = sender.ledger_take_batch(&pass).unwrap().unwrap();
    sender.ledger_acked(&pass, cap_batch.seq).unwrap();

    let (dev, seq, kind, mr, v2_rows) = decode_plain_body_with_reader(&cap_batch.body, 2).unwrap();
    assert_eq!(mr, 3);
    assert!(v2_rows.is_empty());
    let held_v2 = receiver
        .ledger_apply_at_with_reader(
            &pass,
            vec![Incoming {
                device: dev,
                seq,
                snapshot: kind == OutKind::Snapshot,
                min_reader: mr,
                assertions: v2_rows,
            }],
            i64::MAX / 2,
            2,
        )
        .unwrap();
    assert_eq!(
        held_v2.held.get(&sender_id),
        Some(&StreamHold::NeedsUpdate { min_reader: 3 })
    );
    assert!(receiver.captures(root).unwrap().is_empty());

    let v3_incoming = Incoming::from_outgoing(&cap_batch).unwrap();
    let applied_v3 = receiver
        .ledger_apply_at(&pass, vec![v3_incoming], i64::MAX / 2)
        .unwrap();
    assert!(applied_v3.held.is_empty());
    assert_eq!(receiver.captures(root).unwrap().len(), 1);
    assert_eq!(
        receiver
            .search_captures("Reading memory v3", 10)
            .unwrap()
            .len(),
        1
    );
    receiver.ledger_check().unwrap();
}

#[test]
fn workspace_readers_hold_even_a_native_url_sent_in_its_own_batch() {
    use crate::browser::NavigationTarget;
    let pass = Pass::for_test();
    let mut sender = browser();
    sender.create_note(NavigationTarget::Root, "Plans").unwrap();
    let mut seen = false;
    while let Some(out) = sender.ledger_take_batch_capped(&pass, 1).unwrap() {
        let (_, _, _, min_reader, rows) = decode_outgoing(&out).unwrap();
        if rows[0].field == Some(Field::Url) || rows[0].field == Some(Field::Workspace) {
            assert_eq!(min_reader, 4);
            let (_, _, _, _, legacy) = decode_plain_body_with_reader(&out.body, 3).unwrap();
            assert!(legacy.is_empty());
            seen = true;
        }
        sender.ledger_acked(&pass, out.seq).unwrap();
    }
    assert!(seen);
    let snap = sender.ledger_take_snapshot(&pass, false).unwrap();
    assert_eq!(decode_outgoing(&snap).unwrap().3, 4);
}
