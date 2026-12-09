use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection};
use url::Url;

use super::*;
use crate::browser::settle::BranchBatch;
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
    assert!(by_hand.contains(&"https://a.test/ later = a time".to_owned()));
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
                        let _ = b.move_branch(head, to).unwrap();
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

    let future_body = serde_json::json!({
        "format": 99,
        "min_reader": 2,
        "device": dev1.to_string(),
        "seq": 2,
        "kind": "batch",
        "rows": [["p:01", "future_field", [1, 0], {"unsupported": true}]]
    });
    let future =
        Incoming::decode_plain(dev1, 2, false, &serde_json::to_vec(&future_body).unwrap()).unwrap();
    assert_eq!(future.min_reader, 2);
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
    assert_eq!(take_writes(&b).len(), 0);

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
