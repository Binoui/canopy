use std::collections::HashMap;

pub mod find;
pub mod waiting;

use anyhow::{bail, Context, Result};

use crate::{
    browser::{Place, Snapshot, TreeId, TreeState, Visit, VisitId, VisitState},
    naming::tree_name,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeSummary {
    pub last_event_at: Option<i64>,
    pub id: TreeId,
    pub title: String,
    pub root_host: String,
    pub page_count: usize,
    pub dot_count: usize,
    pub last_visit: VisitId,
    pub place: Place,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dot {
    Queued { since: i64 },
    Kept { since: i64 },
}

impl Dot {
    pub fn since(self) -> i64 {
        match self {
            Self::Queued { since } | Self::Kept { since } => since,
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
struct Node {
    visit: Visit,
    children: Vec<VisitId>,
    tree: TreeId,
    descendants: usize,
    settled: bool,
    pending_below: usize,
    dots_below: usize,
    opened_below: usize,
}

impl Node {
    fn dot(&self) -> Option<Dot> {
        if self.settled {
            return None;
        }
        stored_dot(&self.visit)
    }
}

pub(crate) fn stored_dot(visit: &Visit) -> Option<Dot> {
    match visit.state {
        VisitState::Queued if visit.dismissed_at.is_none() => Some(Dot::Queued {
            since: visit.created_at,
        }),
        VisitState::Queued => None,
        VisitState::Opened => visit.later_at.map(|since| Dot::Kept { since }),
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct ForestProjection {
    nodes: HashMap<VisitId, Node>,
    trees: Vec<TreeSummary>,
    by_id: HashMap<TreeId, usize>,
    open: usize,
    shelf: usize,
    elsewhere: usize,
    current: Option<VisitId>,
}

impl ForestProjection {
    pub fn from_snapshot(mut snapshot: Snapshot, tree_states: Vec<TreeState>) -> Result<Self> {
        snapshot.visits.sort_by_key(|visit| visit.created_at);
        let mut nodes = HashMap::with_capacity(snapshot.visits.len());
        let mut order = Vec::with_capacity(snapshot.visits.len());
        for visit in snapshot.visits {
            let id = visit.id;
            order.push(id);
            if nodes
                .insert(
                    id,
                    Node {
                        visit,
                        children: Vec::new(),
                        tree: TreeId(id),
                        descendants: 0,
                        settled: false,
                        pending_below: 0,
                        dots_below: 0,
                        opened_below: 0,
                    },
                )
                .is_some()
            {
                bail!("Duplicate visit ID in forest.");
            }
        }
        let mut roots = Vec::new();
        for &id in &order {
            if let Some(parent) = nodes[&id].visit.parent {
                nodes
                    .get_mut(&parent)
                    .context("Missing parent in forest.")?
                    .children
                    .push(id);
            } else {
                roots.push(id);
            }
        }
        let mut traversal = Vec::with_capacity(nodes.len());
        let mut stack: Vec<_> = roots.iter().rev().map(|&id| (id, TreeId(id))).collect();
        while let Some((id, tree)) = stack.pop() {
            let node = nodes.get_mut(&id).unwrap();
            node.tree = tree;
            let parent = node.visit.parent;
            let settled =
                node.visit.branch_settled_at.is_some() || parent.is_some_and(|p| nodes[&p].settled);
            let node = nodes.get_mut(&id).unwrap();
            node.settled = settled;
            traversal.push(id);
            stack.extend(node.children.iter().rev().map(|&child| (child, tree)));
        }
        if traversal.len() != nodes.len() {
            bail!("Cycle in forest.");
        }
        for &id in traversal.iter().rev() {
            let node = &nodes[&id];
            if let Some(parent) = node.visit.parent {
                let descendants = node.descendants + 1;
                let dot = node.dot();
                let pending =
                    node.pending_below + usize::from(matches!(dot, Some(Dot::Queued { .. })));
                let dots = node.dots_below + usize::from(dot.is_some());
                let opened =
                    node.opened_below + usize::from(node.visit.state == VisitState::Opened);
                let parent = nodes.get_mut(&parent).unwrap();
                parent.descendants += descendants;
                parent.opened_below += opened;
                parent.pending_below += pending;
                parent.dots_below += dots;
            }
        }
        let tree_order: HashMap<_, _> = tree_states
            .iter()
            .enumerate()
            .map(|(i, s)| (s.root, i))
            .collect();
        let mut states = HashMap::with_capacity(tree_states.len());
        for state in tree_states {
            if states.insert(state.root, state).is_some() {
                bail!("Duplicate tree state.");
            }
        }
        let mut trees = Vec::with_capacity(roots.len());
        for root in roots {
            let node = &nodes[&root];
            let TreeState {
                last_visit,
                name,
                spot,
                last_event_at,
                ..
            } = states.remove(&node.tree).context("Missing tree state.")?;
            let last = nodes.get(&last_visit).context("Missing tree target.")?;
            if last.tree != node.tree || last.visit.state != VisitState::Opened {
                bail!("Tree target must be an opened page in its tree.");
            }
            trees.push(TreeSummary {
                last_event_at,
                id: node.tree,
                title: name.unwrap_or_else(|| {
                    tree_name(
                        &node.visit,
                        node.children.iter().map(|child| &nodes[child].visit),
                    )
                }),
                root_host: node.visit.url.host_str().unwrap_or_default().to_owned(),
                page_count: node.descendants + 1,
                dot_count: node.dots_below + usize::from(node.dot().is_some()),
                last_visit,
                place: spot.place(),
            });
        }
        if !states.is_empty() {
            bail!("Tree state does not identify a root.");
        }
        if let Some(current) = snapshot.current {
            let node = nodes.get(&current).context("Missing current page.")?;
            if node.visit.state != VisitState::Opened {
                bail!("Current page has not been opened.");
            }
        }
        trees.sort_by_key(|tree| tree_order[&tree.id]);
        let open = trees.partition_point(|tree| matches!(tree.place, Place::Tab { .. }));
        let shelf =
            open + trees[open..].partition_point(|tree| matches!(tree.place, Place::Shelf { .. }));
        let elsewhere = shelf
            + trees[shelf..].partition_point(|tree| matches!(tree.place, Place::Elsewhere { .. }));
        let by_id = trees.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        Ok(Self {
            by_id,
            open,
            shelf,
            elsewhere,
            nodes,
            trees,
            current: snapshot.current,
        })
    }

    pub fn is_settled(&self, id: VisitId) -> bool {
        self.nodes.get(&id).is_some_and(|n| n.settled)
    }

    pub fn dot(&self, id: VisitId) -> Option<Dot> {
        self.nodes.get(&id).and_then(Node::dot)
    }

    /// Whether a map draws this page as opened or waiting.
    pub fn is_drawn(&self, id: VisitId) -> bool {
        !self.is_settled(id)
            && self
                .visit(id)
                .is_some_and(|visit| visit.state == VisitState::Opened || self.is_waiting(id))
    }

    pub fn is_waiting(&self, id: VisitId) -> bool {
        matches!(self.dot(id), Some(Dot::Queued { .. }))
    }

    pub fn opened_descendant_count(&self, id: VisitId) -> usize {
        self.nodes.get(&id).map_or(0, |n| n.opened_below)
    }

    pub fn siblings(&self, id: VisitId) -> Vec<VisitId> {
        let mut siblings = self
            .visit(id)
            .and_then(|v| v.parent)
            .map_or_else(Vec::new, |p| self.children(p).to_vec());
        siblings.sort_by_key(|id| {
            std::cmp::Reverse((self.visit(*id).unwrap().created_at, id.to_string()))
        });
        siblings
    }

    pub fn trees(&self) -> &[TreeSummary] {
        &self.trees
    }

    pub fn shelf(&self) -> Vec<&TreeSummary> {
        self.trees[self.open..self.shelf].iter().collect()
    }
    pub fn tabs(&self) -> &[TreeSummary] {
        &self.trees[..self.open]
    }
    pub fn elsewhere(&self) -> &[TreeSummary] {
        &self.trees[self.shelf..self.elsewhere]
    }
    pub fn history(&self) -> &[TreeSummary] {
        &self.trees[self.elsewhere..]
    }
    pub fn tree(&self, id: TreeId) -> Option<&TreeSummary> {
        self.by_id.get(&id).map(|&i| &self.trees[i])
    }

    pub fn current(&self) -> Option<VisitId> {
        self.current
    }

    /// Shows `id` as the current page, for a page that is opening but has not committed.
    /// An id the forest does not hold changes nothing.
    pub fn show_current(&mut self, id: VisitId) {
        if self.nodes.contains_key(&id) {
            self.current = Some(id);
        }
    }

    pub fn visit(&self, id: VisitId) -> Option<&Visit> {
        self.nodes.get(&id).map(|node| &node.visit)
    }

    pub(crate) fn source_parent_matches(&self, child: VisitId) -> bool {
        let Some(visit) = self.visit(child) else {
            return false;
        };
        let Some(source) = visit.source.as_ref() else {
            return false;
        };
        visit
            .parent
            .and_then(|id| self.visit(id))
            .is_some_and(|parent| {
                parent.state == VisitState::Opened && parent.url == source.page_url
            })
    }

    pub(crate) fn citation_parent_matches(&self, child: VisitId) -> bool {
        self.source_parent_matches(child)
            && self
                .visit(child)
                .and_then(|v| v.source.as_ref())
                .is_some_and(|s| s.citation_url.is_some())
    }

    pub fn path(&self, current: VisitId) -> Vec<VisitId> {
        let mut path = Vec::new();
        let mut cursor = Some(current);
        while let Some(node) = cursor.and_then(|id| self.nodes.get(&id)) {
            path.push(node.visit.id);
            cursor = node.visit.parent;
        }
        path.reverse();
        path
    }

    pub fn children(&self, id: VisitId) -> &[VisitId] {
        self.nodes.get(&id).map_or(&[], |node| &node.children)
    }

    pub fn descendant_count(&self, id: VisitId) -> Option<usize> {
        self.nodes.get(&id).map(|node| node.descendants)
    }

    pub fn pending_descendant_count(&self, id: VisitId) -> Option<usize> {
        self.nodes.get(&id).map(|node| node.pending_below)
    }

    pub fn dot_descendant_count(&self, id: VisitId) -> Option<usize> {
        self.nodes.get(&id).map(|node| node.dots_below)
    }

    pub fn tree_of(&self, id: VisitId) -> Option<TreeId> {
        self.nodes.get(&id).map(|node| node.tree)
    }
}

/// The page a tree shows when it is opened: the page being read if it is in that tree,
/// else the page the tree was left on.
pub fn resting_visit<'a>(
    forest: &'a ForestProjection,
    tree: &TreeSummary,
    reading: Option<VisitId>,
) -> &'a Visit {
    let id = reading
        .filter(|&id| forest.tree_of(id) == Some(tree.id))
        .unwrap_or(tree.last_visit);
    forest.visit(id).unwrap()
}

/// The page whose icon stands for a tree: the site holding most of the tree's read pages
/// (searches left out), its newest page, or `rest` itself when `rest` is on that site.
pub fn site_icon<'a>(forest: &'a ForestProjection, root: &'a Visit, rest: &'a Visit) -> &'a Visit {
    let rest_host = crate::naming::site_key(&rest.url);
    let recency = |page: &Visit| (page.opened_at.unwrap_or(page.created_at), page.created_at);
    let mut sites = HashMap::new();
    let mut stack = vec![root.id];
    while let Some(id) = stack.pop() {
        stack.extend(forest.children(id).iter().copied());
        let page = forest.visit(id).unwrap();
        if page.state != VisitState::Opened || crate::naming::search_query(&page.url).is_some() {
            continue;
        }
        let (count, newest) = sites
            .entry(crate::naming::site_key(&page.url))
            .or_insert((0, page));
        *count += 1;
        if recency(page) > recency(newest) {
            *newest = page;
        }
    }
    match sites
        .into_iter()
        .max_by_key(|&(host, (count, newest))| (count, host == rest_host, recency(newest), host))
    {
        Some((host, _)) if host == rest_host => rest,
        Some((_, (_, newest))) => newest,
        None => root,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ulid::Ulid;
    use url::Url;

    fn visit(parent: Option<VisitId>, time: i64, state: VisitState) -> Visit {
        Visit {
            dismissed_at: None,
            branch_settled_at: None,
            later_at: None,
            id: Ulid::new().to_string().parse().unwrap(),
            parent,
            url: Url::parse("https://example.org/repeated").unwrap(),
            title: String::new(),
            created_at: time,
            opened_at: (state == VisitState::Opened).then_some(time),
            state,
            source: None,
        }
    }

    #[test]
    fn resting_page_and_icon_follow_the_tab() {
        let root = visit(None, 1, VisitState::Opened);
        let root_id = root.id;
        let mut same_site = visit(Some(root_id), 2, VisitState::Opened);
        same_site.url = Url::parse("https://www.example.org/child").unwrap();
        let same_site_id = same_site.id;
        let mut other_site = visit(Some(root_id), 3, VisitState::Opened);
        other_site.url = Url::parse("https://example.net/child").unwrap();
        let other_site_id = other_site.id;
        let outside = visit(None, 4, VisitState::Opened);
        let outside_id = outside.id;
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits: vec![root, same_site, other_site, outside],
                current: Some(outside_id),
            },
            [(root_id, other_site_id), (outside_id, outside_id)]
                .into_iter()
                .enumerate()
                .map(|(position, (root, last_visit))| TreeState {
                    last_event_at: None,
                    root: TreeId(root),
                    last_visit,
                    name: None,
                    spot: crate::browser::Spot::Tab {
                        pinned: false,
                        position: position as u32,
                    },
                })
                .collect(),
        )
        .unwrap();

        let tab = forest.tree(TreeId(root_id)).unwrap();
        let root = forest.visit(root_id).unwrap();
        let rest = resting_visit(&forest, tab, Some(outside_id));
        assert_eq!(rest.id, other_site_id);
        assert_eq!(site_icon(&forest, root, rest).id, same_site_id);
        let rest = resting_visit(&forest, tab, Some(root_id));
        assert_eq!(rest.id, root_id);
        assert_eq!(site_icon(&forest, root, rest).id, root_id);
    }

    #[test]
    fn dots_distinguish_queued_kept_and_read_pages() {
        let root = visit(None, 1, VisitState::Opened);
        let root_id = root.id;
        let queued = visit(Some(root_id), 2, VisitState::Queued);
        let queued_id = queued.id;
        let mut kept = visit(Some(root_id), 3, VisitState::Opened);
        kept.later_at = Some(7);
        let kept_id = kept.id;
        let mut settled = visit(Some(root_id), 4, VisitState::Opened);
        settled.branch_settled_at = Some(8);
        let mut hidden = visit(Some(settled.id), 5, VisitState::Opened);
        hidden.later_at = Some(6);
        let hidden_id = hidden.id;
        let mut dismissed = visit(Some(root_id), 6, VisitState::Queued);
        dismissed.dismissed_at = Some(8);
        let dismissed_id = dismissed.id;
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits: vec![root, queued, kept, settled, hidden, dismissed],
                current: Some(root_id),
            },
            vec![TreeState {
                last_event_at: None,
                root: TreeId(root_id),
                last_visit: root_id,
                name: None,
                spot: crate::browser::Spot::Tab {
                    pinned: false,
                    position: 0,
                },
            }],
        )
        .unwrap();

        assert_eq!(forest.dot(queued_id), Some(Dot::Queued { since: 2 }));
        assert_eq!(forest.dot(kept_id), Some(Dot::Kept { since: 7 }));
        for id in [root_id, hidden_id, dismissed_id] {
            assert_eq!(forest.dot(id), None);
        }
        for id in [root_id, queued_id, kept_id] {
            assert!(forest.is_drawn(id));
        }
        for id in [
            hidden_id,
            dismissed_id,
            Ulid::new().to_string().parse().unwrap(),
        ] {
            assert!(!forest.is_drawn(id));
        }
        assert!(forest.is_waiting(queued_id));
        assert!(!forest.is_waiting(kept_id));
        assert_eq!(forest.pending_descendant_count(root_id), Some(1));
        assert_eq!(forest.dot_descendant_count(root_id), Some(2));
        assert_eq!(forest.tabs()[0].dot_count, 2);
    }

    #[test]
    fn a_current_page_inside_a_settled_tree_is_a_valid_forest() {
        let root = visit(None, 1, VisitState::Opened);
        let id = root.id;
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits: vec![root],
                current: Some(id),
            },
            vec![TreeState {
                last_event_at: None,
                root: TreeId(id),
                last_visit: id,
                name: None,
                spot: crate::browser::Spot::History { settled_at: 2 },
            }],
        )
        .unwrap();
        assert_eq!(forest.current(), Some(id));
        assert_eq!(forest.tree_of(id), Some(TreeId(id)));
        assert!(forest.tabs().is_empty());
        assert_eq!(forest.history().len(), 1);
    }

    #[test]
    fn projection_keeps_the_stores_order_of_tabs_and_history() {
        let visits: Vec<_> = (0..5)
            .map(|time| visit(None, time, VisitState::Opened))
            .collect();
        let ids: Vec<_> = visits.iter().map(|v| v.id).collect();
        let states = [0, 2, 4, 3, 1]
            .into_iter()
            .map(|i| {
                let id = ids[i];
                TreeState {
                    last_event_at: None,
                    root: TreeId(id),
                    last_visit: id,
                    name: None,
                    spot: match i {
                        1 => crate::browser::Spot::History { settled_at: 10 },
                        3 => crate::browser::Spot::History { settled_at: 20 },
                        _ => crate::browser::Spot::Tab {
                            pinned: false,
                            position: i as u32,
                        },
                    },
                }
            })
            .collect();
        let f = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[1]),
            },
            states,
        )
        .unwrap();
        assert_eq!(
            f.tabs().iter().map(|t| t.id.root()).collect::<Vec<_>>(),
            vec![ids[0], ids[2], ids[4]]
        );
        assert_eq!(
            f.history().iter().map(|t| t.id.root()).collect::<Vec<_>>(),
            vec![ids[3], ids[1]]
        );
        assert_eq!(
            f.current(),
            Some(ids[1]),
            "A current page inside a settled tree remains valid"
        );
    }

    #[test]
    fn deep_chain_uses_ids_and_iterative_traversal() {
        let root = visit(None, 0, VisitState::Opened);
        let root_id = root.id;
        let mut visits = vec![root];
        for i in 1..20_000 {
            visits.push(visit(
                Some(visits.last().unwrap().id),
                i,
                VisitState::Opened,
            ));
        }
        let ids: Vec<_> = visits.iter().map(|v| v.id).collect();
        let leaf = *ids.last().unwrap();
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(leaf),
            },
            vec![TreeState {
                last_event_at: None,
                spot: crate::browser::Spot::Tab {
                    pinned: false,
                    position: 0,
                },
                root: TreeId(root_id),
                last_visit: leaf,
                name: None,
            }],
        )
        .unwrap();
        assert_eq!(forest.path(leaf), ids);
        assert_eq!(forest.descendant_count(root_id), Some(19_999));
        assert_eq!(forest.tree_of(leaf), Some(TreeId(root_id)));
        assert_eq!(forest.trees()[0].page_count, 20_000);
        assert_eq!(forest.children(root_id), &ids[1..2]);
        assert_eq!(forest.current(), Some(leaf));
    }

    #[test]
    fn roots_and_siblings_keep_creation_order_with_queued_leaves() {
        let mut visits = Vec::new();
        let mut states = Vec::new();
        for i in 0..1_000 {
            let mut root = visit(None, i, VisitState::Opened);
            root.title = format!("Tree {i}");
            let root_id = root.id;
            visits.push(root);
            let first = visit(Some(root_id), i, VisitState::Queued);
            let second = visit(Some(root_id), i, VisitState::Queued);
            visits.extend([first, second]);
            states.push(TreeState {
                last_event_at: None,
                spot: crate::browser::Spot::Tab {
                    pinned: false,
                    position: 0,
                },
                root: TreeId(root_id),
                last_visit: root_id,
                name: None,
            });
        }
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits: visits.clone(),
                current: None,
            },
            states.clone(),
        )
        .unwrap();
        assert_eq!(forest.trees().len(), 1_000);
        for (i, tree) in forest.trees().iter().enumerate() {
            assert_eq!(tree.id, states[i].root);
            assert_eq!(tree.title, format!("Tree {i}"));
            assert_eq!(tree.root_host, "example.org");
            assert_eq!(tree.page_count, 3);
            assert_eq!(tree.dot_count, 2);
            assert_eq!(tree.last_visit, tree.id.root());
            let children = [visits[i * 3 + 1].id, visits[i * 3 + 2].id];
            assert_eq!(forest.children(tree.id.root()), children);
            assert_eq!(forest.pending_descendant_count(tree.id.root()), Some(2));
            assert_eq!(forest.descendant_count(children[0]), Some(0));
            assert_ne!(children[0], children[1]);
            assert_eq!(
                forest.visit(children[0]).unwrap().url,
                forest.visit(children[1]).unwrap().url
            );
        }
    }

    #[test]
    fn malformed_forests_and_targets_are_rejected() {
        let root = visit(None, 0, VisitState::Opened);
        let child = visit(Some(root.id), 1, VisitState::Queued);
        let state = TreeState {
            last_event_at: None,
            spot: crate::browser::Spot::Tab {
                pinned: false,
                position: 0,
            },
            root: TreeId(root.id),
            last_visit: root.id,
            name: None,
        };
        let snapshot = Snapshot {
            visits: vec![root.clone(), child.clone()],
            current: Some(root.id),
        };
        assert!(ForestProjection::from_snapshot(snapshot.clone(), vec![]).is_err());
        assert!(ForestProjection::from_snapshot(
            snapshot.clone(),
            vec![state.clone(), state.clone()]
        )
        .is_err());
        assert!(ForestProjection::from_snapshot(
            snapshot,
            vec![TreeState {
                last_event_at: None,
                spot: crate::browser::Spot::Tab {
                    pinned: false,
                    position: 0
                },
                last_visit: child.id,
                ..state.clone()
            }]
        )
        .is_err());
        let mut cycle = root.clone();
        cycle.parent = Some(child.id);
        assert!(ForestProjection::from_snapshot(
            Snapshot {
                visits: vec![cycle, child],
                current: None
            },
            vec![state]
        )
        .is_err());
        assert!(ForestProjection::from_snapshot(
            Snapshot {
                visits: vec![root.clone(), root],
                current: None
            },
            vec![]
        )
        .is_err());
        assert!(ForestProjection::from_snapshot(
            Snapshot {
                visits: vec![],
                current: None
            },
            vec![]
        )
        .unwrap()
        .trees()
        .is_empty());
    }
}
