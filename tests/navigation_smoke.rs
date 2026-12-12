#[path = "common/http.rs"]
mod http;
use std::{
    cell::Cell,
    collections::BTreeMap,
    io::Write,
    net::TcpListener,
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use canopy::{
    address::web_url,
    browser::{NavigationTarget, VisitId},
    ui::Ui,
};
use gtk::prelude::*;
use serde_json::json;
use url::Url;
use webkit2gtk::{BackForwardListExt, BackForwardListItemExt, WebViewExt};

mod common;
use common::*;

fn main() -> Result<()> {
    let _runtime = common::private_runtime()?;
    let directory = tempfile::tempdir()?;
    start(directory.path())?;
    let server = Server::start()?;
    let ui = Ui::new(directory.path())?;
    ui.window.show_all();
    ready(&ui)?;
    if let Ok(case) = std::env::var("NAVIGATION_CASE") {
        regression2(
            &case,
            &ui,
            &server,
            &directory.path().join("forest.sqlite3"),
        )?;
        ui.window.close();
        return Ok(());
    }
    ui.pages
        .selected_page()
        .navigate(server.url("/long")?, NavigationTarget::Root)?;
    let a = arrived(&ui, "/long")?;
    eval(&ui, "window.marker = 'cached'; JSON.stringify(true)")?;
    ui.pages
        .selected_page()
        .navigate(server.url("/next")?, NavigationTarget::ChildOf(a))?;
    let b = arrived(&ui, "/next")?;
    ui.pages.selected_page().native.go_back();
    assert_eq!(arrived(&ui, "/long")?, a);
    assert_eq!(server.hits("/long"), 1);
    assert_eq!(eval(&ui, "JSON.stringify(window.marker)")?, json!("cached"));
    ui.pages.selected_page().native.go_forward();
    assert_eq!(arrived(&ui, "/next")?, b);
    ui.pages.selected_page().native.go_back();
    assert_eq!(arrived(&ui, "/long")?, a);
    println!(
        "PASS native Back and Forward select their actual item, including page-cache restores."
    );
    let count = ui.snapshot()?.visits.len();
    ui.pages
        .selected_page()
        .navigate(server.url("/third")?, NavigationTarget::ChildOf(a))?;
    let c = arrived(&ui, "/third")?;
    assert!(ui
        .pages
        .selected_page()
        .native
        .back_forward_list()
        .unwrap()
        .forward_list_with_limit(20)
        .is_empty());
    let before = server.hits("/next");
    ui.pages.selected_page().restore(b)?;
    assert_eq!(arrived(&ui, "/next")?, b);
    assert_eq!(
        server.hits("/next"),
        before + 1,
        "a removed item must be fetched, never traversed"
    );
    let list = ui.pages.selected_page().native.back_forward_list().unwrap();
    assert!(
        list.back_item().is_none(),
        "a removed suffix opens in a fresh branch"
    );
    assert_eq!(
        list.current_item().unwrap().uri().as_deref(),
        Some(server.url("/next")?.as_str())
    );
    assert_eq!(ui.snapshot()?.visits.len(), count + 1);
    assert_ne!(b, c);
    println!("PASS a fork removes the forward suffix; opening its stored visit fetches it again.");
    ui.pages.selected_page().restore(a)?;
    assert_eq!(arrived(&ui, "/long")?, a);
    let count = ui.snapshot()?.visits.len();
    eval(&ui, "location.hash = 'hash'; JSON.stringify(true)")?;
    pump(250);
    eval(
        &ui,
        "history.replaceState({}, '', '#replaced'); JSON.stringify(true)",
    )?;
    pump(250);
    eval(
        &ui,
        "history.pushState({}, '', '#pushed'); JSON.stringify(true)",
    )?;
    pump(250);
    ui.pages.selected_page().native.go_back();
    wait("pushState Back", || {
        ui.pages
            .selected_page()
            .native
            .uri()
            .is_some_and(|u| u.ends_with("#replaced"))
    })?;
    pump(250);
    assert_eq!(ui.snapshot()?.visits.len(), count);
    assert_eq!(ui.snapshot()?.current, Some(a));
    ui.pages.selected_page().native.go_back();
    wait("same-document native Back", || {
        ui.pages
            .selected_page()
            .native
            .uri()
            .is_some_and(|u| u.ends_with("/long"))
    })?;
    pump(300);
    ui.pages.selected_page().native.go_forward();
    wait("same-document native Forward", || {
        ui.pages
            .selected_page()
            .native
            .uri()
            .is_some_and(|u| u.ends_with("#replaced"))
    })?;
    assert_eq!(ui.snapshot()?.current, Some(a));
    println!(
        "PASS hash, pushState and replaceState entries alias the visit through native traversal."
    );
    let live_alias = ui.pages.selected_page().native.uri();
    regression("fragment", &ui, &server)?;
    ui.pages.selected_page().restore(a)?;
    wait("live return retains its same-document URL", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(a))
            && ui.pages.selected_page().native.uri() == live_alias
            && !ui.pages.selected_page().native.is_loading()
    })?;
    let count = ui.snapshot()?.visits.len();
    ui.pages
        .selected_page()
        .navigate(server.url("/slow")?, NavigationTarget::ChildOf(a))?;
    wait("slow attempt Started", || {
        server.hits("/slow") > 0 && ui.pages.selected_page().native.is_loading()
    })?;
    ui.pages
        .selected_page()
        .navigate(server.url("/third")?, NavigationTarget::ChildOf(a))?;
    ui.pages
        .selected_page()
        .navigate(server.url("/third")?, NavigationTarget::ChildOf(a))?;
    arrived(&ui, "/third")?;
    pump(600);
    assert_eq!(ui.snapshot()?.visits.len(), count + 1);
    assert!(ui
        .snapshot()?
        .visits
        .iter()
        .all(|visit| visit.url.path() != "/slow"));
    println!("PASS replacing an uncommitted load preserves the latest equal-URL intent.");
    for case in ["jank", "title", "adopt", "replace", "iframe"] {
        regression(case, &ui, &server)?;
    }
    ui.window.close();
    for case in [
        "close_request",
        "post_back",
        "post_revival",
        "samedoc_fail",
        "failed_commit",
        "spa_reload",
        "spa_restore",
        "unload_race",
        "iframe_order",
        "settle_back",
        "settle_inflight",
        "retire_committed",
        "unbound_back",
    ] {
        let directory = tempfile::tempdir()?;
        let ui = Ui::new(directory.path())?;
        ui.window.show_all();
        ready(&ui)?;
        regression2(case, &ui, &server, &directory.path().join("forest.sqlite3"))?;
        ui.window.close();
    }
    Ok(())
}

fn regression(case: &str, ui: &Rc<Ui>, server: &Server) -> Result<()> {
    ui.pages
        .selected_page()
        .navigate(server.url("/long")?, NavigationTarget::Root)?;
    let a = arrived(ui, "/long")?;
    match case {
        "fork" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/next")?, NavigationTarget::ChildOf(a))?;
            let b = arrived(ui, "/next")?;
            ui.pages.selected_page().restore(a)?;
            arrived(ui, "/long")?;
            ui.pages
                .selected_page()
                .navigate(server.url("/third")?, NavigationTarget::ChildOf(a))?;
            arrived(ui, "/third")?;
            let list = ui.pages.selected_page().native.back_forward_list().unwrap();
            let fork_item = list.current_item().unwrap();
            ui.pages.selected_page().restore(b)?;
            arrived(ui, "/next")?;
            assert_eq!(
                list.back_item(),
                Some(fork_item),
                "stored restore must append after the fork"
            );
            assert_eq!(
                list.current_item().unwrap().uri().as_deref(),
                Some(server.url("/next")?.as_str())
            );
        }
        "fragment" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/long#section")?, NavigationTarget::ChildOf(a))?;
            wait("explicit fragment visit", || {
                ui.snapshot().unwrap().current != Some(a)
            })?;
            let fragment = ui.snapshot()?.current.unwrap();
            let count = ui.snapshot()?.visits.len();
            ui.pages.selected_page().native.go_back();
            wait("fragment back URI", || {
                ui.pages
                    .selected_page()
                    .native
                    .uri()
                    .is_some_and(|u| u.ends_with("/long"))
            })?;
            pump(300);
            assert_eq!(ui.snapshot()?.current, Some(a));
            ui.pages.selected_page().native.go_forward();
            wait("fragment forward URI", || {
                ui.pages
                    .selected_page()
                    .native
                    .uri()
                    .is_some_and(|u| u.ends_with("#section"))
            })?;
            pump(300);
            assert_eq!(ui.snapshot()?.current, Some(fragment));
            assert_eq!(ui.snapshot()?.visits.len(), count);
        }
        "jank" => {
            let started = Rc::new(Cell::new(false));
            let observed = started.clone();
            let handler = ui
                .pages
                .selected_page()
                .native
                .connect_load_changed(move |_, event| {
                    if event == webkit2gtk::LoadEvent::Started {
                        observed.set(true);
                    }
                });
            eval(ui, "setTimeout(() => { const t = Date.now(); while (Date.now() - t < 1500) {} }, 0); JSON.stringify(true)")?;
            pump(50);
            ui.pages
                .selected_page()
                .navigate(server.url("/next")?, NavigationTarget::ChildOf(a))?;
            let issued = Instant::now();
            let was_loading = ui.pages.selected_page().native.is_loading();
            pump(300);
            eprintln!("JANK elapsed_ms={} loading_at_issue={was_loading} loading_now={} started={} uri={:?}", issued.elapsed().as_millis(), ui.pages.selected_page().native.is_loading(), started.get(), ui.pages.selected_page().native.uri());
            assert!(ui.pages.selected_page().native.is_loading());
            assert!(!started.get(), "replacement must precede Started");
            ui.pages
                .selected_page()
                .navigate(server.url("/third")?, NavigationTarget::Root)?;
            wait("replacement fetched and loaded", || {
                server.hits("/third") > 0
                    && ui
                        .pages
                        .selected_page()
                        .native
                        .uri()
                        .is_some_and(|u| u.ends_with("/third"))
                    && !ui.pages.selected_page().native.is_loading()
            })?;
            ui.pages.selected_page().native.disconnect(handler);
            ui.pages
                .selected_page()
                .navigate(server.url("/next")?, NavigationTarget::Root)?;
            arrived(ui, "/next")?;
        }
        "title" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/spa")?, NavigationTarget::Root)?;
            let visit = arrived(ui, "/spa")?;
            eval(
                ui,
                "history.pushState({}, '', '/spa/route'); JSON.stringify(true)",
            )?;
            pump(400);
            eval(ui, "document.title = 'Route title'; JSON.stringify(true)")?;
            wait("route title delivered", || {
                ui.pages.selected_page().native.title().as_deref() == Some("Route title")
            })?;
            pump(200);
            assert_eq!(
                ui.snapshot()?
                    .visits
                    .iter()
                    .find(|v| v.id == visit)
                    .unwrap()
                    .title,
                "SPA home"
            );
        }
        "adopt" => {
            let source = ui.pages.selected_page().native.clone();
            let started = Rc::new(Cell::new(false));
            let observed = started.clone();
            let handler = ui
                .pages
                .selected_page()
                .native
                .connect_load_changed(move |_, event| {
                    if event == webkit2gtk::LoadEvent::Started {
                        observed.set(true);
                    }
                });
            let fired = Rc::new(Cell::new(false));
            let observed = fired.clone();
            let weak = Rc::downgrade(ui);
            let target = server.url("/next")?;
            let policy =
                ui.pages
                    .selected_page()
                    .native
                    .connect_decide_policy(move |_, decision, kind| {
                        use webkit2gtk::{
                            NavigationPolicyDecision, NavigationPolicyDecisionExt,
                            PolicyDecisionType, URIRequestExt,
                        };
                        if kind != PolicyDecisionType::NavigationAction || observed.get() {
                            return false;
                        }
                        let Some(navigation) = decision.downcast_ref::<NavigationPolicyDecision>()
                        else {
                            return false;
                        };
                        let Some(action) = navigation.navigation_action() else {
                            return false;
                        };
                        if action
                            .request()
                            .and_then(|r| r.uri())
                            .is_some_and(|u| u.ends_with("/third"))
                        {
                            observed.set(true);
                            if let Some(ui) = weak.upgrade() {
                                started.set(false);
                                ui.pages
                                    .selected_page()
                                    .navigate(target.clone(), NavigationTarget::Root)
                                    .unwrap();
                                let started = started.clone();
                                let deadline = Instant::now() + Duration::from_secs(5);
                                // Delay application idles while WebKit IPC delivers the earlier Started.
                                let priority = unsafe { glib::translate::from_glib(120) };
                                glib::idle_add_local_full(priority, move || {
                                    if started.get() || Instant::now() > deadline {
                                        glib::ControlFlow::Break
                                    } else {
                                        thread::sleep(Duration::from_micros(200));
                                        glib::ControlFlow::Continue
                                    }
                                });
                            }
                        }
                        false
                    });
            eval(ui, "location.href = '/third'; JSON.stringify(true)")?;
            arrived(ui, "/next")?;
            assert!(fired.get(), "policy must schedule the user request");
            assert!(
                ui.snapshot()?.current_visit().unwrap().parent.is_none(),
                "user requested a new root"
            );
            source.disconnect(handler);
            source.disconnect(policy);
        }
        "replace" => {
            eval(
                ui,
                "history.pushState({}, '', '/long#x'); JSON.stringify(true)",
            )?;
            pump(300);
            eval(ui, "location.replace('/next'); JSON.stringify(true)")?;
            arrived(ui, "/next")?;
            let count = ui.snapshot()?.visits.len();
            eval(ui, "history.back(); JSON.stringify(true)")?;
            arrived(ui, "/long")?;
            assert_eq!(
                ui.snapshot()?.current,
                Some(a),
                "back must restore the original visit"
            );
            assert_eq!(ui.snapshot()?.visits.len(), count);
        }
        "iframe" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/frame")?, NavigationTarget::Root)?;
            let visit = arrived(ui, "/frame")?;
            let main_hits = server.hits("/frame");
            eval(ui, "location.reload(); JSON.stringify(true)")?;
            wait("main frame reload fetched", || {
                server.hits("/frame") > main_hits
            })?;
            assert_eq!(arrived(ui, "/frame")?, visit);
            let before = server.hits("/inner");
            assert!(before > 0);
            eval(ui, "document.querySelector('iframe').contentWindow.location.reload(); JSON.stringify(true)")?;
            wait("iframe fetched again", || server.hits("/inner") > before)?;
            pump(500);
            assert!(
                ui.pages.selected_page().remember_selection().is_ok(),
                "iframe reload must retain document writes"
            );
            eval(ui, "location.href = '/next'; JSON.stringify(true)")?;
            let next = arrived(ui, "/next")?;
            assert_ne!(next, visit);
            assert_eq!(
                ui.snapshot()?
                    .visits
                    .iter()
                    .find(|v| v.id == visit)
                    .unwrap()
                    .url
                    .path(),
                "/frame"
            );
        }
        _ => anyhow::bail!("unknown regression {case}"),
    }
    println!("PASS regression {case}");
    Ok(())
}

fn regression2(case: &str, ui: &Rc<Ui>, server: &Server, db: &std::path::Path) -> Result<()> {
    if ![
        "close_request",
        "post_back",
        "post_revival",
        "samedoc_fail",
        "failed_commit",
        "spa_reload",
        "spa_restore",
        "unload_race",
        "iframe_order",
        "settle_back",
        "settle_inflight",
        "retire_committed",
        "unbound_back",
    ]
    .contains(&case)
    {
        return regression(case, ui, server);
    }
    ui.pages
        .selected_page()
        .navigate(server.url("/long")?, NavigationTarget::Root)?;
    let a = arrived(ui, "/long")?;
    match case {
        "close_request" => {
            eval(ui, "window.close(); JSON.stringify(true)")?;
            assert!(
                ui.pages.selected_page().native.parent().is_some(),
                "window.close cannot destroy the page"
            );
            ui.pages.go(canopy::pages::Go::Address {
                url: server.url("/next")?,
                target: NavigationTarget::ChildOf(a),
            })?;
            arrived(ui, "/next")?;
        }
        "post_back" | "post_revival" => {
            let before = server.hits("POST /post");
            let gets = server.hits("GET /post");
            eval(ui, "const f=document.createElement('form'); f.method='POST'; f.action='/post'; document.body.append(f); f.submit(); JSON.stringify(true)")?;
            let post = arrived(ui, "/post")?;
            let posts = server.hits("POST /post");
            assert_eq!(posts, before + 1);
            for path in ["/next", "/third", "/long"] {
                ui.pages.go(canopy::pages::Go::Address {
                    url: server.url(path)?,
                    target: NavigationTarget::ChildOf(post),
                })?;
                arrived(ui, path)?;
            }
            if case == "post_revival" {
                let fixed = ui
                    .pages
                    .selected_page()
                    .native
                    .parent()
                    .unwrap()
                    .downcast::<gtk::Fixed>()
                    .unwrap();
                let weak = ui.pages.selected_page().native.downgrade();
                ui.pages.release_selected_page();
                wait("POST checkpoint released", || {
                    weak.upgrade().is_none() && ui.pages.checkpoint_size().is_some()
                })?;
                assert!(
                    !ui.pages.revive_selected_page(&fixed, post)?,
                    "POST target must retain valid history and load by GET"
                );
            } else {
                ui.pages.go(canopy::pages::Go::Visit(post))?;
                wait("form return question", || visible(ui, "#form-return"))?;
                click_chrome(ui, "#form-return-continue")?;
            }
            arrived(ui, "/post")?;
            assert_eq!(
                server.hits("POST /post"),
                posts + usize::from(case == "post_back"),
                "only a revival must not resend POST"
            );
            assert_eq!(
                server.hits("GET /post"),
                gets + usize::from(case == "post_revival")
            );
        }
        "failed_commit" => {
            let finished = Rc::new(Cell::new(false));
            let seen = finished.clone();
            let handler = ui
                .pages
                .selected_page()
                .native
                .connect_load_changed(move |_, event| {
                    if event == webkit2gtk::LoadEvent::Finished {
                        seen.set(true);
                    }
                });
            let other = rusqlite::Connection::open(db)?;
            other.execute_batch("CREATE TRIGGER reject BEFORE UPDATE ON tree_state BEGIN SELECT RAISE(ABORT, 'disk'); END;")?;
            ui.pages.selected_page().reload()?;
            wait("rejected reload Finished", || finished.get())?;
            assert_eq!(ui.snapshot()?.current, Some(a));
            ui.pages.selected_page().native.disconnect(handler);
            other.execute_batch("DROP TRIGGER reject")?;
            eval(ui, "location.href='/next'; JSON.stringify(true)")?;
            arrived(ui, "/next")?;
            assert_eq!(
                ui.snapshot()?
                    .visits
                    .iter()
                    .find(|v| v.id == a)
                    .unwrap()
                    .url
                    .path(),
                "/long",
                "Finished must abandon the rejected restore"
            );
            assert_eq!(ui.snapshot()?.current_visit().unwrap().parent, Some(a));
        }
        "samedoc_fail" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/long#sec")?, NavigationTarget::ChildOf(a))?;
            wait("fragment committed", || {
                ui.snapshot().unwrap().current != Some(a)
            })?;
            let f = ui.snapshot()?.current.unwrap();
            ui.pages.selected_page().restore(a)?;
            arrived(ui, "/long")?;
            let other = rusqlite::Connection::open(db)?;
            other.execute_batch("CREATE TRIGGER reject BEFORE UPDATE ON tree_state BEGIN SELECT RAISE(ABORT, 'disk'); END;")?;
            ui.pages.selected_page().restore(f)?;
            wait("failed fragment traversal shown", || {
                ui.pages
                    .selected_page()
                    .native
                    .uri()
                    .is_some_and(|u| u.ends_with("#sec"))
            })?;
            pump(400);
            assert_eq!(
                ui.snapshot()?.current,
                Some(a),
                "the rejected transaction must not select F"
            );
            other.execute_batch("DROP TRIGGER reject")?;
            let count = ui.snapshot()?.visits.len();
            eval(ui, "location.href='/next'; JSON.stringify(true)")?;
            arrived(ui, "/next")?;
            assert_eq!(
                ui.snapshot()?
                    .visits
                    .iter()
                    .find(|v| v.id == f)
                    .unwrap()
                    .url,
                server.url("/long#sec")?,
                "failed same-document commit must not rewrite F"
            );
            assert_eq!(ui.snapshot()?.visits.len(), count + 1);
        }
        "spa_reload" | "spa_restore" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/spa")?, NavigationTarget::Root)?;
            let v = arrived(ui, "/spa")?;
            eval(
                ui,
                "history.pushState({}, '', '/spa/route'); JSON.stringify(true)",
            )?;
            pump(300);
            let hits = server.hits("/spa");
            if case == "spa_reload" {
                ui.pages.selected_page().focus();
                key("F5")?;
            } else {
                ui.pages.selected_page().restore(v)?;
            }
            pump(800);
            assert!(
                ui.pages.selected_page().remember_selection().is_ok(),
                "pushState restore must end its attempt and allow document writes"
            );
            if case == "spa_reload" {
                assert!(
                    server.hits("/spa") > hits,
                    "F5 must fetch the stored URL again"
                );
            }
            eval(ui, "location.href='/next'; JSON.stringify(true)")?;
            arrived(ui, "/next")?;
            assert_eq!(
                ui.snapshot()?
                    .visits
                    .iter()
                    .find(|x| x.id == v)
                    .unwrap()
                    .url,
                server.url("/spa")?
            );
            assert_eq!(ui.snapshot()?.current_visit().unwrap().parent, Some(v));
        }
        "unload_race" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/heavy")?, NavigationTarget::ChildOf(a))?;
            let h = arrived(ui, "/heavy")?;
            let third_hits = server.hits("/third");
            ui.pages
                .selected_page()
                .navigate(server.url("/third")?, NavigationTarget::ChildOf(h))?;
            pump(300);
            assert_eq!(
                server.hits("/third"),
                third_hits,
                "beforeunload must hold the replaced load before its request"
            );
            ui.pages
                .selected_page()
                .navigate(server.url("/next")?, NavigationTarget::Root)?;
            arrived(ui, "/next")?;
            assert!(
                ui.snapshot()?.current_visit().unwrap().parent.is_none(),
                "replacement Started must preserve the requested root"
            );
        }
        "iframe_order" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/frame")?, NavigationTarget::Root)?;
            let f = arrived(ui, "/frame")?;
            eval(ui, "location.href='/next'; document.querySelector('iframe').contentWindow.location.reload(); JSON.stringify(true)")?;
            arrived(ui, "/next")?;
            assert_eq!(
                ui.snapshot()?
                    .visits
                    .iter()
                    .find(|v| v.id == f)
                    .unwrap()
                    .url
                    .path(),
                "/frame",
                "iframe Reload must not classify main-frame Started as a restore"
            );
            assert_eq!(ui.snapshot()?.current_visit().unwrap().parent, Some(f));
        }
        "settle_back" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/next")?, NavigationTarget::Root)?;
            let b = arrived(ui, "/next")?;
            ui.pages
                .selected_page()
                .navigate(server.url("/third")?, NavigationTarget::ChildOf(b))?;
            let c = arrived(ui, "/third")?;
            ui.pages.selected_page().restore(a)?;
            arrived(ui, "/long")?;
            ui.pages
                .selected_page()
                .navigate(server.url("/spa")?, NavigationTarget::ChildOf(a))?;
            arrived(ui, "/spa")?;
            ui.pages.selected_page().focus();
            key("ctrl+shift+w")?;
            wait("settle landed on B", || {
                ui.snapshot().unwrap().current == Some(c)
                    && !ui.pages.selected_page().native.is_loading()
            })?;
            eval(ui, "history.back(); JSON.stringify(true)")?;
            wait("Back completed", || {
                ui.pages
                    .selected_page()
                    .native
                    .uri()
                    .is_some_and(|u| !u.ends_with("/third"))
                    && !ui.pages.selected_page().native.is_loading()
            })?;
            assert_eq!(
                ui.snapshot()?.current,
                Some(b),
                "mouse Back must stay in the current open tree"
            );
            assert_eq!(
                chrome(ui, "document.querySelectorAll('#tab-row .tab').length")?,
                json!(1)
            );
            ui.pages.selected_page().focus();
            key("ctrl+shift+w")?;
            wait("last tree blank", || {
                ui.snapshot().unwrap().current.is_none()
            })?;
            eval(ui, "history.back(); JSON.stringify(true)")?;
            pump(500);
            assert!(
                ui.snapshot()?.current.is_none(),
                "Back from blank must do nothing"
            );
        }
        "settle_inflight" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/slow")?, NavigationTarget::ChildOf(a))?;
            let hits = server.hits("/slow");
            wait("slow requested", || {
                server.hits("/slow") > hits && ui.pages.selected_page().native.is_loading()
            })?;
            ui.pages.selected_page().focus();
            key("ctrl+shift+w")?;
            pump(1800);
            assert!(
                ui.snapshot()?.current.is_none(),
                "settling the last tree must blank an in-flight load"
            );
            assert!(!ui
                .snapshot()?
                .visits
                .iter()
                .any(|v| v.url.path() == "/slow"));
            ui.pages
                .selected_page()
                .navigate(server.url("/next")?, NavigationTarget::Root)?;
            arrived(ui, "/next")?;
            assert!(ui.snapshot()?.current_visit().unwrap().parent.is_none());
        }
        "retire_committed" => {
            ui.pages
                .selected_page()
                .navigate(server.url("/imgpage")?, NavigationTarget::ChildOf(a))?;
            wait("committed page with unfinished subresource", || {
                ui.snapshot()
                    .unwrap()
                    .current_visit()
                    .is_some_and(|v| v.url.path() == "/imgpage")
                    && ui.pages.selected_page().native.is_loading()
                    && server.hits("/slowimg") > 0
            })?;
            ui.pages
                .selected_page()
                .navigate(server.url("/next")?, NavigationTarget::Root)?;
            arrived(ui, "/next")?;
            assert!(ui.snapshot()?.current_visit().unwrap().parent.is_none());
        }
        "unbound_back" => {
            let hits = server.hits("/slow");
            ui.pages
                .selected_page()
                .navigate(server.url("/slow")?, NavigationTarget::ChildOf(a))?;
            wait("pending load requested", || {
                server.hits("/slow") > hits && ui.pages.selected_page().native.is_loading()
            })?;
            eval(
                ui,
                "history.pushState({}, '', '/long#p'); JSON.stringify(true)",
            )?;
            arrived(ui, "/slow")?;
            let count = ui.snapshot()?.visits.len();
            eval(ui, "history.back(); JSON.stringify(true)")?;
            wait("Back returned to long", || {
                ui.pages
                    .selected_page()
                    .native
                    .uri()
                    .is_some_and(|u| u.contains("/long"))
                    && !ui.pages.selected_page().native.is_loading()
            })?;
            pump(300);
            assert_eq!(
                ui.snapshot()?.current,
                Some(a),
                "unbound same-document entry must restore the forest parent"
            );
            assert_eq!(ui.snapshot()?.visits.len(), count);
        }
        _ => unreachable!(),
    }
    println!("PASS regression {case}");
    Ok(())
}

fn arrived(ui: &Ui, path: &str) -> Result<VisitId> {
    wait(&format!("{path} current and loaded"), || {
        ui.snapshot()
            .unwrap()
            .current_visit()
            .is_some_and(|visit| visit.url.path() == path && !visit.title.is_empty())
            && ui
                .pages
                .selected_page()
                .native
                .uri()
                .is_some_and(|uri| uri.ends_with(path))
            && !ui.pages.selected_page().native.is_loading()
    })?;
    Ok(ui.snapshot()?.current.unwrap())
}

struct Server {
    origin: String,
    hits: Arc<Mutex<BTreeMap<String, usize>>>,
}

impl Server {
    fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let origin = format!("http://{}", listener.local_addr()?);
        let hits = Arc::new(Mutex::new(BTreeMap::new()));
        let counted = hits.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let counted = counted.clone();
                thread::spawn(move || {
                    let Ok(request) = http::request(&mut stream) else {
                        return;
                    };
                    let request = String::from_utf8_lossy(&request);
                    let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    let method = request.split_whitespace().next().unwrap_or("GET");
                    *counted
                        .lock()
                        .unwrap()
                        .entry(format!("{method} {path}"))
                        .or_insert(0) += 1;
                    *counted.lock().unwrap().entry(path.clone()).or_insert(0) += 1;
                    if path == "/slow" {
                        thread::sleep(std::time::Duration::from_millis(1000));
                    }
                    if path == "/slowimg" {
                        thread::sleep(Duration::from_secs(3));
                    }
                    let (status, body) = match path.as_str() {
                    "/post" => ("200 OK", "<!doctype html><title>Post result</title>result"),
                    "/heavy" => ("200 OK", "<!doctype html><title>Heavy</title><script>addEventListener('beforeunload', () => { const t=Date.now(); while(Date.now()-t<1000) {} });</script>"),
                    "/imgpage" => ("200 OK", "<!doctype html><title>Image page</title><img src='/slowimg'>"),
                    "/slowimg" => ("200 OK", ""),
                    "/spa" => ("200 OK", "<!doctype html><title>SPA home</title><p>SPA</p>"),
                    "/frame" => ("200 OK", "<!doctype html><title>Frame page</title><iframe src=\"/inner\"></iframe>"),
                    "/inner" => ("200 OK", "<!doctype html><title>Inner</title><p>Inner</p>"),
                    "/slow" => ("200 OK", "<!doctype html><title>Slow</title><p>Slow</p>"),
                    "/long" => ("200 OK", "<!doctype html><title>Long page</title><body style=\"margin:0\"><div style=\"height:6000px\">Long page</div>"),
                    "/third" => ("200 OK", "<!doctype html><title>Third page</title><p>Third</p>"),
                    "/next" => ("200 OK", "<!doctype html><title>Next page</title><p>Next page</p>"),
                    _ => ("404 Not Found", ""),
                };
                    let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                });
            }
        });
        Ok(Self { origin, hits })
    }

    fn url(&self, path: &str) -> Result<Url> {
        web_url(&format!("{}{path}", self.origin))
    }

    fn hits(&self, path: &str) -> usize {
        self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
    }
}
