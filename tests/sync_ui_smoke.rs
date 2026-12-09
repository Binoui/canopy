use std::{sync::Arc, time::Duration};

use anyhow::Result;
use canopy::{
    browser::Browser,
    pages::SyncConfig,
    secret::Secret,
    sync::{DeviceKind, DeviceLabel, FileSecret, Request, Start, State, Sync},
    ui::Ui,
};
use canopy_sync_server::{
    config::{Config, ConfigFile, ServerHashParams, SignupMode},
    crypto::ServerSecret,
    routes::AppState,
    store::Store,
};
use gtk::prelude::*;
use url::Url;

mod common;
use common::*;

struct TestServer {
    url: Url,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    handle: Option<std::thread::JoinHandle<()>>,
    _dir: tempfile::TempDir,
}

impl TestServer {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("server tempdir");
        let file = ConfigFile {
            signup: SignupMode::Open,
            ..Default::default()
        };
        let mut config = Config::from_parts(dir.path().to_path_buf(), file);
        config.server_hash = ServerHashParams {
            m_kib: 256,
            t: 1,
            p: 1,
        };
        let store = Store::open(&dir.path().join("sync.sqlite3")).expect("open server store");
        let secret =
            ServerSecret::load_or_create(&dir.path().join("server.secret")).expect("server secret");
        let state = AppState::new(config, store, secret).expect("app state");

        let (addr_tx, addr_rx) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("bind");
                let addr = listener.local_addr().expect("local addr");
                let _ = addr_tx.send(addr);
                let _ = canopy_sync_server::serve(listener, state, async {
                    let _ = stop_rx.await;
                })
                .await;
            });
        });

        let addr = addr_rx.recv().expect("server address");
        let url = Url::parse(&format!("http://{addr}")).expect("server url");
        Self {
            url,
            shutdown: Some(stop_tx),
            handle: Some(handle),
            _dir: dir,
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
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

fn open_sync_popover(ui: &Ui) -> Result<()> {
    click_chrome(ui, "#settings-button")?;
    wait("Sync menu row appears", || visible(ui, "#menu-sync"))?;
    click_chrome(ui, "#menu-sync")?;
    wait("Sync popover opens", || {
        chrome(ui, "canopy.state().popover").is_ok_and(|v| v == "sync")
    })
}

fn enroll_second_device(
    server: &Url,
    email: &str,
    password: &str,
) -> Result<(tempfile::TempDir, Browser, Sync)> {
    let dir = tempfile::tempdir()?;
    let mut browser = Browser::open(&dir.path().join("forest.sqlite3"))?;
    let sync = Sync::start(Start {
        device: DeviceLabel {
            name: "Second Laptop".into(),
            kind: DeviceKind::Desktop,
        },
        secrets: Box::new(FileSecret::for_data_dir(dir.path())),
        wake: Arc::new(|| {}),
        installation: Some(
            canopy::sync::Installation::from_id("second-device-test", dir.path()).unwrap(),
        ),
    });
    sync.request(Request::SignIn {
        server: server.clone(),
        email: email.into(),
        password: Secret::new(password.into()),
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        sync.pump(&mut browser);
        if matches!(sync.status().state, State::UpToDate { .. }) {
            return Ok((dir, browser, sync));
        }
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "Second device did not reach UpToDate: {:?}",
            sync.status()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn main() -> Result<()> {
    let _runtime = common::private_runtime()?;
    let directory = tempfile::tempdir()?;
    start(directory.path())?;

    let server = TestServer::start();
    let server_url = server.url.as_str().trim_end_matches('/').to_owned();

    let ui = Ui::new_with_sync(directory.path(), SyncConfig::for_tests())?;
    ui.window.show_all();
    ready(&ui)?;

    open_sync_popover(&ui)?;
    click_chrome(&ui, "#sync-mode-signup")?;
    wait("Sign up form shows invite input", || {
        visible(&ui, "#sync-invite")
    })?;
    set_input(&ui, "#sync-server", &server_url)?;
    set_input(&ui, "#sync-email", "alice@example.com")?;
    set_input(&ui, "#sync-password", "pass-one-123")?;
    click_chrome(&ui, "#sync-submit")?;

    wait(
        "Signed-in Sync view shows account, quota, and recovery status",
        || {
            visible(&ui, "#sync-account-email")
                && text(&ui, "#sync-account-email") == "alice@example.com"
                && visible(&ui, "#sync-quota")
                && text(&ui, "#sync-quota-text").contains(" / ")
                && text(&ui, "#sync-recovery-status") == "Not set"
                && text(&ui, "#sync-this-device-name") == "Canopy Test"
        },
    )?;
    println!("PASS signup shows quota meter and device list");

    let (_peer_dir, _peer_browser, _peer_sync) =
        enroll_second_device(&server.url, "alice@example.com", "pass-one-123")?;
    click_chrome(&ui, "#sync-now")?;
    wait("Second device appears in Devices list", || {
        visible(&ui, "[data-sync-remove]") && text(&ui, "#popover").contains("Second Laptop")
    })?;

    click_chrome(&ui, "#sync-device-rename-btn")?;
    wait("Inline device rename input appears", || {
        visible(&ui, "#sync-device-name-input")
    })?;
    key("Escape")?;
    wait(
        "Escape cancels inline rename without closing popover",
        || !visible(&ui, "#sync-device-name-input") && visible(&ui, "#sync-account-email"),
    )?;

    click_chrome(&ui, "#sync-device-rename-btn")?;
    wait("Inline device rename reopens", || {
        visible(&ui, "#sync-device-name-input")
    })?;
    set_input(&ui, "#sync-device-name-input", "Work Desktop")?;
    click_chrome(&ui, "#sync-device-rename-save")?;
    wait("Renamed device appears in Devices list", || {
        visible(&ui, "#sync-this-device-name")
            && text(&ui, "#sync-this-device-name") == "Work Desktop"
    })?;
    println!("PASS inline device rename persists and Escape cancels only inline edit");

    click_chrome(&ui, "[data-sync-remove]")?;
    wait("Remove confirmation appears", || {
        visible(&ui, "#sync-remove-confirm")
            && text(&ui, "#sync-remove-confirm").contains("Second Laptop")
    })?;
    click_chrome(&ui, "#sync-remove-confirm-btn")?;
    wait("Removed device leaves active devices list", || {
        !visible(&ui, "[data-sync-remove]") && !visible(&ui, "#sync-remove-confirm")
    })?;
    println!("PASS device removal confirmation removes peer device");

    click_chrome(&ui, "#sync-open-password")?;
    wait("Change password form opens", || {
        visible(&ui, "#sync-current-password")
    })?;
    set_input(&ui, "#sync-current-password", "pass-one-123")?;
    set_input(&ui, "#sync-new-password", "pass-two-456")?;
    set_input(&ui, "#sync-confirm-password", "mismatch")?;
    click_chrome(&ui, "#sync-password-submit")?;
    wait("Password mismatch validation error appears", || {
        visible(&ui, "#sync-error") && text(&ui, "#sync-error").contains("do not match")
    })?;
    set_input(&ui, "#sync-confirm-password", "pass-two-456")?;
    click_chrome(&ui, "#sync-password-submit")?;
    wait("Password changed notice appears", || {
        visible(&ui, "#sync-notice") && text(&ui, "#sync-notice").contains("Sync password changed")
    })?;
    click_chrome(&ui, "#sync-dismiss")?;
    wait("Password changed notice dismisses", || {
        !visible(&ui, "#sync-notice")
    })?;
    println!("PASS change password validates, succeeds, and dismisses notice");

    click_chrome(&ui, "#sync-open-recovery")?;
    wait("Recovery key generation form opens", || {
        visible(&ui, "#sync-recovery-password")
    })?;
    set_input(&ui, "#sync-recovery-password", "pass-two-456")?;
    click_chrome(&ui, "#sync-recovery-submit")?;
    wait("One-time recovery key card appears", || {
        visible(&ui, "#sync-recovery-card")
            && visible(&ui, "#sync-recovery-key-value")
            && text(&ui, "#sync-recovery-warn").contains("will not be shown again")
            && text(&ui, "#sync-recovery-status") == "Saved"
    })?;
    let recovery_key = text(&ui, "#sync-recovery-key-value");
    anyhow::ensure!(
        recovery_key.len() == 39 && recovery_key.contains('-'),
        "Unexpected recovery key format: {recovery_key:?}"
    );

    click_chrome(&ui, "#sync-copy-recovery-key")?;
    wait("Copy recovery key updates button and toast", || {
        text(&ui, "#sync-copy-recovery-key") == "Copied"
            && toast_text(&ui).is_some_and(|t| t == "Recovery key copied")
    })?;
    assert!(ui.clipboard().is_owned());
    let cb = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
    assert_eq!(
        cb.wait_for_text().as_deref(),
        Some(recovery_key.as_str()),
        "SecretClipboard must serve the recovery key"
    );

    click_chrome(&ui, "#sync-dismiss")?;
    wait(
        "Dismissing recovery key card clears the one-time secret",
        || !visible(&ui, "#sync-recovery-card"),
    )?;
    println!("PASS recovery key generation, secret clipboard copy, and dismissal");

    click_chrome(&ui, "#sync-signout")?;
    wait("Signed out form returns", || {
        visible(&ui, "#sync-open-recover")
    })?;
    click_chrome(&ui, "#sync-open-recover")?;
    wait("Account recovery form opens", || {
        visible(&ui, "#sync-recover-key")
    })?;
    set_input(&ui, "#sync-recover-server", &server_url)?;
    set_input(&ui, "#sync-recover-email", "alice@example.com")?;
    set_input(&ui, "#sync-recover-key", &recovery_key)?;
    set_input(&ui, "#sync-recover-new-password", "pass-three-789")?;
    set_input(&ui, "#sync-recover-confirm-password", "pass-three-789")?;
    click_chrome(&ui, "#sync-recover-submit")?;
    wait("Recovered account signs back in", || {
        visible(&ui, "#sync-account-email")
            && text(&ui, "#sync-account-email") == "alice@example.com"
            && text(&ui, "#sync-account-status").contains("Up to date")
    })?;
    println!("PASS account recovery with recovery key restores signed-in session");

    ui.clipboard().clear_if_owned();
    Ok(())
}
