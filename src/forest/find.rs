use std::{collections::BTreeMap, sync::OnceLock};

use crate::{
    browser::{tab_kind, TabKind, TreeId, VisitId},
    forest::{ForestProjection, TreeSummary},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Found {
    Tree,
    Page(VisitId),
}

#[derive(Debug)]
pub struct TreeText {
    title: String,
    hosts: Vec<String>,
    pages: OnceLock<Vec<(VisitId, String)>>,
}

impl TreeText {
    pub fn new(forest: &ForestProjection, tree: &TreeSummary) -> Self {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut stack = vec![tree.id.root()];
        while let Some(id) = stack.pop() {
            let url = &forest.visit(id).unwrap().url;
            if tab_kind(url) == TabKind::Web {
                let host = url.host_str().unwrap_or(url.scheme()).to_lowercase();
                *counts.entry(host).or_default() += 1;
            }
            stack.extend(forest.children(id).iter().rev());
        }
        let mut pairs: Vec<(String, usize)> = counts.into_iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Self {
            title: match &tree.note {
                Some(note) => format!("{}\n{note}", tree.title).to_lowercase(),
                None => tree.title.to_lowercase(),
            },
            hosts: pairs.into_iter().map(|(host, _)| host).collect(),
            pages: OnceLock::new(),
        }
    }

    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    pub fn admits(&self, key: &str) -> bool {
        key.is_empty() || self.title.contains(key) || self.hosts.iter().any(|h| h.contains(key))
    }

    pub fn page_hit(&self, key: &str, tree: TreeId, forest: &ForestProjection) -> Option<VisitId> {
        if key.is_empty() {
            return None;
        }
        let pages = self.pages.get_or_init(|| {
            let mut out = Vec::new();
            let mut stack = vec![tree.root()];
            while let Some(id) = stack.pop() {
                let title = forest.visit(id).unwrap().title.to_lowercase();
                out.push((id, title));
                stack.extend(forest.children(id).iter().rev());
            }
            out
        });
        pages
            .iter()
            .find(|(_, title)| title.contains(key))
            .map(|&(id, _)| id)
    }

    pub fn find(&self, key: &str, tree: TreeId, forest: &ForestProjection) -> Option<Found> {
        if self.admits(key) {
            return Some(Found::Tree);
        }
        self.page_hit(key, tree, forest).map(Found::Page)
    }
}

pub fn sites_line(hosts: &[String], max: usize) -> String {
    let mut line = hosts
        .iter()
        .take(max)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if hosts.len() > max {
        line.push_str(&format!(" +{}", hosts.len() - max));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Snapshot, Spot, TreeState, Visit, VisitState};
    use ulid::Ulid;
    use url::Url;

    fn visit(parent: Option<VisitId>, time: i64, url: &str, title: &str) -> Visit {
        Visit {
            dismissed_at: None,
            branch_settled_at: None,
            branch_start: false,
            later_at: None,
            seat: None,
            id: Ulid::new().to_string().parse().unwrap(),
            parent,
            url: Url::parse(url).unwrap(),
            title: title.into(),
            created_at: time,
            opened_at: Some(time),
            state: VisitState::Opened,
            source: None,
        }
    }

    #[test]
    fn find_matches_empty_title_host_and_deep_page_in_preorder() {
        let root = visit(None, 1, "https://docs.rs/canopy", "Canopy Reference");
        let root_id = root.id;
        let a = visit(
            Some(root_id),
            2,
            "https://b.org/one",
            "Overview of Borrow Checker",
        );
        let a_id = a.id;
        let deep = visit(Some(a_id), 3, "https://b.org/two", "Lifetimes Deep Dive");
        let deep_id = deep.id;
        let b = visit(Some(root_id), 4, "https://c.net/page", "Lifetimes Summary");
        let c = visit(Some(root_id), 5, "https://a.com/index", "Index");
        let note = visit(Some(root_id), 6, "canopy:note/one", "Reading list");
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits: vec![root, a, deep, b, c, note],
                current: Some(root_id),
            },
            vec![TreeState {
                last_event_at: None,
                note: None,
                root: TreeId(root_id),
                last_visit: root_id,
                name: Some("Rust Notes".into()),
                spot: Spot::Tab {
                    pinned: false,
                    position: 0,
                },
            }],
        )
        .unwrap();
        let tree = forest.tree(TreeId(root_id)).unwrap();
        let text = TreeText::new(&forest, tree);

        assert_eq!(text.hosts(), &["b.org", "a.com", "c.net", "docs.rs"]);
        assert_eq!(sites_line(text.hosts(), 2), "b.org, a.com +2");
        assert_eq!(sites_line(text.hosts(), 4), "b.org, a.com, c.net, docs.rs");
        assert_eq!(sites_line(&[], 2), "");

        assert_eq!(text.find("", tree.id, &forest), Some(Found::Tree));
        assert_eq!(text.find("rust", tree.id, &forest), Some(Found::Tree));
        assert_eq!(text.find("c.net", tree.id, &forest), Some(Found::Tree));
        assert_eq!(
            text.find("lifetimes", tree.id, &forest),
            Some(Found::Page(deep_id))
        );
        assert_eq!(text.find("nonexistent", tree.id, &forest), None);
    }
}
