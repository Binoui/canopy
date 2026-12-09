mod common;
#[path = "common/http.rs"]
mod http;

use std::{
    cell::RefCell, io::Write, net::TcpListener, process::Command, rc::Rc, sync::Arc, thread,
};

use anyhow::{Context, Result};
use canopy::{
    address::{web_url, WebOrigin},
    browser::NavigationTarget,
    logins::{Login, Logins},
    secret::Secret,
    secrets::{FileSecret, Purpose},
    ui::Ui,
};
use gtk::prelude::*;
use javascriptcore::ValueExt;
use serde_json::{json, Value};
use webkit2gtk::WebViewExt;

use common::*;

const POPUP: &str = r#"<!doctype html><title>Popup</title><p>Popup</p>
<script>
window.opener.postMessage('hello', '*');
addEventListener('message', e => { if (e.data === 'close') window.close(); });
</script>"#;
const CHILD: &str = "<!doctype html><title>Child</title><p>Child</p>";
const OAUTH_SIGNIN: &str = r#"<!doctype html><title>OAuth Sign in</title>
<form method="post" action="/callback">
  <input id="user" name="user">
  <input id="pass" type="password" name="pass">
  <button id="send" type="submit">Sign in</button>
</form>
<script>
window.seen = [];
document.addEventListener('input', e => seen.push(e.target.id + '=' + e.target.value));
</script>"#;
const OAUTH_CALLBACK: &str = r#"<!doctype html><title>OAuth Done</title>
<script>
window.opener.postMessage('oauth-ok', '*');
window.close();
</script>"#;

fn popups_titled(ui: &Ui, title: &str) -> Vec<gtk::Window> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
        .filter(|window| window != &ui.window && window.is_visible())
        .filter(|window| window.title().as_deref() == Some(title))
        .collect()
}

fn find_widget_by_name(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if root.widget_name() == name {
        return Some(root.clone());
    }
    if let Ok(container) = root.clone().downcast::<gtk::Container>() {
        for child in container.children() {
            if let Some(found) = find_widget_by_name(&child, name) {
                return Some(found);
            }
        }
    }
    None
}

fn find_webview(root: &gtk::Widget) -> Option<webkit2gtk::WebView> {
    if let Ok(view) = root.clone().downcast::<webkit2gtk::WebView>() {
        return Some(view);
    }
    if let Ok(container) = root.clone().downcast::<gtk::Container>() {
        for child in container.children() {
            if let Some(found) = find_webview(&child) {
                return Some(found);
            }
        }
    }
    None
}

fn eval_view(view: &webkit2gtk::WebView, script: &str) -> Result<Value> {
    let output = Rc::new(RefCell::new(None));
    let result = output.clone();
    view.evaluate_javascript(
        script,
        None,
        None,
        None::<&gio::Cancellable>,
        move |value| {
            *result.borrow_mut() = Some(value.map(|value| value.to_str().to_string()));
        },
    );
    wait("popup JavaScript", || output.borrow().is_some())?;
    let text = output.borrow_mut().take().unwrap()?;
    Ok(serde_json::from_str(&text)?)
}

fn popup_element_point(ui: &Ui, view: &webkit2gtk::WebView, id: &str) -> Result<(i32, i32)> {
    eval_view(
        view,
        "globalThis.__canopyPopupReady = false; requestAnimationFrame(() => requestAnimationFrame(() => { globalThis.__canopyPopupReady = true; })); JSON.stringify(true)",
    )?;
    wait("popup painted for pointer input", || {
        eval_view(view, "JSON.stringify(globalThis.__canopyPopupReady)").ok() == Some(json!(true))
    })?;
    let script = format!(
        "(() => {{const r=document.getElementById({}).getBoundingClientRect();return JSON.stringify({{x:r.x+r.width/2,y:r.y+r.height/2}})}})()",
        serde_json::to_string(id)?
    );
    let point = eval_view(view, &script)?;
    screen_point(
        ui,
        view,
        point["x"].as_f64().unwrap() as i32,
        point["y"].as_f64().unwrap() as i32,
    )
}

fn send_key_to_window(title: &str, combo: &str) -> Result<()> {
    let output = Command::new("xdotool")
        .args(["search", "--onlyvisible", "--name", title])
        .output()?;
    let ids = String::from_utf8(output.stdout)?;
    let id = ids.lines().last().context("popup X11 window")?.to_owned();
    xdo(&["windowfocus", "--sync", &id])?;
    match combo.rsplit_once('+') {
        Some((modifiers, last)) => xdo(&[
            "keydown",
            "--clearmodifiers",
            modifiers,
            "sleep",
            "0.04",
            "key",
            last,
            "keyup",
            modifiers,
        ])?,
        None => xdo(&["key", "--clearmodifiers", combo])?,
    }
    pump(80);
    Ok(())
}

fn save_offer(ui: &Ui) -> Value {
    chrome(ui, "canopy.state().save").unwrap_or_default()
}

fn main() -> Result<()> {
    let _runtime = private_runtime()?;
    let directory = tempfile::tempdir()?;
    start(directory.path())?;

    let idp_listener = TcpListener::bind("127.0.0.1:0")?;
    let origin_b = format!("http://{}", idp_listener.local_addr()?);
    let origin_b_url = web_url(&origin_b)?;
    let origin_b_host = origin_b_url.host_str().unwrap().to_owned();
    thread::spawn(move || {
        for mut stream in idp_listener.incoming().flatten() {
            thread::spawn(move || {
                let Ok(request) = http::request(&mut stream) else {
                    return;
                };
                let line = String::from_utf8_lossy(&request);
                let path = line.split_whitespace().nth(1).unwrap_or("/");
                let body = match path {
                    "/callback" => OAUTH_CALLBACK,
                    _ => OAUTH_SIGNIN,
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });

    let opener_html = format!(
        r#"<!doctype html><title>Opener</title>
<body style="padding-top:160px">
<button id="sized" style="font-size:24px" onclick="popup = window.open('/popup', 'auth', 'width=480,height=360')">Sized</button>
<button id="plain" style="font-size:24px" onclick="window.open('/child')">Plain</button>
<button id="oauth" style="font-size:24px" onclick="popup = window.open('{origin_b}/signin', 'oauth', 'width=480,height=420')">OAuth</button>
<script>let popup; addEventListener('message', e => {{ document.title = 'Opener got ' + e.data; }});</script>
</body>"#
    );

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let origin_a = format!("http://{}", listener.local_addr()?);
    let origin_a_url = web_url(&origin_a)?;
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let opener_html = opener_html.clone();
            thread::spawn(move || {
                let Ok(request) = http::request(&mut stream) else {
                    return;
                };
                let line = String::from_utf8_lossy(&request);
                let path = line.split_whitespace().nth(1).unwrap_or("/");
                let body = match path {
                    "/popup" => POPUP,
                    "/child" => CHILD,
                    _ => opener_html.as_str(),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });

    let ui = Ui::new(directory.path())?;
    let vault = Arc::new(Logins::open_with(
        directory.path(),
        Box::new(FileSecret::new(directory.path(), Purpose::Logins)),
    )?);
    vault.add(Login {
        origin: WebOrigin::of(&origin_a_url).unwrap(),
        username: "opener-alice".into(),
        password: Secret::new("fake-opener-pass".into()),
        last_used: 1000,
    })?;
    vault.add(Login {
        origin: WebOrigin::of(&origin_b_url).unwrap(),
        username: "idp-bob".into(),
        password: Secret::new("fake-idp-pass".into()),
        last_used: 1000,
    })?;
    ui.set_login_vault(vault.clone());
    ui.window.show_all();
    ready(&ui)?;
    ui.pages
        .selected_page()
        .navigate(origin_a_url.clone(), NavigationTarget::Root)?;
    let view = ui.pages.selected_page().native;
    wait("opener loaded", || {
        view.title().as_deref() == Some("Opener") && !view.is_loading()
    })?;
    let before = ui.snapshot()?.visits.len();

    let (x, y) = element_point(&ui, "sized")?;
    click_at(x, y)?;
    wait("sized window.open shows a popup window", || {
        popups_titled(&ui, "Popup").len() == 1
    })?;
    wait("the popup reaches its opener", || {
        view.title().as_deref() == Some("Opener got hello")
    })?;
    let popup = popups_titled(&ui, "Popup").remove(0);
    assert_eq!(popup.transient_for().as_ref(), Some(&ui.window));
    let (width, height) = popup.size();
    assert_eq!(width, 480, "popup width");
    assert!(
        height > 360,
        "popup height {height} leaves room for the address line"
    );
    eval(&ui, "popup.postMessage('close', '*'); JSON.stringify(true)")?;
    wait("window.close in the popup closes its window", || {
        popups_titled(&ui, "Popup").is_empty()
    })?;
    assert_eq!(
        ui.snapshot()?.visits.len(),
        before,
        "a popup is not stored in the tree"
    );
    assert_eq!(eval(&ui, "JSON.stringify(popup.closed)")?, json!(true));
    println!("PASS a sized window.open opens a popup window that keeps window.opener, closes itself, and stays out of the tree.");

    let (x, y) = element_point(&ui, "oauth")?;
    click_at(x, y)?;
    wait("OAuth popup opens", || {
        popups_titled(&ui, "OAuth Sign in").len() == 1
    })?;
    let oauth_window = popups_titled(&ui, "OAuth Sign in").remove(0);
    let oauth_view = find_webview(oauth_window.upcast_ref()).context("popup webview")?;

    wait("popup offers only origin B login", || {
        find_widget_by_name(oauth_window.upcast_ref(), "popup-login-fill")
            .and_then(|w| w.downcast::<gtk::Button>().ok())
            .is_some_and(|btn| btn.is_visible() && btn.label().as_deref() == Some("Fill idp-bob"))
    })?;
    assert_eq!(
        chrome(&ui, "canopy.state().logins").unwrap_or_default(),
        json!([]),
        "popup login messages must not trigger opener's login bar"
    );

    let fill_btn = find_widget_by_name(oauth_window.upcast_ref(), "popup-login-fill")
        .and_then(|w| w.downcast::<gtk::Button>().ok())
        .context("popup fill button")?;
    fill_btn.clicked();
    wait("popup fill button fills origin B credentials", || {
        eval_view(
            &oauth_view,
            "JSON.stringify({user:document.getElementById('user').value,pass:document.getElementById('pass').value})",
        )
        .is_ok_and(|v| v["user"] == "idp-bob" && v["pass"] == "fake-idp-pass")
    })?;

    eval_view(
        &oauth_view,
        "document.getElementById('user').value='';document.getElementById('pass').value='';JSON.stringify(true)",
    )?;
    send_key_to_window("OAuth Sign in", "ctrl+shift+l")?;
    wait("Ctrl+Shift+L fills origin B credentials in popup", || {
        eval_view(
            &oauth_view,
            "JSON.stringify({user:document.getElementById('user').value,pass:document.getElementById('pass').value})",
        )
        .is_ok_and(|v| v["user"] == "idp-bob" && v["pass"] == "fake-idp-pass")
    })?;
    println!("PASS OAuth popup offers and fills only origin B's login via bar and Ctrl+Shift+L without leaking to opener.");

    eval_view(
        &oauth_view,
        "document.getElementById('user').value='idp-carol';document.getElementById('pass').value='fake-carol-pass';JSON.stringify(true)",
    )?;
    let (sx, sy) = popup_element_point(&ui, &oauth_view, "send")?;
    click_at(sx, sy)?;
    wait("OAuth popup posts back and closes", || {
        view.title().as_deref() == Some("Opener got oauth-ok")
            && popups_titled(&ui, "OAuth Sign in").is_empty()
    })?;
    wait("main window offers to save origin B login", || {
        save_offer(&ui)["username"] == "idp-carol" && save_offer(&ui)["site"] == origin_b_host
    })?;
    let origin_b_key = WebOrigin::of(&origin_b_url).unwrap();
    assert!(
        !vault
            .entries("")?
            .iter()
            .any(|e| e.origin == origin_b_key && e.username == "idp-carol"),
        "popup save handoff must never auto-save before user confirmation"
    );

    click_chrome(&ui, "#login-chip")?;
    wait("main window save popover opens", || {
        visible(&ui, "#popover [data-save='1']")
    })?;
    click_chrome(&ui, "#popover [data-save='1']")?;
    wait("origin B login is persisted in vault", || {
        vault.entries("").is_ok_and(|entries| {
            entries
                .iter()
                .any(|e| e.origin == origin_b_key && e.username == "idp-carol")
        })
    })?;
    let saved_entry = vault
        .entries("")?
        .into_iter()
        .find(|e| e.origin == origin_b_key && e.username == "idp-carol")
        .context("saved origin B entry")?;
    assert_eq!(vault.secret(saved_entry.id)?.expose(), "fake-carol-pass");
    println!("PASS OAuth popup script-close hands off save offer to main window and saves only after confirmation.");

    let opener = ui
        .snapshot()?
        .visits
        .iter()
        .find(|visit| visit.url.path() == "/")
        .map(|visit| visit.id)
        .unwrap();
    let (x, y) = element_point(&ui, "plain")?;
    click_at(x, y)?;
    wait("plain window.open queues a waiting child", || {
        ui.snapshot().is_ok_and(|snapshot| {
            snapshot.visits.iter().any(|visit| {
                visit.url.path() == "/child"
                    && visit.parent == Some(opener)
                    && visit.opened_at.is_none()
            })
        })
    })?;
    pump(500);
    assert!(popups_titled(&ui, "Popup").is_empty());
    assert!(
        gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .all(|window| window == ui.window || !window.is_visible()),
        "a plain window.open opens no window"
    );
    assert_eq!(
        ui.pages.selected_page().native,
        view,
        "the opener stays selected"
    );
    println!("PASS a window.open without a size becomes a waiting child page, like a middle-clicked link.");
    ui.window.close();
    Ok(())
}
