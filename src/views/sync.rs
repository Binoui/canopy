use std::collections::{BTreeMap, HashMap};
#[cfg(feature = "vault")]
use std::sync::Arc;

use crate::{
    browser::{
        ledger::{Applied, SyncDeviceInfo},
        Browser, Place, VisitId,
    },
    forest::{ForestProjection, TreeSummary},
};

pub use crate::browser::ledger::DeviceKind;
pub use crate::browser::DeviceId;

use super::{badge, tree_badge, EngineEffect, Error, PageBadge, TreeBadge, Update, ViewKey, Views};

/// Trees currently open on one remote device.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ElsewhereGroup {
    pub device_id: DeviceId,
    pub device_name: String,
    pub device_kind: Option<DeviceKind>,
    pub last_seen_ms: Option<i64>,
    pub trees: Vec<ElsewhereTree>,
}

/// One tree open on another device, with its resting page and waiting pages for direct opening.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ElsewhereTree {
    pub tree: TreeBadge,
    pub resting: PageBadge,
    pub pages: usize,
    pub waiting: usize,
    pub saved: bool,
    pub waiting_pages: Vec<PageBadge>,
}

/// Result of pumping the sync driver on the store thread.
#[cfg(feature = "sync")]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SyncPump {
    pub update: Update,
    pub status: Option<crate::sync::Status>,
    pub logins_changed: bool,
}

pub(super) fn device_map(browser: &Browser) -> Result<HashMap<DeviceId, SyncDeviceInfo>, Error> {
    Ok(browser
        .sync_devices()?
        .into_iter()
        .map(|device| (device.id, device))
        .collect())
}

pub(super) fn device_name(devices: &HashMap<DeviceId, SyncDeviceInfo>, id: DeviceId) -> String {
    devices
        .get(&id)
        .map(|info| info.name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or("another device")
        .to_owned()
}

pub(super) fn elsewhere_groups(
    forest: &ForestProjection,
    devices: &HashMap<DeviceId, SyncDeviceInfo>,
) -> Vec<ElsewhereGroup> {
    let mut by_device: BTreeMap<DeviceId, Vec<&TreeSummary>> = BTreeMap::new();
    for tree in forest.trees() {
        if let Some(device) = tree.place.open_elsewhere() {
            by_device.entry(device).or_default().push(tree);
        }
    }
    if by_device.is_empty() {
        return Vec::new();
    }
    let mut groups: Vec<ElsewhereGroup> = by_device
        .into_iter()
        .map(|(device_id, trees)| {
            let info = devices.get(&device_id);
            let device_name = info
                .map(|d| d.name.trim())
                .filter(|name| !name.is_empty())
                .unwrap_or("Another device")
                .to_owned();
            let device_kind = info.map(|d| d.kind);
            let last_seen_ms = info.and_then(|d| d.last_seen_ms);
            let trees = trees
                .into_iter()
                .map(|tree| {
                    let mut waiting_pages = Vec::new();
                    let mut stack = vec![tree.id.root()];
                    while let Some(id) = stack.pop() {
                        if forest.is_waiting(id) {
                            if let Some(visit) = forest.visit(id) {
                                waiting_pages.push(badge(visit));
                            }
                        }
                        stack.extend(forest.children(id).iter().rev());
                    }
                    let resting = forest
                        .visit(tree.last_visit)
                        .or_else(|| forest.visit(tree.id.root()))
                        .expect("a tree has a resting or root page");
                    ElsewhereTree {
                        tree: tree_badge(forest, tree, None),
                        resting: badge(resting),
                        pages: tree.page_count,
                        waiting: tree.dot_count,
                        saved: matches!(tree.place, Place::Shelf { .. }),
                        waiting_pages,
                    }
                })
                .collect();
            ElsewhereGroup {
                device_id,
                device_name,
                device_kind,
                last_seen_ms,
                trees,
            }
        })
        .collect();
    groups.sort_by(|a, b| {
        b.last_seen_ms
            .unwrap_or(0)
            .cmp(&a.last_seen_ms.unwrap_or(0))
            .then_with(|| a.device_name.cmp(&b.device_name))
            .then_with(|| a.device_id.cmp(&b.device_id))
    });
    groups
}

impl Views {
    /// Remote trees open on other synced devices, grouped by device.
    pub fn elsewhere(&mut self) -> Result<Vec<ElsewhereGroup>, Error> {
        let all = self.all_forest()?;
        let devices = device_map(&self.browser)?;
        Ok(elsewhere_groups(&all, &devices))
    }

    /// Reconciles live views, caches, and the published frame after sync applies remote changes.
    pub fn apply_sync(&mut self, applied: Applied) -> Result<Update, Error> {
        self.moved_places();
        self.suggested = None;
        self.page_facts = None;
        let open = self.forest()?;
        let mut update = Update::default();

        if !applied.removed.is_empty() {
            let mut forgotten: Vec<VisitId> = applied.removed.iter().copied().collect();
            forgotten.sort_by_key(ToString::to_string);
            update.engine.push(EngineEffect::ForgetPages(forgotten));
        }

        let gone: Vec<ViewKey> = self
            .views
            .iter()
            .filter(|(&key, view)| {
                let holds_removed = view.page().is_some_and(|p| applied.removed.contains(&p))
                    || view
                        .navigation
                        .pending_anchor()
                        .is_some_and(|p| applied.removed.contains(&p));
                if holds_removed {
                    return true;
                }
                // Retire hidden views whose tree moved off this device, while keeping the
                // foreground view undisturbed when its page still exists.
                if self.shown != Some(key) {
                    return view.page().is_some_and(|p| !open.is_drawn(p))
                        || view
                            .navigation
                            .pending_anchor()
                            .is_some_and(|p| !open.is_drawn(p));
                }
                false
            })
            .map(|(&key, _)| key)
            .collect();

        let mut shown_gone = false;
        for key in &gone {
            self.views.remove(key);
            if self.shown == Some(*key) {
                self.shown = None;
                shown_gone = true;
            }
        }
        for key in gone {
            update.engine.push(EngineEffect::Retire(key));
        }

        for (&key, view) in &mut self.views {
            let keep_elsewhere_foreground =
                self.shown == Some(key) && view.page().is_some_and(|p| !open.is_drawn(p));
            view.slots.unbind(|v| {
                applied.removed.contains(&v) || (!keep_elsewhere_foreground && !open.is_drawn(v))
            });
        }

        self.offer.take_if(|offer| {
            !self.views.contains_key(&offer.from.view) || applied.removed.contains(&offer.from.page)
        });

        if shown_gone {
            if let Some(current) = open.current().filter(|&p| open.is_drawn(p)) {
                self.open(current, &mut update)?;
            } else {
                self.shown = None;
            }
        }

        let frame = self.frame_now()?;
        if self.frame.as_ref() != Some(&frame) {
            self.frame = Some(frame.clone());
            update.frame = Some(frame);
        }
        Ok(update)
    }

    #[cfg(feature = "sync")]
    pub fn with_sync(browser: Browser, start: crate::sync::Start) -> Result<Self, Error> {
        let sync = crate::sync::Sync::start_for_profile(start, &browser)?;
        let mut views = Self::new(browser);
        views.sync = Some(sync);
        Ok(views)
    }

    #[cfg(feature = "vault")]
    pub fn attach_logins(&mut self, logins: Arc<crate::logins::Logins>) {
        #[cfg(feature = "sync")]
        if let Some(sync) = &self.sync {
            logins.set_wake(sync.poker());
            sync.poke();
        }
        self.logins = Some(logins);
    }

    #[cfg(feature = "sync")]
    pub fn sync_request(&self, request: crate::sync::Request) {
        if let Some(sync) = &self.sync {
            sync.request(request);
        }
    }

    #[cfg(feature = "sync")]
    pub fn sync_identity(&self) -> Result<Option<(url::Url, String)>, Error> {
        Ok(crate::sync::ProfileAccount::read(&self.browser, None)?
            .map(|account| (account.server, account.email)))
    }

    #[cfg(feature = "sync")]
    pub fn sync_status(&self) -> crate::sync::Status {
        self.sync
            .as_ref()
            .map_or_else(crate::sync::Status::default, crate::sync::Sync::status)
    }

    #[cfg(feature = "sync")]
    pub fn sync_pump(&mut self) -> Result<SyncPump, Error> {
        let Some(sync) = &self.sync else {
            return Ok(SyncPump::default());
        };
        let pump = sync.pump_with(&mut self.browser, self.logins.as_deref());
        let update = if let Some(applied) = pump.applied {
            if let Some(status) = &pump.status {
                self.sync_devices_snapshot = status
                    .account
                    .as_ref()
                    .map(|a| a.devices.clone())
                    .unwrap_or_default();
            }
            self.apply_sync(applied)?
        } else if let Some(status) = &pump.status {
            let devices = status
                .account
                .as_ref()
                .map(|a| a.devices.clone())
                .unwrap_or_default();
            if devices != self.sync_devices_snapshot {
                self.sync_devices_snapshot = devices;
                self.moved_places();
                let mut update = Update::default();
                let frame = self.frame_now()?;
                if self.frame.as_ref() != Some(&frame) {
                    self.frame = Some(frame.clone());
                    update.frame = Some(frame);
                }
                update
            } else {
                Update::default()
            }
        } else {
            Update::default()
        };
        Ok(SyncPump {
            update,
            status: pump.status,
            logins_changed: pump.logins_changed,
        })
    }

    #[cfg(feature = "sync")]
    pub(super) fn poke_sync(&self) {
        if let Some(sync) = &self.sync {
            sync.poke();
        }
    }
}

#[cfg(all(test, feature = "sync", not(target_os = "android")))]
mod tests {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use std::time::{Duration, Instant};

    use canopy_sync_server::config::{Config, ConfigFile, ServerHashParams, SignupMode};
    use canopy_sync_server::crypto::ServerSecret;
    use canopy_sync_server::routes::AppState;
    use canopy_sync_server::store::Store;
    use url::Url;

    use crate::address::WebOrigin;
    use crate::browser::Browser;
    use crate::logins::{Login, Logins};
    use crate::secret::Secret;
    use crate::secrets::{FileSecret, Purpose};
    use crate::sync::{DeviceKind, DeviceLabel, Installation, Request, Start, State};

    use super::Views;

    struct SyncServer {
        url: Url,
        shutdown: Option<tokio::sync::oneshot::Sender<()>>,
        handle: Option<std::thread::JoinHandle<()>>,
        _dir: tempfile::TempDir,
    }

    impl SyncServer {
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
            let store = Store::open(&dir.path().join("sync.sqlite3")).expect("server store");
            let secret = ServerSecret::load_or_create(&dir.path().join("server.secret"))
                .expect("server secret");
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
            Self {
                url: Url::parse(&format!("http://{addr}")).expect("server url"),
                shutdown: Some(stop_tx),
                handle: Some(handle),
                _dir: dir,
            }
        }
    }

    impl Drop for SyncServer {
        fn drop(&mut self) {
            if let Some(tx) = self.shutdown.take() {
                let _ = tx.send(());
            }
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    struct SyncedPhone {
        views: Views,
        vault: Arc<Logins>,
        wakes: Arc<AtomicUsize>,
        logins_changes: usize,
        _dir: tempfile::TempDir,
    }

    impl SyncedPhone {
        fn open(name: &str, install_id: &str) -> Self {
            let dir = tempfile::tempdir().expect("phone tempdir");
            let browser = Browser::open(&dir.path().join("forest.sqlite3")).expect("open browser");
            let wakes = Arc::new(AtomicUsize::new(0));
            let wake_counter = Arc::clone(&wakes);
            let start = Start {
                device: DeviceLabel {
                    name: name.to_owned(),
                    kind: DeviceKind::Phone,
                },
                secrets: Box::new(FileSecret::new(dir.path(), Purpose::Sync)),
                wake: Arc::new(move || {
                    wake_counter.fetch_add(1, Ordering::SeqCst);
                }),
                installation: Installation::from_id(install_id, dir.path()),
            };
            let mut views = Views::with_sync(browser, start).unwrap();
            let vault = Arc::new(
                Logins::open_with(
                    dir.path(),
                    Box::new(FileSecret::new(dir.path(), Purpose::Logins)),
                )
                .expect("open vault"),
            );
            views.attach_logins(Arc::clone(&vault));
            Self {
                views,
                vault,
                wakes,
                logins_changes: 0,
                _dir: dir,
            }
        }

        fn pump(&mut self) -> bool {
            let pumped = self.views.sync_pump().expect("sync pump");
            if pumped.logins_changed {
                self.logins_changes += 1;
            }
            pumped.status.is_some() || pumped.logins_changed || pumped.update.frame.is_some()
        }
    }

    fn pump_until(
        phones: &mut [&mut SyncedPhone],
        timeout: Duration,
        done: impl Fn(&[&mut SyncedPhone]) -> bool,
    ) {
        let deadline = Instant::now() + timeout;
        loop {
            let mut progressed = false;
            for phone in phones.iter_mut() {
                if phone.pump() {
                    progressed = true;
                }
            }
            if done(phones) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for synced phone vault"
            );
            if !progressed {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    #[test]
    fn attach_logins_wakes_sync_and_reports_logins_changed() {
        let server = SyncServer::start();
        let mut phone_a = SyncedPhone::open("Phone A", "install-a");
        let mut phone_b = SyncedPhone::open("Phone B", "install-b");

        phone_a.views.sync_request(Request::SignUp {
            server: server.url.clone(),
            email: "alice@canopy.test".into(),
            password: Secret::new("correct-horse-battery-staple".into()),
            invite: None,
        });
        pump_until(&mut [&mut phone_a], Duration::from_secs(15), |p| {
            matches!(p[0].views.sync_status().state, State::UpToDate { .. })
        });

        phone_b.views.sync_request(Request::SignIn {
            server: server.url.clone(),
            email: "alice@canopy.test".into(),
            password: Secret::new("correct-horse-battery-staple".into()),
        });
        pump_until(
            &mut [&mut phone_a, &mut phone_b],
            Duration::from_secs(15),
            |p| {
                matches!(p[0].views.sync_status().state, State::UpToDate { .. })
                    && matches!(p[1].views.sync_status().state, State::UpToDate { .. })
            },
        );

        phone_a.wakes.store(0, Ordering::SeqCst);
        phone_b.logins_changes = 0;

        let origin = WebOrigin::of(&Url::parse("https://example.org/login").unwrap()).unwrap();
        phone_a
            .vault
            .add(Login {
                origin,
                username: "alice".into(),
                password: Secret::new("s3cr3t-pass".into()),
                last_used: 1_700_000_000_000,
            })
            .expect("add local login");

        pump_until(
            &mut [&mut phone_a, &mut phone_b],
            Duration::from_secs(15),
            |p| {
                p[0].wakes.load(Ordering::SeqCst) > 0
                    && p[1].logins_changes > 0
                    && p[1].vault.entries("").expect("entries").len() == 1
            },
        );

        let entries = phone_b.vault.entries("").expect("entries");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].origin.as_str(), "https://example.org");
        assert_eq!(entries[0].username, "alice");
        assert_eq!(
            phone_b
                .vault
                .secret(entries[0].id)
                .expect("secret")
                .expose(),
            "s3cr3t-pass"
        );
    }
}
