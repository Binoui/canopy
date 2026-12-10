mod common;
#[path = "common/http.rs"]
mod http;

use anyhow::{Context, Result};
use canopy::{
    browser::{MoveTo, NavigationTarget, VisitId},
    chrome::{ChromeHost, ChromeIntent},
    forest::ForestProjection,
    pages::{Go, ReleasePhase},
    ui::Ui,
};
use common::*;
use gtk::prelude::*;
use serde_json::json;
use std::{
    cell::Cell,
    io::Write,
    net::TcpListener,
    rc::Rc,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use webkit2gtk::WebViewExt;

const CARD: &str = "#tab-preview[data-ready]";
const PICTURE: &str = "#tab-preview[data-ready] .tab-preview-picture:not([hidden])";

fn tab(visit: VisitId) -> String {
    format!("#tab-row [data-id='{visit}']")
}

fn card(tree: VisitId) -> String {
    format!("{CARD}[data-tree='{tree}']")
}

fn row(page: VisitId) -> String {
    format!("{CARD} [data-preview-page='{page}']")
}

fn open(ui: &Ui, base: &str, name: &str, parent: Option<VisitId>) -> Result<VisitId> {
    let path = format!("/{name}");
    ui.pages.go(Go::Address {
        url: format!("{base}{path}").parse()?,
        target: parent.map_or(NavigationTarget::Root, NavigationTarget::ChildOf),
    })?;
    wait(name, || {
        !ui.pages.selected_page().native.is_loading()
            && ui
                .snapshot()
                .is_ok_and(|s| s.current_visit().is_some_and(|v| v.url.path() == path))
    })?;
    ui.snapshot()?.current.context("committed page")
}

fn main() -> Result<()> {
    let _runtime = private_runtime()?;
    let profile = tempfile::tempdir()?;
    start(profile.path())?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    let requests = Arc::new(AtomicUsize::new(0));
    let hits = requests.clone();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let Ok(request) = http::request(&mut socket) else {
                continue;
            };
            hits.fetch_add(1, Ordering::Relaxed);
            let request = String::from_utf8_lossy(&request);
            let title = request
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .trim_matches('/');
            let body = format!(
                "<!doctype html><title>{title}</title><a id='queued' href='/Waiting' style='position:fixed;background:white'>Queue</a>
                 <style>body {{ margin: 0; }} section {{ height: 100vh; }}</style>
                 <section style='background: #711f33'></section>
                 <section style='background: #17894a'></section>
                 <script>
                 window.clicks = 0; addEventListener('click', () => clicks++);
                 window.painted = false;
                 window.showGreen = () => {{
                     scrollTo(0, innerHeight);
                     requestAnimationFrame(() => requestAnimationFrame(() => {{ painted = true; }}));
                 }};
                 </script>"
            );
            let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });

    let ui = Ui::new(profile.path())?;
    ui.window.move_(64, 40);
    ui.window.resize(1050, 650);
    ui.window.show_all();
    ready(&ui)?;
    focus_window()?;
    let tree = open(&ui, &base, "Research", None)?;
    let rest = open(&ui, &base, "Resting", Some(tree))?;
    let (x, y) = element_point(&ui, "queued")?;
    move_to(x, y)?;
    xdo(&["click", "2"])?;
    wait("link queued", || {
        ui.snapshot()
            .is_ok_and(|s| s.visits.iter().any(|v| v.url.path() == "/Waiting"))
    })?;
    let queued = ui
        .snapshot()?
        .visits
        .into_iter()
        .find(|v| v.url.path() == "/Waiting")
        .unwrap()
        .id;
    let resting_widget = ui.pages.selected_page().native.as_ptr() as usize;
    eval(&ui, "(showGreen(), 'null')")?;
    wait("green section scrolls into the painted viewport", || {
        eval(&ui, "JSON.stringify(painted && scrollY === innerHeight)").is_ok_and(|v| v == true)
    })?;
    let other = open(&ui, &base, "Other", None)?;
    let current = open(&ui, &base, "Current", None)?;
    wait("page ready and tab visible", || visible(&ui, &tab(tree)))?;
    wait("outgoing views finish their handoff", || {
        let hidden = ui.pages.hidden_visits();
        hidden.contains(&rest) && hidden.contains(&other)
    })?;
    let retained = ui.pages.hidden_visits();
    let before = requests.load(Ordering::Relaxed);
    let page = ui.pages.selected_page().native.clone();

    hover_chrome(&ui, &tab(tree))?;
    wait("confirmed preview with resting row", || {
        visible(&ui, &card(tree)) && visible(&ui, &format!("{}[aria-current=page]", row(rest)))
    })?;
    wait("resting picture decodes", || visible(&ui, PICTURE))?;
    let url = chrome(
        &ui,
        "document.querySelector('.tab-preview-picture img').src",
    )?;
    assert!(text(&ui, ".tab-preview-head").contains("1 waiting"));
    assert!(visible(&ui, &format!("{}.dotted", row(queued))));
    assert_eq!(ui.snapshot()?.current, Some(current));
    assert_eq!(ui.pages.hidden_visits(), retained);
    assert_eq!(ui.pages.selected_page().native, page);
    assert_eq!(requests.load(Ordering::Relaxed), before);

    hover_chrome(&ui, &tab(current))?;
    wait("preview closes before eviction", || !visible(&ui, CARD))?;
    let released = Rc::new(Cell::new(false));
    let observed = released.clone();
    ui.pages.observe_release(move |event| {
        if event.widget == resting_widget && event.phase == ReleasePhase::Released {
            observed.set(true);
        }
    });
    wait("resting view finishes eviction", || {
        if released.get() {
            return !ui.pages.hidden_visits().contains(&rest);
        }
        ui.pages.inject_memory_sample(Some(u64::MAX));
        false
    })?;
    let before = requests.load(Ordering::Relaxed);
    let retained = ui.pages.hidden_visits();
    hover_chrome(&ui, &tab(tree))?;
    wait("picture survives after its native view is released", || {
        visible(&ui, PICTURE)
    })?;
    assert_eq!(
        chrome(
            &ui,
            "document.querySelector('.tab-preview-picture img').src"
        )?,
        url
    );
    assert_eq!(
        text(&ui, ".tab-preview-caption > span:last-child > b"),
        "Resting"
    );
    assert_eq!(text(&ui, ".tab-preview-caption small"), "127.0.0.1");
    assert!(
        chrome(
            &ui,
            r#"(() => {
        const img = document.querySelector('.tab-preview-picture img');
        const canvas = document.createElement('canvas');
        const ctx = canvas.getContext('2d');
        ctx.drawImage(img, 0, 0);
        const [r, g, b] = ctx.getImageData(100, 60, 1, 1).data;
        return img.naturalWidth === 300 && img.naturalHeight === 150 && g > 115 && r < 40 && b < 95;
    })()"#
        )? == true
    );
    assert_eq!(ui.pages.hidden_visits(), retained);
    assert_eq!(requests.load(Ordering::Relaxed), before);
    click_chrome(&ui, PICTURE)?;
    wait("clicking the picture opens the stored rest", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(rest))
    })?;
    click_chrome(&ui, &tab(current))?;
    wait("return to the current tree", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(current))
    })?;
    println!("PASS The picture preserves the painted scroll position through eviction and opens the resting page");

    hover_chrome(&ui, &tab(tree))?;
    wait("preview reopens before rename", || {
        visible(&ui, &card(tree))
    })?;
    let tree_id = ui.pages.read(|b| {
        ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?)?
            .tree_of(tree)
            .context("tree")
    })?;
    ui.dispatch(ChromeIntent::RenameTree(
        tree_id,
        "Research notes".to_owned(),
    ));
    wait("watched head updates in place", || {
        visible(&ui, &card(tree)) && text(&ui, ".tab-preview-title") == "Research notes"
    })?;
    hover_chrome(&ui, &tab(other))?;
    wait("preview follows the next tab", || {
        visible(&ui, &card(other))
    })?;
    hover_chrome(&ui, &tab(current))?;
    wait("active tab closes preview and retains tooltip", || {
        !visible(&ui, CARD)
            && chrome(
                &ui,
                &format!("!!document.querySelector({}).title", json!(tab(current))),
            )
            .is_ok_and(|v| v == true)
    })?;
    assert!(
        chrome(
            &ui,
            &format!(
                "!document.querySelector({}).hasAttribute('title')",
                json!(tab(tree))
            )
        )? == true
    );
    println!("PASS Hover shows the inactive tree, follows changes and retargets without selecting a page");

    hover_chrome(&ui, &tab(tree))?;
    wait("preview before outside press", || visible(&ui, &card(tree)))?;
    let (left, top, width, height) = rect(&ui, "#tab-preview")?;
    let (x, y) = ((left + width / 2.) as i32, (top + height - 8.) as i32);
    assert!(chrome_input(&ui).contains(x, y));
    let (outside_x, outside_y) = page_point(&ui, 820, 300)?;
    move_to(outside_x, outside_y)?;
    xdo(&["click", "1"])?;
    wait(
        "outside press reaches page and removes preview coverage",
        || {
            !visible(&ui, CARD)
                && !chrome_input(&ui).contains(x, y)
                && eval(&ui, "JSON.stringify(clicks)").is_ok_and(|v| v == 1)
        },
    )?;

    hover_chrome(&ui, &tab(tree))?;
    wait("preview before right click", || visible(&ui, &card(tree)))?;
    xdo(&["click", "3"])?;
    wait("tab menu", || {
        visible(&ui, "#popover") && !visible(&ui, CARD)
    })?;
    key("Escape")?;
    let (outside_x, outside_y) = page_point(&ui, -12, 25)?;
    move_to(outside_x, outside_y)?;
    hover_chrome(&ui, &tab(tree))?;
    wait("preview before leaving window", || {
        visible(&ui, &card(tree))
    })?;
    move_to(outside_x, outside_y)?;
    wait("leaving the window closes the card", || !visible(&ui, CARD))?;
    println!(
        "PASS Page receives the outside press and the tab menu and window exit close the preview"
    );

    ui.chrome.native().grab_focus();
    chrome(
        &ui,
        &format!(
            "(document.querySelector({}).focus(), true)",
            json!(tab(tree))
        ),
    )?;
    key("Down")?;
    wait("Down focuses the confirmed resting row", || {
        chrome_focused(&ui, &row(rest))
    })?;
    key("Down")?;
    wait("Down focuses waiting row", || {
        chrome_focused(&ui, &row(queued))
    })?;
    key("Up")?;
    wait("Up returns to resting row", || {
        chrome_focused(&ui, &row(rest))
    })?;
    key("Escape")?;
    wait("Escape returns to the anchor tab", || {
        !visible(&ui, CARD) && chrome_focused(&ui, &tab(tree))
    })?;

    hover_chrome(&ui, &tab(tree))?;
    wait("preview before row activation", || visible(&ui, PICTURE))?;
    let url = chrome(
        &ui,
        "document.querySelector('.tab-preview-picture img').src",
    )?;
    let (x, y, width, height) = rect(&ui, &row(queued))?;
    let (x, y) = ((x + width / 2.) as i32, (y + height / 2.) as i32);
    assert!(chrome_input(&ui).contains(x, y));
    let (bridge_x, bridge_y) = page_point(&ui, x, 44)?;
    move_to(bridge_x, bridge_y)?;
    let (row_x, row_y) = page_point(&ui, x, y)?;
    move_to(row_x, row_y)?;
    xdo(&["click", "1"])?;
    wait("queued page commits and clears its dot", || {
        !visible(&ui, CARD)
            && ui.snapshot().is_ok_and(|s| {
                s.current == Some(queued)
                    && s.current_visit().is_some_and(|v| v.opened_at.is_some())
            })
    })?;
    // A new URL forces WebKit past its decoded image cache and onto the native route.
    chrome(
        &ui,
        &format!(
            r#"(() => {{
        const img = new Image();
        img.src = {url} + "?after-rest-change";
        img.decode().then(() => {{ window.oldPicture = 'decoded'; }}, () => {{ window.oldPicture = 'expired'; }});
        return true;
    }})()"#
        ),
    )?;
    wait("request for the previous revision completes", || {
        chrome(&ui, "!!window.oldPicture").is_ok_and(|v| v == true)
    })?;
    assert_eq!(chrome(&ui, "window.oldPicture")?, "expired");
    assert!(!chrome_input(&ui).contains(x, y));
    println!(
        "PASS Native preview input covers the clicked row and selection commits and clears its dot"
    );

    ui.pages.go(Go::Visit(current))?;
    wait("back on current tree", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(current))
    })?;
    ui.pages.move_pages(
        canopy::browser::MoveSet::Branch(queued),
        MoveTo::Page(other),
    )?;
    wait("row moves to another tree", || {
        ui.snapshot().is_ok_and(|s| {
            s.visits
                .iter()
                .any(|v| v.id == queued && v.parent == Some(other))
        })
    })?;
    ui.pages.go(Go::RestoreTabRow {
        tree: tree_id,
        page: queued,
    })?;
    assert_eq!(ui.snapshot()?.current, Some(current));

    ui.chrome.native().grab_focus();
    chrome(
        &ui,
        &format!(
            "(document.querySelector({}).focus(), true)",
            json!(tab(tree))
        ),
    )?;
    key("Down")?;
    wait("Down opens preview again", || {
        chrome_focused(&ui, &row(rest))
    })?;
    key("Home")?;
    wait("Home focuses the first page", || {
        chrome_focused(&ui, &row(tree))
    })?;
    key("End")?;
    wait("End focuses the last page", || {
        chrome_focused(&ui, &row(rest))
    })?;
    key("Return")?;
    wait("Enter opens the focused page", || {
        !visible(&ui, CARD) && ui.snapshot().is_ok_and(|s| s.current == Some(rest))
    })?;
    println!("PASS Keyboard uses confirmed rows and a row moved to another tree cannot open through its old card");
    Ok(())
}
