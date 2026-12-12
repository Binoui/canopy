use anyhow::{Context, Result};
use canopy::{
    browser::{NavigationTarget, VisitId},
    pages::Go,
    ui::Ui,
};
use gtk::prelude::*;
use std::{cell::Cell, io::Write, net::TcpListener, rc::Rc, thread, time::Duration};
use webkit2gtk::{SettingsExt, WebInspectorExt, WebViewExt};

mod common;
#[path = "common/http.rs"]
mod http;
use common::*;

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
                "<!doctype html><title>{title}</title><h1>{title}</h1>\
                 <button id='tone' onclick=\"window.audio = new AudioContext(); window.osc = audio.createOscillator(); const g = audio.createGain(); g.gain.value = 0.001; osc.connect(g).connect(audio.destination); osc.start(); audio.resume()\">Play</button>\
                 <a id='child' href='/Child'>Child</a>"
            );
            let _ = write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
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

fn check(ok: bool, label: impl std::fmt::Display) -> Result<()> {
    anyhow::ensure!(ok, "{label}");
    println!("PASS {label}.");
    Ok(())
}

fn inspector_visible(view: &webkit2gtk::WebView) -> bool {
    view.inspector().is_some_and(|inspector| {
        inspector.is_attached()
            || inspector
                .web_view()
                .is_some_and(|widget| widget.is_visible())
    })
}

fn main() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let base = fixture()?;
    start(profile.path())?;

    let ui = Ui::new(profile.path())?;
    check(
        ui.window.default_size() == (1240, 800),
        "empty profile uses default 1240x800 size",
    )?;
    ui.window.move_(32, 32);
    ui.window.show_all();
    ready(&ui)?;
    focus_window()?;

    ui.window.resize(960, 680);
    wait("window resized to 960x680", || {
        ui.window.size() == (960, 680)
    })?;
    pump(300);
    ui.window.close();
    pump(120);
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        profile.path().join("window.json"),
    )?)?;
    check(
        saved["width"] == 960 && saved["height"] == 680 && saved["maximized"] == false,
        "window.json persists resized dimensions",
    )?;
    drop(ui);
    pump(80);

    let ui = Ui::new(profile.path())?;
    check(
        ui.window.default_size() == (960, 680),
        "relaunched window restores 960x680 default size",
    )?;
    ui.window.close();
    pump(80);
    drop(ui);

    std::fs::write(
        profile.path().join("window.json"),
        r#"{"version":1,"width":960,"height":680,"maximized":true}"#,
    )?;
    let ui = Ui::new(profile.path())?;
    check(
        ui.window.default_size() == (960, 680),
        "maximized restore keeps normal 960x680 default size",
    )?;
    ui.window.show_all();
    ready(&ui)?;
    ui.window.close();
    pump(120);
    let saved_max: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        profile.path().join("window.json"),
    )?)?;
    check(
        saved_max["width"] == 960 && saved_max["height"] == 680 && saved_max["maximized"] == true,
        "maximized flag and normal size survive relaunch",
    )?;
    drop(ui);
    pump(80);

    std::fs::remove_file(profile.path().join("window.json"))?;
    let ui = Ui::new(profile.path())?;
    ui.window.move_(32, 32);
    ui.window.show_all();
    ready(&ui)?;
    focus_window()?;

    let alpha = open(&ui, &base, "Alpha", None)?;
    let alpha_view = ui.pages.selected_page().native.clone();
    check(
        !WebViewExt::settings(&alpha_view)
            .context("settings")?
            .enables_developer_extras(),
        "developer extras stay off until inspector is requested",
    )?;

    key("ctrl+t")?;
    wait("start page open", || visible(&ui, "#start-content"))?;
    click_chrome(&ui, "#settings-button")?;
    wait("This page menu open", || visible(&ui, "#menu-inspect"))?;
    check(
        chrome(
            &ui,
            "$('menu-inspect').disabled && $('menu-print').disabled && $('menu-mute').disabled",
        )? == true,
        "start page disables Inspect, Print, and Mute menu items",
    )?;
    key("Escape")?;
    wait("menu closed", || !visible(&ui, "#popover"))?;
    key("F12")?;
    pump(150);
    check(
        !WebViewExt::settings(&alpha_view)
            .context("settings")?
            .enables_developer_extras(),
        "F12 is a no-op on start page",
    )?;
    key("Escape")?;
    wait("returned to page from start", || {
        !visible(&ui, "#start-content")
    })?;

    key("ctrl+e")?;
    wait("forest open", || ui.chrome.forest_open())?;
    key("ctrl+shift+i")?;
    pump(150);
    check(
        !WebViewExt::settings(&alpha_view)
            .context("settings")?
            .enables_developer_extras(),
        "Ctrl+Shift+I is a no-op in Forest view",
    )?;
    key("Escape")?;
    wait("forest closed", || !ui.chrome.forest_open())?;

    key("F12")?;
    wait("inspector enabled and opened via F12", || {
        WebViewExt::settings(&alpha_view).is_some_and(|s| s.enables_developer_extras())
            && inspector_visible(&alpha_view)
    })?;
    println!("PASS F12 enables developer extras on demand and opens Web Inspector.");

    key("ctrl+shift+i")?;
    wait("inspector closed via Ctrl+Shift+I", || {
        !inspector_visible(&alpha_view)
    })?;
    println!("PASS Ctrl+Shift+I closes an open Web Inspector.");

    click_chrome(&ui, "#settings-button")?;
    wait("menu-inspect enabled", || {
        chrome(
            &ui,
            "!$('menu-inspect').disabled && !$('menu-print').disabled",
        )
        .is_ok_and(|v| v == true)
    })?;
    click_chrome(&ui, "#menu-inspect")?;
    wait("inspector opened from This page menu", || {
        inspector_visible(&alpha_view)
    })?;
    println!("PASS This page menu opens Web Inspector.");
    key("F12")?;
    wait("inspector closed again", || !inspector_visible(&alpha_view))?;

    let print_seen = Rc::new(Cell::new(false));
    let seen_flag = print_seen.clone();
    let main_window = ui.window.clone();
    glib::timeout_add_local(Duration::from_millis(50), move || {
        for widget in gtk::Window::list_toplevels() {
            let Ok(win) = widget.downcast::<gtk::Window>() else {
                continue;
            };
            if win != main_window
                && win.is_visible()
                && glib::ObjectExt::type_(&win).name() == "GtkPrintUnixDialog"
                && win.transient_for().as_ref() == Some(&main_window)
            {
                seen_flag.set(true);
                if let Ok(dialog) = win.clone().downcast::<gtk::Dialog>() {
                    dialog.response(gtk::ResponseType::Cancel);
                } else {
                    win.close();
                }
                return glib::ControlFlow::Break;
            }
        }
        glib::ControlFlow::Continue
    });
    key("ctrl+p")?;
    wait("print dialog opened and dismissed", || print_seen.get())?;
    println!("PASS Ctrl+P opens a transient print dialog and dismisses cleanly.");

    let (x, y) = element_point(&ui, "child")?;
    move_to(x, y)?;
    xdo(&["click", "2"])?;
    let bg_visit = wait_bg_visit(&ui, alpha)?;
    wait("background view created and muted", || {
        ui.pages
            .background_view(bg_visit)
            .is_some_and(|v| v.is_muted())
    })?;
    ui.pages.set_page_muted(bg_visit, false)?;
    check(
        ui.pages
            .background_view(bg_visit)
            .is_some_and(|v| v.is_muted()),
        "unmuting a never-seen background page keeps it muted",
    )?;

    let (x, y) = element_point(&ui, "tone")?;
    click_at(x, y)?;
    wait("Alpha playing audio", || {
        ui.pages.playing_visits().contains(&alpha)
            && visible(
                &ui,
                &format!(".tab[data-id='{alpha}'].playing .playing-mark[data-mute-tree]"),
            )
            && visible(
                &ui,
                &format!(".strip-tab[data-page='{alpha}'].playing .playing-mark[data-mute-page]"),
            )
    })?;

    click_chrome(&ui, "#settings-button")?;
    wait("Mute page menu item", || {
        text(&ui, "#menu-mute") == "Mute page"
    })?;
    click_chrome(&ui, "#menu-mute")?;
    wait("Alpha muted via This page menu", || {
        alpha_view.is_muted()
            && !ui.pages.playing_visits().contains(&alpha)
            && visible(
                &ui,
                &format!(".tab[data-id='{alpha}'].muted .playing-mark.muted[data-mute-tree]"),
            )
            && visible(
                &ui,
                &format!(
                    ".strip-tab[data-page='{alpha}'].muted .playing-mark.muted[data-mute-page]"
                ),
            )
    })?;
    println!("PASS This page menu mutes the active page and updates tab and strip indicators.");

    let beta = open(&ui, &base, "Beta", None)?;
    check(
        alpha_view.is_muted(),
        "Alpha stays muted while hidden in another tab",
    )?;
    ui.pages.go(Go::Visit(alpha))?;
    wait("switched back to Alpha", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(alpha))
    })?;
    check(
        alpha_view.is_muted(),
        "switching away and back preserves user mute",
    )?;

    click_chrome(
        &ui,
        &format!(".strip-tab[data-page='{alpha}'] .playing-mark[data-mute-page]"),
    )?;
    wait("Alpha unmuted via strip indicator", || {
        !alpha_view.is_muted() && ui.pages.playing_visits().contains(&alpha)
    })?;
    println!("PASS clicking the page strip audio indicator toggles mute.");

    ui.pages.go(Go::Visit(beta))?;
    wait("Beta active", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(beta))
    })?;
    click_chrome(
        &ui,
        &format!(".tab[data-id='{alpha}'] .playing-mark[data-mute-tree]"),
    )?;
    wait(
        "Alpha tab muted via tab indicator while staying on Beta",
        || {
            alpha_view.is_muted()
                && !ui.pages.playing_visits().contains(&alpha)
                && ui.snapshot().is_ok_and(|s| s.current == Some(beta))
        },
    )?;
    click_chrome(
        &ui,
        &format!(".tab[data-id='{alpha}'] .playing-mark.muted[data-mute-tree]"),
    )?;
    wait(
        "Alpha tab unmuted via tab indicator while staying on Beta",
        || {
            !alpha_view.is_muted()
                && ui.pages.playing_visits().contains(&alpha)
                && ui.snapshot().is_ok_and(|s| s.current == Some(beta))
        },
    )?;
    println!("PASS clicking the tab bar audio indicator toggles mute without switching tabs.");

    let alpha_tab = format!(".tab[data-id='{alpha}']");
    hover_chrome(&ui, &alpha_tab)?;
    xdo(&["click", "3"])?;
    wait("Mute tab menu item", || {
        visible(&ui, "#popover [data-tab-action='mute']")
    })?;
    click_chrome(&ui, "#popover [data-tab-action='mute']")?;
    wait("Alpha muted via tab context menu", || alpha_view.is_muted())?;

    hover_chrome(&ui, &alpha_tab)?;
    xdo(&["click", "3"])?;
    wait("Unmute tab menu item", || {
        visible(&ui, "#popover [data-tab-action='unmute']")
    })?;
    click_chrome(&ui, "#popover [data-tab-action='unmute']")?;
    wait("Alpha unmuted via tab context menu", || {
        !alpha_view.is_muted() && ui.pages.playing_visits().contains(&alpha)
    })?;
    println!("PASS tab context menu toggles Mute tab and Unmute tab.");

    ui.pages.go(Go::Visit(alpha))?;
    wait("Alpha active before settle", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(alpha))
    })?;
    key("ctrl+shift+w")?;
    wait("Alpha muted after settle", || {
        alpha_view.is_muted() && !ui.pages.playing_visits().contains(&alpha)
    })?;
    println!("PASS settling a tree mutes its playing view.");

    ui.window.close();
    Ok(())
}

fn wait_bg_visit(ui: &Ui, parent: VisitId) -> Result<VisitId> {
    wait("child queued under Alpha", || {
        ui.snapshot().is_ok_and(|s| {
            s.visits
                .iter()
                .any(|v| v.parent == Some(parent) && v.opened_at.is_none())
        })
    })?;
    ui.snapshot()?
        .visits
        .into_iter()
        .find(|v| v.parent == Some(parent) && v.opened_at.is_none())
        .map(|v| v.id)
        .context("queued child visit")
}
