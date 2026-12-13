use anyhow::Result;
use rusqlite::{Connection, TransactionBehavior};

use super::{places, Browser, Pass};
use crate::browser::{current_id_on, members_sql, root_of_on};

pub(super) fn clear(connection: &Connection) -> Result<()> {
    connection.execute("DROP TABLE IF EXISTS sync_tab_handoff", [])?;
    Ok(())
}

impl Browser {
    pub(crate) fn prepare_tab_handoff(&mut self, _: &Pass) -> Result<usize> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current_root = current_id_on(&tx)?
            .map(|page| root_of_on(&tx, page))
            .transpose()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS sync_tab_handoff (
                 root_id TEXT PRIMARY KEY NOT NULL,
                 life TEXT NOT NULL,
                 position INTEGER NOT NULL,
                 pinned INTEGER NOT NULL,
                 last_visit_id TEXT NOT NULL,
                 current_id TEXT,
                 source TEXT NOT NULL,
                 bound_to TEXT NOT NULL,
                 stamp_ms INTEGER NOT NULL,
                 stamp_n INTEGER NOT NULL,
                 stamp_dev TEXT NOT NULL,
                 stamp_cut INTEGER NOT NULL
             );
             DELETE FROM sync_tab_handoff;",
        )?;
        let count = tx.execute(
            "INSERT INTO sync_tab_handoff
             SELECT t.root_id, t.life, t.position, t.pinned, t.last_visit_id,
                    CASE WHEN t.root_id = ?1 THEN session.current_id END,
                    s.device_id, s.bound_to, l.stamp_ms, l.stamp_n, l.stamp_dev, l.stamp_cut
             FROM tree_state t
             JOIN sync_state s ON s.device_id = t.holder AND s.enrolled = 1
             JOIN sync_ledger l ON l.entity = 't:' || t.life AND l.field = 'holder'
             CROSS JOIN session
             WHERE t.place = 'tab' AND l.value = json_quote(s.device_id)",
            [current_root.map(|root| root.to_string())],
        )?;
        if count == 0 {
            clear(&tx)?;
        }
        tx.commit()?;
        Ok(count)
    }

    pub(crate) fn settle_tab_handoff(&mut self, _: &Pass) -> Result<Option<(usize, usize)>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !tx
            .prepare(
                "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'sync_tab_handoff'",
            )?
            .exists([])?
            || !tx
                .prepare(
                    "SELECT 1 FROM sync_tab_handoff h JOIN sync_state s
                     ON s.enrolled = 1 AND s.device_id <> h.source",
                )?
                .exists([])?
        {
            return Ok(None);
        }
        let skipped = tx.execute(
            "DELETE FROM sync_tab_handoff AS h WHERE NOT EXISTS (
                 SELECT 1 FROM tree_state t
                 JOIN sync_ledger l ON l.entity = 't:' || t.life AND l.field = 'holder'
                 JOIN sync_state s ON s.bound_to = h.bound_to
                 WHERE t.root_id = h.root_id AND t.life = h.life AND t.holder = h.source
                   AND l.value = json_quote(h.source)
                   AND (l.stamp_ms, l.stamp_n, l.stamp_dev, l.stamp_cut) =
                       (h.stamp_ms, h.stamp_n, h.stamp_dev, h.stamp_cut)
             )",
            [],
        )?;
        let changed_rests = members_sql(
            "SELECT h.root_id, h.root_id FROM sync_tab_handoff h
             JOIN tree_state t USING (root_id) WHERE h.last_visit_id <> t.last_visit_id",
        );
        let claimed = tx.execute(
            &format!(
                "{changed_rests}, opened AS (
                     SELECT m.root_id, m.visit_id FROM members m
                     JOIN visits v ON v.id = m.visit_id WHERE v.opened_at IS NOT NULL
                 )
                 UPDATE tree_state
                 SET holder = (SELECT device_id FROM sync_state), place = 'tab',
                     position = (SELECT COALESCE(MAX(position), -1) + 1
                                 FROM tree_state WHERE place = 'tab') + h.position,
                     pinned = h.pinned, last_visit_id = COALESCE(r.visit_id, tree_state.last_visit_id)
                 FROM sync_tab_handoff h
                 LEFT JOIN opened r ON r.root_id = h.root_id AND r.visit_id = h.last_visit_id
                 WHERE tree_state.root_id = h.root_id"
            ),
            [],
        )?;
        if claimed > 0 {
            places::compact_tabs(&tx)?;
            let selected = members_sql(
                "SELECT root_id, root_id FROM sync_tab_handoff WHERE current_id IS NOT NULL",
            );
            tx.execute(
                &format!(
                    "{selected}
                     UPDATE session SET current_id = h.current_id
                     FROM sync_tab_handoff h
                     JOIN members m ON m.root_id = h.root_id AND m.visit_id = h.current_id
                     JOIN visits v ON v.id = m.visit_id AND v.opened_at IS NOT NULL"
                ),
                [],
            )?;
        }
        clear(&tx)?;
        tx.commit()?;
        Ok(Some((claimed, skipped)))
    }

    pub(crate) fn cancel_tab_handoff(&mut self, _: &Pass) -> Result<()> {
        clear(&self.connection)
    }
}

#[cfg(test)]
mod tests;
