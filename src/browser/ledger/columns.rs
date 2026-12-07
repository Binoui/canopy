use super::{Field, Rule};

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
    c("visits", "url", Synced(Field::Url)),
    c("visits", "title", Synced(Field::Title)),
    c("visits", "created_at", Synced(Field::Born)),
    c("visits", "opened_at", Synced(Field::Opened)),
    c("visits", "later_at", Synced(Field::Later)),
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
    c("bookmarks", "added_at", Synced(Field::Bookmark)),
    c("bookmarks", "id", Local("autoincrement row id")),
    c(
        "bookmarks",
        "position",
        Local("dense per folder; derived from the synced order key"),
    ),
    // declined suggestions: text keys that already embed global ids
    c("declined_suggestions", "key", Key),
    // device-only tables, whole
    c(
        "session",
        "*",
        Local("foreground page, theme, help flags, capture switch"),
    ),
    c(
        "captures",
        "*",
        Local("search text, 10 MB, desktop-only producer; not in M2"),
    ),
    c("captures_fts", "*", Local("index of captures")),
    c("downloads", "*", Local("absolute paths on this disk")),
    c(
        "imported_pages",
        "*",
        Local("this machine's Chrome history"),
    ),
    c("site_page_scale", "*", Local("zoom depends on the screen")),
    c("sync_state", "*", Local("sync bookkeeping")),
    c("sync_ledger", "*", Local("sync bookkeeping")),
    c("sync_outbox", "*", Local("sync bookkeeping")),
    c("sync_cursors", "*", Local("sync bookkeeping")),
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

/// SQL expression encoding a synced field from a row alias (e.g. `NEW` in triggers, or a table
/// alias in migration seeding). `arrival_device_expr` controls how `Field::Arrival` encodes its
/// device: `COALESCE(NEW.device, device_id)` in capture triggers, `NULL` for legacy arrivals.
pub(crate) fn codec_expr_for(field: Field, alias: &str, arrival_device_expr: &str) -> String {
    match field {
        Field::Born => format!("json_object('created_at', {alias}.created_at)"),
        Field::Gone => "'true'".to_owned(),
        Field::Parent => format!("json_array('child', {alias}.parent_id)"),
        Field::Url => format!("json_quote({alias}.url)"),
        Field::Title => format!("json_quote({alias}.title)"),
        Field::Opened => format!("json_quote({alias}.opened_at)"),
        Field::Later => format!("json_quote({alias}.later_at)"),
        Field::Dismissed => format!("json_quote({alias}.dismissed_at)"),
        Field::Settled => format!("json_quote({alias}.branch_settled_at)"),
        Field::Origin => format!(
            "json_object('source_citation_url', {alias}.source_citation_url, \
             'source_excerpt', {alias}.source_excerpt, \
             'source_link_text', {alias}.source_link_text, \
             'source_page_url', {alias}.source_page_url)"
        ),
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
        Field::Bookmark => format!(
            "json_object('added_at', {alias}.added_at, 'folder', {alias}.folder, \
             'key', '', 'title', {alias}.title)"
        ),
        Field::Declined => "'true'".to_owned(),
        Field::Device | Field::Retired => {
            unreachable!("device metadata and retirement are written from Rust, not SQL triggers")
        }
    }
}

pub(crate) fn codec_expr(field: Field) -> String {
    codec_expr_for(field, "NEW", "COALESCE(NEW.device, device_id)")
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
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq) \
         SELECT {entity}, '{name}', {value_expr}, hlc_ms, hlc_n, device_id, 0, 0 \
         FROM sync_state WHERE singleton = 1 \
         ON CONFLICT(entity, field) DO UPDATE SET \
           value = excluded.value, stamp_ms = excluded.stamp_ms, stamp_n = excluded.stamp_n, \
           stamp_dev = excluded.stamp_dev, stamp_cut = 0, out_seq = 0;",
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
        "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq) \
         SELECT f.entity, f.field, f.val, s.hlc_ms, s.hlc_n - f.off, s.device_id, 0, 0 \
         FROM sync_state s, ({selects}) f \
         WHERE s.singleton = 1 \
         ON CONFLICT(entity, field) DO UPDATE SET \
           value = excluded.value, stamp_ms = excluded.stamp_ms, stamp_n = excluded.stamp_n, \
           stamp_dev = excluded.stamp_dev, stamp_cut = 0, out_seq = 0;"
    )
}

/// Generates every `CREATE TRIGGER sync_capture_*` SQL statement from `COLUMNS` and `Coupling`.
#[allow(dead_code)]
pub(crate) fn capture_triggers() -> Vec<String> {
    let mut triggers = Vec::new();
    let mut groups: Vec<(&'static str, Field, Vec<&'static str>)> = Vec::new();
    for col in COLUMNS {
        let Class::Synced(field) = col.class else {
            continue;
        };
        if let Some((_, _, cols)) = groups
            .iter_mut()
            .find(|(t, f, _)| *t == col.table && *f == field)
        {
            cols.push(col.column);
        } else {
            groups.push((col.table, field, vec![col.column]));
        }
    }

    // 1. Column UPDATE triggers generated from COLUMNS.
    for (table, field, cols) in &groups {
        if field.rule() == Rule::Once || *field == Field::Holder {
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
        let val = codec_expr(*field);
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

    // 2. visits INSERT (all non-parent synced fields + child parent when non-NULL).
    let visit_insert_fields: Vec<(String, Field, String)> = groups
        .iter()
        .filter(|(t, f, _)| *t == "visits" && *f != Field::Parent)
        .map(|(_, f, _)| (entity_expr("visits", "NEW"), *f, codec_expr(*f)))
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
            &codec_expr(Field::Parent)
        ),
    ));

    // 3. origins INSERT.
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
            &codec_expr(Field::Origin)
        ),
    ));

    // 4. visit_events INSERT.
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
            &codec_expr(Field::Arrival)
        ),
    ));

    // 5. bookmarks INSERT and DELETE.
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
            &codec_expr(Field::Bookmark)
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

    // 6. declined_suggestions INSERT and DELETE.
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

    // 7. Couplings (ReadClearsDismissed, DeleteTombstone, TreeBirth, Claim, Release).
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
                        codec_expr(Field::Name),
                    ),
                    (
                        entity_expr("tree_state", "NEW"),
                        Field::Library,
                        codec_expr(Field::Library),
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
                        &codec_expr(Field::Holder),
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
                        &codec_expr(Field::Holder),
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
                        &codec_expr(Field::Released),
                    ),
                ));
            }
        }
    }

    triggers
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use rusqlite::{params, Connection};

    use super::*;
    use crate::browser::{
        ledger::{
            Arrival, ArrivalKind, BookmarkValue, Born, DeviceKind, DeviceMeta, LibraryValue,
            Origin, ParentValue, Stamp, TreeLife, Value,
        },
        Browser, DeviceId, VisitId,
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
                "INSERT INTO visits(id, parent_id, url, title, created_at, opened_at, later_at, dismissed_at, branch_settled_at) \
                 VALUES (?1, NULL, 'https://root.test/a?b=1&c=\"q\"', 'Root \"Title\" \\ line\nnext', 1000, 1001, 1002, NULL, 1003)",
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
                "INSERT INTO bookmarks(url, title, folder, position, added_at) \
                 VALUES ('https://bm.test/', 'BM', 'Reading', 0, 5000)",
                [],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq) \
                 VALUES (?1, 'holder', ?2, 7777, 3, ?3, 0, 0)",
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
                    key: String::new(),
                    added_at: 5000,
                })),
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

        // Also round-trip Library Ordinary/Settled, Device meta, Retired, Unknown.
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
            (Field::Origin, Value::Origin(None)),
            (Field::Name, Value::Name(None)),
        ] {
            let encoded = val.encode();
            let (df, dv) = Value::decode(field.name(), &encoded).unwrap();
            assert_eq!(df, Some(field));
            assert_eq!(dv, val);
        }
        let (uf, uv) = Value::decode("future_field", "{\"x\":1}").unwrap();
        assert_eq!(uf, None);
        assert_eq!(uv, Value::Unknown(serde_json::json!({"x": 1})));
        let _ = DeviceId(me.0);
    }
}
