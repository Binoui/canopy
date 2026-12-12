use anyhow::Result;
use canopy::{
    browser::{BookmarkDraft, Browser, ThemeMode},
    chrome::{ChromeHost, ChromeIntent},
    ui::Ui,
};
use gtk::prelude::*;
use rusqlite::Connection;
use std::path::Path;
mod common;
use common::*;

type BookmarkRow = (i64, String, Option<String>, i64);
type LedgerStamp = (String, String, i64, i64);

fn db_bookmarks(db_path: &Path) -> Result<Vec<BookmarkRow>> {
    let conn = Connection::open(db_path)?;
    let mut stmt = conn.prepare(
        "SELECT id, title, folder, position FROM bookmarks
         ORDER BY folder IS NOT NULL, folder, position, id",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn sync_clock(db_path: &Path) -> Result<(i64, i64)> {
    let conn = Connection::open(db_path)?;
    Ok(
        conn.query_row("SELECT hlc_ms, hlc_n FROM sync_state", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?,
    )
}

fn ledger_bookmark_stamps(db_path: &Path) -> Result<Vec<LedgerStamp>> {
    let conn = Connection::open(db_path)?;
    let mut stmt = conn.prepare(
        "SELECT entity, value, stamp_ms, stamp_n FROM sync_ledger
         WHERE entity LIKE 'b:%' AND field='bookmark'
         ORDER BY entity",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn shots(ui: &Ui, name: &str) -> Result<()> {
    if std::env::var_os("CANOPY_BOOKMARK_MANAGE_SHOTS").is_some() {
        move_to(5, 590)?;
        pump(300);
        std::fs::create_dir_all(".cache/shots")?;
        save_window(ui, &format!(".cache/shots/bookmark-manage-{name}.png"))?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let _runtime = common::private_runtime()?;
    let directory = tempfile::tempdir()?;
    start(directory.path())?;

    let db_path = directory.path().join("forest.sqlite3");
    {
        let mut b = Browser::open(&db_path)?;
        for (url, title, folder) in [
            ("https://w1.test/", "Work One", Some("Work")),
            ("https://w2.test/", "Work Two", Some("Work")),
            ("https://w3.test/", "Work Three", Some("Work")),
            ("https://r1.test/", "Read One", Some("Reading")),
            ("https://r2.test/", "Read Two", Some("Reading")),
        ] {
            b.add_bookmark(BookmarkDraft::from_input(url, title, folder).unwrap())?;
        }
    }

    let ui = Ui::new(directory.path())?;
    ui.window.resize(1100, 820);
    ui.window.show_all();
    ready(&ui)?;
    ui.dispatch(ChromeIntent::SetTheme(ThemeMode::Dark));
    wait("start page visible", || visible(&ui, "#start-search"))?;

    wait(
        "bookmark folder tabs rendered including Unfiled at 0",
        || {
            chrome(
                &ui,
                "document.querySelector('[data-bm-filter=\"unfiled\"] i')?.textContent === '0'",
            )
            .is_ok_and(|v| v == true)
        },
    )?;

    click_chrome(&ui, "[data-bm-filter='folder'][data-bm-folder='Work']")?;
    wait(
        "Work folder active with Rename and Delete folder controls",
        || {
            visible(&ui, "[data-start='rename-folder'][data-id='Work']")
                && visible(&ui, "[data-start='delete-folder'][data-id='Work']")
        },
    )?;
    shots(&ui, "dark-folder-controls")?;

    click_chrome(&ui, "[data-start='rename-folder'][data-id='Work']")?;
    wait("folder rename popover open", || {
        chrome_focused(&ui, "#bm-folder-name")
    })?;
    type_text("Projects")?;
    wait("rename hint updates live", || {
        text(&ui, "#bm-folder-hint").contains("Rename \"Work\" to \"Projects\"")
    })?;
    key("Return")?;
    wait("folder renamed and active filter follows", || {
        !visible(&ui, "#popover")
            && chrome(
                &ui,
                "document.querySelector('[data-bm-filter=\"folder\"][aria-selected=\"true\"]')?.dataset.bmFolder === 'Projects'",
            )
            .is_ok_and(|v| v == true)
    })?;
    assert_eq!(
        db_bookmarks(&db_path)?
            .iter()
            .filter(|r| r.2.as_deref() == Some("Projects"))
            .count(),
        3
    );

    click_chrome(&ui, "[data-bm-filter='folder'][data-bm-folder='Reading']")?;
    wait("Reading tab focused", || {
        chrome_focused(&ui, "[data-bm-filter='folder'][data-bm-folder='Reading']")
    })?;
    key("F2")?;
    wait("F2 opens folder rename popover", || {
        chrome_focused(&ui, "#bm-folder-name")
    })?;
    type_text("Projects")?;
    wait("merge hint shows target count", || {
        text(&ui, "#bm-folder-hint").contains("Merge into \"Projects\" (3 bookmarks)")
    })?;
    key("Return")?;
    wait("Reading merged into Projects", || {
        !visible(&ui, "#popover")
            && chrome(
                &ui,
                "document.querySelector('[data-bm-filter=\"folder\"][data-bm-folder=\"Projects\"] i')?.textContent === '5'",
            )
            .is_ok_and(|v| v == true)
    })?;
    let merged_titles: Vec<String> = db_bookmarks(&db_path)?.into_iter().map(|r| r.1).collect();
    assert_eq!(
        merged_titles,
        vec!["Work One", "Work Two", "Work Three", "Read One", "Read Two"]
    );

    let before_delete = db_bookmarks(&db_path)?;
    click_chrome(&ui, "[data-start='delete-folder'][data-id='Projects']")?;
    wait("folder deleted and Undo toast shown", || {
        toast_text(&ui).is_some_and(|t| t.contains("Removed folder Projects (5 bookmarks)"))
            && db_bookmarks(&db_path).is_ok_and(|rows| rows.is_empty())
    })?;
    click_chrome(&ui, "#toast button")?;
    wait(
        "Undo restores exact rows and returns to Projects folder",
        || {
            db_bookmarks(&db_path).is_ok_and(|rows| rows == before_delete)
            && chrome(
                &ui,
                "document.querySelector('[data-bm-filter=\"folder\"][aria-selected=\"true\"]')?.dataset.bmFolder === 'Projects'",
            )
            .is_ok_and(|v| v == true)
        },
    )?;

    ui.pages
        .bookmark_action(canopy::browser::BookmarkAction::Add(
            BookmarkDraft::from_input("https://tmp.test/", "Temp Item", Some("Temp")).unwrap(),
        ))?;
    ui.dispatch(ChromeIntent::SetTheme(ThemeMode::Light));
    wait("Temp folder tab visible", || {
        visible(&ui, "[data-bm-filter='folder'][data-bm-folder='Temp']")
    })?;
    shots(&ui, "light-folder-tabs")?;

    click_chrome(&ui, "[data-bm-filter='folder'][data-bm-folder='Temp']")?;
    wait("Temp tab focused", || {
        chrome_focused(&ui, "[data-bm-filter='folder'][data-bm-folder='Temp']")
    })?;
    key("Delete")?;
    wait(
        "Delete key opens confirm menu with delete item focused",
        || chrome_focused(&ui, "#popover [data-bm-folder-menu='delete']"),
    )?;
    key("Escape")?;
    wait("Escape cancels confirm menu without deleting", || {
        !visible(&ui, "#popover")
            && db_bookmarks(&db_path)
                .is_ok_and(|rows| rows.iter().any(|r| r.2.as_deref() == Some("Temp")))
    })?;
    click_chrome(&ui, "[data-bm-filter='folder'][data-bm-folder='Temp']")?;
    key("Delete")?;
    wait("Delete key reopens confirm menu", || {
        chrome_focused(&ui, "#popover [data-bm-folder-menu='delete']")
    })?;
    key("Return")?;
    wait("Enter confirms Temp folder removal", || {
        !visible(&ui, "#popover")
            && db_bookmarks(&db_path)
                .is_ok_and(|rows| !rows.iter().any(|r| r.2.as_deref() == Some("Temp")))
    })?;

    ui.pages
        .bookmark_action(canopy::browser::BookmarkAction::Add(
            BookmarkDraft::from_input("https://u1.test/", "Unfile Me", Some("Loose")).unwrap(),
        ))?;
    ui.dispatch(ChromeIntent::SetTheme(ThemeMode::Dark));
    wait("Loose folder visible", || {
        visible(&ui, "[data-bm-filter='folder'][data-bm-folder='Loose']")
    })?;
    hover_chrome(&ui, "[data-bm-filter='folder'][data-bm-folder='Loose']")?;
    xdo(&["click", "3"])?;
    wait("folder context menu open", || {
        visible(&ui, "#popover [data-bm-folder-menu='rename']")
    })?;
    click_chrome(&ui, "#popover [data-bm-folder-menu='rename']")?;
    wait("context menu rename opens popover", || {
        chrome_focused(&ui, "#bm-folder-name")
    })?;
    key("BackSpace")?;
    wait("empty folder name shows Unfile hint", || {
        text(&ui, "#bm-folder-hint").contains("Unfiled")
    })?;
    key("Return")?;
    wait("Unfiled view active with unfiled bookmark", || {
        !visible(&ui, "#popover")
            && chrome(
                &ui,
                "document.querySelector('[data-bm-filter=\"unfiled\"][aria-selected=\"true\"] i')?.textContent === '1'",
            )
            .is_ok_and(|v| v == true)
    })?;

    let unfiled_id = db_bookmarks(&db_path)?
        .into_iter()
        .find(|r| r.2.is_none())
        .unwrap()
        .0;
    ui.pages
        .bookmark_action(canopy::browser::BookmarkAction::Remove(
            canopy::browser::BookmarkSelection::One(canopy::browser::BookmarkId::from_raw(
                unfiled_id,
            )),
        ))?;
    ui.dispatch(ChromeIntent::SetTheme(ThemeMode::Dark));
    wait("Unfiled count back to 0", || {
        chrome(
            &ui,
            "document.querySelector('[data-bm-filter=\"unfiled\"] i')?.textContent === '0'",
        )
        .is_ok_and(|v| v == true)
    })?;

    click_chrome(&ui, "[data-bm-filter='folder'][data-bm-folder='Projects']")?;
    wait("Projects cards rendered", || {
        chrome(&ui, "document.querySelectorAll('.bm-card').length").is_ok_and(|v| v == 5)
    })?;
    click_chrome(&ui, "[data-start=sort-bookmarks]")?;
    assert!(visible(&ui, ".bm-grid[data-order=manual]"));

    let projects_before = db_bookmarks(&db_path)?;
    let first_id = projects_before[0].0;
    let third_id = projects_before[2].0;
    let (fx, fy, fw, fh) = rect(&ui, &format!(".bm-card[data-bm-id='{first_id}']"))?;
    let left_half = screen_point(
        &ui,
        &ui.chrome.native(),
        (fx + fw * 0.25) as i32,
        (fy + fh / 2.0) as i32,
    )?;

    let clock_before = sync_clock(&db_path)?;
    let stamps_before = ledger_bookmark_stamps(&db_path)?;
    native_drag(
        &ui,
        &format!(".bm-main[data-id='{third_id}']"),
        left_half,
        false,
        |ui| {
            assert_eq!(chrome(ui, "nativeDrag?.kind")?, "bookmark");
            assert_eq!(
                chrome(
                    ui,
                    &format!(
                        "document.querySelector('.bm-card[data-bm-id=\"{first_id}\"]')?.dataset.drop"
                    )
                )?,
                "before"
            );
            assert_eq!(
                chrome(
                    ui,
                    "!!document.querySelector('.bm-card.dragging') && nativeDrag.source.isConnected"
                )?,
                true
            );
            ui.dispatch(ChromeIntent::SetTheme(ThemeMode::Light));
            pump(120);
            assert_eq!(
                chrome(ui, "!!nativeDrag && nativeDrag.source.isConnected")?,
                true
            );
            Ok(())
        },
    )?;
    wait(
        "same-folder drag persisted new order and flushed deferred theme",
        || {
            db_bookmarks(&db_path).is_ok_and(|rows| rows[0].0 == third_id && rows[1].0 == first_id)
                && chrome(&ui, "S.frame?.theme").is_ok_and(|v| v == "light")
        },
    )?;
    assert!(sync_clock(&db_path)? > clock_before);
    let stamps_after = ledger_bookmark_stamps(&db_path)?;
    assert_eq!(stamps_after.len(), stamps_before.len());
    let changes: Vec<_> = stamps_after
        .iter()
        .zip(&stamps_before)
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(
        changes.len(),
        1,
        "only the moved bookmark gets a new order key"
    );
    let (after, before) = changes[0];
    assert_eq!(after.0, before.0);
    let mut value: serde_json::Value = serde_json::from_str(&before.1)?;
    let updated: serde_json::Value = serde_json::from_str(&after.1)?;
    assert_ne!(value["key"], updated["key"]);
    value["key"] = updated["key"].clone();
    assert_eq!(value, updated);

    let unfiled_tab_point = chrome_point(&ui, "[data-bm-filter='unfiled']")?;
    native_drag(
        &ui,
        &format!(".bm-main[data-id='{third_id}']"),
        unfiled_tab_point,
        false,
        |ui| {
            assert_eq!(chrome(ui, "nativeDrag?.kind")?, "bookmark");
            assert_eq!(
                chrome(
                    ui,
                    "document.querySelector('[data-bm-filter=\"unfiled\"]')?.classList.contains('page-drop-allowed')"
                )?,
                true
            );
            Ok(())
        },
    )?;
    wait("dropped bookmark moved to Unfiled (count 0 -> 1)", || {
        chrome(
            &ui,
            "document.querySelector('[data-bm-filter=\"unfiled\"] i')?.textContent === '1'",
        )
        .is_ok_and(|v| v == true)
            && db_bookmarks(&db_path)
                .is_ok_and(|rows| rows.iter().any(|r| r.0 == third_id && r.2.is_none()))
    })?;

    click_chrome(&ui, "[data-bm-filter='unfiled']")?;
    wait("Unfiled card visible", || {
        visible(&ui, &format!(".bm-main[data-id='{third_id}']"))
    })?;
    let projects_tab_point =
        chrome_point(&ui, "[data-bm-filter='folder'][data-bm-folder='Projects']")?;
    let stamps_before_refile = ledger_bookmark_stamps(&db_path)?;
    native_drag(
        &ui,
        &format!(".bm-main[data-id='{third_id}']"),
        projects_tab_point,
        false,
        |ui| {
            assert_eq!(
                chrome(
                    ui,
                    "document.querySelector('[data-bm-filter=\"folder\"][data-bm-folder=\"Projects\"]')?.classList.contains('page-drop-allowed')"
                )?,
                true
            );
            Ok(())
        },
    )?;
    wait("bookmark moved back to Projects end", || {
        db_bookmarks(&db_path).is_ok_and(|rows| {
            rows.last()
                .is_some_and(|r| r.0 == third_id && r.2.as_deref() == Some("Projects"))
        })
    })?;
    let stamps_after_refile = ledger_bookmark_stamps(&db_path)?;
    let changed_entities = stamps_after_refile
        .iter()
        .zip(stamps_before_refile.iter())
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(
        changed_entities, 1,
        "cross-folder drag must emit exactly 1 ledger write"
    );

    click_chrome(&ui, "[data-bm-filter='folder'][data-bm-folder='Projects']")?;
    wait("Projects cards visible for cancel checks", || {
        chrome(&ui, "document.querySelectorAll('.bm-card').length").is_ok_and(|v| v == 5)
    })?;
    let before_cancel = db_bookmarks(&db_path)?;
    let (cx, cy, cw, ch) = rect(&ui, &format!(".bm-card[data-bm-id='{first_id}']"))?;
    let cancel_target = screen_point(
        &ui,
        &ui.chrome.native(),
        (cx + cw * 0.25) as i32,
        (cy + ch / 2.0) as i32,
    )?;
    native_drag(
        &ui,
        &format!(".bm-main[data-id='{third_id}']"),
        cancel_target,
        true,
        |ui| {
            assert_eq!(chrome(ui, "nativeDrag?.kind")?, "bookmark");
            Ok(())
        },
    )?;
    assert_eq!(
        db_bookmarks(&db_path)?,
        before_cancel,
        "Escape cancel must leave DB unchanged"
    );

    let outside = page_point(&ui, 40, 880)?;
    native_drag(
        &ui,
        &format!(".bm-main[data-id='{third_id}']"),
        outside,
        false,
        |ui| {
            assert_eq!(chrome(ui, "nativeDrag?.kind")?, "bookmark");
            Ok(())
        },
    )?;
    assert_eq!(
        db_bookmarks(&db_path)?,
        before_cancel,
        "outside drop must leave DB unchanged"
    );

    click_chrome(&ui, "[data-start='delete-folder']")?;
    wait("Projects deleted before locked Undo retry", || {
        db_bookmarks(&db_path)
            .is_ok_and(|rows| !rows.iter().any(|r| r.2.as_deref() == Some("Projects")))
            && toast_text(&ui)
                .is_some_and(|t| t.contains("Removed folder Projects") && t.contains("Undo"))
    })?;
    let lock_conn = rusqlite::Connection::open(&db_path)?;
    lock_conn.execute_batch("BEGIN IMMEDIATE")?;
    click_chrome(&ui, "#toast button")?;
    wait("retry Undo toast re-offered after SQLite lock", || {
        visible(&ui, "#toast button")
            && toast_text(&ui).is_some_and(|t| {
                t.contains("Could not restore folder Projects") && t.contains("Undo")
            })
    })?;
    lock_conn.execute_batch("ROLLBACK")?;
    drop(lock_conn);
    click_chrome(&ui, "#toast button")?;
    wait("Projects restored after retry Undo", || {
        db_bookmarks(&db_path).is_ok_and(|rows| rows == before_cancel)
    })?;

    println!("PASS folder rename/merge/unfile, bulk-delete+Undo, Undo retry after lock, Delete confirm menu, stepped native drag reorder/folder/unfiled, cancel, and mid-drag deferral.");
    Ok(())
}
