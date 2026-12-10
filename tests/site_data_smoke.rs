#[path = "common/http.rs"]
mod http;

use std::{io::Write, net::TcpListener, thread};

use anyhow::{Context, Result};
use canopy::{address::web_url, browser::NavigationTarget, pages::Go, ui::Ui};
use gtk::prelude::*;
use serde_json::{json, Value};
use url::Url;
use webkit2gtk::WebViewExt;

mod common;
use common::*;

const PAGE_HTML: &str = r#"<!doctype html>
<html>
<head><meta charset="utf-8"><title>Site Data Test</title></head>
<body>
<script>
window.__idbStatus = 'idle';
window.__idbValue = null;

window.__seedData = function(tag) {
  document.cookie = `canopy_session=tok_${tag}; path=/; max-age=3600`;
  localStorage.setItem('canopy_token', `ls_${tag}`);
  window.__idbStatus = 'writing';
  const req = indexedDB.open('canopy_site_data_db', 1);
  req.onupgradeneeded = () => {
    const db = req.result;
    if (!db.objectStoreNames.contains('kv')) {
      db.createObjectStore('kv', { keyPath: 'k' });
    }
  };
  req.onsuccess = () => {
    const db = req.result;
    const tx = db.transaction('kv', 'readwrite');
    tx.objectStore('kv').put({ k: 'id', v: `idb_${tag}` });
    tx.oncomplete = () => {
      db.close();
      window.__idbStatus = 'written';
    };
    tx.onerror = () => { window.__idbStatus = 'error'; };
  };
  req.onerror = () => { window.__idbStatus = 'error'; };
};

window.__readIdb = function() {
  window.__idbStatus = 'reading';
  window.__idbValue = null;
  const req = indexedDB.open('canopy_site_data_db', 1);
  req.onupgradeneeded = () => {
    const db = req.result;
    if (!db.objectStoreNames.contains('kv')) {
      db.createObjectStore('kv', { keyPath: 'k' });
    }
  };
  req.onsuccess = () => {
    const db = req.result;
    const tx = db.transaction('kv', 'readonly');
    const getReq = tx.objectStore('kv').get('id');
    getReq.onsuccess = () => {
      window.__idbValue = getReq.result ? getReq.result.v : null;
      db.close();
      window.__idbStatus = 'read';
    };
    getReq.onerror = () => { db.close(); window.__idbStatus = 'error'; };
  };
  req.onerror = () => { window.__idbStatus = 'error'; };
};
</script>
<p>Site data smoke page</p>
</body>
</html>"#;

fn open_page(ui: &Ui, url: &Url) -> Result<()> {
    eval(ui, "globalThis.__leaving = true; 'null'")?;
    ui.pages
        .selected_page()
        .navigate(url.clone(), NavigationTarget::Root)?;
    let expected = json!(format!("{url} complete false"));
    wait(&format!("{url} loads"), || {
        !ui.pages.selected_page().native.is_loading()
            && eval(
                ui,
                "JSON.stringify(`${location.href} ${document.readyState} ${globalThis.__leaving === true}`)",
            )
            .is_ok_and(|state| state == expected)
    })
}

fn reload_page(ui: &Ui, url: &Url) -> Result<()> {
    eval(ui, "globalThis.__leaving = true; 'null'")?;
    ui.pages.reload()?;
    let expected = json!(format!("{url} complete false"));
    wait(&format!("{url} reloads"), || {
        !ui.pages.selected_page().native.is_loading()
            && eval(
                ui,
                "JSON.stringify(`${location.href} ${document.readyState} ${globalThis.__leaving === true}`)",
            )
            .is_ok_and(|state| state == expected)
    })
}

fn seed_origin_data(ui: &Ui, tag: &str) -> Result<()> {
    eval(ui, &format!("window.__seedData({tag:?}); 'null'"))?;
    wait(&format!("seed IndexedDB for {tag}"), || {
        eval(ui, "JSON.stringify(window.__idbStatus)").is_ok_and(|v| v == json!("written"))
    })
}

fn read_origin_data(ui: &Ui) -> Result<(String, Value, Value)> {
    eval(ui, "window.__readIdb(); 'null'")?;
    wait("read IndexedDB", || {
        eval(ui, "JSON.stringify(window.__idbStatus)").is_ok_and(|v| v == json!("read"))
    })?;
    let state = eval(
        ui,
        "JSON.stringify({ cookie: document.cookie, ls: localStorage.getItem('canopy_token'), idb: window.__idbValue })",
    )?;
    let cookie = state["cookie"]
        .as_str()
        .context("cookie string")?
        .to_owned();
    Ok((cookie, state["ls"].clone(), state["idb"].clone()))
}

fn main() -> Result<()> {
    let _runtime = common::private_runtime()?;
    let directory = tempfile::tempdir()?;
    start(directory.path())?;

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            if http::request(&mut stream).is_err() {
                continue;
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: public, max-age=3600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE_HTML}",
                PAGE_HTML.len()
            );
        }
    });

    let url_a = web_url(&format!("http://a.localhost:{port}/"))?;
    let url_b = web_url(&format!("http://b.localhost:{port}/"))?;

    let ui = Ui::new(directory.path())?;
    ui.window.show_all();
    wait("chrome is ready", || ui.chrome.is_ready())?;

    open_page(&ui, &url_a)?;
    let visit_a = ui.snapshot()?.current.context("visit for a.localhost")?;
    seed_origin_data(&ui, "a")?;
    let (cookie_a, ls_a, idb_a) = read_origin_data(&ui)?;
    assert!(
        cookie_a.contains("canopy_session=tok_a"),
        "cookie_a={cookie_a}"
    );
    assert_eq!(ls_a, json!("ls_a"));
    assert_eq!(idb_a, json!("idb_a"));
    println!("PASS seeded cookies, localStorage, and IndexedDB on a.localhost");

    open_page(&ui, &url_b)?;
    let visit_b = ui.snapshot()?.current.context("visit for b.localhost")?;
    seed_origin_data(&ui, "b")?;
    let (cookie_b, ls_b, idb_b) = read_origin_data(&ui)?;
    assert!(
        cookie_b.contains("canopy_session=tok_b"),
        "cookie_b={cookie_b}"
    );
    assert_eq!(ls_b, json!("ls_b"));
    assert_eq!(idb_b, json!("idb_b"));
    println!("PASS seeded cookies, localStorage, and IndexedDB on b.localhost");

    ui.pages.go(Go::Visit(visit_a))?;
    wait("a.localhost active", || {
        ui.snapshot().ok().and_then(|s| s.current) == Some(visit_a)
            && chrome(&ui, "canopy.state().popover === null").is_ok()
    })?;

    click_chrome(&ui, "#settings-button")?;
    wait("This page clear site data row visible", || {
        visible(&ui, "#menu-clear-site-data")
    })?;
    let site_btn_disabled = chrome(
        &ui,
        "document.getElementById('menu-clear-site-data').disabled",
    )?;
    assert_eq!(site_btn_disabled, json!(false));
    click_chrome(&ui, "#menu-clear-site-data")?;
    wait("clear site data popover opens", || {
        visible(&ui, "#clear-data-start")
    })?;
    let port_suffix = format!(":{port}");
    let site_hint = chrome(
        &ui,
        "document.getElementById('clear-data-site-host')?.textContent ?? ''",
    )?;
    let site_hint = site_hint.as_str().context("site hint text")?;
    assert!(
        site_hint.contains("a.localhost")
            && site_hint.contains("same domain")
            && !site_hint.contains("Only data for")
            && !site_hint.contains(&port_suffix),
        "unexpected per-site hint: {site_hint:?}"
    );

    for id in [
        "#clear-data-cookies",
        "#clear-data-cache",
        "#clear-data-storage",
    ] {
        click_chrome(&ui, id)?;
    }
    wait("clear button disables when no category is checked", || {
        chrome(&ui, "document.getElementById('clear-data-start').disabled")
            .is_ok_and(|v| v == json!(true))
    })?;
    for id in [
        "#clear-data-cookies",
        "#clear-data-cache",
        "#clear-data-storage",
    ] {
        click_chrome(&ui, id)?;
    }
    wait(
        "clear button re-enables when categories are checked",
        || {
            chrome(&ui, "document.getElementById('clear-data-start').disabled")
                .is_ok_and(|v| v == json!(false))
        },
    )?;
    println!("PASS clear-site-data requires at least one category");

    click_chrome(&ui, "#clear-data-start")?;
    wait("inline confirmation appears", || {
        visible(&ui, "#clear-data-confirm-btn")
    })?;
    let confirm_text = chrome(
        &ui,
        "document.getElementById('clear-data-confirm')?.textContent ?? ''",
    )?;
    let confirm_text = confirm_text.as_str().context("confirm text")?;
    assert!(
        confirm_text.contains("a.localhost and its domain") && !confirm_text.contains(&port_suffix),
        "unexpected per-site confirmation: {confirm_text:?}"
    );
    click_chrome(&ui, "#clear-data-confirm-btn")?;
    wait("clear site data finishes and popover closes", || {
        !visible(&ui, "#popover")
            && chrome(&ui, "document.getElementById('toast')?.textContent ?? ''").is_ok_and(|v| {
                v.as_str().is_some_and(|t| {
                    t.contains("a.localhost and its domain") && !t.contains(&port_suffix)
                })
            })
    })?;
    println!("PASS per-site clear completed with toast feedback");

    reload_page(&ui, &url_a)?;
    let (cookie_a_after, ls_a_after, idb_a_after) = read_origin_data(&ui)?;
    assert!(
        cookie_a_after.is_empty(),
        "expected a.localhost cookie cleared, got {cookie_a_after:?}"
    );
    assert_eq!(
        ls_a_after,
        Value::Null,
        "expected a.localhost localStorage cleared"
    );
    assert_eq!(
        idb_a_after,
        Value::Null,
        "expected a.localhost IndexedDB cleared"
    );
    println!("PASS per-site clear removed a.localhost cookies, localStorage, and IndexedDB");

    ui.pages.go(Go::Visit(visit_b))?;
    wait("b.localhost active", || {
        ui.snapshot().ok().and_then(|s| s.current) == Some(visit_b)
    })?;
    reload_page(&ui, &url_b)?;
    let (cookie_b_still, ls_b_still, idb_b_still) = read_origin_data(&ui)?;
    assert!(
        cookie_b_still.contains("canopy_session=tok_b"),
        "expected b.localhost cookie preserved, got {cookie_b_still:?}"
    );
    assert_eq!(
        ls_b_still,
        json!("ls_b"),
        "expected b.localhost localStorage preserved"
    );
    assert_eq!(
        idb_b_still,
        json!("idb_b"),
        "expected b.localhost IndexedDB preserved"
    );
    println!("PASS per-site clear preserved b.localhost data and running session");

    click_chrome(&ui, "#settings-button")?;
    wait("Settings clear browsing data row visible", || {
        visible(&ui, "#menu-clear-data")
    })?;
    click_chrome(&ui, "#menu-clear-data")?;
    wait("global clear popover opens", || {
        visible(&ui, "#clear-data-start")
    })?;
    chrome(
        &ui,
        "(window.canopy.siteDataResult({ token: 1, ok: true, message: 'stale' }), true)",
    )?;
    assert!(
        visible(&ui, "#clear-data-start"),
        "stale siteDataResult must not close a newly opened Clear dialog"
    );
    click_chrome(&ui, "#clear-data-start")?;
    wait("global clear confirmation appears", || {
        visible(&ui, "#clear-data-confirm-btn")
    })?;
    click_chrome(&ui, "#clear-data-confirm-btn")?;
    wait("global clear finishes and popover closes", || {
        !visible(&ui, "#popover")
            && chrome(&ui, "document.getElementById('toast')?.textContent ?? ''").is_ok_and(|v| {
                v.as_str()
                    .is_some_and(|t| t.contains("Cleared cookies, cache, and site storage."))
            })
    })?;
    println!("PASS global clear browsing data completed with toast feedback");

    reload_page(&ui, &url_b)?;
    let (cookie_b_after, ls_b_after, idb_b_after) = read_origin_data(&ui)?;
    assert!(
        cookie_b_after.is_empty(),
        "expected b.localhost cookie cleared globally, got {cookie_b_after:?}"
    );
    assert_eq!(
        ls_b_after,
        Value::Null,
        "expected b.localhost localStorage cleared globally"
    );
    assert_eq!(
        idb_b_after,
        Value::Null,
        "expected b.localhost IndexedDB cleared globally"
    );
    assert_eq!(ui.snapshot()?.current, Some(visit_b));
    println!("PASS global clear removed b.localhost data while keeping session alive");

    Ok(())
}
