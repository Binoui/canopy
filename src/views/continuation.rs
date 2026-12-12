//! A small, read-only view of unfinished trees for both start pages.
use std::{cmp::Reverse, collections::HashMap};

use crate::{
    browser::{ledger::SyncDeviceInfo, DeviceId, Visit},
    forest::{waiting::Waiting, ForestProjection, TreeSummary},
};

use super::{badge, sync::device_name, tree_badge, PageBadge, TreeBadge};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Continuation {
    pub tree: TreeBadge,
    pub device: Option<String>,
    pub when: String,
    pub note: Option<String>,
    pub resume: PageBadge,
    pub source: Option<PageBadge>,
    pub excerpt: Option<String>,
    pub related: Vec<PageBadge>,
    pub other: Vec<PageBadge>,
    pub waiting: usize,
}

pub(crate) fn continuations(
    forest: &ForestProjection,
    devices: &HashMap<DeviceId, SyncDeviceInfo>,
    now: i64,
) -> Vec<Continuation> {
    let mut candidates: Vec<_> = forest
        .tabs()
        .iter()
        .chain(forest.elsewhere())
        .filter(|t| forest.is_drawn(t.last_visit))
        .filter(|t| {
            t.note.is_some()
                || t.place.open_elsewhere().is_some()
                || t.place.pinned()
                || t.dot_count > 0
                || forest.drawn_pages(t.id) > 1
        })
        .collect();
    // Always surface the most recently read trail, even with many long-lived pinned trees.
    // Prefer deliberate work for the two remaining slots. Tab order breaks ties.
    let newest = candidates.iter().filter_map(|t| t.last_event_at).max();
    candidates.sort_by_key(|t| {
        let active = t.note.is_some() || t.dot_count > 0 || t.place.pinned();
        Reverse((t.last_event_at == newest, active, t.last_event_at))
    });
    candidates
        .into_iter()
        .take(3)
        .map(|tree| card(forest, devices, tree, now))
        .collect()
}

fn card(
    forest: &ForestProjection,
    devices: &HashMap<DeviceId, SyncDeviceInfo>,
    tree: &TreeSummary,
    now: i64,
) -> Continuation {
    let page = forest.visit(tree.last_visit).expect("opened tree target");
    let source = page.navigation_parent().and_then(|id| forest.visit(id));
    let context = |visit: &Visit| {
        let src = visit.source.as_ref()?;
        if !forest.source_parent_matches(visit.id) || src.excerpt.trim().is_empty() {
            return None;
        }
        Some(src.excerpt.trim().chars().take(200).collect::<String>())
    };
    let mut excerpt = context(page);
    let waiting = Waiting::of_at(forest, page.id);
    // Only draw links from the same fork under the displayed parent.
    let parent = source.unwrap_or(page).id;
    let (near, far): (Vec<_>, Vec<_>) = waiting
        .pages()
        .iter()
        .copied()
        .filter(|p| forest.is_waiting(p.id))
        .partition(|p| p.navigation_parent() == Some(parent));
    let related: Vec<_> = near
        .into_iter()
        .take(2)
        .map(|p| {
            if excerpt.is_none() && source.is_none() {
                excerpt = context(p);
            }
            badge(p)
        })
        .collect();
    let other = far.into_iter().take(2 - related.len()).map(badge).collect();
    Continuation {
        tree: tree_badge(forest, tree, None),
        device: tree
            .place
            .open_elsewhere()
            .map(|id| device_name(devices, id)),
        when: crate::days::ago(tree.last_event_at.unwrap_or(page.created_at), now),
        note: tree.note.clone(),
        resume: badge(page),
        source: source.map(badge),
        excerpt,
        related,
        other,
        waiting: forest.tree_waiting(tree.id),
    }
}
