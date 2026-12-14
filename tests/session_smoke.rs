#[path = "common/http.rs"]
mod http;

use std::{io::Write, net::TcpListener, thread};

use anyhow::Result;
use canopy::{
    address::web_url,
    browser::{NavigationTarget, PageInTree, SessionVerb, TreeId, VisitId},
    ui::Ui,
};
use gtk::prelude::*;
use serde_json::json;
use webkit2gtk::WebViewExt;

mod common;
use common::*;

fn open_root(ui: &Ui, url: &str, expected_title: &str) -> Result<(TreeId, VisitId)> {
    ui.pages
        .selected_page()
        .navigate(web_url(url)?, NavigationTarget::Root)?;
    wait(expected_title, || {
        ui.snapshot()
            .is_ok_and(|s| s.current_visit().is_some_and(|v| v.title == expected_title))
            && !ui.pages.selected_page().native.is_loading()
    })?;
    let id = ui.snapshot()?.current.unwrap();
    let tree = ui.pages.read(|b| {
        canopy::forest::ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?)
            .map(|f| f.tree_of(id).unwrap())
    })?;
    Ok((tree, id))
}

fn open_child(ui: &Ui, parent: VisitId, url: &str, expected_title: &str) -> Result<VisitId> {
    ui.pages.go(canopy::pages::Go::Address {
        url: web_url(url)?,
        target: NavigationTarget::ChildOf(parent),
    })?;
    wait(expected_title, || {
        ui.snapshot()
            .is_ok_and(|s| s.current_visit().is_some_and(|v| v.title == expected_title))
            && !ui.pages.selected_page().native.is_loading()
    })?;
    Ok(ui.snapshot()?.current.unwrap())
}

fn sidebar_trails(ui: &Ui, base: &str) -> Result<()> {
    let (tree, root) = open_root(ui, &format!("{base}/maps"), "Page maps")?;
    let mut trail = vec![root];
    for i in 1..=5 {
        let name = format!("transport-connections-and-maps-{i}");
        let page = open_child(
            ui,
            trail[i - 1],
            &format!("{base}/{name}"),
            &format!("Page {name}"),
        )?;
        trail.push(page);
    }
    for page in [root, trail[3]] {
        ui.pages
            .session(SessionVerb::Pin(PageInTree { tree, page }))?;
    }
    let row = |i: usize| format!(".active-row[data-session-page='{}']", trail[i]);
    let gap = |i| format!("{} .skipped", row(i));
    wait("Two folded trails", || {
        text(ui, &gap(3)) == "+2" && text(ui, &gap(5)) == "+1"
    })?;
    ui.pages.selected_page().focus();
    key("F6")?;
    key("Tab")?;
    wait("Focused the current page's gap", || {
        chrome_focused(ui, &gap(5))
    })?;
    key("Return")?;
    wait(
        "Only the chosen trail opens, with focus on its first page",
        || {
            chrome_focused(ui, &format!("{} .page-main", row(4)))
                && !visible(ui, &row(1))
                && visible(ui, &gap(3))
        },
    )?;
    key("Down")?;
    assert!(chrome_focused(ui, &format!("{} .page-main", row(5))));

    ui.window.resize(944, 256);
    let short_outline = r#"(() => {
        const box = document.querySelector('.active-pages-wrap');
        const area = box.getBoundingClientRect();
        const row = box.querySelector('[data-current=true]').getBoundingClientRect();
        return innerHeight === 256 && box.scrollHeight > box.clientHeight
            && area.height >= 2 * row.height && row.top >= area.top && row.bottom <= area.bottom;
    })()"#;
    wait(
        "Short outline scrolls and keeps the current page in view",
        || chrome(ui, short_outline).is_ok_and(|v| v == true),
    )?;
    hover_chrome(ui, &gap(3))?;
    click_chrome(ui, &gap(3))?;
    wait(
        "Center click next to the scrollbar reveals both pages",
        || chrome_focused(ui, &format!("{} .page-main", row(1))) && visible(ui, &row(2)),
    )?;
    assert_eq!(ui.snapshot()?.current, Some(trail[5]));
    ui.window.resize(1200, 800);
    wait("Restored sidebar height", || {
        chrome(ui, "innerHeight").is_ok_and(|h| h == 800)
    })?;

    click_chrome(ui, ".reading-head .tree-header-btn")?;
    type_text("transport")?;
    wait("Page results with no matching trees", || {
        text(ui, ".directory-label b").starts_with("Matching trees")
            && chrome(ui, "document.querySelectorAll('.page-jump').length").is_ok_and(|n| n == 5)
    })?;
    for (i, id) in trail.iter().enumerate().skip(1) {
        let end = format!(".page-jump[data-jump='{id}'] .title-end");
        assert!(text(ui, &end).ends_with(&format!("-{i}")) && rect(ui, &end)?.2 > 0.);
    }
    key("Escape")?;
    key("Escape")?;
    wait("Return to the outline", || {
        visible(ui, "#session-close-tree")
    })?;
    click_chrome(ui, "#session-close-tree")?;
    wait("Closing the last tree leaves History on Start", || {
        visible(ui, "#start-history")
    })?;
    click_chrome(ui, "#start-history")?;
    let entry = format!(".forest-row[data-id='{root}'][aria-selected=true]");
    wait("History has the closed tree", || visible(ui, &entry))?;
    key("Return")?;
    wait("Reopen restores the last visit", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(trail[5])) && visible(ui, &row(5))
    })?;
    hover_chrome(ui, ".reading-head .tree-header-btn")?;
    xdo(&["click", "2"])?;
    wait("Middle-click on the last tree returns to Start", || {
        visible(ui, "#start-history")
    })?;
    println!("PASS local trail expansion, short outline, search suffixes and close to History.");
    Ok(())
}

fn close_detour(ui: &Ui, base: &str, pivot: VisitId) -> Result<()> {
    let head = ui.snapshot()?.current.unwrap();
    let leaf = open_child(ui, head, &format!("{base}/deep"), "Page deep")?;
    let waiting = ui
        .pages
        .plant(Some(pivot), &[web_url(&format!("{base}/waiting"))?])?[0]
        .id;
    let shown = |id| {
        ui.snapshot().is_ok_and(|s| s.current == Some(id))
            && !ui.pages.selected_page().native.is_loading()
            && visible(
                ui,
                &format!("#session-sidebar [data-session-page='{id}'][data-current=true]"),
            )
    };
    wait("Deep branch ready", || shown(leaf))?;
    ui.pages.selected_page().focus();
    key("ctrl+k")?;
    wait("Palette over the deep branch", || visible(ui, "#start"))?;
    key("ctrl+w")?;
    wait("Close dismisses the palette first", || {
        !visible(ui, "#start") && shown(leaf)
    })?;
    key("ctrl+w")?;
    wait("Close advances to the queued sibling", || shown(waiting))?;
    let forest = ui
        .pages
        .read(|b| b.forest(canopy::browser::ForestScope::Open))?;
    assert_eq!(forest.tabs().len(), 2);
    assert!(forest.is_settled(head) && forest.is_settled(leaf));
    assert_eq!(
        forest.standing(pivot),
        Some(canopy::browser::Standing::Pinned)
    );
    assert!(!forest.is_waiting(waiting));
    key("ctrl+shift+t")?;
    wait("Undo returns to the tip of the closed branch", || {
        shown(leaf)
    })?;
    key("ctrl+w")?;
    wait("No unread pages left, return to the pin", || shown(pivot))?;
    key("ctrl+w")?;
    wait("The root stays open", || {
        shown(pivot) && text(ui, "#toast").contains("Ctrl+Shift+W")
    })?;
    let next = ui
        .pages
        .plant(Some(pivot), &[web_url(&format!("{base}/next"))?])?[0]
        .id;
    key("ctrl+w")?;
    wait(
        "At a pivot, keep it and advance to its waiting child",
        || shown(next),
    )?;
    key("ctrl+shift+w")?;
    wait("The whole-tree shortcut switches trees", || {
        ui.pages
            .read(|b| b.forest(canopy::browser::ForestScope::Open))
            .is_ok_and(|f| f.tabs().len() == 1 && f.tree_of(pivot).is_none())
    })?;
    key("ctrl+shift+t")?;
    wait("Undo reopens the tree at the last page", || shown(next))?;
    println!(
        "PASS Ctrl+W closes the trail, keeps the tree, advances to unread pages and supports Undo."
    );
    Ok(())
}

fn main() -> Result<()> {
    let _runtime = common::private_runtime()?;
    let directory = tempfile::tempdir()?;
    start(directory.path())?;

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let Ok(request) = http::request(&mut stream) else {
                continue;
            };
            let request = String::from_utf8_lossy(&request);
            let path = request.split_whitespace().nth(1).unwrap_or("/");
            let name = path.trim_start_matches('/');
            let body = format!("<!doctype html><title>Page {name}</title><h1>{name}</h1>");
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });

    let ui = Ui::new(directory.path())?;
    ui.window.resize(1200, 800);
    ui.window.show_all();
    ready(&ui)?;
    sidebar_trails(&ui, &format!("http://{address}"))?;

    let (tree_a, a_root) = open_root(&ui, &format!("http://{address}/alpha"), "Page alpha")?;
    let a_child = open_child(
        &ui,
        a_root,
        &format!("http://{address}/alpha-child"),
        "Page alpha-child",
    )?;
    let (tree_b, b_root) = open_root(&ui, &format!("http://{address}/beta"), "Page beta")?;

    chrome(&ui, "intent('set-chrome-mode', {mode: 'top'})")?;
    wait("Top chrome mode active", || {
        chrome(&ui, "document.documentElement.dataset.chromeMode").is_ok_and(|v| v == "top")
            && visible(&ui, "#session-top-row")
    })?;

    ui.pages.go(canopy::pages::Go::Visit(a_child))?;
    wait("Tree A active in Top mode", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(a_child))
            && visible(
                &ui,
                &format!("#session-top-row [data-session-page='{a_child}']"),
            )
    })?;

    ui.pages.session(SessionVerb::Pin(PageInTree {
        tree: tree_a,
        page: a_child,
    }))?;
    wait("Pinned chip rendered in Top row", || {
        visible(
            &ui,
            &format!("#session-top-row [data-session-page='{a_child}'][data-pinned='true'] .chip-pin-badge svg"),
        )
    })?;
    assert_eq!(
        chrome(&ui, "sessionUi.renderErrors().length")?,
        json!(0),
        "Pinning a page in Top mode must not throw a render error"
    );

    let tree_a_id = tree_a.root();
    let tree_b_id = tree_b.root();

    ui.pages.go(canopy::pages::Go::Visit(b_root))?;
    wait("Switched to Tree B in Top mode", || {
        chrome(
            &ui,
            &format!(
                "(() => {{ const chips = [...document.querySelectorAll('#session-top-row [data-session-page]')]; return chips.length > 0 && chips.every((el) => el.dataset.tree === '{tree_b_id}'); }})()"
            ),
        )
        .is_ok_and(|v| v == true)
    })?;

    ui.pages.go(canopy::pages::Go::Visit(a_child))?;
    wait("Switched back to Tree A with pinned chip intact", || {
        chrome(
            &ui,
            &format!(
                "(() => {{ const chips = [...document.querySelectorAll('#session-top-row [data-session-page]')]; return chips.length > 0 && chips.every((el) => el.dataset.tree === '{tree_a_id}') && !!document.querySelector('#session-top-row [data-session-page=\"{a_child}\"][data-pinned=\"true\"] .chip-pin-badge svg'); }})()"
            ),
        )
        .is_ok_and(|v| v == true)
    })?;
    assert_eq!(
        chrome(&ui, "sessionUi.renderErrors().length")?,
        json!(0),
        "Switching trees with a pinned page in Top mode must stay error-free"
    );
    println!("PASS pinned chip renders cleanly in Top mode across tree switches.");

    assert_eq!(
        chrome(
            &ui,
            &format!(
                "(() => {{ const saved = S.frame.session; canopy.session({{ open: {{ tree: '{tree_a_id}', pinned: null, list: [] }} }}); const hasErr = document.getElementById('session-top-row').hasAttribute('data-render-error'); const stale = document.querySelectorAll('#session-top-row [data-session-page]').length; const fallback = !!document.querySelector('#session-top-row .session-render-error [data-open-archive=\"{tree_a_id}\"]'); const errCount = sessionUi.renderErrors().length; canopy.session(saved); const recovered = !document.getElementById('session-top-row').hasAttribute('data-render-error') && document.querySelectorAll('#session-top-row [data-session-page]').length > 0; return hasErr && stale === 0 && fallback && errCount === 1 && recovered; }})()"
            ),
        )?,
        json!(true),
        "guarded render boundary must clear stale chips, render fallback, and recover on next valid frame"
    );
    println!("PASS guarded session render boundary clears stale chips and recovers.");

    ui.window.resize(640, 800);
    wait("Top 640px search pill collapses text and shortcut", || {
        chrome(
            &ui,
            "(() => { const pill = document.getElementById('search-pill'); const span = pill.querySelector('span'); const kbd = pill.querySelector('kbd'); return window.innerWidth <= 650 && pill.getBoundingClientRect().width <= 32 && getComputedStyle(span).display === 'none' && getComputedStyle(kbd).display === 'none'; })()",
        )
        .is_ok_and(|v| v == true)
    })?;
    println!("PASS Top search pill collapses cleanly to an icon button at 640px.");

    chrome(&ui, "intent('set-chrome-mode', {mode: 'left'})")?;
    wait("Left 640px search pill keeps address text readable", || {
        chrome(
            &ui,
            "(() => { const pill = document.getElementById('search-pill'); const span = pill.querySelector('span'); const kbd = pill.querySelector('kbd'); return document.documentElement.dataset.chromeMode === 'left' && getComputedStyle(span).display !== 'none' && getComputedStyle(kbd).display === 'none'; })()",
        )
        .is_ok_and(|v| v == true)
    })?;
    println!("PASS Left search pill keeps address text visible at 640px.");

    ui.window.resize(1200, 800);
    wait("Left docked sidebar open at 1200px", || {
        visible(
            &ui,
            &format!("#session-sidebar[data-placement='docked'] [data-session-page='{a_child}']"),
        )
    })?;

    let row_sel = format!("#session-sidebar [data-session-page='{a_child}']");
    let put_away_sel = format!("#session-sidebar [data-session-archive='{a_child}']");
    assert_eq!(
        chrome(
            &ui,
            &format!("document.querySelector({put_away_sel:?})?.title ?? ''")
        )?,
        json!("Put away · stays in Whole tree")
    );
    hover_chrome(&ui, &row_sel)?;
    wait("Put away button interactive on hovered pinned row", || {
        chrome(
            &ui,
            &format!(
                "(() => {{ const el = document.querySelector({put_away_sel:?}); return !!el && getComputedStyle(el).pointerEvents !== 'none'; }})()"
            ),
        )
        .is_ok_and(|v| v == true)
    })?;
    let pin = format!("{row_sel} [data-session-pin]");
    let center = chrome_point(&ui, &pin)?;
    click_at(center.0, center.1)?;
    wait("Unpin from the row", || {
        visible(&ui, &format!("{row_sel}[data-pinned=false]"))
    })?;
    assert_eq!(chrome_point(&ui, &pin)?, center);
    click_at(center.0, center.1)?;
    wait("The same spot pins the page again", || {
        visible(&ui, &format!("{row_sel}[data-pinned=true]"))
    })?;
    assert_eq!(chrome_point(&ui, &pin)?, center);
    click_chrome(&ui, &put_away_sel)?;
    wait("Put away toast with Undo appears", || {
        toast_text(&ui).is_some_and(|t| t.contains("Put away ‘Page alpha-child’"))
            && visible(&ui, "#toast button")
            && !visible(&ui, &row_sel)
    })?;
    click_chrome(&ui, "#toast button")?;
    wait("Undo restores put-away pinned row to its slot", || {
        visible(
            &ui,
            &format!(
                "#session-sidebar .active-list [data-session-page='{a_child}'][data-pinned='true']"
            ),
        )
    })?;
    println!("PASS putting away a pinned page offers Undo and restores it to its slot.");

    let tree_b_header = format!(".tree-list [data-session-tree='{tree_b_id}']");
    let tree_b_close = format!(".tree-list [data-close-tree='{tree_b_id}']");
    assert!(visible(&ui, &tree_b_close));
    hover_chrome(&ui, &tree_b_header)?;
    xdo(&["click", "2"])?;
    wait("Middle-click closes only the background tree", || {
        !visible(&ui, &tree_b_header)
            && toast_text(&ui).is_some_and(|t| t.contains("Page beta"))
            && ui.snapshot().is_ok_and(|s| s.current == Some(a_child))
    })?;
    key("ctrl+shift+t")?;
    wait("Undo reopens Beta at its last visit", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(b_root)) && visible(&ui, &tree_b_close)
    })?;
    click_chrome(&ui, &tree_b_close)?;
    wait("Close on the current tree row returns to Alpha", || {
        !visible(&ui, &tree_b_header)
            && ui.snapshot().is_ok_and(|s| s.current == Some(a_child))
            && visible(&ui, "#toast button")
    })?;
    click_chrome(&ui, "#toast button")?;
    wait("Undo restores the closed row", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(b_root)) && visible(&ui, &tree_b_header)
    })?;
    click_chrome(
        &ui,
        &format!(".tree-list [data-session-tree='{tree_a_id}']"),
    )?;
    wait("Back on Alpha", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(a_child)) && visible(&ui, &row_sel)
    })?;
    println!("PASS Middle-click and Close target one sidebar tree and support Undo.");

    hover_chrome(&ui, &tree_b_header)?;
    xdo(&["click", "3"])?;
    wait("Tree context menu shows header and unified labels", || {
        visible(&ui, "#popover .node-menu-title")
            && visible(&ui, "#popover [data-tab-action='settle']")
    })?;
    assert!(
        text(&ui, "#popover .node-menu-title").contains("Page beta"),
        "Tree menu header must show the tree's full title"
    );
    assert_eq!(
        chrome(
            &ui,
            "[...document.querySelectorAll('#popover [data-tab-action]')].map((el) => el.textContent).join('\\n')"
        )?,
        json!("Pin tree\nSave for later\nRename\nAdd a note\nMute tree\nPut away tree\nDelete tree")
    );
    key("Escape")?;
    wait("Tree context menu closed", || !visible(&ui, "#popover"))?;

    page_menu(&ui, &row_sel)?;
    assert!(
        text(&ui, "#popover .node-menu-title").contains("Page alpha-child"),
        "Node context menu header must show the full page label"
    );
    key("Escape")?;
    wait("Node context menu closed", || !visible(&ui, "#popover"))?;
    println!("PASS tree and node context menus show full headers and unified removal labels.");

    assert_eq!(
        chrome(
            &ui,
            "document.querySelectorAll('#session-sidebar [role=\"button\"], #session-top-row [role=\"button\"]').length"
        )?,
        json!(0),
        "Session page rows must use native sibling <button> triggers, never [role=button] wrappers"
    );
    assert_eq!(
        chrome(
            &ui,
            "document.querySelectorAll('#session-sidebar .session-sidebar-scroll [tabindex=\"0\"]').length"
        )?,
        json!(1),
        "Left sidebar must expose exactly one roving tab stop at rest"
    );
    assert_eq!(
        chrome(
            &ui,
            &format!(
                "(() => {{ const exp = document.querySelector('.reading-head [data-session-tree=\"{tree_a_id}\"]'); const col = document.querySelector('.tree-list [data-session-tree=\"{tree_b_id}\"]'); const controls = exp?.getAttribute('aria-controls'); return exp?.getAttribute('aria-expanded') === 'true' && !!controls && !!document.getElementById(controls) && !!col && !col?.hasAttribute('aria-controls'); }})()"
            ),
        )?,
        json!(true),
        "Expanded tree header must set aria-controls to a live panel and collapsed header must omit it"
    );

    let a_child2 = open_child(
        &ui,
        a_root,
        &format!("http://{address}/alpha-child-2"),
        "Page alpha-child-2",
    )?;
    let a_child3 = open_child(
        &ui,
        a_root,
        &format!("http://{address}/alpha-child-3"),
        "Page alpha-child-3",
    )?;
    ui.pages.session(SessionVerb::Pin(PageInTree {
        tree: tree_a,
        page: a_child2,
    }))?;
    wait("Two pinned rows visible in the outline", || {
        chrome(
            &ui,
            "document.querySelectorAll('#session-sidebar .active-row[data-pinned=true] .page-main').length === 2",
        )
        .is_ok_and(|v| v == true)
    })?;

    assert_eq!(
        chrome(
            &ui,
            "(() => { const cards = [...document.querySelectorAll('#session-sidebar .active-row[data-pinned=true] .page-main')]; cards[0].focus(); const actionsEnabled = [...cards[0].closest('.active-row').querySelectorAll('.row-action')].every((b) => b.tabIndex === 0); const otherDisabled = [...cards[1].closest('.active-row').querySelectorAll('.row-action')].every((b) => b.tabIndex === -1); const rects = [...cards[0].closest('.active-row').querySelectorAll('.row-action')].map((b) => b.getBoundingClientRect()); const hitOk = rects.length === 2 && rects.every((r) => r.width >= 24 && r.height >= 24); cards[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true })); const nextPin = document.activeElement === cards[1]; cards[1].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true })); const previousPin = document.activeElement === cards[0]; cards[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true })); const movedDown = !!document.activeElement?.closest('.active-row'); document.activeElement?.blur(); const restStops = document.querySelectorAll('#session-sidebar .session-sidebar-scroll [tabindex=\"0\"]').length; return actionsEnabled && otherDisabled && hitOk && nextPin && previousPin && movedDown && restStops === 1; })()"
        )?,
        json!(true),
        "inline pinned row arrow navigation, sibling action reachability, 24x24px hit targets, and roving stop must hold"
    );
    println!("PASS Left sidebar sibling buttons, inline pinned row arrows, 24px targets, and aria-controls.");

    chrome(&ui, "intent('set-chrome-mode', {mode: 'top'})")?;
    ui.window.resize(520, 800);
    wait("Top mode overflow button visible at 520px", || {
        visible(&ui, "#session-top-overflow")
    })?;
    assert_eq!(
        chrome(
            &ui,
            "document.querySelectorAll('#session-top-row [role=\"button\"]').length === 0 && document.querySelectorAll('#session-top-row [tabindex=\"0\"]').length === 1"
        )?,
        json!(true),
        "Top row must have zero [role=button] elements and one roving tab stop"
    );
    assert_eq!(
        chrome(
            &ui,
            "document.getElementById('session-top-overflow')?.getAttribute('aria-expanded')"
        )?,
        json!("false")
    );
    click_chrome(&ui, "#session-top-overflow")?;
    wait("Top overflow popover open with aria-expanded=true", || {
        visible(&ui, "#popover .session-overflow-row .page-main")
            && chrome(
                &ui,
                "document.getElementById('session-top-overflow')?.getAttribute('aria-expanded')",
            )
            .is_ok_and(|v| v == "true")
    })?;
    key("Escape")?;
    wait(
        "Top overflow popover closed with aria-expanded=false",
        || {
            !visible(&ui, "#popover")
            && chrome(
                &ui,
                "document.getElementById('session-top-overflow')?.getAttribute('aria-expanded')",
            )
            .is_ok_and(|v| v == "false")
        },
    )?;
    println!("PASS Top mode roving focus and #session-top-overflow aria-expanded.");

    ui.window.resize(1200, 800);
    wait("Top mode resized back to 1200px", || {
        chrome(&ui, "window.innerWidth >= 1100").is_ok_and(|v| v == true)
    })?;
    chrome(&ui, "canopy.newTree()")?;
    wait("Start surface visible", || visible(&ui, "#start"))?;
    key("Escape")?;
    wait(
        "Escape from Start restores reading surface and page focus",
        || {
            !visible(&ui, "#start")
                && ui.pages.selected_page().native.has_focus()
                && chrome(&ui, "document.activeElement === document.body").is_ok_and(|v| v == true)
        },
    )?;
    println!("PASS Escape from Start returns focus cleanly to the page.");

    assert_eq!(
        chrome(
            &ui,
            "(() => { const text = document.querySelector('#search-pill span')?.textContent ?? ''; const whole = document.querySelector('#session-top-row .whole-tree-btn.inline-chip'); const rowRect = document.getElementById('session-top-row').getBoundingClientRect(); const chips = [...document.querySelectorAll('#session-top-row .top-page-chip')]; const lastChip = chips.at(-1)?.getBoundingClientRect(); const wholeRect = whole?.getBoundingClientRect(); const badge = Number(whole?.querySelector('.tree-count-badge')?.textContent); const expectedTotal = S.frame.session.open.whole.pages; return text.includes('127.0.0.1') && text.includes('Page alpha') && !!wholeRect && !!lastChip && wholeRect.left >= lastChip.right && Math.abs(rowRect.right - wholeRect.right) <= 16 && badge === expectedTotal && expectedTotal >= 4; })()"
        )?,
        json!(true),
        "Top search pill must show host · title and Whole tree must sit at the trailing edge with total page count"
    );
    println!("PASS Top search pill shows host · title and Whole tree sits at trailing edge with total count.");

    ui.pages.plant(
        Some(a_root),
        &[web_url(&format!("http://{address}/alpha-waiting"))?],
    )?;
    chrome(&ui, &format!("treeAct('{tree_a_id}', 'pin')"))?;
    ui.pages.go(canopy::pages::Go::Visit(b_root))?;
    ui.window.resize(520, 800);
    wait("Top icon-only tab renders visible 7px waiting dot", || {
        chrome(
            &ui,
            &format!(
                "(() => {{ const tab = document.querySelector('#tab-row .tab[data-id=\"{tree_a_id}\"].icon-only'); const pill = tab?.querySelector(':scope > .wait-pill'); if (!pill) return false; const r = pill.getBoundingClientRect(); return getComputedStyle(pill).display !== 'none' && Math.round(r.width) === 7 && Math.round(r.height) === 7; }})()"
            ),
        )
        .is_ok_and(|v| v == true)
    })?;
    println!("PASS Top icon-only tab renders a 7px green waiting dot.");

    chrome(&ui, "intent('set-chrome-mode', {mode: 'left'})")?;
    chrome(&ui, "intent('set-column-rest', {rest: 'rail'})")?;
    wait(
        "Left Rail header renders visible 7px waiting dot without active count",
        || {
            chrome(
            &ui,
            &format!(
                "(() => {{ const sb = document.getElementById('session-sidebar'); const pill = sb.querySelector('[data-session-tree=\"{tree_a_id}\"] > .wait-pill'); if (sb.dataset.placement !== 'rail' || !pill) return false; const r = pill.getBoundingClientRect(); return getComputedStyle(pill).display !== 'none' && Math.round(r.width) === 7 && Math.round(r.height) === 7 && sb.querySelectorAll('.tree-active-count').length === 0; }})()"
            ),
        )
        .is_ok_and(|v| v == true)
        },
    )?;
    println!("PASS Left Rail header renders a 7px waiting dot and omits noisy active counts.");

    hover_chrome(&ui, ".tree-rail button")?;
    wait(
        "Tree names line up with rail icons when all rows fit",
        || {
            chrome(&ui, r#"(() => {
            const buttons = [...document.querySelectorAll('.tree-rail button')];
            const rows = [...document.querySelectorAll('.tree-list .tree-header-btn')];
            const center = el => { const r = el.getBoundingClientRect(); return r.top + r.height / 2; };
            return rows.length === 2 && buttons.length === rows.length && rows.every((row, i) =>
                row.dataset.sessionTree === buttons[i].dataset.sessionTree && center(row) === center(buttons[i]));
        })()"#).is_ok_and(|v| v == true)
        },
    )?;
    click_chrome(&ui, ".directory-toggle")?;
    wait("The rail header opens tree search", || {
        visible(&ui, "#directory-search")
    })?;
    key("Escape")?;
    hover_chrome(&ui, "#search-pill")?;

    ui.window.resize(1200, 800);
    chrome(&ui, "intent('set-column-rest', {rest: 'open'})")?;
    ui.pages.go(canopy::pages::Go::Visit(a_child3))?;
    let a_grandchild = open_child(
        &ui,
        a_child3,
        &format!("http://{address}/alpha-grandchild"),
        "Page alpha-grandchild",
    )?;
    ui.pages.session(SessionVerb::Unpin(PageInTree {
        tree: tree_a,
        page: a_child2,
    }))?;
    wait(
        "Docked sidebar keeps pins in the outline and compresses the trail",
        || {
            chrome(&ui, &format!(
            r#"(() => {{
              const sb = document.getElementById('session-sidebar');
              const here = sb.querySelector('[data-session-page="{a_grandchild}"]');
              return sb.dataset.placement === 'docked' && !!sb.querySelector('#session-brand-btn svg.icon')
                && sb.querySelectorAll('.active-list [data-pinned=true].active-row').length === 1
                && !!here?.querySelector('.page-guide') && !!here.querySelector('.skipped');
            }})()"#
        )).is_ok_and(|v| v == true)
        },
    )?;
    click_chrome(&ui, ".pin-filter")?;
    wait("Pins filter keeps current page", || {
        chrome(&ui,"document.querySelectorAll('#session-sidebar .active-row').length === 2 && !!document.querySelector('.active-row[data-current=true]')").is_ok_and(|v| v == true)
    })?;
    click_chrome(&ui, ".pin-filter")?;
    click_chrome(
        &ui,
        &format!("#session-sidebar [data-session-page='{a_grandchild}'] .skipped"),
    )?;
    let parent = format!("#session-sidebar [data-session-page='{a_child3}'] .page-main");
    wait("Expanding the trail shows the skipped parent", || {
        visible(&ui, &parent)
    })?;
    click_chrome(&ui, &parent)?;
    wait("Selecting a skipped page opens the exact visit", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(a_child3))
    })?;
    println!("PASS inline pins, current page filter and expandable trail.");

    ui.pages.go(canopy::pages::Go::Visit(b_root))?;
    wait("Root page in Tree B renders at indent 0", || {
        chrome(
            &ui,
            &format!(
                "document.querySelector('#session-sidebar [data-session-page=\"{b_root}\"]')?.dataset.indent === '0'"
            ),
        )
        .is_ok_and(|v| v == true)
    })?;
    println!("PASS Root page renders at indent 0.");

    let other = format!(".tree-list [data-session-tree='{tree_a_id}']");
    wait(
        "Tree switcher previews the resting page while reading",
        || {
            visible(&ui, &format!("{other} .tree-sites .fav"))
                && text(&ui, &format!("{other} .tree-caption small")).contains("alpha-child-3")
                && !visible(&ui, "#directory-search")
        },
    )?;
    hover_chrome(&ui, &other)?;
    let preview_pin = format!("#session-preview [data-jump='{a_child}']");
    wait("Other tree preview includes a pinned page", || {
        visible(&ui, &preview_pin)
    })?;
    assert_eq!(ui.snapshot()?.current, Some(b_root));
    click_chrome(&ui, &preview_pin)?;
    wait("Preview jumps to the pin", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(a_child))
    })?;
    click_chrome(&ui, ".directory-toggle")?;
    chrome(&ui, "(() => { const q = document.getElementById('directory-search'); q.value='beta'; q.dispatchEvent(new Event('input')); })()")?;
    let hit = format!("#session-sidebar [data-jump='{b_root}']");
    wait("Search finds a page across trees", || visible(&ui, &hit))?;
    click_chrome(&ui, &hit)?;
    wait("Search jumps straight to the visit", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(b_root))
    })?;
    click_chrome(&ui, "#session-page-pin")?;
    wait("Pin from toolbar", || {
        visible(&ui, "#session-page-pin[aria-pressed=true]")
    })?;
    click_chrome(&ui, "#session-new-branch")?;
    wait("New branch uses the start page", || {
        visible(&ui, "#palette-context .branch-source")
            && chrome_focused(&ui, "#start-search")
            && visible(&ui, ".bm-band")
    })?;
    type_text(&format!("http://{address}/independent"))?;
    key("Return")?;
    wait(
        "Branch stays in the same tree with its own Back boundary",
        || {
            ui.snapshot().is_ok_and(|s| {
                s.current_visit().is_some_and(|v| {
                    v.title == "Page independent"
                        && v.parent == Some(b_root)
                        && v.navigation_parent().is_none()
                })
            })
        },
    )?;
    wait("Independent page starts at the top level", || {
        visible(&ui, "#session-sidebar [data-current=true][data-indent='0']")
    })?;
    click_chrome(&ui, "#session-new-branch")?;
    let from_pin = format!("#palette-context [data-parent='{b_root}']");
    wait("Pinned page offered as a branch origin", || {
        visible(&ui, &from_pin)
    })?;
    click_chrome(&ui, &from_pin)?;
    type_text(&format!("http://{address}/from-pin"))?;
    key("Return")?;
    wait(
        "Growing from a pin leaves the original pin as the parent",
        || {
            ui.snapshot().is_ok_and(|s| {
                s.current_visit().is_some_and(|v| {
                    v.title == "Page from-pin" && v.navigation_parent() == Some(b_root)
                })
            })
        },
    )?;
    click_chrome(&ui, "#session-new-tree")?;
    wait("New tree goes to Start", || visible(&ui, "#start-search"))?;
    key("Escape")?;
    wait("Returning from Start keeps the same page", || {
        visible(&ui, "#session-sidebar .active-row[data-current=true]")
            && ui.snapshot().is_ok_and(|s| {
                s.current_visit()
                    .is_some_and(|v| v.title == "Page from-pin")
            })
    })?;
    println!("PASS tree preview, page search, toolbar pin and both branch origins.");
    close_detour(&ui, &format!("http://{address}"), b_root)?;

    let extra = (0..18)
        .map(|i| web_url(&format!("http://{address}/extra-{i}")))
        .collect::<Result<Vec<_>>>()?;
    let planted = ui.pages.plant(None, &extra)?;
    wait(
        "All 20 trees available alongside the current outline",
        || {
            chrome(
                &ui,
                "document.querySelectorAll('.tree-list [data-session-tree]').length",
            )
            .is_ok_and(|v| v == 20)
        },
    )?;
    let switcher_above_outline = r#"(() => {
        const panel = document.querySelector('.session-sidebar-scroll').getBoundingClientRect();
        const trees = document.querySelector('.open-trees').getBoundingClientRect();
        const outline = document.querySelector('.reading-tree').getBoundingClientRect();
        return trees.top === panel.top && trees.bottom <= outline.top
            && trees.height > 0 && outline.height > trees.height;
    })()"#;
    assert_eq!(chrome(&ui, switcher_above_outline)?, true);
    ui.window.resize(944, 256);
    let short_sidebar = r#"(() => {
        const search = document.querySelector('.directory-toggle').getBoundingClientRect();
        const close = document.querySelector('#session-close-tree').getBoundingClientRect();
        const row = document.querySelector('.active-row[data-current=true]').getBoundingClientRect();
        const history = document.querySelector('#session-history').getBoundingClientRect();
        return innerHeight === 256 && search.height > 0 && search.bottom <= close.top
            && close.bottom <= row.top && row.height > 0 && row.bottom <= history.top;
    })()"#;
    wait(
        "A short sidebar keeps the search heading clear of Close tree",
        || chrome(&ui, short_sidebar).is_ok_and(|v| v == true),
    )?;
    ui.window.resize(1200, 800);
    wait("Open trees list restored", || visible(&ui, ".tree-list"))?;
    let target = planted[10].id;
    let switch_to = format!(".tree-list [data-session-tree='{target}']");
    let top = chrome(
        &ui,
        &format!(
            r#"(() => {{
        const row = document.querySelector({switch_to:?});
        row.scrollIntoView({{block: 'center'}});
        return row.getBoundingClientRect().top;
    }})()"#
        ),
    )?;
    click_chrome(&ui, &switch_to)?;
    wait(
        "One click switches trees and keeps the selected row in place",
        || {
            ui.snapshot().is_ok_and(|s| s.current == Some(target))
                && visible(&ui, &format!("{switch_to}[aria-current=true]"))
                && chrome(
                    &ui,
                    &format!("document.querySelector({switch_to:?}).getBoundingClientRect().top"),
                )
                .is_ok_and(|y| y == top)
        },
    )?;
    click_chrome(&ui, ".directory-toggle")?;
    wait("Tree directory opens", || visible(&ui, "#directory-search"))?;
    key("Escape")?;
    wait("Directory preserves the list position", || {
        visible(&ui, &switch_to)
            && chrome(
                &ui,
                &format!("document.querySelector({switch_to:?}).getBoundingClientRect().top"),
            )
            .is_ok_and(|y| y == top)
    })?;
    println!("PASS switching in a scrolled list of 20 open trees keeps targets in place.");

    chrome(&ui, "intent('set-column-rest', {rest: 'hidden'})")?;
    wait(
        "Left Hidden mode shows #column-toggle with Show sidebar label",
        || {
            chrome(
            &ui,
            "(() => { const btn = document.getElementById('column-toggle'); return !!btn && !btn.hidden && btn.getAttribute('aria-expanded') === 'false' && btn.getAttribute('aria-label') === 'Show sidebar'; })()",
        )
        .is_ok_and(|v| v == true)
        },
    )?;
    click_chrome(&ui, "#column-toggle")?;
    wait(
        "HiddenOverlay opens below toolbar and flips #column-toggle label",
        || {
            chrome(
            &ui,
            "(() => { const sb = document.getElementById('session-sidebar'); const btn = document.getElementById('column-toggle'); return !sb.hidden && sb.dataset.placement === 'hiddenOverlay' && btn.getAttribute('aria-expanded') === 'true' && btn.getAttribute('aria-label') === 'Hide sidebar'; })()",
        )
        .is_ok_and(|v| v == true)
        },
    )?;
    assert_eq!(
        chrome(
            &ui,
            "(() => { const sb = document.getElementById('session-sidebar'); const sbRect = sb.getBoundingClientRect(); const pillRect = document.getElementById('search-pill').getBoundingClientRect(); const intersects = sbRect.left < pillRect.right && pillRect.left < sbRect.right && sbRect.top < pillRect.bottom && pillRect.top < sbRect.bottom; const hitOk = ['#column-toggle', '#nav-back', '#nav-forward', '#search-pill'].every((sel) => { const el = document.querySelector(sel); const r = el.getBoundingClientRect(); const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return !!hit && (hit === el || el.contains(hit)) && !sb.contains(hit); }); return !intersects && hitOk; })()"
        )?,
        json!(true),
        "HiddenOverlay must sit below #tabs so #column-toggle, #nav-back, #nav-forward, and #search-pill stay unobstructed"
    );
    println!(
        "PASS HiddenOverlay sits below the toolbar and keeps all toolbar controls unobstructed."
    );

    let (page_x, page_y) = page_point(&ui, 500, 300)?;
    move_to(page_x, page_y)?;
    ui.window.resize(1200, 550);
    chrome(&ui, "intent('set-column-rest', {rest: 'rail'})")?;
    wait("Left Rail mode active", || {
        chrome(
            &ui,
            "innerHeight === 550 && document.getElementById('session-sidebar')?.dataset.placement === 'rail'",
        )
        .is_ok_and(|v| v == true)
    })?;
    let rail_target = planted[13].id;
    let shortcut = format!(".tree-rail [data-session-tree='{rail_target}']");
    let rail_position = r#"(() => {
        const rail = document.querySelector('.tree-rail');
        const rect = window.railTarget.getBoundingClientRect();
        const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
        return [rail.scrollTop, rect.x, rect.y, window.railTarget.contains(hit)];
    })()"#;
    chrome(&ui, &format!(
        "(window.railTarget = document.querySelector({shortcut:?}), window.railTarget.scrollIntoView({{block: 'center'}}), true)"
    ))?;
    let initial = chrome(&ui, rail_position)?;
    assert!(initial[0].as_f64().unwrap() > 0. && initial[3] == true);
    let allocation = ui.pages.selected_page().native.allocation();
    let (x, y) = chrome_point(&ui, &shortcut)?;
    move_to(x, y)?;
    wait("RailOverlay opens below toolbar", || {
        chrome(
            &ui,
            "document.getElementById('session-sidebar')?.dataset.placement === 'railOverlay'",
        )
        .is_ok_and(|v| v == true)
    })?;
    assert_eq!(
        chrome(
            &ui,
            "(() => { const sb = document.getElementById('session-sidebar'); const sbRect = sb.getBoundingClientRect(); const pillRect = document.getElementById('search-pill').getBoundingClientRect(); const intersects = sbRect.left < pillRect.right && pillRect.left < sbRect.right && sbRect.top < pillRect.bottom && pillRect.top < sbRect.bottom; const hitOk = ['#nav-back', '#nav-forward', '#search-pill'].every((sel) => { const el = document.querySelector(sel); const r = el.getBoundingClientRect(); const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return !!hit && (hit === el || el.contains(hit)) && !sb.contains(hit); }); return !intersects && hitOk; })()"
        )?,
        json!(true),
        "RailOverlay must sit below #tabs so #nav-back, #nav-forward, and #search-pill stay unobstructed"
    );
    assert_eq!(chrome(&ui, rail_position)?, initial);
    assert_eq!(ui.pages.selected_page().native.allocation(), allocation);
    assert_eq!(rect(&ui, "#session-sidebar")?.2, 308.);
    assert_eq!(rect(&ui, ".session-sidebar-scroll")?.0, 44.);
    assert_eq!(chrome(&ui, switcher_above_outline)?, true);
    let list_icon = ".tree-list .tree-sites > .fav";
    assert!(visible(&ui, list_icon));
    chrome(&ui, "(() => { const list = document.querySelector('.tree-list'); list.scrollTop = document.querySelector('.tree-rail').scrollTop; })()")?;
    wait("Aligned names share the site icon in the rail", || {
        !visible(&ui, list_icon)
    })?;
    chrome(&ui, "(document.querySelector('.tree-list').scrollTop = 0)")?;
    wait("Scrolling the names restores their own site icons", || {
        visible(&ui, list_icon)
    })?;
    assert_eq!(chrome(&ui, rail_position)?, initial);
    click_at(x, y)?;
    wait(
        "Click at the original rail point opens the same tree",
        || {
            ui.snapshot().is_ok_and(|s| s.current == Some(rail_target))
                && visible(&ui, &format!("{shortcut}[aria-current]"))
        },
    )?;
    assert_eq!(chrome(&ui, rail_position)?, initial);
    move_to(page_x, page_y)?;
    wait("Rail closes without moving the button", || {
        !visible(&ui, ".session-sidebar-scroll")
            && chrome(&ui, rail_position).is_ok_and(|pos| pos == initial)
    })?;
    ui.pages.go(canopy::pages::Go::Visit(a_child3))?;
    wait("First tree highlighted in rail", || {
        visible(
            &ui,
            &format!(".tree-rail [data-session-tree='{tree_a_id}'][aria-current]"),
        )
    })?;
    // A fast click focuses the chrome before pointerdown while the current tree is offscreen.
    chrome(&ui, "(railTarget.scrollIntoView({block:'center'}), true)")?;
    assert_eq!(chrome(&ui, rail_position)?, initial);
    xdo(&[
        "mousemove",
        "--sync",
        &x.to_string(),
        &y.to_string(),
        "click",
        "1",
    ])?;
    wait(
        "Focusing chrome preserves the tree under a fast click",
        || {
            ui.snapshot().is_ok_and(|s| s.current == Some(rail_target))
                && visible(&ui, &format!("{shortcut}[aria-current]"))
        },
    )?;
    assert_eq!(chrome(&ui, rail_position)?, initial);
    move_to(page_x, page_y)?;
    ui.window.resize(1200, 800);
    println!("PASS A scrolled rail keeps the same target and page geometry through hover, click and collapse.");

    chrome(&ui, "intent('set-chrome-mode', {mode: 'top'})")?;
    wait("Top mode active with saved rail rest", || {
        chrome(
            &ui,
            "document.documentElement.dataset.chromeMode === 'top' && S.layout?.column?.rest === 'rail'",
        )
        .is_ok_and(|v| v == true)
    })?;
    click_chrome(&ui, "#settings-button")?;
    wait("Settings popover open in Top mode", || {
        visible(&ui, "#popover [data-key='column']")
    })?;
    assert_eq!(
        chrome(
            &ui,
            "(() => { const row = document.querySelector('#popover [data-key=\"column\"]'); const detail = document.getElementById('column-detail')?.textContent ?? ''; const btns = [...row.querySelectorAll('[data-column-rest]')]; const allDisabled = btns.length === 3 && btns.every((b) => b.disabled); const railPressed = row.querySelector('[data-column-rest=\"rail\"]')?.getAttribute('aria-pressed') === 'true'; return row.getAttribute('aria-disabled') === 'true' && detail === 'Left layout only' && allDisabled && railPressed; })()"
        )?,
        json!(true),
        "Settings in Top mode must keep Sidebar row visible, disable buttons, show Left layout only, and preserve saved rest"
    );
    key("Escape")?;
    wait("Settings popover closed after Top check", || {
        !visible(&ui, "#popover")
    })?;
    println!("PASS Settings in Top mode disables Sidebar row with Left layout only while preserving saved rest.");

    chrome(&ui, "intent('set-chrome-mode', {mode: 'left'})")?;
    chrome(&ui, "intent('set-column-rest', {rest: 'open'})")?;
    ui.window.resize(820, 700);
    wait(
        "Narrow Left mode with Open saved falls back to rail",
        || {
            chrome(
            &ui,
            "(() => { const sb = document.getElementById('session-sidebar'); return document.documentElement.dataset.chromeMode === 'left' && window.innerWidth < 900 && sb?.dataset.placement === 'rail' && S.layout?.column?.rest === 'open' && S.layout?.column?.widthForcedRail === true; })()",
        )
        .is_ok_and(|v| v == true)
        },
    )?;
    assert!(
        chrome(
            &ui,
            "document.getElementById('session-rail-toggle')?.title ?? ''"
        )?
        .as_str()
        .unwrap_or("")
        .contains("rail below 900 px"),
        "Rail toggle button must disclose the 900 px rail threshold when width-forced"
    );
    click_chrome(&ui, "#settings-button")?;
    wait("Settings popover open in narrow Left mode", || {
        visible(&ui, "#popover #column-detail")
    })?;
    assert_eq!(
        chrome(
            &ui,
            "(() => { const row = document.querySelector('#popover [data-key=\"column\"]'); const detail = document.getElementById('column-detail')?.textContent ?? ''; const btns = [...row.querySelectorAll('[data-column-rest]')]; const allEnabled = btns.length === 3 && btns.every((b) => !b.disabled); const openPressed = row.querySelector('[data-column-rest=\"open\"]')?.getAttribute('aria-pressed') === 'true'; return detail === 'Rail below 900 px' && allEnabled && openPressed; })()"
        )?,
        json!(true),
        "Settings in narrow Left mode with Open saved must display Rail below 900 px while keeping Open pressed"
    );
    key("Escape")?;
    wait("Settings popover closed after narrow Left check", || {
        !visible(&ui, "#popover")
    })?;
    println!("PASS Narrow Left mode with Open saved shows Rail below 900 px in Settings and rail toggle.");

    chrome(&ui, "intent('trees-help', {show: true})")?;
    wait("Start How trees work card visible with Left copy", || {
        visible(&ui, "#trees-help")
            && text(&ui, "#trees-help").contains("The sidebar shows your current tree")
            && chrome(
                &ui,
                "document.querySelectorAll('#trees-help .help-legend-mark').length",
            )
            .is_ok_and(|v| v == 2)
    })?;
    chrome(&ui, "intent('set-chrome-mode', {mode: 'top'})")?;
    wait("How trees work card updates live to Top copy", || {
        text(&ui, "#trees-help").contains("Open trees sit along the top bar")
            && chrome(
                &ui,
                "document.querySelectorAll('#trees-help li:first-child .help-drawing svg rect').length === 3",
            )
            .is_ok_and(|v| v == true)
    })?;
    chrome(&ui, "intent('set-chrome-mode', {mode: 'left'})")?;
    wait("How trees work card switches back to Left copy", || {
        text(&ui, "#trees-help").contains("The sidebar shows your current tree")
    })?;
    println!("PASS Start How trees work card switches live between Left and Top copy.");

    ui.window.close();
    Ok(())
}
