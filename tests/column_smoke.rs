use anyhow::{Context, Result};
use canopy::{
    browser::{NavigationTarget, VisitId},
    pages::Go,
    ui::Ui,
};
use gtk::prelude::*;
use serde_json::{json, Value};
use std::{io::Write, net::TcpListener, thread};
use webkit2gtk::WebViewExt;

mod common;
#[path = "common/http.rs"]
mod http;
use common::*;

const MODE_BUTTON: &str = "#column-toggle";

fn fixture() -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let Ok(request) = http::request(&mut socket) else {
                continue;
            };
            let path = std::str::from_utf8(&request)
                .ok()
                .and_then(|s| s.split_whitespace().nth(1))
                .unwrap_or("/");
            let title = path.trim_matches('/');
            let body = format!(
                "<!doctype html><title>{title}</title><h1>{title}</h1>
                 <button id='full' onclick='document.body.requestFullscreen()'>Fullscreen</button>
                 <script>window.clicks = []; addEventListener('click', e => clicks.push(e.clientX));</script>"
            );
            let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    Ok(base)
}

fn open(ui: &Ui, base: &str, name: &str, parent: Option<VisitId>) -> Result<VisitId> {
    let path = format!("/{name}");
    ui.pages.go(Go::Address {
        url: canopy::address::web_url(&format!("{base}{path}"))?,
        target: parent.map_or(NavigationTarget::Root, NavigationTarget::ChildOf),
    })?;
    wait(name, || {
        !ui.pages.selected_page().native.is_loading()
            && ui
                .snapshot()
                .is_ok_and(|s| s.current_visit().is_some_and(|v| v.url.path() == path))
    })?;
    ui.snapshot()?.current.context("selected visit")
}

fn restore(ui: &Ui, id: VisitId) -> Result<()> {
    ui.pages.go(Go::Visit(id))?;
    wait("selected visit loaded", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(id))
            && !ui.pages.selected_page().native.is_loading()
    })
}

fn column_width(ui: &Ui, width: i32) -> Result<()> {
    wait(&format!("column width {width}"), || {
        let input = chrome_input(ui);
        let y = ui.window.allocated_height() - 12;
        !input.contains(width, y)
            && if width == 0 {
                !visible(ui, "#tree-column")
            } else {
                input.contains(width - 1, y)
                    && rect(ui, "#tree-column").is_ok_and(|(left, top, w, _)| {
                        left == 0. && top == 94. && w == f64::from(width)
                    })
            }
    })
}

fn mode(ui: &Ui, name: &str) -> Result<()> {
    click_chrome(ui, "#settings-button")?;
    let button = format!("[data-column-rest='{name}']");
    wait("Column setting", || visible(ui, &button))?;
    click_chrome(ui, &button)?;
    wait("selected Column setting", || {
        visible(ui, &format!("{button}[aria-pressed=true]"))
    })?;
    key("Escape")?;
    wait("Settings closed", || !visible(ui, "#popover"))
}

fn row_order(ui: &Ui) -> Result<Value> {
    chrome(
        ui,
        "[...document.querySelectorAll('[data-column-row]')].map(row => row.dataset.columnRow)",
    )
}

fn move_in_window(ui: &Ui, x: i32, y: i32) -> Result<()> {
    let (x, y) = page_point(ui, x, y)?;
    move_to(x, y)
}

fn click_in_window(ui: &Ui, x: i32, y: i32) -> Result<()> {
    let (x, y) = page_point(ui, x, y)?;
    click_at(x, y)
}

fn main() -> Result<()> {
    let profile = tempfile::tempdir()?;
    start(profile.path())?;
    let base = fixture()?;
    let ui = Ui::new(profile.path())?;
    ui.window.resize(1240, 800);
    ui.window.show_all();
    ready(&ui)?;
    focus_window()?;
    move_in_window(&ui, 500, 330)?;
    let root = open(&ui, &base, "Root", None)?;
    let old = open(&ui, &base, "Old-branch", Some(root))?;
    let old_child = open(&ui, &base, "Old-leaf", Some(old))?;
    let other = open(&ui, &base, "Recent-branch", Some(root))?;
    column_width(&ui, 44)?;
    let order = json!([
        root.to_string(),
        old.to_string(),
        old_child.to_string(),
        other.to_string()
    ]);
    wait("rail shows rows in tree order", || {
        row_order(&ui).is_ok_and(|rows| rows == order)
    })?;
    let page = ui.pages.selected_page().native;
    let allocation = page.allocation();
    assert_eq!(allocation.x(), 44);
    assert_eq!(allocation.width(), ui.window.allocated_width() - 44);
    click_in_window(&ui, 46, 235)?;
    wait("click just beyond 44 px reaches the page", || {
        eval(&ui, "JSON.stringify(clicks)").is_ok_and(|clicks| clicks == json!([2]))
    })?;

    move_in_window(&ui, 22, 153)?;
    column_width(&ui, 264)?;
    assert!(visible(&ui, "#tree-column .column-name"));
    assert_eq!(row_order(&ui)?, order);
    assert_eq!(page.allocation(), allocation);
    assert_eq!(eval(&ui, "JSON.stringify(innerWidth)")?, allocation.width());
    key("Escape")?;
    column_width(&ui, 44)?;
    move_in_window(&ui, 24, 155)?;
    pump(120);
    column_width(&ui, 44)?;
    move_in_window(&ui, 540, 235)?;
    move_in_window(&ui, 22, 153)?;
    column_width(&ui, 264)?;
    click_chrome(&ui, &format!("[data-column-page='{old_child}']"))?;
    wait("clicked row becomes the selected page", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(old_child))
    })?;
    move_in_window(&ui, 540, 235)?;
    column_width(&ui, 44)?;
    println!("PASS Rail preserves row order and the page viewport across hover, and routes real row and page clicks.");

    mode(&ui, "hidden")?;
    column_width(&ui, 0)?;
    wait("Hidden puts the page at the left edge", || {
        ui.pages.selected_page().native.allocation().x() == 0
    })?;
    click_chrome(&ui, MODE_BUTTON)?;
    column_width(&ui, 264)?;
    click_in_window(&ui, 300, 235)?;
    column_width(&ui, 0)?;
    wait(
        "outside click reaches the page as the pop-out closes",
        || eval(&ui, "JSON.stringify(clicks.at(-1))").is_ok_and(|x| x == 300),
    )?;
    click_chrome(&ui, MODE_BUTTON)?;
    column_width(&ui, 264)?;
    key("Escape")?;
    column_width(&ui, 0)?;
    assert!(ui.pages.selected_page().native.has_focus());
    click_chrome(&ui, MODE_BUTTON)?;
    column_width(&ui, 264)?;
    click_chrome(&ui, MODE_BUTTON)?;
    column_width(&ui, 0)?;
    println!("PASS The Hidden button toggles the column, Escape restores page focus, and an outside click both dismisses and reaches the page.");

    mode(&ui, "open")?;
    column_width(&ui, 264)?;
    assert_eq!(ui.pages.selected_page().native.allocation().x(), 264);
    assert_eq!(
        std::fs::read_to_string(profile.path().join("column"))?,
        "open\n"
    );
    let mut active = other;
    for i in 1..=5 {
        active = open(&ui, &base, &format!("Recent-{i}"), Some(active))?;
    }
    ui.window.resize(1240, 300);
    let fold = format!("[data-column-fold='{old}']");
    wait("old off-path branch folds", || visible(&ui, &fold))?;
    assert_eq!(text(&ui, &fold), "+1");
    assert_eq!(
        chrome(&ui, "(() => { const row = document.querySelector('#tree-column [aria-current=page]').getBoundingClientRect(); const viewport = document.querySelector('.column-rows').getBoundingClientRect(); return row.top >= viewport.top && row.bottom <= viewport.bottom; })()")?,
        true,
    );
    move_in_window(&ui, 135, 176)?;
    xdo(&["click", "--repeat", "9", "4"])?;
    wait("fold is reachable by scrolling", || {
        rect(&ui, &fold).is_ok_and(|(_, y, _, h)| y >= 134. && y + h <= 300.)
    })?;
    click_chrome(&ui, &fold)?;
    let child = format!("[data-column-row='{old_child}']");
    wait("manually unfolded branch shows its child", || {
        visible(&ui, &child) && !visible(&ui, &fold)
    })?;
    let another_tree = open(&ui, &base, "Another-tree", None)?;
    assert_ne!(another_tree, root);
    restore(&ui, active)?;
    wait("the opened fold survives switching trees", || {
        visible(&ui, &child)
    })?;
    open(&ui, &base, "Added-page", Some(active))?;
    wait("the opened fold survives a new page", || {
        visible(&ui, &child)
    })?;
    assert!(!visible(&ui, &fold));
    println!("PASS The current row stays in view and a fold opened with +1 survives navigation and growth.");

    ui.window.resize(1240, 800);
    wait("restored window height", || {
        ui.window.allocated_height() == 800
    })?;
    let (x, y) = element_point(&ui, "full")?;
    click_at(x, y)?;
    wait("fullscreen page fills the window", || {
        let page = ui.pages.selected_page().native.allocation();
        ui.pages.is_fullscreen()
            && !ui.chrome.native().is_visible()
            && chrome_input(&ui).input.is_empty()
            && (page.x(), page.y(), page.width(), page.height())
                == (
                    0,
                    0,
                    ui.window.allocated_width(),
                    ui.window.allocated_height(),
                )
    })?;
    eval(&ui, "document.exitFullscreen(); JSON.stringify(true)")?;
    wait("fullscreen exited", || !ui.pages.is_fullscreen())?;
    column_width(&ui, 264)?;
    assert_eq!(ui.pages.selected_page().native.allocation().x(), 264);
    println!("PASS Open reserves 264 px, and fullscreen gives the page the entire window.");

    ui.pages.settle_branch(old)?;
    wait("settle Undo appears", || visible(&ui, "#toast button"))?;
    let (x, y, w, h) = rect(&ui, "#toast button")?;
    let point = ((x + w / 2.) as i32, (y + h / 2.) as i32);
    wait("Undo is in the applied input region", || {
        chrome_input(&ui).contains(point.0, point.1)
    })?;
    click_chrome(&ui, "#toast button")?;
    wait("the Undo click restores the branch", || {
        ui.snapshot().is_ok_and(|s| {
            s.visits
                .iter()
                .find(|v| v.id == old)
                .is_some_and(|v| v.branch_settled_at.is_none())
        })
    })?;
    println!("PASS A bottom toast's Undo still receives a native click.");
    Ok(())
}
