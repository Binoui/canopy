#[path = "common/http.rs"]
mod http;

use std::{
    io::Write,
    net::TcpListener,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use anyhow::Result;
use canopy::{address::web_url, browser::NavigationTarget, ui::Ui};
use gtk::prelude::*;
use webkit2gtk::WebViewExt;

mod common;

use common::*;

const PAGE: &str = r#"<!doctype html>
<title>External URI Test</title>
<style>
  a { display: block; margin: 12px 0; font-size: 20px; }
</style>
<a id="handled" href="canopytest://hello?from=page">Open handled</a>
<a id="blank" target="_blank" href="canopytest://blank">Open handled in new window</a>
<a id="unhandled" href="canopyunhandled://missing">Open unhandled</a>
<a id="file-link" href="file:///etc/passwd">Open file</a>
<a id="data-link" href="data:text/html,hi">Open data</a>
<a id="bg-page" href="/bg">Background page</a>
"#;

const AUTO_PAGE: &str = r#"<!doctype html>
<title>Auto Script Page</title>
<a id="auto-link" href="canopytest://from-script">Auto external</a>
<script>
  setTimeout(() => {
    document.getElementById('auto-link').click();
    window.location.href = 'canopytest://from-script-location';
  }, 50);
</script>
"#;

const BG_PAGE: &str = r#"<!doctype html>
<title>Background Page</title>
<a id="bg-link" href="canopytest://from-background">Background external</a>
<script>
  setTimeout(() => {
    document.getElementById('bg-link').click();
    window.location.href = 'canopytest://from-background-location';
  }, 50);
</script>
"#;

fn main() -> Result<()> {
    let _runtime = common::private_runtime()?;
    let directory = tempfile::tempdir()?;
    let home = directory.path().join("home");
    let config = directory.path().join("config");
    let data = home.join("share");
    let opened = home.join("opened");
    let opener = home.join("opener.sh");
    std::fs::create_dir_all(&config)?;
    std::fs::create_dir_all(data.join("applications"))?;
    std::fs::write(
        &opener,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\n",
            opened.display()
        ),
    )?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&opener, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::write(
        data.join("applications/canopy-test-scheme.desktop"),
        format!(
            "[Desktop Entry]\nType=Application\nName=Canopy Test Scheme\nExec=\"{}\" %u\nMimeType=x-scheme-handler/canopytest;\nNoDisplay=true\n",
            opener.display()
        ),
    )?;
    std::fs::write(
        config.join("mimeapps.list"),
        "[Default Applications]\nx-scheme-handler/canopytest=canopy-test-scheme.desktop\n",
    )?;
    std::env::set_var("HOME", &home);
    std::env::set_var("XDG_CONFIG_HOME", &config);
    std::env::set_var("XDG_DATA_HOME", &data);

    start(directory.path())?;
    let fixture = Fixture::start()?;
    let ui = Ui::new(&directory.path().join("data"))?;
    ui.window.show_all();
    ready(&ui)?;

    ui.pages
        .selected_page()
        .navigate(web_url(&fixture.url("/page"))?, NavigationTarget::Root)?;
    loaded(&ui, "/page")?;
    let baseline = ui.snapshot()?;
    let assert_unchanged = || -> Result<()> {
        let now = ui.snapshot()?;
        assert_eq!(now.current, baseline.current, "cursor stays on the page");
        assert_eq!(
            now.visits, baseline.visits,
            "external handoff creates no visit"
        );
        assert_eq!(
            ui.pages.selected_page().native.uri().as_deref(),
            Some(fixture.url("/page").as_str())
        );
        Ok(())
    };

    page_click(&ui, "handled")?;
    wait("handled URI recorded", || {
        recorded_uris(&opened) == vec!["canopytest://hello?from=page"]
    })?;
    assert_unchanged()?;
    println!("PASS clicking a handled external URI launches the OS handler and keeps the page.");

    page_click(&ui, "blank")?;
    wait("target=_blank handled URI recorded", || {
        recorded_uris(&opened) == vec!["canopytest://hello?from=page", "canopytest://blank"]
    })?;
    assert_unchanged()?;
    println!("PASS clicking a target=_blank external URI launches the OS handler.");

    page_click(&ui, "unhandled")?;
    wait("unhandled scheme error toast", || {
        error_toast_text(&ui).as_deref()
            == Some("No app is installed to open canopyunhandled: links.")
    })?;
    assert_unchanged()?;
    click_chrome(&ui, "#toast-close")?;
    wait("error toast dismissed", || error_toast_text(&ui).is_none())?;
    println!("PASS clicking an unhandled external scheme shows a clear error toast.");

    page_click(&ui, "file-link")?;
    pump(300);
    assert_unchanged()?;
    assert!(
        error_toast_text(&ui).is_none_or(|msg| msg == "This kind of link is not supported."),
        "file: link must not invoke an external handler"
    );
    if error_toast_text(&ui).is_some() {
        click_chrome(&ui, "#toast-close")?;
        wait("error toast dismissed", || error_toast_text(&ui).is_none())?;
    }

    page_click(&ui, "data-link")?;
    wait("data scheme refused toast", || {
        error_toast_text(&ui).as_deref() == Some("This kind of link is not supported.")
    })?;
    assert_unchanged()?;
    assert_eq!(
        recorded_uris(&opened),
        vec!["canopytest://hello?from=page", "canopytest://blank"]
    );
    println!("PASS clicking file: and data: links is refused and never invokes a handler.");

    let (x, y) = element_point(&ui, "bg-page")?;
    move_to(x, y)?;
    xdo(&["click", "2"])?;
    pump(600);
    assert_eq!(
        recorded_uris(&opened),
        vec!["canopytest://hello?from=page", "canopytest://blank"]
    );
    println!("PASS background pages never invoke an external handler.");

    ui.pages
        .selected_page()
        .navigate(web_url(&fixture.url("/auto"))?, NavigationTarget::Root)?;
    loaded(&ui, "/auto")?;
    pump(400);
    assert_eq!(
        recorded_uris(&opened),
        vec!["canopytest://hello?from=page", "canopytest://blank"]
    );
    println!("PASS non-gesture page scripts never invoke an external handler.");

    Ok(())
}

fn loaded(ui: &Ui, path: &str) -> Result<()> {
    wait(path, || {
        let view = &ui.pages.selected_page().native;
        view.uri().is_some_and(|uri| uri.ends_with(path)) && !view.is_loading()
    })
}

fn page_click(ui: &Ui, id: &str) -> Result<()> {
    let (x, y) = element_point(ui, id)?;
    click_at(x, y)
}

fn recorded_uris(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(ToOwned::to_owned)
        .collect()
}

struct Fixture {
    address: String,
    stop: Arc<AtomicBool>,
    server: Option<thread::JoinHandle<()>>,
}

impl Fixture {
    fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let address = format!("http://{}", listener.local_addr()?);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let server = thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let Ok(bytes) = http::request(&mut stream) else {
                            continue;
                        };
                        let text = String::from_utf8_lossy(&bytes);
                        let path = text
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let (status, body) = match path {
                            "/page" => ("200 OK", PAGE),
                            "/auto" => ("200 OK", AUTO_PAGE),
                            "/bg" => ("200 OK", BG_PAGE),
                            _ => ("404 Not Found", "not found"),
                        };
                        let response = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            address,
            stop,
            server: Some(server),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.address)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
    }
}
