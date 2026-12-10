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
                "(() => {{ const exp = document.querySelector('#session-sidebar [data-session-tree=\"{tree_a_id}\"]'); const col = document.querySelector('#session-sidebar [data-session-tree=\"{tree_b_id}\"]'); const controls = exp?.getAttribute('aria-controls'); return exp?.getAttribute('aria-expanded') === 'true' && !!controls && !!document.getElementById(controls) && col?.getAttribute('aria-expanded') === 'false' && !col?.hasAttribute('aria-controls'); }})()"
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
    wait("Two pinned cards visible in 2-col grid", || {
        chrome(
            &ui,
            "document.querySelectorAll('#session-sidebar .pinned-grid .grid-card .page-main').length === 2",
        )
        .is_ok_and(|v| v == true)
    })?;

    assert_eq!(
        chrome(
            &ui,
            "(() => { const cards = [...document.querySelectorAll('#session-sidebar .pinned-grid .grid-card .page-main')]; cards[0].focus(); const actionsEnabled = [...cards[0].closest('.grid-card').querySelectorAll('.row-action')].every((b) => b.tabIndex === 0); const otherDisabled = [...cards[1].closest('.grid-card').querySelectorAll('.row-action')].every((b) => b.tabIndex === -1); const rects = [...cards[0].closest('.grid-card').querySelectorAll('.row-action')].map((b) => b.getBoundingClientRect()); const hitOk = rects.length === 2 && rects.every((r) => r.width >= 24 && r.height >= 24); cards[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true })); const movedRight = document.activeElement === cards[1]; cards[1].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true, cancelable: true })); const movedLeft = document.activeElement === cards[0]; cards[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true })); const movedDown = !!document.activeElement?.closest('.active-row'); document.activeElement?.blur(); const restStops = document.querySelectorAll('#session-sidebar .session-sidebar-scroll [tabindex=\"0\"]').length; return actionsEnabled && otherDisabled && hitOk && movedRight && movedLeft && movedDown && restStops === 1; })()"
        )?,
        json!(true),
        "2-col pinned grid arrow navigation, sibling action reachability, 24x24px hit targets, and roving stop must hold"
    );
    println!("PASS Left sidebar sibling buttons, 2-col pinned grid arrows, 24px targets, and aria-controls.");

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
        "Docked sidebar shows brand icon, full-width odd pinned card, and indented rows",
        || {
            chrome(
            &ui,
            &format!(
                "(() => {{ const sb = document.getElementById('session-sidebar'); if (sb.dataset.placement !== 'docked') return false; const brandSvg = !!sb.querySelector('#session-brand-btn svg.icon') && !sb.querySelector('.session-brand-dot'); const grid = sb.querySelector('.pinned-grid'); const cards = [...sb.querySelectorAll('.pinned-grid .grid-card')]; const oddFull = cards.length === 1 && cards[0].getBoundingClientRect().width > grid.getBoundingClientRect().width * 0.85; const r1 = sb.querySelector('[data-session-page=\"{a_child2}\"]')?.dataset.indent; const r2 = sb.querySelector('[data-session-page=\"{a_grandchild}\"]')?.dataset.indent; const noActiveCount = sb.querySelectorAll('.tree-active-count').length === 0; return brandSvg && oddFull && r1 === '1' && r2 === '2' && noActiveCount; }})()"
            ),
        )
        .is_ok_and(|v| v == true)
        },
    )?;
    println!("PASS Left docked sidebar shows Canopy icon, full-width odd pinned card, and indented rows.");

    wait("Back row appears for archived Back target", || {
        visible(
            &ui,
            &format!("#session-sidebar .back-row[data-session-back='{a_child3}']"),
        )
    })?;
    click_chrome(
        &ui,
        &format!("#session-sidebar .back-row[data-session-back='{a_child3}']"),
    )?;
    wait(
        "Clicking Back row navigates back to archived parent",
        || ui.snapshot().is_ok_and(|s| s.current == Some(a_child3)),
    )?;
    println!("PASS Back row appears when Back target is archived and navigates back.");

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

    chrome(&ui, "intent('set-column-rest', {rest: 'rail'})")?;
    wait("Left Rail mode active", || {
        chrome(
            &ui,
            "document.getElementById('session-sidebar')?.dataset.placement === 'rail'",
        )
        .is_ok_and(|v| v == true)
    })?;
    chrome(
        &ui,
        "intent('rail-presence', {inside: true, session: S.layout.column.session})",
    )?;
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
    println!(
        "PASS RailOverlay sits below the toolbar and keeps all toolbar controls unobstructed."
    );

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
            && text(&ui, "#trees-help").contains("The sidebar lists your open trees")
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
        text(&ui, "#trees-help").contains("The sidebar lists your open trees")
    })?;
    println!("PASS Start How trees work card switches live between Left and Top copy.");

    ui.window.close();
    Ok(())
}
