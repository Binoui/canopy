use std::collections::HashMap;

pub mod find;
pub mod waiting;

use anyhow::{bail, Context, Result};

use crate::{
    browser::{
        tab_kind, Place, Snapshot, Standing, TabKind, TreeId, TreeState, Visit, VisitId, VisitState,
    },
    naming::{disambiguate_open_tree_titles, name_tree, site_key, TreeNamingContext},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeSummary {
    pub last_event_at: Option<i64>,
    pub note: Option<String>,
    pub id: TreeId,
    pub title: String,
    pub custom_name: bool,
    pub root_host: String,
    pub page_count: usize,
    pub dot_count: usize,
    pub archived: usize,
    pub waiting: usize,
    pub last_visit: VisitId,
    pub place: Place,
}

impl TreeSummary {
    pub fn matches_note(&self, needle: &str) -> bool {
        self.note
            .as_ref()
            .is_some_and(|note| note.to_lowercase().contains(needle))
    }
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
    standing: Standing,
    pending_below: usize,
    dots_below: usize,
    opened_below: usize,
    drawn_below: usize,
}

impl Node {
    fn is_drawn(&self) -> bool {
        !self.settled
            && (self.visit.state == VisitState::Opened
                || matches!(self.dot(), Some(Dot::Queued { .. })))
    }

    fn dot(&self) -> Option<Dot> {
        if self.settled {
            return None;
        }
        stored_dot(&self.visit)
    }
}

pub(crate) fn stored_dot(visit: &Visit) -> Option<Dot> {
    if visit.branch_settled_at.is_some() {
        return None;
    }
    match Standing::of(visit) {
        Standing::Waiting => Some(Dot::Queued {
            since: visit.created_at,
        }),
        Standing::Pinned => match visit.state {
            VisitState::Queued => Some(Dot::Queued {
                since: visit.created_at,
            }),
            VisitState::Opened => visit.seat.map(|mark| Dot::Kept { since: mark.since }),
        },
        Standing::Active | Standing::Archived => None,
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
                        standing: Standing::Archived,
                        pending_below: 0,
                        dots_below: 0,
                        opened_below: 0,
                        drawn_below: 0,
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
        let mut stored_archived: HashMap<TreeId, usize> = HashMap::new();
        let mut waiting_in_tree: HashMap<TreeId, usize> = HashMap::new();
        let mut tree_visits: HashMap<TreeId, Vec<VisitId>> = HashMap::new();
        let mut tree_pinned: HashMap<TreeId, Vec<VisitId>> = HashMap::new();
        let mut stack: Vec<_> = roots.iter().rev().map(|&id| (id, TreeId(id))).collect();
        while let Some((id, tree)) = stack.pop() {
            let node = nodes.get_mut(&id).unwrap();
            node.tree = tree;
            let parent = node.visit.parent;
            let settled =
                node.visit.branch_settled_at.is_some() || parent.is_some_and(|p| nodes[&p].settled);
            let node = nodes.get_mut(&id).unwrap();
            node.settled = settled;
            node.standing = if settled {
                Standing::Archived
            } else {
                Standing::of(&node.visit)
            };
            match node.standing {
                Standing::Archived => *stored_archived.entry(tree).or_default() += 1,
                Standing::Waiting => *waiting_in_tree.entry(tree).or_default() += 1,
                Standing::Pinned => tree_pinned.entry(tree).or_default().push(id),
                Standing::Active => {}
            }
            tree_visits.entry(tree).or_default().push(id);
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
                let drawn = node.drawn_below + usize::from(node.is_drawn());
                let parent = nodes.get_mut(&parent).unwrap();
                parent.drawn_below += drawn;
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
                note,
                ..
            } = states.remove(&node.tree).context("Missing tree state.")?;
            let last = nodes.get(&last_visit).context("Missing tree target.")?;
            if last.tree != node.tree || last.visit.state != VisitState::Opened {
                bail!("Tree target must be an opened page in its tree.");
            }
            let place = spot.place();
            let mut archived = stored_archived.get(&node.tree).copied().unwrap_or(0);
            let tab_rest_promoted =
                place.is_tab() && nodes[&last_visit].standing == Standing::Archived;
            if tab_rest_promoted {
                archived -= 1;
            }
            if let Some(cur) = snapshot.current {
                if let Some(cur_node) = nodes.get(&cur) {
                    if cur_node.tree == node.tree
                        && cur_node.standing == Standing::Archived
                        && !(tab_rest_promoted && cur == last_visit)
                    {
                        archived -= 1;
                    }
                }
            }
            let waiting = waiting_in_tree.get(&node.tree).copied().unwrap_or(0);
            let custom_name = name.is_some();
            let title = name.unwrap_or_else(|| {
                let all_ids = tree_visits
                    .get(&node.tree)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let active: Vec<&Visit> = all_ids
                    .iter()
                    .filter_map(|id| {
                        let n = &nodes[id];
                        (!n.settled && n.visit.dismissed_at.is_none()).then_some(&n.visit)
                    })
                    .collect();
                let visits = if active.is_empty() {
                    all_ids.iter().map(|id| &nodes[id].visit).collect()
                } else {
                    active
                };
                let pinned: Vec<&Visit> = tree_pinned
                    .get(&node.tree)
                    .into_iter()
                    .flatten()
                    .map(|id| &nodes[id].visit)
                    .collect();
                name_tree(&TreeNamingContext {
                    root: &node.visit,
                    visits,
                    pinned,
                    last_visit: &last.visit,
                    note: note.as_deref(),
                })
            });
            trees.push(TreeSummary {
                last_event_at,
                note,
                id: node.tree,
                title,
                custom_name,
                root_host: node.visit.url.host_str().unwrap_or_default().to_owned(),
                page_count: node.descendants + 1,
                dot_count: node.dots_below + usize::from(node.dot().is_some()),
                archived,
                waiting,
                last_visit,
                place,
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
        if open > 1 {
            let entries: Vec<(String, bool)> = trees[..open]
                .iter()
                .map(|t| (t.title.clone(), t.custom_name))
                .collect();
            for (tree, next_title) in trees[..open]
                .iter_mut()
                .zip(disambiguate_open_tree_titles(&entries))
            {
                tree.title = next_title;
            }
        }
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

    pub fn standing(&self, id: VisitId) -> Option<Standing> {
        let node = self.nodes.get(&id)?;
        if node.standing == Standing::Archived && self.is_locally_active(id, node.tree) {
            Some(Standing::Active)
        } else {
            Some(node.standing)
        }
    }

    fn is_locally_active(&self, id: VisitId, tree: TreeId) -> bool {
        self.current == Some(id)
            || self
                .tree(tree)
                .is_some_and(|t| t.place.is_tab() && t.last_visit == id)
    }

    pub fn dot(&self, id: VisitId) -> Option<Dot> {
        self.nodes.get(&id).and_then(Node::dot)
    }

    /// Whether a map draws this page as opened or waiting.
    pub fn is_drawn(&self, id: VisitId) -> bool {
        self.nodes.get(&id).is_some_and(Node::is_drawn)
    }

    pub fn drawn_pages(&self, tree: TreeId) -> usize {
        self.nodes
            .get(&tree.root())
            .map_or(0, |root| root.drawn_below + usize::from(root.is_drawn()))
    }

    pub fn is_waiting(&self, id: VisitId) -> bool {
        matches!(self.dot(id), Some(Dot::Queued { .. }))
    }

    pub fn opened_descendant_count(&self, id: VisitId) -> usize {
        self.nodes.get(&id).map_or(0, |n| n.opened_below)
    }

    pub fn siblings(&self, id: VisitId) -> Vec<VisitId> {
        let Some(visit) = self.visit(id) else {
            return vec![];
        };
        let mut siblings: Vec<_> = if let Some(parent) = visit.navigation_parent() {
            self.children(parent)
                .iter()
                .copied()
                .filter(|&child| self.visit(child).is_some_and(|v| !v.branch_start))
                .collect()
        } else {
            let root = visit.parent.unwrap_or(id);
            let mut starts: Vec<_> = self
                .children(root)
                .iter()
                .copied()
                .filter(|&child| self.visit(child).is_some_and(|v| v.branch_start))
                .collect();
            if !starts.is_empty() {
                starts.push(root);
            }
            starts
        };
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

    pub fn tree_naming_context(&self, id: TreeId) -> Option<TreeNamingContext<'_>> {
        let tree = self.tree(id)?;
        let root_node = self.nodes.get(&id.root())?;
        let last_visit = &self.nodes.get(&tree.last_visit)?.visit;
        let mut all = Vec::new();
        let mut active = Vec::new();
        let mut pinned = Vec::new();
        let mut stack = vec![id.root()];
        while let Some(vid) = stack.pop() {
            let node = &self.nodes[&vid];
            all.push(&node.visit);
            if !node.settled && node.visit.dismissed_at.is_none() {
                active.push(&node.visit);
            }
            if node.standing == Standing::Pinned {
                pinned.push(&node.visit);
            }
            stack.extend(node.children.iter().rev().copied());
        }
        let visits = if active.is_empty() { all } else { active };
        Some(TreeNamingContext {
            root: &root_node.visit,
            visits,
            pinned,
            last_visit,
            note: tree.note.as_deref(),
        })
    }

    pub fn current(&self) -> Option<VisitId> {
        self.current
    }

    /// Shows `id` as the current page, for a page that is opening but has not committed.
    /// An id the forest does not hold changes nothing.
    pub fn show_current(&mut self, id: VisitId) {
        if !self.nodes.contains_key(&id) || self.current == Some(id) {
            return;
        }
        if let Some(old) = self.current {
            let old_tree = self.nodes[&old].tree;
            let old_tab_rest = self
                .tree(old_tree)
                .is_some_and(|t| t.place.is_tab() && t.last_visit == old);
            if self.nodes[&old].standing == Standing::Archived && !old_tab_rest {
                if let Some(&idx) = self.by_id.get(&old_tree) {
                    self.trees[idx].archived += 1;
                }
            }
        }
        self.current = Some(id);
        let new_tree = self.nodes[&id].tree;
        let new_tab_rest = self
            .tree(new_tree)
            .is_some_and(|t| t.place.is_tab() && t.last_visit == id);
        if self.nodes[&id].standing == Standing::Archived && !new_tab_rest {
            if let Some(&idx) = self.by_id.get(&new_tree) {
                self.trees[idx].archived -= 1;
            }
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

    pub fn session_pages(&self, tree: TreeId) -> impl Iterator<Item = (&Visit, usize)> {
        let mut stack = vec![(tree.root(), 0)];
        std::iter::from_fn(move || {
            let (id, depth) = stack.pop()?;
            let visit = self.visit(id)?;
            let mut children = self.children(id).to_vec();
            children.sort_by_key(|&child| {
                let v = self.visit(child).unwrap();
                (v.branch_start, v.created_at, child.to_string())
            });
            stack.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
            Some((visit, depth))
        })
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

    pub fn tree_waiting(&self, tree: TreeId) -> usize {
        let root = tree.root();
        self.pending_descendant_count(root).unwrap_or(0) + usize::from(self.is_waiting(root))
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

pub struct Rest<'a> {
    pub sites: Vec<&'a str>,
    pub line: RestLine,
    pub icon: VisitId,
    pub other_site: Option<VisitId>,
}

pub enum RestLine {
    Page(String),
    Site(String),
}

pub fn rest<'a>(forest: &'a ForestProjection, tree: &TreeSummary) -> Rest<'a> {
    let visit = resting_visit(forest, tree, forest.current());
    let id = visit.id;
    let root = forest.visit(tree.id.root()).unwrap();
    let host = site_key(&visit.url);
    let icons = tree_icons(forest, root, visit);
    let icon = icons.primary;
    let line = match distinct_page(visit, tree) {
        Some(name) if id != root.id => RestLine::Page(name),
        _ => RestLine::Site(host.to_owned()),
    };
    Rest {
        sites: std::iter::once(visit)
            .chain(icons.companions.into_iter().flatten())
            .map(|page| page.url.as_str())
            .collect(),
        line,
        icon: icon.id,
        other_site: (host != site_key(&icon.url)).then_some(id),
    }
}

pub(crate) fn distinct_page(visit: &Visit, tree: &TreeSummary) -> Option<String> {
    let name = crate::naming::page_name(&visit.title, &visit.url);
    let name = crate::naming::distinct_name(&name, &tree.title);
    (!name.is_empty() && name != tree.title).then_some(name)
}

/// The page whose icon stands for a tree: the site holding most of the tree's read pages
/// (searches, notes and images left out), its newest page, or `rest` itself when `rest` is
/// on that site. A tree without such a site has its first page.
pub fn site_icon<'a>(forest: &'a ForestProjection, root: &'a Visit, rest: &'a Visit) -> &'a Visit {
    tree_icons(forest, root, rest).primary
}

pub(crate) struct TreeIcons<'a> {
    pub primary: &'a Visit,
    pub companions: [Option<&'a Visit>; 2],
}

/// Collect the dominant site and up to two other sites beside the resume
/// page in one pass. Sites with pinned pages take priority among the companions.
pub(crate) fn tree_icons<'a>(
    forest: &'a ForestProjection,
    root: &'a Visit,
    rest: &'a Visit,
) -> TreeIcons<'a> {
    let rest_host = crate::naming::site_key(&rest.url);
    let recency = |page: &Visit| (page.opened_at.unwrap_or(page.created_at), page.created_at);
    let mut sites = HashMap::new();
    let mut stack = vec![root.id];
    while let Some(id) = stack.pop() {
        stack.extend(forest.children(id).iter().copied());
        let page = forest.visit(id).unwrap();
        if page.state != VisitState::Opened
            || tab_kind(&page.url) != TabKind::Web
            || crate::naming::search_query(&page.url).is_some()
        {
            continue;
        }
        let (count, newest, pinned) = sites
            .entry(crate::naming::site_key(&page.url))
            .or_insert((0, page, false));
        *count += 1;
        *pinned |= Standing::of(page) == Standing::Pinned;
        if recency(page) > recency(newest) {
            *newest = page;
        }
    }
    let primary = match sites.iter().max_by_key(|&(&host, &(count, newest, _))| {
        (count, host == rest_host, recency(newest), host)
    }) {
        Some((&host, _)) if host == rest_host => rest,
        Some((_, &(_, newest, _))) => newest,
        None => root,
    };
    sites.remove(rest_host);
    let companions = std::array::from_fn(|_| {
        let host = sites
            .iter()
            .max_by_key(|&(&host, &(count, newest, pinned))| (pinned, count, recency(newest), host))
            .map(|(&host, _)| host)?;
        sites.remove(host).map(|(_, newest, _)| newest)
    });
    TreeIcons {
        primary,
        companions,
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
            branch_start: false,
            later_at: None,
            seat: None,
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
                    note: None,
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
        assert_eq!(
            tree_icons(&forest, root, rest)
                .companions
                .map(|page| page.map(|p| p.id)),
            [Some(same_site_id), None]
        );
        let rest = resting_visit(&forest, tab, Some(root_id));
        assert_eq!(rest.id, root_id);
        assert_eq!(site_icon(&forest, root, rest).id, root_id);
    }

    #[test]
    fn companion_sites_favor_pins_and_skip_searches_notes_and_queued_pages() {
        let root = visit(None, 1, VisitState::Opened);
        let id = root.id;
        let mut visits = vec![root];
        for (i, url) in [
            "https://pin.example/",
            "https://old.example/",
            "https://recent.example/",
            "https://www.google.com/search?q=canopy",
            "https://queued.example/",
            "canopy:note/one",
            "canopy:note/two",
        ]
        .iter()
        .enumerate()
        {
            let state = if i == 4 {
                VisitState::Queued
            } else {
                VisitState::Opened
            };
            let mut page = visit(Some(id), 2 + i as i64, state);
            page.url = Url::parse(url).unwrap();
            visits.push(page);
        }
        visits[1].seat = Some(crate::browser::SeatMark {
            seat: crate::browser::Seat::Pinned,
            since: 2,
        });
        let expected = [Some(visits[1].id), Some(visits[3].id)];
        let note = visits.last().unwrap().id;
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(id),
            },
            vec![TreeState {
                root: TreeId(id),
                last_visit: id,
                spot: crate::browser::Spot::Tab {
                    pinned: false,
                    position: 0,
                },
                last_event_at: None,
                note: None,
                name: None,
            }],
        )
        .unwrap();
        let root = forest.visit(id).unwrap();
        let icons = tree_icons(&forest, root, root);
        assert_eq!(icons.companions.map(|page| page.map(|p| p.id)), expected);
        let note = forest.visit(note).unwrap();
        assert_ne!(tab_kind(&site_icon(&forest, root, note).url), TabKind::Note);
    }

    #[test]
    fn dots_distinguish_queued_kept_and_read_pages() {
        let root = visit(None, 1, VisitState::Opened);
        let root_id = root.id;
        let queued = visit(Some(root_id), 2, VisitState::Queued);
        let queued_id = queued.id;
        let mut kept = visit(Some(root_id), 3, VisitState::Opened);
        kept.seat = Some(crate::browser::SeatMark {
            seat: crate::browser::Seat::Pinned,
            since: 7,
        });
        let kept_id = kept.id;
        let mut settled = visit(Some(root_id), 4, VisitState::Opened);
        settled.branch_settled_at = Some(8);
        let mut hidden = visit(Some(settled.id), 5, VisitState::Opened);
        hidden.seat = Some(crate::browser::SeatMark {
            seat: crate::browser::Seat::Pinned,
            since: 6,
        });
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
                note: None,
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
                note: None,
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
                    note: None,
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
                note: None,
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
                note: None,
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
            note: None,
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
                note: None,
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

    #[test]
    fn standing_merges_local_foreground_and_tab_rest_and_counts_tree_summaries() {
        use crate::browser::{Seat, SeatMark};

        let tab_root = visit(None, 1, VisitState::Opened);
        let tab_root_id = tab_root.id;
        let mut active = visit(Some(tab_root_id), 2, VisitState::Opened);
        active.seat = Some(SeatMark {
            seat: Seat::Active,
            since: 20,
        });
        let active_id = active.id;
        let mut pinned_opened = visit(Some(tab_root_id), 3, VisitState::Opened);
        pinned_opened.seat = Some(SeatMark {
            seat: Seat::Pinned,
            since: 30,
        });
        let pinned_opened_id = pinned_opened.id;
        let mut pinned_queued = visit(Some(tab_root_id), 4, VisitState::Queued);
        pinned_queued.seat = Some(SeatMark {
            seat: Seat::Pinned,
            since: 40,
        });
        let pinned_queued_id = pinned_queued.id;
        let waiting = visit(Some(tab_root_id), 5, VisitState::Queued);
        let waiting_id = waiting.id;
        let mut dismissed = visit(Some(tab_root_id), 6, VisitState::Queued);
        dismissed.dismissed_at = Some(60);
        let dismissed_id = dismissed.id;
        let archived_opened = visit(Some(tab_root_id), 7, VisitState::Opened);
        let archived_opened_id = archived_opened.id;
        let mut settled_head = visit(Some(tab_root_id), 8, VisitState::Opened);
        settled_head.branch_settled_at = Some(80);
        settled_head.seat = Some(SeatMark {
            seat: Seat::Pinned,
            since: 80,
        });
        let settled_head_id = settled_head.id;
        let mut settled_child = visit(Some(settled_head_id), 9, VisitState::Queued);
        settled_child.seat = Some(SeatMark {
            seat: Seat::Pinned,
            since: 90,
        });
        let settled_child_id = settled_child.id;

        let tab2_root = visit(None, 10, VisitState::Opened);
        let tab2_root_id = tab2_root.id;
        let hist_root = visit(None, 11, VisitState::Opened);
        let hist_root_id = hist_root.id;
        let hist_waiting = visit(Some(hist_root_id), 12, VisitState::Queued);
        let hist_waiting_id = hist_waiting.id;

        let mut forest = ForestProjection::from_snapshot(
            Snapshot {
                visits: vec![
                    tab_root,
                    active,
                    pinned_opened,
                    pinned_queued,
                    waiting,
                    dismissed,
                    archived_opened,
                    settled_head,
                    settled_child,
                    tab2_root,
                    hist_root,
                    hist_waiting,
                ],
                current: Some(archived_opened_id),
            },
            vec![
                TreeState {
                    last_event_at: None,
                    note: None,
                    root: TreeId(tab_root_id),
                    last_visit: tab_root_id,
                    name: None,
                    spot: crate::browser::Spot::Tab {
                        pinned: false,
                        position: 0,
                    },
                },
                TreeState {
                    last_event_at: None,
                    note: None,
                    root: TreeId(tab2_root_id),
                    last_visit: tab2_root_id,
                    name: None,
                    spot: crate::browser::Spot::Tab {
                        pinned: false,
                        position: 1,
                    },
                },
                TreeState {
                    last_event_at: None,
                    note: None,
                    root: TreeId(hist_root_id),
                    last_visit: hist_root_id,
                    name: None,
                    spot: crate::browser::Spot::History { settled_at: 100 },
                },
            ],
        )
        .unwrap();

        assert_eq!(forest.standing(tab_root_id), Some(Standing::Active));
        assert_eq!(forest.standing(active_id), Some(Standing::Active));
        assert_eq!(forest.standing(pinned_opened_id), Some(Standing::Pinned));
        assert_eq!(forest.standing(pinned_queued_id), Some(Standing::Pinned));
        assert_eq!(forest.standing(waiting_id), Some(Standing::Waiting));
        assert_eq!(forest.standing(dismissed_id), Some(Standing::Archived));
        assert_eq!(forest.standing(archived_opened_id), Some(Standing::Active));
        assert_eq!(forest.standing(settled_head_id), Some(Standing::Archived));
        assert_eq!(forest.standing(settled_child_id), Some(Standing::Archived));
        assert_eq!(forest.standing(tab2_root_id), Some(Standing::Active));
        assert_eq!(forest.standing(hist_root_id), Some(Standing::Archived));
        assert_eq!(forest.standing(hist_waiting_id), Some(Standing::Waiting));
        assert_eq!(
            forest.standing(Ulid::new().to_string().parse().unwrap()),
            None
        );

        let verify_tree_counts = |f: &ForestProjection| {
            for tree in f.trees() {
                let mut stack = vec![tree.id.root()];
                let mut archived = 0;
                let mut waiting = 0;
                while let Some(id) = stack.pop() {
                    match f.standing(id).unwrap() {
                        Standing::Archived => archived += 1,
                        Standing::Waiting => waiting += 1,
                        Standing::Active | Standing::Pinned => {}
                    }
                    stack.extend(f.children(id).iter().copied());
                }
                assert_eq!(
                    tree.archived, archived,
                    "archived mismatch for {:?}",
                    tree.id
                );
                assert_eq!(tree.waiting, waiting, "waiting mismatch for {:?}", tree.id);
            }
        };

        assert_eq!(forest.tree(TreeId(tab_root_id)).unwrap().archived, 3);
        assert_eq!(forest.tree(TreeId(tab_root_id)).unwrap().waiting, 1);
        assert_eq!(forest.tree(TreeId(tab2_root_id)).unwrap().archived, 0);
        assert_eq!(forest.tree(TreeId(hist_root_id)).unwrap().archived, 1);
        assert_eq!(forest.tree(TreeId(hist_root_id)).unwrap().waiting, 1);
        verify_tree_counts(&forest);

        forest.show_current(hist_root_id);
        assert_eq!(
            forest.standing(archived_opened_id),
            Some(Standing::Archived)
        );
        assert_eq!(forest.standing(hist_root_id), Some(Standing::Active));
        assert_eq!(forest.tree(TreeId(tab_root_id)).unwrap().archived, 4);
        assert_eq!(forest.tree(TreeId(hist_root_id)).unwrap().archived, 0);
        verify_tree_counts(&forest);

        forest.show_current(pinned_opened_id);
        assert_eq!(forest.standing(pinned_opened_id), Some(Standing::Pinned));
        assert_eq!(forest.standing(hist_root_id), Some(Standing::Archived));
        verify_tree_counts(&forest);
    }

    #[test]
    fn forest_names_trees_from_whole_tree_and_disambiguates_open_tabs() {
        use crate::browser::Spot;
        let mut hub = visit(None, 1, VisitState::Opened);
        hub.url = Url::parse("https://news.ycombinator.com/").unwrap();
        hub.title = "Hacker News".into();

        let mut article = visit(Some(hub.id), 2, VisitState::Opened);
        article.url = Url::parse("https://blog.example.org/zero-copy-gpu").unwrap();
        article.title = "Zero-copy GPU frames in GPUI".into();

        let mut tab_a = visit(None, 3, VisitState::Opened);
        tab_a.url = Url::parse("https://docs.example.org/guide/setup").unwrap();
        tab_a.title = "Guide · Setup".into();

        let mut tab_b = visit(None, 4, VisitState::Opened);
        tab_b.url = Url::parse("https://docs.example.org/guide/reference").unwrap();
        tab_b.title = "Guide · Reference".into();

        let mut manual = visit(None, 5, VisitState::Opened);
        manual.url = Url::parse("https://docs.example.org/guide/manual").unwrap();
        manual.title = "Guide · Manual".into();

        let hub_tree = TreeId(hub.id);
        let a_tree = TreeId(tab_a.id);
        let b_tree = TreeId(tab_b.id);
        let manual_tree = TreeId(manual.id);
        let article_id = article.id;

        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits: vec![hub, article, tab_a, tab_b, manual],
                current: Some(article_id),
            },
            vec![
                TreeState {
                    root: hub_tree,
                    last_visit: article_id,
                    name: None,
                    spot: Spot::Tab {
                        pinned: false,
                        position: 0,
                    },
                    last_event_at: None,
                    note: Some("Compare GPU frame paths".into()),
                },
                TreeState {
                    root: a_tree,
                    last_visit: a_tree.root(),
                    name: None,
                    spot: Spot::Tab {
                        pinned: false,
                        position: 1,
                    },
                    last_event_at: None,
                    note: None,
                },
                TreeState {
                    root: b_tree,
                    last_visit: b_tree.root(),
                    name: None,
                    spot: Spot::Tab {
                        pinned: false,
                        position: 2,
                    },
                    last_event_at: None,
                    note: None,
                },
                TreeState {
                    root: manual_tree,
                    last_visit: manual_tree.root(),
                    name: Some("Guide · Keep me".into()),
                    spot: Spot::Tab {
                        pinned: false,
                        position: 3,
                    },
                    last_event_at: None,
                    note: None,
                },
            ],
        )
        .unwrap();

        assert_eq!(
            forest.tree(hub_tree).unwrap().title,
            "Zero-copy GPU frames in GPUI"
        );
        assert!(!forest.tree(hub_tree).unwrap().custom_name);
        assert_eq!(forest.tree(a_tree).unwrap().title, "Setup");
        assert_eq!(forest.tree(b_tree).unwrap().title, "Reference");
        assert_eq!(forest.tree(manual_tree).unwrap().title, "Guide · Keep me");
        assert!(forest.tree(manual_tree).unwrap().custom_name);

        let ctx = forest.tree_naming_context(hub_tree).unwrap();
        let suggestions =
            crate::naming::tree_name_suggestions(&ctx, None, &forest.tree(hub_tree).unwrap().title);
        assert_eq!(
            suggestions.first().map(String::as_str),
            Some("Compare GPU frame paths")
        );
    }
}
