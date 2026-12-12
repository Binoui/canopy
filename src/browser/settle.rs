use std::collections::HashSet;

use anyhow::{ensure, Context, Result};
use rusqlite::{params, Transaction, TransactionBehavior};

use super::{forest_on, now_ms, Browser, Landing, SeatMark, Standing, TreeId, VisitId};
use crate::forest::ForestProjection;

#[derive(Debug)]
pub struct BranchBatch {
    heads: Vec<VisitId>,
    mark: i64,
    cleared_seats: Vec<(VisitId, SeatMark)>,
}

impl BranchBatch {
    pub fn heads(&self) -> &[VisitId] {
        &self.heads
    }
    /// Follows heads that an undone delete restored under fresh ids.
    pub fn remap(&mut self, copies: &std::collections::HashMap<VisitId, VisitId>) {
        for head in &mut self.heads {
            if let Some(copy) = copies.get(head) {
                *head = *copy;
            }
        }
        for (page, _) in &mut self.cleared_seats {
            if let Some(copy) = copies.get(page) {
                *page = *copy;
            }
        }
    }

    pub fn mark(&self) -> i64 {
        self.mark
    }
}

pub struct PutAway {
    pub batch: BranchBatch,
    pub landing: Landing,
    pub affected: HashSet<VisitId>,
    pub pages: usize,
    pub dotted: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TidyScope {
    pub tree: TreeId,
    pub here: VisitId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DormantBatch {
    pub tree: TreeId,
    pub heads: Vec<VisitId>,
    pub label: String,
}

pub fn tidy_page_count(
    forest: &ForestProjection,
    scope: TidyScope,
    playing: &HashSet<VisitId>,
) -> usize {
    visible_page_count(
        forest,
        unsettled_pages(forest, tidy_heads(forest, scope, playing)),
    )
}

fn tidy_heads<'a>(
    forest: &'a ForestProjection,
    scope: TidyScope,
    playing: &HashSet<VisitId>,
) -> impl Iterator<Item = VisitId> + 'a {
    let mut next = Vec::new();
    let mut protected = HashSet::new();
    if forest.current() == Some(scope.here)
        && forest.tree_of(scope.here) == Some(scope.tree)
        && !forest.is_settled(scope.here)
    {
        protected.extend(forest.path(scope.here));
        for &id in playing {
            if forest.tree_of(id) == Some(scope.tree) && !forest.is_settled(id) {
                protected.extend(forest.path(id));
            }
        }
        next.extend(forest.children(scope.tree.root()).iter().rev().copied());
    }

    std::iter::from_fn(move || {
        while let Some(id) = next.pop() {
            if forest.is_settled(id) {
                continue;
            }
            if !protected.contains(&id)
                && forest.dot(id).is_none()
                && forest.dot_descendant_count(id) == Some(0)
                && forest.visit(id).is_some_and(|v| v.dismissed_at.is_none())
            {
                return Some(id);
            }
            next.extend(forest.children(id).iter().rev().copied());
        }
        None
    })
}

fn unsettled_pages(
    forest: &ForestProjection,
    heads: impl IntoIterator<Item = VisitId>,
) -> impl Iterator<Item = VisitId> + '_ {
    let mut stack: Vec<_> = heads.into_iter().collect();
    std::iter::from_fn(move || {
        while let Some(id) = stack.pop() {
            if !forest.is_settled(id) {
                stack.extend_from_slice(forest.children(id));
                return Some(id);
            }
        }
        None
    })
}

fn visible_page_count(
    forest: &ForestProjection,
    pages: impl IntoIterator<Item = VisitId>,
) -> usize {
    pages
        .into_iter()
        .filter(|&id| forest.visit(id).is_some_and(|v| v.dismissed_at.is_none()))
        .count()
}

impl ForestProjection {
    /// The unshared end of the current trail. An explicit menu action may put
    /// away a whole subtree, but a quick close must leave other work reachable.
    pub fn closable_branch(&self, playing: &HashSet<VisitId>) -> Option<VisitId> {
        let here = self.current()?;
        if self.visit(here)?.parent.is_none()
            || self.is_settled(here)
            || self.standing(here) == Some(Standing::Pinned)
        {
            return None;
        }
        let in_use =
            |id| playing.contains(&id) || self.standing(id).is_some_and(Standing::in_session);
        if unsettled_pages(self, self.children(here).iter().copied()).any(in_use) {
            return None;
        }

        let mut head = here;
        while let Some(parent) = self.visit(head)?.navigation_parent() {
            let siblings = self
                .children(parent)
                .iter()
                .copied()
                .filter(|&id| id != head);
            if self.visit(parent)?.parent.is_none()
                || in_use(parent)
                || unsettled_pages(self, siblings).any(|id| self.is_drawn(id))
            {
                break;
            }
            head = parent;
        }
        Some(head)
    }
}

impl Browser {
    pub fn put_away_branches(&mut self, heads: &[VisitId]) -> Result<Option<PutAway>> {
        self.put_away_at(heads, now_ms()?)
    }

    pub(super) fn put_away_at(&mut self, heads: &[VisitId], at: i64) -> Result<Option<PutAway>> {
        self.put_away_selected(at, |_, _| Ok(heads.to_vec()))
    }

    pub fn tidy_current_tree(
        &mut self,
        scope: TidyScope,
        playing: &HashSet<VisitId>,
    ) -> Result<Option<PutAway>> {
        self.put_away_selected(now_ms()?, |_, forest| {
            Ok(tidy_heads(forest, scope, playing).collect())
        })
    }

    pub fn put_away_dormant_branches(
        &mut self,
        batch: &DormantBatch,
        playing: &HashSet<VisitId>,
    ) -> Result<Option<PutAway>> {
        self.put_away_selected(now_ms()?, |tx, forest| {
            if !forest
                .tree(batch.tree)
                .is_some_and(|tree| tree.place.is_tab())
            {
                return Ok(Vec::new());
            }
            let shown = super::history::showings_on(tx)?;
            let previous = shown.previous(forest);
            let current = forest.current();
            let root = batch.tree.root();
            Ok(batch
                .heads
                .iter()
                .copied()
                .filter(|&head| {
                    !forest.is_settled(head)
                        && forest
                            .visit(head)
                            .is_some_and(|visit| visit.parent == Some(root))
                        && !unsettled_pages(forest, [head]).any(|id| {
                            current == Some(id)
                                || previous == Some(id)
                                || playing.contains(&id)
                                || forest.is_waiting(id)
                                || forest.dot(id).is_some()
                        })
                })
                .collect())
        })
    }

    fn put_away_selected(
        &mut self,
        at: i64,
        select: impl FnOnce(&Transaction<'_>, &ForestProjection) -> Result<Vec<VisitId>>,
    ) -> Result<Option<PutAway>> {
        let mark = next_mark(self.last_branch_mark, at)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let forest = forest_on(&tx)?;
        let heads = select(&tx, &forest)?;
        let result = put_away(&tx, &forest, &heads, mark)?;
        tx.commit()?;
        if result.is_some() {
            self.last_branch_mark = mark;
        }
        Ok(result)
    }

    /// Clears each head's mark while the winning `settled` row is still this put-away: the
    /// batch's mark, in a row this database wrote (`mine`). Marks only grow here, so no other
    /// put-away of this database carries it; another device's, even a copy's under this
    /// database's former id in the same millisecond, stays.
    pub fn undo_put_away(&mut self, batch: &BranchBatch) -> Result<Vec<VisitId>> {
        let tx = self.connection.transaction()?;
        let mut restored = Vec::new();
        for &head in &batch.heads {
            if tx.execute(
                "UPDATE visits SET branch_settled_at=NULL
                 WHERE id=?1 AND branch_settled_at=?2
                   AND (SELECT mine FROM sync_ledger WHERE entity='p:'||?1 AND field='settled')",
                params![head.to_string(), batch.mark],
            )? != 0
            {
                restored.push(head);
            }
        }
        if !restored.is_empty() && !batch.cleared_seats.is_empty() {
            let after = forest_on(&tx)?;
            for &(page, mark) in &batch.cleared_seats {
                if !after.is_settled(page) {
                    tx.execute(
                        "UPDATE visits SET seat=?2, seat_at=?3
                         WHERE id=?1 AND seat IS NULL
                           AND (SELECT mine FROM sync_ledger WHERE entity='p:'||?1 AND field='seat')",
                        params![page.to_string(), mark.seat.as_str(), mark.since],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(restored)
    }
}

fn next_mark(previous: i64, at: i64) -> Result<i64> {
    // An Undo can outlive a reopen and another put-away within the same clock tick.
    Ok(at.max(previous.checked_add(1).context("Branch mark overflow.")?))
}

fn put_away(
    tx: &Transaction<'_>,
    forest: &ForestProjection,
    heads: &[VisitId],
    mark: i64,
) -> Result<Option<PutAway>> {
    let mut requested = HashSet::new();
    for &head in heads {
        let Some(visit) = forest.visit(head) else {
            continue;
        };
        ensure!(visit.parent.is_some(), "A root is settled as a tree.");
        if !forest.is_settled(head) {
            requested.insert(head);
        }
    }
    let mut heads = heads
        .iter()
        .copied()
        .filter(|head| requested.contains(head))
        .filter(|head| {
            !forest
                .path(*head)
                .into_iter()
                .any(|id| id != *head && requested.contains(&id))
        })
        .collect::<Vec<_>>();
    let mut seen = HashSet::new();
    heads.retain(|head| seen.insert(*head));
    if heads.is_empty() {
        return Ok(None);
    }

    let affected: HashSet<_> = unsettled_pages(forest, heads.iter().copied()).collect();
    let landing = forest.current().map_or(Landing::Unchanged, |id| {
        let path = forest.path(id);
        let Some(index) = path.iter().position(|id| seen.contains(id)) else {
            return Landing::Unchanged;
        };
        path[..index]
            .iter()
            .rev()
            .copied()
            .find(|ancestor| {
                forest
                    .visit(*ancestor)
                    .is_some_and(|visit| visit.parent.is_none() || visit.dismissed_at.is_none())
            })
            .map_or(Landing::Unchanged, Landing::Restore)
    });

    let mut cleared_seats = Vec::new();
    let mut affected_ordered: Vec<VisitId> = affected.iter().copied().collect();
    affected_ordered.sort_by_key(ToString::to_string);
    for id in affected_ordered {
        if let Some(seat) = forest.visit(id).and_then(|v| v.seat) {
            tx.execute(
                "UPDATE visits SET seat=NULL, seat_at=NULL WHERE id=?1 AND seat IS NOT NULL",
                [id.to_string()],
            )?;
            cleared_seats.push((id, seat));
        }
    }
    for head in &heads {
        tx.execute(
            "UPDATE visits SET branch_settled_at=?2 WHERE id=?1",
            params![head.to_string(), mark],
        )?;
    }
    let pages = visible_page_count(forest, affected.iter().copied());
    let dotted = affected
        .iter()
        .filter(|&&id| forest.dot(id).is_some())
        .count();
    Ok(Some(PutAway {
        pages,
        dotted,
        batch: BranchBatch {
            heads,
            mark,
            cleared_seats,
        },
        landing,
        affected,
    }))
}
