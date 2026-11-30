use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::{
    browser::{TreeId, Visit, VisitState},
    forest::Dot,
};

use super::{column::ColumnTree, tabs::resting_visit, view, ChromeFrame};

#[derive(Clone, Copy)]
pub(super) struct Watch {
    ticket: u64,
    tree: Option<TreeId>,
}

impl Watch {
    pub(super) fn parse(message: &Value) -> Option<Self> {
        Some(Self {
            ticket: message["ticket"].as_str()?.parse().ok()?,
            tree: match message.get("tree")? {
                Value::Null => None,
                id => Some(TreeId(id.as_str()?.parse().ok()?)),
            },
        })
    }

    pub(super) fn accepts(self, previous: Option<Self>) -> bool {
        match (self.tree, previous) {
            (Some(_), previous) => previous.is_none_or(|old| self.ticket > old.ticket),
            (None, Some(old)) => self.ticket == old.ticket,
            (None, None) => false,
        }
    }

    pub(super) fn active(self) -> bool {
        self.tree.is_some()
    }

    pub(super) fn answer(
        self,
        frame: &ChromeFrame,
        revision: u64,
        start: bool,
        fullscreen: bool,
    ) -> Option<Value> {
        let tree = self.tree?;
        let card = (!fullscreen).then(|| project(frame, tree, start)).flatten();
        Some(json!({
            "ticket": self.ticket.to_string(),
            "tree": tree.root().to_string(),
            "frameRevision": revision.to_string(),
            "card": card,
        }))
    }
}

fn project(frame: &ChromeFrame, tree: TreeId, start: bool) -> Option<Value> {
    let forest = &frame.forest;
    if !start
        && [
            forest.current(),
            frame.reading.as_ref().and_then(|reading| reading.committed),
        ]
        .into_iter()
        .flatten()
        .any(|visit| forest.tree_of(visit) == Some(tree))
    {
        return None;
    }
    let tab = forest.tree(tree).filter(|tree| tree.place.is_tab())?;
    let rest = resting_visit(forest, tab, None).id;
    let column = ColumnTree::for_rest(frame, rest)?;
    let mut sites: BTreeMap<&str, (usize, &Visit)> = BTreeMap::new();
    let mut waiting = 0;
    for node in &column.nodes {
        let page = forest.visit(node.id).unwrap();
        waiting += usize::from(matches!(
            crate::forest::stored_dot(page),
            Some(Dot::Queued { .. })
        ));
        let (count, sample) = sites
            .entry(view::short_host(&page.url))
            .or_insert((0, page));
        *count += 1;
        if sample.state == VisitState::Queued && page.state == VisitState::Opened {
            *sample = page;
        }
    }
    let sites = if sites.len() > 1 {
        let mut ranked: Vec<_> = sites.into_iter().collect();
        ranked.sort_by_key(|&(name, (pages, _))| (std::cmp::Reverse(pages), name));
        Some(json!({
            "top": ranked.iter().take(4).map(|&(name, (pages, sample))| json!({
                "name": name, "url": sample.url.as_str(), "opened": sample.state == VisitState::Opened, "pages": pages,
            })).collect::<Vec<_>>(),
            "remaining": ranked.len().saturating_sub(4),
        }))
    } else {
        None
    };
    Some(json!({
        "title": tab.title,
        "waiting": waiting,
        "sites": sites,
        "column": view::column_value(frame, Some(&column)),
    }))
}
