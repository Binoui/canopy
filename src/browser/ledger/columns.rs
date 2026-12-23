use super::{Field, Rule, MAX_SYNC_CAPTURE_BYTES};

pub(crate) const CURRENT_SCHEMA_VERSION: u32 = 24;

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) enum Class {
    /// The entity key column (`visits.id`, `tree_state.life`, `visit_events.uid`,
    /// `bookmarks.url`, `declined_suggestions.key`).
    Key,
    /// Travels as this field. Several columns can make one field, captured together as one JSON
    /// value.
    Synced(Field),
    /// Projected from synced fields by this device; never captured.
    Derived(&'static str),
    /// Stays on this device.
    Local(&'static str),
}

pub(crate) struct Column {
    pub table: &'static str,
    pub column: &'static str,
    pub class: Class,
}

const fn c(table: &'static str, column: &'static str, class: Class) -> Column {
    Column {
        table,
        column,
        class,
    }
}

use Class::*;

pub(crate) const COLUMNS: &[Column] = &[
    // visits: one row per page
    c("visits", "id", Key),
    c("visits", "parent_id", Synced(Field::Parent)),
    c(
        "visits",
        "branch_start",
        Local("independent paths in the desktop sidebar"),
    ),
    c("visits", "url", Synced(Field::Url)),
    c("visits", "title", Synced(Field::Title)),
    c("visits", "created_at", Synced(Field::Born)),
    c("visits", "opened_at", Synced(Field::Opened)),
    c("visits", "later_at", Synced(Field::Later)),
    c("visits", "seat", Synced(Field::Seat)),
    c("visits", "seat_at", Synced(Field::Seat)),
    c("visits", "dismissed_at", Synced(Field::Dismissed)),
    c("visits", "branch_settled_at", Synced(Field::Settled)),
    c(
        "visits",
        "scroll_y",
        Local("pixels of this screen; Continue here opens at the top in M2"),
    ),
    // origins: how a page was reached, one row per page
    c("origins", "visit_id", Key),
    c("origins", "source_page_url", Synced(Field::Origin)),
    c("origins", "source_citation_url", Synced(Field::Origin)),
    c("origins", "source_link_text", Synced(Field::Origin)),
    c("origins", "source_excerpt", Synced(Field::Origin)),
    // tree_state: shared records keyed by life, local view and order beside them
    c("tree_state", "life", Key),
    c(
        "tree_state",
        "root_id",
        Derived("the page whose parent is Root(life); the caller's TreeId"),
    ),
    c("tree_state", "name", Synced(Field::Name)),
    c("tree_state", "note", Synced(Field::Note)),
    c("tree_state", "holder", Synced(Field::Holder)),
    c("tree_state", "library", Synced(Field::Library)),
    c("tree_state", "library_at", Synced(Field::Library)),
    c("tree_state", "shelf_key", Synced(Field::Library)),
    c(
        "tree_state",
        "place",
        Derived("holder and library seen from this device"),
    ),
    c(
        "tree_state",
        "position",
        Local("each device orders its own tabs; shelf rank is derived"),
    ),
    c("tree_state", "pinned", Local("pins are per device")),
    c(
        "tree_state",
        "last_visit_id",
        Local("where this device rests; Continue here derives it"),
    ),
    // visit_events: the arrival log is history, shared
    c("visit_events", "uid", Key),
    c(
        "visit_events",
        "id",
        Local("local order of this device's own arrivals"),
    ),
    c("visit_events", "device", Synced(Field::Arrival)),
    c("visit_events", "visit_id", Synced(Field::Arrival)),
    c("visit_events", "from_visit_id", Synced(Field::Arrival)),
    c("visit_events", "kind", Synced(Field::Arrival)),
    c("visit_events", "at", Synced(Field::Arrival)),
    // bookmarks: keyed by URL
    c("bookmarks", "url", Key),
    c("bookmarks", "title", Synced(Field::Bookmark)),
    c("bookmarks", "folder", Synced(Field::Bookmark)),
    c("bookmarks", "order_key", Synced(Field::Bookmark)),
    c("bookmarks", "added_at", Synced(Field::Bookmark)),
    c("bookmarks", "id", Local("autoincrement row id")),
    c(
        "bookmarks",
        "position",
        Local("dense per folder; derived from the synced order key"),
    ),
    // declined suggestions: text keys that already embed global ids
    c("declined_suggestions", "key", Key),
    // captures: keyed by uid
    c("captures", "uid", Key),
    c("captures", "id", Local("autoincrement row id")),
    c("captures", "visit_id", Synced(Field::Capture)),
    c("captures", "document_url", Synced(Field::Capture)),
    c("captures", "citation_url", Synced(Field::Capture)),
    c("captures", "title", Synced(Field::Capture)),
    c("captures", "body", Synced(Field::Capture)),
    c("captures", "captured_at", Synced(Field::Capture)),
    c("captures", "kind", Synced(Field::Capture)),
    c("captures", "source_page_url", Synced(Field::Capture)),
    c("captures", "source_citation_url", Synced(Field::Capture)),
    c("captures", "source_link_text", Synced(Field::Capture)),
    c("captures", "source_excerpt", Synced(Field::Capture)),
    // device-only tables, whole
    c(
        "session",
        "*",
        Local("foreground page, theme, help flags, capture switch"),
    ),
    c(
        "offline_sessions",
        "*",
        Local("image cache preferences for this device"),
    ),
    c("captures_fts", "*", Local("index of captures")),
    c(
        "image_settings",
        "*",
        Local("image sync and download preferences"),
    ),
    c(
        "image_files",
        "*",
        Local("image ownership, requests, and offline pins"),
    ),
    c(
        "image_transfers",
        "*",
        Local("image cache and transfer queue"),
    ),
    c("downloads", "*", Local("absolute paths on this disk")),
    c(
        "imported_pages",
        "*",
        Local("this machine's Chrome history"),
    ),
    c("site_page_scale", "*", Local("zoom depends on the screen")),
    c(
        "note_history",
        "*",
        Local("local recovery copies of edited notes"),
    ),
    c("workspace_local", "*", Local("session import receipt")),
    c("sync_state", "*", Local("sync bookkeeping")),
    c("sync_ledger", "*", Local("sync bookkeeping")),
    c("sync_outbox", "*", Local("sync bookkeeping")),
    c("sync_cursors", "*", Local("sync bookkeeping")),
    c(
        "sync_revoke",
        "*",
        Local("ids signed out here the server has not confirmed"),
    ),
    c(
        "sync_former",
        "*",
        Local("ids this database used before a rebind"),
    ),
    c(
        "sync_devices",
        "*",
        Local("projection of device rows and the server's listing"),
    ),
    c(
        "sync_held",
        "*",
        Local("this device's rows of pages waiting in the ledger"),
    ),
];

/// Writes that do not come from one column changing.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Coupling {
    ReadClearsDismissed,
    DeleteTombstone,
    TreeBirth,
    Claim,
    Release,
}

#[allow(dead_code)]
impl Coupling {
    pub(crate) const ALL: &[Coupling] = &[
        Self::ReadClearsDismissed,
        Self::DeleteTombstone,
        Self::TreeBirth,
        Self::Claim,
        Self::Release,
    ];
}

const fn column_since_version(table: &str, column: &str) -> u32 {
    match (table.as_bytes(), column.as_bytes()) {
        (b"visits", b"seat" | b"seat_at") => 20,
        (b"visits", b"branch_start") => 22,
        (b"tree_state", b"note") => 23,
        (b"bookmarks", b"order_key") => 21,
        (b"captures", _) => 21,
        _ => 19,
    }
}

/// SQL expression encoding a synced field from a row alias (e.g. `NEW` in triggers, or a table
/// alias in migration seeding). `arrival_device_expr` controls how `Field::Arrival` encodes its
/// device: `COALESCE(NEW.device, device_id)` in capture triggers, `NULL` for legacy arrivals.
pub(crate) fn codec_expr_for_version(
    field: Field,
    alias: &str,
    arrival_device_expr: &str,
    schema_version: u32,
) -> String {
    match field {
        Field::Born => format!("json_object('created_at', {alias}.created_at)"),
        Field::Gone => "'true'".to_owned(),
        Field::Parent => format!("json_array('child', {alias}.parent_id)"),
        Field::Url => format!("json_quote({alias}.url)"),
        Field::Title => format!("json_quote({alias}.title)"),
        Field::Opened => format!("json_quote({alias}.opened_at)"),
        Field::Later => format!("json_quote({alias}.later_at)"),
        Field::Seat => format!(
            "CASE WHEN {alias}.seat IS NOT NULL AND {alias}.seat_at IS NOT NULL \
             THEN json_array({alias}.seat, {alias}.seat_at) ELSE 'null' END"
        ),
        Field::Dismissed => format!("json_quote({alias}.dismissed_at)"),
        Field::Settled => format!("json_quote({alias}.branch_settled_at)"),
        Field::Origin => format!(
            "json_object('source_citation_url', {alias}.source_citation_url, \
             'source_excerpt', {alias}.source_excerpt, \
             'source_link_text', {alias}.source_link_text, \
             'source_page_url', {alias}.source_page_url)"
        ),
        Field::Note => format!("json_quote({alias}.note)"),
        Field::Name => format!("json_quote({alias}.name)"),
        Field::Holder => "json_quote(device_id)".to_owned(),
        Field::Released => format!(
            "(SELECT json_array(stamp_ms, stamp_n, stamp_dev) FROM sync_ledger \
             WHERE entity = 't:' || {alias}.life AND field = 'holder')"
        ),
        Field::Library => format!(
            "CASE {alias}.library \
             WHEN 'ordinary' THEN json_array('ordinary') \
             WHEN 'saved' THEN json_array('saved', {alias}.shelf_key, {alias}.library_at) \
             ELSE json_array('settled', {alias}.library_at) END"
        ),
        Field::Arrival => format!(
            "json_object('at', {alias}.at, 'device', {arrival_device_expr}, \
             'from', {alias}.from_visit_id, 'kind', {alias}.kind, 'page', {alias}.visit_id)"
        ),
        Field::Bookmark => {
            if schema_version >= 21 {
                format!(
                    "json_object('added_at', {alias}.added_at, 'folder', {alias}.folder, \
                     'key', {alias}.order_key, 'title', {alias}.title)"
                )
            } else {
                format!(
                    "json_object('added_at', {alias}.added_at, 'folder', {alias}.folder, \
                     'key', '', 'title', {alias}.title)"
                )
            }
        }
        Field::Declined => "'true'".to_owned(),
        Field::Capture => format!(
            "json_object('body', {alias}.body, 'captured_at', {alias}.captured_at, \
             'citation_url', {alias}.citation_url, 'document_url', {alias}.document_url, \
             'kind', {alias}.kind, 'source_citation_url', {alias}.source_citation_url, \
             'source_excerpt', {alias}.source_excerpt, 'source_link_text', {alias}.source_link_text, \
             'source_page_url', {alias}.source_page_url, 'title', {alias}.title, \
             'visit', {alias}.visit_id)"
        ),
        Field::Device | Field::Retired | Field::Workspace | Field::Sealed => {
            unreachable!("device metadata, retirement, and sealed rows are written from Rust, not SQL triggers")
        }
    }
}

pub(crate) fn codec_expr_for(field: Field, alias: &str, arrival_device_expr: &str) -> String {
    codec_expr_for_version(field, alias, arrival_device_expr, CURRENT_SCHEMA_VERSION)
}

fn codec_expr_for_trigger(field: Field, schema_version: u32) -> String {
    codec_expr_for_version(
        field,
        "NEW",
        "COALESCE(NEW.device, device_id)",
        schema_version,
    )
}

fn entity_expr(table: &str, alias: &str) -> String {
    let key = COLUMNS
        .iter()
        .find(|col| col.table == table && matches!(col.class, Class::Key))
        .unwrap_or_else(|| panic!("table {table} has no Key column in COLUMNS"))
        .column;
    let prefix = match table {
        "visits" | "origins" => "p:",
        "tree_state" => "t:",
        "visit_events" => "e:",
        "bookmarks" => "b:",
        "declined_suggestions" => "d:",
        "captures" => "c:",
        _ => panic!("table {table} has no entity prefix"),
    };
    format!("'{prefix}' || {alias}.{key}")
}

fn hlc_step_sql(steps: usize) -> String {
    debug_assert!(steps >= 1);
    let wall = "CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)";
    let reset = steps - 1;
    format!(
        "UPDATE sync_state SET \
         hlc_n = CASE WHEN MAX(hlc_ms, {wall}) = hlc_ms THEN hlc_n + {steps} ELSE {reset} END, \
         hlc_ms = MAX(hlc_ms, {wall}) \
         WHERE singleton = 1;"
    )
}

fn upsert_one_sql(entity: &str, field: Field, value_expr: &str) -> String {
    format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine) \
         SELECT {entity}, '{name}', {value_expr}, hlc_ms, hlc_n, device_id, 0, 0, 1 \
         FROM sync_state WHERE singleton = 1 \
         ON CONFLICT(entity, field) DO UPDATE SET \
           value = excluded.value, stamp_ms = excluded.stamp_ms, stamp_n = excluded.stamp_n, \
           stamp_dev = excluded.stamp_dev, stamp_cut = 0, out_seq = 0, mine = 1;",
        name = field.name(),
    )
}

fn upsert_many_sql(rows: &[(String, Field, String)]) -> String {
    let n = rows.len();
    let selects = rows
        .iter()
        .enumerate()
        .map(|(idx, (entity, field, value_expr))| {
            let off = n - 1 - idx;
            let name = field.name();
            if idx == 0 {
                format!(
                    "SELECT {entity} AS entity, '{name}' AS field, {value_expr} AS val, {off} AS off"
                )
            } else {
                format!("UNION ALL SELECT {entity}, '{name}', {value_expr}, {off}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine) \
         SELECT f.entity, f.field, f.val, s.hlc_ms, s.hlc_n - f.off, s.device_id, 0, 0, 1 \
         FROM sync_state s, ({selects}) f \
         WHERE s.singleton = 1 \
         ON CONFLICT(entity, field) DO UPDATE SET \
           value = excluded.value, stamp_ms = excluded.stamp_ms, stamp_n = excluded.stamp_n, \
           stamp_dev = excluded.stamp_dev, stamp_cut = 0, out_seq = 0, mine = 1;"
    )
}

/// Generates every `CREATE TRIGGER sync_capture_*` SQL statement for `schema_version`
/// from `COLUMNS` and `Coupling`.
#[allow(dead_code)]
pub(crate) fn capture_triggers_for_version(schema_version: u32) -> Vec<String> {
    let mut triggers = Vec::new();
    let mut groups: Vec<(&'static str, Field, Vec<&'static str>)> = Vec::new();
    for col in COLUMNS {
        let Class::Synced(field) = col.class else {
            continue;
        };
        if field.since_version() > schema_version
            || column_since_version(col.table, col.column) > schema_version
        {
            continue;
        }
        if let Some((_, _, cols)) = groups
            .iter_mut()
            .find(|(t, f, _)| *t == col.table && *f == field)
        {
            cols.push(col.column);
        } else {
            groups.push((col.table, field, vec![col.column]));
        }
    }

    for (table, field, cols) in &groups {
        if field.rule() == Rule::Once || *field == Field::Holder || *field == Field::Capture {
            continue;
        }
        let col_list = cols.join(", ");
        let changed = cols
            .iter()
            .map(|col| format!("NEW.{col} IS NOT OLD.{col}"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let extra = if *table == "visits" && *field == Field::Parent {
            " AND NEW.parent_id IS NOT NULL"
        } else {
            ""
        };
        let entity = entity_expr(table, "NEW");
        let val = codec_expr_for_trigger(*field, schema_version);
        triggers.push(format!(
            "CREATE TRIGGER sync_capture_{table}_{name} AFTER UPDATE OF {col_list} ON {table} \
             WHEN ({changed}){extra} AND (SELECT applying FROM sync_state) = 0 \
             BEGIN \
               {step} \
               {upsert} \
             END;",
            name = field.name(),
            step = hlc_step_sql(1),
            upsert = upsert_one_sql(&entity, *field, &val),
        ));
    }

    let visit_insert_fields: Vec<(String, Field, String)> = groups
        .iter()
        .filter(|(t, f, _)| *t == "visits" && *f != Field::Parent)
        .map(|(_, f, _)| {
            (
                entity_expr("visits", "NEW"),
                *f,
                codec_expr_for_trigger(*f, schema_version),
            )
        })
        .collect();
    triggers.push(format!(
        "CREATE TRIGGER sync_capture_visits_insert AFTER INSERT ON visits \
         WHEN (SELECT applying FROM sync_state) = 0 \
         BEGIN \
           {step} \
           {upsert} \
         END;",
        step = hlc_step_sql(visit_insert_fields.len()),
        upsert = upsert_many_sql(&visit_insert_fields),
    ));
    triggers.push(format!(
        "CREATE TRIGGER sync_capture_visits_insert_parent AFTER INSERT ON visits \
         WHEN NEW.parent_id IS NOT NULL AND (SELECT applying FROM sync_state) = 0 \
         BEGIN \
           {step} \
           {upsert} \
         END;",
        step = hlc_step_sql(1),
        upsert = upsert_one_sql(
            &entity_expr("visits", "NEW"),
            Field::Parent,
            &codec_expr_for_trigger(Field::Parent, schema_version)
        ),
    ));

    triggers.push(format!(
        "CREATE TRIGGER sync_capture_origins_insert AFTER INSERT ON origins \
         WHEN (SELECT applying FROM sync_state) = 0 \
         BEGIN \
           {step} \
           {upsert} \
         END;",
        step = hlc_step_sql(1),
        upsert = upsert_one_sql(
            &entity_expr("origins", "NEW"),
            Field::Origin,
            &codec_expr_for_trigger(Field::Origin, schema_version)
        ),
    ));

    triggers.push(format!(
        "CREATE TRIGGER sync_capture_visit_events_insert AFTER INSERT ON visit_events \
         WHEN (SELECT applying FROM sync_state) = 0 \
         BEGIN \
           {step} \
           {upsert} \
         END;",
        step = hlc_step_sql(1),
        upsert = upsert_one_sql(
            &entity_expr("visit_events", "NEW"),
            Field::Arrival,
            &codec_expr_for_trigger(Field::Arrival, schema_version)
        ),
    ));

    triggers.push(format!(
        "CREATE TRIGGER sync_capture_bookmarks_insert AFTER INSERT ON bookmarks \
         WHEN (SELECT applying FROM sync_state) = 0 \
         BEGIN \
           {step} \
           {upsert} \
         END;",
        step = hlc_step_sql(1),
        upsert = upsert_one_sql(
            &entity_expr("bookmarks", "NEW"),
            Field::Bookmark,
            &codec_expr_for_trigger(Field::Bookmark, schema_version)
        ),
    ));
    triggers.push(format!(
        "CREATE TRIGGER sync_capture_bookmarks_delete AFTER DELETE ON bookmarks \
         WHEN (SELECT applying FROM sync_state) = 0 \
         BEGIN \
           {step} \
           {upsert} \
         END;",
        step = hlc_step_sql(1),
        upsert = upsert_one_sql(&entity_expr("bookmarks", "OLD"), Field::Bookmark, "'null'"),
    ));

    triggers.push(format!(
        "CREATE TRIGGER sync_capture_declined_insert AFTER INSERT ON declined_suggestions \
         WHEN (SELECT applying FROM sync_state) = 0 \
         BEGIN \
           {step} \
           {upsert} \
         END;",
        step = hlc_step_sql(1),
        upsert = upsert_one_sql(
            &entity_expr("declined_suggestions", "NEW"),
            Field::Declined,
            "'true'"
        ),
    ));
    triggers.push(format!(
        "CREATE TRIGGER sync_capture_declined_delete AFTER DELETE ON declined_suggestions \
         WHEN (SELECT applying FROM sync_state) = 0 \
         BEGIN \
           {step} \
           {upsert} \
         END;",
        step = hlc_step_sql(1),
        upsert = upsert_one_sql(
            &entity_expr("declined_suggestions", "OLD"),
            Field::Declined,
            "'false'"
        ),
    ));

    if schema_version >= Field::Capture.since_version() {
        let val = codec_expr_for_trigger(Field::Capture, schema_version);
        triggers.push(format!(
            "CREATE TRIGGER sync_capture_captures_insert AFTER INSERT ON captures \
             WHEN (SELECT applying FROM sync_state) = 0 \
              AND length(CAST({val} AS BLOB)) <= {MAX_SYNC_CAPTURE_BYTES} \
             BEGIN \
               {step} \
               {upsert} \
             END;",
            step = hlc_step_sql(1),
            upsert = upsert_one_sql(&entity_expr("captures", "NEW"), Field::Capture, &val),
        ));
    }

    for &coupling in Coupling::ALL {
        match coupling {
            Coupling::ReadClearsDismissed => {
                triggers.push(format!(
                    "CREATE TRIGGER sync_capture_visits_read_clears_dismissed \
                     AFTER UPDATE OF opened_at ON visits \
                     WHEN OLD.opened_at IS NULL AND NEW.opened_at IS NOT NULL \
                      AND (SELECT applying FROM sync_state) = 0 \
                     BEGIN \
                       {step} \
                       {upsert} \
                     END;",
                    step = hlc_step_sql(1),
                    upsert =
                        upsert_one_sql(&entity_expr("visits", "NEW"), Field::Dismissed, "'null'"),
                ));
            }
            Coupling::DeleteTombstone => {
                triggers.push(format!(
                    "CREATE TRIGGER sync_capture_visits_delete AFTER DELETE ON visits \
                     WHEN (SELECT applying FROM sync_state) = 0 \
                     BEGIN \
                       {step} \
                       {upsert} \
                     END;",
                    step = hlc_step_sql(1),
                    upsert = upsert_one_sql(&entity_expr("visits", "OLD"), Field::Gone, "'true'"),
                ));
            }
            Coupling::TreeBirth => {
                let rows = vec![
                    (
                        "'p:' || NEW.root_id".to_owned(),
                        Field::Parent,
                        "json_array('root', NEW.life)".to_owned(),
                    ),
                    (
                        entity_expr("tree_state", "NEW"),
                        Field::Name,
                        codec_expr_for_trigger(Field::Name, schema_version),
                    ),
                    (
                        entity_expr("tree_state", "NEW"),
                        Field::Library,
                        codec_expr_for_trigger(Field::Library, schema_version),
                    ),
                ];
                triggers.push(format!(
                    "CREATE TRIGGER sync_capture_tree_insert AFTER INSERT ON tree_state \
                     WHEN (SELECT applying FROM sync_state) = 0 \
                     BEGIN \
                       {step} \
                       {upsert} \
                     END;",
                    step = hlc_step_sql(rows.len()),
                    upsert = upsert_many_sql(&rows),
                ));
                triggers.push(format!(
                    "CREATE TRIGGER sync_capture_tree_insert_claim AFTER INSERT ON tree_state \
                     WHEN NEW.holder IS (SELECT device_id FROM sync_state) \
                      AND (SELECT applying FROM sync_state) = 0 \
                     BEGIN \
                       {step} \
                       {upsert} \
                     END;",
                    step = hlc_step_sql(1),
                    upsert = upsert_one_sql(
                        &entity_expr("tree_state", "NEW"),
                        Field::Holder,
                        &codec_expr_for_trigger(Field::Holder, schema_version),
                    ),
                ));
            }
            Coupling::Claim => {
                triggers.push(format!(
                    "CREATE TRIGGER sync_capture_tree_claim AFTER UPDATE OF holder ON tree_state \
                     WHEN NEW.holder IS (SELECT device_id FROM sync_state) \
                      AND OLD.holder IS NOT NEW.holder \
                      AND (SELECT applying FROM sync_state) = 0 \
                     BEGIN \
                       {step} \
                       {upsert} \
                     END;",
                    step = hlc_step_sql(1),
                    upsert = upsert_one_sql(
                        &entity_expr("tree_state", "NEW"),
                        Field::Holder,
                        &codec_expr_for_trigger(Field::Holder, schema_version),
                    ),
                ));
            }
            Coupling::Release => {
                triggers.push(format!(
                    "CREATE TRIGGER sync_capture_tree_release AFTER UPDATE OF holder ON tree_state \
                     WHEN OLD.holder IS (SELECT device_id FROM sync_state) \
                      AND NEW.holder IS NOT OLD.holder \
                      AND (SELECT applying FROM sync_state) = 0 \
                     BEGIN \
                       {step} \
                       {upsert} \
                     END;",
                    step = hlc_step_sql(1),
                    upsert = upsert_one_sql(
                        &entity_expr("tree_state", "NEW"),
                        Field::Released,
                        &codec_expr_for_trigger(Field::Released, schema_version),
                    ),
                ));
            }
        }
    }

    triggers
}

/// Generates every `CREATE TRIGGER sync_capture_*` SQL statement for the current schema.
#[allow(dead_code)]
pub(crate) fn capture_triggers() -> Vec<String> {
    capture_triggers_for_version(CURRENT_SCHEMA_VERSION)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use rusqlite::{params, Connection};

    use super::*;
    use crate::browser::MoveSet;
    use crate::browser::{
        ledger::{
            Arrival, ArrivalKind, BookmarkValue, Born, CaptureValue, DeviceKind, DeviceMeta,
            LibraryValue, Origin, ParentValue, Stamp, SyncCapture, TreeLife, Value,
        },
        Browser, CaptureKind, DeviceId, Seat, SeatMark, VisitId,
    };

    fn is_fts_shadow(table: &str) -> bool {
        ["data", "idx", "content", "docsize", "config"]
            .iter()
            .any(|suffix| table.ends_with(&format!("_{suffix}")))
    }

    #[test]
    fn every_column_is_classified() {
        let b = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let mut stmt = b
            .connection
            .prepare(
                "SELECT name FROM sqlite_master \
                 WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
                 ORDER BY name",
            )
            .unwrap();
        let tables: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();

        let mut seen_entries: HashSet<(&str, &str)> = HashSet::new();
        for col in COLUMNS {
            assert!(
                seen_entries.insert((col.table, col.column)),
                "duplicate COLUMNS entry: {}.{}",
                col.table,
                col.column
            );
        }

        let mut live_tables: HashSet<String> = HashSet::new();
        let mut live_cols: HashSet<(String, String)> = HashSet::new();
        for table in tables {
            if is_fts_shadow(&table) {
                continue;
            }
            live_tables.insert(table.clone());
            let mut pragma = b
                .connection
                .prepare(&format!("PRAGMA table_info(\"{table}\")"))
                .unwrap();
            let cols: Vec<String> = pragma
                .query_map([], |r| r.get(1))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            let whole_table = COLUMNS.iter().any(|c| c.table == table && c.column == "*");
            for col in cols {
                live_cols.insert((table.clone(), col.clone()));
                let exact = COLUMNS.iter().any(|c| c.table == table && c.column == col);
                assert!(
                    whole_table || exact,
                    "unclassified column in schema: {table}.{col}"
                );
            }
        }

        for col in COLUMNS {
            assert!(
                live_tables.contains(col.table),
                "COLUMNS names nonexistent table: {}",
                col.table
            );
            if col.column != "*" {
                assert!(
                    live_cols.contains(&(col.table.to_owned(), col.column.to_owned())),
                    "COLUMNS names nonexistent column: {}.{}",
                    col.table,
                    col.column
                );
            }
        }
    }

    #[test]
    fn every_field_has_a_rule() {
        let mut names = HashSet::new();
        for &field in Field::ALL {
            let _rule = field.rule();
            let name = field.name();
            assert!(names.insert(name), "duplicate field name: {name}");
            assert_eq!(Field::from_name(name), Some(field));
        }
    }

    #[test]
    fn sql_and_rust_encodings_agree() {
        let b = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let me = b.ledger_device_id().unwrap();
        let root = VisitId(ulid::Ulid::new());
        let child = VisitId(ulid::Ulid::new());
        let life = TreeLife("life-abc-123".to_owned());

        b.connection
            .execute(
                "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at, later_at, dismissed_at, branch_settled_at, seat, seat_at) \
                 VALUES (?1, NULL, 'https://root.test/a?b=1&c=\"q\"', 'Root \"Title\" \\ line\nnext', 1000, 1001, 1002, NULL, 1003, 'pinned', 1004)",
                [root.to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at, later_at, dismissed_at, branch_settled_at) \
                 VALUES (?1, ?2, 'https://child.test/', '', 2000, NULL, NULL, 2005, NULL)",
                params![child.to_string(), root.to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO origins(visit_id, source_page_url, source_citation_url, source_link_text, source_excerpt) \
                 VALUES (?1, 'https://root.test/', 'https://root.test/#c', 'link \"text\"', 'excerpt')",
                [child.to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO tree_state(root_id, life, last_visit_id, name, holder, library, library_at, shelf_key, place, position, pinned) \
                 VALUES (?1, ?2, ?1, 'My Tree', ?3, 'saved', 3000, 'V12345671', 'tab', 0, 0)",
                params![root.to_string(), life.0, me.to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO visit_events(uid, device, visit_id, from_visit_id, kind, at) \
                 VALUES ('ev-1', NULL, ?1, ?2, 'return', 4000)",
                params![child.to_string(), root.to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO bookmarks(url, title, folder, position, order_key, added_at) \
                 VALUES ('https://bm.test/', 'BM', 'Reading', 0, 'V12345671', 5000)",
                [],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO captures(uid, visit_id, document_url, citation_url, title, body, \
                                      captured_at, kind, source_page_url, source_citation_url, \
                                      source_link_text, source_excerpt) \
                 VALUES ('cap-1', ?1, 'https://child.test/', 'https://child.test/#p1', 'Cap Title', \
                         'Saved paragraph', 6000, 'selection', 'https://root.test/', \
                         'https://root.test/#c', 'link', 'excerpt')",
                [child.to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT OR REPLACE INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine) \
                 VALUES (?1, 'holder', ?2, 7777, 3, ?3, 0, 0, 1)",
                params![
                    format!("t:{}", life.0),
                    Value::Device(me).encode(),
                    me.to_string()
                ],
            )
            .unwrap();

        let eval = |sql: &str| -> String { b.connection.query_row(sql, [], |r| r.get(0)).unwrap() };

        let cases: Vec<(Field, String, Value)> = vec![
            (
                Field::Born,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{root}'",
                    codec_expr_for(Field::Born, "v", "")
                )),
                Value::Born(Born { created_at: 1000 }),
            ),
            (
                Field::Gone,
                eval(&format!("SELECT {}", codec_expr_for(Field::Gone, "v", ""))),
                Value::Flag(true),
            ),
            (
                Field::Parent,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{child}'",
                    codec_expr_for(Field::Parent, "v", "")
                )),
                Value::Parent(ParentValue::Child(root)),
            ),
            (
                Field::Parent,
                eval(&format!(
                    "SELECT json_array('root', t.life) FROM tree_state t WHERE t.root_id = '{root}'"
                )),
                Value::Parent(ParentValue::Root(life.clone())),
            ),
            (
                Field::Url,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{root}'",
                    codec_expr_for(Field::Url, "v", "")
                )),
                Value::Text("https://root.test/a?b=1&c=\"q\"".to_owned()),
            ),
            (
                Field::Title,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{root}'",
                    codec_expr_for(Field::Title, "v", "")
                )),
                Value::Text("Root \"Title\" \\ line\nnext".to_owned()),
            ),
            (
                Field::Opened,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{root}'",
                    codec_expr_for(Field::Opened, "v", "")
                )),
                Value::Time(Some(1001)),
            ),
            (
                Field::Opened,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{child}'",
                    codec_expr_for(Field::Opened, "v", "")
                )),
                Value::Time(None),
            ),
            (
                Field::Later,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{root}'",
                    codec_expr_for(Field::Later, "v", "")
                )),
                Value::Time(Some(1002)),
            ),
            (
                Field::Seat,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{root}'",
                    codec_expr_for(Field::Seat, "v", "")
                )),
                Value::Seat(Some(SeatMark {
                    seat: Seat::Pinned,
                    since: 1004,
                })),
            ),
            (
                Field::Seat,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{child}'",
                    codec_expr_for(Field::Seat, "v", "")
                )),
                Value::Seat(None),
            ),
            (
                Field::Dismissed,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{child}'",
                    codec_expr_for(Field::Dismissed, "v", "")
                )),
                Value::Time(Some(2005)),
            ),
            (
                Field::Settled,
                eval(&format!(
                    "SELECT {} FROM visits v WHERE v.id = '{root}'",
                    codec_expr_for(Field::Settled, "v", "")
                )),
                Value::Time(Some(1003)),
            ),
            (
                Field::Origin,
                eval(&format!(
                    "SELECT {} FROM origins o WHERE o.visit_id = '{child}'",
                    codec_expr_for(Field::Origin, "o", "")
                )),
                Value::Origin(Some(Origin {
                    source_page_url: "https://root.test/".to_owned(),
                    source_citation_url: Some("https://root.test/#c".to_owned()),
                    source_link_text: "link \"text\"".to_owned(),
                    source_excerpt: "excerpt".to_owned(),
                })),
            ),
            (
                Field::Name,
                eval(&format!(
                    "SELECT {} FROM tree_state t WHERE t.root_id = '{root}'",
                    codec_expr_for(Field::Name, "t", "")
                )),
                Value::Name(Some("My Tree".to_owned())),
            ),
            (
                Field::Holder,
                eval("SELECT json_quote(device_id) FROM sync_state WHERE singleton = 1"),
                Value::Device(me),
            ),
            (
                Field::Released,
                eval(&format!(
                    "SELECT {} FROM tree_state t WHERE t.root_id = '{root}'",
                    codec_expr_for(Field::Released, "t", "")
                )),
                Value::Stamp(Stamp {
                    ms: 7777,
                    n: 3,
                    device: me,
                    cut: false,
                }),
            ),
            (
                Field::Library,
                eval(&format!(
                    "SELECT {} FROM tree_state t WHERE t.root_id = '{root}'",
                    codec_expr_for(Field::Library, "t", "")
                )),
                Value::Library(LibraryValue::Saved {
                    key: "V12345671".to_owned(),
                    at: 3000,
                }),
            ),
            (
                Field::Arrival,
                eval(&format!(
                    "SELECT {} FROM visit_events e, sync_state s WHERE e.uid = 'ev-1'",
                    codec_expr_for(Field::Arrival, "e", "COALESCE(e.device, s.device_id)")
                )),
                Value::Arrival(Arrival {
                    page: child,
                    from: Some(root),
                    kind: ArrivalKind::Return,
                    at: 4000,
                    device: Some(me),
                }),
            ),
            (
                Field::Arrival,
                eval(&format!(
                    "SELECT {} FROM visit_events e WHERE e.uid = 'ev-1'",
                    codec_expr_for(Field::Arrival, "e", "NULL")
                )),
                Value::Arrival(Arrival {
                    page: child,
                    from: Some(root),
                    kind: ArrivalKind::Return,
                    at: 4000,
                    device: None,
                }),
            ),
            (
                Field::Bookmark,
                eval(&format!(
                    "SELECT {} FROM bookmarks b WHERE b.url = 'https://bm.test/'",
                    codec_expr_for(Field::Bookmark, "b", "")
                )),
                Value::Bookmark(Some(BookmarkValue {
                    title: "BM".to_owned(),
                    folder: Some("Reading".to_owned()),
                    key: "V12345671".to_owned(),
                    added_at: 5000,
                })),
            ),
            (
                Field::Capture,
                eval(&format!(
                    "SELECT {} FROM captures c WHERE c.uid = 'cap-1'",
                    codec_expr_for(Field::Capture, "c", "")
                )),
                Value::Capture(CaptureValue::Live(Box::new(SyncCapture {
                    visit: child,
                    document_url: "https://child.test/".to_owned(),
                    citation_url: Some("https://child.test/#p1".to_owned()),
                    title: "Cap Title".to_owned(),
                    body: "Saved paragraph".to_owned(),
                    captured_at: 6000,
                    kind: CaptureKind::Selection,
                    source_page_url: Some("https://root.test/".to_owned()),
                    source_citation_url: Some("https://root.test/#c".to_owned()),
                    source_link_text: Some("link".to_owned()),
                    source_excerpt: Some("excerpt".to_owned()),
                }))),
            ),
            (
                Field::Declined,
                eval(&format!(
                    "SELECT {}",
                    codec_expr_for(Field::Declined, "d", "")
                )),
                Value::Flag(true),
            ),
        ];

        for (field, sql_json, rust_value) in cases {
            assert_eq!(
                sql_json,
                rust_value.encode(),
                "SQL and Rust encoding mismatch for {:?}",
                field
            );
            let (decoded_field, decoded_val) = Value::decode(field.name(), &sql_json).unwrap();
            assert_eq!(decoded_field, Some(field));
            assert_eq!(decoded_val, rust_value);
        }

        for (field, val) in [
            (Field::Library, Value::Library(LibraryValue::Ordinary)),
            (
                Field::Library,
                Value::Library(LibraryValue::Settled { at: 99 }),
            ),
            (
                Field::Device,
                Value::Meta(DeviceMeta {
                    name: "Robofix".to_owned(),
                    kind: DeviceKind::Desktop,
                }),
            ),
            (Field::Retired, Value::Flag(true)),
            (Field::Bookmark, Value::Bookmark(None)),
            (
                Field::Capture,
                Value::Capture(CaptureValue::Pruned { visit: child }),
            ),
            (Field::Origin, Value::Origin(None)),
            (Field::Name, Value::Name(None)),
            (Field::Note, Value::Note(None)),
            (
                Field::Seat,
                Value::Seat(Some(SeatMark {
                    seat: Seat::Active,
                    since: 42,
                })),
            ),
            (Field::Seat, Value::Seat(None)),
        ] {
            let encoded = val.encode();
            let (df, dv) = Value::decode(field.name(), &encoded).unwrap();
            assert_eq!(df, Some(field));
            assert_eq!(dv, val);
        }
        let (sf, sv) = Value::decode("seat", "[\"future_kind\",999]").unwrap();
        assert_eq!(sf, Some(Field::Seat));
        assert_eq!(sv, Value::Unknown(serde_json::json!(["future_kind", 999])));
        let (uf, uv) = Value::decode("future_field", "{\"x\":1}").unwrap();
        assert_eq!(uf, None);
        assert_eq!(uv, Value::Unknown(serde_json::json!({"x": 1})));
        let _ = DeviceId(me.0);
    }

    fn hlc_of(c: &Connection) -> (i64, u32) {
        c.query_row(
            "SELECT hlc_ms, hlc_n FROM sync_state WHERE singleton = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    fn ledger_row(
        c: &Connection,
        entity: &str,
        field: &str,
    ) -> Option<(String, i64, u32, String, i64, Option<i64>)> {
        use rusqlite::OptionalExtension;
        c.query_row(
            "SELECT value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq \
             FROM sync_ledger WHERE entity = ?1 AND field = ?2",
            params![entity, field],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()
        .unwrap()
    }

    #[test]
    fn every_synced_column_is_captured() {
        let b = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let c = &b.connection;
        let me = b.ledger_device_id().unwrap();
        let other = DeviceId(ulid::Ulid::new());

        let r1 = VisitId(ulid::Ulid::new());
        let r2 = VisitId(ulid::Ulid::new());
        let child = VisitId(ulid::Ulid::new());
        let queued = VisitId(ulid::Ulid::new());

        for (id, parent, url, opened) in [
            (r1, None, "https://r1.test/", Some(100)),
            (r2, None, "https://r2.test/", Some(101)),
            (child, Some(r1), "https://child.test/", Some(102)),
            (queued, Some(r1), "https://queued.test/", None),
        ] {
            c.execute(
                "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at) \
                 VALUES (?1, ?2, ?3, 'init', 100, ?4)",
                params![id.to_string(), parent.map(|p| p.to_string()), url, opened],
            )
            .unwrap();
        }
        c.execute(
            "INSERT INTO origins(visit_id, source_page_url, source_citation_url, source_link_text, source_excerpt) \
             VALUES (?1, 'https://r1.test/', NULL, 'a', 'b')",
            [child.to_string()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO tree_state(root_id, life, last_visit_id, name, holder, library, library_at, shelf_key, place, position, pinned) \
             VALUES (?1, 'life1', ?1, 'old', ?2, 'saved', 100, 'V11111111', 'tab', 0, 0)",
            params![r1.to_string(), me.to_string()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO tree_state(root_id, life, last_visit_id, name, holder, library, library_at, shelf_key, place, position, pinned) \
             VALUES (?1, 'life2', ?1, NULL, NULL, 'ordinary', 101, NULL, 'history', NULL, 0)",
            [r2.to_string()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO bookmarks(url, title, folder, position, added_at) \
             VALUES ('https://bm.test/', 't0', NULL, 0, 100)",
            [],
        )
        .unwrap();

        let p_child = format!("p:{child}");
        let p_queued = format!("p:{queued}");
        let t_life1 = "t:life1";
        let b_url = "b:https://bm.test/";

        for col in COLUMNS {
            if col.column == "*" {
                continue;
            }
            match col.class {
                Class::Key => {}
                Class::Synced(field) => {
                    let prev_hlc = hlc_of(c);
                    let (entity, check_field) = match (col.table, col.column) {
                        ("visits", "parent_id") => {
                            c.execute(
                                "UPDATE visits SET parent_id = ?1 WHERE id = ?2",
                                params![r2.to_string(), child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Parent)
                        }
                        ("visits", "url") => {
                            c.execute(
                                "UPDATE visits SET url = 'https://child2.test/' WHERE id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Url)
                        }
                        ("visits", "title") => {
                            c.execute(
                                "UPDATE visits SET title = 'new title' WHERE id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Title)
                        }
                        ("visits", "created_at") => {
                            let fresh = VisitId(ulid::Ulid::new());
                            c.execute(
                                "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at) \
                                 VALUES (?1, ?2, 'https://born.test/', '', 9999, 9999)",
                                params![fresh.to_string(), r1.to_string()],
                            )
                            .unwrap();
                            (format!("p:{fresh}"), Field::Born)
                        }
                        ("visits", "opened_at") => {
                            c.execute(
                                "UPDATE visits SET opened_at = 555 WHERE id = ?1",
                                [queued.to_string()],
                            )
                            .unwrap();
                            (p_queued.clone(), Field::Opened)
                        }
                        ("visits", "later_at") => {
                            c.execute(
                                "UPDATE visits SET later_at = 666 WHERE id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Later)
                        }
                        ("visits", "seat") => {
                            c.execute(
                                "UPDATE visits SET seat = 'active', seat_at = 670 WHERE id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Seat)
                        }
                        ("visits", "seat_at") => {
                            c.execute(
                                "UPDATE visits SET seat_at = 680 WHERE id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Seat)
                        }
                        ("visits", "dismissed_at") => {
                            let q2 = VisitId(ulid::Ulid::new());
                            c.execute(
                                "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at) \
                                 VALUES (?1, ?2, 'https://q2.test/', '', 200, NULL)",
                                params![q2.to_string(), r1.to_string()],
                            )
                            .unwrap();
                            c.execute(
                                "UPDATE visits SET dismissed_at = 777 WHERE id = ?1",
                                [q2.to_string()],
                            )
                            .unwrap();
                            (format!("p:{q2}"), Field::Dismissed)
                        }
                        ("visits", "branch_settled_at") => {
                            c.execute(
                                "UPDATE visits SET branch_settled_at = 888 WHERE id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Settled)
                        }
                        ("origins", "source_page_url") => {
                            c.execute(
                                "UPDATE origins SET source_page_url = 'https://r2.test/' WHERE visit_id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Origin)
                        }
                        ("origins", "source_citation_url") => {
                            c.execute(
                                "UPDATE origins SET source_citation_url = 'https://r2.test/#c' WHERE visit_id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Origin)
                        }
                        ("origins", "source_link_text") => {
                            c.execute(
                                "UPDATE origins SET source_link_text = 'link2' WHERE visit_id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Origin)
                        }
                        ("origins", "source_excerpt") => {
                            c.execute(
                                "UPDATE origins SET source_excerpt = 'ex2' WHERE visit_id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                            (p_child.clone(), Field::Origin)
                        }
                        ("tree_state", "note") => {
                            c.execute(
                                "UPDATE tree_state SET note='To do' WHERE root_id=?1",
                                [r1.to_string()],
                            )
                            .unwrap();
                            (t_life1.to_owned(), Field::Note)
                        }
                        ("tree_state", "name") => {
                            c.execute(
                                "UPDATE tree_state SET name = 'renamed' WHERE root_id = ?1",
                                [r1.to_string()],
                            )
                            .unwrap();
                            (t_life1.to_owned(), Field::Name)
                        }
                        ("tree_state", "holder") => {
                            c.execute(
                                "UPDATE tree_state SET holder = NULL, place = 'shelf', position = 0 WHERE root_id = ?1",
                                [r1.to_string()],
                            )
                            .unwrap();
                            let rel = ledger_row(c, t_life1, "released").unwrap();
                            assert!((rel.1, rel.2) > prev_hlc);
                            let mid_hlc = hlc_of(c);
                            c.execute(
                                "UPDATE tree_state SET holder = ?1, place = 'tab', position = 0 WHERE root_id = ?2",
                                params![me.to_string(), r1.to_string()],
                            )
                            .unwrap();
                            let claimed = ledger_row(c, t_life1, "holder").unwrap();
                            assert!((claimed.1, claimed.2) > mid_hlc);
                            (t_life1.to_owned(), Field::Holder)
                        }
                        ("tree_state", "library_at") => {
                            c.execute(
                                "UPDATE tree_state SET library_at = 200 WHERE root_id = ?1",
                                [r1.to_string()],
                            )
                            .unwrap();
                            (t_life1.to_owned(), Field::Library)
                        }
                        ("tree_state", "shelf_key") => {
                            c.execute(
                                "UPDATE tree_state SET shelf_key = 'W11111111' WHERE root_id = ?1",
                                [r1.to_string()],
                            )
                            .unwrap();
                            (t_life1.to_owned(), Field::Library)
                        }
                        ("tree_state", "library") => {
                            c.execute(
                                "UPDATE tree_state SET library = 'settled' WHERE root_id = ?1",
                                [r2.to_string()],
                            )
                            .unwrap();
                            ("t:life2".to_owned(), Field::Library)
                        }
                        (
                            "visit_events",
                            "device" | "visit_id" | "from_visit_id" | "kind" | "at",
                        ) => {
                            let uid = format!("ev-{}", col.column);
                            let dev = (col.column == "device").then(|| other.to_string());
                            let from = (col.column == "from_visit_id").then(|| r1.to_string());
                            let kind = if col.column == "kind" {
                                "reload"
                            } else {
                                "new"
                            };
                            let at = if col.column == "at" { 4242 } else { 300 };
                            c.execute(
                                "INSERT INTO visit_events(uid, device, visit_id, from_visit_id, kind, at) \
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                                params![uid, dev, child.to_string(), from, kind, at],
                            )
                            .unwrap();
                            (format!("e:{uid}"), Field::Arrival)
                        }
                        ("bookmarks", "title") => {
                            c.execute(
                                "UPDATE bookmarks SET title = 't1' WHERE url = 'https://bm.test/'",
                                [],
                            )
                            .unwrap();
                            (b_url.to_owned(), Field::Bookmark)
                        }
                        ("bookmarks", "folder") => {
                            c.execute(
                                "UPDATE bookmarks SET folder = 'f1' WHERE url = 'https://bm.test/'",
                                [],
                            )
                            .unwrap();
                            (b_url.to_owned(), Field::Bookmark)
                        }
                        ("bookmarks", "order_key") => {
                            c.execute(
                                "UPDATE bookmarks SET order_key = 'V11111111' WHERE url = 'https://bm.test/'",
                                [],
                            )
                            .unwrap();
                            (b_url.to_owned(), Field::Bookmark)
                        }
                        ("bookmarks", "added_at") => {
                            c.execute(
                                "UPDATE bookmarks SET added_at = 999 WHERE url = 'https://bm.test/'",
                                [],
                            )
                            .unwrap();
                            (b_url.to_owned(), Field::Bookmark)
                        }
                        (
                            "captures",
                            "visit_id"
                            | "document_url"
                            | "citation_url"
                            | "title"
                            | "body"
                            | "captured_at"
                            | "kind"
                            | "source_page_url"
                            | "source_citation_url"
                            | "source_link_text"
                            | "source_excerpt",
                        ) => {
                            let uid = format!("cap-{}", col.column);
                            let citation =
                                (col.column == "citation_url").then_some("https://child.test/#c");
                            let src_page =
                                (col.column == "source_page_url").then_some("https://r1.test/");
                            let src_cit = (col.column == "source_citation_url")
                                .then_some("https://r1.test/#c");
                            let src_link = (col.column == "source_link_text").then_some("link");
                            let src_exc = (col.column == "source_excerpt").then_some("excerpt");
                            let kind = if col.column == "kind" {
                                "selection"
                            } else {
                                "page"
                            };
                            c.execute(
                                "INSERT INTO captures(uid, visit_id, document_url, citation_url, \
                                                      title, body, captured_at, kind, \
                                                      source_page_url, source_citation_url, \
                                                      source_link_text, source_excerpt) \
                                 VALUES (?1, ?2, 'https://child.test/', ?3, 'Title', 'Body', 700, \
                                         ?4, ?5, ?6, ?7, ?8)",
                                params![
                                    uid,
                                    child.to_string(),
                                    citation,
                                    kind,
                                    src_page,
                                    src_cit,
                                    src_link,
                                    src_exc,
                                ],
                            )
                            .unwrap();
                            (format!("c:{uid}"), Field::Capture)
                        }
                        other => panic!("untested synced column: {other:?}"),
                    };
                    assert_eq!(check_field, field);
                    let row = ledger_row(c, &entity, field.name()).unwrap_or_else(|| {
                        panic!("missing ledger row for {}.{}", col.table, col.column)
                    });
                    assert!(
                        (row.1, row.2) > prev_hlc,
                        "stamp did not advance for {}.{}",
                        col.table,
                        col.column
                    );
                    assert_eq!(
                        row.5,
                        Some(0),
                        "out_seq not 0 for {}.{}",
                        col.table,
                        col.column
                    );
                    Value::decode(field.name(), &row.0).unwrap();
                }
                Class::Local(_) | Class::Derived(_) => {
                    let prev_hlc = hlc_of(c);
                    match (col.table, col.column) {
                        ("visits", "branch_start") => {
                            c.execute(
                                "UPDATE visits SET branch_start=1 WHERE id=?1",
                                [child.to_string()],
                            )
                            .unwrap();
                        }
                        ("visits", "scroll_y") => {
                            c.execute(
                                "UPDATE visits SET scroll_y = 420 WHERE id = ?1",
                                [child.to_string()],
                            )
                            .unwrap();
                        }
                        ("tree_state", "position") => {
                            c.execute(
                                "UPDATE tree_state SET position = 5 WHERE root_id = ?1",
                                [r1.to_string()],
                            )
                            .unwrap();
                        }
                        ("tree_state", "pinned") => {
                            c.execute(
                                "UPDATE tree_state SET pinned = 1 WHERE root_id = ?1",
                                [r1.to_string()],
                            )
                            .unwrap();
                        }
                        ("tree_state", "last_visit_id") => {
                            c.execute(
                                "UPDATE tree_state SET last_visit_id = ?1 WHERE root_id = ?2",
                                params![child.to_string(), r2.to_string()],
                            )
                            .unwrap();
                        }
                        ("tree_state", "place") => {
                            c.execute(
                                "UPDATE tree_state SET place = 'history', position = NULL, pinned = 0 WHERE root_id = ?1",
                                [r1.to_string()],
                            )
                            .unwrap();
                            c.execute(
                                "UPDATE tree_state SET place = 'tab', position = 0 WHERE root_id = ?1",
                                [r1.to_string()],
                            )
                            .unwrap();
                        }
                        ("tree_state", "root_id")
                        | ("visit_events", "id")
                        | ("bookmarks", "id")
                        | ("captures", "id") => {}
                        ("bookmarks", "position") => {
                            c.execute(
                                "UPDATE bookmarks SET position = 3 WHERE url = 'https://bm.test/'",
                                [],
                            )
                            .unwrap();
                        }
                        other => panic!("untested local/derived column: {other:?}"),
                    }
                    assert_eq!(
                        hlc_of(c),
                        prev_hlc,
                        "local/derived column {}.{} must not advance HLC",
                        col.table,
                        col.column
                    );
                }
            }
        }

        let before = hlc_of(c);
        c.execute("UPDATE sync_state SET applying = 1 WHERE singleton = 1", [])
            .unwrap();
        c.execute(
            "UPDATE visits SET title = 'remote' WHERE id = ?1",
            [child.to_string()],
        )
        .unwrap();
        c.execute("UPDATE sync_state SET applying = 0 WHERE singleton = 1", [])
            .unwrap();
        assert_eq!(hlc_of(c), before);
    }

    #[test]
    fn hlc_in_sql() {
        let b = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let c = &b.connection;
        let p = VisitId(ulid::Ulid::new());
        c.execute(
            "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at) \
             VALUES (?1, NULL, 'https://p.test/', 'a', 1, 1)",
            [p.to_string()],
        )
        .unwrap();
        let entity = format!("p:{p}");
        c.execute(
            "UPDATE visits SET title = 'b' WHERE id = ?1",
            [p.to_string()],
        )
        .unwrap();
        let s1 = ledger_row(c, &entity, "title").unwrap();
        c.execute(
            "UPDATE visits SET title = 'c' WHERE id = ?1",
            [p.to_string()],
        )
        .unwrap();
        let s2 = ledger_row(c, &entity, "title").unwrap();
        assert!((s2.1, s2.2) > (s1.1, s1.2));

        let future = s2.1 + 30 * 24 * 60 * 60 * 1000;
        c.execute(
            "UPDATE sync_state SET hlc_ms = ?1, hlc_n = 4 WHERE singleton = 1",
            [future],
        )
        .unwrap();
        c.execute(
            "UPDATE visits SET title = 'd' WHERE id = ?1",
            [p.to_string()],
        )
        .unwrap();
        let s3 = ledger_row(c, &entity, "title").unwrap();
        assert_eq!((s3.1, s3.2, s3.0.as_str()), (future, 5, "\"d\""));
    }

    #[test]
    fn gemini_1_close_then_reopen_releases_the_old_claim() {
        use crate::browser::{Move, Slot, TreeId};
        for first in [Move::History, Move::Shelf(Slot::End)] {
            let mut b = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
            let me = b.ledger_device_id().unwrap();
            let root = b
                .add_roots(&[url::Url::parse("https://t.test/").unwrap()])
                .unwrap()[0];
            let life: String = b
                .connection
                .query_row(
                    "SELECT life FROM tree_state WHERE root_id = ?1",
                    [root.to_string()],
                    |r| r.get(0),
                )
                .unwrap();
            let entity = format!("t:{life}");
            let claim1 = ledger_row(&b.connection, &entity, "holder").unwrap();
            b.place_tree(TreeId(root), first).unwrap();
            b.place_tree(TreeId(root), Move::Open).unwrap();

            let released = ledger_row(&b.connection, &entity, "released").unwrap();
            let claim2 = ledger_row(&b.connection, &entity, "holder").unwrap();
            assert_eq!(
                released.0,
                format!("[{},{},\"{}\"]", claim1.1, claim1.2, me)
            );
            assert!((claim2.1, claim2.2) > (claim1.1, claim1.2));
            assert!((claim2.1, claim2.2) > (released.1, released.2));
        }
    }

    #[test]
    fn gpt_migration_arrivals() {
        let make_copy = || -> Browser {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("forest.sqlite3");
            let b = Browser::open(&path).unwrap();
            let r1 = VisitId(ulid::Ulid::from(10u128));
            let r2 = VisitId(ulid::Ulid::from(20u128));
            let child = VisitId(ulid::Ulid::from(30u128));
            let c = &b.connection;
            c.execute(
                "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at) \
                 VALUES (?1, NULL, 'https://s.test/', 'S', 1000, 1000)",
                [r1.to_string()],
            )
            .unwrap();
            c.execute(
                "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at) \
                 VALUES (?1, NULL, 'https://q.test/', 'Q', 1000, 1001)",
                [r2.to_string()],
            )
            .unwrap();
            c.execute(
                "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at) \
                 VALUES (?1, ?2, 'https://p.test/', 'P', 2000, 2000)",
                params![child.to_string(), r1.to_string()],
            )
            .unwrap();
            c.execute(
                "INSERT INTO tree_state(root_id, last_visit_id, name, holder, library, library_at, shelf_key, place, position, pinned) \
                 VALUES (?1, ?1, 'Saved', NULL, 'saved', 1000, 'V11111111', 'shelf', 0, 0)",
                [r1.to_string()],
            )
            .unwrap();
            c.execute(
                "INSERT INTO tree_state(root_id, last_visit_id, name, holder, library, library_at, shelf_key, place, position, pinned) \
                 VALUES (?1, ?1, NULL, (SELECT device_id FROM sync_state), 'ordinary', 1000, NULL, 'tab', 0, 0)",
                [r2.to_string()],
            )
            .unwrap();
            c.execute(
                "INSERT INTO visit_events(id, visit_id, from_visit_id, kind, at) \
                 VALUES (1, ?1, NULL, 'new', 1000), (2, ?2, NULL, 'new', 1001), (3, ?3, ?1, 'new', 2000)",
                params![r1.to_string(), r2.to_string(), child.to_string()],
            )
            .unwrap();
            crate::browser::places::legacy_18(c);
            drop(b);
            Browser::open(&path).unwrap()
        };

        let a = make_copy();
        let b = make_copy();
        assert_ne!(a.ledger_device_id().unwrap(), b.ledger_device_id().unwrap());

        let arrivals = |browser: &Browser| -> Vec<(String, String, i64, u32)> {
            let mut stmt = browser
                .connection
                .prepare(
                    "SELECT entity, value, stamp_ms, stamp_n \
                     FROM sync_ledger WHERE field = 'arrival' ORDER BY entity",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let a_arr = arrivals(&a);
        let b_arr = arrivals(&b);
        assert_eq!(a_arr.len(), 3);
        assert_eq!(
            a_arr, b_arr,
            "two migrated copies seed identical legacy arrivals"
        );
        for (entity, val, _, _) in &a_arr {
            assert!(entity.starts_with("e:legacy:"));
            let (_, decoded) = Value::decode("arrival", val).unwrap();
            match decoded {
                Value::Arrival(arr) => assert_eq!(arr.device, None),
                other => panic!("unexpected arrival value: {other:?}"),
            }
        }
        assert_eq!(hlc_of(&a.connection), (2000, 0));
    }

    #[test]
    fn a_read_marks_dismissed_null() {
        let mut b = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let root = b
            .add_roots(&[url::Url::parse("https://root.test/").unwrap()])
            .unwrap()[0];
        let queued = b
            .queue_link(
                root,
                url::Url::parse("https://waiting.test/").unwrap(),
                crate::browser::SourceContext {
                    page_url: url::Url::parse("https://root.test/").unwrap(),
                    citation_url: None,
                    link_text: "Wait".to_owned(),
                    excerpt: String::new(),
                },
            )
            .unwrap();
        let entity = format!("p:{queued}");
        let before = ledger_row(&b.connection, &entity, "dismissed").unwrap();
        assert_eq!(before.0, "null");

        b.connection
            .execute(
                "UPDATE visits SET opened_at = 5000 WHERE id = ?1",
                [queued.to_string()],
            )
            .unwrap();
        let opened = ledger_row(&b.connection, &entity, "opened").unwrap();
        let after = ledger_row(&b.connection, &entity, "dismissed").unwrap();
        assert_eq!(opened.0, "5000");
        assert_eq!(after.0, "null");
        assert!((after.1, after.2) > (before.1, before.2));
    }

    #[test]
    fn a_delete_writes_one_tombstone_per_page_and_undo_makes_a_fresh_copy() {
        let mut b = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let roots = b
            .add_roots(&[
                url::Url::parse("https://keep.test/").unwrap(),
                url::Url::parse("https://drop.test/").unwrap(),
            ])
            .unwrap();
        let drop_root = roots[1];
        let child = b
            .queue_link(
                drop_root,
                url::Url::parse("https://drop-child.test/").unwrap(),
                crate::browser::SourceContext {
                    page_url: url::Url::parse("https://drop.test/").unwrap(),
                    citation_url: None,
                    link_text: "Child".to_owned(),
                    excerpt: String::new(),
                },
            )
            .unwrap();
        let old_life: String = b
            .connection
            .query_row(
                "SELECT life FROM tree_state WHERE root_id = ?1",
                [drop_root.to_string()],
                |r| r.get(0),
            )
            .unwrap();

        let (del_id, deleted, _) = b.delete_branch(drop_root).unwrap().unwrap();
        for p in [drop_root, child] {
            let gone = ledger_row(&b.connection, &format!("p:{p}"), "gone").unwrap();
            assert_eq!(gone.0, "true");
            assert_eq!(gone.5, Some(0));
        }
        assert!(ledger_row(&b.connection, &format!("p:{}", roots[0]), "gone").is_none());

        let copies = b.undo_delete(del_id, &deleted).unwrap();
        let new_root = copies[&drop_root];
        let new_child = copies[&child];
        assert_ne!(new_root, drop_root);
        assert_ne!(new_child, child);
        assert!(ledger_row(&b.connection, &format!("p:{drop_root}"), "gone").is_some());
        assert!(ledger_row(&b.connection, &format!("p:{child}"), "gone").is_some());
        assert!(ledger_row(&b.connection, &format!("p:{new_root}"), "gone").is_none());
        assert!(ledger_row(&b.connection, &format!("p:{new_child}"), "gone").is_none());

        let new_life: String = b
            .connection
            .query_row(
                "SELECT life FROM tree_state WHERE root_id = ?1",
                [new_root.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_ne!(new_life, old_life);
        let root_parent = ledger_row(&b.connection, &format!("p:{new_root}"), "parent").unwrap();
        assert_eq!(root_parent.0, format!("[\"root\",\"{new_life}\"]"));
        let child_parent = ledger_row(&b.connection, &format!("p:{new_child}"), "parent").unwrap();
        assert_eq!(child_parent.0, format!("[\"child\",\"{new_root}\"]"));
    }

    #[test]
    fn a_detach_mints_a_life_and_an_attach_marks_no_tree_record() {
        use crate::browser::{MoveTo, TabPlacement};
        let mut b = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let roots = b
            .add_roots(&[
                url::Url::parse("https://a.test/").unwrap(),
                url::Url::parse("https://b.test/").unwrap(),
            ])
            .unwrap();
        let child = VisitId(ulid::Ulid::new());
        b.connection
            .execute(
                "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at) \
                 VALUES (?1, ?2, 'https://a-child.test/', 'C', 100, 100)",
                params![child.to_string(), roots[0].to_string()],
            )
            .unwrap();

        b.move_pages(MoveSet::Branch(child), MoveTo::OwnTree(TabPlacement::End))
            .unwrap();
        let detached_life: String = b
            .connection
            .query_row(
                "SELECT life FROM tree_state WHERE root_id = ?1",
                [child.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            ledger_row(&b.connection, &format!("p:{child}"), "parent")
                .unwrap()
                .0,
            format!("[\"root\",\"{detached_life}\"]")
        );
        assert!(ledger_row(&b.connection, &format!("t:{detached_life}"), "holder").is_some());

        let before_tree_rows: Vec<(String, String, i64, u32)> = {
            let mut stmt = b
                .connection
                .prepare(
                    "SELECT field, value, stamp_ms, stamp_n FROM sync_ledger \
                     WHERE entity = ?1 ORDER BY field",
                )
                .unwrap();
            stmt.query_map([format!("t:{detached_life}")], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
        };

        b.move_pages(MoveSet::Branch(child), MoveTo::Page(roots[1]))
            .unwrap();
        assert_eq!(
            ledger_row(&b.connection, &format!("p:{child}"), "parent")
                .unwrap()
                .0,
            format!("[\"child\",\"{}\"]", roots[1])
        );
        let after_tree_rows: Vec<(String, String, i64, u32)> = {
            let mut stmt = b
                .connection
                .prepare(
                    "SELECT field, value, stamp_ms, stamp_n FROM sync_ledger \
                     WHERE entity = ?1 ORDER BY field",
                )
                .unwrap();
            stmt.query_map([format!("t:{detached_life}")], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
        };
        assert_eq!(before_tree_rows, after_tree_rows);
    }

    #[test]
    fn undo_put_away_leaves_a_received_put_away_alone_and_allows_a_former_id() {
        let mut b = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let root = b
            .add_roots(&[url::Url::parse("https://root.test/").unwrap()])
            .unwrap()[0];
        let h1 = VisitId(ulid::Ulid::new());
        let h2 = VisitId(ulid::Ulid::new());
        let h3 = VisitId(ulid::Ulid::new());
        for (id, url) in [
            (h1, "https://h1.test/"),
            (h2, "https://h2.test/"),
            (h3, "https://h3.test/"),
        ] {
            b.connection
                .execute(
                    "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at) \
                     VALUES (?1, ?2, ?3, 'H', 100, 100)",
                    params![id.to_string(), root.to_string(), url],
                )
                .unwrap();
        }
        let put = b.put_away_branches(&[h1, h2, h3]).unwrap().unwrap();
        let remote = DeviceId(ulid::Ulid::new());
        let former = DeviceId(ulid::Ulid::new());
        b.connection
            .execute(
                "UPDATE sync_ledger SET stamp_dev = ?1, mine = 0
                 WHERE entity = ?2 AND field = 'settled'",
                params![remote.to_string(), format!("p:{h1}")],
            )
            .unwrap();
        b.connection
            .execute(
                "UPDATE sync_ledger SET stamp_dev = ?1 WHERE entity = ?2 AND field = 'settled'",
                params![former.to_string(), format!("p:{h3}")],
            )
            .unwrap();

        let restored = b.undo_put_away(&put.batch).unwrap();
        assert_eq!(restored, vec![h2, h3]);
        assert_eq!(
            b.visit(h1).unwrap().branch_settled_at,
            Some(put.batch.mark())
        );
        assert_eq!(b.visit(h2).unwrap().branch_settled_at, None);
        assert_eq!(b.visit(h3).unwrap().branch_settled_at, None);
    }

    #[test]
    fn every_synced_visit_column_is_projected() {
        use crate::browser::ledger::{Assertion, Entity, Incoming, Pass};

        let mut b = Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        let pass = Pass::for_test();
        let remote = DeviceId(ulid::Ulid::new());
        let stamp_ms = 1_700_000_010_000_i64;

        let roots = b
            .add_roots(&[
                url::Url::parse("https://r1.test/").unwrap(),
                url::Url::parse("https://r2.test/").unwrap(),
            ])
            .unwrap();
        let opened_page = VisitId(ulid::Ulid::new());
        let queued_page = VisitId(ulid::Ulid::new());
        let mut seq = 1u64;
        let mut n = 0u32;
        let mut next_stamp = || {
            n += 1;
            Stamp {
                ms: stamp_ms,
                n,
                device: remote,
                cut: false,
            }
        };

        let assert_row = |entity: Entity, field: Field, stamp: Stamp, value: Value| Assertion {
            entity,
            field: Some(field),
            raw_field: field.name().to_owned(),
            stamp,
            value,
        };

        let mut assertions = vec![
            assert_row(
                Entity::Page(opened_page),
                Field::Born,
                next_stamp(),
                Value::Born(Born { created_at: 4100 }),
            ),
            assert_row(
                Entity::Page(opened_page),
                Field::Parent,
                next_stamp(),
                Value::Parent(ParentValue::Child(roots[1])),
            ),
            assert_row(
                Entity::Page(opened_page),
                Field::Url,
                next_stamp(),
                Value::Text("https://projected.test/opened".to_owned()),
            ),
            assert_row(
                Entity::Page(opened_page),
                Field::Title,
                next_stamp(),
                Value::Text("Projected Title".to_owned()),
            ),
            assert_row(
                Entity::Page(opened_page),
                Field::Opened,
                next_stamp(),
                Value::Time(Some(4200)),
            ),
            assert_row(
                Entity::Page(opened_page),
                Field::Later,
                next_stamp(),
                Value::Time(Some(4300)),
            ),
            assert_row(
                Entity::Page(opened_page),
                Field::Seat,
                next_stamp(),
                Value::Seat(Some(SeatMark {
                    seat: Seat::Pinned,
                    since: 4400,
                })),
            ),
            assert_row(
                Entity::Page(opened_page),
                Field::Settled,
                next_stamp(),
                Value::Time(Some(4500)),
            ),
            assert_row(
                Entity::Page(queued_page),
                Field::Born,
                next_stamp(),
                Value::Born(Born { created_at: 4600 }),
            ),
            assert_row(
                Entity::Page(queued_page),
                Field::Parent,
                next_stamp(),
                Value::Parent(ParentValue::Child(roots[0])),
            ),
            assert_row(
                Entity::Page(queued_page),
                Field::Url,
                next_stamp(),
                Value::Text("https://projected.test/queued".to_owned()),
            ),
            assert_row(
                Entity::Page(queued_page),
                Field::Title,
                next_stamp(),
                Value::Text("Queued Title".to_owned()),
            ),
            assert_row(
                Entity::Page(queued_page),
                Field::Opened,
                next_stamp(),
                Value::Time(None),
            ),
            assert_row(
                Entity::Page(queued_page),
                Field::Dismissed,
                next_stamp(),
                Value::Time(Some(4700)),
            ),
        ];

        b.ledger_apply_at(
            &pass,
            vec![Incoming {
                device: remote,
                seq,
                snapshot: false,
                min_reader: 1,
                assertions: std::mem::take(&mut assertions),
            }],
            stamp_ms,
        )
        .unwrap();
        seq += 1;

        for col in COLUMNS {
            if col.table != "visits" {
                continue;
            }
            let Class::Synced(_) = col.class else {
                continue;
            };
            let cell = |id: VisitId| -> rusqlite::types::Value {
                b.connection
                    .query_row(
                        &format!("SELECT \"{}\" FROM visits WHERE id = ?1", col.column),
                        [id.to_string()],
                        |r| r.get(0),
                    )
                    .unwrap()
            };
            match col.column {
                "parent_id" => assert_eq!(
                    cell(opened_page),
                    rusqlite::types::Value::Text(roots[1].to_string())
                ),
                "url" => assert_eq!(
                    cell(opened_page),
                    rusqlite::types::Value::Text("https://projected.test/opened".to_owned())
                ),
                "title" => assert_eq!(
                    cell(opened_page),
                    rusqlite::types::Value::Text("Projected Title".to_owned())
                ),
                "created_at" => {
                    assert_eq!(cell(opened_page), rusqlite::types::Value::Integer(4100))
                }
                "opened_at" => assert_eq!(cell(opened_page), rusqlite::types::Value::Integer(4200)),
                "later_at" => assert_eq!(cell(opened_page), rusqlite::types::Value::Integer(4300)),
                "seat" => assert_eq!(
                    cell(opened_page),
                    rusqlite::types::Value::Text("pinned".to_owned())
                ),
                "seat_at" => assert_eq!(cell(opened_page), rusqlite::types::Value::Integer(4400)),
                "dismissed_at" => {
                    assert_eq!(cell(queued_page), rusqlite::types::Value::Integer(4700))
                }
                "branch_settled_at" => {
                    assert_eq!(cell(opened_page), rusqlite::types::Value::Integer(4500))
                }
                other => panic!("synced visits column not verified in projection: {other}"),
            }
        }

        b.ledger_apply_at(
            &pass,
            vec![Incoming {
                device: remote,
                seq,
                snapshot: false,
                min_reader: 1,
                assertions: vec![assert_row(
                    Entity::Page(opened_page),
                    Field::Seat,
                    next_stamp(),
                    Value::Seat(None),
                )],
            }],
            stamp_ms,
        )
        .unwrap();
        assert_eq!(b.visit(opened_page).unwrap().seat, None);
        b.ledger_check().unwrap();
    }
}
