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
            let title = match path {
                "/Notes" => "North &middot; East &middot; West",
                "/Notes-north" => "Reading notes &middot; North",
                "/Notes-east" => "Reading notes &middot; East",
                "/Notes-west" => "Reading notes &middot; West",
                _ => path.trim_matches('/'),
            };
            let body = format!(
                "<!doctype html><title>{title}</title><h1>{title}</h1>
                 <style>html {{ background: #f6f4ee; color: #211f1d; }}</style>
                 <button id='full' onclick='document.body.requestFullscreen()'>Fullscreen</button>
                 <a id='report' href='/attachment'>Download report</a>
                 <a id='queue' href='/Queued'>Queue page</a>
                 <a id='queue-sound' href='/Playing'>Queue sound</a>
                 <button id='tone' onclick='window.audio = new AudioContext(); window.osc = audio.createOscillator(); const gain = audio.createGain(); gain.gain.value = 0.001; osc.connect(gain).connect(audio.destination); osc.start(); audio.resume()'>Play sound</button>
                 <script>window.firstWidth = innerWidth; window.reportedWidth = innerWidth; addEventListener('resize', () => reportedWidth = innerWidth); window.clicks = []; addEventListener('click', e => clicks.push(e.clientX)); window.pageKeys = []; addEventListener('keydown', e => pageKeys.push(e.key));</script>"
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

fn column_point(ui: &Ui, selector: &str) -> Result<(i32, i32)> {
    let hit = format!(
        r#"(() => {{
            const target = document.querySelector({});
            if (!target) return false;
            const r = target.getBoundingClientRect();
            return target.contains(document.elementFromPoint(
                Math.floor(r.x + r.width / 2), Math.floor(r.y + r.height / 2)));
        }})()"#,
        json!(selector)
    );
    wait(&format!("{selector} receives pointer input"), || {
        chrome(ui, &hit).is_ok_and(|value| value == true)
    })?;
    chrome_point(ui, selector)
}

fn click_column(ui: &Ui, selector: &str) -> Result<()> {
    let (x, y) = column_point(ui, selector)?;
    click_at(x, y)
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
    let notes = open(&ui, &base, "Notes", None)?;
    wait("the parent title is saved", || {
        ui.pages
            .read(|b| b.visit(notes))
            .is_ok_and(|visit| visit.title == "North · East · West")
    })?;
    let siblings = [
        open(&ui, &base, "Notes-north", Some(notes))?,
        open(&ui, &base, "Notes-east", Some(notes))?,
        open(&ui, &base, "Notes-west", Some(notes))?,
    ];
    wait(
        "all three sibling rows show their loaded titles in their spoken names",
        || {
            ["North", "East", "West"]
                .into_iter()
                .zip(siblings)
                .all(|(word, id)| {
                    attribute(&ui, &column_page(id), "aria-label").is_ok_and(|label| {
                        label.as_str().is_some_and(|label| {
                            label.starts_with(&format!("Reading notes · {word},"))
                        })
                    })
                })
        },
    )?;
    let labels = siblings.map(|id| text(&ui, &format!("{} .column-name", column_page(id))));
    check(
        labels == ["North", "East", "West"],
        format!("sibling rows show the differing words, got {labels:?}"),
    )?;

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
    column_width(&ui, 308)?;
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
        column_width(&ui, 308)?;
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
    column_width(&ui, 308)?;
    key("Escape")?;
    column_width(&ui, 44)?;
    move_in_window(&ui, 24, 155)?;
    pump(120);
    column_width(&ui, 44)?;
    move_in_window(&ui, 540, 235)?;
    move_in_window(&ui, 22, 153)?;
    column_width(&ui, 308)?;
    click_column(&ui, &format!("[data-column-page='{old_child}']"))?;
    wait("clicked row becomes the selected page", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(old_child))
    })?;
    column_width(&ui, 308)?;
    move_in_window(&ui, 540, 235)?;
    column_width(&ui, 44)?;
    println!("PASS Rail preserves row order and the page viewport across hover, and routes real row and page clicks.");

    restore(&ui, root)?;
    let more = "[data-key=other-read]";
    wait("the root's other branches can open the column", || {
        visible(&ui, more)
    })?;
    click_chrome(&ui, more)?;
    column_width(&ui, 308)?;
    click_column(&ui, &format!("[data-column-page='{old_child}']"))?;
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
    click_column(&ui, &format!("[data-column-page='{other}']"))?;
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
    column_width(&ui, 308)?;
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
    ui.pages.put_away_branch(marks)?;
    move_in_window(&ui, 22, 150)?;
    column_width(&ui, 308)?;
    click_column(&ui, ".column-away-all")?;
    move_in_window(&ui, 550, 235)?;
    column_width(&ui, 44)?;
    check(
        visible(&ui, &format!("{row} .column-closed-folder"))
            && visible(&ui, &format!("{row} .column-file-mark.present")),
        "a put-away folder in the rail keeps its download mark",
    )?;
    move_in_window(&ui, 22, 150)?;
    column_width(&ui, 308)?;
    click_column(&ui, ".column-away-all")?;
    move_in_window(&ui, 550, 235)?;
    column_width(&ui, 44)?;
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
    let cross = format!("[data-column-close='{old}']");
    check(
        attribute(&ui, &cross, "aria-label")? == "Put away 3 pages",
        "the folded cross names the number of pages it will put away",
    )?;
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

    reopen_then_leave(&ui, &base)?;
    actions(&ui, &base)?;
    stationary_cross(&ui, &base)?;
    keyboard_and_drag(&ui, &base)?;
    restored_drags(&ui, &base)?;
    Ok(())
}

fn attribute(ui: &Ui, selector: &str, name: &str) -> Result<Value> {
    chrome(
        ui,
        &format!(
            "document.querySelector({})?.getAttribute({}) ?? null",
            json!(selector),
            json!(name)
        ),
    )
}

fn column_page(id: VisitId) -> String {
    format!("[data-column-page='{id}']")
}

fn close_row(ui: &Ui, id: VisitId) -> Result<()> {
    hover_chrome(ui, &column_page(id))?;
    click_chrome(ui, &format!("[data-column-close='{id}']"))
}

fn mark(ui: &Ui, id: VisitId) -> Option<i64> {
    ui.pages.read(|b| b.visit(id)).unwrap().branch_settled_at
}

fn queue_from_page(ui: &Ui, element: &str, path: &str) -> Result<VisitId> {
    let parent = ui.snapshot()?.current;
    let (x, y) = element_point(ui, element)?;
    move_to(x, y)?;
    xdo(&["click", "2"])?;
    let queued = || {
        ui.snapshot()
            .ok()?
            .visits
            .into_iter()
            .find(|visit| visit.parent == parent && visit.url.path() == path)
    };
    wait("middle click queues a new column row", || {
        queued().is_some_and(|visit| visible(ui, &column_page(visit.id)))
    })?;
    Ok(queued().context("queued visit")?.id)
}

fn actions(ui: &Ui, base: &str) -> Result<()> {
    let root = open(ui, base, "Actions", None)?;
    let read = open(ui, base, "Branch-head", Some(root))?;
    let child = open(ui, base, "Branch-child", Some(read))?;
    let kept = open(ui, base, "Branch-kept", Some(read))?;
    click_chrome(ui, ".strip-keep")?;
    wait("the branch contains a kept page", || {
        ui.pages
            .read(|b| b.visit(kept))
            .is_ok_and(|v| v.later_at.is_some())
    })?;
    restore(ui, child)?;
    let nested = queue_from_page(ui, "queue", "/Queued")?;
    restore(ui, root)?;
    assert!(!visible(ui, &format!("[data-column-close='{root}']")));
    close_row(ui, read)?;
    wait("cross puts away the read branch", || {
        mark(ui, read).is_some()
    })?;
    wait("bottom Undo appears", || visible(ui, "#toast button"))?;
    check(
        text(ui, "#toast").contains("2 pages with dots"),
        "a cross reports both the kept and queued pages put away with the branch",
    )?;
    let (x, y, w, h) = rect(ui, "#toast button")?;
    wait("Undo is in the applied input region", || {
        chrome_input(ui).contains((x + w / 2.) as i32, (y + h / 2.) as i32)
    })?;
    click_chrome(ui, "#toast button")?;
    wait("Undo restores the branch from the toast", || {
        mark(ui, read).is_none() && visible(ui, &column_page(read))
    })?;
    check(
        ui.snapshot()?.current == Some(root)
            && attribute(ui, &column_page(root), "aria-current")? == "page",
        "Undo after closing another branch keeps the current page",
    )?;
    restore(ui, child)?;
    close_row(ui, read)?;
    wait("closing the current branch selects its parent", || {
        mark(ui, read).is_some() && ui.snapshot().is_ok_and(|s| s.current == Some(root))
    })?;
    wait("closed branch becomes a group", || {
        text(ui, "[data-column-away]") == "4 put away" && text(ui, ".column-heading b") == "1"
    })?;
    click_chrome(ui, "#toast button")?;
    wait("Undo returns to the descendant you were reading", || {
        mark(ui, read).is_none() && ui.snapshot().is_ok_and(|s| s.current == Some(child))
    })?;
    close_row(ui, read)?;
    wait("the branch is put away again", || {
        visible(ui, "[data-column-away]")
    })?;
    click_chrome(ui, "[data-column-away]")?;
    let head = column_page(read);
    wait("group lists the head with its descendant count", || {
        text(ui, &format!("{head} .column-name")) == "Branch-head"
            && text(ui, &format!("{head} .column-reopen")) == "+3 reopen"
    })?;
    click_chrome(ui, ".column-away-all")?;
    wait("header closes all groups", || {
        visible(ui, "[data-column-away]")
    })?;
    click_chrome(ui, ".column-away-all")?;
    wait("header opens all groups", || {
        visible(ui, &column_page(read))
    })?;
    hover_chrome(ui, &column_page(read))?;
    xdo(&["click", "3"])?;
    wait("put-away row opens its page menu", || {
        visible(ui, "#popover [data-node-action]")
    })?;
    check(
        text(ui, "#popover [data-node-action]") == "Reopen"
            && visible(ui, "[data-node-action='copy']")
            && !visible(ui, "[data-node-action='keep-for-later'], [data-node-action='remove-dot'], [data-node-action='branch'], [data-node-action='dismiss'], [data-node-action='put-away-branch']"),
        "the put-away menu starts with Reopen and offers actions for a closed page",
    )?;
    click_chrome(ui, "#popover [data-node-action]")?;
    wait("reopen selects the head and restores its child", || {
        mark(ui, read).is_none()
            && ui.snapshot().is_ok_and(|s| s.current == Some(read))
            && visible(ui, &column_page(child))
            && visible(ui, &column_page(nested))
    })?;
    println!("PASS Row crosses put away a read branch, return from a closed ancestor, and offer Undo. Groups disclose and reopen it.");

    let queued = queue_from_page(ui, "queue", "/Queued")?;
    close_row(ui, queued)?;
    wait(
        "cross dismisses rather than putting away the queued row",
        || {
            ui.pages.read(|b| b.visit(queued)).is_ok_and(|visit| {
                visit.dismissed_at.is_some() && visit.branch_settled_at.is_none()
            }) && !visible(ui, &column_page(queued))
        },
    )?;

    let chain_root = open(ui, base, "Group-root", None)?;
    let chain = open(ui, base, "Chain-parent", Some(chain_root))?;
    let chain_closed = open(ui, base, "Chain-put-away", Some(chain))?;
    let chain_leaf = open(ui, base, "Chain-leaf", Some(chain))?;
    let path = open(ui, base, "Path-parent", Some(chain_root))?;
    let path_closed = open(ui, base, "Path-put-away", Some(path))?;
    let path_leaf = open(ui, base, "Path-leaf", Some(path))?;
    close_row(ui, chain_closed)?;
    wait("the chain parent has a put-away group", || {
        visible(ui, &format!("[data-column-away='{chain}']"))
    })?;
    close_row(ui, path_closed)?;
    wait("the path parent has a put-away group", || {
        visible(ui, &format!("[data-column-away='{path}']"))
    })?;
    let order = row_order(ui)?;
    for (parent, child, label) in [
        (
            chain,
            chain_leaf,
            "the chain parent's group sits directly under its row",
        ),
        (
            path,
            path_leaf,
            "the path parent's group sits directly under its row",
        ),
    ] {
        let rows = order.as_array().context("column row order")?;
        let expected = [
            json!(parent.to_string()),
            json!(format!("away:{parent}")),
            json!(child.to_string()),
        ];
        check(rows.windows(3).any(|rows| rows == expected), label)?;
    }
    assert_eq!(ui.snapshot()?.current, Some(path_leaf));

    let tidy_root = open(ui, base, "Tidy-root", None)?;
    let here = open(ui, base, "Keep-on-path", Some(tidy_root))?;
    let below = open(ui, base, "Tidy-below", Some(here))?;
    let other = open(ui, base, "Tidy-other", Some(tidy_root))?;
    let other_child = open(ui, base, "Tidy-other-child", Some(other))?;
    let kept = open(ui, base, "Dotted", Some(tidy_root))?;
    click_chrome(ui, ".strip-keep")?;
    wait("kept page has a stored dot", || {
        ui.pages
            .read(|b| b.visit(kept))
            .is_ok_and(|v| v.later_at.is_some())
    })?;
    restore(ui, tidy_root)?;
    let playing = queue_from_page(ui, "queue-sound", "/Playing")?;
    restore(ui, playing)?;
    let (x, y) = element_point(ui, "tone")?;
    click_at(x, y)?;
    wait("audio fixture plays", || {
        ui.pages.playing_visits().contains(&playing)
    })?;
    restore(ui, here)?;
    wait(
        "Tidy is enabled with eligible branches and playing audio",
        || {
            visible(ui, ".column-tidy:not(:disabled)")
                && ui.pages.playing_visits().contains(&playing)
        },
    )?;
    assert!(visible(ui, &format!("{} .pending-dot", column_page(kept))));
    hover_chrome(ui, ".column-tidy")?;
    let caption = "#column-tidy-preview";
    wait(
        "Tidy previews the same three pages it then puts away",
        || visible(ui, caption) && text(ui, caption) == "Put away 3 pages",
    )?;
    click_chrome(ui, ".column-tidy")?;
    wait(
        "one Tidy marks both eligible heads and disables the button",
        || {
            mark(ui, below).is_some()
                && mark(ui, below) == mark(ui, other)
                && !visible(ui, &column_page(other_child))
                && visible(ui, ".column-tidy:disabled")
                && text(ui, "#toast").contains("Put away 3 pages")
        },
    )?;
    let empty_caption = text(ui, caption);
    check(
        visible(ui, caption) && empty_caption == "Nothing to put away",
        format!("disabled Tidy explains the empty state while the pointer stays in place, got {empty_caption:?}"),
    )?;
    assert!(mark(ui, kept).is_none() && mark(ui, playing).is_none());
    assert_eq!(ui.snapshot()?.current, Some(here));
    click_chrome(ui, ".column-away-all")?;
    wait("header opens both put-away groups", || {
        [below, other]
            .into_iter()
            .all(|id| visible(ui, &column_page(id)))
    })?;
    click_chrome(ui, "#toast button")?;
    wait("one Undo restores both heads and re-enables Tidy", || {
        mark(ui, below).is_none()
            && mark(ui, other).is_none()
            && visible(ui, ".column-tidy:not(:disabled)")
    })?;
    assert_eq!(ui.snapshot()?.current, Some(here));
    close_row(ui, other)?;
    wait("the second eligible branch is put away again", || {
        mark(ui, other).is_some() && visible(ui, ".column-tidy:not(:disabled)")
    })?;
    click_chrome(ui, ".column-tidy")?;
    wait("Tidy with one head reports one page", || {
        mark(ui, below).is_some() && text(ui, "#toast").contains("Put away 1 page")
    })?;
    assert!(!text(ui, "#toast").contains("with a dot"));
    let queued = queue_from_page(ui, "queue", "/Queued")?;
    key("ctrl+shift+e")?;
    wait("the path parent's row owns Delete", || {
        chrome_focused(ui, &column_page(here))
    })?;
    key("Delete")?;
    wait("Delete puts away the branch with the queued page", || {
        mark(ui, here).is_some()
            && !visible(ui, &column_page(queued))
            && text(ui, "#toast").contains("Keep-on-path")
    })?;
    check(
        text(ui, "#toast").contains("1 page with a dot"),
        "Delete reports the one dotted page put away with the branch",
    )?;
    println!("PASS A queued cross dismisses. Tidy skips a dotted and playing branch, and one Undo brings back both eligible heads.");
    Ok(())
}

fn stationary_cross(ui: &Ui, base: &str) -> Result<()> {
    for queued in [false, true] {
        let kind = if queued { "queued" } else { "read" };
        let root = open(ui, base, &format!("Stationary-cross-{kind}"), None)?;
        if !queued {
            let already_away = open(ui, base, "Already-away", Some(root))?;
            restore(ui, root)?;
            close_row(ui, already_away)?;
            wait("the put-away group is visible", || {
                visible(ui, "[data-column-away]")
            })?;
        }
        let (first, second) = if queued {
            let second = queue_from_page(ui, "queue", "/Queued")?;
            (open(ui, base, "First-cross", Some(root))?, second)
        } else {
            let first = open(ui, base, "First-cross", Some(root))?;
            (first, open(ui, base, "Second-cross", Some(root))?)
        };
        restore(ui, root)?;
        let removed = || {
            ui.pages
                .read(|b| b.visit(second))
                .is_ok_and(|v| v.dismissed_at.is_some() || v.branch_settled_at.is_some())
        };
        let (x, y) = chrome_point(ui, &format!("[data-column-close='{first}']"))?;
        hover_chrome(ui, &column_page(first))?;
        click_at(x, y)?;
        wait("the first click puts away its page", || {
            mark(ui, first).is_some()
        })?;
        let tooltip = if queued {
            "Dismiss Queued"
        } else {
            "Put away Second-cross"
        };
        let shown = format!(
            r#"(() => {{
            const cross = document.querySelector("[data-column-close='{second}']:hover");
            if (!cross) return false;
            const style = getComputedStyle(cross, '::after');
            return style.opacity === '1' && style.content === '"{tooltip}"';
        }})()"#
        );
        wait(
            "the next cross shows its tooltip under the stationary pointer",
            || chrome(ui, &shown).is_ok_and(|v| v == true),
        )?;
        pump(650);
        xdo(&["click", "1"])?;
        pump(250);
        check(
            !removed() && visible(ui, &column_page(second)),
            format!("a slow second click at the same spot leaves the {kind} row intact"),
        )?;
        click_at(x - 2, y)?;
        wait("moving the pointer enables the next cross", removed)?;
    }
    Ok(())
}

fn reopen_then_leave(ui: &Ui, base: &str) -> Result<()> {
    let root = open(ui, base, "Reopen-root", None)?;
    let children = [
        open(ui, base, "Reopen-first", Some(root))?,
        open(ui, base, "Reopen-second", Some(root))?,
        open(ui, base, "Reopen-third", Some(root))?,
    ];
    restore(ui, root)?;
    column_width(ui, 264)?;
    key("ctrl+shift+e")?;
    wait("the current row owns the keyboard", || {
        chrome_focused(ui, &column_page(root))
    })?;
    for head in children.into_iter().rev() {
        key("End")?;
        wait("the child row has keyboard focus", || {
            chrome_focused(ui, &column_page(head))
        })?;
        key("Delete")?;
        wait("read page is put away", || mark(ui, head).is_some())?;
    }
    mode(ui, "rail")?;
    move_in_window(ui, 22, 150)?;
    column_width(ui, 308)?;
    let away = "[data-column-away]";
    let reopen = format!("{} .column-reopen", column_page(children[0]));
    click_column(ui, away)?;
    wait("the put-away group exposes Reopen", || visible(ui, &reopen))?;
    click_column(ui, &reopen)?;
    wait("the reopened page is visible", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(children[0]))
    })?;
    column_width(ui, 308)?;
    move_in_window(ui, 540, 206)?;
    column_width(ui, 44)
        .context("moving from Reopen onto the page returns the column to the rail")?;
    mode(ui, "open")?;
    println!("PASS The hover column returns to the rail when the pointer leaves after reopening a branch.");
    Ok(())
}

fn keyboard_and_drag(ui: &Ui, base: &str) -> Result<()> {
    let destination = open(ui, base, "Drop-target", None)?;
    let root = open(ui, base, "Keyboard", None)?;
    let first = open(ui, base, "First-row", Some(root))?;
    let second = open(ui, base, "Second-row", Some(root))?;
    let outline = "getComputedStyle(document.activeElement).outlineStyle";
    let mut ring_failures = Vec::new();
    for (rest, width) in [("rail", 44), ("hidden", 0), ("open", 264)] {
        mode(ui, rest)?;
        restore(ui, root)?;
        move_in_window(ui, 500, 280)?;
        click_in_window(ui, 534, 255)?;
        key("ctrl+shift+e")?;
        column_width(ui, if rest == "rail" { 308 } else { 264 })?;
        wait("Show the tree puts native focus on Current", || {
            chrome_focused(ui, &column_page(root))
        })?;
        let (x, y) = column_point(ui, &column_page(first))?;
        move_to(x, y)?;
        xdo(&["mousedown", "1"])?;
        let pressed = wait("the pointer presses the first row", || {
            chrome_focused(ui, &column_page(first))
        });
        let press_ring = chrome(ui, outline);
        xdo(&["mouseup", "1"])?;
        pressed?;
        let press_ring = press_ring?;
        wait("the pointer click opens the first row", || {
            ui.snapshot().is_ok_and(|s| s.current == Some(first))
        })?;
        let click_ring = chrome(
            ui,
            &format!(
                "getComputedStyle(document.querySelector({})).outlineStyle",
                json!(column_page(first))
            ),
        )?;
        restore(ui, root)?;
        key("ctrl+shift+e")?;
        wait("Show the tree focuses the current row again", || {
            chrome_focused(ui, &column_page(root))
        })?;
        let shortcut_ring = chrome(ui, outline)?;
        if press_ring != "none" || click_ring != "none" || shortcut_ring != "solid" {
            ring_failures.push(format!(
                "{rest}: press {press_ring}, click {click_ring}, shortcut {shortcut_ring}",
            ));
        }
        key("Down")?;
        wait("Down walks to the first child", || {
            chrome_focused(ui, &column_page(first))
        })?;
        if chrome(ui, outline)? != "solid" {
            ring_failures.push(format!("{rest}: Down lacks a ring"));
        }
        key("Up")?;
        wait("Up walks back to the root", || {
            chrome_focused(ui, &column_page(root))
        })?;
        if rest == "open" {
            key("Down")?;
            key("Home")?;
            check(
                chrome_focused(ui, &column_page(root)),
                "Home focuses the first visible row",
            )?;
            key("ctrl+shift+e")?;
            key("End")?;
            check(
                chrome_focused(ui, &column_page(second)),
                "End focuses the last visible row",
            )?;
            key("ctrl+shift+e")?;
        }
        key("Down")?;
        wait("the first row owns Enter", || {
            chrome_focused(ui, &column_page(first))
        })?;
        key("Return")?;
        wait("Enter opens the first row", || {
            ui.snapshot().is_ok_and(|s| s.current == Some(first))
        })?;
        if rest == "open" {
            assert!(chrome_focused(ui, &column_page(first)));
            key("Down")?;
            key("Menu")?;
            wait("Menu opens the focused page's actions", || {
                text(ui, "#popover .node-menu-title > span:last-child") == "Second-row"
                    && visible(ui, "[data-node-action='keep-for-later']")
            })?;
            key("Escape")?;
            wait("menu Escape returns to its row", || {
                chrome_focused(ui, &column_page(second))
            })?;
            chrome(ui, "canopy.present(S.frame)")?;
            assert!(chrome_focused(ui, &column_page(second)));
            key("shift+F10")?;
            wait("Shift+F10 focuses the first page action", || {
                chrome_focused(ui, "[data-node-action='open']")
            })?;
            assert_eq!(chrome(ui, "(() => {const r=$('popover').getBoundingClientRect();return r.top>=0 && r.bottom<=innerHeight && r.right<=innerWidth})()")?, true);
            key("Down")?;
            assert!(chrome_focused(ui, "[data-node-action='new-tree']"));
            key("End")?;
            assert!(chrome_focused(ui, "#popover button:last-child"));
            key("Home")?;
            assert!(chrome_focused(ui, "[data-node-action='open']"));
            key("Down")?;
            key("Down")?;
            key("Down")?;
            assert!(chrome_focused(ui, "[data-node-action='copy']"));
            key("Return")?;
            wait("Copy address returns focus to its column row", || {
                chrome_focused(ui, &column_page(second))
            })?;
            let copied = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).wait_for_text();
            assert_eq!(
                copied.as_deref(),
                Some(format!("{base}/Second-row").as_str())
            );
            key("Delete")?;
            wait("Delete puts away that row", || mark(ui, second).is_some())?;
            let row = column_page(first);
            hover_chrome(ui, &row)?;
            xdo(&["click", "3"])?;
            wait("right-click opens the row's page menu", || {
                text(ui, "#popover .node-menu-title > span:last-child") == "First-row"
            })?;
            key("Escape")?;
            let queued = queue_from_page(ui, "queue", "/Queued")?;
            key("ctrl+shift+e")?;
            wait("focus returns to the current row", || {
                chrome_focused(ui, &row)
            })?;
            key("Down")?;
            wait("Down focuses the queued page", || {
                chrome_focused(ui, &column_page(queued))
            })?;
            key("Delete")?;
            wait(
                "Delete dismisses the queued page and keeps column focus",
                || {
                    ui.pages
                        .read(|b| b.visit(queued))
                        .is_ok_and(|visit| visit.dismissed_at.is_some())
                        && !visible(ui, &column_page(queued))
                        && chrome(ui, "!!document.activeElement.closest('#tree-column')")
                            .is_ok_and(|v| v == true)
                },
            )?;
        } else {
            check(
                column_width(ui, width).is_ok(),
                format!("Enter closes the {rest} overlay"),
            )?;
            let page_key = if rest == "rail" { "k" } else { "j" };
            key(page_key)?;
            check(
                eval(ui, "JSON.stringify(pageKeys.at(-1) || '')")? == page_key,
                format!("Enter sends the keyboard to the page in {rest}"),
            )?;
        }
        key("Escape")?;
        column_width(ui, width)?;
        wait("Escape gives keyboard focus back to the page", || {
            ui.pages.selected_page().native.has_focus()
        })?;
    }
    check(
        ring_failures.is_empty(),
        format!("only keyboard focus shows a row ring in every mode: {ring_failures:?}"),
    )?;
    println!("PASS Enter opens a row in every mode. Open keeps the keyboard on the row. Menu, Delete and Escape act on the focused row.");

    let target = chrome_point(ui, &format!("#tab-row .tab[data-id='{destination}']"))?;
    drag_row(ui, first, target, ".tab.page-drop-allowed", false)?;
    wait(
        "native column row drag moves the page onto the target tree",
        || {
            ui.pages
                .read(|b| b.visit(first))
                .is_ok_and(|visit| visit.parent == Some(destination))
        },
    )?;
    println!("PASS A page dragged from the column onto a tree tab moves to that tree.");
    Ok(())
}

fn drag_row(ui: &Ui, page: VisitId, target: (i32, i32), cue: &str, warning: bool) -> Result<()> {
    let row = column_page(page);
    wait("the drag source is visible in the column", || {
        visible(ui, &row)
    })?;
    let source = chrome_point(ui, &row)?;
    move_to(source.0, source.1)?;
    xdo(&["mousedown", "1"])?;
    pump(300);
    for step in 1..=18 {
        move_to(
            source.0 + (target.0 - source.0) * step / 18,
            source.1 + (target.1 - source.1) * step / 18,
        )?;
        pump(55);
    }
    let cue_seen = visible(ui, cue);
    let warning_seen = visible(ui, "#page-drag-warning")
        && text(ui, "#page-drag-warning").contains("drops its name and tab");
    xdo(&["mouseup", "1"])?;
    anyhow::ensure!(cue_seen, "dragging {page} shows the drop cue {cue}");
    anyhow::ensure!(
        !warning || warning_seen,
        "root drag shows the merge warning"
    );
    wait("drop cues clear on release", || {
        !visible(ui, cue) && !visible(ui, ".dragging")
    })
}

fn restored_drags(ui: &Ui, base: &str) -> Result<()> {
    let anchor = open(ui, base, "Drag-anchor", None)?;
    let target_root = open(ui, base, "Drag-destination", None)?;
    let root = open(ui, base, "Drag-root", None)?;
    let target = open(ui, base, "Drag-target", Some(root))?;
    let branch = open(ui, base, "Drag-branch", Some(root))?;
    let leaf = open(ui, base, "Drag-leaf", Some(branch))?;
    let parent = |id| ui.pages.read(|b| b.visit(id)).map(|v| v.parent);
    let tabs = || -> Result<Vec<VisitId>> {
        ui.pages.read(|b| {
            Ok(b.tree_states()?
                .into_iter()
                .filter(|tree| tree.place().is_tab())
                .map(|tree| tree.root.root())
                .collect::<Vec<_>>())
        })
    };
    let allowed = ".column-page.page-drop-allowed";
    let refused = ".column-page.page-drop-refused";
    let gap = "#tab-row.drop-target";

    drag_row(
        ui,
        branch,
        chrome_point(ui, &column_page(target))?,
        allowed,
        false,
    )?;
    wait("the branch is stored under the target row", || {
        parent(branch).is_ok_and(|p| p == Some(target))
    })?;
    check(
        parent(leaf)? == Some(branch),
        "a column row drag reparents the whole branch",
    )?;

    drag_row(ui, branch, page_point(ui, 850, 68)?, gap, false)?;
    wait("empty strip creates the last tab", || {
        tabs().is_ok_and(|tabs| tabs.last() == Some(&branch))
    })?;
    check(
        parent(branch)?.is_none(),
        "a column row on empty strip space creates a tree at the end of the tab order",
    )?;

    restore(ui, branch)?;
    let dest_tab = format!("#tab-row .tab[data-id='{target_root}']");
    drag_row(
        ui,
        branch,
        chrome_point(ui, &dest_tab)?,
        ".tab.page-drop-allowed",
        true,
    )?;
    wait("merge stores the root as a child", || {
        parent(branch).is_ok_and(|p| p == Some(target_root))
    })?;
    check(
        !tabs()?.contains(&branch) && parent(leaf)? == Some(branch),
        "a root row drag onto another tab warns and merges its tree",
    )?;

    let (x, _, _, _) = rect(ui, &format!("#tab-row .tab[data-id='{anchor}']"))?;
    let first_gap = page_point(ui, x as i32 + 2, 5)?;
    drag_row(ui, target_root, first_gap, gap, false)?;
    wait("root tree moves before the anchor tab", || {
        tabs().is_ok_and(|tabs| tabs.windows(2).any(|pair| pair == [target_root, anchor]))
    })?;
    check(
        parent(target_root)?.is_none() && parent(branch)? == Some(target_root),
        "a root row dropped on the tab-row gap reorders the tree without merging",
    )?;
    let topology = || -> Result<_> {
        let parents: Vec<_> = ui
            .snapshot()?
            .visits
            .into_iter()
            .map(|v| (v.id, v.parent))
            .collect();
        Ok((ui.pages.read(|b| b.tree_states())?, parents))
    };
    let before = topology()?;
    drag_row(
        ui,
        target_root,
        chrome_point(ui, &column_page(branch))?,
        refused,
        false,
    )?;
    check(
        topology()? == before,
        "a root row dropped on its own child is refused without changing the stored trees",
    )?;

    Ok(())
}
