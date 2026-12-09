use super::{BookmarkError, BookmarkId, BookmarkSelection, BookmarkSlot};
use anyhow::Result;
use rusqlite::{params, Transaction};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug)]
pub(super) struct Order {
    folders: BTreeMap<Option<String>, Vec<BookmarkId>>,
    folder_of: HashMap<BookmarkId, Option<String>>,
    position_of: HashMap<BookmarkId, i64>,
    max_position: i64,
    rows: usize,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct WritePlan {
    pub target: Option<String>,
    pub target_layout: Vec<BookmarkId>,
    pub joined: bool,
    pub refiled: usize,
    pub moving_count: usize,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Plan {
    Write(WritePlan),
    Unchanged,
    Refused(BookmarkError),
}

impl Order {
    pub(super) fn load(tx: &Transaction<'_>) -> Result<Self> {
        let mut stmt = tx.prepare(
            "SELECT id, folder, position FROM bookmarks
             ORDER BY folder IS NOT NULL, folder, position, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                BookmarkId::from_raw(r.get(0)?),
                r.get::<_, Option<String>>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut loaded = Vec::new();
        for row in rows {
            loaded.push(row?);
        }
        Ok(Self::from_rows(loaded))
    }

    pub(super) fn from_rows(
        rows: impl IntoIterator<Item = (BookmarkId, Option<String>, i64)>,
    ) -> Self {
        let mut folders: BTreeMap<Option<String>, Vec<BookmarkId>> = BTreeMap::new();
        let mut folder_of = HashMap::new();
        let mut position_of = HashMap::new();
        let mut max_position = 0i64;
        let mut count = 0usize;
        for (id, folder, position) in rows {
            folders.entry(folder.clone()).or_default().push(id);
            folder_of.insert(id, folder);
            position_of.insert(id, position);
            max_position = max_position.max(position);
            count += 1;
        }
        Self {
            folders,
            folder_of,
            position_of,
            max_position,
            rows: count,
        }
    }

    fn ids(&self, folder: &Option<String>) -> Vec<BookmarkId> {
        self.folders.get(folder).cloned().unwrap_or_default()
    }
}

pub(super) fn plan(order: &Order, what: &BookmarkSelection, to: &BookmarkSlot) -> Plan {
    let moving: Vec<BookmarkId> = match what {
        BookmarkSelection::One(id) => {
            if order.folder_of.contains_key(id) {
                vec![*id]
            } else {
                return Plan::Refused(BookmarkError::NotFound);
            }
        }
        BookmarkSelection::Folder(name) => {
            let key = Some(name.as_str().to_owned());
            let ids = order.ids(&key);
            if ids.is_empty() {
                return Plan::Refused(BookmarkError::FolderGone);
            }
            ids
        }
    };
    let moving_set: HashSet<BookmarkId> = moving.iter().copied().collect();

    let (target, remaining, insert_idx) = match to {
        BookmarkSlot::Before(anchor) | BookmarkSlot::After(anchor) => {
            if moving_set.contains(anchor) {
                return Plan::Unchanged;
            }
            let Some(target) = order.folder_of.get(anchor).cloned() else {
                return Plan::Refused(BookmarkError::Stale);
            };
            let remaining: Vec<BookmarkId> = order
                .ids(&target)
                .into_iter()
                .filter(|id| !moving_set.contains(id))
                .collect();
            let Some(pos) = remaining.iter().position(|id| id == anchor) else {
                return Plan::Refused(BookmarkError::Stale);
            };
            let idx = if matches!(to, BookmarkSlot::After(_)) {
                pos + 1
            } else {
                pos
            };
            (target, remaining, idx)
        }
        BookmarkSlot::End(folder) => {
            let target = folder.as_ref().map(|f| f.as_str().to_owned());
            let remaining: Vec<BookmarkId> = order
                .ids(&target)
                .into_iter()
                .filter(|id| !moving_set.contains(id))
                .collect();
            let idx = remaining.len();
            (target, remaining, idx)
        }
    };

    let mut target_layout = Vec::with_capacity(remaining.len() + moving.len());
    target_layout.extend_from_slice(&remaining[..insert_idx]);
    target_layout.extend_from_slice(&moving);
    target_layout.extend_from_slice(&remaining[insert_idx..]);

    let all_in_target = moving
        .iter()
        .all(|id| order.folder_of.get(id) == Some(&target));
    if all_in_target && target_layout == order.ids(&target) {
        return Plan::Unchanged;
    }

    let joined = !remaining.is_empty();
    let refiled = moving
        .iter()
        .filter(|id| order.folder_of.get(id) != Some(&target))
        .count();

    Plan::Write(WritePlan {
        target,
        target_layout,
        joined,
        refiled,
        moving_count: moving.len(),
    })
}

pub(super) fn write(tx: &Transaction<'_>, order: &Order, plan: &WritePlan) -> Result<()> {
    let mut changed = Vec::new();
    for (idx, &id) in plan.target_layout.iter().enumerate() {
        let final_pos = idx as i64;
        let old_folder = order.folder_of.get(&id);
        let old_pos = order.position_of.get(&id).copied();
        let folder_changed = old_folder != Some(&plan.target);
        if folder_changed || old_pos != Some(final_pos) {
            changed.push((id, final_pos, folder_changed));
        }
    }
    if changed.is_empty() {
        return Ok(());
    }

    // Shift every changed row past all existing positions first so non-deferred
    // UNIQUE(COALESCE(folder, ''), position) never collides during Phase 2.
    let base = order.max_position.max(order.rows as i64) + 1;
    for (offset, &(id, _, _)) in changed.iter().enumerate() {
        tx.execute(
            "UPDATE bookmarks SET position = ?2 WHERE id = ?1",
            params![id.get(), base + offset as i64],
        )?;
    }

    for &(id, final_pos, folder_changed) in &changed {
        if folder_changed {
            tx.execute(
                "UPDATE bookmarks SET folder = ?2, position = ?3 WHERE id = ?1",
                params![id.get(), plan.target.as_deref(), final_pos],
            )?;
        } else {
            tx.execute(
                "UPDATE bookmarks SET position = ?2 WHERE id = ?1",
                params![id.get(), final_pos],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::FolderName;

    fn id(n: i64) -> BookmarkId {
        BookmarkId::from_raw(n)
    }

    fn folder(name: &str) -> FolderName {
        FolderName::from_existing(name).unwrap()
    }

    #[test]
    fn reorder_within_folder_and_noop_detection() {
        let order = Order::from_rows([
            (id(1), Some("Work".into()), 0),
            (id(2), Some("Work".into()), 1),
            (id(3), Some("Work".into()), 2),
        ]);

        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::One(id(2)),
                &BookmarkSlot::Before(id(2))
            ),
            Plan::Unchanged
        );
        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::One(id(1)),
                &BookmarkSlot::Before(id(2))
            ),
            Plan::Unchanged
        );
        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::One(id(3)),
                &BookmarkSlot::End(Some(folder("Work")))
            ),
            Plan::Unchanged
        );

        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::One(id(3)),
                &BookmarkSlot::Before(id(1))
            ),
            Plan::Write(WritePlan {
                target: Some("Work".into()),
                target_layout: vec![id(3), id(1), id(2)],
                joined: true,
                refiled: 0,
                moving_count: 1,
            })
        );
        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::One(id(1)),
                &BookmarkSlot::After(id(2))
            ),
            Plan::Write(WritePlan {
                target: Some("Work".into()),
                target_layout: vec![id(2), id(1), id(3)],
                joined: true,
                refiled: 0,
                moving_count: 1,
            })
        );
    }

    #[test]
    fn cross_folder_move_rename_merge_and_unfile() {
        let order = Order::from_rows([
            (id(1), None, 0),
            (id(2), Some("A".into()), 0),
            (id(3), Some("A".into()), 5),
            (id(4), Some("B".into()), 0),
        ]);

        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::Folder(folder("A")),
                &BookmarkSlot::End(Some(folder("C")))
            ),
            Plan::Write(WritePlan {
                target: Some("C".into()),
                target_layout: vec![id(2), id(3)],
                joined: false,
                refiled: 2,
                moving_count: 2,
            })
        );
        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::Folder(folder("A")),
                &BookmarkSlot::End(Some(folder("B")))
            ),
            Plan::Write(WritePlan {
                target: Some("B".into()),
                target_layout: vec![id(4), id(2), id(3)],
                joined: true,
                refiled: 2,
                moving_count: 2,
            })
        );
        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::Folder(folder("A")),
                &BookmarkSlot::End(None)
            ),
            Plan::Write(WritePlan {
                target: None,
                target_layout: vec![id(1), id(2), id(3)],
                joined: true,
                refiled: 2,
                moving_count: 2,
            })
        );
        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::Folder(folder("A")),
                &BookmarkSlot::End(Some(folder("A")))
            ),
            Plan::Unchanged
        );
    }

    #[test]
    fn missing_selection_and_stale_anchor_are_refused() {
        let order = Order::from_rows([(id(1), Some("Work".into()), 0)]);
        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::One(id(99)),
                &BookmarkSlot::End(None)
            ),
            Plan::Refused(BookmarkError::NotFound)
        );
        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::Folder(folder("Missing")),
                &BookmarkSlot::End(None)
            ),
            Plan::Refused(BookmarkError::FolderGone)
        );
        assert_eq!(
            plan(
                &order,
                &BookmarkSelection::One(id(1)),
                &BookmarkSlot::Before(id(99))
            ),
            Plan::Refused(BookmarkError::Stale)
        );
    }
}
