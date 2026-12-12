//! The merge rules as pure functions of the ledger. The spec is `design/model/sync_model.py`
//! (`wins`, `structure`, `effective_holder`).
//!
//! `merge_row` combines one field of one entity: each rule picks the maximum of a total order,
//! so the merged ledger depends only on the set of assertions received, never on their order
//! or repeats. `structure` derives the forest from the winners alone. The one thing written
//! back is the repair of each cycle cut, whose value and stamp depend only on the cut edge.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use super::{
    Assertion, Born, CaptureValue, DeviceId, Entity, Field, LibraryValue, ParentValue, Rule, Stamp,
    TreeLife, Value,
};
use crate::browser::VisitId;

/// The winning value and stamp of one `(entity, field)` register.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub value: Value,
    pub stamp: Stamp,
}

/// A tree life's shared records.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TreeRecords {
    pub name: Option<String>,
    pub note: Option<String>,
    /// The winning claim: the device and the claim row's stamp, which is the claim's id.
    pub holder: Option<(DeviceId, Stamp)>,
    /// The greatest claim given up.
    pub released: Option<Stamp>,
    pub library: Option<LibraryValue>,
}

/// The rows the structure reads.
#[derive(Clone, Debug, Default)]
pub(crate) struct PageGraph {
    pub born: HashMap<VisitId, Born>,
    pub gone: HashSet<VisitId>,
    pub has_url: HashSet<VisitId>,
    pub parent: HashMap<VisitId, (ParentValue, Stamp)>,
    /// Pages whose read mark is set.
    pub opened: HashSet<VisitId>,
    pub trees: HashMap<TreeLife, TreeRecords>,
    pub retired: HashSet<DeviceId>,
}

/// One cycle cut: `page` stops following its winning parent edge, stamped `edge`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Cut {
    pub page: VisitId,
    pub edge: Stamp,
}

impl Cut {
    pub(crate) fn life(&self) -> TreeLife {
        TreeLife::derived(self.page, self.edge)
    }

    /// What every device that sees the cut writes: `Root(<page>~<edge>)` at the edge's stamp
    /// with the cut bit, so the copies are one row.
    pub(crate) fn repair(&self) -> Assertion {
        Assertion {
            entity: Entity::Page(self.page),
            field: Some(Field::Parent),
            raw_field: Field::Parent.name().to_owned(),
            stamp: self.edge.repair(),
            value: Value::Parent(ParentValue::Root(self.life())),
        }
    }
}

/// A materialized root and its shared records.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Root {
    pub life: TreeLife,
    pub name: Option<String>,
    pub note: Option<String>,
    pub holder: Option<DeviceId>,
    pub library: LibraryValue,
}

/// The forest the ledger describes.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Structure {
    /// Effective parent of each materialized page.
    pub parent: HashMap<VisitId, ParentValue>,
    pub materialized: HashSet<VisitId>,
    pub roots: HashMap<VisitId, Root>,
    /// Each root's pages, the root first.
    pub members: HashMap<VisitId, Vec<VisitId>>,
    /// Cycles found with no repair in the ledger yet.
    pub cuts: Vec<Cut>,
}

fn earliest_key(value: &Value, stamp: Stamp) -> (bool, i64, Stamp) {
    match value {
        Value::Time(Some(ms)) => (false, *ms, stamp),
        _ => (true, 0, stamp),
    }
}

/// Merges one incoming assertion into the current winner. Returns the new winner when the
/// incoming assertion replaces it, `None` when it loses or repeats.
///
/// - Last writer: the larger (stamp, value bytes). A repair differs from the edge it cuts only
///   by the cut bit, so it beats that edge and loses to anything stamped later.
/// - Earliest: a time beats null, the smaller time wins, equal values keep the lower stamp.
/// - Greatest: the larger value wins, equal values keep the lower stamp.
/// - Once: like greatest. Two values under one key only happen on a protocol error.
pub(crate) fn merge_row(current: Option<&Row>, incoming: &Assertion) -> Option<Row> {
    let winner = || Row {
        value: incoming.value.clone(),
        stamp: incoming.stamp,
    };
    let Some(row) = current else {
        return Some(winner());
    };
    let wins = match incoming.field.map_or(Rule::LastWriter, Field::rule) {
        Rule::LastWriter => {
            (incoming.stamp, incoming.value.encode()) > (row.stamp, row.value.encode())
        }
        Rule::Earliest => {
            earliest_key(&incoming.value, incoming.stamp) < earliest_key(&row.value, row.stamp)
        }
        Rule::Greatest | Rule::Once => {
            let order = match (&incoming.value, &row.value) {
                (Value::Stamp(a), Value::Stamp(b)) => a.cmp(b),
                (Value::Flag(a), Value::Flag(b)) => a.cmp(b),
                (
                    Value::Capture(CaptureValue::Pruned { .. }),
                    Value::Capture(CaptureValue::Live(_)),
                ) => Ordering::Greater,
                (
                    Value::Capture(CaptureValue::Live(_)),
                    Value::Capture(CaptureValue::Pruned { .. }),
                ) => Ordering::Less,
                (a, b) if a == b => Ordering::Equal,
                (a, b) => a.encode().cmp(&b.encode()),
            };
            order == Ordering::Greater || (order == Ordering::Equal && incoming.stamp < row.stamp)
        }
    };
    wins.then(winner)
}

/// Each cycle of the functional graph `page -> alive parent` is cut at the member whose parent
/// row has the largest (stamp, page): the newest of the conflicting moves. Cycles of a
/// functional graph are disjoint, so every device picks the same pages.
fn find_cuts(
    next: &HashMap<VisitId, VisitId>,
    parent: &HashMap<VisitId, (ParentValue, Stamp)>,
) -> Vec<Cut> {
    #[derive(PartialEq)]
    enum Walk {
        Open,
        Done,
    }
    let mut starts: Vec<VisitId> = next.keys().copied().collect();
    starts.sort_by_key(|id| id.0);
    let mut state: HashMap<VisitId, Walk> = HashMap::with_capacity(next.len());
    let mut cuts = Vec::new();
    for start in starts {
        let mut path = Vec::new();
        let mut p = start;
        while let Some(&q) = next.get(&p) {
            if state.contains_key(&p) {
                break;
            }
            state.insert(p, Walk::Open);
            path.push(p);
            p = q;
        }
        if state.get(&p) == Some(&Walk::Open) {
            let from = path.iter().position(|&q| q == p).unwrap_or(0);
            if let Some(&page) = path[from..].iter().max_by_key(|q| (parent[q].1, q.0)) {
                cuts.push(Cut {
                    page,
                    edge: parent[&page].1,
                });
            }
        }
        for q in path {
            state.insert(q, Walk::Done);
        }
    }
    cuts
}

/// The forest as a pure function of the ledger (merge.md, "Which pages exist").
///
/// 1. A page is alive with `born`, `parent` and `url` rows and no `gone` row.
/// 2. Cycles among alive pages are cut (`find_cuts`).
/// 3. Each alive page's effective parent reads its own parent row and one fact about that
///    parent: cut or parent gone gives `Root(<page>~<stamp of its parent row>)`; `Root(life)`
///    is a root; an alive parent keeps it there; a parent not received yet makes it wait.
/// 4. A root whose tree holds no opened page is left out with its tree.
/// 5. Each root's records come from its life; with none, the library is Settled at the time
///    of the root's parent row.
pub(crate) fn structure(graph: &PageGraph) -> Structure {
    let alive: HashSet<VisitId> = graph
        .born
        .keys()
        .copied()
        .filter(|p| {
            graph.parent.contains_key(p) && graph.has_url.contains(p) && !graph.gone.contains(p)
        })
        .collect();
    let next: HashMap<VisitId, VisitId> = alive
        .iter()
        .filter_map(|p| match &graph.parent[p].0 {
            ParentValue::Child(q) if alive.contains(q) => Some((*p, *q)),
            _ => None,
        })
        .collect();
    let cuts = find_cuts(&next, &graph.parent);
    let cut: HashSet<VisitId> = cuts.iter().map(|c| c.page).collect();

    let mut effective: HashMap<VisitId, ParentValue> = HashMap::with_capacity(alive.len());
    for &p in &alive {
        let (value, stamp) = &graph.parent[&p];
        let derived = || ParentValue::Root(TreeLife::derived(p, *stamp));
        match value {
            _ if cut.contains(&p) => {
                effective.insert(p, derived());
            }
            ParentValue::Child(q) if graph.gone.contains(q) => {
                effective.insert(p, derived());
            }
            ParentValue::Child(q) if !alive.contains(q) => {}
            other => {
                effective.insert(p, other.clone());
            }
        }
    }

    let mut children: HashMap<VisitId, Vec<VisitId>> = HashMap::new();
    for (&p, value) in &effective {
        if let ParentValue::Child(q) = value {
            children.entry(*q).or_default().push(p);
        }
    }
    let mut st = Structure {
        cuts,
        ..Structure::default()
    };
    for (&r, value) in &effective {
        let ParentValue::Root(life) = value else {
            continue;
        };
        let mut members = vec![r];
        let mut i = 0;
        while let Some(&m) = members.get(i) {
            members.extend(children.get(&m).into_iter().flatten().copied());
            i += 1;
        }
        if !members.iter().any(|m| graph.opened.contains(m)) {
            continue;
        }
        for &m in &members {
            st.materialized.insert(m);
            st.parent.insert(m, effective[&m].clone());
        }
        let records = graph.trees.get(life);
        st.roots.insert(
            r,
            Root {
                life: life.clone(),
                name: records.and_then(|t| t.name.clone()),
                note: records.and_then(|t| t.note.clone()),
                holder: records.and_then(|t| effective_holder(t, &graph.retired)),
                library: records
                    .and_then(|t| t.library.clone())
                    .unwrap_or(LibraryValue::Settled {
                        at: graph.parent[&r].1.ms,
                    }),
            },
        );
        st.members.insert(r, members);
    }
    st
}

/// Who holds a tree: the winning claim's device, unless a release has reached that claim or
/// the device has retired. Both inputs only grow, and a release can only end the claim its
/// author saw.
pub(crate) fn effective_holder(
    records: &TreeRecords,
    retired: &HashSet<DeviceId>,
) -> Option<DeviceId> {
    let (device, claim) = records.holder?;
    if released_claim(claim, records.released) || retired.contains(&device) {
        return None;
    }
    Some(device)
}

/// Whether the release register ended the claim stamped `claim`.
pub(crate) fn released_claim(claim: Stamp, released: Option<Stamp>) -> bool {
    released.is_some_and(|released| released >= claim)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(n: u128) -> DeviceId {
        DeviceId(ulid::Ulid::from(n))
    }

    fn page(n: u128) -> VisitId {
        VisitId(ulid::Ulid::from(n))
    }

    fn stamp(ms: i64, n: u32, d: DeviceId) -> Stamp {
        Stamp {
            ms,
            n,
            device: d,
            cut: false,
        }
    }

    fn assertion(entity: &Entity, field: Field, stamp: Stamp, value: Value) -> Assertion {
        Assertion {
            entity: entity.clone(),
            field: Some(field),
            raw_field: field.name().to_owned(),
            stamp,
            value,
        }
    }

    fn row(a: &Assertion) -> Row {
        Row {
            value: a.value.clone(),
            stamp: a.stamp,
        }
    }

    /// Every order of three assertions gives `expected`, and repeating any of them after
    /// changes nothing.
    fn assert_semilattice(items: [&Assertion; 3], expected: &Row) {
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let mut current: Option<Row> = None;
            for i in order {
                if let Some(next) = merge_row(current.as_ref(), items[i]) {
                    current = Some(next);
                }
            }
            assert_eq!(current.as_ref(), Some(expected), "order {order:?}");
            for item in items {
                assert_eq!(merge_row(current.as_ref(), item), None);
            }
        }
    }

    #[test]
    fn each_rule_is_a_semilattice() {
        let (d1, d2) = (dev(1), dev(2));
        let p = Entity::Page(page(10));
        let t = Entity::Tree(TreeLife("L".into()));

        let title = |s, v: &str| assertion(&p, Field::Title, s, Value::Text(v.into()));
        let (a, b, c) = (
            title(stamp(100, 0, d1), "a"),
            title(stamp(100, 0, d1), "z"),
            title(stamp(101, 0, d1), "m"),
        );
        assert_semilattice([&a, &b, &c], &row(&c));
        assert_eq!(
            merge_row(Some(&row(&a)), &b),
            Some(row(&b)),
            "one stamp twice: value bytes order"
        );

        let opened = |s, v| assertion(&p, Field::Opened, s, Value::Time(v));
        let (none, late, early) = (
            opened(stamp(200, 0, d1), None),
            opened(stamp(100, 0, d1), Some(500)),
            opened(stamp(300, 0, d2), Some(400)),
        );
        assert_semilattice([&none, &late, &early], &row(&early));
        let (early_lo, early_hi) = (
            opened(stamp(300, 0, d1), Some(400)),
            opened(stamp(300, 0, d2), Some(400)),
        );
        assert_semilattice([&early_lo, &early_hi, &none], &row(&early_lo));

        let released = |s, v| assertion(&t, Field::Released, s, Value::Stamp(v));
        let (r1, r2, r3) = (
            released(stamp(500, 0, d1), stamp(10, 0, d1)),
            released(stamp(400, 0, d2), stamp(20, 0, d1)),
            released(stamp(300, 0, d1), stamp(20, 0, d1)),
        );
        assert_semilattice([&r1, &r2, &r3], &row(&r3));

        let gone = |s, v| assertion(&p, Field::Gone, s, Value::Flag(v));
        let (g_false, g_late, g_early) = (
            gone(stamp(900, 0, d1), false),
            gone(stamp(700, 0, d2), true),
            gone(stamp(600, 0, d1), true),
        );
        assert_semilattice([&g_false, &g_late, &g_early], &row(&g_early));

        let born = |s| assertion(&p, Field::Born, s, Value::Born(Born { created_at: 100 }));
        let (b1, b2, b3) = (
            born(stamp(100, 0, d2)),
            born(stamp(100, 0, d1)),
            born(stamp(200, 0, d2)),
        );
        assert_semilattice([&b1, &b2, &b3], &row(&b2));

        let unknown = |s, v| Assertion {
            entity: p.clone(),
            field: None,
            raw_field: "future_field".into(),
            stamp: s,
            value: Value::Unknown(serde_json::json!({ "v": v })),
        };
        let (u1, u2) = (unknown(stamp(10, 0, d1), 1), unknown(stamp(20, 0, d2), 2));
        assert_eq!(
            merge_row(Some(&row(&u1)), &u2),
            Some(row(&u2)),
            "an unknown field is last writer"
        );
    }

    #[test]
    fn effective_holder_follows_claims_releases_and_retirement() {
        let (d1, d2) = (dev(1), dev(2));
        let (c1, c2) = (stamp(100, 0, d1), stamp(200, 0, d2));
        let none = HashSet::new();
        let mut rec = TreeRecords {
            holder: Some((d1, c1)),
            ..Default::default()
        };
        assert_eq!(effective_holder(&rec, &none), Some(d1));
        rec.released = Some(c1);
        assert_eq!(
            effective_holder(&rec, &none),
            None,
            "a release of the winning claim"
        );
        rec.holder = Some((d2, c2));
        assert_eq!(
            effective_holder(&rec, &none),
            Some(d2),
            "a newer claim survives an old release"
        );
        assert_eq!(
            effective_holder(&rec, &HashSet::from([d2])),
            None,
            "a retired device holds nothing"
        );
    }

    #[test]
    fn structure_cuts_cycles_roots_orphans_and_hides_unopened_trees() {
        let (d1, d2) = (dev(1), dev(2));
        let (x, y, g, orphan, unopened, no_url) =
            (page(1), page(2), page(3), page(4), page(5), page(6));
        let mut graph = PageGraph::default();
        for p in [x, y, orphan, unopened, no_url] {
            graph.born.insert(p, Born { created_at: 10 });
        }
        for p in [x, y, orphan, unopened] {
            graph.has_url.insert(p);
        }
        graph
            .parent
            .insert(x, (ParentValue::Child(y), stamp(100, 0, d1)));
        graph
            .parent
            .insert(y, (ParentValue::Child(x), stamp(200, 0, d2)));
        graph.opened.extend([x, y, orphan]);
        graph.gone.insert(g);
        graph
            .parent
            .insert(orphan, (ParentValue::Child(g), stamp(150, 0, d1)));
        graph.parent.insert(
            unopened,
            (ParentValue::Root(TreeLife("U".into())), stamp(10, 0, d1)),
        );
        graph
            .parent
            .insert(no_url, (ParentValue::Child(y), stamp(120, 0, d1)));

        let st = structure(&graph);
        assert_eq!(
            st.cuts,
            vec![Cut {
                page: y,
                edge: stamp(200, 0, d2)
            }],
            "the newer move is cut"
        );
        assert_eq!(st.parent[&x], ParentValue::Child(y));
        let cut_life = TreeLife::derived(y, stamp(200, 0, d2));
        assert_eq!(st.parent[&y], ParentValue::Root(cut_life.clone()));
        assert_eq!(
            st.roots[&y],
            Root {
                life: cut_life,
                name: None,
                note: None,
                holder: None,
                library: LibraryValue::Settled { at: 200 },
            },
            "a root with no records is Settled at its parent row's time"
        );
        assert_eq!(
            st.parent[&orphan],
            ParentValue::Root(TreeLife::derived(orphan, stamp(150, 0, d1))),
            "a page whose parent is gone roots its own tree"
        );
        assert!(
            !st.materialized.contains(&unopened),
            "a tree with no opened page is hidden"
        );
        assert!(
            !st.materialized.contains(&no_url),
            "a page without its url waits"
        );

        let existing = Row {
            value: Value::Parent(graph.parent[&y].0.clone()),
            stamp: graph.parent[&y].1,
        };
        let merged =
            merge_row(Some(&existing), &st.cuts[0].repair()).expect("the repair beats the edge");
        let later = assertion(
            &Entity::Page(y),
            Field::Parent,
            stamp(201, 0, d1),
            Value::Parent(ParentValue::Child(g)),
        );
        assert!(
            merge_row(Some(&merged), &later).is_some(),
            "a later move beats the repair"
        );
        let Value::Parent(repaired) = merged.value else {
            unreachable!()
        };
        graph.parent.insert(y, (repaired, merged.stamp));
        let after = structure(&graph);
        assert!(after.cuts.is_empty());
        assert_eq!(
            (after.parent, after.roots),
            (st.parent, st.roots),
            "the repair keeps the same forest"
        );
    }
}
