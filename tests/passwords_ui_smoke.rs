#[path = "common/http.rs"]
mod http;

use std::{io::Write, net::TcpListener, rc::Rc, thread, time::Duration};

use anyhow::{Context, Result};
use canopy::{
    address::web_url,
    browser::NavigationTarget,
    logins::{Done, Login, LoginProvider, Reply, SavedLogin},
    pages::SyncConfig,
    secret::Secret,
    ui::Ui,
};
use gtk::prelude::*;
use serde_json::json;
use url::Url;
use webkit2gtk::WebViewExt;

mod common;
use common::*;

struct DummyHelper;

impl LoginProvider for DummyHelper {
    fn name(&self) -> String {
        "Pass".into()
    }

    fn for_page(&self, _page: &Url, done: Done<Vec<SavedLogin>>) {
        done(Ok(Reply::Ready(Vec::new())));
    }

    fn password(&self, _login: &SavedLogin) -> Result<Secret> {
        anyhow::bail!("unused")
    }

    fn save(&self, _login: Login, done: Done<()>) {
        done(Ok(Reply::Ready(())));
    }
}

fn page(path: &str) -> String {
    let body = match path {
        "/login" => "<title>Sign in</title><form method=post action=/welcome><input id=user name=user><input id=pass type=password name=pass><button id=send>Sign in</button></form>",
        _ => "<title>Welcome</title><p>Signed in</p>",
    };
    format!("<!doctype html><body style='padding-top:160px'>{body}")
}

fn open(ui: &Ui, base: &Url, path: &str) -> Result<()> {
    let url = base.join(path)?;
    eval(ui, "globalThis.__leaving = true; 'null'")?;
    ui.pages
        .selected_page()
        .navigate(url.clone(), NavigationTarget::Root)?;
    let loaded = json!(format!("{url} complete false"));
    wait(&format!("{path} loads"), || {
        !ui.pages.selected_page().native.is_loading()
            && eval(
                ui,
                "JSON.stringify(`${location.href} ${document.readyState} ${globalThis.__leaving === true}`)",
            )
            .is_ok_and(|state| state == loaded)
    })
}

fn sign_in(ui: &Ui, base: &Url, username: &str, password: &str) -> Result<()> {
    open(ui, base, "/login")?;
    eval(
        ui,
        &format!(
            "document.getElementById('user').value='{username}';document.getElementById('pass').value='{password}';'null'"
        ),
    )?;
    let (x, y) = element_point(ui, "send")?;
    click_at(x, y)?;
    wait("the form is sent", || {
        let native = &ui.pages.selected_page().native;
        !native.is_loading()
            && eval(
                ui,
                "JSON.stringify(document.getElementById('pass')?.value ?? null)",
            )
            .is_ok_and(|v| v != password)
    })
}

fn save_offer(ui: &Ui) -> serde_json::Value {
    chrome(ui, "canopy.state().save").unwrap_or_default()
}

fn set_input(ui: &Ui, selector: &str, value: &str) -> Result<()> {
    let script = format!(
        "(() => {{ const el = document.querySelector({sel}); el.value = {val}; el.dispatchEvent(new Event('input', {{ bubbles: true }})); return JSON.stringify(true); }})()",
        sel = serde_json::to_string(selector)?,
        val = serde_json::to_string(value)?,
    );
    let _ = chrome(ui, &script)?;
    Ok(())
}

fn open_passwords_modal(ui: &Ui) -> Result<()> {
    click_chrome(ui, "#settings-button")?;
    click_chrome(ui, "#menu-passwords")?;
    wait("Manage passwords button appears", || {
        visible(ui, "#password-manage")
    })?;
    click_chrome(ui, "#password-manage")?;
    wait("Passwords modal opens", || visible(ui, "#passwords-modal"))
}

fn main() -> Result<()> {
    let _runtime = common::private_runtime()?;
    let directory = tempfile::tempdir()?;
    start(directory.path())?;

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = web_url(&format!("http://{}/", listener.local_addr()?))?;
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            thread::spawn(move || {
                let Ok(request) = http::request(&mut stream) else {
                    return;
                };
                let text = String::from_utf8_lossy(&request);
                let path = text.split(' ').nth(1).unwrap_or("/");
                let body = page(path);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });

    let ui = Ui::new_with_sync(directory.path(), SyncConfig::for_tests())?;
    let vault = ui.login_vault().context("vault unavailable")?;
    ui.window.show_all();
    ready(&ui)?;

    open_passwords_modal(&ui)?;

    click_chrome(&ui, "#passwords-add-btn")?;
    wait("Add login form opens", || visible(&ui, "#passwords-form"))?;
    set_input(&ui, "#passwords-form-origin", "github.com")?;
    set_input(&ui, "#passwords-form-username", "octocat")?;
    set_input(&ui, "#passwords-form-password", "gh-secret-123")?;
    click_chrome(&ui, "#passwords-form-save")?;
    wait("Added login appears in list", || {
        visible(&ui, ".passwords-row")
            && text(&ui, ".passwords-row .passwords-site") == "github.com"
            && text(&ui, ".passwords-row .passwords-user") == "octocat"
    })?;

    click_chrome(&ui, "#passwords-add-btn")?;
    wait("Add login form opens for second entry", || {
        visible(&ui, "#passwords-form")
    })?;
    set_input(&ui, "#passwords-form-origin", "https://example.org/login")?;
    set_input(&ui, "#passwords-form-username", "alice")?;
    set_input(&ui, "#passwords-form-password", "ex-secret-456")?;
    click_chrome(&ui, "#passwords-form-save")?;
    wait("Second login appears in list", || {
        chrome(&ui, "document.querySelectorAll('.passwords-row').length")
            .is_ok_and(|n| n == json!(2))
    })?;

    set_input(&ui, "#passwords-search", "github")?;
    wait("Search filters to github.com", || {
        chrome(&ui, "document.querySelectorAll('.passwords-row').length")
            .is_ok_and(|n| n == json!(1))
            && text(&ui, ".passwords-row .passwords-site") == "github.com"
    })?;

    click_chrome(&ui, "[data-pw-action='reveal']")?;
    wait("Password is revealed", || {
        visible(&ui, ".passwords-revealed") && text(&ui, ".passwords-revealed") == "gh-secret-123"
    })?;
    click_chrome(&ui, "[data-pw-action='hide']")?;
    wait("Password is hidden", || {
        !visible(&ui, ".passwords-revealed")
    })?;

    click_chrome(&ui, "[data-pw-action='edit']")?;
    wait("Edit form opens", || visible(&ui, "#passwords-form"))?;
    set_input(&ui, "#passwords-form-username", "octocat-2")?;
    click_chrome(&ui, "#passwords-form-save")?;
    wait("Username updated while keeping password", || {
        !visible(&ui, "#passwords-form")
            && text(&ui, ".passwords-row .passwords-user") == "octocat-2"
    })?;
    let gh_entry = vault
        .entries("github")?
        .into_iter()
        .next()
        .context("github entry missing")?;
    assert_eq!(vault.secret(gh_entry.id)?.expose(), "gh-secret-123");

    click_chrome(&ui, "[data-pw-action='copy-password']")?;
    wait("Password copied toast appears", || {
        toast_text(&ui).is_some_and(|t| t == "Password copied")
    })?;
    assert!(ui.clipboard().is_owned());
    let cb = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
    assert_eq!(
        cb.wait_for_text().as_deref(),
        Some("gh-secret-123"),
        "SecretClipboard must serve the password on demand"
    );

    assert!(ui.clipboard().copy_secret_for(
        Secret::new("short-lived".into()),
        Duration::from_millis(150)
    ));
    assert_eq!(cb.wait_for_text().as_deref(), Some("short-lived"));
    wait("SecretClipboard auto-clears after TTL", || {
        !ui.clipboard().is_owned()
    })?;
    assert_ne!(cb.wait_for_text().as_deref(), Some("short-lived"));

    assert!(ui.clipboard().copy_secret_for(
        Secret::new("will-be-replaced".into()),
        Duration::from_millis(150)
    ));
    cb.set_text("other-app-value");
    pump(250);
    assert_eq!(
        cb.wait_for_text().as_deref(),
        Some("other-app-value"),
        "SecretClipboard must not clobber a clipboard replaced by another value"
    );

    click_chrome(&ui, "[data-pw-action='delete']")?;
    wait("Deleted login disappears and Undo toast shows", || {
        chrome(&ui, "document.querySelectorAll('.passwords-row').length")
            .is_ok_and(|n| n == json!(0))
            && toast_text(&ui).is_some_and(|t| t.contains("Login removed"))
    })?;
    click_chrome(&ui, "#toast button")?;
    wait("Undo restores the deleted login", || {
        chrome(&ui, "document.querySelectorAll('.passwords-row').length")
            .is_ok_and(|n| n == json!(1))
            && text(&ui, ".passwords-row .passwords-user") == "octocat-2"
    })?;
    let restored = vault
        .entries("github")?
        .into_iter()
        .next()
        .context("restored github entry missing")?;
    assert_eq!(vault.secret(restored.id)?.expose(), "gh-secret-123");

    key("Escape")?;
    wait("Escape closes Passwords modal", || {
        !visible(&ui, "#passwords-modal")
    })?;

    sign_in(&ui, &base, "nora", "fake-nora")?;
    wait("Save offer appears", || {
        save_offer(&ui)["username"] == "nora"
    })?;
    click_chrome(&ui, "#login-chip")?;
    wait("Never for this site button appears", || {
        visible(&ui, "#popover [data-save='never']")
    })?;
    click_chrome(&ui, "#popover [data-save='never']")?;
    wait("Save offer dismissed after Never", || {
        save_offer(&ui).is_null()
    })?;

    sign_in(&ui, &base, "nora", "fake-nora-2")?;
    pump(900);
    assert!(
        save_offer(&ui).is_null(),
        "Never-saved origin must suppress subsequent save offers"
    );

    open_passwords_modal(&ui)?;
    wait("Never saved site appears in Passwords modal", || {
        visible(&ui, "#passwords-never")
            && chrome(
                &ui,
                "document.querySelectorAll('#passwords-never-rows .passwords-never-row').length",
            )
            .is_ok_and(|n| n == json!(1))
    })?;
    click_chrome(&ui, "#passwords-never-rows [data-pw-allow]")?;
    wait("Removing never-save clears section", || {
        !visible(&ui, "#passwords-never")
    })?;
    key("Escape")?;
    wait("Passwords modal closes", || {
        !visible(&ui, "#passwords-modal")
    })?;

    sign_in(&ui, &base, "nora", "fake-nora-3")?;
    wait("Save offer returns after allowing site again", || {
        save_offer(&ui)["username"] == "nora"
    })?;

    ui.set_login_provider(Rc::new(DummyHelper));
    open_passwords_modal(&ui)?;
    wait(
        "Helper notice banner shown while Canopy vault entries stay visible",
        || {
            visible(&ui, "#passwords-notice")
                && text(&ui, "#passwords-notice").contains("Pass")
                && chrome(&ui, "document.querySelectorAll('.passwords-row').length")
                    .is_ok_and(|n| n == json!(2))
        },
    )?;

    key("Escape")?;
    wait("Passwords modal closes before switching to Off", || {
        !visible(&ui, "#passwords-modal")
    })?;
    click_chrome(&ui, "#settings-button")?;
    click_chrome(&ui, "#menu-passwords")?;
    click_chrome(&ui, "#password-off")?;
    wait("Off mode active before opening Passwords modal", || {
        visible(&ui, "#password-off[aria-pressed='true']")
            && text(&ui, "#password-active") == "Autofill is off"
    })?;
    click_chrome(&ui, "#password-manage")?;
    wait(
        "Off notice banner shown while Canopy vault entries and actions stay enabled",
        || {
            visible(&ui, "#passwords-modal")
                && visible(&ui, "#passwords-notice")
                && text(&ui, "#passwords-notice")
                    == "This list manages Canopy vault. Autofill is off."
                && chrome(&ui, "document.querySelectorAll('.passwords-row').length")
                    .is_ok_and(|n| n == json!(2))
                && chrome(&ui, "document.querySelector('#passwords-add-btn').disabled")
                    .is_ok_and(|disabled| disabled == json!(false))
        },
    )?;

    ui.window.close();
    println!(
        "PASS Passwords management UI, SecretClipboard, Undo, Never-save, and helper coexistence."
    );
    Ok(())
}
