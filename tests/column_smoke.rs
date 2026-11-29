use anyhow::{Context, Result};
use canopy::{
    browser::{NavigationTarget, VisitId},
    pages::Go,
    ui::Ui,
};
use gtk::prelude::*;
use serde_json::{json, Value};
use std::{
    cell::Cell,
    io::Write,
    net::TcpListener,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};
use webkit2gtk::WebViewExt;

mod common;
#[path = "common/http.rs"]
mod http;
use common::*;

const MODE_BUTTON: &str = "#column-toggle";

fn fixture(release: Arc<AtomicBool>) -> Result<String> {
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
            if path == "/Slow" {
                let until = std::time::Instant::now() + Duration::from_secs(25);
                while !release.load(Ordering::Relaxed) && std::time::Instant::now() < until {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            if path == "/attachment" {
                let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=report.txt\r\nContent-Length: 6\r\nConnection: close\r\n\r\ncanopy");
                continue;
            }
            let title = path.trim_matches('/');
            let body = format!(
                "<!doctype html><title>{title}</title><h1>{title}</h1>
                 <style>html {{ background: #f6f4ee; color: #211f1d; }}</style>
                 <button id='full' onclick='document.body.requestFullscreen()'>Fullscreen</button>
                 <a id='report' href='/attachment'>Download report</a>
                 <a id='queue' href='/Queued'>Queue page</a>
                 <button id='tone' onclick='window.audio = new AudioContext(); window.osc = audio.createOscillator(); const gain = audio.createGain(); gain.gain.value = 0.001; osc.connect(gain).connect(audio.destination); osc.start(); audio.resume()'>Play sound</button>
                 <script>window.firstWidth = innerWidth; window.reportedWidth = innerWidth; addEventListener('resize', () => reportedWidth = innerWidth); window.clicks = []; addEventListener('click', e => clicks.push(e.clientX));</script>"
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
    wait(&format!("selected Column setting {name}"), || {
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

fn check(ok: bool, label: impl std::fmt::Display) -> Result<()> {
    anyhow::ensure!(ok, "{label}");
    println!("PASS {label}.");
    Ok(())
}

fn main() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let config = profile.path().join("config");
    let downloads = profile.path().join("downloads");
    std::fs::create_dir(&config)?;
    std::fs::write(
        config.join("user-dirs.dirs"),
        format!("XDG_DOWNLOAD_DIR=\"{}\"\n", downloads.display()),
    )?;
    std::env::set_var("XDG_CONFIG_HOME", &config);
    let release = Arc::new(AtomicBool::new(false));
    let base = fixture(release.clone())?;
    start(profile.path())?;
    assert_eq!(
        glib::user_special_dir(glib::UserDirectory::Downloads),
        Some(downloads.clone())
    );
    std::fs::write(profile.path().join("column"), "open\n")?;
    let ui = Ui::new(profile.path())?;
    ui.window.move_(64, 32);
    ui.window.resize(1240, 800);
    ui.window.show_all();
    ready(&ui)?;
    focus_window()?;
    move_in_window(&ui, 500, 330)?;
    let root = open(&ui, &base, "Root", None)?;
    column_width(&ui, 264)?;
    let first_width = eval(&ui, "JSON.stringify(firstWidth)")?;
    check(
        first_width == 976,
        format!("first document has width 976, got {first_width}"),
    )?;

    key("ctrl+k")?;
    type_text(&format!("{base}/Slow"))?;
    key("Return")?;
    wait("slow child request is loading", || {
        ui.pages
            .foreground_loading_view()
            .is_some_and(|view| view.is_loading())
    })?;
    let outgoing = ui.pages.selected_page().native;
    mode(&ui, "rail")?;
    let viewport_resized = wait(
        "outgoing viewport repaints while the child still loads",
        || {
            eval(&ui, "JSON.stringify(reportedWidth)").is_ok_and(|width| width == 1196)
                && ui
                    .window
                    .window()
                    .and_then(|window| window.pixbuf(1180, 700, 1, 1))
                    .is_some_and(|pixel| pixel.read_pixel_bytes()[..3] == [246, 244, 238])
        },
    )
    .is_ok();
    check(
        viewport_resized
            && ui.snapshot()?.current == Some(root)
            && outgoing.allocation() == gtk::Allocation::new(44, 94, 1196, 706)
            && ui
                .pages
                .foreground_loading_view()
                .is_some_and(|view| view.is_loading()),
        "outgoing page repaints at width 1196 during the slow load",
    )?;
    let held_resized = Rc::new(Cell::new(false));
    ui.pages.observe_release({
        let ui = Rc::downgrade(&ui);
        let held_resized = held_resized.clone();
        move |event| {
            if event.phase != canopy::pages::ReleasePhase::Holding
                || event.widget != outgoing.as_ptr() as usize
            {
                return;
            }
            let ui = ui.upgrade().unwrap();
            ui.window.resize(1200, 800);
            let expected = gtk::Allocation::new(44, 94, 1156, 706);
            held_resized.set(
                wait("held and incoming pages resize together", || {
                    outgoing.is_mapped()
                        && outgoing.allocation() == expected
                        && ui.pages.selected_page().native.allocation() == expected
                })
                .is_ok(),
            );
        }
    });
    release.store(true, Ordering::Relaxed);
    wait("slow page finishes", || {
        ui.snapshot()
            .is_ok_and(|s| s.current_visit().is_some_and(|v| v.url.path() == "/Slow"))
            && !ui.pages.selected_page().native.is_loading()
    })?;
    ui.pages.observe_release(|_| {});
    check(
        held_resized.get(),
        "the held outgoing and incoming views take the new rectangle together",
    )?;
    ui.window.resize(1240, 800);
    wait("original window width", || {
        ui.window.allocated_width() == 1240
    })?;
    let root = open(&ui, &base, "Outline-root", None)?;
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
    check(
        chrome(&ui, &format!("document.querySelector('[data-column-page=\"{old_child}\"]').closest('[title]') === null"))? == true
            && chrome(&ui, &format!("document.querySelector('[data-column-page=\"{old_child}\"]').getAttribute('aria-label').includes('Old-leaf')"))? == true,
        "column row keeps its full spoken title without a tooltip",
    )?;
    chrome(
        &ui,
        r#"(() => {
        window.skipColumnLeave = new AbortController();
        document.addEventListener('pointerleave', event => {
            if (event.target.id === 'tree-column') event.stopImmediatePropagation();
        }, { capture: true, signal: skipColumnLeave.signal });
        return true;
    })()"#,
    )?;
    for (x, y) in [(-20, 700), (20, 830)] {
        move_in_window(&ui, 20, 700)?;
        column_width(&ui, 264)?;
        move_in_window(&ui, x, y)?;
        check(
            column_width(&ui, 44).is_ok(),
            format!("pointer leaving the window at ({x}, {y}) closes the rail"),
        )?;
        move_in_window(&ui, 500, 330)?;
        column_width(&ui, 44)?;
    }
    chrome(&ui, "(skipColumnLeave.abort(), true)")?;
    move_in_window(&ui, 22, 153)?;
    column_width(&ui, 264)?;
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
    column_width(&ui, 264)?;
    move_in_window(&ui, 540, 235)?;
    column_width(&ui, 44)?;
    println!("PASS Rail preserves row order and the page viewport across hover, and routes real row and page clicks.");

    restore(&ui, root)?;
    let more = "[data-key=other-read]";
    wait("the root's other branches can open the column", || {
        visible(&ui, more)
    })?;
    click_chrome(&ui, more)?;
    column_width(&ui, 264)?;
    click_chrome(&ui, &format!("[data-column-page='{old_child}']"))?;
    wait("requested Rail row opens the page", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(old_child))
    })?;
    check(
        column_width(&ui, 44).is_ok(),
        "opening a row dismisses a requested Rail overlay",
    )?;
    move_in_window(&ui, 500, 330)?;
    column_width(&ui, 44)?;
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
    click_chrome(&ui, MODE_BUTTON)?;
    column_width(&ui, 264)?;
    click_chrome(&ui, &format!("[data-column-page='{other}']"))?;
    wait("Hidden row opens the page", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(other))
    })?;
    check(
        column_width(&ui, 0).is_ok(),
        "opening a row dismisses the Hidden overlay",
    )?;
    println!("PASS The Hidden button toggles the column, Escape restores page focus, and an outside click both dismisses and reaches the page.");

    mode(&ui, "open")?;
    column_width(&ui, 264)?;
    assert_eq!(ui.pages.selected_page().native.allocation().x(), 264);
    assert_eq!(
        std::fs::read_to_string(profile.path().join("column"))?,
        "open\n"
    );
    ui.window.resize(899, 800);
    wait("window narrower than 900 px", || {
        ui.window.allocated_width() == 899
    })?;
    check(
        column_width(&ui, 44).is_ok() && ui.pages.selected_page().native.allocation().x() == 44,
        "Open uses a rail below 900 px",
    )?;
    move_in_window(&ui, 22, 190)?;
    column_width(&ui, 264)?;
    assert_eq!(ui.pages.selected_page().native.allocation().x(), 44);
    move_in_window(&ui, 550, 235)?;
    column_width(&ui, 44)?;
    ui.window.resize(900, 800);
    column_width(&ui, 264)?;
    assert_eq!(ui.pages.selected_page().native.allocation().x(), 264);
    assert_eq!(
        std::fs::read_to_string(profile.path().join("column"))?,
        "open\n"
    );
    ui.window.resize(1240, 800);

    open(&ui, &base, "Marks-tree", None)?;
    let marks = open(&ui, &base, "Marks-page", Some(root))?;
    let (x, y) = element_point(&ui, "report")?;
    click_at(x, y)?;
    wait("download saved privately", || {
        std::fs::read(downloads.join("report.txt")).is_ok_and(|bytes| bytes == b"canopy")
    })?;
    let (x, y) = element_point(&ui, "tone")?;
    click_at(x, y)?;
    wait("WebKit reports playing sound", || {
        ui.pages.selected_page().native.is_playing_audio()
    })?;
    restore(&ui, other)?;
    let row = format!("[data-column-page='{marks}']");
    for rest in ["open", "rail"] {
        mode(&ui, rest)?;
        column_width(&ui, if rest == "open" { 264 } else { 44 })?;
        for mark in [".live-dot", ".playing-mark", ".column-file-mark.present"] {
            check(
                wait(&format!("{mark} on the page in {rest}"), || {
                    visible(&ui, &format!("{row} .mk {mark}"))
                })
                .is_ok(),
                format!("the {rest} row shows {mark}"),
            )?;
        }
    }
    restore(&ui, marks)?;
    eval(&ui, "osc.stop(); audio.close(); JSON.stringify(true)")?;
    wait("playing mark clears after stopping the sound", || {
        !visible(&ui, &format!("{row} .playing-mark"))
    })?;
    ui.pages.settle_branch(marks)?;
    restore(&ui, old_child)?;
    let (x, y) = element_point(&ui, "queue")?;
    move_to(x, y)?;
    xdo(&["click", "2"])?;
    wait("the old branch contains an unopened queued page", || {
        ui.snapshot().is_ok_and(|snapshot| {
            snapshot.visits.iter().any(|visit| {
                visit.parent == Some(old_child)
                    && visit.url.path() == "/Queued"
                    && visit.opened_at.is_none()
            })
        })
    })?;
    restore(&ui, other)?;
    move_in_window(&ui, 600, 300)?;
    mode(&ui, "open")?;
    let mut active = other;
    for i in 1..=5 {
        active = open(&ui, &base, &format!("Recent-{i}"), Some(active))?;
    }
    ui.window.resize(1240, 300);
    let fold = format!("[data-column-fold='{old}']");
    wait("old off-path branch folds", || visible(&ui, &fold))?;
    assert_eq!(text(&ui, &fold), "+2");
    assert!(visible(&ui, &format!("{fold}.dotted")));
    ui.window.resize(1240, 800);
    wait("settings fits on screen", || {
        ui.window.allocated_height() == 800
    })?;
    mode(&ui, "rail")?;
    ui.window.resize(1240, 390);
    wait("short rail is applied", || {
        ui.window.allocated_height() == 390
    })?;
    move_in_window(&ui, 500, 235)?;
    column_width(&ui, 44)?;
    let dot = format!("[data-column-row='{old}'] .pending-dot");
    check(
        visible(&ui, &dot) && rect(&ui, &dot).is_ok_and(|(_, y, _, h)| y >= 134. && y + h <= 390.),
        "folded branch icon carries the descendant's dot in Rail",
    )?;
    ui.window.resize(1240, 800);
    wait("settings fits on screen", || {
        ui.window.allocated_height() == 800
    })?;
    mode(&ui, "open")?;
    ui.window.resize(1240, 300);
    wait("old branch folds again", || visible(&ui, &fold))?;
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
    println!("PASS The current row stays in view and a fold opened with +2 survives navigation and growth.");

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

    ui.pages.put_away_branch(old)?;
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
