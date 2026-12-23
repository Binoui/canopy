use std::cell::RefCell;
use std::sync::{mpsc, Arc};

use url::Url;

pub(crate) mod client;
pub(crate) mod keys;
mod pairing;
pub use pairing::EmailPairing;
mod profile;
mod setup;
pub use profile::ProfileAccount;
pub use setup::{SyncCode, SyncServer};
#[cfg(test)]
mod tests;
pub(crate) mod vault;
pub(crate) mod worker;

pub use crate::browser::ledger::{Applied, DeviceKind, StreamHold, SyncDeviceInfo};
use crate::browser::ledger::{Binding, Disconnect, OwnStream, VaultBinding};
pub use crate::browser::DeviceId;
use crate::browser::{Browser, TreeId};
use crate::logins::{exchange::LoginsKey, Logins, LoginsError};
use crate::secret::Secret;
#[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
pub use crate::secrets::FileSecret;
#[cfg(all(target_os = "linux", feature = "desktop-profile"))]
pub use crate::secrets::KeyringSecret;
pub use crate::secrets::{SecretError, SecretStore};
pub use zeroize::Zeroizing;

const SNAPSHOT_BATCH_THRESHOLD: usize = 256;
const SNAPSHOT_MIN_BYTES: usize = 1024 * 1024;

/// Called from a worker thread when the store owner should `pump`.
/// Must only schedule work on the store thread and return immediately.
pub type Waker = Arc<dyn Fn() + Send + std::marker::Sync>;

pub struct Start {
    pub device: DeviceLabel,
    pub secrets: Box<dyn SecretStore>,
    pub wake: Waker,
    /// `Installation::of(data_dir)`; `None` on a machine without an id.
    pub installation: Option<Installation>,
}

/// The machine and data folder a database runs from, hashed. The database records the one
/// that enrolled it; a database started by another installation is a copy, whatever the
/// keyring holds, and only the installation that enrolled it resumes its device id.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Installation(String);

impl Installation {
    /// `None` when neither `/etc/machine-id` nor `/var/lib/dbus/machine-id` holds an id.
    pub fn of(data_dir: &std::path::Path) -> Option<Self> {
        ["/etc/machine-id", "/var/lib/dbus/machine-id"]
            .iter()
            .find_map(|path| {
                let id = std::fs::read_to_string(path).ok()?;
                Self::from_id(&id, data_dir)
            })
    }

    /// Builds an installation fingerprint from a platform-supplied machine or app-instance id
    /// and the database's data directory. Returns `None` when `machine_id` is blank.
    pub fn from_id(machine_id: &str, data_dir: &std::path::Path) -> Option<Self> {
        let id = machine_id.trim();
        (!id.is_empty()).then(|| Self::on_machine(id, data_dir))
    }

    pub(crate) fn on_machine(machine_id: &str, data_dir: &std::path::Path) -> Self {
        use sha2::{Digest, Sha256};
        let canonical = data_dir
            .canonicalize()
            .unwrap_or_else(|_| data_dir.to_path_buf());
        let mut hash = Sha256::new();
        hash.update(b"canopy installation\0");
        hash.update(machine_id.as_bytes());
        hash.update([0]);
        hash.update(canonical.as_os_str().as_encoded_bytes());
        Self(
            hash.finalize()[..16]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        )
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceLabel {
    pub name: String,
    pub kind: DeviceKind,
}

/// Account actions and switches. Results arrive as `Status` from a later `pump`.
pub enum Request {
    CreatePairing {
        done: Box<dyn FnOnce(Result<Secret, String>) + Send>,
    },
    JoinPairing(EmailPairing),
    SignUp {
        server: Url,
        email: String,
        password: Secret,
        invite: Option<String>,
    },
    SignIn {
        server: Url,
        email: String,
        password: Secret,
    },
    SignOut,
    Unlock {
        password: Secret,
    },
    RotateCode {
        current: Secret,
        new: Secret,
    },
    ChangePassword {
        current: Secret,
        new: Secret,
    },
    MakeRecoveryKey {
        password: Secret,
    },
    Recover {
        server: Url,
        email: String,
        recovery_key: Secret,
        new_password: Secret,
    },
    ResetAccount {
        server: Url,
        email: String,
        code: String,
        new_password: Secret,
    },
    RenameDevice(String),
    RemoveDevice(DeviceId),
    /// The person read `Notice::CredentialsNotSaved`.
    DismissNotice,
    Foreground(bool),
    SyncNow,
    Background {
        done: Box<dyn FnOnce(State) + Send>,
    },
}

/// Result of one `Sync::pump` call on the store thread.
#[derive(Debug, Default)]
pub struct Pump {
    pub applied: Option<Applied>,
    pub status: Option<Status>,
    pub logins_changed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Status {
    pub state: State,
    pub account: Option<Account>,
    pub notice: Option<Notice>,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            state: State::Off,
            account: None,
            notice: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum State {
    Off,
    Working,
    UpToDate { at_ms: i64 },
    Offline { since_ms: i64, pending: usize },
    NeedsPassword { reason: PasswordReason },
    NeedsUpdate,
    ClockAhead { device: DeviceId, ahead_ms: i64 },
    Removed,
    Failed { message: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PasswordReason {
    KeyringUnavailable,
    PasswordChanged,
    AccountReset,
    CopiedProfile,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Account {
    pub server: Url,
    pub email: String,
    pub this_device: DeviceId,
    pub devices: Vec<Device>,
    pub has_recovery_key: bool,
    pub used_bytes: u64,
    pub quota_bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub kind: DeviceKind,
    pub last_seen_ms: Option<i64>,
    pub retired: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Notice {
    RecoveryKey(Secret),
    PasswordChanged,
    SignedOut,
    /// Signed out here without telling the server, which still lists this device until the next
    /// sign-in or start that can tell it.
    SignedOutLocally,
    /// The keyring worked at start but refused the current credentials, with why: sync goes on
    /// in memory and a restart asks for the password. Stays until a save succeeds or the person
    /// dismisses it.
    CredentialsNotSaved(String),
    ClockSkew {
        device: DeviceId,
    },
    /// `other`: the device whose move conflicted, when one device sent everything in the apply
    /// that made the cut; `None` when that is uncertain.
    MoveUndone {
        other: Option<DeviceId>,
        trees: Vec<TreeId>,
    },
    NewDevice {
        previous: DeviceId,
    },
}

/// Key to the ledger exchange methods in `browser::ledger`. Only `canopy::sync` constructs it.
pub struct Pass(());

impl Pass {
    pub(crate) fn new() -> Self {
        Self(())
    }

    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Self(())
    }
}

/// The sync handle. Lives beside `Browser` on the store thread.
pub struct Sync {
    to_worker: mpsc::Sender<worker::Command>,
    from_worker: mpsc::Receiver<worker::Event>,
    state: RefCell<PumpState>,
    handles: RefCell<Option<worker::Handles>>,
}

struct PumpState {
    installation: Option<Installation>,
    /// `sync_state.disconnect` as last read or written.
    disconnect: Option<Disconnect>,
    /// `sync_revoke`: ids signed out here the server has not confirmed.
    revoke: Vec<DeviceId>,
    /// The person asked to sign in or up: the next pump forgets why sync stopped.
    acted: bool,
    in_flight: Option<u64>,
    last_worker_status: Status,
    last_status: Option<Status>,
    vault: VaultBinding,
    vault_bound_to: Option<String>,
    vault_loaded: bool,
    own: Option<OwnStream>,
    digest_mismatch: bool,
    awaiting_own_check: bool,
    reenrolling: bool,
    checked_handoff: bool,
    pull_complete: bool,
    /// The vault's device this unenrolled database re-enrolls away from, with its stream's
    /// head; binding takes it over.
    succeeds: Option<(DeviceId, u64)>,
    reported_keyring_unavailable: bool,
    needs_initial_snapshot: bool,
    snapshot_all_rows: bool,
    batch_ready: bool,
    flushing: bool,
    sent_initial_cursors: bool,
    cursors_dirty: bool,
    snapshot_deferred: bool,
    batches_since_snapshot: usize,
    bytes_since_snapshot: usize,
    last_snapshot_bytes: usize,
    last_pending_sent: Option<usize>,
    held: std::collections::HashMap<DeviceId, StreamHold>,
    paused: Vec<(DeviceId, String)>,
    retired_streams: std::collections::HashMap<DeviceId, u64>,
    covered_retired: std::collections::HashMap<DeviceId, u64>,
    in_flight_covers: Vec<(DeviceId, u64)>,
    apply_error: Option<String>,
    logins_key: Option<LoginsKey>,
    logins_due: bool,
    logins_epoch_reset_due: bool,
}

impl Default for PumpState {
    fn default() -> Self {
        Self {
            installation: None,
            disconnect: None,
            revoke: Vec::new(),
            acted: false,
            in_flight: None,
            last_worker_status: Status::default(),
            last_status: None,
            vault: VaultBinding::Empty,
            vault_bound_to: None,
            vault_loaded: false,
            own: None,
            digest_mismatch: false,
            awaiting_own_check: false,
            reenrolling: false,
            checked_handoff: false,
            pull_complete: false,
            succeeds: None,
            reported_keyring_unavailable: false,
            needs_initial_snapshot: false,
            snapshot_all_rows: false,
            batch_ready: false,
            flushing: false,
            sent_initial_cursors: false,
            cursors_dirty: false,
            snapshot_deferred: false,
            batches_since_snapshot: 0,
            bytes_since_snapshot: 0,
            last_snapshot_bytes: 0,
            last_pending_sent: None,
            held: std::collections::HashMap::new(),
            paused: Vec::new(),
            retired_streams: std::collections::HashMap::new(),
            covered_retired: std::collections::HashMap::new(),
            in_flight_covers: Vec::new(),
            apply_error: None,
            logins_key: None,
            logins_due: false,
            logins_epoch_reset_due: false,
        }
    }
}

impl Sync {
    pub fn start(start: Start) -> Self {
        Self::start_with_timings(start, worker::Timings::default())
    }

    pub(crate) fn start_with_timings(start: Start, timings: worker::Timings) -> Self {
        Self::spawn(start, timings, None)
    }

    fn spawn(start: Start, timings: worker::Timings, account: Option<ProfileAccount>) -> Self {
        let (to_worker, from_worker, handles) =
            worker::spawn(start.device, start.secrets, start.wake, timings, account);
        Self {
            to_worker,
            from_worker,
            state: RefCell::new(PumpState {
                installation: start.installation,
                ..PumpState::default()
            }),
            handles: RefCell::new(Some(handles)),
        }
    }

    pub fn request(&self, request: Request) {
        if matches!(
            request,
            Request::SignIn { .. }
                | Request::JoinPairing(_)
                | Request::SignUp { .. }
                | Request::Recover { .. }
                | Request::ResetAccount { .. }
        ) {
            self.state.borrow_mut().acted = true;
        }
        let _ = self.to_worker.send(worker::Command::Account(request));
    }

    pub fn poke(&self) {
        let _ = self.to_worker.send(worker::Command::Poke);
    }

    pub fn poker(&self) -> Waker {
        let tx = std::sync::Mutex::new(self.to_worker.clone());
        Arc::new(move || {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(worker::Command::Poke);
            }
        })
    }

    pub fn status(&self) -> Status {
        self.state.borrow().last_status.clone().unwrap_or_default()
    }

    pub fn pump(&self, browser: &mut Browser) -> Pump {
        self.pump_with(browser, None)
    }

    pub fn pump_with(&self, browser: &mut Browser, logins: Option<&Logins>) -> Pump {
        let pass = Pass::new();
        let mut st = self.state.borrow_mut();
        let installation = st.installation.clone();
        let installation = installation.as_ref().map(Installation::as_str);

        let mut received_items = Vec::new();
        let mut latest_devices: Option<(Vec<Device>, std::collections::HashMap<DeviceId, u64>)> =
            None;
        let mut notice_override: Option<Notice> = None;
        let mut total_applied = Applied::default();
        let mut any_applied = false;
        let mut logins_changed = false;
        let mut images_ready = false;

        while let Ok(event) = self.from_worker.try_recv() {
            match event {
                worker::Event::VaultLoaded { vault, bound_to } => {
                    match begin(browser, &pass, vault) {
                        Ok((disconnect, revoke)) => {
                            st.disconnect = disconnect;
                            st.revoke = revoke;
                        }
                        Err(err) => st.apply_error = Some(err.to_string()),
                    }
                    let _ = self.to_worker.send(worker::Command::Begin {
                        revoke: st.revoke.clone(),
                    });
                    st.vault = vault;
                    st.vault_bound_to = bound_to;
                    st.vault_loaded = true;
                    st.awaiting_own_check = matches!(vault, VaultBinding::Present(_));
                    st.sent_initial_cursors = false;
                }
                worker::Event::SessionEstablished {
                    bound_to,
                    device,
                    retired_devices,
                    all_rows,
                } => match browser.ledger_binding_state(&pass) {
                    Ok(binding) => {
                        let resumed = binding.enrolled && binding.device_id == device;
                        let enrolled_res = if !binding.enrolled {
                            let former = st.succeeds.take();
                            let res = browser.ledger_bind_succeeding(
                                &pass,
                                &bound_to,
                                installation,
                                device,
                                former,
                            );
                            if res.is_ok() && former.is_some() {
                                total_applied.forest_changed = true;
                                any_applied = true;
                            }
                            res
                        } else if binding.device_id != device {
                            let old = binding.device_id;
                            let old_retired = retired_devices.contains(&old);
                            let old_head = if all_rows {
                                None
                            } else {
                                st.own.as_ref().map(|own| own.head)
                            };
                            let res = browser.ledger_reenroll_bound(
                                &pass,
                                &bound_to,
                                installation,
                                device,
                                old_retired,
                                old_head,
                            );
                            if res.is_ok() {
                                notice_override = Some(Notice::NewDevice { previous: old });
                                total_applied.forest_changed = true;
                                any_applied = true;
                            }
                            res
                        } else {
                            Ok(())
                        };
                        if let Err(err) = enrolled_res {
                            st.apply_error = Some(err.to_string());
                        } else {
                            st.apply_error = None;
                            st.vault = VaultBinding::Present(device);
                            st.vault_loaded = true;
                            st.own = None;
                            st.digest_mismatch = false;
                            st.awaiting_own_check = resumed;
                            st.reenrolling = false;
                            st.checked_handoff = false;
                            st.pull_complete = false;
                            st.reported_keyring_unavailable = false;
                            st.in_flight = None;
                            st.in_flight_covers.clear();
                            st.covered_retired.clear();
                            st.snapshot_deferred = false;
                            st.needs_initial_snapshot = !resumed;
                            st.snapshot_all_rows = all_rows;
                            st.batches_since_snapshot = 0;
                            st.bytes_since_snapshot = 0;
                            st.cursors_dirty = true;
                            st.sent_initial_cursors = false;
                            st.paused.clear();
                        }
                    }
                    Err(err) => st.apply_error = Some(err.to_string()),
                },
                worker::Event::Disconnected(why) => {
                    st.vault = VaultBinding::Empty;
                    st.own = None;
                    st.digest_mismatch = false;
                    st.awaiting_own_check = false;
                    st.reenrolling = false;
                    st.in_flight = None;
                    st.in_flight_covers.clear();
                    st.retired_streams.clear();
                    st.covered_retired.clear();
                    st.needs_initial_snapshot = false;
                    st.snapshot_all_rows = false;
                    st.batch_ready = false;
                    st.flushing = false;
                    st.sent_initial_cursors = false;
                    st.cursors_dirty = false;
                    st.held.clear();
                    st.paused.clear();
                    st.logins_key = None;
                    st.logins_due = false;
                    st.logins_epoch_reset_due = false;
                    st.apply_error = browser
                        .ledger_unbind(&pass, why)
                        .and_then(|()| browser.ledger_revoke_pending(&pass))
                        .map(|revoke| st.revoke = revoke)
                        .err()
                        .map(|e| e.to_string());
                    st.disconnect = Some(why);
                    st.acted = false;
                }
                worker::Event::SigningOut => {
                    st.apply_error = browser
                        .ledger_sign_out_started(&pass)
                        .and_then(|()| browser.ledger_revoke_pending(&pass))
                        .map(|revoke| st.revoke = revoke)
                        .err()
                        .map(|e| e.to_string());
                }
                worker::Event::Forgotten(device) => {
                    st.revoke.retain(|d| *d != device);
                    if let Err(err) = browser.ledger_forgotten(&pass, device) {
                        st.apply_error = Some(err.to_string());
                    }
                }
                worker::Event::Acked {
                    seq,
                    bytes,
                    is_snapshot,
                } => {
                    if let Err(err) = browser.ledger_acked(&pass, seq) {
                        st.apply_error = Some(err.to_string());
                    } else {
                        if st.in_flight == Some(seq) {
                            st.in_flight = None;
                            let covers = std::mem::take(&mut st.in_flight_covers);
                            if is_snapshot {
                                for (dev, cover_seq) in covers {
                                    st.covered_retired
                                        .entry(dev)
                                        .and_modify(|h| *h = (*h).max(cover_seq))
                                        .or_insert(cover_seq);
                                }
                            }
                        }
                        if is_snapshot {
                            st.last_snapshot_bytes = bytes;
                            st.batches_since_snapshot = 0;
                            st.bytes_since_snapshot = 0;
                        } else {
                            st.batches_since_snapshot += 1;
                            st.bytes_since_snapshot += bytes;
                        }
                        st.cursors_dirty = true;
                    }
                }
                worker::Event::Received(items) => {
                    received_items.extend(items);
                }
                worker::Event::Devices {
                    devices,
                    retired_streams,
                } => {
                    latest_devices = Some((devices, retired_streams));
                }
                worker::Event::OwnStream {
                    own,
                    digest_mismatch,
                    complete,
                } => {
                    st.pull_complete = complete;
                    st.own = Some(own);
                    st.digest_mismatch |= digest_mismatch;
                    st.awaiting_own_check = false;
                }
                worker::Event::DebounceReady => {
                    st.batch_ready = true;
                }
                worker::Event::Flush => {
                    st.flushing = true;
                }
                worker::Event::LoginsKey(key) => match key {
                    Some(new_key) => {
                        let slot_changed = st.logins_key.as_ref().map(|k| (k.account(), k.epoch()))
                            != Some((new_key.account(), new_key.epoch()));
                        st.logins_key = Some(new_key);
                        st.logins_due = true;
                        if slot_changed {
                            st.logins_epoch_reset_due = true;
                        }
                    }
                    None => {
                        st.logins_key = None;
                        st.logins_due = false;
                        st.logins_epoch_reset_due = false;
                    }
                },
                worker::Event::Paused(paused) => {
                    st.paused = paused;
                }
                worker::Event::Status(status) => {
                    st.last_worker_status = *status;
                }
            }
        }

        if st.acted {
            st.acted = false;
            match browser.ledger_clear_disconnect(&pass) {
                Ok(()) => st.disconnect = None,
                Err(err) => st.apply_error = Some(err.to_string()),
            }
        }

        if let Some((devices, retired_streams)) = latest_devices {
            let infos: Vec<SyncDeviceInfo> = devices
                .iter()
                .map(|d| SyncDeviceInfo {
                    id: d.id,
                    name: d.name.clone(),
                    kind: d.kind,
                    last_seen_ms: d.last_seen_ms,
                    retired: d.retired,
                })
                .collect();
            if let Err(err) = browser.ledger_sync_devices(&pass, &infos) {
                st.apply_error = Some(err.to_string());
            }
            let retired: Vec<DeviceId> =
                devices.iter().filter(|d| d.retired).map(|d| d.id).collect();
            if !retired.is_empty() {
                match browser.ledger_retired(&pass, &retired) {
                    Ok(applied) => {
                        if merge_applied(&mut total_applied, applied) {
                            any_applied = true;
                            st.batch_ready = true;
                        }
                    }
                    Err(err) => st.apply_error = Some(err.to_string()),
                }
            }
            st.covered_retired
                .retain(|dev, _| retired_streams.contains_key(dev));
            st.retired_streams = retired_streams;
        }

        if !received_items.is_empty() {
            let senders: std::collections::HashSet<DeviceId> =
                received_items.iter().map(|item| item.device).collect();
            let sender = (senders.len() == 1)
                .then(|| senders.into_iter().next())
                .flatten();
            match browser.ledger_apply(&pass, received_items) {
                Ok(applied) => {
                    st.apply_error = None;
                    st.held = applied.held.clone();
                    if applied.sealed {
                        st.logins_due = true;
                    }
                    // The cut comes from rows merged in this apply: their sender is certain only
                    // when one device sent them all.
                    if !applied.cut.is_empty() && notice_override.is_none() {
                        notice_override = Some(Notice::MoveUndone {
                            other: sender,
                            trees: applied.cut.clone(),
                        });
                    }
                    if merge_applied(&mut total_applied, applied) {
                        any_applied = true;
                    }
                }
                Err(err) => {
                    st.apply_error = Some(err.to_string());
                }
            }
            st.cursors_dirty = true;
        }

        if st.flushing {
            st.batch_ready = true;
        }
        if st.vault_loaded {
            match browser.ledger_check_binding(
                &pass,
                st.vault,
                installation,
                st.own.as_ref(),
                st.digest_mismatch,
            ) {
                Ok(Binding::Unbound) => {
                    // A vault but no enrollment here: a backup from before the first sign-in,
                    // or a crash between saving the vault and binding. The vault's stream on the
                    // server decides: empty, this database takes that id; otherwise it
                    // re-enrolls as a new device.
                    if let (VaultBinding::Present(device), Some(bound_to)) =
                        (st.vault, st.vault_bound_to.clone())
                    {
                        if st.reenrolling || st.revoke.contains(&device) {
                        } else if let Some(head) = st.own.as_ref().map(|own| own.head) {
                            if head == 0 && !st.digest_mismatch {
                                match browser.ledger_bind_succeeding(
                                    &pass,
                                    &bound_to,
                                    installation,
                                    device,
                                    None,
                                ) {
                                    Ok(()) => {
                                        st.needs_initial_snapshot = true;
                                        st.cursors_dirty = true;
                                    }
                                    Err(err) => st.apply_error = Some(err.to_string()),
                                }
                            } else {
                                st.reenrolling = true;
                                st.succeeds = Some((device, head));
                                let _ = self.to_worker.send(worker::Command::Reenroll {
                                    rebind: true,
                                    old: device,
                                });
                            }
                        } else if st.cursors_dirty || !st.sent_initial_cursors {
                            if let Ok(peers) = browser.ledger_cursors(&pass) {
                                let _ = self.to_worker.send(worker::Command::Cursors {
                                    own: Some((device, 0)),
                                    peers,
                                });
                                st.cursors_dirty = false;
                                st.sent_initial_cursors = true;
                            }
                        }
                    }
                }
                Ok(Binding::Reenroll { rebind, old }) => {
                    if !st.reenrolling {
                        st.reenrolling = true;
                        st.in_flight = None;
                        st.in_flight_covers.clear();
                        let _ = self
                            .to_worker
                            .send(worker::Command::Reenroll { rebind, old });
                    }
                }
                Ok(Binding::Ok) => {
                    if matches!(st.vault, VaultBinding::Unavailable)
                        && st.last_worker_status.account.is_none()
                    {
                        if !st.reported_keyring_unavailable {
                            st.reported_keyring_unavailable = true;
                            match browser.ledger_binding_state(&pass).map(|b| {
                                let account =
                                    b.bound_to.as_deref().and_then(worker::parse_bound_to);
                                (account, b.device_id)
                            }) {
                                Ok((Some((server, email)), device)) => {
                                    let _ = self.to_worker.send(
                                        worker::Command::KeyringUnavailableEnrolled {
                                            server,
                                            email,
                                            device,
                                        },
                                    );
                                }
                                Ok((None, _)) => {
                                    st.apply_error = Some(
                                        "The system keyring is unavailable and this profile does not record its sync account. Sign out, then sign in again."
                                            .to_owned(),
                                    );
                                }
                                Err(err) => st.apply_error = Some(err.to_string()),
                            }
                        }
                    } else if !st.reenrolling {
                        if !st.awaiting_own_check {
                            images_ready = !st.flushing;
                            if let Some(vault) = logins {
                                if st.logins_key.is_some() && vault.take_changed() {
                                    st.logins_due = true;
                                }
                                if st.logins_due {
                                    let reconciled = st.logins_key.as_ref().map(|key| {
                                        browser
                                            .ledger_sealed(&pass)
                                            .map(|rows| vault.reconcile(key, &rows))
                                    });
                                    match reconciled {
                                        Some(Ok(Ok(exchange))) => {
                                            let applied = browser
                                                .ledger_put_sealed(&pass, &exchange.put)
                                                .and_then(|()| {
                                                    browser.ledger_forget_sealed(
                                                        &pass,
                                                        &exchange.forget,
                                                    )
                                                });
                                            match applied {
                                                Ok(()) => {
                                                    st.logins_due = false;
                                                    st.logins_epoch_reset_due = false;
                                                    if !exchange.put.is_empty() {
                                                        st.batch_ready = true;
                                                    }
                                                    if exchange.absorbed {
                                                        logins_changed = true;
                                                    }
                                                }
                                                Err(err) => st.apply_error = Some(err.to_string()),
                                            }
                                        }
                                        Some(Ok(Err(
                                            LoginsError::KeyringUnavailable | LoginsError::KeyLost,
                                        )))
                                        | Some(Ok(Err(_)))
                                        | None => {}
                                        Some(Err(err)) => st.apply_error = Some(err.to_string()),
                                    }
                                }
                            }
                        }
                        if !st.awaiting_own_check && st.in_flight.is_none() {
                            match browser.ledger_unacked(&pass) {
                                Ok(unacked) if !unacked.is_empty() => {
                                    let first = unacked.into_iter().next().unwrap();
                                    st.in_flight = Some(first.seq);
                                    st.in_flight_covers.clear();
                                    let _ = self.to_worker.send(worker::Command::Upload(first));
                                }
                                Ok(_) => {
                                    let needs_absorbing_snapshot = if !st.retired_streams.is_empty()
                                    {
                                        browser.ledger_cursors(&pass).ok().is_some_and(|cursors| {
                                            let cursor_map: std::collections::HashMap<
                                                DeviceId,
                                                u64,
                                            > = cursors.into_iter().collect();
                                            st.retired_streams.iter().any(|(&dev, &head)| {
                                                head > 0
                                                    && cursor_map.get(&dev).copied().unwrap_or(0)
                                                        >= head
                                                    && st
                                                        .covered_retired
                                                        .get(&dev)
                                                        .copied()
                                                        .unwrap_or(0)
                                                        < head
                                                    && !st.held.contains_key(&dev)
                                                    && !st.paused.iter().any(|(p, _)| *p == dev)
                                            })
                                        })
                                    } else {
                                        false
                                    };
                                    if st.batches_since_snapshot >= SNAPSHOT_BATCH_THRESHOLD {
                                        st.snapshot_deferred = false;
                                    }
                                    let should_snapshot = st.needs_initial_snapshot
                                        || (!st.snapshot_deferred
                                            && (needs_absorbing_snapshot
                                                || st.batches_since_snapshot
                                                    >= SNAPSHOT_BATCH_THRESHOLD
                                                || st.bytes_since_snapshot
                                                    >= st
                                                        .last_snapshot_bytes
                                                        .max(SNAPSHOT_MIN_BYTES)));
                                    let defer_snapshot = should_snapshot
                                        && st.logins_epoch_reset_due
                                        && (logins.is_some()
                                            || st.logins_key.as_ref().is_some_and(|key| {
                                                let tag = key.tag();
                                                let want = (tag.account_tag, tag.epoch);
                                                browser.ledger_sealed(&pass).map_or(true, |rows| {
                                                    rows.iter().any(|r| r.value.tag() != want)
                                                })
                                            }));
                                    if should_snapshot && !defer_snapshot {
                                        match browser.ledger_plan_snapshot(
                                            &pass,
                                            st.snapshot_all_rows,
                                            st.needs_initial_snapshot,
                                        ) {
                                            Ok(None) => {
                                                st.needs_initial_snapshot = false;
                                                st.snapshot_all_rows = false;
                                                st.snapshot_deferred = true;
                                                st.batches_since_snapshot = 0;
                                                st.bytes_since_snapshot = 0;
                                                st.batch_ready = true;
                                            }
                                            Ok(Some(mut snap)) => {
                                                snap.covers.retain(|(dev, _)| {
                                                    st.retired_streams.contains_key(dev)
                                                });
                                                if snap.covers.len() > 256 {
                                                    snap.covers.truncate(256);
                                                }
                                                st.needs_initial_snapshot = false;
                                                st.snapshot_all_rows = false;
                                                st.in_flight = Some(snap.seq);
                                                st.in_flight_covers = snap.covers.clone();
                                                let _ = self
                                                    .to_worker
                                                    .send(worker::Command::Upload(snap));
                                            }
                                            Err(err) => st.apply_error = Some(err.to_string()),
                                        }
                                    }
                                    if (!should_snapshot || defer_snapshot || st.snapshot_deferred)
                                        && st.batch_ready
                                    {
                                        st.batch_ready = false;
                                        match browser.ledger_take_batch(&pass) {
                                            Ok(Some(batch)) => {
                                                st.in_flight = Some(batch.seq);
                                                st.in_flight_covers.clear();
                                                let _ = self
                                                    .to_worker
                                                    .send(worker::Command::Upload(batch));
                                            }
                                            Ok(None) => {}
                                            Err(err) => st.apply_error = Some(err.to_string()),
                                        }
                                    }
                                }
                                Err(err) => st.apply_error = Some(err.to_string()),
                            }
                        }

                        if st.cursors_dirty || !st.sent_initial_cursors {
                            if let (Ok(binding), Ok(peers)) = (
                                browser.ledger_binding_state(&pass),
                                browser.ledger_cursors(&pass),
                            ) {
                                let _ = self.to_worker.send(worker::Command::Cursors {
                                    own: Some((binding.device_id, binding.acked_seq)),
                                    peers,
                                });
                                st.cursors_dirty = false;
                                st.sent_initial_cursors = true;
                            }
                        }
                    }
                }
                Err(err) => st.apply_error = Some(err.to_string()),
            }
        }

        let pending = browser.ledger_pending_count(&pass);
        if let Some(handles) = self.handles.borrow_mut().as_mut() {
            let cleanup = st.pull_complete
                && st.apply_error.is_none()
                && st.held.is_empty()
                && st.paused.is_empty()
                && st.in_flight.is_none()
                && matches!(pending, Ok(0));
            if handles
                .pump_images(browser, images_ready, cleanup)
                .unwrap_or(false)
            {
                total_applied.forest_changed = true;
                any_applied = true;
            }
        }
        let pending = pending.unwrap_or(0);
        if st.flushing && pending == 0 && st.in_flight.is_none() {
            st.flushing = false;
            let _ = self.to_worker.send(worker::Command::Flushed);
        }
        if st.last_pending_sent != Some(pending) {
            st.last_pending_sent = Some(pending);
            let _ = self.to_worker.send(worker::Command::PendingCount(pending));
        }

        let mut status = st.last_worker_status.clone();
        if status.state == State::Off {
            match st.disconnect {
                Some(Disconnect::Removed) => status.state = State::Removed,
                Some(Disconnect::SignOutPending) if status.notice.is_none() => {
                    status.notice = Some(Notice::SignedOutLocally);
                }
                _ => {}
            }
        }
        if let State::Offline { since_ms, .. } = status.state {
            status.state = State::Offline { since_ms, pending };
        }
        if let Some(msg) = &st.apply_error {
            status.state = State::Failed {
                message: msg.clone(),
            };
        } else if let Some((device, why)) = st.paused.first() {
            let name = browser
                .sync_devices()
                .ok()
                .and_then(|ds| ds.into_iter().find(|d| d.id == *device))
                .map_or_else(|| device.to_string(), |d| d.name);
            status.state = State::Failed {
                message: format!("Changes from {name} are paused: {why}"),
            };
        } else if st
            .held
            .values()
            .any(|h| matches!(h, StreamHold::NeedsUpdate { .. }))
        {
            status.state = State::NeedsUpdate;
        } else if let Some((&device, &StreamHold::ClockAhead { ahead_ms })) = st
            .held
            .iter()
            .find(|(_, h)| matches!(h, StreamHold::ClockAhead { .. }))
        {
            status.state = State::ClockAhead { device, ahead_ms };
        }
        if let Some(notice) = notice_override {
            status.notice = Some(notice);
        }

        let status_out = if st.last_status.as_ref() != Some(&status) {
            st.last_status = Some(status.clone());
            Some(status)
        } else {
            None
        };

        Pump {
            applied: any_applied.then_some(total_applied),
            status: status_out,
            logins_changed,
        }
    }
}

#[cfg(test)]
impl Sync {
    /// A pump with no worker, fed `incoming` as if the puller had received it.
    pub(crate) fn pump_received(
        browser: &mut Browser,
        incoming: Vec<crate::browser::ledger::Incoming>,
    ) -> Pump {
        let (to_worker, _) = mpsc::channel();
        let (feed, from_worker) = mpsc::channel();
        feed.send(worker::Event::Received(incoming)).unwrap();
        let sync = Sync {
            to_worker,
            from_worker,
            state: RefCell::new(PumpState::default()),
            handles: RefCell::new(None),
        };
        sync.pump(browser)
    }
}

impl Sync {
    /// Asks the workers to stop and returns the pusher thread without waiting for it. The pusher
    /// finishes its current keyring or network call first, which can take a while.
    pub fn stop(&self) -> Option<std::thread::JoinHandle<()>> {
        let handles = self.handles.borrow_mut().take()?;
        handles.stop_puller();
        let _ = self.to_worker.send(worker::Command::Shutdown);
        Some(handles.pusher)
    }
}

impl Drop for Sync {
    fn drop(&mut self) {
        if let Some(pusher) = self.stop() {
            let _ = pusher.join();
        }
    }
}

/// Reads why sync stopped and the ids still to sign out at start. A sign-out this vault cannot
/// finish (its keyring is gone or holds another device) disconnects the database here and now.
fn begin(
    browser: &mut Browser,
    pass: &Pass,
    vault: VaultBinding,
) -> anyhow::Result<(Option<Disconnect>, Vec<DeviceId>)> {
    let binding = browser.ledger_binding_state(pass)?;
    let revoke = browser.ledger_revoke_pending(pass)?;
    if binding.enrolled
        && revoke.contains(&binding.device_id)
        && vault != VaultBinding::Present(binding.device_id)
    {
        browser.ledger_unbind(pass, Disconnect::SignOutPending)?;
        return Ok((Some(Disconnect::SignOutPending), revoke));
    }
    Ok((binding.disconnect, revoke))
}

fn merge_applied(dst: &mut Applied, src: Applied) -> bool {
    let changed = src.forest_changed
        || !src.removed.is_empty()
        || !src.left_here.is_empty()
        || !src.cut.is_empty();
    dst.removed.extend(src.removed);
    dst.left_here.extend(src.left_here);
    dst.cut.extend(src.cut);
    dst.forest_changed |= src.forest_changed;
    dst.sealed |= src.sealed;
    dst.held.extend(src.held);
    changed
}
