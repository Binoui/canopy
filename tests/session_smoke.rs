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
                "(() => {{ const saved = S.frame.session; canopy.session({{ trees: saved.trees, open: {{ tree: '{tree_a_id}', pinned: null, list: [] }} }}); const hasErr = document.getElementById('session-top-row').hasAttribute('data-render-error'); const stale = document.querySelectorAll('#session-top-row [data-session-page]').length; const fallback = !!document.querySelector('#session-top-row .session-render-error [data-open-archive=\"{tree_a_id}\"]'); const errCount = sessionUi.renderErrors().length; canopy.session(saved); const recovered = !document.getElementById('session-top-row').hasAttribute('data-render-error') && document.querySelectorAll('#session-top-row [data-session-page]').length > 0; return hasErr && stale === 0 && fallback && errCount === 1 && recovered; }})()"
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

    let card_sel = format!("#session-sidebar [data-session-page='{a_child}']");
    let put_away_sel = format!("#session-sidebar [data-session-archive='{a_child}']");
    assert_eq!(
        chrome(
            &ui,
            &format!("document.querySelector({put_away_sel:?})?.title ?? ''")
        )?,
        json!("Put away · stays in Whole tree")
    );
    hover_chrome(&ui, &card_sel)?;
    wait("Put away button interactive on hovered pinned card", || {
        chrome(
            &ui,
            &format!(
                "(() => {{ const el = document.querySelector({put_away_sel:?}); return !!el && getComputedStyle(el).pointerEvents !== 'none'; }})()"
            ),
        )
        .is_ok_and(|v| v == true)
    })?;
    click_chrome(&ui, &put_away_sel)?;
    wait("Put away toast with Undo appears", || {
        toast_text(&ui).is_some_and(|t| t.contains("Put away ‘Page alpha-child’"))
            && visible(&ui, "#toast button")
            && !visible(&ui, &card_sel)
    })?;
    click_chrome(&ui, "#toast button")?;
    wait("Undo restores put-away pinned card to its slot", || {
        visible(
            &ui,
            &format!(
                "#session-sidebar .pinned-grid [data-session-page='{a_child}'][data-pinned='true']"
            ),
        )
    })?;
    println!("PASS putting away a pinned page offers Undo and restores it to its slot.");

    let tree_b_header = format!("#session-sidebar [data-session-tree='{tree_b_id}']");
    hover_chrome(&ui, &tree_b_header)?;
    xdo(&["click", "2"])?;
    pump(250);
    assert!(
        visible(&ui, &tree_b_header),
        "Middle-clicking a Left sidebar tree header must not put the tree away"
    );
    assert!(
        !visible(&ui, "#toast"),
        "Middle-clicking a Left sidebar tree header must not show a settle toast"
    );
    println!("PASS middle-clicking a Left sidebar tree header does not put the tree away.");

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
        json!("Pin tree\nSave for later\nRename\nMute tree\nPut away tree\nDelete tree")
    );
    key("Escape")?;
    wait("Tree context menu closed", || !visible(&ui, "#popover"))?;

    page_menu(&ui, &card_sel)?;
    assert!(
        text(&ui, "#popover .node-menu-title").contains("Page alpha-child"),
        "Node context menu header must show the full page label"
    );
    key("Escape")?;
    println!("PASS tree and node context menus show full headers and unified removal labels.");

    ui.window.close();
    Ok(())
}
