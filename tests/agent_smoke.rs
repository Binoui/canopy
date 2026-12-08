mod common;
#[path = "common/http.rs"]
mod http;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::OsString,
    io::Write,
    net::TcpListener,
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use canopy::{
    browser::{NavigationTarget, PendingTarget, VisitId},
    forest::ForestProjection,
    pages::Go,
    ui::Ui,
};
use gtk::prelude::*;
use serde_json::{json, Value};
use webkit2gtk::{SettingsExt, WebViewExt};

const OFF: &str = "Changing trees from the command line is off. Turn it on in Canopy: \
                   Settings → Let agents change trees.";

/// A window on its own data folder, and a site whose every page says its own path.
struct Fixture {
    ui: Rc<Ui>,
    origin: String,
    hits: Arc<Mutex<BTreeMap<String, usize>>>,
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Result<Self> {
        let directory = tempfile::tempdir()?;
        let ui = show(directory.path())?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let origin = format!("http://{}", listener.local_addr()?);
        let hits = Arc::new(Mutex::new(BTreeMap::<String, usize>::new()));
        let counts = hits.clone();
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let counts = counts.clone();
                thread::spawn(move || {
                    let Ok(request) = http::request(&mut stream) else {
                        return;
                    };
                    let text = String::from_utf8_lossy(&request);
                    let path = text.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    *counts.lock().unwrap().entry(path.clone()).or_default() += 1;
                    if path.starts_with("/slow") {
                        thread::sleep(Duration::from_secs(2));
                    }
                    let mut body = format!(
                        "<!doctype html><title>Page {path}</title><input id=field><p>Words of {path}.</p>"
                    );
                    if path == "/form" {
                        body.push_str(
                            "<form method=post action=/result><button id=send>Send</button></form>",
                        );
                    }
                    if path == "/sound" {
                        body.push_str(
                            "<button id=tone onclick='const audio = new AudioContext(), tone = audio.createOscillator(), gain = audio.createGain(); gain.gain.value = 0.001; tone.connect(gain).connect(audio.destination); tone.start(); audio.resume()'>Play</button>",
                        );
                    }
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                });
            }
        });
        Ok(Self {
            ui,
            origin,
            hits,
            directory,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    fn hits(&self, path: &str) -> usize {
        *self.hits.lock().unwrap().get(path).unwrap_or(&0)
    }

    /// Opens `path` as a new tree and waits until it is the page on screen.
    fn root(&self, path: &str) -> Result<VisitId> {
        self.ui.pages.open_roots(&[self.url(path).parse()?])?;
        self.shows(path)?;
        Ok(self.ui.snapshot()?.current.unwrap())
    }

    fn shows(&self, path: &str) -> Result<()> {
        common::wait("the page on screen", || {
            self.ui
                .snapshot()
                .is_ok_and(|s| s.current_visit().is_some_and(|v| v.url.path() == path))
                && !self.ui.pages.selected_page().native.is_loading()
        })?;
        common::pump(200);
        Ok(())
    }

    /// Turns Settings → Let agents change trees on or off by clicking its row.
    fn click_switch(&self, on: bool) -> Result<()> {
        common::open_settings(&self.ui)?;
        common::click_chrome(&self.ui, "#agent-writes")?;
        common::wait("the switch", || switch(&self.ui) == Some(on))?;
        common::key("Escape")?;
        common::wait("Settings closed", || {
            !common::visible(&self.ui, "#popover #agent-writes")
        })
    }

    fn forest(&self) -> Result<ForestProjection> {
        self.ui
            .pages
            .read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))
    }

    /// What a change must leave as it found it.
    fn screen(&self) -> Result<Screen> {
        Ok(Screen {
            shown: self.ui.snapshot()?.current,
            pending: self.ui.pages.pending_target(),
            page: self.ui.pages.selected_page().native.clone(),
            focus: self.ui.window.focused_widget(),
            active: self.ui.window.is_active(),
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.ui.window.close();
        common::pump(100);
    }
}

/// Another app's window, which lies over Canopy's and has the focus.
struct OtherApp(gtk::Window);

impl OtherApp {
    fn cover(ui: &Ui) -> Result<Self> {
        let other = Self(gtk::Window::new(gtk::WindowType::Toplevel));
        other.0.set_title("Another app");
        other.0.set_default_size(300, 200);
        let magenta = gtk::CssProvider::new();
        magenta.load_from_data(b"window { background: #ff00ff; }")?;
        other
            .0
            .style_context()
            .add_provider(&magenta, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        other.0.show_all();
        common::wait("another window takes the focus", || {
            let id = std::process::Command::new("xdotool")
                .args(["search", "--onlyvisible", "--name", "Another app"])
                .output()
                .ok()
                .and_then(|found| String::from_utf8(found.stdout).ok())
                .and_then(|ids| ids.lines().last().map(str::to_owned));
            id.is_some_and(|id| common::xdo(&["windowfocus", &id]).is_ok()) && other.is_in_front(ui)
        })?;
        Ok(other)
    }

    /// It has the focus, and the colour on screen inside it is its own, so it is on top.
    fn is_in_front(&self, ui: &Ui) -> bool {
        let (_, x, y) = self.0.window().unwrap().origin();
        let pixel = gtk::gdk::Window::default_root_window()
            .pixbuf(x + 150, y + 100, 1, 1)
            .unwrap();
        self.0.is_active()
            && !ui.window.is_active()
            && pixel.read_pixel_bytes()[..3] == [255, 0, 255]
    }
}

impl Drop for OtherApp {
    fn drop(&mut self) {
        self.0.close();
        common::pump(100);
    }
}

#[derive(Debug, PartialEq)]
struct Screen {
    shown: Option<VisitId>,
    pending: Option<PendingTarget>,
    page: webkit2gtk::WebView,
    focus: Option<gtk::Widget>,
    active: bool,
}

fn show(directory: &Path) -> Result<Rc<Ui>> {
    let ui = Ui::new(directory)?;
    ui.window.show_all();
    common::ready(&ui)?;
    Ok(ui)
}

/// Whether the Settings row reads on. `None` while Settings is closed.
fn switch(ui: &Ui) -> Option<bool> {
    common::chrome(
        ui,
        "document.getElementById('agent-writes')?.getAttribute('aria-checked') ?? null",
    )
    .ok()?
    .as_str()?
    .parse()
    .ok()
}

/// Answers one `canopy session …` line as the window does for the socket.
fn session(ui: &Ui, words: &[&str]) -> Result<Value> {
    let mut line = vec![OsString::from("session")];
    line.extend(words.iter().map(OsString::from));
    let call = canopy::agent::parse(&line).context("a session line")??;
    let answered = Rc::new(RefCell::new(None));
    let slot = answered.clone();
    ui.answer(call.ask, move |answer| {
        assert!(slot.replace(Some(answer)).is_none(), "answered twice");
    });
    common::wait("the answer", || answered.borrow().is_some())?;
    let answer = answered.borrow_mut().take().unwrap();
    answer
}

fn refusal(ui: &Ui, words: &[&str]) -> String {
    session(ui, words).unwrap_err().to_string()
}

fn ids(answer: &Value) -> Vec<String> {
    answer["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|page| page["id"].as_str().unwrap().to_owned())
        .collect()
}

fn page(id: &str) -> VisitId {
    id.parse().unwrap()
}

fn changes_are_refused_until_the_settings_row_is_clicked() -> Result<()> {
    let f = Fixture::new()?;
    let shown = f.root("/shown")?.to_string();
    let file = f.directory.path().join("agent-writes");
    let stored = || {
        f.ui.pages
            .read(|b| Ok::<_, anyhow::Error>((b.snapshot()?, b.tree_states()?)))
    };
    let before = stored()?;
    let (tree, source) = (f.url("/tree"), f.url("/source"));
    let lines: [&[&str]; 3] = [
        &["open", &tree],
        &["open", &source, "--under", &shown],
        &["name", &shown, "Research"],
    ];
    for line in lines {
        assert_eq!(refusal(&f.ui, line), OFF);
    }
    assert!(!file.exists());
    std::fs::write(&file, "on")?;
    common::pump(300);
    for line in lines {
        assert_eq!(
            refusal(&f.ui, line),
            OFF,
            "writing the file by hand turns nothing on while Canopy runs"
        );
    }
    assert!(before == stored()?);
    assert_eq!((before.0.visits.len(), before.1.len()), (1, 1));
    std::fs::remove_file(&file)?;

    common::open_settings(&f.ui)?;
    assert_eq!(switch(&f.ui), Some(false));
    assert_eq!(
        common::text(&f.ui, "#agent-writes .grow"),
        "Let agents change trees"
    );
    f.click_switch(true)?;
    assert_eq!(std::fs::read_to_string(&file)?, "on");
    let named = session(&f.ui, &["name", &shown, "Research"])?;
    assert_eq!(named["name"], "Research");
    common::wait("the tab takes the name", || {
        common::text(&f.ui, ".tab[aria-selected=true] .tab-name") == "Research"
    })?;

    f.click_switch(false)?;
    assert_eq!(std::fs::read_to_string(&file)?, "off");
    assert_eq!(refusal(&f.ui, &["name", &shown, "Again"]), OFF);
    assert_eq!(stored()?.1[0].name.as_deref(), Some("Research"));

    f.click_switch(true)?;
    f.ui.window.close();
    common::pump(100);
    let reopened = show(f.directory.path())?;
    let named = session(&reopened, &["name", &shown, "After a restart"])?;
    assert_eq!(named["name"], "After a restart");
    reopened.window.close();
    common::pump(100);
    Ok(())
}

fn a_change_leaves_the_screen_the_pending_load_the_focus_and_the_window_alone() -> Result<()> {
    let f = Fixture::new()?;
    let shown = f.root("/shown")?.to_string();
    f.click_switch(true)?;
    common::focus_window()?;
    f.ui.pages.selected_page().native.grab_focus();
    common::wait("the page has the focus", || {
        f.ui.window.is_active() && f.ui.pages.selected_page().native.is_focus()
    })?;
    let change_everything = |round: &str| -> Result<()> {
        let tree = f.url(&format!("/tree-{round}"));
        let source = f.url(&format!("/source-{round}"));
        session(&f.ui, &["name", &shown, "Named", round])?;
        session(&f.ui, &["open", &tree])?;
        let under = session(&f.ui, &["open", &source, "--under", &shown])?;
        let source = page(&ids(&under)[0]);
        common::wait("the source loads in the background", || {
            f.ui.pages.loaded_visits().contains(&source)
        })?;
        common::pump(300);
        Ok(())
    };

    let before = f.screen()?;
    assert!(before.active && before.pending.is_none());
    change_everything("focused")?;
    assert_eq!(f.screen()?, before);
    assert!(f.ui.pages.selected_page().native.is_focus());

    let other = OtherApp::cover(&f.ui)?;
    let before = f.screen()?;
    change_everything("behind")?;
    assert_eq!(f.screen()?, before);
    assert!(
        other.is_in_front(&f.ui),
        "the other window keeps the focus and stays on top"
    );
    drop(other);

    f.ui.pages.go(Go::Address {
        url: f.url("/slow").parse()?,
        target: NavigationTarget::Root,
    })?;
    common::wait("a load is on its way", || {
        f.ui.pages.pending_target().is_some()
    })?;
    // Starting a load moves the focus to the chrome by itself, a few milliseconds in.
    common::pump(300);
    let before = f.screen()?;
    assert!(before.pending.is_some());
    let tree = f.url("/tree-pending");
    let source = f.url("/source-pending");
    session(&f.ui, &["name", &shown, "Named while loading"])?;
    session(&f.ui, &["open", &tree])?;
    session(&f.ui, &["open", &source, "--under", &shown])?;
    assert_eq!(f.screen()?, before, "the pending load is still the same");
    f.shows("/slow")?;
    assert_eq!(f.hits("/slow"), 1);
    Ok(())
}

fn a_new_tree_is_a_tab_with_a_dot_that_loads_when_it_is_selected() -> Result<()> {
    let f = Fixture::new()?;
    let shown = f.root("/shown")?;
    f.click_switch(true)?;
    let answer = session(&f.ui, &["open", &f.url("/first"), &f.url("/second")])?;
    let roots = ids(&answer);
    assert_eq!(
        answer,
        json!({ "pages": [
            { "id": roots[0], "tree": roots[0], "url": f.url("/first"), "new": true },
            { "id": roots[1], "tree": roots[1], "url": f.url("/second"), "new": true },
        ] })
    );
    let tab = |root: &str| format!(".tab[data-id='{root}']");
    common::wait("two tabs with a dot at the end of the row", || {
        common::chrome(
            &f.ui,
            "S.frame.tabs.map((tab) => [tab.id, tab.pending, tab.active])",
        )
        .is_ok_and(|tabs| {
            tabs == json!([
                [shown.to_string(), 0, true],
                [roots[0], 1, false],
                [roots[1], 1, false],
            ])
        }) && roots
            .iter()
            .all(|root| common::visible(&f.ui, &format!("{} .unread-dot", tab(root))))
    })?;
    common::pump(600);
    assert_eq!((f.hits("/first"), f.hits("/second")), (0, 0), "not loaded");
    assert!(f.ui.pages.loaded_visits().is_empty());
    assert_eq!(f.ui.snapshot()?.current, Some(shown));
    let forest = f.forest()?;
    for root in &roots {
        let visit = forest.visit(page(root)).unwrap();
        assert!(visit.opened_at.is_some() && visit.later_at.is_some());
        assert!(visit.title.is_empty());
    }

    common::click_chrome(&f.ui, &tab(&roots[0]))?;
    f.shows("/first")?;
    assert_eq!((f.hits("/first"), f.hits("/second")), (1, 0));
    common::wait("arriving clears the dot", || {
        !common::visible(&f.ui, &format!("{} .unread-dot", tab(&roots[0])))
            && common::visible(&f.ui, &format!("{} .unread-dot", tab(&roots[1])))
    })?;
    let forest = f.forest()?;
    let first = forest.visit(page(&roots[0])).unwrap();
    assert_eq!(
        (first.later_at, first.title.as_str()),
        (None, "Page /first")
    );
    assert!(forest.visit(page(&roots[1])).unwrap().later_at.is_some());
    Ok(())
}

fn a_page_opened_under_the_shown_page_loads_in_the_background_and_can_be_read() -> Result<()> {
    let f = Fixture::new()?;
    let shown = f.root("/shown")?.to_string();
    f.click_switch(true)?;
    let line = [
        "open",
        &f.url("/source-a"),
        &f.url("/source-b"),
        "--under",
        &shown,
    ];
    let answer = session(&f.ui, &line)?;
    let sources = ids(&answer);
    assert_eq!(
        answer,
        json!({ "pages": [
            { "id": sources[0], "tree": shown, "url": f.url("/source-a"), "new": true },
            { "id": sources[1], "tree": shown, "url": f.url("/source-b"), "new": true },
        ] })
    );
    common::wait("both sources load in the background", || {
        sources
            .iter()
            .all(|id| f.ui.pages.loaded_visits().contains(&page(id)))
    })?;
    common::wait("the chrome draws them as loaded waiting pages", || {
        sources.iter().all(|id| {
            common::chrome(
                &f.ui,
                &format!("[S.frame.visits['{id}'].dot, S.frame.visits['{id}'].loaded]"),
            )
            .is_ok_and(|drawn| drawn == json!(["queued", true]))
        })
    })?;
    assert_eq!((f.hits("/source-a"), f.hits("/source-b")), (1, 1));
    assert_eq!(f.ui.snapshot()?.current.unwrap().to_string(), shown);
    let forest = f.forest()?;
    for id in &sources {
        let visit = forest.visit(page(id)).unwrap();
        assert!(visit.opened_at.is_none(), "still a waiting page");
        assert_eq!(visit.parent.unwrap().to_string(), shown);
        assert!(forest.is_waiting(visit.id));
    }

    let read = session(&f.ui, &["read", &sources[0]])?;
    assert_eq!(read["from"], "live");
    assert_eq!(read["title"], "Page /source-a");
    assert_eq!(read["text"].as_str().unwrap().trim(), "Words of /source-a.");
    let tree = session(&f.ui, &["tree", &shown])?;
    assert_eq!(tree["waiting"], 2);
    let marks: Vec<&Value> = tree["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|page| &page["marks"])
        .collect();
    assert_eq!(
        marks,
        [
            &json!(["shown"]),
            &json!(["waiting", "loaded"]),
            &json!(["waiting", "loaded"])
        ]
    );

    let again = session(&f.ui, &line)?;
    assert_eq!(ids(&again), sources);
    assert_eq!(
        (&again["pages"][0]["new"], &again["pages"][1]["new"]),
        (&json!(false), &json!(false))
    );
    common::pump(600);
    assert_eq!((f.hits("/source-a"), f.hits("/source-b")), (1, 1));
    assert_eq!(f.ui.snapshot()?.visits.len(), 3);
    assert_eq!(
        refusal(&f.ui, &["open", &f.url("/deeper"), "--under", &sources[0]]),
        format!(
            "Page {} is still waiting to be read, so open pages under its parent {shown}.",
            sources[0]
        )
    );
    Ok(())
}

/// The ids of the open trees, in the order of their tabs in the strip.
fn tabs(ui: &Ui) -> Vec<String> {
    common::chrome(ui, "S.frame.tabs.map((tab) => tab.id)")
        .ok()
        .and_then(|tabs| serde_json::from_value(tabs).ok())
        .unwrap_or_default()
}

fn shown_refusal(tree: VisitId) -> String {
    format!(
        "The Canopy window rests on the tree {tree} now, and a command never changes where it \
         rests."
    )
}

fn putting_a_background_tree_away_leaves_the_screen_and_releases_its_pages() -> Result<()> {
    let f = Fixture::new()?;
    let first = f.root("/first")?;
    f.click_switch(true)?;
    let under = session(
        &f.ui,
        &[
            "open",
            &f.url("/first-source"),
            "--under",
            &first.to_string(),
        ],
    )?;
    let source = page(&ids(&under)[0]);
    common::wait("the source loads in the background", || {
        f.ui.pages.loaded_visits().contains(&source)
    })?;
    let second = f.root("/second")?;
    let third = f.root("/third")?;
    let shown = f.root("/shown")?;
    let all = [first, second, third, shown].map(|tree| tree.to_string());
    common::wait("four tabs, and the earlier pages still in memory", || {
        let hidden = f.ui.pages.hidden_visits();
        tabs(&f.ui) == all
            && [first, second, third]
                .iter()
                .all(|page| hidden.contains(page))
    })?;
    assert!(f.ui.pages.loaded_visits().contains(&source));
    common::focus_window()?;
    f.ui.pages.selected_page().native.grab_focus();
    common::wait("the page has the focus", || {
        f.ui.window.is_active() && f.ui.pages.selected_page().native.is_focus()
    })?;

    let before = f.screen()?;
    let closed = session(&f.ui, &["close", &first.to_string()])?;
    assert_eq!(
        closed,
        json!({
            "id": first.to_string(),
            "name": "Page /first",
            "place": "history",
            "page_count": 2,
            "waiting": 1,
        })
    );
    common::wait(
        "the tab leaves the strip and its pages leave memory",
        || {
            tabs(&f.ui) == all[1..]
                && !f.ui.pages.hidden_visits().contains(&first)
                && !f.ui.pages.loaded_visits().contains(&source)
        },
    )?;
    common::pump(300);
    assert_eq!(f.screen()?, before);
    assert!(f.ui.pages.selected_page().native.is_focus());
    assert_eq!(common::toast_text(&f.ui), None, "no Undo is offered");
    assert_eq!(session(&f.ui, &["close", &first.to_string()])?, closed);
    assert_eq!(
        session(&f.ui, &["tree", &source.to_string()])?["place"],
        "history"
    );

    let other = OtherApp::cover(&f.ui)?;
    let before = f.screen()?;
    let saved = session(&f.ui, &["save", &second.to_string()])?;
    assert_eq!(
        (&saved["id"], &saved["place"]),
        (&json!(second.to_string()), &json!("saved"))
    );
    common::wait("the saved tree's tab and page are gone too", || {
        tabs(&f.ui) == all[2..] && !f.ui.pages.hidden_visits().contains(&second)
    })?;
    common::pump(300);
    assert_eq!(f.screen()?, before);
    assert!(
        other.is_in_front(&f.ui),
        "the other window keeps the focus and stays on top"
    );
    drop(other);
    assert_eq!(
        common::toast_text(&f.ui),
        None,
        "no toast says it was saved"
    );
    assert_eq!(
        session(&f.ui, &[])?["saved"][0]["id"],
        second.to_string(),
        "first in saved for later"
    );

    let before = f.screen()?;
    for word in ["close", "save"] {
        assert_eq!(
            refusal(&f.ui, &[word, &shown.to_string()]),
            shown_refusal(shown)
        );
    }
    common::pump(300);
    assert_eq!(tabs(&f.ui), all[2..], "the shown tree stays");
    assert_eq!(f.screen()?, before);

    let planted = session(&f.ui, &["open", &f.url("/slow-tree")])?;
    let slow = page(&ids(&planted)[0]);
    f.ui.pages.go(Go::Visit(slow))?;
    common::wait("a load is heading to the new tree", || {
        f.ui.pages.pending_target() == Some(PendingTarget::Visit(slow))
    })?;
    // Starting a load moves the focus to the chrome by itself, a few milliseconds in.
    common::pump(300);
    let before = f.screen()?;
    assert_eq!(
        refusal(&f.ui, &["close", &slow.to_string()]),
        format!(
            "Canopy is opening a page of the tree {slow} now, and a command never changes \
             where the screen is heading."
        )
    );
    assert_eq!(
        session(&f.ui, &["close", &third.to_string()])?["place"],
        "history"
    );
    assert!(!f.ui.pages.hidden_visits().contains(&third));
    assert_eq!(f.screen()?, before, "the pending load is still the same");
    f.shows("/slow-tree")?;
    assert_eq!(f.hits("/slow-tree"), 1);
    assert_eq!(tabs(&f.ui), [shown.to_string(), slow.to_string()]);
    Ok(())
}

fn the_tree_under_the_new_tree_tab_is_not_put_away() -> Result<()> {
    let f = Fixture::new()?;
    let tree = f.root("/first")?;
    f.click_switch(true)?;
    common::key("ctrl+t")?;
    common::wait("the New tree tab covers the page", || {
        common::visible(&f.ui, "#new-tree-tab[aria-selected=true]")
    })?;
    for word in ["close", "save"] {
        assert_eq!(
            refusal(&f.ui, &[word, &tree.to_string()]),
            shown_refusal(tree)
        );
    }
    assert_eq!(tabs(&f.ui), [tree.to_string()]);
    Ok(())
}

fn a_tree_with_a_page_playing_sound_is_not_put_away() -> Result<()> {
    let f = Fixture::new()?;
    let sound = f.root("/sound")?;
    let (x, y) = common::element_point(&f.ui, "tone")?;
    common::click_at(x, y)?;
    common::wait("WebKit reports the sound", || {
        f.ui.pages.playing_visits().contains(&sound)
    })?;
    f.click_switch(true)?;
    let shown = f.root("/shown")?;
    common::wait("the page plays on while it is hidden", || {
        f.ui.pages.hidden_visits().contains(&sound) && f.ui.pages.playing_visits().contains(&sound)
    })?;
    let all = [sound, shown].map(|tree| tree.to_string());
    common::wait("two tabs", || tabs(&f.ui) == all)?;

    let before = f.screen()?;
    for word in ["close", "save"] {
        assert_eq!(
            refusal(&f.ui, &[word, &sound.to_string()]),
            format!(
                "A page of the tree {sound} is playing sound, and a command never stops what \
                 the user is listening to."
            )
        );
    }
    common::pump(300);
    assert_eq!(tabs(&f.ui), all, "the playing tree stays");
    assert!(
        f.ui.pages.playing_visits().contains(&sound),
        "the sound goes on"
    );
    assert_eq!(f.screen()?, before);
    Ok(())
}

fn a_form_question_stays_open_while_another_tree_is_put_away() -> Result<()> {
    let f = Fixture::new()?;
    let first = f.root("/first")?;
    let second = f.root("/second")?;
    f.click_switch(true)?;
    let form = f.root("/form")?;
    WebViewExt::settings(&f.ui.pages.selected_page().native)
        .context("page settings")?
        .set_enable_page_cache(false);
    let (x, y) = common::element_point(&f.ui, "send")?;
    common::click_at(x, y)?;
    f.shows("/result")?;
    let result = f.ui.snapshot()?.current.unwrap();
    f.ui.pages.go(Go::Address {
        url: f.url("/after").parse()?,
        target: NavigationTarget::ChildOf(result),
    })?;
    f.shows("/after")?;
    common::key("alt+Left")?;
    let open = || common::visible(&f.ui, "#form-return") && f.ui.pages.has_form_return();
    common::wait("Back asks before it sends the form again", open)?;
    common::pump(300);

    let before = f.screen()?;
    let unanswered = |after: &str| -> Result<()> {
        common::pump(300);
        assert!(open(), "the question is still open after {after}");
        assert_eq!(f.hits("/result"), 1, "the form was not sent again");
        assert_eq!(f.screen()?, before);
        assert_eq!(
            f.ui.snapshot()?.current_visit().unwrap().url.path(),
            "/after"
        );
        Ok(())
    };
    let closed = session(&f.ui, &["close", &first.to_string()])?;
    assert_eq!(closed["place"], "history");
    common::wait("the closed tree's page leaves memory", || {
        !f.ui.pages.hidden_visits().contains(&first)
    })?;
    unanswered("another tree was closed")?;
    assert_eq!(
        refusal(&f.ui, &["close", &form.to_string()]),
        shown_refusal(form)
    );
    unanswered("its own tree was refused")?;

    // Answering no leaves the page where it was, once the history cursor is back. Until
    // then a navigation may be waiting, so a put-away is refused instead of guessing.
    f.ui.pages.answer_form_return(false);
    assert_eq!(
        refusal(&f.ui, &["save", &second.to_string()]),
        "Canopy is switching pages, so try again in a moment."
    );
    common::wait("the question is gone", || !f.ui.pages.has_form_return())?;
    assert_eq!(
        session(&f.ui, &["save", &second.to_string()])?["place"],
        "saved"
    );
    assert_eq!(
        f.ui.snapshot()?.current_visit().unwrap().url.path(),
        "/after"
    );
    Ok(())
}

fn over_budget_a_page_opened_under_the_shown_page_waits_unloaded() -> Result<()> {
    let f = Fixture::new()?;
    let shown = f.root("/shown")?.to_string();
    f.click_switch(true)?;
    let answer = session(&f.ui, &["open", &f.url("/source"), "--under", &shown])?;
    let source = ids(&answer)[0].clone();
    common::pump(2500);
    assert_eq!(f.hits("/source"), 0);
    assert!(f.ui.pages.loaded_visits().is_empty());
    assert!(refusal(&f.ui, &["read", &source])
        .starts_with("This page is waiting and has not loaded yet."));
    Ok(())
}

fn main() -> Result<()> {
    let _runtime = common::private_runtime()?;
    let directory = tempfile::tempdir()?;
    std::env::set_var("XDG_CONFIG_HOME", directory.path());
    common::start(directory.path())?;
    if std::env::args().nth(1).as_deref() == Some("over-budget") {
        return over_budget_a_page_opened_under_the_shown_page_waits_unloaded();
    }
    type Case = (&'static str, fn() -> Result<()>);
    let cases: &[Case] = &[
        (
            "changes_are_refused_until_the_settings_row_is_clicked",
            changes_are_refused_until_the_settings_row_is_clicked,
        ),
        (
            "a_change_leaves_the_screen_the_pending_load_the_focus_and_the_window_alone",
            a_change_leaves_the_screen_the_pending_load_the_focus_and_the_window_alone,
        ),
        (
            "a_new_tree_is_a_tab_with_a_dot_that_loads_when_it_is_selected",
            a_new_tree_is_a_tab_with_a_dot_that_loads_when_it_is_selected,
        ),
        (
            "a_page_opened_under_the_shown_page_loads_in_the_background_and_can_be_read",
            a_page_opened_under_the_shown_page_loads_in_the_background_and_can_be_read,
        ),
        (
            "putting_a_background_tree_away_leaves_the_screen_and_releases_its_pages",
            putting_a_background_tree_away_leaves_the_screen_and_releases_its_pages,
        ),
        (
            "the_tree_under_the_new_tree_tab_is_not_put_away",
            the_tree_under_the_new_tree_tab_is_not_put_away,
        ),
        (
            "a_tree_with_a_page_playing_sound_is_not_put_away",
            a_tree_with_a_page_playing_sound_is_not_put_away,
        ),
        (
            "a_form_question_stays_open_while_another_tree_is_put_away",
            a_form_question_stays_open_while_another_tree_is_put_away,
        ),
    ];
    for (name, case) in cases {
        case()?;
        println!("PASS {name}");
    }
    assert!(std::process::Command::new(std::env::current_exe()?)
        .arg("over-budget")
        .env("CANOPY_MEMORY_BUDGET_MB", "1")
        .status()?
        .success());
    println!("PASS over_budget_a_page_opened_under_the_shown_page_waits_unloaded");
    Ok(())
}
