mod common;
#[path = "common/http.rs"]
mod http;

use std::{io::Write, net::TcpListener, rc::Rc, thread};

use anyhow::Result;
use canopy::{
    permissions::{PermissionDecision, PermissionKind},
    ui::Ui,
};
use gtk::prelude::*;
use javascriptcore::ValueExt;
use webkit2gtk::WebViewExt;

struct Server {
    port: u16,
}

impl Server {
    fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                thread::spawn(move || {
                    let Ok(request) = http::request(&mut stream) else {
                        return;
                    };
                    let text = String::from_utf8_lossy(&request);
                    let path = text.split_whitespace().nth(1).unwrap_or("/");
                    let body = match path {
                        "/bg-perm" => {
                            "<!doctype html><title>bg</title><script>
                            window.bgResult = 'pending';
                            Notification.requestPermission().then(r => { window.bgResult = r; });
                            </script>"
                        }
                        "/other" => "<!doctype html><title>other</title><p>other page</p>",
                        _ => {
                            "<!doctype html><title>perm</title>
                            <a id='bg-link' href='/bg-perm' style='display:block;height:80px'>bg</a>
                            <button id='req-notif' onclick='requestNotif()'>Request Notifications</button>
                            <button id='req-geo' onclick='requestGeo()'>Request Location</button>
                            <button id='send-notif' onclick='sendNotif()'>Send Notification</button>
                            <script>
                            window.notifResult = null;
                            window.geoResult = null;
                            window.watchEvents = [];
                            function requestNotif() {
                              window.notifResult = 'pending';
                              Notification.requestPermission().then(r => { window.notifResult = r; });
                            }
                            function requestGeo() {
                              window.geoResult = 'pending';
                              navigator.geolocation.getCurrentPosition(
                                () => { window.geoResult = 'granted'; },
                                (err) => { window.geoResult = 'error:' + err.code; },
                                { timeout: 2000 }
                              );
                            }
                            function startWatch(label) {
                              return navigator.geolocation.watchPosition(
                                () => { window.watchEvents.push(label + ':granted'); },
                                (err) => { window.watchEvents.push(label + ':error:' + err.code); }
                              );
                            }
                            function sendNotif() {
                              new Notification('Build finished', { body: 'All checks passed' });
                            }
                            </script>"
                        }
                    };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                });
            }
        });
        Ok(Self { port })
    }

    fn url(&self, host: &str, path: &str) -> url::Url {
        format!("http://{host}:{}{path}", self.port)
            .parse()
            .unwrap()
    }
}

fn open_ui(dir: &std::path::Path) -> Result<Rc<Ui>> {
    let ui = Ui::new(dir)?;
    ui.window.show_all();
    common::ready(&ui)?;
    Ok(ui)
}

fn close_ui(ui: &Ui) {
    ui.window.close();
    common::pump(120);
}

fn load_root(ui: &Ui, url: url::Url) -> Result<()> {
    let expected = url.as_str().to_owned();
    let target_path = url.path().to_owned();
    ui.pages.open_roots(&[url])?;
    common::wait("root page loaded", || {
        let native = &ui.pages.selected_page().native;
        ui.snapshot().is_ok_and(|s| {
            s.current_visit()
                .is_some_and(|v| v.url.path() == target_path)
        }) && native.uri().as_deref() == Some(expected.as_str())
            && !native.is_loading()
    })?;
    common::pump(150);
    Ok(())
}

fn eval_native(view: &webkit2gtk::WebView, script: &str) -> Result<serde_json::Value> {
    let result = Rc::new(std::cell::RefCell::new(None));
    let received = result.clone();
    view.evaluate_javascript(
        script,
        None,
        None,
        None::<&gio::Cancellable>,
        move |value| {
            *received.borrow_mut() = Some(value.map(|v| v.to_str().to_string()));
        },
    );
    common::wait("background eval", || result.borrow().is_some())?;
    let text = result.borrow_mut().take().unwrap()?;
    Ok(serde_json::from_str(&text)?)
}

fn foreground_allow_persists_delivers_notifications_and_revokes_in_settings() -> Result<()> {
    let server = Server::start()?;
    let dir = tempfile::tempdir()?;
    let page_url = server.url("localhost", "/main");
    let expected_origin = format!("http://localhost:{}", server.port);

    {
        let ui = open_ui(dir.path())?;
        load_root(&ui, page_url.clone())?;

        common::eval(&ui, "requestNotif(); JSON.stringify(true)")?;
        common::wait("permission prompt visible", || {
            common::chrome(&ui, "!$('permission-prompt').hidden").is_ok_and(|v| v == true)
        })?;
        assert_eq!(
            common::chrome(&ui, "canopy.state().permissionPrompt.kind")?,
            "notifications"
        );
        assert_eq!(
            common::chrome(&ui, "$('permission-remember').checked")?,
            true
        );

        common::click_chrome(&ui, "#permission-allow")?;
        common::wait("notification permission granted", || {
            common::eval(&ui, "JSON.stringify(window.notifResult)").is_ok_and(|v| v == "granted")
        })?;
        common::wait("permission prompt hidden", || {
            common::chrome(&ui, "$('permission-prompt').hidden").is_ok_and(|v| v == true)
        })?;

        common::eval(&ui, "sendNotif(); JSON.stringify(true)")?;
        common::wait("desktop notification dispatched", || {
            ui.pages.notification_counts().0 == 1
        })?;
        let delivered = ui.pages.last_notification().expect("notification payload");
        assert_eq!(delivered.origin.as_str(), expected_origin);
        assert_eq!(delivered.summary, "Build finished");
        assert_eq!(delivered.body, "All checks passed");

        close_ui(&ui);
    }

    {
        let ui = open_ui(dir.path())?;
        load_root(&ui, page_url)?;
        assert_eq!(
            common::eval(&ui, "JSON.stringify(Notification.permission)")?,
            "granted"
        );
        common::eval(&ui, "requestNotif(); JSON.stringify(true)")?;
        common::wait("persisted allow answers without prompt", || {
            common::eval(&ui, "JSON.stringify(window.notifResult)").is_ok_and(|v| v == "granted")
        })?;
        assert_eq!(common::chrome(&ui, "$('permission-prompt').hidden")?, true);

        common::click_chrome(&ui, "#settings-button")?;
        common::wait("settings menu visible", || {
            common::chrome(&ui, "S.popover?.kind === 'settings'").is_ok_and(|v| v == true)
        })?;
        common::click_chrome(&ui, "#menu-permissions")?;
        common::wait("site permissions popover visible", || {
            common::chrome(&ui, "S.popover?.kind === 'permissions'").is_ok_and(|v| v == true)
        })?;
        assert_eq!(
            common::chrome(&ui, "document.querySelectorAll('.permissions-item').length")?,
            1
        );

        common::click_chrome(&ui, "[data-revoke-kind='notifications']")?;
        common::wait("permission revoked in settings", || {
            common::chrome(&ui, "!!$('permissions-empty')").is_ok_and(|v| v == true)
        })?;
        assert!(ui.pages.permission_entries().is_empty());

        close_ui(&ui);
    }
    Ok(())
}

fn block_persists_escape_denies_once_and_navigation_clears_stale_prompt() -> Result<()> {
    let server = Server::start()?;
    let dir = tempfile::tempdir()?;
    let ui = open_ui(dir.path())?;
    load_root(&ui, server.url("localhost", "/escape-test"))?;

    common::eval(&ui, "requestNotif(); JSON.stringify(true)")?;
    common::wait("prompt opens for escape test", || {
        common::chrome(&ui, "!$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;
    common::key("Escape")?;
    common::wait("escape dismisses prompt", || {
        common::chrome(&ui, "$('permission-prompt').hidden").is_ok_and(|v| v == true)
            && common::eval(&ui, "JSON.stringify(window.notifResult)").is_ok_and(|v| v == "denied")
    })?;
    assert!(ui.pages.permission_entries().is_empty());

    common::eval(&ui, "requestGeo(); JSON.stringify(true)")?;
    common::wait("geo prompt opens", || {
        common::chrome(&ui, "!$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;
    load_root(&ui, server.url("localhost", "/other"))?;
    common::wait("navigation clears pending prompt", || {
        ui.pages.current_permission_prompt().is_none()
            && common::chrome(&ui, "$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;

    load_root(&ui, server.url("127.0.0.1", "/block-test"))?;
    common::eval(&ui, "requestGeo(); JSON.stringify(true)")?;
    common::wait("geo prompt opens for block test", || {
        common::chrome(&ui, "!$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;
    common::click_chrome(&ui, "#permission-block")?;
    common::wait("geo request blocked", || {
        common::eval(&ui, "JSON.stringify(window.geoResult)").is_ok_and(|v| v == "error:1")
    })?;
    let stored = ui.pages.permission_entries();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].permissions[0].kind, PermissionKind::Geolocation);
    assert_eq!(stored[0].permissions[0].decision, PermissionDecision::Deny);

    common::eval(&ui, "requestGeo(); JSON.stringify(true)")?;
    common::wait("persisted block denies without prompt", || {
        common::eval(&ui, "JSON.stringify(window.geoResult)").is_ok_and(|v| v == "error:1")
    })?;
    assert_eq!(common::chrome(&ui, "$('permission-prompt').hidden")?, true);

    close_ui(&ui);
    Ok(())
}

fn background_page_permission_requests_are_silently_refused() -> Result<()> {
    let server = Server::start()?;
    let dir = tempfile::tempdir()?;
    let ui = open_ui(dir.path())?;
    load_root(&ui, server.url("localhost", "/source"))?;

    let count = ui.snapshot()?.visits.len();
    let (x, y) = common::element_point(&ui, "bg-link")?;
    common::xdo(&["mousemove", &x.to_string(), &y.to_string(), "click", "2"])?;
    common::wait("background visit queued", || {
        ui.snapshot().is_ok_and(|s| s.visits.len() == count + 1)
    })?;
    let bg_visit = ui.snapshot()?.visits.last().unwrap().id;
    common::wait("background page committed", || {
        ui.pages.loaded_visits().contains(&bg_visit)
            && ui
                .pages
                .background_view(bg_visit)
                .is_some_and(|v| !v.is_loading())
    })?;
    let bg_view = ui.pages.background_view(bg_visit).unwrap();
    common::wait("background request refused", || {
        eval_native(&bg_view, "JSON.stringify(window.bgResult)").is_ok_and(|v| v == "denied")
    })?;
    assert!(ui.pages.current_permission_prompt().is_none());
    assert_eq!(common::chrome(&ui, "$('permission-prompt').hidden")?, true);

    close_ui(&ui);
    Ok(())
}

fn failed_permissions_save_still_resolves_and_does_not_wedge_queue() -> Result<()> {
    let server = Server::start()?;
    let dir = tempfile::tempdir()?;
    std::fs::create_dir(dir.path().join("permissions.json"))?;
    let ui = open_ui(dir.path())?;
    load_root(&ui, server.url("localhost", "/save-fail"))?;

    common::eval(&ui, "requestGeo(); JSON.stringify(true)")?;
    common::wait("geo prompt visible before save failure", || {
        common::chrome(&ui, "!$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;
    assert_eq!(
        common::chrome(&ui, "$('permission-remember').checked")?,
        true
    );

    common::click_chrome(&ui, "#permission-block")?;
    common::wait("blocked request resolves despite save failure", || {
        common::eval(&ui, "JSON.stringify(window.geoResult)").is_ok_and(|v| v == "error:1")
    })?;
    common::wait("save error toast shown", || {
        common::error_toast_text(&ui)
            .is_some_and(|text| text.contains("Could not save site permissions"))
    })?;
    assert!(ui.pages.permission_entries().is_empty());
    assert!(ui.pages.current_permission_prompt().is_none());
    assert_eq!(common::chrome(&ui, "$('permission-prompt').hidden")?, true);

    common::eval(&ui, "requestNotif(); JSON.stringify(true)")?;
    common::wait("subsequent prompt is not wedged after save failure", || {
        common::chrome(&ui, "!$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;
    assert_eq!(
        common::chrome(&ui, "canopy.state().permissionPrompt.kind")?,
        "notifications"
    );

    common::click_chrome(&ui, "#permission-allow")?;
    common::wait("allow resolves despite save failure", || {
        common::eval(&ui, "JSON.stringify(window.notifResult)").is_ok_and(|v| v == "granted")
    })?;
    common::wait("prompt hides after allow save failure", || {
        common::chrome(&ui, "$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;
    assert!(ui.pages.permission_entries().is_empty());

    common::eval(&ui, "sendNotif(); JSON.stringify(true)")?;
    common::wait("session allow still delivers notification", || {
        ui.pages.notification_counts().0 == 1
    })?;

    close_ui(&ui);
    Ok(())
}

fn cancelled_geolocation_watch_dismisses_prompt_without_persisting_decision() -> Result<()> {
    let server = Server::start()?;
    let dir = tempfile::tempdir()?;
    let ui = open_ui(dir.path())?;
    load_root(&ui, server.url("localhost", "/clear-watch"))?;

    common::eval(
        &ui,
        "window.w1 = startWatch('w1'); JSON.stringify(window.w1)",
    )?;
    common::wait("geolocation prompt opens for watchPosition", || {
        common::chrome(&ui, "!$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;
    assert_eq!(
        common::chrome(&ui, "canopy.state().permissionPrompt.kind")?,
        "geolocation"
    );

    common::eval(
        &ui,
        "navigator.geolocation.clearWatch(window.w1); JSON.stringify(true)",
    )?;
    common::wait("clearWatch dismisses geolocation prompt", || {
        ui.pages.current_permission_prompt().is_none()
            && common::chrome(&ui, "$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;
    assert!(ui.pages.permission_entries().is_empty());

    common::eval(
        &ui,
        "window.w2 = startWatch('w2'); window.w3 = startWatch('w3'); JSON.stringify(true)",
    )?;
    common::wait("new watch resumes geolocation prompt", || {
        common::chrome(&ui, "!$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;

    common::eval(
        &ui,
        "navigator.geolocation.clearWatch(window.w2); JSON.stringify(true)",
    )?;
    common::pump(200);
    assert!(ui.pages.current_permission_prompt().is_some());
    assert_eq!(common::chrome(&ui, "$('permission-prompt').hidden")?, false);

    common::eval(
        &ui,
        "navigator.geolocation.clearWatch(window.w3); JSON.stringify(true)",
    )?;
    common::wait("clearing last watch hides geolocation prompt again", || {
        ui.pages.current_permission_prompt().is_none()
            && common::chrome(&ui, "$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;
    assert!(ui.pages.permission_entries().is_empty());

    common::eval(
        &ui,
        "window.w4 = startWatch('w4'); JSON.stringify(window.w4)",
    )?;
    common::wait("prompt opens for final live watch", || {
        common::chrome(&ui, "!$('permission-prompt').hidden").is_ok_and(|v| v == true)
    })?;
    common::click_chrome(&ui, "#permission-block")?;
    common::wait("live watch receives permission denied", || {
        common::eval(&ui, "JSON.stringify(window.watchEvents)")
            .is_ok_and(|v| v == serde_json::json!(["w4:error:1"]))
    })?;
    let stored = ui.pages.permission_entries();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].permissions[0].kind, PermissionKind::Geolocation);
    assert_eq!(stored[0].permissions[0].decision, PermissionDecision::Deny);

    close_ui(&ui);
    Ok(())
}

fn main() -> Result<()> {
    let _runtime = common::private_runtime()?;
    let directory = tempfile::tempdir()?;
    common::start(directory.path())?;
    type Case = (&'static str, fn() -> Result<()>);
    let cases: &[Case] = &[
        (
            "foreground_allow_persists_delivers_notifications_and_revokes_in_settings",
            foreground_allow_persists_delivers_notifications_and_revokes_in_settings,
        ),
        (
            "block_persists_escape_denies_once_and_navigation_clears_stale_prompt",
            block_persists_escape_denies_once_and_navigation_clears_stale_prompt,
        ),
        (
            "background_page_permission_requests_are_silently_refused",
            background_page_permission_requests_are_silently_refused,
        ),
        (
            "failed_permissions_save_still_resolves_and_does_not_wedge_queue",
            failed_permissions_save_still_resolves_and_does_not_wedge_queue,
        ),
        (
            "cancelled_geolocation_watch_dismisses_prompt_without_persisting_decision",
            cancelled_geolocation_watch_dismisses_prompt_without_persisting_decision,
        ),
    ];
    for (name, case) in cases {
        case()?;
        println!("PASS {name}");
    }
    Ok(())
}
