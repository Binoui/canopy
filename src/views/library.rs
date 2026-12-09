use std::{collections::HashMap, sync::Arc};

use crate::{
    browser::{ledger::SyncDeviceInfo, DeviceId, ForestScope, Place, TreeId},
    days::{self, Civil, Transitions},
    forest::{
        find::{sites_line, Found, TreeText},
        waiting::Waiting,
        Dot, ForestProjection, TreeSummary,
    },
};

use super::{
    badge,
    sync::{device_map, device_name},
    tree_badge, Error, PageAct, PageBadge, TreeBadge, Views,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LibraryPlace {
    Shelf,
    History,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LibraryQuery {
    pub place: LibraryPlace,
    pub text: String,
    pub limit: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Library {
    pub place: LibraryPlace,
    pub sections: Vec<LibrarySection>,
    pub matched: usize,
    pub total: usize,
    pub more: bool,
    pub empty: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LibrarySection {
    pub key: String,
    pub heading: Option<String>,
    pub rows: Vec<LibraryRow>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LibraryRow {
    pub tree: TreeBadge,
    pub pages: usize,
    pub waiting: usize,
    pub sites: String,
    pub when: String,
    pub open_on: Option<String>,
    pub hit: Option<PageBadge>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Queue {
    pub tree: TreeBadge,
    pub rows: Vec<QueueRow>,
    pub below: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueueRow {
    pub page: PageBadge,
    pub kept: bool,
    pub quick: PageAct,
}

struct IndexedTree {
    tree: TreeId,
    text: TreeText,
    sites: String,
    at: Civil,
    open_on: Option<String>,
}

pub(super) struct LibraryIndex {
    pub(super) forest: ForestProjection,
    shelf: Vec<IndexedTree>,
    history: Vec<IndexedTree>,
}

impl LibraryIndex {
    fn build(
        forest: ForestProjection,
        devices: &HashMap<DeviceId, SyncDeviceInfo>,
        zone: &Transitions,
    ) -> Self {
        let shelf = forest
            .shelf()
            .into_iter()
            .map(|summary| index_tree(&forest, summary, devices, zone))
            .collect();
        let history = forest
            .history()
            .iter()
            .map(|summary| index_tree(&forest, summary, devices, zone))
            .collect();
        Self {
            forest,
            shelf,
            history,
        }
    }

    fn query(&self, query: &LibraryQuery, today: &Civil) -> Library {
        let key = query.text.trim().to_lowercase();
        let entries = match query.place {
            LibraryPlace::Shelf => &self.shelf,
            LibraryPlace::History => &self.history,
        };
        let total = entries.len();
        let mut matched = 0;
        let mut taken: Vec<(&IndexedTree, LibraryRow)> = Vec::new();
        for entry in entries {
            let Some(found) = entry.text.find(&key, entry.tree, &self.forest) else {
                continue;
            };
            matched += 1;
            if taken.len() >= query.limit {
                continue;
            }
            let summary = self
                .forest
                .tree(entry.tree)
                .expect("indexed tree exists in forest");
            let hit = match found {
                Found::Tree => None,
                Found::Page(id) => self.forest.visit(id).map(badge),
            };
            let when = match query.place {
                LibraryPlace::History => entry.at.clock(),
                LibraryPlace::Shelf => saved_when(&entry.at, today),
            };
            taken.push((
                entry,
                LibraryRow {
                    tree: tree_badge(&self.forest, summary, None),
                    pages: summary.page_count,
                    waiting: summary.dot_count,
                    sites: entry.sites.clone(),
                    when,
                    open_on: entry.open_on.clone(),
                    hit,
                },
            ));
        }
        let more = matched > taken.len();
        let sections = match query.place {
            LibraryPlace::Shelf => {
                if taken.is_empty() {
                    Vec::new()
                } else {
                    vec![LibrarySection {
                        key: "shelf".into(),
                        heading: None,
                        rows: taken.into_iter().map(|(_, row)| row).collect(),
                    }]
                }
            }
            LibraryPlace::History => {
                let mut sections: Vec<LibrarySection> = Vec::new();
                for (entry, row) in taken {
                    let date = entry.at.date();
                    if sections.last().is_some_and(|s| s.key == date) {
                        sections.last_mut().unwrap().rows.push(row);
                    } else {
                        sections.push(LibrarySection {
                            key: date,
                            heading: Some(entry.at.label(today)),
                            rows: vec![row],
                        });
                    }
                }
                sections
            }
        };
        let empty = (matched == 0).then(|| match (query.place, total == 0) {
            (LibraryPlace::Shelf, true) => "Nothing saved for later yet.".into(),
            (LibraryPlace::History, true) => "No settled trees in History yet.".into(),
            (LibraryPlace::Shelf, false) => "No saved trees match that search.".into(),
            (LibraryPlace::History, false) => "No trees in History match that search.".into(),
        });
        Library {
            place: query.place,
            sections,
            matched,
            total,
            more,
            empty,
        }
    }
}

fn index_tree(
    forest: &ForestProjection,
    summary: &TreeSummary,
    devices: &HashMap<DeviceId, SyncDeviceInfo>,
    zone: &Transitions,
) -> IndexedTree {
    let text = TreeText::new(forest, summary);
    let sites = sites_line(text.hosts(), 2);
    let (stamp, open_on) = match summary.place {
        Place::Shelf { saved_at, open_on } => (
            saved_at,
            open_on.map(|device| device_name(devices, device)),
        ),
        Place::History { settled_at } => (settled_at, None),
        _ => (0, None),
    };
    IndexedTree {
        tree: summary.id,
        text,
        sites,
        at: Civil::at(stamp, zone),
        open_on,
    }
}

pub(super) fn saved_when(at: &Civil, today: &Civil) -> String {
    match at.label(today).as_str() {
        "Today" => "Saved today".into(),
        "Yesterday" => "Saved yesterday".into(),
        _ => format!("Saved {}", at.short_date(today)),
    }
}

impl Views {
    pub(super) fn library_index(&mut self) -> Result<Arc<LibraryIndex>, Error> {
        if let Some((placed, index)) = &self.library {
            if *placed == self.placed {
                return Ok(index.clone());
            }
        }
        let forest = self.browser.forest(ForestScope::All)?;
        let devices = device_map(&self.browser)?;
        let index = Arc::new(LibraryIndex::build(forest, &devices, &self.zone));
        #[cfg(test)]
        {
            self.library_builds += 1;
        }
        self.library = Some((self.placed, index.clone()));
        Ok(index)
    }

    /// Captures the cached library index and current local day for filtering outside the driver lock.
    pub fn library(
        &mut self,
        query: LibraryQuery,
    ) -> Result<impl FnOnce() -> Library + use<>, Error> {
        self.library_at(query, days::now_ms())
    }

    pub(crate) fn library_at(
        &mut self,
        query: LibraryQuery,
        now_ms: i64,
    ) -> Result<impl FnOnce() -> Library + use<>, Error> {
        let index = self.library_index()?;
        let today = Civil::at(now_ms, &self.zone);
        Ok(move || index.query(&query, &today))
    }

    /// Waiting pages of the shown tree, in the shared order.
    pub fn queue(&mut self) -> Result<Option<Queue>, Error> {
        let Some((_, here)) = self.shown_page() else {
            return Ok(None);
        };
        let forest = self.forest()?;
        let Some(tree_id) = forest.tree_of(here) else {
            return Ok(None);
        };
        let Some(summary) = forest.tree(tree_id) else {
            return Ok(None);
        };
        let waiting = Waiting::of_at(&forest, here);
        let rows = waiting
            .pages()
            .iter()
            .map(|visit| {
                let kept = matches!(forest.dot(visit.id), Some(Dot::Kept { .. }));
                QueueRow {
                    page: badge(visit),
                    kept,
                    quick: if kept {
                        PageAct::Unkeep
                    } else {
                        PageAct::Dismiss
                    },
                }
            })
            .collect();
        Ok(Some(Queue {
            tree: tree_badge(&forest, summary, Some(here)),
            rows,
            below: waiting.below(),
        }))
    }
}
