mod common;
#[path = "common/http.rs"]
mod http;
use anyhow::{Context, Result};
use canopy::{
    browser::{NavigationTarget, VisitId},
    pages::Go,
    ui::Ui,
};
use common::*;
use gtk::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use url::Url;
use webkit2gtk::WebViewExt;

struct Site {
    origin: String,
    hits: Arc<Mutex<BTreeMap<String, usize>>>,
    released: Arc<Mutex<BTreeSet<String>>>,
    gated: Arc<Mutex<BTreeSet<String>>>,
    cancelled: Arc<Mutex<BTreeSet<String>>>,
}
impl Site {
    fn new() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let origin = format!("http://{}", listener.local_addr()?);
        let hits = Arc::new(Mutex::new(BTreeMap::<String, usize>::new()));
        let released = Arc::new(Mutex::new(BTreeSet::new()));
        let gated = Arc::new(Mutex::new(BTreeSet::new()));
        let cancelled = Arc::new(Mutex::new(BTreeSet::new()));
        let closed = cancelled.clone();
        let seen = hits.clone();
        let gates = released.clone();
        let held_paths = gated.clone();
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let closed = closed.clone();
                let seen = seen.clone();
                let gates = gates.clone();
                let held_paths = held_paths.clone();
                thread::spawn(move || {
                    let Ok(request) = http::request(&mut stream) else {
                        return;
                    };
                    let request = String::from_utf8_lossy(&request);
                    let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    *seen.lock().unwrap().entry(path.clone()).or_default() += 1;
                    let wait_while = |stream: &mut std::net::TcpStream,
                                      keep_waiting: &dyn Fn() -> bool|
                     -> bool {
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(20)));
                        let end = Instant::now() + Duration::from_secs(30);
                        while keep_waiting() && Instant::now() < end {
                            match stream.read(&mut [0; 1]) {
                                Ok(0) => {
                                    closed.lock().unwrap().insert(path.clone());
                                    return false;
                                }
                                Err(e)
                                    if !matches!(
                                        e.kind(),
                                        std::io::ErrorKind::WouldBlock
                                            | std::io::ErrorKind::TimedOut
                                    ) =>
                                {
                                    closed.lock().unwrap().insert(path.clone());
                                    return false;
                                }
                                _ => {}
                            }
                        }
                        true
                    };
                    if path == "/paint-later" {
                        let pad = " ".repeat(4096);
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n<!doctype html><html><head><title>Paint Later</title><!--{pad}--></head>"
                        );
                        if stream.write_all(head.as_bytes()).is_err() || stream.flush().is_err() {
                            return;
                        }
                        if !wait_while(&mut stream, &|| held_paths.lock().unwrap().contains(&path))
                        {
                            return;
                        }
                        let tail = "<body style='margin:0;background:#20b060'><h1>Paint Later</h1></body></html>";
                        let _ = stream.write_all(tail.as_bytes());
                        let _ = stream.flush();
                        return;
                    }
                    if path.starts_with("/hold") || path.starts_with("/resource") {
                        if !wait_while(&mut stream, &|| !gates.lock().unwrap().contains(&path)) {
                            return;
                        }
                    } else if held_paths.lock().unwrap().contains(&path)
                        && !wait_while(&mut stream, &|| held_paths.lock().unwrap().contains(&path))
                    {
                        return;
                    }
                    if path == "/fail" {
                        return;
                    }
                    let body = match path.as_str() {
                        "/red" => "<!doctype html><title>Red Page</title><body style='margin:0;background:#d02040'><input id='note'><a id='slow-child' href='/hold-in-tree'>Slow child</a></body>".to_owned(),
                        "/cold" => "<!doctype html><title>Cold Target</title><body style='margin:0;background:#2040d0'><h1>Cold Target</h1></body>".to_owned(),
                        "/hold-in-tree" => "<!doctype html><title>In Tree Child</title><body style='margin:0;background:#d0a020'><h1>In Tree Child</h1></body>".to_owned(),
                        _ => format!("<!doctype html><title>{path}</title><h1>{path}</h1><input id='note'><a href='/hold-link'>Slow link</a>{}", if path == "/busy" { "<img src='/resource-busy'>" } else { "" }),
                    };
                    let headers = if path == "/attachment" {
                        "Content-Disposition: attachment; filename=loading.txt\r\nContent-Type: text/plain"
                    } else {
                        "Content-Type: text/html\r\nCache-Control: no-store"
                    };
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\n{headers}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        Ok(Self {
            origin,
            hits,
            released,
            gated,
            cancelled,
        })
    }
    fn url(&self, path: &str) -> Url {
        Url::parse(&format!("{}{path}", self.origin)).unwrap()
    }
    fn hit(&self, path: &str) -> bool {
        self.hits.lock().unwrap().contains_key(path)
    }
    fn cancelled(&self, path: &str) -> bool {
        self.cancelled.lock().unwrap().contains(path)
    }
    fn count(&self, path: &str) -> usize {
        self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
    }
    fn release(&self, path: &str) {
        self.released.lock().unwrap().insert(path.into());
    }
    fn gate(&self, path: &str, on: bool) {
        let mut gated = self.gated.lock().unwrap();
        if on {
            gated.insert(path.into());
        } else {
            gated.remove(path);
        }
    }
}

fn arrived(ui: &Ui, path: &str) -> Result<VisitId> {
    wait(&format!("committed fixture page {path}"), || {
        ui.snapshot()
            .is_ok_and(|s| s.current_visit().is_some_and(|v| v.url.path() == path))
    })?;
    Ok(ui.snapshot()?.current.unwrap())
}
fn status(ui: &Ui, value: &str) -> bool {
    chrome(ui, "canopy.state().loading?.state").is_ok_and(|v| v == value)
}
fn idle(ui: &Ui) -> Result<()> {
    wait("idle native and chrome", || {
        !ui.pages.selected_page().native.is_loading()
            && status(ui, "idle")
            && !visible(ui, "#load-progress")
    })
}
const CURRENT_PAGE: &str = "#session-top-row [aria-current=page]";

fn main() -> Result<()> {
    let _runtime = private_runtime()?;
    let directory = tempfile::tempdir()?;
    std::env::set_var("HOME", directory.path());
    std::env::set_var("XDG_CONFIG_HOME", directory.path().join("config"));
    std::env::set_var("XDG_DATA_HOME", directory.path().join("data"));
    start(directory.path())?;
    let site = Site::new()?;
    let ui = Ui::new(directory.path())?;
    ui.window.show_all();
    ready(&ui)?;
    chrome(&ui, "intent('set-chrome-mode', {mode: 'top'})")?;
    idle(&ui)?;
    ui.pages.go(Go::Address {
        url: site.url("/source"),
        target: NavigationTarget::Root,
    })?;
    let source = arrived(&ui, "/source")?;
    idle(&ui)?;
    pump(1100);
    eval(
        &ui,
        "document.querySelector('#note').value = 'keep me'; JSON.stringify(true)",
    )?;
    let selected = ui.pages.selected_page().native;

    ui.pages.go(Go::Address {
        url: site.url("/hold-before-start"),
        target: NavigationTarget::Root,
    })?;
    let queued = ui.pages.foreground_loading_view().unwrap();
    assert!(!queued.is_loading());
    assert!(ui.pages.stop());
    assert!(!ui.pages.stop());
    idle(&ui)?;
    pump(300);
    assert!(!site.hit("/hold-before-start"));
    assert_eq!(ui.snapshot()?.current, Some(source));
    println!("PASS Stop before Started clears the queued attempt without needing Finished.");

    ui.pages.go(Go::Address {
        url: site.url("/hold-candidate"),
        target: NavigationTarget::Root,
    })?;
    wait("candidate request and progress", || {
        site.hit("/hold-candidate") && status(&ui, "busy") && visible(&ui, "#load-progress")
    })?;
    let candidate = ui.pages.foreground_loading_view().unwrap();
    assert!(candidate.is_loading());
    assert!(!selected.is_loading());
    assert_eq!(ui.pages.selected_page().native, selected);
    // A new tree has no page until it commits; its tab shows the load from the start.
    assert_eq!(
        chrome(&ui, "canopy.state().loading.page")?,
        serde_json::Value::Null
    );
    assert_eq!(
        chrome(
            &ui,
            "document.querySelector('#new-tree-tab .tab-title').textContent"
        )?,
        serde_json::json!(site.url("/").host_str().unwrap())
    );
    assert!(chrome(&ui, "canopy.state().loading.progress")?
        .as_u64()
        .is_some());
    key("ctrl+k")?;
    key("Escape")?;
    assert!(status(&ui, "busy"), "first Escape only closes the palette");
    key("Escape")?;
    idle(&ui)?;
    wait("candidate transport closed", || {
        site.cancelled("/hold-candidate")
    })?;
    assert_eq!(
        eval(&ui, "JSON.stringify(document.querySelector('#note').value)")?,
        "keep me"
    );
    site.release("/hold-candidate");
    pump(200);
    assert_eq!(ui.snapshot()?.current, Some(source));
    println!(
        "PASS A new tree's tab shows its progress; Escape priority preserves the old page's form."
    );

    eval(
        &ui,
        "document.querySelector('a').click(); JSON.stringify(true)",
    )?;
    wait("native navigation started", || {
        selected.is_loading() && status(&ui, "busy")
    })?;
    key("Escape")?;
    idle(&ui)?;
    assert_eq!(ui.snapshot()?.current, Some(source));
    assert_eq!(
        eval(&ui, "JSON.stringify(document.querySelector('#note').value)")?,
        "keep me"
    );
    site.release("/hold-link");
    println!("PASS Native page navigation stops and leaves the committed document usable.");

    ui.pages.go(Go::Address {
        url: site.url("/hold-old"),
        target: NavigationTarget::Root,
    })?;
    wait("old candidate started", || {
        site.hit("/hold-old") && status(&ui, "busy")
    })?;
    ui.pages.go(Go::Address {
        url: site.url("/hold-new"),
        target: NavigationTarget::Root,
    })?;
    wait("replacement candidate started", || {
        site.hit("/hold-new") && status(&ui, "busy")
    })?;
    site.release("/hold-old");
    pump(200);
    assert!(status(&ui, "busy"));
    assert_eq!(ui.snapshot()?.current, Some(source));
    assert!(ui.pages.stop());
    idle(&ui)?;
    site.release("/hold-new");
    println!(
        "PASS Replacing and dropping candidates cannot clear the replacement's loading state."
    );

    ui.pages.go(Go::Address {
        url: site.url("/source#part"),
        target: NavigationTarget::ChildOf(source),
    })?;
    idle(&ui)?;
    println!("PASS Same-document navigation clears loading without a native Finished.");

    ui.pages.go(Go::Address {
        url: site.url("/busy"),
        target: NavigationTarget::ChildOf(source),
    })?;
    let busy_visit = arrived(&ui, "/busy")?;
    let shown = format!("canopy.state().loading.page === '{busy_visit}' && document.querySelector('{CURRENT_PAGE}')?.dataset.sessionPageMain === '{busy_visit}'");
    wait("committed page and loading resource are shown", || {
        site.hit("/resource-busy")
            && ui.pages.selected_page().native.is_loading()
            && status(&ui, "busy")
            && chrome(&ui, &shown).is_ok_and(|value| value == true)
    })
    .with_context(|| {
        format!(
            "native URI {:?}, loading {}, expected {busy_visit}, chrome {:?}",
            ui.pages.selected_page().native.uri(),
            ui.pages.selected_page().native.is_loading(),
            chrome(&ui, "({loading:canopy.state().loading,pills:[...document.querySelectorAll('#session-top-row [aria-current=page]')].map(e=>e.dataset.sessionPageMain),buttons:canopy.state().buttons})")
        )
    })?;
    page_menu(&ui, CURRENT_PAGE)?;
    assert_eq!(
        text(&ui, "#popover [data-node-action=stop]"),
        "Stop loading"
    );
    chrome(&ui, "(() => { window.loadAction = document.querySelector('[data-node-action=stop]'); loadAction.focus(); return true; })()")?;
    hover_chrome(&ui, "#popover [data-node-action=stop]")?;
    xdo(&["mousedown", "1"])?;
    pump(80);
    site.release("/resource-busy");
    wait("native finishes under pressed Stop", || {
        !ui.pages.selected_page().native.is_loading() && status(&ui, "idle")
    })?;
    assert_eq!(
        text(&ui, "#popover [data-node-action=stop]"),
        "Stop loading"
    );
    assert_eq!(
        chrome(
            &ui,
            "loadAction === document.querySelector('[data-node-action=stop]')"
        )?,
        true
    );
    xdo(&["mouseup", "1"])?;
    pump(400);
    assert!(!ui.pages.selected_page().native.is_loading());
    assert_eq!(site.count("/busy"), 1, "releasing Stop must not reload");
    page_menu(&ui, CURRENT_PAGE)?;
    assert_eq!(text(&ui, "#popover [data-node-action=reload]"), "Reload");
    println!("PASS In-place commits retain progress; a pressed Stop keeps its DOM key and meaning through completion.");
    key("Escape")?;

    ui.pages.go(Go::Address {
        url: site.url("/hold-button"),
        target: NavigationTarget::Root,
    })?;
    wait("button candidate", || {
        site.hit("/hold-button") && status(&ui, "busy")
    })?;
    // A loading new tree stands on the new tree page; its tab's cross stops it.
    wait("loading new tree tab", || visible(&ui, "#new-tree-close"))?;
    click_chrome(&ui, "#new-tree-close")?;
    idle(&ui)?;
    wait("Stop returns the keyboard to the page", || {
        ui.pages.selected_page().native.has_focus()
    })?;
    site.release("/hold-button");
    println!("PASS Closing a loading new tree's tab cancels the candidate and returns the keyboard to the page.");

    let queued_count = ui.snapshot()?.visits.len();
    eval(&ui, "document.body.insertAdjacentHTML('beforeend', '<a id=queue href=/hold-background style=position:fixed;top:100px;left:20px>Queue</a>'); JSON.stringify(true)")?;
    let (x, y) = element_point(&ui, "queue")?;
    move_to(x, y)?;
    xdo(&["click", "2"])?;
    wait("waiting visit", || {
        ui.snapshot().is_ok_and(|s| s.visits.len() > queued_count)
    })?;
    let q = ui
        .snapshot()?
        .visits
        .iter()
        .find(|v| v.url.path() == "/hold-background")
        .unwrap()
        .id;
    wait("background request", || {
        site.hit("/hold-background") && ui.pages.background_view(q).is_some()
    })?;
    let background = ui.pages.background_view(q).unwrap();
    assert!(background.is_loading());
    assert!(status(&ui, "idle"));
    ui.pages.go(Go::Visit(q))?;
    wait("adopted candidate busy", || status(&ui, "busy"))?;
    assert!(ui.pages.stop());
    idle(&ui)?;
    wait("adopted network load cancelled", || {
        site.cancelled("/hold-background")
    })?;
    assert!(ui.pages.background_view(q).is_none());
    site.release("/hold-background");
    println!("PASS Background work stays quiet; Stop cancels an adopted preload rather than returning it to the pool.");

    ui.pages.go(Go::Address {
        url: site.url("/fail"),
        target: NavigationTarget::Root,
    })?;
    wait("failure requested", || site.hit("/fail"))?;
    idle(&ui)?;
    println!("PASS Network failure leaves the loading bar idle.");
    ui.pages.go(Go::Address {
        url: site.url("/attachment"),
        target: NavigationTarget::Root,
    })?;
    wait("download handed over", || {
        ui.downloads().is_ok_and(|d| !d.is_empty())
    })?;
    idle(&ui)?;
    println!("PASS Download handover leaves the loading bar idle.");
    ui.pages.go(Go::Visit(source))?;
    arrived(&ui, "/source")?;
    idle(&ui)?;
    assert_eq!(
        eval(&ui, "JSON.stringify(document.querySelector('#note').value)")?,
        "keep me"
    );
    ui.pages.go(Go::Address {
        url: site.url("/hold-settle"),
        target: NavigationTarget::ChildOf(source),
    })?;
    wait("foreground load before settling", || {
        site.hit("/hold-settle") && status(&ui, "busy")
    })?;
    let tree = ui
        .pages
        .read(|b| b.tree_states())?
        .into_iter()
        .find(|t| t.root.root() == source)
        .unwrap()
        .root;
    ui.pages.place_tree(tree, canopy::browser::Move::History)?;
    wait("settle cancels foreground activity", || {
        status(&ui, "idle") && !visible(&ui, "#load-progress")
    })?;
    site.release("/hold-settle");
    println!("PASS Direct hidden return publishes idle; settling cancels foreground activity.");
    ui.window.close();
    pump(100);

    new_tab_commit_before_paint(&site)?;
    cold_tree_switch_and_no_veil_cases(&site)?;
    Ok(())
}

fn viewport_pixel(ui: &Ui) -> Result<[u8; 3]> {
    let (_, x, y) = ui.window.window().context("window")?.origin();
    let allocation = ui.window.allocation();
    let image = gdk::Screen::default()
        .context("screen")?
        .root_window()
        .context("root")?
        .pixbuf(
            x + allocation.width() / 2,
            y + allocation.height() / 2,
            1,
            1,
        )
        .context("viewport pixel")?;
    let bytes = image.read_pixel_bytes();
    Ok([bytes[0], bytes[1], bytes[2]])
}

fn new_tab_commit_before_paint(site: &Site) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let ui = Ui::new(directory.path())?;
    ui.window.resize(1100, 760);
    ui.window.show_all();
    ready(&ui)?;
    idle(&ui)?;
    ui.pages.go(Go::Address {
        url: site.url("/red"),
        target: NavigationTarget::Root,
    })?;
    arrived(&ui, "/red")?;
    idle(&ui)?;
    wait("red page painted", || {
        viewport_pixel(&ui).is_ok_and(|p| p == [208, 32, 64])
    })?;

    site.gate("/paint-later", true);
    key("ctrl+t")?;
    wait("start page focused", || {
        chrome_focused(&ui, "#start-search")
    })?;
    click_chrome(&ui, "#start-search")?;
    wait("start input focused", || {
        chrome_focused(&ui, "#start-search")
    })?;
    type_text(site.url("/paint-later").as_str())?;
    wait("new tree input has paint-later URL", || {
        chrome(&ui, "document.getElementById('start-search').value")
            .is_ok_and(|v| v.as_str().is_some_and(|s| s.ends_with("/paint-later")))
    })?;
    key("Return")?;
    wait("paint-later requested", || site.hit("/paint-later"))?;
    arrived(&ui, "/paint-later")?;

    wait("start page hides once new tree commits", || {
        !visible(&ui, "#start")
    })?;
    pump(80);
    assert_ne!(
        viewport_pixel(&ui)?,
        [208, 32, 64],
        "previously active red page must not flash after New Tab commit"
    );
    assert!(
        visible(&ui, "#veil"),
        "veil must cover the new tree while its first paint is held"
    );

    site.gate("/paint-later", false);
    wait("veil lifts and green page paints", || {
        !visible(&ui, "#veil") && viewport_pixel(&ui).is_ok_and(|p| p == [32, 176, 96])
    })?;
    wait("new page receives keyboard focus", || {
        ui.pages.selected_page().native.has_focus()
    })?;
    println!("PASS New Tab commit-before-paint stays veiled until the new page paints.");
    ui.window.close();
    pump(100);
    Ok(())
}

fn cold_tree_switch_and_no_veil_cases(site: &Site) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let ui = Ui::new(directory.path())?;
    ui.window.resize(1100, 760);
    ui.window.show_all();
    ready(&ui)?;
    chrome(&ui, "intent('set-chrome-mode', {mode: 'top'})")?;
    idle(&ui)?;

    ui.pages.go(Go::Address {
        url: site.url("/red"),
        target: NavigationTarget::Root,
    })?;
    let red_root = arrived(&ui, "/red")?;
    idle(&ui)?;

    ui.pages.go(Go::Address {
        url: site.url("/cold"),
        target: NavigationTarget::Root,
    })?;
    let cold_root = arrived(&ui, "/cold")?;
    idle(&ui)?;
    pump(1100);

    click_chrome(&ui, &format!("#tab-row [data-id='{red_root}']"))?;
    arrived(&ui, "/red")?;
    idle(&ui)?;
    wait("red page visible before cold switch", || {
        viewport_pixel(&ui).is_ok_and(|p| p == [208, 32, 64])
    })?;
    eval(
        &ui,
        "const n = document.querySelector('#note'); n.value = 'keep me'; n.focus(); JSON.stringify(true)",
    )?;
    wait("red page focused before cold switch", || {
        ui.pages.selected_page().native.has_focus()
    })?;

    ui.pages.inject_memory_sample(Some(u64::MAX));
    wait("cold tree evicted from memory", || {
        !ui.pages.live_visits().contains(&cold_root)
    })?;
    pump(1100);

    site.gate("/cold", true);
    click_chrome(&ui, &format!("#tab-row [data-id='{cold_root}']"))?;
    wait(
        "cold switch activates tab, strip, veil, and title immediately",
        || {
            chrome(
            &ui,
            &format!(
                "document.querySelector(\"#tab-row [data-id='{cold_root}']\")?.getAttribute('aria-selected') === 'true' && document.querySelector('{CURRENT_PAGE}')?.dataset.sessionPageMain === '{cold_root}'"
            ),
        )
        .is_ok_and(|v| v == true)
            && visible(&ui, "#veil")
        },
    )?;
    assert!(
        text(&ui, "#veil").contains("Cold Target"),
        "veil must name the cold target, got: {}",
        text(&ui, "#veil")
    );
    assert!(
        ui.window.title().is_some_and(|t| t.contains("Cold Target")),
        "window title must name the cold target, got: {:?}",
        ui.window.title()
    );
    pump(80);
    assert_ne!(
        viewport_pixel(&ui)?,
        [208, 32, 64],
        "cold tree switch must veil the viewport instead of exposing the old red page"
    );

    key("Escape")?;
    idle(&ui)?;
    wait("Escape restores old page and lifts veil", || {
        !visible(&ui, "#veil")
            && chrome(
                &ui,
                &format!(
                    "document.querySelector(\"#tab-row [data-id='{red_root}']\")?.getAttribute('aria-selected') === 'true' && document.querySelector('{CURRENT_PAGE}')?.dataset.sessionPageMain === '{red_root}'"
                ),
            )
            .is_ok_and(|v| v == true)
            && viewport_pixel(&ui).is_ok_and(|p| p == [208, 32, 64])
    })?;
    assert_eq!(
        eval(&ui, "JSON.stringify(document.querySelector('#note').value)")?,
        "keep me"
    );
    wait("Escape returns keyboard focus to old page", || {
        ui.pages.selected_page().native.has_focus()
    })?;
    println!("PASS Cold tree switch updates tab, strip, title, and veil immediately; Escape preserves old page state and focus.");

    site.gate("/cold", false);
    click_chrome(&ui, &format!("#tab-row [data-id='{cold_root}']"))?;
    arrived(&ui, "/cold")?;
    idle(&ui)?;
    wait("cold target painted", || {
        !visible(&ui, "#veil") && viewport_pixel(&ui).is_ok_and(|p| p == [32, 64, 208])
    })?;

    assert!(
        ui.pages.live_visits().contains(&red_root) && ui.pages.live_visits().contains(&cold_root),
        "both trees must be warm for warm-switch check"
    );
    chrome(
        &ui,
        "(() => { window.__veilSeen = false; const v = document.getElementById('veil'); if (v) { if (!v.hidden) window.__veilSeen = true; new MutationObserver(() => { if (!v.hidden) window.__veilSeen = true; }).observe(v, { attributes: true, attributeFilter: ['hidden'] }); } return true; })()",
    )?;
    click_chrome(&ui, &format!("#tab-row [data-id='{red_root}']"))?;
    arrived(&ui, "/red")?;
    wait("warm return painted", || {
        viewport_pixel(&ui).is_ok_and(|p| p == [208, 32, 64])
    })?;
    assert_eq!(
        chrome(&ui, "window.__veilSeen")?,
        false,
        "warm tree switch must never show the veil"
    );
    println!("PASS Warm tree switch paints without showing the veil.");

    chrome(&ui, "(window.__veilSeen = false, true)")?;
    ui.pages.go(Go::Address {
        url: site.url("/hold-in-tree"),
        target: NavigationTarget::ChildOf(red_root),
    })?;
    wait("in-tree load busy", || {
        site.hit("/hold-in-tree") && status(&ui, "busy")
    })?;
    assert!(
        !visible(&ui, "#veil"),
        "in-tree load must not show the veil"
    );
    assert_eq!(
        viewport_pixel(&ui)?,
        [208, 32, 64],
        "in-tree load must keep showing the current page"
    );
    site.release("/hold-in-tree");
    arrived(&ui, "/hold-in-tree")?;
    idle(&ui)?;
    assert_eq!(
        chrome(&ui, "window.__veilSeen")?,
        false,
        "in-tree navigation must never show the veil"
    );
    println!("PASS In-tree navigation never shows the veil.");

    ui.window.close();
    pump(100);
    Ok(())
}
