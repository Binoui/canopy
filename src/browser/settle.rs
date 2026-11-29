use std::collections::HashSet;

use anyhow::{ensure, Context, Result};
use rusqlite::{params, Transaction, TransactionBehavior};

use super::{forest_on, now_ms, Browser, Landing, VisitId};
use crate::forest::ForestProjection;

#[derive(Debug)]
pub struct BranchBatch {
    heads: Vec<VisitId>,
    mark: i64,
}

impl BranchBatch {
    pub fn heads(&self) -> &[VisitId] {
        &self.heads
    }

    pub fn mark(&self) -> i64 {
        self.mark
    }
}

pub struct PutAway {
    pub batch: BranchBatch,
    pub landing: Landing,
    pub affected: HashSet<VisitId>,
}

impl Browser {
    pub fn put_away_branches(&mut self, heads: &[VisitId]) -> Result<Option<PutAway>> {
        self.put_away_at(heads, now_ms()?)
    }

    pub(super) fn put_away_at(&mut self, heads: &[VisitId], at: i64) -> Result<Option<PutAway>> {
        let mark = next_mark(self.last_branch_mark, at)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let forest = forest_on(&tx)?;
        let result = put_away(&tx, &forest, heads, mark)?;
        tx.commit()?;
        if result.is_some() {
            self.last_branch_mark = mark;
        }
        Ok(result)
    }

    pub fn undo_put_away(&mut self, batch: &BranchBatch) -> Result<Vec<VisitId>> {
        let tx = self.connection.transaction()?;
        let mut restored = Vec::new();
        for &head in &batch.heads {
            if tx.execute(
                "UPDATE visits SET branch_settled_at=NULL WHERE id=?1 AND branch_settled_at=?2",
                params![head.to_string(), batch.mark],
            )? != 0
            {
                restored.push(head);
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

    let mut affected = HashSet::new();
    let mut stack = heads.clone();
    while let Some(id) = stack.pop() {
        if !forest.is_settled(id) {
            affected.insert(id);
            stack.extend_from_slice(forest.children(id));
        }
    }
    let landing = forest
        .current()
        .filter(|id| affected.contains(id))
        .and_then(|id| {
            forest.path(id).into_iter().rev().find(|ancestor| {
                !affected.contains(ancestor)
                    && forest
                        .visit(*ancestor)
                        .is_some_and(|visit| visit.parent.is_none() || visit.dismissed_at.is_none())
            })
        })
        .map_or(Landing::Unchanged, Landing::Restore);

    for head in &heads {
        tx.execute(
            "UPDATE visits SET branch_settled_at=?2 WHERE id=?1",
            params![head.to_string(), mark],
        )?;
    }
    Ok(Some(PutAway {
        batch: BranchBatch { heads, mark },
        landing,
        affected,
    }))
}
