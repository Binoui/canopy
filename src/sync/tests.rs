use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use canopy_sync_server::config::{Config, ConfigFile, ServerHashParams, SignupMode};
use canopy_sync_server::crypto::ServerSecret;
use canopy_sync_server::routes::AppState;
use canopy_sync_server::store::Store;
use url::Url;

use crate::browser::{
    Browser, Move, Navigation, NavigationTarget, Place, Slot, SourceContext, TreeId, Visibility,
    VisitId,
};
use crate::forest::ForestProjection;
use crate::secret::Secret;

use super::worker::Timings;
use super::{
    DeviceKind, DeviceLabel, FileSecret, Notice, PasswordReason, Request, Start, State, Sync,
};

fn fast_timings() -> Timings {
    Timings {
        debounce: Duration::from_millis(40),
        periodic_wake: Duration::from_secs(60),
        poll_wait_secs: 2,
        initial_backoff: Duration::from_millis(100),
        max_backoff: Duration::from_secs(2),
        sign_out_flush: Duration::from_secs(1),
    }
}

struct TestServer {
    url: Url,
    store: Store,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    handle: Option<std::thread::JoinHandle<()>>,
    _dir: tempfile::TempDir,
}

impl TestServer {
    fn start(signup: SignupMode) -> Self {
        Self::start_in(
            tempfile::tempdir().expect("server tempdir"),
            signup,
            None,
            |_| {},
        )
    }

    /// Stops the server and starts it again on the same address with the same data.
    fn restart(mut self, signup: SignupMode) -> Self {
        let addr = self.addr();
        self.stop();
        let dir = std::mem::replace(&mut self._dir, tempfile::tempdir().unwrap());
        Self::start_in(dir, signup, Some(addr), |_| {})
    }

    fn addr(&self) -> std::net::SocketAddr {
        format!(
            "{}:{}",
            self.url.host_str().unwrap(),
            self.url.port().unwrap()
        )
        .parse()
        .unwrap()
    }

    fn stop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }

    fn start_in(
        dir: tempfile::TempDir,
        signup: SignupMode,
        addr: Option<std::net::SocketAddr>,
        configure: impl FnOnce(&mut AppState),
    ) -> Self {
        let file = ConfigFile {
            signup,
            ..Default::default()
        };
        let mut config = Config::from_parts(dir.path().to_path_buf(), file);
        // Fast server-side auth_key hashing for test speed; client Argon2id still runs at full params.
        config.server_hash = ServerHashParams {
            m_kib: 256,
            t: 1,
            p: 1,
        };

        let store = Store::open(&dir.path().join("sync.sqlite3")).expect("open server store");
        let secret =
            ServerSecret::load_or_create(&dir.path().join("server.secret")).expect("server secret");
        let mut state = AppState::new(config, store.clone(), secret).expect("app state");
        configure(&mut state);

        let (addr_tx, addr_rx) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();

        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::bind(
                    addr.unwrap_or_else(|| "127.0.0.1:0".parse().unwrap()),
                )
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
            store,
            shutdown: Some(stop_tx),
            handle: Some(handle),
            _dir: dir,
        }
    }

    fn create_invite(&self) -> String {
        self.store
            .create_invites(1)
            .expect("invite")
            .into_iter()
            .next()
            .unwrap()
    }

    fn stream_head(&self, device: super::DeviceId) -> u64 {
        let accounts = self.store.list_accounts().expect("list accounts");
        assert_eq!(accounts.len(), 1);
        let conn = rusqlite::Connection::open(self._dir.path().join("sync.sqlite3")).unwrap();
        let head: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) FROM items WHERE device_id = ?1",
                [device.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        head as u64
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Profile {
    browser: Browser,
    sync: Sync,
    woken: Arc<AtomicBool>,
    nav: Navigation,
    notices: Vec<Notice>,
}

/// This test machine's installation for `dir`.
fn here(dir: &std::path::Path) -> Option<super::Installation> {
    Some(super::Installation::on_machine("test-machine", dir))
}

impl Profile {
    fn open(dir: PathBuf, name: &str) -> Self {
        let secrets = Box::new(FileSecret::for_data_dir(&dir));
        Self::open_with(&dir, name, secrets, here(&dir))
    }

    fn open_with(
        dir: &std::path::Path,
        name: &str,
        secrets: Box<dyn super::SecretStore>,
        installation: Option<super::Installation>,
    ) -> Self {
        std::fs::create_dir_all(dir).unwrap();
        let browser = Browser::open(&dir.join("forest.sqlite3")).expect("open browser");
        let woken = Arc::new(AtomicBool::new(false));
        let w = Arc::clone(&woken);
        let sync = Sync::start_with_timings(
            Start {
                device: DeviceLabel {
                    name: name.to_owned(),
                    kind: DeviceKind::Desktop,
                },
                secrets,
                wake: Arc::new(move || {
                    w.store(true, Ordering::SeqCst);
                }),
                installation,
            },
            fast_timings(),
        );
        Self {
            browser,
            sync,
            woken,
            nav: Navigation::default(),
            notices: Vec::new(),
        }
    }

    fn pump_once(&mut self) -> bool {
        self.woken.store(false, Ordering::SeqCst);
        let p = self.sync.pump(&mut self.browser);
        if let Some(status) = &p.status {
            if let Some(notice) = &status.notice {
                self.notices.push(notice.clone());
            }
        }
        p.applied.is_some() || p.status.is_some()
    }

    fn forest(&self) -> ForestProjection {
        ForestProjection::from_snapshot(
            self.browser.snapshot().unwrap(),
            self.browser.tree_states().unwrap(),
        )
        .unwrap()
    }

    fn commit_root(&mut self, url: &str, title: &str) -> VisitId {
        let u = Url::parse(url).unwrap();
        self.browser
            .navigate(&mut self.nav, u.clone(), NavigationTarget::Root)
            .unwrap();
        let ticket = self.nav.pending_ticket().unwrap();
        self.nav.started(ticket);
        assert!(self
            .browser
            .commit_load(&mut self.nav, ticket, u, Visibility::Selected)
            .unwrap());
        let id = self.nav.current.as_ref().unwrap().visit;
        self.browser.rename_tree(TreeId(id), title).unwrap();
        self.sync.poke();
        id
    }

    fn queue_child(&mut self, parent: VisitId, url: &str, label: &str) -> VisitId {
        let u = Url::parse(url).unwrap();
        let parent_url = self.browser.visit(parent).unwrap().url;
        let child = self
            .browser
            .queue_link(
                parent,
                u,
                SourceContext {
                    page_url: parent_url,
                    citation_url: None,
                    link_text: label.to_owned(),
                    excerpt: String::new(),
                },
            )
            .unwrap();
        self.sync.poke();
        child
    }

    fn open_queued_page(&mut self, visit: VisitId) {
        let u = self.browser.restore(&mut self.nav, visit).unwrap();
        let ticket = self.nav.pending_ticket().unwrap();
        self.nav.started(ticket);
        assert!(self
            .browser
            .commit_load(&mut self.nav, ticket, u, Visibility::Selected)
            .unwrap());
        self.sync.poke();
    }
}

fn wait_until(
    profiles: &mut [&mut Profile],
    timeout: Duration,
    mut pred: impl FnMut(&[&Profile]) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        for p in profiles.iter_mut() {
            p.pump_once();
        }
        let refs: Vec<&Profile> = profiles.iter().map(|p| &**p).collect();
        if pred(&refs) {
            return;
        }
        if Instant::now() >= deadline {
            let states: Vec<_> = profiles
                .iter()
                .map(|p| format!("{:?}", p.sync.status().state))
                .collect();
            panic!("Timed out waiting for sync condition; states = {states:?}");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn two_profiles_sync_and_binding_cases() {
    let server = TestServer::start(SignupMode::Invite);
    let invite = server.create_invite();
    let root = tempfile::tempdir().unwrap();

    let dir_a = root.path().join("profile-a");
    let dir_b = root.path().join("profile-b");
    let mut a = Profile::open(dir_a.clone(), "Profile A");
    let mut b = Profile::open(dir_b.clone(), "Profile B");

    // Sign up on A (with invite code) and wait until up to date.
    a.sync.request(Request::SignUp {
        server: server.url.clone(),
        email: "alice@example.com".to_owned(),
        password: Secret::new("correct-horse-battery-staple".to_owned()),
        invite: Some(invite),
    });
    wait_until(&mut [&mut a], Duration::from_secs(15), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });

    // A opens a tab with a waiting child, plus a saved tree, plus a tree to delete later.
    let tab_a = a.commit_root("https://rust-lang.example/async", "Rust Async");
    let waiting = a.queue_child(tab_a, "https://rust-lang.example/futures", "Futures");
    let saved_root = a.commit_root("https://bonsai.example/repot", "Bonsai");
    a.browser
        .place_tree(TreeId(saved_root), Move::Shelf(Slot::End))
        .unwrap();
    let doom_root = a.commit_root("https://temp.example/delete-me", "Temporary");
    a.sync.poke();

    // Sign in on B.
    b.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "alice@example.com".to_owned(),
        password: Secret::new("correct-horse-battery-staple".to_owned()),
    });

    let dev_a = a.browser.ledger_device_id().unwrap();
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
        let fb = ps[1].forest();
        fb.tree(TreeId(tab_a))
            .is_some_and(|t| t.place == Place::Elsewhere { device: dev_a } && t.dot_count == 1)
            && fb.tree(TreeId(saved_root)).is_some()
            && fb.tree(TreeId(doom_root)).is_some()
            && ps[1]
                .browser
                .sync_devices()
                .unwrap()
                .iter()
                .any(|d| d.id == dev_a && d.name == "Profile A")
    });

    // B reads A's waiting page without moving the tree -> A's dot clears, tree stays on A.
    b.open_queued_page(waiting);
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(10), |ps| {
        let fa = ps[0].forest();
        let fb = ps[1].forest();
        fa.tree(TreeId(tab_a))
            .is_some_and(|t| t.place.is_tab() && t.dot_count == 0)
            && fb
                .tree(TreeId(tab_a))
                .is_some_and(|t| t.place == Place::Elsewhere { device: dev_a } && t.dot_count == 0)
    });

    // B presses Continue here -> moves to B's tabs and A shows it in "On B".
    let dev_b = b.browser.ledger_device_id().unwrap();
    b.browser.place_tree(TreeId(tab_a), Move::Continue).unwrap();
    b.sync.poke();
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(10), |ps| {
        let fa = ps[0].forest();
        let fb = ps[1].forest();
        fb.tree(TreeId(tab_a)).is_some_and(|t| t.place.is_tab())
            && fa
                .tree(TreeId(tab_a))
                .is_some_and(|t| t.place == Place::Elsewhere { device: dev_b })
    });

    // B opens the saved tree -> tab on B, stays on A's shelf marked "open on B".
    b.browser
        .place_tree(TreeId(saved_root), Move::Open)
        .unwrap();
    b.sync.poke();
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(10), |ps| {
        let fa = ps[0].forest();
        let fb = ps[1].forest();
        fb.tree(TreeId(saved_root))
            .is_some_and(|t| t.place.is_tab())
            && fa.tree(TreeId(saved_root)).is_some_and(|t| {
                matches!(
                    t.place,
                    Place::Shelf {
                        open_on: Some(d),
                        ..
                    } if d == dev_b
                )
            })
    });

    // A deletes doom_root -> removed on B.
    assert!(a.browser.delete_branch(doom_root).unwrap().is_some());
    a.sync.poke();
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(10), |ps| {
        ps[1].forest().tree(TreeId(doom_root)).is_none()
    });

    // ---- Installation binding 1: copy A's data dir to profile C ----
    // First give A a local tab and let it sync cleanly.
    let a_owned_tab = a.commit_root("https://stay-on-a.example/", "Stay on A");
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(10), |ps| {
        ps[1].forest().tree(TreeId(a_owned_tab)).is_some()
            && ps[0]
                .browser
                .ledger_pending_count(&super::Pass::for_test())
                .unwrap()
                == 0
    });

    let a_head_before_c = server.stream_head(dev_a);
    let dir_c = root.path().join("profile-c");
    std::fs::create_dir_all(&dir_c).unwrap();
    for entry in std::fs::read_dir(&dir_a).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), dir_c.join(entry.file_name())).unwrap();
        }
    }

    let mut c = Profile::open(dir_c.clone(), "Profile C");
    wait_until(&mut [&mut c], Duration::from_secs(5), |ps| {
        matches!(
            ps[0].sync.status().state,
            State::NeedsPassword {
                reason: PasswordReason::CopiedProfile
            }
        )
    });

    c.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "alice@example.com".to_owned(),
        password: Secret::new("correct-horse-battery-staple".to_owned()),
    });
    wait_until(
        &mut [&mut a, &mut b, &mut c],
        Duration::from_secs(15),
        |ps| {
            matches!(ps[2].sync.status().state, State::UpToDate { .. })
                && ps[2].browser.ledger_device_id().unwrap() != dev_a
                && ps[2]
                    .forest()
                    .tree(TreeId(a_owned_tab))
                    .is_some_and(|t| t.place == Place::Elsewhere { device: dev_a })
        },
    );
    let dev_c = c.browser.ledger_device_id().unwrap();
    assert_ne!(dev_c, dev_a);
    assert!(
        c.notices
            .iter()
            .any(|n| *n == Notice::NewDevice { previous: dev_a }),
        "C should report Notice::NewDevice"
    );
    assert_eq!(
        server.stream_head(dev_a),
        a_head_before_c,
        "A's stream on the server must stay untouched by C"
    );

    // ---- Installation binding 2: restore A's database from a backup ----
    // Back up A's forest.sqlite3 safely via SQLite VACUUM INTO before A makes one more batch.
    let backup_path = root.path().join("a-backup.sqlite3");
    {
        let conn = rusqlite::Connection::open(dir_a.join("forest.sqlite3")).unwrap();
        conn.execute("VACUUM INTO ?1", [backup_path.to_str().unwrap()])
            .expect("backup A's forest");
    }

    let lost_root = a.commit_root("https://lost-batch.example/recovered", "Lost Batch");
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(10), |ps| {
        ps[1].forest().tree(TreeId(lost_root)).is_some()
            && ps[0]
                .browser
                .ledger_pending_count(&super::Pass::for_test())
                .unwrap()
                == 0
    });
    assert!(server.stream_head(dev_a) > a_head_before_c);

    // Stop A, restore the older backup into A's data dir (keeping A's vault), restart A.
    drop(a);
    let _ = std::fs::remove_file(dir_a.join("forest.sqlite3-wal"));
    let _ = std::fs::remove_file(dir_a.join("forest.sqlite3-shm"));
    std::fs::copy(&backup_path, dir_a.join("forest.sqlite3")).unwrap();

    let mut a_restored = Profile::open(dir_a.clone(), "Profile A");
    wait_until(
        &mut [&mut a_restored, &mut b, &mut c],
        Duration::from_secs(15),
        |ps| {
            let new_id = ps[0].browser.ledger_device_id().unwrap();
            let fa = ps[0].forest();
            new_id != dev_a
                && fa
                    .tree(TreeId(a_owned_tab))
                    .is_some_and(|t| t.place.is_tab())
                && fa.tree(TreeId(lost_root)).is_some()
        },
    );
    wait_until(
        &mut [&mut a_restored, &mut b, &mut c],
        Duration::from_secs(10),
        |ps| {
            ps[0]
                .forest()
                .tree(TreeId(lost_root))
                .is_some_and(|t| t.place.is_tab())
        },
    );
    assert!(
        a_restored
            .notices
            .iter()
            .any(|n| *n == Notice::NewDevice { previous: dev_a }),
        "Restored A should report Notice::NewDevice"
    );

    // ---- Device removal (401 -> State::Removed) and SignOut ----
    a_restored.sync.request(Request::RemoveDevice(dev_b));
    wait_until(
        &mut [&mut a_restored, &mut b],
        Duration::from_secs(10),
        |ps| ps[1].sync.status().state == State::Removed,
    );
    assert!(
        b.forest().tree(TreeId(tab_a)).is_some(),
        "Removed device keeps its local forest"
    );

    a_restored.sync.request(Request::SignOut);
    wait_until(&mut [&mut a_restored], Duration::from_secs(10), |ps| {
        ps[0].sync.status().state == State::Off
    });
    assert!(a_restored.notices.contains(&Notice::SignedOut));
    assert!(
        a_restored.forest().tree(TreeId(a_owned_tab)).is_some(),
        "Sign-out keeps local forest and tabs"
    );

    // Signing back in after sign-out enrolls a new device and keeps its tabs.
    let before_relogin = a_restored.browser.ledger_device_id().unwrap();
    a_restored.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "alice@example.com".to_owned(),
        password: Secret::new("correct-horse-battery-staple".to_owned()),
    });
    wait_until(&mut [&mut a_restored], Duration::from_secs(15), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
            && ps[0].browser.ledger_device_id().unwrap() != before_relogin
    });
    assert!(
        a_restored
            .forest()
            .tree(TreeId(a_owned_tab))
            .is_some_and(|t| t.place.is_tab()),
        "Re-signing in after sign-out must keep tabs"
    );
}

#[test]
fn unreachable_server_reports_offline_and_keeps_pending_rows() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir_a = root.path().join("offline-a");
    let mut a = Profile::open(dir_a.clone(), "Offline A");

    a.sync.request(Request::SignUp {
        server: server.url.clone(),
        email: "offline@example.com".to_owned(),
        password: Secret::new("offline-passphrase-123".to_owned()),
        invite: None,
    });
    wait_until(&mut [&mut a], Duration::from_secs(15), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });

    // Shut down the server and write a local tab while offline.
    drop(server);
    let tab = a.commit_root("https://offline.example/", "Offline Tab");
    wait_until(
        &mut [&mut a],
        Duration::from_secs(10),
        |ps| matches!(ps[0].sync.status().state, State::Offline { pending, .. } if pending > 0),
    );
    assert!(a.forest().tree(TreeId(tab)).is_some());
}

fn review_sign_up(p: &mut Profile, server: &TestServer, email: &str) {
    p.sync.request(Request::SignUp {
        server: server.url.clone(),
        email: email.to_owned(),
        password: Secret::new("review-passphrase-2026".to_owned()),
        invite: None,
    });
    wait_until(&mut [p], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
}

fn pump_for(p: &mut Profile, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end {
        p.pump_once();
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// A 507 on upload must not turn into an immediate resend loop.
#[test]
fn review_upload_507_is_not_a_busy_loop() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("q"), "Quota A");
    review_sign_up(&mut a, &server, "quota@example.com");
    server.store.set_quota("quota@example.com", 1).unwrap();
    a.commit_root("https://quota.example/a", "Quota page");
    // Let the debounce fire and the first 507 come back.
    pump_for(&mut a, Duration::from_millis(500));
    eprintln!("REVIEW 507 state: {:?}", a.sync.status().state);
    let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let start = Instant::now();
    let mut pumps = 0usize;
    while start.elapsed() < Duration::from_secs(3) {
        if a.woken.swap(false, Ordering::SeqCst) {
            wakes.fetch_add(1, Ordering::SeqCst);
            a.sync.pump(&mut a.browser);
            pumps += 1;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let n = wakes.load(Ordering::SeqCst);
    eprintln!(
        "REVIEW 507 wakes in 3 s: {n} (pumps {pumps}) state {:?}",
        a.sync.status().state
    );
    assert!(n < 20, "{n} wakes in 3 s after a 507");
    assert!(
        matches!(&a.sync.status().state, State::Failed { message } if message.contains("quota")),
        "the status says why sync stopped"
    );
    server
        .store
        .set_quota("quota@example.com", 1 << 30)
        .unwrap();
    a.sync.request(Request::SyncNow);
    wait_until(&mut [&mut a], Duration::from_secs(10), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
            && ps[0]
                .browser
                .ledger_pending_count(&super::Pass::for_test())
                .unwrap()
                == 0
    });
}

/// Forwards connections to a server and counts the responses whose status line starts with
/// `status_line`, as the client receives them.
struct CountingProxy {
    url: Url,
    seen: Arc<std::sync::atomic::AtomicUsize>,
    stop: Arc<AtomicBool>,
    accept: Option<std::thread::JoinHandle<()>>,
}

impl CountingProxy {
    fn start(target: std::net::SocketAddr, status_line: &'static [u8]) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (seen_bg, stop_bg) = (Arc::clone(&seen), Arc::clone(&stop));
        let accept = std::thread::spawn(move || {
            while !stop_bg.load(Ordering::SeqCst) {
                let Ok((client, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                client.set_nonblocking(false).unwrap();
                let Ok(upstream) = std::net::TcpStream::connect(target) else {
                    continue;
                };
                let (mut c_in, mut u_out) =
                    (client.try_clone().unwrap(), upstream.try_clone().unwrap());
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut c_in, &mut u_out);
                    let _ = u_out.shutdown(std::net::Shutdown::Write);
                });
                let (mut u_in, mut c_out) = (upstream, client);
                let seen = Arc::clone(&seen_bg);
                std::thread::spawn(move || {
                    use std::io::{Read, Write};
                    let mut tail: Vec<u8> = Vec::new();
                    let mut buf = [0u8; 8192];
                    while let Ok(n @ 1..) = u_in.read(&mut buf) {
                        tail.extend_from_slice(&buf[..n]);
                        let hits = tail
                            .windows(status_line.len())
                            .filter(|w| *w == status_line)
                            .count();
                        seen.fetch_add(hits, Ordering::SeqCst);
                        let keep = tail.len().min(status_line.len() - 1);
                        tail.drain(..tail.len() - keep);
                        if c_out.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = c_out.shutdown(std::net::Shutdown::Write);
                });
            }
        });
        Self {
            url,
            seen,
            stop,
            accept: Some(accept),
        }
    }

    fn seen(&self) -> usize {
        self.seen.load(Ordering::SeqCst)
    }
}

impl Drop for CountingProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

/// A 412 (the server's head is behind what this device acked) pulls, then retries with backoff:
/// more than once, and not in a loop.
#[test]
fn upload_412_retries_with_backoff() {
    let server = TestServer::start(SignupMode::Open);
    let proxy = CountingProxy::start(server.addr(), b"HTTP/1.1 412");
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("gap"), "Gap A");
    a.sync.request(Request::SignUp {
        server: proxy.url.clone(),
        email: "gap@example.com".to_owned(),
        password: Secret::new("review-passphrase-2026".to_owned()),
        invite: None,
    });
    wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    let dev = a.browser.ledger_device_id().unwrap();
    rusqlite::Connection::open(server._dir.path().join("sync.sqlite3"))
        .unwrap()
        .execute("DELETE FROM items WHERE device_id = ?1", [dev.to_string()])
        .unwrap();
    a.commit_root("https://gap.example/a", "Gap page");
    pump_for(&mut a, Duration::from_millis(500));
    let mut wakes = 0usize;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if a.woken.swap(false, Ordering::SeqCst) {
            wakes += 1;
            a.sync.pump(&mut a.browser);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let state = a.sync.status().state;
    let attempts = proxy.seen();
    eprintln!("412 responses in 3.5 s: {attempts}, wakes in 3 s: {wakes}, state {state:?}");
    assert!(wakes < 40, "{wakes} wakes in 3 s after a 412");
    assert!(
        (3..=12).contains(&attempts),
        "{attempts} attempts answered 412: retried with backoff"
    );
    assert!(matches!(&state, State::Failed { message } if message.contains("behind")));
}

/// An upload parked for quota keeps saying why while the connection drops: being offline does
/// not change what the person has to do.
#[test]
fn parked_upload_keeps_its_reason_offline() {
    let mut server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("parked"), "Parked");
    review_sign_up(&mut a, &server, "parked@example.com");
    server.store.set_quota("parked@example.com", 1).unwrap();
    a.commit_root("https://parked.example/", "Parked page");
    let quota =
        |state: &State| matches!(state, State::Failed { message } if message.contains("quota"));
    wait_until(&mut [&mut a], Duration::from_secs(8), |ps| {
        quota(&ps[0].sync.status().state)
    });
    server.stop();
    pump_for(&mut a, Duration::from_secs(4));
    let state = a.sync.status().state;
    eprintln!("Parked upload, server gone: {state:?}");
    assert!(quota(&state), "{state:?}");
}

/// Sign-out must leave the device in State::Off, now and after a restart.
#[test]
fn review_sign_out_stays_off() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("so");
    let mut a = Profile::open(dir.clone(), "Sign out A");
    review_sign_up(&mut a, &server, "so@example.com");
    let tab = a.commit_root("https://signed-out.example/", "Kept tab");
    a.sync.request(Request::SignOut);
    pump_for(&mut a, Duration::from_secs(3));
    let live = a.sync.status().state;
    drop(a);
    let mut again = Profile::open(dir, "Sign out A");
    pump_for(&mut again, Duration::from_secs(2));
    let restarted = again.sync.status().state;
    eprintln!("REVIEW sign-out: live={live:?} restarted={restarted:?}");
    assert_eq!((live, restarted), (State::Off, State::Off));
    assert!(
        again
            .forest()
            .tree(TreeId(tab))
            .is_some_and(|t| t.place.is_tab()),
        "a signed-out device keeps its tabs"
    );
}

/// A device removed elsewhere must keep showing State::Removed.
#[test]
fn review_removed_stays_removed() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("ra"), "Remover");
    let mut b = Profile::open(root.path().join("rb"), "Removed");
    review_sign_up(&mut a, &server, "rm@example.com");
    b.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "rm@example.com".to_owned(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut b], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    let dev_b = b.browser.ledger_device_id().unwrap();
    a.sync.request(Request::RemoveDevice(dev_b));
    let mut seen_removed = false;
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end {
        a.pump_once();
        b.pump_once();
        seen_removed |= b.sync.status().state == State::Removed;
        std::thread::sleep(Duration::from_millis(25));
    }
    let last = b.sync.status().state;
    eprintln!("REVIEW removed: seen_removed={seen_removed} final={last:?}");
    assert_eq!(last, State::Removed);
}

/// Sign-out flushes the pending batch first (accounts.md, "Sign out"): a page opened just before
/// signing out reaches the other devices.
#[test]
fn review_sign_out_flushes_pending() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("fl"), "Flush A");
    let mut b = Profile::open(root.path().join("fl-b"), "Flush B");
    review_sign_up(&mut a, &server, "flush@example.com");
    let last = a.commit_root("https://flush.example/last", "Last page");
    a.sync.request(Request::SignOut);
    wait_until(&mut [&mut a], Duration::from_secs(10), |ps| {
        ps[0].sync.status().state == State::Off
    });
    b.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "flush@example.com".to_owned(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut b], Duration::from_secs(20), |ps| {
        ps[0].forest().tree(TreeId(last)).is_some()
    });
    let seen = b.forest().tree(TreeId(last)).is_some();
    eprintln!("REVIEW flush: page opened before sign-out reached B = {seen}");
    assert!(seen);
}

/// A revoke that cannot reach the server is reported, keeps the account, and is retried.
#[test]
fn sign_out_retries_a_failed_revoke() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("rv");
    let mut a = Profile::open(dir.clone(), "Revoke A");
    review_sign_up(&mut a, &server, "revoke@example.com");
    let dev = a.browser.ledger_device_id().unwrap();
    let mut server = server;
    server.stop();
    a.sync.request(Request::SignOut);
    wait_until(
        &mut [&mut a],
        Duration::from_secs(10),
        |ps| matches!(&ps[0].sync.status().state, State::Failed { message } if message.contains("Could not sign out")),
    );
    let status = a.sync.status();
    assert!(
        status.account.is_some(),
        "the account stays shown until the server confirms"
    );
    assert!(
        a.browser
            .ledger_binding_state(&super::Pass::for_test())
            .unwrap()
            .enrolled,
        "the database stays bound until the server confirms"
    );
    let server = server.restart(SignupMode::Open);
    wait_until(&mut [&mut a], Duration::from_secs(10), |ps| {
        ps[0].sync.status().state == State::Off
    });
    assert!(a.notices.contains(&Notice::SignedOut));
    let retired: bool = rusqlite::Connection::open(server._dir.path().join("sync.sqlite3"))
        .unwrap()
        .query_row(
            "SELECT retired_at IS NOT NULL FROM devices WHERE id = ?1",
            [dev.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        retired,
        "the retried revoke retired the device on the server"
    );
}

struct NoKeyring;
impl super::SecretStore for NoKeyring {
    fn load(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, super::SecretError> {
        Err(super::SecretError::Unavailable("no keyring".into()))
    }
    fn save(&self, _: &[u8]) -> Result<(), super::SecretError> {
        Err(super::SecretError::Unavailable("no keyring".into()))
    }
    fn clear(&self) -> Result<(), super::SecretError> {
        Err(super::SecretError::Unavailable("no keyring".into()))
    }
}

/// Without a keyring, the next start asks for the password and Unlock resumes sync.
#[test]
fn review_keyring_unavailable_unlock() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("nk");
    let open = |dir: &std::path::Path| {
        Profile::open_with(dir, "No keyring", Box::new(NoKeyring), here(dir))
    };
    let mut a = open(&dir);
    review_sign_up(&mut a, &server, "nokeyring@example.com");
    let device = a.browser.ledger_device_id().unwrap();
    drop(a);
    let mut a = open(&dir);
    pump_for(&mut a, Duration::from_secs(2));
    let first = a.sync.status();
    a.sync.request(Request::Unlock {
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    let after = a.sync.status().state;
    eprintln!(
        "REVIEW no keyring: at start {:?} (account shown: {}), after Unlock {after:?}",
        first.state,
        first.account.is_some()
    );
    assert!(matches!(after, State::UpToDate { .. }));
    assert_eq!(
        a.sync.status().notice,
        None,
        "without a keyring the session is memory-only on purpose"
    );
    assert_eq!(
        first.state,
        State::NeedsPassword {
            reason: PasswordReason::KeyringUnavailable
        }
    );
    assert_eq!(
        first.account.map(|acct| (acct.email, acct.this_device)),
        Some(("nokeyring@example.com".to_owned(), device)),
        "the prompt names the account"
    );
    assert_eq!(
        a.browser.ledger_device_id().unwrap(),
        device,
        "Unlock resumes the same device"
    );
    let devices: i64 = rusqlite::Connection::open(server._dir.path().join("sync.sqlite3"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM devices", [], |r| r.get(0))
        .unwrap();
    assert_eq!(devices, 1, "no new device per launch");
}

/// Vault present but the database predates the first enrollment (a pre-sync backup restored,
/// or a crash between the vault save and ledger_bind). Sync must not sit at Working forever.
#[test]
fn review_vault_present_database_unenrolled() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("pre");
    let backup = root.path().join("pre-sync.sqlite3");
    let mut a = Profile::open(dir.clone(), "Pre A");
    a.commit_root("https://pre.example/before", "Before sync");
    {
        let conn = rusqlite::Connection::open(dir.join("forest.sqlite3")).unwrap();
        conn.execute("VACUUM INTO ?1", [backup.to_str().unwrap()])
            .unwrap();
    }
    review_sign_up(&mut a, &server, "pre@example.com");
    drop(a);
    let _ = std::fs::remove_file(dir.join("forest.sqlite3-wal"));
    let _ = std::fs::remove_file(dir.join("forest.sqlite3-shm"));
    std::fs::copy(&backup, dir.join("forest.sqlite3")).unwrap();
    let mut a = Profile::open(dir, "Pre A");
    a.commit_root("https://pre.example/after-restore", "After restore");
    pump_for(&mut a, Duration::from_secs(6));
    let pending = a
        .browser
        .ledger_pending_count(&super::Pass::for_test())
        .unwrap();
    let enrolled = a
        .browser
        .ledger_binding_state(&super::Pass::for_test())
        .unwrap()
        .enrolled;
    let st = a.sync.status();
    eprintln!(
        "REVIEW unenrolled db + vault: state {:?}, account shown {}, enrolled {enrolled}, pending {pending}",
        st.state,
        st.account.is_some()
    );
    assert!(pending == 0 || matches!(st.state, State::NeedsPassword { .. }));
}

/// The crash window between saving the vault and binding: nothing was uploaded under the
/// vault's id, so the database takes that id and no new device is enrolled.
#[test]
fn vault_with_empty_stream_binds_to_its_device() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("crash");
    let backup = root.path().join("before-bind.sqlite3");
    let mut a = Profile::open(dir.clone(), "Crash A");
    let tab = a.commit_root("https://crash.example/", "Before bind");
    rusqlite::Connection::open(dir.join("forest.sqlite3"))
        .unwrap()
        .execute("VACUUM INTO ?1", [backup.to_str().unwrap()])
        .unwrap();
    review_sign_up(&mut a, &server, "crash@example.com");
    let device = a.browser.ledger_device_id().unwrap();
    drop(a);
    rusqlite::Connection::open(server._dir.path().join("sync.sqlite3"))
        .unwrap()
        .execute(
            "DELETE FROM items WHERE device_id = ?1",
            [device.to_string()],
        )
        .unwrap();
    let _ = std::fs::remove_file(dir.join("forest.sqlite3-wal"));
    let _ = std::fs::remove_file(dir.join("forest.sqlite3-shm"));
    std::fs::copy(&backup, dir.join("forest.sqlite3")).unwrap();
    let mut a = Profile::open(dir, "Crash A");
    wait_until(&mut [&mut a], Duration::from_secs(10), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
            && ps[0]
                .browser
                .ledger_binding_state(&super::Pass::for_test())
                .unwrap()
                .enrolled
    });
    assert_eq!(a.browser.ledger_device_id().unwrap(), device);
    assert!(a
        .forest()
        .tree(TreeId(tab))
        .is_some_and(|t| t.place.is_tab()));
    let devices: i64 = rusqlite::Connection::open(server._dir.path().join("sync.sqlite3"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM devices", [], |r| r.get(0))
        .unwrap();
    assert_eq!(devices, 1);
}

/// An item that cannot be read pauses its own stream only; the account stays shown and the
/// other streams keep arriving.
#[test]
fn unreadable_item_pauses_only_its_stream() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("pa"), "Pause A");
    let mut b = Profile::open(root.path().join("pb"), "Pause B");
    review_sign_up(&mut a, &server, "pause@example.com");
    b.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "pause@example.com".to_owned(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut b], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    let bad = super::DeviceId(ulid::Ulid::new());
    {
        let conn = rusqlite::Connection::open(server._dir.path().join("sync.sqlite3")).unwrap();
        let account: String = conn
            .query_row("SELECT id FROM accounts", [], |r| r.get(0))
            .unwrap();
        conn.execute(
            "INSERT INTO devices(account_id, id, meta, created_at) VALUES (?1, ?2, x'', 0)",
            rusqlite::params![account, bad.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO items(account_id, device_id, seq, kind, epoch, body, digest, stored_at)
             VALUES (?1, ?2, 1, 'snapshot', 1, x'00010203', zeroblob(32), 0)",
            rusqlite::params![account, bad.to_string()],
        )
        .unwrap();
    }
    let from_b = b.commit_root("https://after-bad.example/", "After the bad item");
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
        ps[0].forest().tree(TreeId(from_b)).is_some()
            && matches!(&ps[0].sync.status().state, State::Failed { message } if message.contains("paused"))
    });
    let status = a.sync.status();
    eprintln!("paused stream: {:?}", status.state);
    assert!(status.account.is_some(), "the account stays shown");
}

/// After the account is wiped (reset without a recovery key), an installation still holding its
/// old token hears 410 and asks for the new password; it is not told it was removed (401).
#[test]
fn wiped_account_answers_old_token_with_410() {
    use canopy_sync_wire::{Credentials, KdfInfo, Reset, ResetBegin, ResetBegun};
    use data_encoding::BASE64URL_NOPAD;
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("wipe");
    let mut a = Profile::open(dir.clone(), "Wiped A");
    review_sign_up(&mut a, &server, "wipe@example.com");
    drop(a);
    let vault = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_string_lossy().starts_with("sync-vault-"))
        .unwrap()
        .path();
    let old_token = super::vault::VaultBlob::decode(&std::fs::read(vault).unwrap())
        .unwrap()
        .session_token
        .expose()
        .to_owned();

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let code = server.store.create_reset_code("wipe@example.com").unwrap();
    let begun: ResetBegun = agent
        .post(server.url.join("/v1/reset/begin").unwrap().as_str())
        .send_json(&ResetBegin {
            email: "wipe@example.com".to_owned(),
            code,
        })
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let reset = agent
        .post(server.url.join("/v1/reset").unwrap().as_str())
        .send_json(&Reset {
            reset_token: begun.reset_token,
            new: Credentials {
                kdf: KdfInfo {
                    alg: canopy_sync_wire::KDF_ALG_ARGON2ID.to_owned(),
                    m_kib: canopy_sync_wire::DEFAULT_KDF_M_KIB,
                    t: canopy_sync_wire::DEFAULT_KDF_T,
                    p: canopy_sync_wire::DEFAULT_KDF_P,
                    salt: BASE64URL_NOPAD.encode(&[3; 16]),
                },
                auth_key: BASE64URL_NOPAD.encode(&[5; 32]),
                wrapped_key: BASE64URL_NOPAD.encode(&[7; 73]),
            },
            device_id: super::DeviceId(ulid::Ulid::new()).to_string(),
        })
        .unwrap();
    assert_eq!(reset.status().as_u16(), 200, "the wipe went through");
    let old_session = agent
        .get(server.url.join("/v1/account").unwrap().as_str())
        .header("Authorization", &format!("Bearer {old_token}"))
        .call()
        .unwrap();
    assert_eq!(
        old_session.status().as_u16(),
        410,
        "the server answers the old token with 410"
    );

    let mut a = Profile::open(dir, "Wiped A");
    wait_until(&mut [&mut a], Duration::from_secs(10), |ps| {
        matches!(
            ps[0].sync.status().state,
            State::NeedsPassword { .. } | State::Removed
        )
    });
    let state = a.sync.status().state;
    eprintln!("after wipe: {state:?}");
    assert_eq!(
        state,
        State::NeedsPassword {
            reason: PasswordReason::AccountReset
        }
    );
}

/// A database copied to another machine at the same path, with no keyring on either side,
/// cannot pass for the original: it signs in as a new device and the original keeps its
/// session.
#[test]
fn copy_on_another_machine_without_keyring_enrolls_a_new_device() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("same-path");
    let mut a = Profile::open_with(&dir, "Original", Box::new(NoKeyring), here(&dir));
    review_sign_up(&mut a, &server, "copy@example.com");
    let original = a.browser.ledger_device_id().unwrap();
    let copy_dir = root.path().join("other-machine");
    std::fs::create_dir_all(&copy_dir).unwrap();
    rusqlite::Connection::open(dir.join("forest.sqlite3"))
        .unwrap()
        .execute(
            "VACUUM INTO ?1",
            [copy_dir.join("forest.sqlite3").to_str().unwrap()],
        )
        .unwrap();
    let elsewhere = super::Installation::on_machine("another-machine", &dir);
    let mut copy = Profile::open_with(&copy_dir, "Copy", Box::new(NoKeyring), Some(elsewhere));
    pump_for(&mut copy, Duration::from_secs(1));
    let prompt = copy.sync.status();
    copy.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "copy@example.com".to_owned(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut copy], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    let copied_as = copy.browser.ledger_device_id().unwrap();
    eprintln!(
        "copy on another machine: prompt {prompt:?}, enrolled as {copied_as} (original {original})"
    );
    assert_eq!(
        prompt.state,
        State::NeedsPassword {
            reason: PasswordReason::CopiedProfile
        }
    );
    assert_ne!(copied_as, original, "the copy enrolls a new device id");
    let page = a.commit_root("https://original.example/after-copy", "Original after copy");
    wait_until(&mut [&mut a], Duration::from_secs(10), |ps| {
        ps[0]
            .browser
            .ledger_pending_count(&super::Pass::for_test())
            .unwrap()
            == 0
    });
    assert!(
        matches!(a.sync.status().state, State::UpToDate { .. }),
        "the original's session stays valid: {:?}",
        a.sync.status().state
    );
    wait_until(&mut [&mut copy], Duration::from_secs(10), |ps| {
        ps[0].forest().tree(TreeId(page)).is_some()
    });
}

/// Signing out keeps a tree closed to History closed: the release ended the old id's claim, so
/// the provisional id does not claim it again.
#[test]
fn history_stays_closed_on_unbind() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Profile::open(dir.path().to_owned(), "History");
    let pass = super::Pass::for_test();
    p.browser
        .ledger_bind(&pass, "fixture", super::DeviceId(ulid::Ulid::new()))
        .unwrap();
    let tab = TreeId(p.commit_root("https://open.example/", "Open tree"));
    let tree = TreeId(p.commit_root("https://history.example/", "Closed tree"));
    p.browser.place_tree(tree, Move::History).unwrap();
    let before = p.forest().tree(tree).unwrap().place;
    p.browser
        .ledger_unbind(&pass, crate::browser::ledger::Disconnect::SignedOut)
        .unwrap();
    let after = p.forest().tree(tree).unwrap().place;
    eprintln!("Closed tree before unbind {before:?}, after {after:?}");
    assert_eq!(before, after);
    assert!(
        p.forest().tree(tab).unwrap().place.is_tab(),
        "tabs stay tabs"
    );
}

/// A backup restored after a tree was closed elsewhere in its own stream: the restore reads its
/// former stream through its head before it claims that id's trees, so the later release wins
/// and the tree stays in History.
#[test]
fn restore_keeps_a_tree_closed_after_the_backup() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("restore-history");
    let backup = root.path().join("enrolled.sqlite3");
    let mut a = Profile::open(dir.clone(), "Restore");
    review_sign_up(&mut a, &server, "restore-history@example.com");
    let kept = TreeId(a.commit_root("https://kept.example/", "Kept tab"));
    let closed = TreeId(a.commit_root("https://closed.example/", "Closed later"));
    let settled = |ps: &[&Profile]| {
        ps[0]
            .browser
            .ledger_pending_count(&super::Pass::for_test())
            .unwrap()
            == 0
            && matches!(ps[0].sync.status().state, State::UpToDate { .. })
    };
    wait_until(&mut [&mut a], Duration::from_secs(10), settled);
    rusqlite::Connection::open(dir.join("forest.sqlite3"))
        .unwrap()
        .execute("VACUUM INTO ?1", [backup.to_str().unwrap()])
        .unwrap();
    a.browser.place_tree(closed, Move::History).unwrap();
    a.sync.poke();
    wait_until(&mut [&mut a], Duration::from_secs(10), settled);
    drop(a);
    let _ = std::fs::remove_file(dir.join("forest.sqlite3-wal"));
    let _ = std::fs::remove_file(dir.join("forest.sqlite3-shm"));
    std::fs::copy(&backup, dir.join("forest.sqlite3")).unwrap();
    let mut a = Profile::open(dir, "Restore");
    wait_until(&mut [&mut a], Duration::from_secs(15), |ps| {
        ps[0]
            .notices
            .iter()
            .any(|n| matches!(n, Notice::NewDevice { .. }))
            && settled(ps)
    });
    pump_for(&mut a, Duration::from_secs(1));
    let place = a.forest().tree(closed).unwrap().place;
    eprintln!("Tree closed after the backup, after restore: {place:?}");
    assert!(
        !place.is_tab(),
        "the release after the backup holds: {place:?}"
    );
    assert!(
        a.forest().tree(kept).unwrap().place.is_tab(),
        "tabs stay tabs"
    );
}

fn retired_on_server(server: &TestServer, device: super::DeviceId) -> bool {
    rusqlite::Connection::open(server._dir.path().join("sync.sqlite3"))
        .unwrap()
        .query_row(
            "SELECT retired_at IS NOT NULL FROM devices WHERE id = ?1",
            [device.to_string()],
            |r| r.get(0),
        )
        .unwrap()
}

/// A device removed elsewhere still says Removed after a restart, until the person signs in.
#[test]
fn removed_survives_restart() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("ra"), "Remover");
    let mut b = Profile::open(root.path().join("rb"), "Removed");
    review_sign_up(&mut a, &server, "rm-restart@example.com");
    b.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "rm-restart@example.com".to_owned(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut b], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    let dev_b = b.browser.ledger_device_id().unwrap();
    a.sync.request(Request::RemoveDevice(dev_b));
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(10), |ps| {
        ps[1].sync.status().state == State::Removed
    });
    drop(b);
    let mut b = Profile::open(root.path().join("rb"), "Removed");
    pump_for(&mut b, Duration::from_secs(2));
    let restarted = b.sync.status().state;
    eprintln!("Removed device after restart: {restarted:?}");
    assert_eq!(restarted, State::Removed);
    b.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "rm-restart@example.com".to_owned(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut b], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    drop(b);
    let mut b = Profile::open(root.path().join("rb"), "Removed");
    pump_for(&mut b, Duration::from_secs(1));
    assert_ne!(
        b.sync.status().state,
        State::Removed,
        "signing in again ends Removed"
    );
}

/// A sign-out whose revoke could not reach the server is finished at the next start, before
/// anything else syncs.
#[test]
fn pending_sign_out_survives_restart() {
    let mut server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("restart");
    let mut a = Profile::open(dir.clone(), "Offline");
    review_sign_up(&mut a, &server, "reopen@example.com");
    let device = a.browser.ledger_device_id().unwrap();
    server.stop();
    a.sync.request(Request::SignOut);
    wait_until(
        &mut [&mut a],
        Duration::from_secs(8),
        |ps| matches!(&ps[0].sync.status().state, State::Failed { message } if message.contains("Could not sign out")),
    );
    drop(a);
    let server = server.restart(SignupMode::Open);
    let mut a = Profile::open(dir, "Offline");
    pump_for(&mut a, Duration::from_secs(4));
    let state = a.sync.status().state;
    eprintln!("Restart after pending revoke: {state:?}");
    assert_eq!(state, State::Off);
    assert!(
        retired_on_server(&server, device),
        "the server was told at the next start"
    );
}

/// Sign out from the keyring-unavailable password prompt disconnects this device and says the
/// server is not told yet; the next sign-in tells it.
#[test]
fn sign_out_without_keyring_tells_the_server_at_next_sign_in() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("nk-out");
    let open = |dir: &std::path::Path| {
        Profile::open_with(dir, "No keyring", Box::new(NoKeyring), here(dir))
    };
    let mut a = open(&dir);
    review_sign_up(&mut a, &server, "nk-out@example.com");
    let device = a.browser.ledger_device_id().unwrap();
    drop(a);
    let mut a = open(&dir);
    wait_until(&mut [&mut a], Duration::from_secs(5), |ps| {
        ps[0].sync.status().state
            == State::NeedsPassword {
                reason: PasswordReason::KeyringUnavailable,
            }
    });
    a.sync.request(Request::SignOut);
    wait_until(&mut [&mut a], Duration::from_secs(5), |ps| {
        ps[0].sync.status().state == State::Off
    });
    let status = a.sync.status();
    eprintln!("Sign out from the password prompt: {status:?}");
    assert_eq!(status.notice, Some(Notice::SignedOutLocally));
    assert!(
        !retired_on_server(&server, device),
        "no server sign-out happened"
    );
    drop(a);
    let mut a = open(&dir);
    pump_for(&mut a, Duration::from_secs(1));
    assert_eq!(
        (a.sync.status().state, a.sync.status().notice),
        (State::Off, Some(Notice::SignedOutLocally)),
        "the pending sign-out is remembered"
    );
    a.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "nk-out@example.com".to_owned(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    pump_for(&mut a, Duration::from_millis(500));
    assert_ne!(a.browser.ledger_device_id().unwrap(), device);
    assert!(
        retired_on_server(&server, device),
        "the next sign-in told the server"
    );
}

/// A sign-out still waiting for the server when the keyring disappears: the next start
/// disconnects here rather than asking for the password, and the next sign-in tells the server.
#[test]
fn pending_sign_out_without_its_keyring_finishes_locally() {
    let mut server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("lost-keyring");
    let mut a = Profile::open(dir.clone(), "Lost keyring");
    review_sign_up(&mut a, &server, "lost-keyring@example.com");
    let device = a.browser.ledger_device_id().unwrap();
    server.stop();
    a.sync.request(Request::SignOut);
    wait_until(
        &mut [&mut a],
        Duration::from_secs(8),
        |ps| matches!(&ps[0].sync.status().state, State::Failed { message } if message.contains("Could not sign out")),
    );
    drop(a);
    let server = server.restart(SignupMode::Open);
    let mut a = Profile::open_with(&dir, "Lost keyring", Box::new(NoKeyring), here(&dir));
    pump_for(&mut a, Duration::from_secs(1));
    let status = a.sync.status();
    eprintln!("Pending sign-out, keyring gone: {status:?}");
    assert_eq!(
        (status.state, status.notice),
        (State::Off, Some(Notice::SignedOutLocally))
    );
    a.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: "lost-keyring@example.com".to_owned(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    pump_for(&mut a, Duration::from_millis(300));
    assert!(retired_on_server(&server, device));
    assert!(a
        .browser
        .ledger_revoke_pending(&super::Pass::for_test())
        .unwrap()
        .is_empty());
}

/// Restores a backup taken before the first sign-in over an enrolled profile whose vault and
/// stream remain, so the next start must move to a new device id.
fn restore_pre_sync_backup(server: &TestServer, root: &std::path::Path, email: &str) -> PathBuf {
    let dir = root.join("pre");
    let backup = root.join("pre.sqlite3");
    let mut a = Profile::open(dir.clone(), "Restore");
    a.commit_root("https://restore.example/", "Pre-enrollment");
    rusqlite::Connection::open(dir.join("forest.sqlite3"))
        .unwrap()
        .execute("VACUUM INTO ?1", [backup.to_str().unwrap()])
        .unwrap();
    review_sign_up(&mut a, server, email);
    drop(a);
    let _ = std::fs::remove_file(dir.join("forest.sqlite3-wal"));
    let _ = std::fs::remove_file(dir.join("forest.sqlite3-shm"));
    std::fs::copy(backup, dir.join("forest.sqlite3")).unwrap();
    dir
}

fn enrolled(p: &Profile) -> bool {
    p.browser
        .ledger_binding_state(&super::Pass::for_test())
        .unwrap()
        .enrolled
}

/// A rebind refused for quota recovers on Sync now once the quota allows it.
#[test]
fn rebind_recovers_when_quota_restored() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = restore_pre_sync_backup(&server, root.path(), "rebind@example.com");
    server.store.set_quota("rebind@example.com", 1).unwrap();
    let mut a = Profile::open(dir, "Restore");
    wait_until(
        &mut [&mut a],
        Duration::from_secs(8),
        |ps| matches!(&ps[0].sync.status().state, State::Failed { message } if message.contains("quota")),
    );
    server
        .store
        .set_quota("rebind@example.com", 1 << 30)
        .unwrap();
    a.sync.request(Request::SyncNow);
    pump_for(&mut a, Duration::from_secs(4));
    eprintln!(
        "Restored quota, Sync now: enrolled={}, state={:?}",
        enrolled(&a),
        a.sync.status().state
    );
    assert!(enrolled(&a));
}

/// A keyring that loads but refuses saves while `fail` is set, as `unavailable` or as a failure.
struct RefusingSave {
    file: FileSecret,
    fail: Arc<AtomicBool>,
    unavailable: bool,
}

impl super::SecretStore for RefusingSave {
    fn load(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, super::SecretError> {
        self.file.load()
    }
    fn save(&self, blob: &[u8]) -> Result<(), super::SecretError> {
        match (self.fail.load(Ordering::SeqCst), self.unavailable) {
            (false, _) => self.file.save(blob),
            (true, true) => Err(super::SecretError::Unavailable("keyring locked".into())),
            (true, false) => Err(super::SecretError::Failed("disk full".into())),
        }
    }
    fn clear(&self) -> Result<(), super::SecretError> {
        self.file.clear()
    }
}

/// After a rebind the keyring refuses the new credentials: the warning stays while sync goes
/// on, and leaves when a save succeeds or the person dismisses it.
fn rebind_save_refused(unavailable: bool) {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let email = format!("rebind-save-{unavailable}@example.com");
    let dir = restore_pre_sync_backup(&server, root.path(), &email);
    let fail = Arc::new(AtomicBool::new(true));
    let secrets = Box::new(RefusingSave {
        file: FileSecret::for_data_dir(&dir),
        fail: Arc::clone(&fail),
        unavailable,
    });
    let mut a = Profile::open_with(&dir, "Restore", secrets, here(&dir));
    wait_until(&mut [&mut a], Duration::from_secs(10), |ps| {
        enrolled(ps[0]) && matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    pump_for(&mut a, Duration::from_millis(500));
    let status = a.sync.status();
    eprintln!("Rebind save refused (unavailable={unavailable}): {status:?}");
    assert!(matches!(status.state, State::UpToDate { .. }));
    assert!(
        matches!(status.notice, Some(Notice::CredentialsNotSaved(_))),
        "the warning outlasts the session's later statuses"
    );
    if unavailable {
        fail.store(false, Ordering::SeqCst);
        a.sync.request(Request::SyncNow);
    } else {
        a.sync.request(Request::DismissNotice);
    }
    wait_until(&mut [&mut a], Duration::from_secs(5), |ps| {
        ps[0].sync.status().notice.is_none()
    });
}

#[test]
fn rebind_save_unavailable_warns_until_saved() {
    rebind_save_refused(true);
}

#[test]
fn rebind_save_failed_warns_until_dismissed() {
    rebind_save_refused(false);
}

mod login_sync_tests {
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use canopy_sync_wire::{Credentials, KdfInfo, Reset, ResetBegin, ResetBegun};
    use data_encoding::BASE64URL_NOPAD;

    use super::*;
    use crate::address::WebOrigin;
    use crate::browser::ledger::SealedId;
    use crate::logins::{Change, Login, Logins};
    use crate::secrets::{Purpose, SecretError, SecretStore};
    use crate::sync::keys::{self, AccountId, AccountKey, KdfParams};

    struct ToggleSecret {
        inner: FileSecret,
        locked: Arc<AtomicBool>,
    }

    impl SecretStore for ToggleSecret {
        fn load(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, SecretError> {
            if self.locked.load(Ordering::SeqCst) {
                return Err(SecretError::Unavailable("keyring locked".into()));
            }
            self.inner.load()
        }

        fn save(&self, value: &[u8]) -> Result<(), SecretError> {
            if self.locked.load(Ordering::SeqCst) {
                return Err(SecretError::Unavailable("keyring locked".into()));
            }
            self.inner.save(value)
        }

        fn clear(&self) -> Result<(), SecretError> {
            self.inner.clear()
        }
    }

    struct VaultProfile {
        profile: Profile,
        vault: Logins,
        logins_changes: usize,
    }

    impl VaultProfile {
        fn open(dir: PathBuf, name: &str) -> Self {
            let sync_secrets = Box::new(FileSecret::for_data_dir(&dir));
            let vault_secrets = Box::new(FileSecret::new(&dir, Purpose::Logins));
            Self::open_with(dir, name, sync_secrets, vault_secrets)
        }

        fn open_with(
            dir: PathBuf,
            name: &str,
            sync_secrets: Box<dyn SecretStore>,
            vault_secrets: Box<dyn SecretStore>,
        ) -> Self {
            let profile = Profile::open_with(&dir, name, sync_secrets, here(&dir));
            let vault = Logins::open_with(&dir, vault_secrets).expect("open vault");
            vault.set_wake(profile.sync.poker());
            Self {
                profile,
                vault,
                logins_changes: 0,
            }
        }

        fn pump_once(&mut self) -> bool {
            self.profile.woken.store(false, Ordering::SeqCst);
            let p = self
                .profile
                .sync
                .pump_with(&mut self.profile.browser, Some(&self.vault));
            if let Some(status) = &p.status {
                if let Some(notice) = &status.notice {
                    self.profile.notices.push(notice.clone());
                }
            }
            if p.logins_changed {
                self.logins_changes += 1;
            }
            p.applied.is_some() || p.status.is_some() || p.logins_changed
        }
    }

    fn origin(raw: &str) -> WebOrigin {
        WebOrigin::of(&Url::parse(raw).unwrap()).unwrap()
    }

    fn login(site: &str, username: &str, password: &str) -> Login {
        Login {
            origin: origin(site),
            username: username.to_owned(),
            password: Secret::new(password.to_owned()),
            last_used: 1_700_000_000_000,
        }
    }

    fn wait_vaults(
        profiles: &mut [&mut VaultProfile],
        timeout: Duration,
        cond: impl Fn(&[&mut VaultProfile]) -> bool,
    ) {
        let deadline = Instant::now() + timeout;
        loop {
            let mut progress = false;
            for p in profiles.iter_mut() {
                if p.pump_once() {
                    progress = true;
                }
            }
            if cond(profiles) {
                return;
            }
            if Instant::now() >= deadline {
                let states: Vec<_> = profiles
                    .iter()
                    .map(|p| p.profile.sync.status().state)
                    .collect();
                panic!("timed out waiting for login sync condition; states = {states:?}");
            }
            if !progress {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }

    fn pump_vaults_for(profiles: &mut [&mut VaultProfile], duration: Duration) {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            for p in profiles.iter_mut() {
                p.pump_once();
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    fn sign_up_vault(p: &mut VaultProfile, server: &TestServer, email: &str, password: &str) {
        p.profile.sync.request(Request::SignUp {
            server: server.url.clone(),
            email: email.to_owned(),
            password: Secret::new(password.to_owned()),
            invite: None,
        });
        wait_vaults(&mut [p], Duration::from_secs(20), |ps| {
            matches!(ps[0].profile.sync.status().state, State::UpToDate { .. })
                && ps[0]
                    .profile
                    .browser
                    .ledger_pending_count(&super::super::Pass::for_test())
                    .unwrap()
                    == 0
        });
    }

    fn sign_in_vault(p: &mut VaultProfile, server: &TestServer, email: &str, password: &str) {
        p.profile.sync.request(Request::SignIn {
            server: server.url.clone(),
            email: email.to_owned(),
            password: Secret::new(password.to_owned()),
        });
        wait_vaults(&mut [p], Duration::from_secs(20), |ps| {
            matches!(ps[0].profile.sync.status().state, State::UpToDate { .. })
        });
    }

    fn reset_account_on_server(server: &TestServer, email: &str, new_password: &str) -> u32 {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let code = server.store.create_reset_code(email).unwrap();
        let begun: ResetBegun = agent
            .post(server.url.join("/v1/reset/begin").unwrap().as_str())
            .send_json(&ResetBegin {
                email: email.to_owned(),
                code,
            })
            .unwrap()
            .body_mut()
            .read_json()
            .unwrap();
        let account_id: AccountId = begun.account_id.parse().unwrap();
        let kdf = KdfParams::generate().unwrap();
        let stretched = keys::stretch(new_password, &kdf).unwrap();
        let (auth_key, wrap_key) = stretched.split();
        let new_account_key = AccountKey::generate().unwrap();
        let wrapped = new_account_key
            .wrap(&wrap_key, account_id, begun.key_epoch)
            .unwrap();
        let reset = agent
            .post(server.url.join("/v1/reset").unwrap().as_str())
            .send_json(&Reset {
                reset_token: begun.reset_token,
                new: Credentials {
                    kdf: KdfInfo {
                        alg: canopy_sync_wire::KDF_ALG_ARGON2ID.to_owned(),
                        m_kib: kdf.m_kib,
                        t: kdf.t,
                        p: kdf.p,
                        salt: BASE64URL_NOPAD.encode(&kdf.salt),
                    },
                    auth_key: (*auth_key.to_base64url()).clone(),
                    wrapped_key: BASE64URL_NOPAD.encode(&wrapped.0),
                },
                device_id: super::super::DeviceId(ulid::Ulid::new()).to_string(),
            })
            .unwrap();
        assert_eq!(reset.status().as_u16(), 200);
        begun.key_epoch
    }

    fn read_stamps(dir: &Path) -> Vec<(String, String, i64, u32, String)> {
        let conn = rusqlite::Connection::open(dir.join("logins.sqlite3")).unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT origin, username, stamp_ms, stamp_n, stamp_dev
                 FROM items
                 WHERE kind='login' AND source='canopy' AND gone_ms IS NULL
                 ORDER BY origin, username",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
        !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn login_save_edit_delete_and_chrome_non_resurrection() {
        let server = TestServer::start(SignupMode::Open);
        let root = tempfile::tempdir().unwrap();
        let mut a = VaultProfile::open(root.path().join("a"), "Desktop A");
        let mut b = VaultProfile::open(root.path().join("b"), "Desktop B");

        sign_up_vault(&mut a, &server, "crud@example.com", "pass-crud-2026");
        sign_in_vault(&mut b, &server, "crud@example.com", "pass-crud-2026");

        a.vault
            .keep(login("https://example.test", "alice", "secret-v1"))
            .unwrap();

        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
            ps[1].vault.entries("").unwrap().len() == 1
        });
        assert!(b.logins_changes >= 1);
        let b_entry = &b.vault.entries("").unwrap()[0];
        assert_eq!(b_entry.origin, origin("https://example.test"));
        assert_eq!(b_entry.username, "alice");
        assert_eq!(b.vault.secret(b_entry.id).unwrap().expose(), "secret-v1");

        b.vault
            .change(
                b_entry.id,
                Change {
                    origin: Some(origin("https://renamed.test")),
                    username: Some("alice-renamed".into()),
                    password: Some(Secret::new("secret-v2".into())),
                },
            )
            .unwrap();

        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
            let entries = ps[0].vault.entries("").unwrap();
            entries.len() == 1
                && entries[0].origin == origin("https://renamed.test")
                && entries[0].username == "alice-renamed"
        });
        let a_entry = &a.vault.entries("").unwrap()[0];
        assert_eq!(a.vault.secret(a_entry.id).unwrap().expose(), "secret-v2");

        a.vault.delete(a_entry.id).unwrap();
        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
            ps[1].vault.entries("").unwrap().is_empty()
        });

        b.vault
            .upsert_imported(
                "chrome:Default",
                &[login("https://renamed.test", "alice-renamed", "old-chrome")],
            )
            .unwrap();
        assert!(
            b.vault.entries("").unwrap().is_empty(),
            "re-importing Chrome after synced delete must not resurrect the login"
        );
    }

    #[test]
    fn never_save_syncs_and_allow_save_re_enables() {
        let server = TestServer::start(SignupMode::Open);
        let root = tempfile::tempdir().unwrap();
        let mut a = VaultProfile::open(root.path().join("a"), "A");
        let mut b = VaultProfile::open(root.path().join("b"), "B");

        sign_up_vault(&mut a, &server, "never@example.com", "pass-never-2026");
        sign_in_vault(&mut b, &server, "never@example.com", "pass-never-2026");

        let bank = origin("https://bank.test");
        a.vault.never_save(&bank).unwrap();
        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
            !ps[1].vault.saves_allowed(&bank).unwrap()
        });

        b.vault.allow_save(&bank).unwrap();
        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
            ps[0].vault.saves_allowed(&bank).unwrap()
        });
    }

    #[test]
    fn offline_edits_before_sign_in_and_during_needs_password() {
        let server = TestServer::start(SignupMode::Open);
        let root = tempfile::tempdir().unwrap();
        let dir_a = root.path().join("a");
        let dir_b = root.path().join("b");

        let mut a = VaultProfile::open(dir_a.clone(), "A");
        a.vault
            .keep(login("https://pre.test", "early", "pre-enroll-pw"))
            .unwrap();

        sign_up_vault(&mut a, &server, "offline@example.com", "pass-offline-2026");

        let mut b = VaultProfile::open(dir_b.clone(), "B");
        sign_in_vault(&mut b, &server, "offline@example.com", "pass-offline-2026");
        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
            ps[1].vault.entries("").unwrap().len() == 1
        });
        let b_entry = &b.vault.entries("").unwrap()[0];
        assert_eq!(
            b.vault.secret(b_entry.id).unwrap().expose(),
            "pre-enroll-pw"
        );
        drop(b);

        let mut b_locked = VaultProfile::open_with(
            dir_b.clone(),
            "B",
            Box::new(NoKeyring),
            Box::new(FileSecret::new(&dir_b, Purpose::Logins)),
        );
        wait_vaults(&mut [&mut b_locked], Duration::from_secs(10), |ps| {
            matches!(
                ps[0].profile.sync.status().state,
                State::NeedsPassword {
                    reason: PasswordReason::KeyringUnavailable
                }
            )
        });

        b_locked
            .vault
            .keep(login(
                "https://locked-edit.test",
                "offline-user",
                "written-during-needs-password",
            ))
            .unwrap();

        b_locked.profile.sync.request(Request::Unlock {
            password: Secret::new("pass-offline-2026".into()),
        });
        wait_vaults(
            &mut [&mut a, &mut b_locked],
            Duration::from_secs(20),
            |ps| ps[0].vault.entries("locked-edit").unwrap().len() == 1,
        );
        let synced = &a.vault.entries("locked-edit").unwrap()[0];
        assert_eq!(
            a.vault.secret(synced.id).unwrap().expose(),
            "written-during-needs-password"
        );
    }

    #[test]
    fn concurrent_offline_duplicates_collapse_identical_and_keep_conflicting() {
        let mut server = TestServer::start(SignupMode::Open);
        let root = tempfile::tempdir().unwrap();
        let mut a = VaultProfile::open(root.path().join("a"), "A");
        let mut b = VaultProfile::open(root.path().join("b"), "B");

        sign_up_vault(&mut a, &server, "dups@example.com", "pass-dups-2026");
        sign_in_vault(&mut b, &server, "dups@example.com", "pass-dups-2026");

        server.stop();

        a.vault
            .keep(login("https://same.test", "alice", "identical-pw"))
            .unwrap();
        b.vault
            .keep(login("https://same.test", "alice", "identical-pw"))
            .unwrap();

        a.vault
            .keep(login("https://conflict.test", "bob", "pw-from-a"))
            .unwrap();
        b.vault
            .keep(login("https://conflict.test", "bob", "pw-from-b"))
            .unwrap();

        let _server = server.restart(SignupMode::Open);
        a.profile.sync.request(Request::SyncNow);
        b.profile.sync.request(Request::SyncNow);

        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(25), |ps| {
            let a_same = ps[0].vault.entries("same.test").unwrap();
            let b_same = ps[1].vault.entries("same.test").unwrap();
            let a_conf = ps[0].vault.entries("conflict.test").unwrap();
            let b_conf = ps[1].vault.entries("conflict.test").unwrap();
            a_same.len() == 1 && b_same.len() == 1 && a_conf.len() == 2 && b_conf.len() == 2
        });

        pump_vaults_for(&mut [&mut a, &mut b], Duration::from_millis(400));

        assert_eq!(a.vault.entries("same.test").unwrap().len(), 1);
        assert_eq!(b.vault.entries("same.test").unwrap().len(), 1);
        assert_eq!(
            a.vault
                .secret(a.vault.entries("same.test").unwrap()[0].id)
                .unwrap()
                .expose(),
            "identical-pw"
        );

        let a_conf_pws: BTreeSet<String> = a
            .vault
            .entries("conflict.test")
            .unwrap()
            .into_iter()
            .map(|e| a.vault.secret(e.id).unwrap().expose().to_owned())
            .collect();
        let b_conf_pws: BTreeSet<String> = b
            .vault
            .entries("conflict.test")
            .unwrap()
            .into_iter()
            .map(|e| b.vault.secret(e.id).unwrap().expose().to_owned())
            .collect();
        let expected: BTreeSet<String> = ["pw-from-a".to_owned(), "pw-from-b".to_owned()]
            .into_iter()
            .collect();
        assert_eq!(a_conf_pws, expected);
        assert_eq!(b_conf_pws, expected);
    }

    #[test]
    fn account_reset_reseals_at_original_stamps_and_converges_to_fresh_device() {
        let server = TestServer::start(SignupMode::Open);
        let root = tempfile::tempdir().unwrap();
        let dir_a = root.path().join("a");
        let mut a = VaultProfile::open(dir_a.clone(), "A");

        sign_up_vault(&mut a, &server, "reset@example.com", "old-pass-2026");
        a.vault
            .keep(login("https://one.test", "alice", "pw-one"))
            .unwrap();
        a.vault
            .keep(login("https://two.test", "bob", "pw-two"))
            .unwrap();

        wait_vaults(&mut [&mut a], Duration::from_secs(15), |ps| {
            let pass = super::super::Pass::for_test();
            ps[0].profile.browser.ledger_sealed(&pass).unwrap().len() == 2
                && ps[0].profile.browser.ledger_pending_count(&pass).unwrap() == 0
        });
        let original_stamps = read_stamps(&dir_a);
        assert_eq!(original_stamps.len(), 2);

        let new_epoch = reset_account_on_server(&server, "reset@example.com", "new-pass-2026");
        assert_eq!(new_epoch, 2);
        a.profile.sync.request(Request::SyncNow);

        wait_vaults(&mut [&mut a], Duration::from_secs(15), |ps| {
            ps[0].profile.sync.status().state
                == State::NeedsPassword {
                    reason: PasswordReason::AccountReset,
                }
        });

        a.profile.sync.request(Request::Unlock {
            password: Secret::new("new-pass-2026".into()),
        });
        wait_vaults(&mut [&mut a], Duration::from_secs(20), |ps| {
            let pass = super::super::Pass::for_test();
            let rows = ps[0].profile.browser.ledger_sealed(&pass).unwrap();
            matches!(ps[0].profile.sync.status().state, State::UpToDate { .. })
                && rows.len() == 2
                && rows.iter().all(|r| r.value.tag().1 == new_epoch)
                && ps[0].profile.browser.ledger_pending_count(&pass).unwrap() == 0
        });
        assert_eq!(
            read_stamps(&dir_a),
            original_stamps,
            "reset re-seals at original stamps without re-stamping"
        );

        let dir_c = root.path().join("c");
        let mut c = VaultProfile::open(dir_c.clone(), "Fresh C");
        sign_in_vault(&mut c, &server, "reset@example.com", "new-pass-2026");
        wait_vaults(&mut [&mut a, &mut c], Duration::from_secs(15), |ps| {
            ps[1].vault.entries("").unwrap().len() == 2
        });
        assert_eq!(read_stamps(&dir_c), original_stamps);
        let c_one = &c.vault.entries("one.test").unwrap()[0];
        let c_two = &c.vault.entries("two.test").unwrap()[0];
        assert_eq!(c.vault.secret(c_one.id).unwrap().expose(), "pw-one");
        assert_eq!(c.vault.secret(c_two.id).unwrap().expose(), "pw-two");
    }

    #[test]
    fn locked_keyring_defers_snapshot_after_reset_while_browsing_syncs() {
        let server = TestServer::start(SignupMode::Open);
        let root = tempfile::tempdir().unwrap();
        let dir_a = root.path().join("a");
        let vault_locked = Arc::new(AtomicBool::new(false));
        let mut a = VaultProfile::open_with(
            dir_a.clone(),
            "A",
            Box::new(FileSecret::for_data_dir(&dir_a)),
            Box::new(ToggleSecret {
                inner: FileSecret::new(&dir_a, Purpose::Logins),
                locked: Arc::clone(&vault_locked),
            }),
        );

        sign_up_vault(&mut a, &server, "defer@example.com", "old-defer-2026");
        a.vault
            .keep(login("https://keep.test", "alice", "keep-secret"))
            .unwrap();
        wait_vaults(&mut [&mut a], Duration::from_secs(15), |ps| {
            let pass = super::super::Pass::for_test();
            ps[0].profile.browser.ledger_sealed(&pass).unwrap().len() == 1
                && ps[0].profile.browser.ledger_pending_count(&pass).unwrap() == 0
        });
        drop(a);

        let new_epoch = reset_account_on_server(&server, "defer@example.com", "new-defer-2026");
        assert_eq!(new_epoch, 2);

        vault_locked.store(true, Ordering::SeqCst);
        let mut a = VaultProfile::open_with(
            dir_a.clone(),
            "A",
            Box::new(FileSecret::for_data_dir(&dir_a)),
            Box::new(ToggleSecret {
                inner: FileSecret::new(&dir_a, Purpose::Logins),
                locked: Arc::clone(&vault_locked),
            }),
        );
        wait_vaults(&mut [&mut a], Duration::from_secs(15), |ps| {
            ps[0].profile.sync.status().state
                == State::NeedsPassword {
                    reason: PasswordReason::AccountReset,
                }
        });

        a.profile.sync.request(Request::Unlock {
            password: Secret::new("new-defer-2026".into()),
        });
        wait_vaults(&mut [&mut a], Duration::from_secs(20), |ps| {
            matches!(ps[0].profile.sync.status().state, State::UpToDate { .. })
        });

        let locked_page = a
            .profile
            .commit_root("https://browsing-while-locked.test/", "Locked Browsing");
        pump_vaults_for(&mut [&mut a], Duration::from_millis(600));
        assert!(
            matches!(a.profile.sync.status().state, State::UpToDate { .. }),
            "browsing sync must not fail while vault keyring is locked: {:?}",
            a.profile.sync.status().state
        );

        let a_device = a.profile.browser.ledger_device_id().unwrap().to_string();
        let conn = rusqlite::Connection::open(server._dir.path().join("sync.sqlite3")).unwrap();
        let snap_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM items WHERE device_id = ?1 AND kind = 'snapshot'",
                [&a_device],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            snap_count, 0,
            "snapshot must be deferred while keyring is locked after reset"
        );
        let batch_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM items WHERE device_id = ?1 AND kind = 'batch'",
                [&a_device],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            batch_count >= 1,
            "browsing batch must still upload while snapshot is deferred"
        );

        vault_locked.store(false, Ordering::SeqCst);
        a.profile.sync.request(Request::SyncNow);
        wait_vaults(&mut [&mut a], Duration::from_secs(15), |ps| {
            let pass = super::super::Pass::for_test();
            let rows = ps[0].profile.browser.ledger_sealed(&pass).unwrap();
            let snaps: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM items WHERE device_id = ?1 AND kind = 'snapshot'",
                    [&a_device],
                    |r| r.get(0),
                )
                .unwrap();
            rows.len() == 1 && rows[0].value.tag().1 == new_epoch && snaps == 1
        });

        let dir_b = root.path().join("b");
        let b_locked = Arc::new(AtomicBool::new(false));
        let mut b = VaultProfile::open_with(
            dir_b.clone(),
            "B",
            Box::new(FileSecret::for_data_dir(&dir_b)),
            Box::new(ToggleSecret {
                inner: FileSecret::new(&dir_b, Purpose::Logins),
                locked: Arc::clone(&b_locked),
            }),
        );
        sign_in_vault(&mut b, &server, "defer@example.com", "new-defer-2026");
        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
            ps[1].profile.forest().tree(TreeId(locked_page)).is_some()
                && ps[1].vault.entries("keep.test").unwrap().len() == 1
        });
        assert_eq!(
            b.vault
                .secret(b.vault.entries("keep.test").unwrap()[0].id)
                .unwrap()
                .expose(),
            "keep-secret"
        );

        b_locked.store(true, Ordering::SeqCst);
        let b_page = b
            .profile
            .commit_root("https://normal-locked-browsing.test/", "Normal Locked");
        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
            ps[0].profile.forest().tree(TreeId(b_page)).is_some()
        });
    }

    #[test]
    fn account_switch_forgets_foreign_sealed_rows_and_chrome_imports_stay_local() {
        let server = TestServer::start(SignupMode::Open);
        let root = tempfile::tempdir().unwrap();
        let mut a = VaultProfile::open(root.path().join("a"), "A");
        let mut b = VaultProfile::open(root.path().join("b"), "B");

        sign_up_vault(&mut a, &server, "acct1@example.com", "pass-acct1-2026");
        sign_in_vault(&mut b, &server, "acct1@example.com", "pass-acct1-2026");

        a.vault
            .keep(login("https://canopy.test", "alice", "canopy-pw"))
            .unwrap();
        a.vault
            .upsert_imported(
                "chrome:Default",
                &[login("https://chrome.test", "local-chrome", "chrome-pw")],
            )
            .unwrap();

        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
            let pass = super::super::Pass::for_test();
            ps[1].vault.entries("").unwrap().len() == 1
                && ps[0].profile.browser.ledger_pending_count(&pass).unwrap() == 0
        });
        pump_vaults_for(&mut [&mut a, &mut b], Duration::from_millis(300));
        let pass = super::super::Pass::for_test();
        let acct1_rows = a.profile.browser.ledger_sealed(&pass).unwrap();
        assert_eq!(
            acct1_rows.len(),
            1,
            "Chrome import must never enter sync_ledger"
        );
        assert!(
            b.vault.entries("chrome.test").unwrap().is_empty(),
            "Chrome import must never sync to peer"
        );
        let acct1_tag = acct1_rows[0].value.tag().0;

        let foreign_only = SealedId([0xde; 16]);
        let foreign_row = crate::browser::ledger::SealedRow {
            id: foreign_only,
            stamp: acct1_rows[0].stamp,
            value: acct1_rows[0].value.clone(),
        };
        a.profile
            .browser
            .ledger_put_sealed(&pass, &[foreign_row])
            .unwrap();
        assert_eq!(a.profile.browser.ledger_sealed(&pass).unwrap().len(), 2);

        a.profile.sync.request(Request::SignOut);
        wait_vaults(&mut [&mut a], Duration::from_secs(15), |ps| {
            ps[0].profile.sync.status().state == State::Off
        });

        sign_up_vault(&mut a, &server, "acct2@example.com", "pass-acct2-2026");
        wait_vaults(&mut [&mut a], Duration::from_secs(15), |ps| {
            let rows = ps[0].profile.browser.ledger_sealed(&pass).unwrap();
            rows.len() == 1 && rows[0].value.tag().0 != acct1_tag
        });
        let acct2_rows = a.profile.browser.ledger_sealed(&pass).unwrap();
        assert!(
            !acct2_rows.iter().any(|r| r.id == foreign_only),
            "foreign-account s: row must be forgotten on account switch"
        );
    }

    #[test]
    fn sentinel_byte_scan_zero_plaintext_leaks() {
        let mut server = TestServer::start(SignupMode::Open);
        let root = tempfile::tempdir().unwrap();
        let dir_a = root.path().join("a");
        let dir_b = root.path().join("b");
        let dir_c = root.path().join("c");

        let sentinel_pw_1 = "SENTINEL-PW-9f8a7b6c";
        let sentinel_user_1 = "sentinel-user-4d3e2f1a";
        let sentinel_pw_edit = "SENTINEL-PW-EDIT-7e6d5c4b";
        let sentinel_pw_del = "SENTINEL-PW-DEL-1a2b3c4d";
        let sentinel_user_del = "sentinel-del-user-8f7e6d5c";

        let mut a = VaultProfile::open(dir_a.clone(), "A");
        let mut b = VaultProfile::open(dir_b.clone(), "B");

        sign_up_vault(
            &mut a,
            &server,
            "sentinel@example.com",
            "sentinel-pass-2026",
        );
        sign_in_vault(
            &mut b,
            &server,
            "sentinel@example.com",
            "sentinel-pass-2026",
        );

        let id1 = a
            .vault
            .keep(login(
                "https://sentinel.test",
                sentinel_user_1,
                sentinel_pw_1,
            ))
            .unwrap();
        let id2 = a
            .vault
            .keep(login(
                "https://sentinel-del.test",
                sentinel_user_del,
                sentinel_pw_del,
            ))
            .unwrap();

        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(15), |ps| {
            ps[1].vault.entries("").unwrap().len() == 2
        });

        server.stop();
        a.vault
            .change(
                id1,
                Change {
                    origin: None,
                    username: None,
                    password: Some(Secret::new(sentinel_pw_edit.into())),
                },
            )
            .unwrap();
        a.vault.delete(id2).unwrap();

        let pass = super::super::Pass::for_test();
        wait_vaults(&mut [&mut a], Duration::from_secs(10), |ps| {
            !ps[0]
                .profile
                .browser
                .ledger_unacked(&pass)
                .unwrap()
                .is_empty()
        });
        let unacked_bodies: Vec<Vec<u8>> = a
            .profile
            .browser
            .ledger_unacked(&pass)
            .unwrap()
            .into_iter()
            .map(|o| o.body)
            .collect();
        assert!(!unacked_bodies.is_empty());

        let server = server.restart(SignupMode::Open);
        a.profile.sync.request(Request::SyncNow);
        b.profile.sync.request(Request::SyncNow);
        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
            let entries = ps[1].vault.entries("").unwrap();
            entries.len() == 1
                && ps[1].vault.secret(entries[0].id).unwrap().expose() == sentinel_pw_edit
        });

        let new_epoch =
            reset_account_on_server(&server, "sentinel@example.com", "sentinel-reset-2026");
        assert_eq!(new_epoch, 2);
        a.profile.sync.request(Request::SyncNow);
        wait_vaults(&mut [&mut a], Duration::from_secs(15), |ps| {
            ps[0].profile.sync.status().state
                == State::NeedsPassword {
                    reason: PasswordReason::AccountReset,
                }
        });
        a.profile.sync.request(Request::Unlock {
            password: Secret::new("sentinel-reset-2026".into()),
        });
        wait_vaults(&mut [&mut a], Duration::from_secs(20), |ps| {
            matches!(ps[0].profile.sync.status().state, State::UpToDate { .. })
                && ps[0].profile.browser.ledger_pending_count(&pass).unwrap() == 0
        });

        let mut c = VaultProfile::open(dir_c.clone(), "C");
        sign_in_vault(
            &mut c,
            &server,
            "sentinel@example.com",
            "sentinel-reset-2026",
        );
        wait_vaults(&mut [&mut a, &mut c], Duration::from_secs(15), |ps| {
            ps[1].vault.entries("").unwrap().len() == 1
        });
        assert_eq!(
            c.vault
                .secret(c.vault.entries("").unwrap()[0].id)
                .unwrap()
                .expose(),
            sentinel_pw_edit
        );

        let all_sentinels = [
            sentinel_pw_1.as_bytes(),
            sentinel_user_1.as_bytes(),
            sentinel_pw_edit.as_bytes(),
            sentinel_pw_del.as_bytes(),
            sentinel_user_del.as_bytes(),
        ];
        let password_sentinels = [
            sentinel_pw_1.as_bytes(),
            sentinel_pw_edit.as_bytes(),
            sentinel_pw_del.as_bytes(),
        ];

        for body in &unacked_bodies {
            for needle in &all_sentinels {
                assert!(
                    !contains_bytes(body, needle),
                    "sentinel {:?} leaked in sync_outbox body",
                    std::str::from_utf8(needle).unwrap()
                );
            }
        }

        let server_conn =
            rusqlite::Connection::open(server._dir.path().join("sync.sqlite3")).unwrap();
        let mut stmt = server_conn.prepare("SELECT body FROM items").unwrap();
        let server_blobs: Vec<Vec<u8>> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(!server_blobs.is_empty());
        for blob in &server_blobs {
            for needle in &all_sentinels {
                assert!(
                    !contains_bytes(blob, needle),
                    "sentinel {:?} leaked in server item blob",
                    std::str::from_utf8(needle).unwrap()
                );
            }
        }

        for dir in [&dir_a, &dir_b, &dir_c] {
            for name in ["forest.sqlite3", "forest.sqlite3-wal", "forest.sqlite3-shm"] {
                let path = dir.join(name);
                if path.exists() {
                    let bytes = std::fs::read(&path).unwrap();
                    for needle in &all_sentinels {
                        assert!(
                            !contains_bytes(&bytes, needle),
                            "sentinel {:?} leaked in {}",
                            std::str::from_utf8(needle).unwrap(),
                            path.display()
                        );
                    }
                }
            }
            for name in ["logins.sqlite3", "logins.sqlite3-wal"] {
                let path = dir.join(name);
                if path.exists() {
                    let bytes = std::fs::read(&path).unwrap();
                    for needle in &password_sentinels {
                        assert!(
                            !contains_bytes(&bytes, needle),
                            "password sentinel {:?} leaked in {}",
                            std::str::from_utf8(needle).unwrap(),
                            path.display()
                        );
                    }
                }
            }
        }
    }

    struct DropReplyProxy {
        url: Url,
        dropped: Arc<std::sync::atomic::AtomicUsize>,
        stop: Arc<AtomicBool>,
        accept: Option<std::thread::JoinHandle<()>>,
    }

    impl DropReplyProxy {
        fn drop_once(target: std::net::SocketAddr, request_prefix: &'static [u8]) -> Self {
            Self::drop_responses(target, request_prefix, false)
        }

        fn drop_responses(
            target: std::net::SocketAddr,
            request_prefix: &'static [u8],
            lose_probe: bool,
        ) -> Self {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
            let dropped = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let stop = Arc::new(AtomicBool::new(false));
            let (dropped_bg, stop_bg) = (Arc::clone(&dropped), Arc::clone(&stop));
            let accept = std::thread::spawn(move || {
                while !stop_bg.load(Ordering::SeqCst) {
                    let Ok((mut client, _)) = listener.accept() else {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    };
                    client.set_nonblocking(false).unwrap();
                    let dropped = Arc::clone(&dropped_bg);
                    std::thread::spawn(move || {
                        use std::io::{Read, Write};
                        let mut req = Vec::new();
                        let mut buf = [0u8; 4096];
                        let header_end = loop {
                            let Ok(n @ 1..) = client.read(&mut buf) else {
                                return;
                            };
                            req.extend_from_slice(&buf[..n]);
                            if let Some(pos) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                                break pos + 4;
                            }
                        };
                        let headers_str = String::from_utf8_lossy(&req[..header_end]).into_owned();
                        let content_len: usize = headers_str
                            .lines()
                            .find_map(|line| {
                                let (name, val) = line.split_once(':')?;
                                name.trim()
                                    .eq_ignore_ascii_case("content-length")
                                    .then(|| val.trim().parse().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        while req.len() < header_end + content_len {
                            let Ok(n @ 1..) = client.read(&mut buf) else {
                                return;
                            };
                            req.extend_from_slice(&buf[..n]);
                        }

                        let mut forwarded = Vec::with_capacity(req.len() + 32);
                        let mut lines = headers_str.split("\r\n");
                        if let Some(req_line) = lines.next() {
                            forwarded.extend_from_slice(req_line.as_bytes());
                            forwarded.extend_from_slice(b"\r\n");
                        }
                        for line in lines {
                            if line.is_empty() {
                                break;
                            }
                            if line
                                .split_once(':')
                                .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("connection"))
                            {
                                continue;
                            }
                            forwarded.extend_from_slice(line.as_bytes());
                            forwarded.extend_from_slice(b"\r\n");
                        }
                        forwarded.extend_from_slice(b"Connection: close\r\n\r\n");
                        forwarded.extend_from_slice(&req[header_end..header_end + content_len]);

                        let Ok(mut upstream) = std::net::TcpStream::connect(target) else {
                            return;
                        };
                        if upstream.write_all(&forwarded).is_err() {
                            return;
                        }
                        let mut resp = Vec::new();
                        let _ = upstream.read_to_end(&mut resp);

                        if lose_probe
                            && req.starts_with(b"POST /v1/prelogin ")
                            && dropped
                                .compare_exchange(1, 2, Ordering::SeqCst, Ordering::SeqCst)
                                .is_ok()
                        {
                            let _ = client.shutdown(std::net::Shutdown::Both);
                            return;
                        }
                        if req.starts_with(request_prefix)
                            && dropped
                                .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
                                .is_ok()
                        {
                            let _ = client.shutdown(std::net::Shutdown::Both);
                            return;
                        }
                        let _ = client.write_all(&resp);
                        let _ = client.shutdown(std::net::Shutdown::Write);
                    });
                }
            });
            Self {
                url,
                dropped,
                stop,
                accept: Some(accept),
            }
        }

        fn dropped(&self) -> usize {
            self.dropped.load(Ordering::SeqCst)
        }
    }

    impl Drop for DropReplyProxy {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(accept) = self.accept.take() {
                let _ = accept.join();
            }
        }
    }

    #[test]
    fn change_password_revokes_sibling_and_preserves_restart_state() {
        let server = TestServer::start(SignupMode::Open);
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let email = "pw-e2e@example.com";

        let mut a = Profile::open(dir_a.path().to_path_buf(), "Laptop A");
        let mut b = Profile::open(dir_b.path().to_path_buf(), "Laptop B");

        a.sync.request(Request::SignUp {
            server: server.url.clone(),
            email: email.to_owned(),
            password: Secret::new("pw1".to_owned()),
            invite: None,
        });
        wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
            matches!(ps[0].sync.status().state, State::UpToDate { .. })
        });
        b.sync.request(Request::SignIn {
            server: server.url.clone(),
            email: email.to_owned(),
            password: Secret::new("pw1".to_owned()),
        });
        wait_until(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
            matches!(ps[1].sync.status().state, State::UpToDate { .. })
        });
        let dev_b = b.sync.status().account.unwrap().this_device;

        a.sync.request(Request::ChangePassword {
            current: Secret::new("wrong-pw".to_owned()),
            new: Secret::new("pw2".to_owned()),
        });
        wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
            matches!(ps[0].sync.status().state, State::Failed { .. })
        });
        assert!(
            a.sync.status().account.is_some(),
            "wrong current password must keep the active session"
        );

        a.sync.request(Request::ChangePassword {
            current: Secret::new("pw1".to_owned()),
            new: Secret::new("pw2".to_owned()),
        });
        wait_until(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
            ps[0].sync.status().notice == Some(Notice::PasswordChanged)
                && ps[1].sync.status().state
                    == State::NeedsPassword {
                        reason: PasswordReason::PasswordChanged,
                    }
        });

        a.commit_root("https://pw-change.test/after", "After Change");
        wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
            ps[0]
                .browser
                .ledger_pending_count(&super::super::Pass::for_test())
                .unwrap()
                == 0
                && matches!(ps[0].sync.status().state, State::UpToDate { .. })
        });
        assert_eq!(
            a.sync.status().notice,
            Some(Notice::PasswordChanged),
            "PasswordChanged notice must survive sync ticks until dismissed"
        );

        a.sync.request(Request::DismissNotice);
        wait_until(&mut [&mut a], Duration::from_secs(10), |ps| {
            ps[0].sync.status().notice.is_none()
        });

        drop(b);
        let mut b = Profile::open(dir_b.path().to_path_buf(), "Laptop B");
        wait_until(&mut [&mut b], Duration::from_secs(20), |ps| {
            ps[0].sync.status().state
                == State::NeedsPassword {
                    reason: PasswordReason::PasswordChanged,
                }
        });

        b.sync.request(Request::Unlock {
            password: Secret::new("pw2".to_owned()),
        });
        wait_until(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
            matches!(ps[1].sync.status().state, State::UpToDate { .. })
                && ps[1]
                    .forest()
                    .trees()
                    .iter()
                    .any(|t| t.title == "After Change")
        });
        assert_eq!(
            b.sync.status().account.unwrap().this_device,
            dev_b,
            "unlocking after password change must resume the same DeviceId"
        );
    }

    #[test]
    fn make_recovery_key_and_recover_preserves_trees_and_logins() {
        let server = TestServer::start(SignupMode::Open);
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let dir_c = tempfile::tempdir().unwrap();
        let dir_d = tempfile::tempdir().unwrap();
        let email = "recover-e2e@example.com";

        let mut a = VaultProfile::open(dir_a.path().to_path_buf(), "Laptop A");
        let mut b = VaultProfile::open(dir_b.path().to_path_buf(), "Laptop B");
        sign_up_vault(&mut a, &server, email, "pw1");
        sign_in_vault(&mut b, &server, email, "pw1");
        let old_dev_b = b.profile.sync.status().account.unwrap().this_device;

        a.profile.commit_root("https://rec.test/tree", "Rec Tree");
        a.vault
            .keep(login("https://rec.test", "alice", "vault-secret-1"))
            .unwrap();
        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
            ps[1]
                .profile
                .forest()
                .trees()
                .iter()
                .any(|t| t.title == "Rec Tree")
                && ps[1].vault.entries("").unwrap().len() == 1
        });

        a.profile.sync.request(Request::MakeRecoveryKey {
            password: Secret::new("wrong-pw".to_owned()),
        });
        wait_vaults(&mut [&mut a], Duration::from_secs(20), |ps| {
            matches!(ps[0].profile.sync.status().state, State::Failed { .. })
        });
        assert!(a.profile.sync.status().account.is_some());
        assert!(!a.profile.sync.status().account.unwrap().has_recovery_key);

        a.profile.sync.request(Request::MakeRecoveryKey {
            password: Secret::new("pw1".to_owned()),
        });
        wait_vaults(&mut [&mut a], Duration::from_secs(20), |ps| {
            matches!(
                ps[0].profile.sync.status().notice,
                Some(Notice::RecoveryKey(_))
            )
        });
        let recovery_key = match a.profile.sync.status().notice.unwrap() {
            Notice::RecoveryKey(key) => key,
            other => panic!("expected RecoveryKey notice, got {other:?}"),
        };
        assert!(a.profile.sync.status().account.unwrap().has_recovery_key);

        a.profile.commit_root("https://rec.test/second", "Second");
        wait_vaults(&mut [&mut a], Duration::from_secs(20), |ps| {
            ps[0]
                .profile
                .browser
                .ledger_pending_count(&super::super::Pass::for_test())
                .unwrap()
                == 0
                && matches!(ps[0].profile.sync.status().state, State::UpToDate { .. })
        });
        assert!(
            matches!(a.profile.sync.status().notice, Some(Notice::RecoveryKey(_))),
            "RecoveryKey notice must survive sync ticks until dismissed"
        );

        a.profile.sync.request(Request::DismissNotice);
        wait_vaults(&mut [&mut a], Duration::from_secs(10), |ps| {
            ps[0].profile.sync.status().notice.is_none()
        });

        let mut c = VaultProfile::open(dir_c.path().to_path_buf(), "Recovered C");
        c.profile.sync.request(Request::Recover {
            server: server.url.clone(),
            email: email.to_owned(),
            recovery_key: recovery_key.clone(),
            new_password: Secret::new("pw2".to_owned()),
        });
        wait_vaults(&mut [&mut b, &mut c], Duration::from_secs(20), |ps| {
            ps[0].profile.sync.status().state
                == State::NeedsPassword {
                    reason: PasswordReason::PasswordChanged,
                }
                && matches!(ps[1].profile.sync.status().state, State::UpToDate { .. })
                && ps[1]
                    .profile
                    .forest()
                    .trees()
                    .iter()
                    .any(|t| t.title == "Rec Tree")
                && ps[1].vault.entries("").unwrap().len() == 1
        });
        let c_entry = &c.vault.entries("").unwrap()[0];
        assert_eq!(
            c.vault.secret(c_entry.id).unwrap().expose(),
            "vault-secret-1"
        );
        assert_eq!(server.store.list_accounts().unwrap()[0].key_epoch, 1);

        b.profile.sync.request(Request::Unlock {
            password: Secret::new("pw2".to_owned()),
        });
        wait_vaults(&mut [&mut b], Duration::from_secs(20), |ps| {
            matches!(ps[0].profile.sync.status().state, State::UpToDate { .. })
        });
        assert_ne!(
            b.profile.sync.status().account.unwrap().this_device,
            old_dev_b,
            "recovery retires older devices so unlocking mints a fresh DeviceId"
        );

        let mut d = VaultProfile::open(dir_d.path().to_path_buf(), "Reuse D");
        d.profile.sync.request(Request::Recover {
            server: server.url.clone(),
            email: email.to_owned(),
            recovery_key,
            new_password: Secret::new("pw3".to_owned()),
        });
        wait_vaults(&mut [&mut d], Duration::from_secs(20), |ps| {
            matches!(ps[0].profile.sync.status().state, State::Failed { .. })
        });
    }

    #[test]
    fn reset_account_reseals_reclaims_and_survives_subsequent_non_all_snapshot() {
        let server = TestServer::start(SignupMode::Open);
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let dir_c = tempfile::tempdir().unwrap();
        let email = "reset-e2e@example.com";

        let mut a = VaultProfile::open(dir_a.path().to_path_buf(), "Laptop A");
        let mut b = VaultProfile::open(dir_b.path().to_path_buf(), "Laptop B");
        sign_up_vault(&mut a, &server, email, "pw1");
        sign_in_vault(&mut b, &server, email, "pw1");

        let root_a = a.profile.commit_root("https://reset.test/a", "Tree A");
        a.vault
            .keep(login("https://reset.test", "alice", "epoch1-secret"))
            .unwrap();
        b.profile.commit_root("https://reset.test/b", "Tree B");

        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
            ps[0]
                .profile
                .forest()
                .trees()
                .iter()
                .any(|t| t.title == "Tree B")
                && ps[1]
                    .profile
                    .forest()
                    .trees()
                    .iter()
                    .any(|t| t.title == "Tree A")
                && ps[1].vault.entries("").unwrap().len() == 1
        });

        let code = server.store.create_reset_code(email).unwrap();
        a.profile.sync.request(Request::ResetAccount {
            server: server.url.clone(),
            email: email.to_owned(),
            code,
            new_password: Secret::new("pw2".to_owned()),
        });

        wait_vaults(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
            let pass = super::super::Pass::for_test();
            let a_synced = matches!(ps[0].profile.sync.status().state, State::UpToDate { .. })
                && ps[0].profile.browser.ledger_pending_count(&pass).unwrap() == 0;
            let a_epoch2 = ps[0]
                .profile
                .browser
                .ledger_sealed(&pass)
                .unwrap()
                .iter()
                .all(|r| r.value.tag().1 == 2)
                && !ps[0]
                    .profile
                    .browser
                    .ledger_sealed(&pass)
                    .unwrap()
                    .is_empty();
            let b_reset = ps[1].profile.sync.status().state
                == State::NeedsPassword {
                    reason: PasswordReason::AccountReset,
                };
            a_synced && a_epoch2 && b_reset
        });

        assert_eq!(server.store.list_accounts().unwrap()[0].key_epoch, 2);
        let new_dev_a = a.profile.sync.status().account.unwrap().this_device;
        let tree_a_summary = a
            .profile
            .forest()
            .trees()
            .iter()
            .find(|t| t.id == TreeId(root_a))
            .cloned()
            .unwrap();
        assert!(
            matches!(tree_a_summary.place, Place::Tab { .. }),
            "wipe reset must immediately reclaim tabs for the new device id, got {:?}",
            tree_a_summary.place
        );

        let snap2 = a
            .profile
            .browser
            .ledger_take_snapshot(&super::super::Pass::for_test(), false)
            .unwrap();
        wait_vaults(&mut [&mut a], Duration::from_secs(20), |ps| {
            server.stream_head(new_dev_a) >= snap2.seq
                && ps[0]
                    .profile
                    .browser
                    .ledger_pending_count(&super::super::Pass::for_test())
                    .unwrap()
                    == 0
        });

        let mut c = VaultProfile::open(dir_c.path().to_path_buf(), "Fresh C");
        sign_in_vault(&mut c, &server, email, "pw2");
        wait_vaults(&mut [&mut c], Duration::from_secs(20), |ps| {
            let trees = ps[0].profile.forest().trees().to_vec();
            let has_a = trees.iter().any(|t| t.title == "Tree A");
            let has_b = trees.iter().any(|t| t.title == "Tree B");
            let entries = ps[0].vault.entries("").unwrap();
            has_a
                && has_b
                && entries.len() == 1
                && ps[0].vault.secret(entries[0].id).unwrap().expose() == "epoch1-secret"
        });
    }

    #[test]
    fn retired_stream_absorption_and_transitive_chain() {
        let server = TestServer::start(SignupMode::Open);
        let dir_r1 = tempfile::tempdir().unwrap();
        let dir_d1 = tempfile::tempdir().unwrap();
        let dir_d2 = tempfile::tempdir().unwrap();
        let dir_d3 = tempfile::tempdir().unwrap();
        let email = "chain-e2e@example.com";

        let mut r1 = Profile::open(dir_r1.path().to_path_buf(), "Retired R1");
        let mut d1 = Profile::open(dir_d1.path().to_path_buf(), "Device D1");
        let mut d2 = Profile::open(dir_d2.path().to_path_buf(), "Device D2");

        r1.sync.request(Request::SignUp {
            server: server.url.clone(),
            email: email.to_owned(),
            password: Secret::new("chain-pw".to_owned()),
            invite: None,
        });
        wait_until(&mut [&mut r1], Duration::from_secs(20), |ps| {
            matches!(ps[0].sync.status().state, State::UpToDate { .. })
        });
        let r1_id = r1.sync.status().account.unwrap().this_device;
        for p in [&mut d1, &mut d2] {
            p.sync.request(Request::SignIn {
                server: server.url.clone(),
                email: email.to_owned(),
                password: Secret::new("chain-pw".to_owned()),
            });
        }
        wait_until(&mut [&mut d1, &mut d2], Duration::from_secs(20), |ps| {
            matches!(ps[0].sync.status().state, State::UpToDate { .. })
                && matches!(ps[1].sync.status().state, State::UpToDate { .. })
        });
        let d1_id = d1.sync.status().account.unwrap().this_device;

        let r1_root = r1.commit_root("https://chain.test/r1", "R1 Root");
        r1.queue_child(r1_root, "https://chain.test/r1-child", "R1 Child");
        for i in 0..8 {
            r1.commit_root(
                &format!("https://chain.test/r1-extra-{i}"),
                &format!("R1 Extra {i}"),
            );
        }
        wait_until(
            &mut [&mut r1, &mut d1, &mut d2],
            Duration::from_secs(20),
            |ps| {
                let d1_has = ps[1]
                    .forest()
                    .trees()
                    .iter()
                    .any(|t| t.title == "R1 Extra 7");
                let d2_has = ps[2]
                    .forest()
                    .trees()
                    .iter()
                    .any(|t| t.title == "R1 Extra 7");
                d1_has && d2_has
            },
        );
        assert!(server.stream_head(r1_id) > 0);
        let used_with_r1 = server.store.list_accounts().unwrap()[0].used_bytes;

        r1.sync.request(Request::SignOut);
        wait_until(&mut [&mut r1], Duration::from_secs(20), |ps| {
            ps[0].sync.status().state == State::Off
        });

        wait_until(&mut [&mut d1, &mut d2], Duration::from_secs(20), |_| {
            server.stream_head(r1_id) == 0
        });

        d1.commit_root("https://chain.test/d1", "D1 Root");
        wait_until(&mut [&mut d1, &mut d2], Duration::from_secs(20), |ps| {
            ps[1].forest().trees().iter().any(|t| t.title == "D1 Root")
        });
        assert!(server.stream_head(d1_id) > 0);
        let used_with_d1 = server.store.list_accounts().unwrap()[0].used_bytes;

        d1.sync.request(Request::SignOut);
        wait_until(&mut [&mut d1], Duration::from_secs(20), |ps| {
            ps[0].sync.status().state == State::Off
        });

        wait_until(&mut [&mut d2], Duration::from_secs(20), |_| {
            server.stream_head(d1_id) == 0
        });
        let used_after_d1_pruned = server.store.list_accounts().unwrap()[0].used_bytes;
        assert!(
            used_after_d1_pruned < used_with_d1 && used_after_d1_pruned < used_with_r1 + 512,
            "pruning retired streams must reclaim storage (with_r1={used_with_r1}, with_d1={used_with_d1}, after_d1_pruned={used_after_d1_pruned})"
        );

        let mut d3 = Profile::open(dir_d3.path().to_path_buf(), "Fresh D3");
        d3.sync.request(Request::SignIn {
            server: server.url.clone(),
            email: email.to_owned(),
            password: Secret::new("chain-pw".to_owned()),
        });
        wait_until(&mut [&mut d3], Duration::from_secs(20), |ps| {
            let trees = ps[0].forest().trees().to_vec();
            let has_r1 = trees.iter().any(|t| t.title == "R1 Root");
            let has_d1 = trees.iter().any(|t| t.title == "D1 Root");
            has_r1 && has_d1
        });
        let urls: Vec<String> = d3
            .browser
            .snapshot()
            .unwrap()
            .visits
            .into_iter()
            .map(|v| v.url.to_string())
            .collect();
        assert!(urls.iter().any(|u| u == "https://chain.test/r1"));
        assert!(urls.iter().any(|u| u == "https://chain.test/r1-child"));
        assert!(urls.iter().any(|u| u == "https://chain.test/d1"));
    }

    #[test]
    fn sync_code_rotation_distinguishes_a_lost_reply_from_a_lost_probe() {
        use crate::sync::{SyncCode, SyncServer};
        for lose_probe in [false, true] {
            let server = TestServer::start(SignupMode::Open);
            let proxy =
                DropReplyProxy::drop_responses(server.addr(), b"POST /v1/sync-code ", lose_probe);
            let dir = tempfile::tempdir().unwrap();
            let mut profile = Profile::open(dir.path().join("first"), "Laptop");
            let code = SyncCode::generate(SyncServer::parse(proxy.url.as_str()).unwrap()).unwrap();
            profile.sync.request(code.create(None));
            let timeout = Duration::from_secs(20);
            wait_until(&mut [&mut profile], timeout, |ps| {
                matches!(ps[0].sync.status().state, State::UpToDate { .. })
            });
            let account = profile.sync.status().account.unwrap();
            let next = code.replacement().unwrap();
            profile
                .sync
                .request(code.rotate(&next, &account.email).unwrap());
            wait_until(&mut [&mut profile], timeout, |ps| {
                let status = ps[0].sync.status();
                if lose_probe {
                    matches!(status.state, State::Failed { ref message } if message.contains("Keep both codes"))
                } else {
                    status.notice == Some(Notice::PasswordChanged)
                }
            });
            assert_eq!(proxy.dropped(), if lose_probe { 2 } else { 1 });
            let mut fresh = Profile::open(dir.path().join("second"), "Phone");
            fresh.sync.request(next.join());
            wait_until(&mut [&mut fresh], timeout, |ps| {
                matches!(ps[0].sync.status().state, State::UpToDate { .. })
            });
        }
    }

    #[test]
    fn lost_reply_probe_confirms_change_password_and_recover() {
        let server = TestServer::start(SignupMode::Open);
        let pw_proxy = DropReplyProxy::drop_once(server.addr(), b"POST /v1/password ");
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let email = "lost-reply@example.com";

        let mut a = Profile::open(dir_a.path().to_path_buf(), "Laptop A");
        a.sync.request(Request::SignUp {
            server: pw_proxy.url.clone(),
            email: email.to_owned(),
            password: Secret::new("pw1".to_owned()),
            invite: None,
        });
        wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
            matches!(ps[0].sync.status().state, State::UpToDate { .. })
        });
        a.commit_root("https://lost-reply.test/root", "Lost Reply Root");
        wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
            ps[0]
                .browser
                .ledger_pending_count(&super::super::Pass::for_test())
                .unwrap()
                == 0
        });

        a.sync.request(Request::ChangePassword {
            current: Secret::new("pw1".to_owned()),
            new: Secret::new("pw2".to_owned()),
        });
        wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
            ps[0].sync.status().notice == Some(Notice::PasswordChanged)
        });
        assert_eq!(pw_proxy.dropped(), 1);

        a.sync.request(Request::MakeRecoveryKey {
            password: Secret::new("pw2".to_owned()),
        });
        wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
            matches!(ps[0].sync.status().notice, Some(Notice::RecoveryKey(_)))
        });
        let recovery_key = match a.sync.status().notice.unwrap() {
            Notice::RecoveryKey(key) => key,
            other => panic!("expected RecoveryKey notice, got {other:?}"),
        };

        let rec_proxy = DropReplyProxy::drop_once(server.addr(), b"POST /v1/recovery/reset ");
        let mut b = Profile::open(dir_b.path().to_path_buf(), "Recovered B");
        b.sync.request(Request::Recover {
            server: rec_proxy.url.clone(),
            email: email.to_owned(),
            recovery_key,
            new_password: Secret::new("pw3".to_owned()),
        });
        wait_until(&mut [&mut b], Duration::from_secs(20), |ps| {
            matches!(ps[0].sync.status().state, State::UpToDate { .. })
                && ps[0]
                    .forest()
                    .trees()
                    .iter()
                    .any(|t| t.title == "Lost Reply Root")
        });
        assert_eq!(rec_proxy.dropped(), 1);
        let active_devices: i64 =
            rusqlite::Connection::open(server._dir.path().join("sync.sqlite3"))
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM devices WHERE retired_at IS NULL",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
        assert_eq!(
            active_devices, 1,
            "lost-reply recovery must resume its reserved device"
        );
    }

    #[test]
    fn e2e_bookmark_order_and_capped_reading_memory_sync() {
        use crate::browser::{
            AddBookmarkResult, BookmarkDraft, BookmarkSelection, BookmarkSlot, CaptureKind,
            CapturePayload,
        };

        let server = TestServer::start(SignupMode::Open);
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let email = "bookmarks-memory@example.com";

        let mut a = Profile::open(dir_a.path().to_path_buf(), "Desktop A");
        let mut b = Profile::open(dir_b.path().to_path_buf(), "Phone B");
        review_sign_up(&mut a, &server, email);
        b.sync.request(Request::SignIn {
            server: server.url.clone(),
            email: email.to_owned(),
            password: Secret::new("review-passphrase-2026".to_owned()),
        });
        wait_until(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
            matches!(ps[0].sync.status().state, State::UpToDate { .. })
                && matches!(ps[1].sync.status().state, State::UpToDate { .. })
        });

        let AddBookmarkResult::Added(bm1) = a
            .browser
            .add_bookmark(
                BookmarkDraft::from_input("https://bm1.test/", "BM 1", Some("Reading")).unwrap(),
            )
            .unwrap()
        else {
            panic!("expected Added");
        };
        let AddBookmarkResult::Added(bm2) = a
            .browser
            .add_bookmark(
                BookmarkDraft::from_input("https://bm2.test/", "BM 2", Some("Reading")).unwrap(),
            )
            .unwrap()
        else {
            panic!("expected Added");
        };
        let AddBookmarkResult::Added(bm3) = a
            .browser
            .add_bookmark(
                BookmarkDraft::from_input("https://bm3.test/", "BM 3", Some("Reading")).unwrap(),
            )
            .unwrap()
        else {
            panic!("expected Added");
        };
        a.browser
            .place_bookmarks(
                &BookmarkSelection::One(bm3.id),
                &BookmarkSlot::Before(bm1.id),
            )
            .unwrap();
        let _ = bm2;

        let page_url = Url::parse("https://memory.test/article").unwrap();
        let visit = a.commit_root(page_url.as_str(), "Article");
        a.browser
            .capture_for_document(
                &a.nav,
                a.nav.current.as_ref().unwrap(),
                CapturePayload {
                    document_url: page_url.clone(),
                    citation_url: None,
                    title: "Article".into(),
                    text: "Synced hemlock memory passage.".into(),
                    kind: CaptureKind::Selection,
                },
            )
            .unwrap()
            .unwrap();
        a.browser
            .capture_for_document(
                &a.nav,
                a.nav.current.as_ref().unwrap(),
                CapturePayload {
                    document_url: page_url,
                    citation_url: None,
                    title: "Oversize".into(),
                    text: "X".repeat(crate::browser::ledger::MAX_SYNC_CAPTURE_BYTES + 8192),
                    kind: CaptureKind::Page,
                },
            )
            .unwrap()
            .unwrap();
        a.sync.poke();

        wait_until(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
            let bms: Vec<String> = ps[1]
                .browser
                .bookmarks()
                .unwrap()
                .into_iter()
                .map(|bm| bm.url.into())
                .collect();
            let hits = ps[1].browser.search_captures("hemlock", 10).unwrap();
            bms == vec![
                "https://bm3.test/",
                "https://bm1.test/",
                "https://bm2.test/",
            ] && hits.len() == 1
        });
        assert_eq!(a.browser.captures(visit).unwrap().len(), 2);
        assert_eq!(b.browser.captures(visit).unwrap().len(), 1);
        assert!(matches!(a.sync.status().state, State::UpToDate { .. }));
        assert!(matches!(b.sync.status().state, State::UpToDate { .. }));
    }
}

fn open_bound_profile(dir: &std::path::Path) -> Profile {
    let browser = Browser::open(&dir.join("forest.sqlite3")).unwrap();
    let woken = Arc::new(AtomicBool::new(false));
    let wake = woken.clone();
    let sync = Sync::start_for_profile(
        Start {
            device: DeviceLabel {
                name: "GPUI".into(),
                kind: DeviceKind::Desktop,
            },
            secrets: Box::new(FileSecret::for_data_dir(dir)),
            wake: Arc::new(move || wake.store(true, Ordering::SeqCst)),
            installation: here(dir),
        },
        &browser,
    )
    .unwrap();
    Profile {
        browser,
        sync,
        woken,
        nav: Navigation::default(),
        notices: Vec::new(),
    }
}

#[test]
fn copied_profile_refuses_wrong_account_before_publishing_or_saving() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("original");
    let mut original = Profile::open(dir.clone(), "Original");
    original.commit_root("https://private.example/", "Private");
    let email = "owner@example.org";
    review_sign_up(&mut original, &server, email);
    let source = original.browser.ledger_device_id().unwrap();
    let head = server.stream_head(source);
    let copy = root.path().join("copied");
    std::fs::create_dir(&copy).unwrap();
    let path = copy.join("forest.sqlite3");
    rusqlite::Connection::open(dir.join("forest.sqlite3"))
        .unwrap()
        .execute("VACUUM INTO ?1", [path.to_str().unwrap()])
        .unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    let bound: String = db
        .query_row("SELECT bound_to FROM sync_state", [], |r| r.get(0))
        .unwrap();
    let fake = format!(
        "{}|{}|{email}",
        server.url.as_str().trim_end_matches('/'),
        super::keys::AccountId::generate().unwrap()
    );
    db.execute("UPDATE sync_state SET bound_to=?1", [&fake])
        .unwrap();
    let mut copied = open_bound_profile(&copy);
    wait_until(&mut [&mut copied], Duration::from_secs(5), |ps| {
        matches!(
            ps[0].sync.status().state,
            State::NeedsPassword {
                reason: PasswordReason::CopiedProfile
            }
        )
    });
    let code =
        super::SyncCode::generate(super::SyncServer::parse(server.url.as_str()).unwrap()).unwrap();
    copied.sync.request(code.create(None));
    wait_until(
        &mut [&mut copied],
        Duration::from_secs(5),
        |ps| matches!(ps[0].sync.status().state, State::Failed {message} if message.contains("Sign out")),
    );
    assert_eq!(server.store.list_accounts().unwrap().len(), 1);
    for (login, why) in [
        ("other@example.org", "owns this profile"),
        (email, "has changed"),
    ] {
        copied.sync.request(Request::SignIn {
            server: server.url.clone(),
            email: login.to_owned(),
            password: Secret::new("review-passphrase-2026".to_owned()),
        });
        wait_until(
            &mut [&mut copied],
            Duration::from_secs(10),
            |ps| matches!(ps[0].sync.status().state,State::Failed{message} if message.contains(why)),
        );
        assert_eq!(copied.browser.ledger_device_id().unwrap(), source);
        assert!(super::SecretStore::load(&FileSecret::for_data_dir(&copy))
            .unwrap()
            .is_none());
        assert_eq!(server.stream_head(source), head);
    }
    let srv = rusqlite::Connection::open(server._dir.path().join("sync.sqlite3")).unwrap();
    let sessions: i64 = srv
        .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(sessions, 1);
    drop(copied);
    db.execute("UPDATE sync_state SET bound_to=?1", [&bound])
        .unwrap();
    assert!(
        super::ProfileAccount::read(&Browser::open(&path).unwrap(), here(&copy).as_ref())
            .unwrap()
            .unwrap()
            .copied
    );
}

#[test]
fn copied_profile_moves_only_reviewed_trees_after_catching_up() {
    let server = TestServer::start_in(
        tempfile::tempdir().unwrap(),
        SignupMode::Open,
        None,
        |state| {
            state.streams_page_item_limit = 1;
        },
    );
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("original");
    let mut original = Profile::open(dir.clone(), "Original");
    let email = "trees@example.org";
    let pages = ["Fir", "Banyan", "Cedar", "Maple", "Elm"]
        .map(|name| original.commit_root(&format!("https://example.org/{name}"), name));
    original
        .browser
        .place_tree(TreeId(pages[0]), Move::Pin(true))
        .unwrap();
    review_sign_up(&mut original, &server, email);
    let source = original.browser.ledger_device_id().unwrap();
    let copy = root.path().join("copy");
    std::fs::create_dir(&copy).unwrap();
    let db = copy.join("forest.sqlite3");
    rusqlite::Connection::open(dir.join("forest.sqlite3"))
        .unwrap()
        .execute("VACUUM INTO ?1", [db.to_str().unwrap()])
        .unwrap();
    let mut gpui = open_bound_profile(&copy);
    wait_until(&mut [&mut gpui], Duration::from_secs(5), |ps| {
        matches!(
            ps[0].sync.status().state,
            State::NeedsPassword {
                reason: PasswordReason::CopiedProfile
            }
        )
    });
    gpui.browser
        .set_tree_note(TreeId(pages[1]), "new note")
        .unwrap();
    gpui.browser
        .set_tree_note(TreeId(pages[1]), "edited before sign-in")
        .unwrap();
    let writer: String = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT stamp_dev FROM sync_ledger WHERE value LIKE '%edited before sign-in%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_ne!(writer, source.to_string());
    let before = gpui.forest();
    gpui.sync.review_tabs(&mut gpui.browser, true).unwrap();
    let initial_head = server.stream_head(source);
    for edit in 1..=64 {
        original
            .browser
            .set_tree_note(TreeId(pages[3]), &format!("remote edit {edit}"))
            .unwrap();
        original.sync.poke();
        original.sync.request(Request::SyncNow);
        wait_until(&mut [&mut original], Duration::from_secs(5), |_| {
            server.stream_head(source) >= initial_head + edit
        });
    }
    original
        .browser
        .place_tree(TreeId(pages[2]), Move::History)
        .unwrap();
    original.sync.poke();
    original.sync.request(Request::SyncNow);
    wait_until(&mut [&mut original], Duration::from_secs(10), |ps| {
        ps[0]
            .browser
            .ledger_pending_count(&super::Pass::new())
            .unwrap()
            == 0
    });
    let head = server.stream_head(source);
    assert!(head > initial_head + 64);
    gpui.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: email.into(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        gpui.pump_once();
        if let Some(result) = gpui.sync.settle_tabs(&mut gpui.browser).unwrap() {
            assert_eq!(result, (4, 1));
            break;
        }
        assert!(Instant::now() < deadline, "{:?}", gpui.sync.status().state);
        std::thread::sleep(Duration::from_millis(20));
    }
    let after = gpui.forest();
    let tabs = |f: &ForestProjection| {
        f.tabs()
            .iter()
            .filter(|t| t.id != TreeId(pages[2]))
            .map(|t| (t.id, t.place.pinned(), t.last_visit))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        after.tree(TreeId(pages[3])).unwrap().note.as_deref(),
        Some("remote edit 64")
    );
    assert_eq!(after.tabs().len(), 4);
    assert_eq!(tabs(&before), tabs(&after));
    assert_eq!(before.current(), after.current());
    assert_ne!(gpui.browser.ledger_device_id().unwrap(), source);
    assert_eq!(server.stream_head(source), head);
    assert!(gpui.sync.settle_tabs(&mut gpui.browser).unwrap().is_none());
    gpui.sync.request(Request::SyncNow);
    wait_until(
        &mut [&mut gpui, &mut original],
        Duration::from_secs(15),
        |ps| {
            let f = ps[1].forest();
            f.tabs().is_empty()
                && f.tree(TreeId(pages[1])).unwrap().note.as_deref()
                    == Some("edited before sign-in")
        },
    );
    drop(gpui);
    let mut restarted = open_bound_profile(&copy);
    wait_until(&mut [&mut restarted], Duration::from_secs(10), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    assert!(restarted
        .sync
        .settle_tabs(&mut restarted.browser)
        .unwrap()
        .is_none());
    assert_eq!(tabs(&before), tabs(&restarted.forest()));
}

#[test]
fn different_keyring_account_keeps_the_profile_and_its_device() {
    use super::SecretStore;
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("first");
    let other = root.path().join("second");
    let mut first = Profile::open(dir.clone(), "Original");
    let mut second = Profile::open(other.clone(), "Other");
    first.commit_root("https://example.org/a", "First");
    let email = "first@example.org";
    review_sign_up(&mut first, &server, email);
    review_sign_up(&mut second, &server, "other@example.org");
    let id = first.browser.ledger_device_id().unwrap();
    drop(first);
    drop(second);
    let wrong = FileSecret::for_data_dir(&other).load().unwrap().unwrap();
    FileSecret::for_data_dir(&dir).save(&wrong).unwrap();
    let mut first = open_bound_profile(&dir);
    pump_for(&mut first, Duration::from_millis(450));
    assert!(
        matches!(first.sync.status().state,State::Failed{message} if message.contains("another account"))
    );
    assert_eq!(first.browser.ledger_device_id().unwrap(), id);
    assert_eq!(first.forest().tabs().len(), 1);
    first.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: email.into(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut first], Duration::from_secs(15), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    assert_eq!(first.browser.ledger_device_id().unwrap(), id);
    assert_eq!(first.forest().tabs().len(), 1);
}

#[test]
fn sync_server_selection_rejects_ambiguous_destinations() {
    use super::SyncServer;
    let private = SyncServer::parse("  https://ALFRED.example/sync/  ").unwrap();
    assert_eq!(private.url().as_str(), "https://alfred.example/sync");
    assert!(SyncServer::parse("http://127.0.0.1:8787").is_ok());
    for bad in [
        "",
        "not a URL",
        "http://public.example",
        "https://user@host",
        "https://host/path|other",
        "https://host/path?token=abc",
        "https://host/#private",
        "file:///tmp/dir",
    ] {
        assert!(SyncServer::parse(bad).is_err());
    }
}

#[test]
fn sync_code_enrolls_and_restores_a_tree_on_another_device() {
    use super::{SyncCode, SyncServer};
    let server = TestServer::start(SignupMode::Invite);
    let endpoint = SyncServer::parse(server.url.as_str()).unwrap();
    let code = SyncCode::generate(endpoint.clone()).unwrap();
    let saved = Secret::new(code.expose().to_owned());
    assert!(server.store.list_accounts().unwrap().is_empty());
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("first"), "Laptop");
    a.sync.request(code.create(Some(server.create_invite())));
    drop(code);
    wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    let owner = a.sync.status().account.unwrap();
    assert!(SyncCode::is_login(&owner.email));
    assert!(!format!("{owner:?}").contains(saved.expose()));
    let tree = a.commit_root("https://example.test/kit", "Email-free sync");
    let mut b = Profile::open(root.path().join("second"), "Phone");
    let restored = SyncCode::parse(endpoint, saved.expose()).unwrap();
    b.sync.request(restored.join());
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
        ps[1].forest().tree(TreeId(tree)).is_some_and(|t| {
            t.place
                == Place::Elsewhere {
                    device: owner.this_device,
                }
        })
    });
    assert_ne!(
        b.sync.status().account.unwrap().this_device,
        owner.this_device
    );
    assert_eq!(server.store.list_accounts().unwrap().len(), 1);
}

#[test]
fn sync_code_checks_destination_typing_and_profile_before_connecting() {
    use super::{SyncCode, SyncServer};
    let server = SyncServer::parse("https://example.test/one/").unwrap();
    let code = SyncCode::generate(server.clone()).unwrap();
    let typed = code.expose().to_lowercase().replace('-', " ");
    let parsed = SyncCode::parse(server.clone(), &typed).unwrap();
    assert!(parsed.expose() == code.expose());
    let Request::SignIn {
        email, password, ..
    } = parsed.join()
    else {
        panic!()
    };
    assert!(SyncCode::is_login(&email));
    assert!(!SyncCode::is_login("cs1-user@sync.invalid"));
    assert!(matches!(parsed.unlock(&email), Ok(Request::Unlock { .. })));
    assert!(parsed.unlock("other@example.test").is_err());
    let debug = format!("{code:?}");
    assert!(!debug.contains(code.expose()) && !debug.contains(password.expose()));
    let other = SyncServer::parse("https://example.test/two").unwrap();
    let error = SyncCode::parse(other, &typed).unwrap_err();
    assert!(!format!("{error:?}").contains(&typed));
    let mut bad = typed.clone();
    bad.replace_range(4..5, if &typed[4..5] == "0" { "1" } else { "0" });
    for input in [&bad[..], &typed[1..], "", "CS1-💥", &"1".repeat(1000)] {
        assert!(SyncCode::parse(server.clone(), input).is_err());
    }
}

#[test]
fn sync_code_v1_saved_copy_still_opens_the_same_login() {
    let saved = "CS1-000G40R4-0M30E209-185GR38E-1W8124GK-2GAHC5RR-34D1P70X-3RFJ0892-4CG0MGFJ";
    let server = super::SyncServer::parse("https://example.test/one/").unwrap();
    let code = super::SyncCode::parse(server, saved).unwrap();
    let Request::SignIn {
        email, password, ..
    } = code.join()
    else {
        panic!()
    };
    assert_eq!(email, "cs1-000102030405060708090a0b0c0d0e0f@sync.invalid");
    assert!(password.expose() == "208H44RM2MB1E60S38DHR78Y3WG228H3");
    assert_eq!(code.expose(), saved);
}

#[test]
fn sync_code_pairing_accepts_only_a_complete_matching_group() {
    use super::{SyncCode, SyncServer};
    let server = SyncServer::parse("https://sync.example.test:8443/base/").unwrap();
    let code = SyncCode::generate(server.clone()).unwrap();
    let payload = code.pairing_text();
    let text = payload.expose();
    let read = SyncCode::from_pairing(text).unwrap();
    assert!(read.expose() == code.expose());
    assert_eq!(read.server(), &server);
    assert!(!format!("{payload:?}").contains(code.expose()));
    let Request::SignIn { email, .. } = read.join() else {
        panic!()
    };
    let other = SyncCode::generate(server).unwrap();
    assert!(code.rotate(&other, &email).is_err());
    assert!(code.rotate(&read, &email).is_err());
    assert!(code
        .rotate(&code.replacement().unwrap(), "another@example.test")
        .is_err());
    for bad in [
        code.expose().to_owned(),
        text.replace("SYNC-1", "SYNC-2"),
        text.replace("https://", "http://"),
        text.replace("sync.example", "other.example"),
        text.replace("/base", "/base/"),
        text.replace("https://", "https://user@"),
        format!("{text}\nextra"),
        format!("{text}{}", "x".repeat(4096)),
    ] {
        let err = SyncCode::from_pairing(&bad).unwrap_err();
        assert!(!format!("{err:?}").contains(code.expose()));
    }
}

#[test]
fn sync_code_rotation_locks_siblings_and_preserves_group_data() {
    use super::{PasswordReason, SyncCode, SyncServer};
    let server = TestServer::start(SignupMode::Open);
    let old = SyncCode::generate(SyncServer::parse(server.url.as_str()).unwrap()).unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("a"), "Desktop");
    let mut b = Profile::open(root.path().join("b"), "Phone");
    let timeout = Duration::from_secs(20);
    a.sync.request(old.create(None));
    wait_until(&mut [&mut a], timeout, |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    let owner = a.sync.status().account.unwrap();
    let tree = a.commit_root("https://example.test/keep", "Keep this tree");
    b.sync.request(
        SyncCode::from_pairing(old.pairing_text().expose())
            .unwrap()
            .join(),
    );
    wait_until(&mut [&mut a, &mut b], timeout, |ps| {
        ps[1].forest().tree(TreeId(tree)).is_some()
    });
    let phone = b.sync.status().account.unwrap();
    let new = old.replacement().unwrap();
    a.sync.request(old.rotate(&new, &owner.email).unwrap());
    wait_until(&mut [&mut a, &mut b], timeout, |ps| {
        ps[0].sync.status().notice == Some(Notice::PasswordChanged)
            && ps[1].sync.status().state
                == State::NeedsPassword {
                    reason: PasswordReason::PasswordChanged,
                }
    });
    assert_eq!(
        a.sync.status().account.unwrap().this_device,
        owner.this_device
    );
    let abandoned = old.replacement().unwrap();
    a.sync
        .request(old.rotate(&abandoned, &owner.email).unwrap());
    wait_until(
        &mut [&mut a],
        timeout,
        |ps| matches!(ps[0].sync.status().state, State::Failed { ref message } if message.contains("current sync code")),
    );
    assert_eq!(
        a.sync.status().account.unwrap().this_device,
        owner.this_device
    );
    let mut c = Profile::open(root.path().join("c"), "New device");
    c.sync.request(
        SyncCode::from_pairing(old.pairing_text().expose())
            .unwrap()
            .join(),
    );
    wait_until(
        &mut [&mut c],
        timeout,
        |ps| matches!(ps[0].sync.status().state, State::Failed { ref message } if message.contains("latest sync code")),
    );
    assert!(c.sync.status().account.is_none());
    let after = a.commit_root("https://example.test/after", "After rotation");
    let scanned = SyncCode::from_pairing(new.pairing_text().expose()).unwrap();
    b.sync.request(scanned.unlock(&phone.email).unwrap());
    c.sync.request(scanned.join());
    wait_until(&mut [&mut a, &mut b, &mut c], timeout, |ps| {
        ps[1].forest().tree(TreeId(after)).is_some()
            && ps[2].forest().tree(TreeId(tree)).is_some()
            && ps[2].forest().tree(TreeId(after)).is_some()
    });
    assert_eq!(
        b.sync.status().account.unwrap().this_device,
        phone.this_device
    );
    assert_eq!(server.store.list_accounts().unwrap().len(), 1);
}

fn email_pairing(profile: &Profile) -> Secret {
    let (tx, rx) = std::sync::mpsc::channel();
    profile.sync.request(Request::CreatePairing {
        done: Box::new(move |result| tx.send(result).unwrap()),
    });
    rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap()
}

#[test]
fn email_pairing_restores_existing_trees_once_and_preserves_password_sign_in() {
    use super::EmailPairing;
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("a"), "Desktop");
    let email = "Owner@example.com";
    review_sign_up(&mut a, &server, email);
    let owner = a.sync.status().account.unwrap();
    let tree = a.commit_root("https://example.test/keep", "Existing tree");
    let qr = email_pairing(&a);
    let text = qr.expose();
    assert!(!text.contains("review-passphrase-2026"));
    assert!(EmailPairing::parse(&format!("{text}\n")).is_err());
    assert!(EmailPairing::parse(&text.replace("127.0.0.1", "localhost")).is_err());
    let pairing = EmailPairing::parse(text).unwrap();
    assert_eq!(pairing.server().url(), &server.url);
    assert_eq!(pairing.email(), email);
    let mut b = Profile::open(root.path().join("b"), "Tablet");
    b.sync.request(Request::JoinPairing(pairing));
    let timeout = Duration::from_secs(20);
    wait_until(&mut [&mut a, &mut b], timeout, |ps| {
        ps[1].forest().tree(TreeId(tree)).is_some()
    });
    let tablet = b.sync.status().account.unwrap();
    assert_eq!(tablet.email, email);
    assert_ne!(owner.this_device, tablet.this_device);
    let mut c = Profile::open(root.path().join("c"), "Other");
    c.sync
        .request(Request::JoinPairing(EmailPairing::parse(text).unwrap()));
    wait_until(
        &mut [&mut c],
        timeout,
        |ps| matches!(ps[0].sync.status().state, State::Failed { ref message } if message.contains("already used")),
    );
    assert!(c.sync.status().account.is_none());
    c.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: email.into(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    let next = b.commit_root("https://example.test/new", "From tablet");
    wait_until(&mut [&mut a, &mut b, &mut c], timeout, |ps| {
        ps.iter().all(|p| p.forest().tree(TreeId(next)).is_some())
    });
    assert_eq!(server.store.list_accounts().unwrap().len(), 1);
    assert_eq!(
        a.sync.status().account.unwrap().this_device,
        owner.this_device
    );
}

#[test]
fn email_pairing_is_invalidated_by_a_password_change_on_the_issuing_device() {
    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("a"), "Desktop");
    review_sign_up(&mut a, &server, "owner@example.com");
    let qr = email_pairing(&a);
    a.sync.request(Request::ChangePassword {
        current: Secret::new("review-passphrase-2026".to_owned()),
        new: Secret::new("fresh-passphrase-2026".to_owned()),
    });
    wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
        ps[0].sync.status().notice == Some(Notice::PasswordChanged)
    });
    let mut b = Profile::open(root.path().join("b"), "Tablet");
    b.sync.request(Request::JoinPairing(
        super::EmailPairing::parse(qr.expose()).unwrap(),
    ));
    wait_until(
        &mut [&mut b],
        Duration::from_secs(10),
        |ps| matches!(ps[0].sync.status().state, State::Failed { ref message } if message.contains("expired")),
    );
    assert!(b.sync.status().account.is_none());
}

#[test]
fn workspace_syncs_a_named_group_and_offline_note_to_a_second_profile() {
    use super::{SyncCode, SyncServer};
    use crate::browser::{NamedSession, SessionId};
    let server = TestServer::start(SignupMode::Invite);
    let endpoint = SyncServer::parse(server.url.as_str()).unwrap();
    let code = SyncCode::generate(endpoint.clone()).unwrap();
    let second = SyncCode::parse(endpoint, code.expose()).unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut a = Profile::open(root.path().join("first"), "Laptop");
    let page = a.commit_root("https://example.test/kit", "Kitchen");
    let note = a
        .browser
        .create_note(NavigationTarget::Root, "Shelves\n100 cm")
        .unwrap();
    let group = NamedSession {
        id: SessionId::fresh(),
        title: "Remodel".into(),
        trees: vec![TreeId(page), TreeId(note)],
    };
    a.browser.update_sessions(&[], &[group]).unwrap();
    a.sync.request(code.create(Some(server.create_invite())));
    wait_until(&mut [&mut a], Duration::from_secs(20), |ps| {
        matches!(ps[0].sync.status().state, State::UpToDate { .. })
    });
    let mut b = Profile::open(root.path().join("second"), "Phone");
    b.sync.request(second.join());
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
        let db = &ps[1].browser;
        db.named_sessions().unwrap().iter().any(|g| {
            g.title == "Remodel"
                && g.trees.contains(&TreeId(page))
                && g.trees.contains(&TreeId(note))
        }) && db
            .note_versions(note)
            .is_ok_and(|v| v[0].text == "Shelves\n100 cm")
    });
    let groups = b.browser.named_sessions().unwrap();
    let mut edited = groups.clone();
    edited[0].title = "Kitchen renovation".into();
    b.browser.update_sessions(&groups, &edited).unwrap();
    let base = b.browser.note_versions(note).unwrap().remove(0);
    b.browser
        .save_note(note, &base.revision, "Shelves\n102 cm")
        .unwrap();
    b.sync.poke();
    wait_until(&mut [&mut a, &mut b], Duration::from_secs(20), |ps| {
        ps[0].browser.named_sessions().unwrap() == edited
            && ps[0].browser.note_versions(note).unwrap()[0].text == "Shelves\n102 cm"
    });
}

#[test]
fn image_previews_arrive_before_requested_originals() -> anyhow::Result<()> {
    use crate::browser::{ImageDownload, ImageSettings};
    use image::{ImageFormat, RgbaImage};

    let server = TestServer::start(SignupMode::Open);
    let root = tempfile::tempdir()?;
    let mut a = Profile::open(root.path().join("a"), "Desktop");
    let email = "images@example.test";
    review_sign_up(&mut a, &server, email);
    server.store.set_quota(email, 1024 * 1024)?;
    let mut pixels = RgbaImage::new(1536, 896);
    getrandom::fill(pixels.as_mut()).unwrap();
    let mut bytes = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut bytes, ImageFormat::Png)?;
    let bytes = bytes.into_inner();
    assert!(bytes.len() > 4 * 1024 * 1024);
    let settings = ImageSettings {
        upload_originals: true,
        download: ImageDownload::OnDemand,
    };
    a.browser.set_image_settings(settings)?;
    let id = a
        .browser
        .create_image(NavigationTarget::Root, "Lake", &bytes)?;
    a.sync.poke();
    let dir = root.path().join("b");
    let mut b = Profile::open(dir.clone(), "Phone");
    b.sync.request(Request::SignIn {
        server: server.url.clone(),
        email: email.into(),
        password: Secret::new("review-passphrase-2026".to_owned()),
    });
    let timeout = Duration::from_secs(30);
    wait_until(&mut [&mut a, &mut b], timeout, |p| {
        p[0].browser.image_tab(id).unwrap().status.contains("full")
            && p[1]
                .browser
                .image_tab(id)
                .is_ok_and(|t| t.preview.is_some())
    });
    let remote = b.browser.image_tab(id)?;
    assert!(remote.original.is_none());
    let preview = std::fs::read(remote.preview.unwrap())?;
    assert_eq!(
        preview,
        std::fs::read(a.browser.image_tab(id)?.preview.unwrap())?
    );
    let web = a.commit_root("https://example.test/after", "Another tab");
    wait_until(&mut [&mut a, &mut b], timeout, |p| {
        p[1].browser.visit(web).is_ok()
    });
    b.browser.request_image(id)?;
    drop(b);
    server.store.set_quota(email, 32 * 1024 * 1024)?;
    a.browser.set_image_settings(settings)?;
    a.sync.poke();
    let mut b = Profile::open(dir, "Phone");
    wait_until(&mut [&mut a, &mut b], timeout, |p| {
        p[1].browser.image_tab(id).unwrap().original.is_some()
    });
    let original = b.browser.image_tab(id)?.original.unwrap();
    assert_eq!(std::fs::read(&original)?, bytes);
    b.browser.keep_image(id, true)?;
    b.browser.clear_image_cache()?;
    assert!(original.exists());
    b.browser.keep_image(id, false)?;
    b.browser.clear_image_cache()?;
    assert!(!original.exists());
    assert_eq!(
        std::fs::read(b.browser.image_tab(id)?.preview.unwrap())?,
        preview
    );

    let db = rusqlite::Connection::open(server._dir.path().join("sync.sqlite3"))?;
    let saved = db
        .prepare("SELECT id,body FROM assets")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(saved.len(), 2);
    assert_ne!(saved[0].0, saved[1].0);
    for (opaque, body) in saved {
        assert!(!a.browser.visit(id)?.url.as_str().contains(&opaque));
        for plain in [&bytes, &preview] {
            assert!(!body.windows(32).any(|window| window == &plain[..32]));
        }
    }
    Ok(())
}
