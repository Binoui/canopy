use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use canopy_sync_wire::{
    Credentials, DeviceHello, DeviceView, KdfInfo, PasswordChange, Rebind, RecoveryBegin,
    RecoveryReset, RecoverySet, Reset, ResetBegin, SignIn, SignUp, KDF_ALG_ARGON2ID, KIND_BATCH,
    KIND_SNAPSHOT,
};
use data_encoding::BASE64URL_NOPAD;
use zeroize::{Zeroize, Zeroizing};

use crate::browser::ledger::{Disconnect, Incoming, OutKind, Outgoing, OwnStream, VaultBinding};
use crate::browser::DeviceId;
use crate::logins::exchange::LoginsKey;
use crate::secret::Secret;

use super::client::{Client, ClientError, PutStatus, SessionLost};
use super::keys::{
    self, AccountId, AccountKey, DeviceKey, DigestKey, Envelope, ItemKind, KdfParams, Position,
    RecoverySecret, RecoveryWrappedKey, SealedDeviceMeta, StreamKey, WrappedKey,
};
use super::vault::{SessionToken, VaultBlob, VAULT_VERSION};
use super::{
    Account, Device, DeviceKind, DeviceLabel, Notice, PasswordReason, Request, SecretError,
    SecretStore, State, Status, Waker,
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Timings {
    pub debounce: Duration,
    pub periodic_wake: Duration,
    pub poll_wait_secs: u64,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    /// How long Sign out waits for pending rows to upload before it revokes anyway.
    pub sign_out_flush: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            debounce: Duration::from_secs(1),
            periodic_wake: Duration::from_secs(60),
            poll_wait_secs: 25,
            initial_backoff: Duration::from_secs(2),
            max_backoff: Duration::from_secs(300),
            sign_out_flush: Duration::from_secs(10),
        }
    }
}

pub(super) enum Command {
    /// The owner read the database after `Event::VaultLoaded`: `revoke` lists the ids signed
    /// out here that the server has not confirmed. Syncing starts only now, after any of them
    /// this vault can sign out.
    Begin {
        revoke: Vec<DeviceId>,
    },
    Account(Request),
    Poke,
    Upload(Outgoing),
    Cursors {
        own: Option<(DeviceId, u64)>,
        peers: Vec<(DeviceId, u64)>,
    },
    Reenroll {
        rebind: bool,
        old: DeviceId,
    },
    /// Enrolled database, no keyring: ask for the password to resume `device`.
    KeyringUnavailableEnrolled {
        server: url::Url,
        email: String,
        device: DeviceId,
    },
    PendingCount(usize),
    /// The owner sent every pending row and has nothing in flight, answering `Event::Flush`.
    Flushed,
    PullerDevices(Vec<Device>),
    PullerHealthy,
    PullerOffline(String),
    PullerUnauthorized {
        generation: u64,
        lost: SessionLost,
    },
    PullerStaleEpoch {
        generation: u64,
    },
    /// A pull failed in a way retrying will not fix soon; the session stays.
    PullerFailed(String),
    Shutdown,
}

pub(super) enum Event {
    /// What the vault holds at start, with the account it is bound to when it holds a device.
    VaultLoaded {
        vault: VaultBinding,
        bound_to: Option<String>,
    },
    Received(Vec<Incoming>),
    Acked {
        seq: u64,
        bytes: usize,
        is_snapshot: bool,
    },
    SessionEstablished {
        bound_to: String,
        device: DeviceId,
        retired_devices: Vec<DeviceId>,
        all_rows: bool,
    },
    /// Signed out or removed: the database unbinds and remembers why.
    Disconnected(Disconnect),
    /// Sign out began for the session's device; the database keeps it until `Forgotten`.
    SigningOut,
    /// The server confirmed this id signed out.
    Forgotten(DeviceId),
    OwnStream {
        own: OwnStream,
        digest_mismatch: bool,
    },
    Devices {
        devices: Vec<Device>,
        retired_streams: HashMap<DeviceId, u64>,
    },
    DebounceReady,
    /// Streams the puller stopped reading because an item in them cannot be read, with why.
    /// Every other stream goes on. Sent whenever the set grows.
    Paused(Vec<(DeviceId, String)>),
    /// Sign out started: build and send every pending row now, then answer `Command::Flushed`.
    Flush,
    LoginsKey(Option<LoginsKey>),
    Status(Box<Status>),
}

struct PullerSession {
    client: Client,
    account_id: AccountId,
    key_epoch: u32,
    device_id: DeviceId,
    token: SessionToken,
    stream_key: StreamKey,
    device_key: DeviceKey,
    sent_digests: Arc<Mutex<HashMap<u64, String>>>,
}

struct PullerShared {
    session: Option<Arc<PullerSession>>,
    generation: u64,
    cursors_version: u64,
    own_cursor: Option<(DeviceId, u64)>,
    peer_cursors: Vec<(DeviceId, u64)>,
    cursors_ready: bool,
    foreground: bool,
    immediate_pull: bool,
    shutdown: bool,
}

impl PullerShared {
    fn new() -> Self {
        Self {
            session: None,
            generation: 0,
            cursors_version: 0,
            own_cursor: None,
            peer_cursors: Vec::new(),
            cursors_ready: false,
            foreground: true,
            immediate_pull: false,
            shutdown: false,
        }
    }
}

struct ActiveSession {
    client: Client,
    blob: VaultBlob,
    stream_key: StreamKey,
    digest_key: DigestKey,
    device_key: DeviceKey,
    has_recovery: bool,
    used_bytes: u64,
    quota_bytes: u64,
    devices: Vec<Device>,
    sent_digests: Arc<Mutex<HashMap<u64, String>>>,
}

impl ActiveSession {
    fn new(client: Client, blob: VaultBlob) -> Self {
        let stream_key = blob.account_key.stream_key();
        let digest_key = blob.account_key.digest_key();
        let device_key = blob.account_key.device_key();
        Self {
            client,
            blob,
            stream_key,
            digest_key,
            device_key,
            has_recovery: false,
            used_bytes: 0,
            quota_bytes: 0,
            devices: Vec::new(),
            sent_digests: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn bound_to(&self) -> String {
        bound_to_string(self.client.server(), self.blob.account_id, &self.blob.email)
    }

    fn logins_key(&self) -> LoginsKey {
        self.blob
            .account_key
            .logins_key(self.blob.account_id, self.blob.key_epoch)
    }

    fn to_puller(&self) -> Arc<PullerSession> {
        Arc::new(PullerSession {
            client: self.client.clone(),
            account_id: self.blob.account_id,
            key_epoch: self.blob.key_epoch,
            device_id: self.blob.device_id,
            token: SessionToken::new(self.blob.session_token.expose().to_owned())
                .expect("active session token is non-empty"),
            stream_key: self.blob.account_key.stream_key(),
            device_key: self.blob.account_key.device_key(),
            sent_digests: Arc::clone(&self.sent_digests),
        })
    }

    fn to_account(&self) -> Account {
        Account {
            server: self.blob.server.clone(),
            email: self.blob.email.clone(),
            this_device: self.blob.device_id,
            devices: self.devices.clone(),
            has_recovery_key: self.has_recovery,
            used_bytes: self.used_bytes,
            quota_bytes: self.quota_bytes,
        }
    }
}

/// Sign out in progress: uploads drain, then the token is revoked. The session and the vault stay
/// until the server confirms, so a failed revoke can be retried and nothing pretends to be
/// signed out while the server still lists this device.
#[derive(Clone, Copy)]
enum SigningOut {
    Flushing { until: Instant },
    RevokeAt(Instant),
}

/// A rebind the server did not complete. `at` set: retried then (a transient failure, with
/// backoff); unset: parked until Sync now or a quota change.
#[derive(Clone, Copy)]
struct PendingRebind {
    old: DeviceId,
    retire_old: bool,
    at: Option<Instant>,
}

struct UnlockTarget {
    server: url::Url,
    email: String,
    all_rows: bool,
    /// Without a keyring: the device this database is enrolled as, which signing in resumes.
    resume: Option<DeviceId>,
}

struct SuspendedSession {
    session: ActiveSession,
    cursors_ready: bool,
}

struct Pusher {
    device: DeviceLabel,
    secrets: Box<dyn SecretStore>,
    timings: Timings,
    to_store: mpsc::Sender<Event>,
    wake: Waker,
    puller: Arc<(Mutex<PullerShared>, Condvar)>,
    session: Option<ActiveSession>,
    /// The keyring answered at start (or took a save since): a failed save is news. A keyring
    /// unavailable from the start makes every session memory-only on purpose.
    vault_works: bool,
    /// Why the session's credentials are not in the keyring, until a save succeeds or the
    /// person dismisses it.
    unsaved: Option<String>,
    sticky: Option<Notice>,
    unlock_target: Option<UnlockTarget>,
    /// Ids signed out here without the server's confirmation; the next session tells it.
    forget: Vec<DeviceId>,
    /// The item the owner handed over and the server has not acked. The owner sends nothing
    /// else until it is acked, so a failure never makes it resend. With `retry_at` unset the
    /// item is parked until something changes: Sync now, a quota change, a restart.
    retry_upload: Option<Outgoing>,
    retry_at: Option<Instant>,
    rebind: Option<PendingRebind>,
    signing_out: Option<SigningOut>,
    backoff: Duration,
    offline_since: Option<i64>,
    pending_count: usize,
    debounce_until: Option<Instant>,
    next_periodic: Instant,
    background_done: Option<Box<dyn FnOnce(State) + Send>>,
    last_state: State,
}

pub(super) struct Handles {
    pub pusher: std::thread::JoinHandle<()>,
    puller_shared: Arc<(Mutex<PullerShared>, Condvar)>,
}

impl Handles {
    pub(super) fn stop_puller(&self) {
        let (lock, cvar) = &*self.puller_shared;
        if let Ok(mut guard) = lock.lock() {
            guard.shutdown = true;
            guard.session = None;
            guard.generation = guard.generation.wrapping_add(1);
        }
        cvar.notify_all();
    }
}

pub(super) fn spawn(
    device: DeviceLabel,
    secrets: Box<dyn SecretStore>,
    wake: Waker,
    timings: Timings,
) -> (mpsc::Sender<Command>, mpsc::Receiver<Event>, Handles) {
    let (to_pusher, from_owner) = mpsc::channel();
    let (to_store, from_worker) = mpsc::channel();
    let puller_shared = Arc::new((Mutex::new(PullerShared::new()), Condvar::new()));

    let puller_shared_bg = Arc::clone(&puller_shared);
    let puller_to_pusher = to_pusher.clone();
    let puller_to_store = to_store.clone();
    let puller_wake = Arc::clone(&wake);
    std::thread::Builder::new()
        .name("canopy-sync-puller".into())
        .spawn(move || {
            run_puller(
                puller_shared_bg,
                puller_to_pusher,
                puller_to_store,
                puller_wake,
                timings,
            );
        })
        .expect("spawn canopy-sync-puller");

    let puller_shared_for_pusher = Arc::clone(&puller_shared);
    let pusher = std::thread::Builder::new()
        .name("canopy-sync-pusher".into())
        .spawn(move || {
            let mut worker = Pusher {
                device,
                secrets,
                timings,
                to_store,
                wake,
                puller: puller_shared_for_pusher,
                session: None,
                vault_works: false,
                unsaved: None,
                sticky: None,
                unlock_target: None,
                forget: Vec::new(),
                retry_upload: None,
                retry_at: None,
                rebind: None,
                signing_out: None,
                backoff: timings.initial_backoff,
                offline_since: None,
                pending_count: 0,
                debounce_until: None,
                next_periodic: Instant::now() + timings.periodic_wake,
                background_done: None,
                last_state: State::Off,
            };
            worker.init_from_vault();
            worker.run(from_owner);
        })
        .expect("spawn canopy-sync-pusher");

    (
        to_pusher,
        from_worker,
        Handles {
            pusher,
            puller_shared,
        },
    )
}

impl Pusher {
    fn emit(&self, event: Event) {
        let _ = self.to_store.send(event);
        (self.wake)();
    }

    fn emit_status(&mut self, state: State, notice: Option<Notice>) {
        self.last_state = state.clone();
        let notice = notice
            .or_else(|| self.sticky.clone())
            .or_else(|| {
                self.unsaved
                    .clone()
                    .filter(|_| self.session.is_some())
                    .map(Notice::CredentialsNotSaved)
            });
        let account = self
            .session
            .as_ref()
            .map(ActiveSession::to_account)
            .or_else(|| {
                let target = self.unlock_target.as_ref()?;
                let device = target.resume?;
                matches!(state, State::NeedsPassword { .. }).then(|| Account {
                    server: target.server.clone(),
                    email: target.email.clone(),
                    this_device: device,
                    devices: Vec::new(),
                    has_recovery_key: false,
                    used_bytes: 0,
                    quota_bytes: 0,
                })
            });
        self.emit(Event::Status(Box::new(Status {
            state,
            account,
            notice,
        })));
    }

    fn publish_puller_session(&self, immediate: bool) {
        let (lock, cvar) = &*self.puller;
        if let Ok(mut guard) = lock.lock() {
            guard.session = self.session.as_ref().map(ActiveSession::to_puller);
            guard.generation = guard.generation.wrapping_add(1);
            guard.cursors_ready = false;
            guard.immediate_pull = immediate;
        }
        cvar.notify_all();
    }

    fn clear_puller_session(&self) {
        let (lock, cvar) = &*self.puller;
        if let Ok(mut guard) = lock.lock() {
            guard.session = None;
            guard.generation = guard.generation.wrapping_add(1);
            guard.cursors_ready = false;
            guard.immediate_pull = false;
        }
        cvar.notify_all();
    }

    fn current_puller_generation(&self) -> u64 {
        let (lock, _) = &*self.puller;
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .generation
    }

    fn suspend_session(&mut self) -> Option<SuspendedSession> {
        let session = self.session.take()?;
        let (lock, cvar) = &*self.puller;
        let cursors_ready = {
            let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let was_ready = guard.cursors_ready;
            guard.session = None;
            guard.generation = guard.generation.wrapping_add(1);
            guard.cursors_ready = false;
            guard.immediate_pull = false;
            was_ready
        };
        cvar.notify_all();
        Some(SuspendedSession {
            session,
            cursors_ready,
        })
    }

    fn restore_session(&mut self, suspended: Option<SuspendedSession>) {
        let Some(suspended) = suspended else {
            return;
        };
        self.session = Some(suspended.session);
        let (lock, cvar) = &*self.puller;
        if let Ok(mut guard) = lock.lock() {
            guard.session = self.session.as_ref().map(ActiveSession::to_puller);
            guard.generation = guard.generation.wrapping_add(1);
            guard.cursors_ready = suspended.cursors_ready;
            guard.immediate_pull = true;
        }
        cvar.notify_all();
    }

    /// Saves an encoded `VaultBlob` to the keyring and keeps the outcome for the status.
    fn save_vault(
        &mut self,
        encoded: anyhow::Result<Zeroizing<Vec<u8>>>,
    ) -> Result<(), SecretError> {
        let saved = encoded
            .map_err(|err| SecretError::Failed(err.to_string()))
            .and_then(|encoded| self.secrets.save(&encoded));
        match &saved {
            Ok(()) => {
                self.vault_works = true;
                self.unsaved = None;
            }
            Err(SecretError::Unavailable(_)) if !self.vault_works => {}
            Err(SecretError::Unavailable(msg) | SecretError::Failed(msg)) => {
                self.unsaved = Some(msg.clone());
            }
        }
        saved
    }

    /// Tries again to save credentials the keyring refused, until it takes them.
    fn retry_save(&mut self) {
        if self.unsaved.is_none() {
            return;
        }
        let Some(encoded) = self.session.as_ref().map(|s| s.blob.encode()) else {
            return;
        };
        if self.save_vault(encoded).is_ok() {
            let state = self.last_state.clone();
            self.emit_status(state, None);
        }
    }

    fn init_from_vault(&mut self) {
        let loaded = self.secrets.load();
        self.vault_works = loaded.is_ok();
        match loaded {
            Ok(Some(raw)) => match VaultBlob::decode(&raw) {
                Ok(blob) => match Client::new(blob.server.clone()) {
                    Ok(client) => {
                        let device_id = blob.device_id;
                        let session = ActiveSession::new(client, blob);
                        let bound_to = session.bound_to();
                        let logins_key = session.logins_key();
                        self.session = Some(session);
                        self.emit(Event::VaultLoaded {
                            vault: VaultBinding::Present(device_id),
                            bound_to: Some(bound_to),
                        });
                        self.emit(Event::LoginsKey(Some(logins_key)));
                        self.emit_status(State::Working, None);
                    }
                    Err(err) => {
                        self.emit(Event::VaultLoaded {
                            vault: VaultBinding::Empty,
                            bound_to: None,
                        });
                        self.emit_status(
                            State::Failed {
                                message: err.to_string(),
                            },
                            None,
                        );
                    }
                },
                Err(err) => {
                    self.emit(Event::VaultLoaded {
                        vault: VaultBinding::Empty,
                        bound_to: None,
                    });
                    self.emit_status(
                        State::Failed {
                            message: format!("Could not read saved sync credentials: {err}"),
                        },
                        None,
                    );
                }
            },
            Ok(None) => {
                self.emit(Event::VaultLoaded {
                    vault: VaultBinding::Empty,
                    bound_to: None,
                });
                self.emit_status(State::Off, None);
            }
            Err(SecretError::Unavailable(_)) => {
                self.emit(Event::VaultLoaded {
                    vault: VaultBinding::Unavailable,
                    bound_to: None,
                });
                self.emit_status(State::Off, None);
            }
            Err(SecretError::Failed(msg)) => {
                self.emit(Event::VaultLoaded {
                    vault: VaultBinding::Empty,
                    bound_to: None,
                });
                self.emit_status(State::Failed { message: msg }, None);
            }
        }
    }

    fn run(&mut self, rx: mpsc::Receiver<Command>) {
        loop {
            let timeout = self.next_timeout();
            match rx.recv_timeout(timeout) {
                Ok(cmd) => {
                    if !self.handle_command(cmd) {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    self.handle_timers();
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        self.clear_puller_session();
    }

    fn next_timeout(&self) -> Duration {
        let now = Instant::now();
        let mut soonest = Duration::from_secs(5);
        if let Some(until) = self.debounce_until {
            soonest = soonest.min(until.saturating_duration_since(now));
        }
        if let Some(until) = self.retry_at {
            soonest = soonest.min(until.saturating_duration_since(now));
        }
        if let Some(until) = self.rebind.and_then(|r| r.at) {
            soonest = soonest.min(until.saturating_duration_since(now));
        }
        if self.session.is_some() {
            soonest = soonest.min(self.next_periodic.saturating_duration_since(now));
        }
        if let Some(SigningOut::Flushing { until } | SigningOut::RevokeAt(until)) = self.signing_out
        {
            soonest = soonest.min(until.saturating_duration_since(now));
        }
        soonest.max(Duration::from_millis(10))
    }

    fn handle_timers(&mut self) {
        let now = Instant::now();
        if let Some(until) = self.debounce_until {
            if now >= until {
                self.debounce_until = None;
                if self.session.is_some() {
                    self.emit(Event::DebounceReady);
                }
            }
        }
        if let Some(until) = self.retry_at {
            if now >= until {
                self.retry_at = None;
                if let Some(item) = self.retry_upload.take() {
                    self.handle_upload(item);
                }
            }
        }
        if let Some(pending) = self.rebind.filter(|r| r.at.is_some_and(|at| now >= at)) {
            self.handle_reenroll(true, pending.old, pending.retire_old);
        }
        if self.session.is_some() && now >= self.next_periodic {
            self.next_periodic = now + self.timings.periodic_wake;
            self.emit(Event::DebounceReady);
            self.retry_save();
        }
        if let Some(SigningOut::Flushing { until } | SigningOut::RevokeAt(until)) = self.signing_out
        {
            if now >= until {
                self.revoke();
            }
        }
    }

    fn handle_command(&mut self, cmd: Command) -> bool {
        match cmd {
            Command::Shutdown => {
                if let Some(done) = self.background_done.take() {
                    done(self.last_state.clone());
                }
                return false;
            }
            Command::Begin { revoke } => self.begin(revoke),
            Command::Account(req) => self.handle_request(req),
            Command::Poke => {
                if self.session.is_some() {
                    self.debounce_until = Some(Instant::now() + self.timings.debounce);
                }
            }
            Command::Upload(item) => self.handle_upload(item),
            Command::Cursors { own, peers } => {
                let (lock, cvar) = &*self.puller;
                if let Ok(mut guard) = lock.lock() {
                    guard.own_cursor = own;
                    guard.peer_cursors = peers;
                    guard.cursors_ready = true;
                    guard.cursors_version = guard.cursors_version.wrapping_add(1);
                }
                cvar.notify_all();
            }
            Command::Reenroll { rebind, old } => self.handle_reenroll(rebind, old, true),
            Command::KeyringUnavailableEnrolled {
                server,
                email,
                device,
            } => {
                self.clear_puller_session();
                self.emit(Event::LoginsKey(None));
                self.unlock_target = Some(UnlockTarget {
                    server,
                    email,
                    all_rows: false,
                    resume: Some(device),
                });
                self.emit_status(
                    State::NeedsPassword {
                        reason: PasswordReason::KeyringUnavailable,
                    },
                    None,
                );
            }
            Command::Flushed => {
                if matches!(self.signing_out, Some(SigningOut::Flushing { .. })) {
                    self.revoke();
                }
            }
            Command::PendingCount(count) => {
                self.pending_count = count;
                if self.offline_since.is_some() {
                    self.report_offline();
                }
            }
            Command::PullerDevices(devices) => {
                if let Some(session) = self.session.as_mut() {
                    if session.devices != devices {
                        session.devices = devices;
                        let state = self.last_state.clone();
                        self.emit_status(state, None);
                    }
                }
            }
            Command::PullerHealthy => {
                if self.offline_since.take().is_some() || matches!(self.last_state, State::Working)
                {
                    self.backoff = self.timings.initial_backoff;
                    if self.retry_upload.is_none() {
                        self.emit_status(State::UpToDate { at_ms: now_ms() }, None);
                    }
                }
            }
            Command::PullerOffline(_msg) => {
                if self.session.is_some() {
                    self.report_offline();
                }
            }
            Command::PullerUnauthorized { generation, lost } => {
                if generation == self.current_puller_generation() {
                    self.lose_session(lost);
                }
            }
            Command::PullerFailed(message) => {
                if self.session.is_some() {
                    self.emit_status(State::Failed { message }, None);
                }
            }
            Command::PullerStaleEpoch { generation } => {
                if generation == self.current_puller_generation() {
                    self.handle_stale_epoch();
                }
            }
        }
        true
    }

    fn begin(&mut self, revoke: Vec<DeviceId>) {
        self.forget = revoke;
        let Some(me) = self.session.as_ref().map(|s| s.blob.device_id) else {
            return;
        };
        if self.forget.contains(&me) {
            self.forget.retain(|d| *d != me);
            self.revoke();
            return;
        }
        self.refresh_account_info();
        if self.session.is_some() {
            self.publish_puller_session(true);
            self.forget_signed_out();
        }
    }

    /// Tells the server, through this session, to forget the ids signed out here without its
    /// confirmation. A failure keeps them for Sync now or the next start.
    fn forget_signed_out(&mut self) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let mut kept = Vec::new();
        for device in std::mem::take(&mut self.forget) {
            match session
                .client
                .delete_device(session.blob.session_token.expose(), device)
            {
                Ok(()) | Err(ClientError::Rejected { status: 404, .. }) => {
                    self.emit(Event::Forgotten(device));
                }
                Err(_) => kept.push(device),
            }
        }
        self.forget = kept;
    }

    /// Something waits for the person (Sync now, a quota change) and its status says why.
    fn parked(&self) -> bool {
        (self.retry_upload.is_some() && self.retry_at.is_none())
            || self.rebind.is_some_and(|r| r.at.is_none())
    }

    /// Shows Offline, unless a parked item's explanation is showing: being offline does not
    /// change what the person has to do.
    fn report_offline(&mut self) {
        let since_ms = *self.offline_since.get_or_insert_with(now_ms);
        if self.parked() {
            return;
        }
        self.emit_status(
            State::Offline {
                since_ms,
                pending: self.pending_count,
            },
            None,
        );
    }

    fn handle_request(&mut self, req: Request) {
        match req {
            Request::SignUp {
                server,
                email,
                password,
                invite,
            } => self.handle_sign_up(server, email, password.expose(), invite),
            Request::SignIn {
                server,
                email,
                password,
            } => {
                let resume = self
                    .unlock_target
                    .as_ref()
                    .filter(|t| t.server == server && t.email == email)
                    .and_then(|t| t.resume);
                self.handle_sign_in(server, email, password.expose(), false, resume);
            }
            Request::SignOut => self.handle_sign_out(),
            Request::Unlock { password } => {
                if let Some(target) = &self.unlock_target {
                    let (server, email) = (target.server.clone(), target.email.clone());
                    let (all_rows, resume) = (target.all_rows, target.resume);
                    self.handle_sign_in(server, email, password.expose(), all_rows, resume);
                } else if let Some(session) = &self.session {
                    let server = session.blob.server.clone();
                    let email = session.blob.email.clone();
                    self.handle_sign_in(server, email, password.expose(), false, None);
                } else {
                    self.emit_status(
                        State::Failed {
                            message: "Enter your server and email to sign in.".to_owned(),
                        },
                        None,
                    );
                }
            }
            Request::RenameDevice(name) => self.handle_rename_device(name),
            Request::DismissNotice => {
                let cleared_sticky = self.sticky.take().is_some();
                let cleared_unsaved = self.unsaved.take().is_some();
                if cleared_sticky || cleared_unsaved {
                    let state = self.last_state.clone();
                    self.emit_status(state, None);
                }
            }
            Request::RemoveDevice(target) => self.handle_remove_device(target),
            Request::Foreground(fg) => {
                let (lock, cvar) = &*self.puller;
                if let Ok(mut guard) = lock.lock() {
                    guard.foreground = fg;
                    if fg {
                        guard.immediate_pull = true;
                    }
                }
                cvar.notify_all();
                if !fg && self.session.is_some() {
                    self.debounce_until = None;
                    self.emit(Event::DebounceReady);
                }
            }
            Request::SyncNow => {
                if matches!(self.signing_out, Some(SigningOut::RevokeAt(_))) {
                    self.revoke();
                } else if let Some(pending) = self.rebind.filter(|_| self.session.is_some()) {
                    self.backoff = self.timings.initial_backoff;
                    self.handle_reenroll(true, pending.old, pending.retire_old);
                } else if self.session.is_some() {
                    self.debounce_until = None;
                    self.retry_at = None;
                    self.backoff = self.timings.initial_backoff;
                    if let Some(item) = self.retry_upload.take() {
                        self.handle_upload(item);
                    }
                    self.emit(Event::DebounceReady);
                    self.refresh_account_info();
                    self.forget_signed_out();
                    self.retry_save();
                    let (lock, cvar) = &*self.puller;
                    if let Ok(mut guard) = lock.lock() {
                        guard.immediate_pull = true;
                    }
                    cvar.notify_all();
                }
            }
            Request::Background { done } => {
                if self.session.is_none() {
                    done(self.last_state.clone());
                } else {
                    self.background_done = Some(done);
                    self.debounce_until = None;
                    self.emit(Event::DebounceReady);
                    let (lock, cvar) = &*self.puller;
                    if let Ok(mut guard) = lock.lock() {
                        guard.immediate_pull = true;
                    }
                    cvar.notify_all();
                }
            }
            Request::ChangePassword { current, new } => {
                self.handle_change_password(current, new);
            }
            Request::MakeRecoveryKey { password } => {
                self.handle_make_recovery_key(password);
            }
            Request::Recover {
                server,
                email,
                recovery_key,
                new_password,
            } => {
                self.handle_recover(server, email, recovery_key, new_password);
            }
            Request::ResetAccount {
                server,
                email,
                code,
                new_password,
            } => {
                self.handle_reset_account(server, email, code, new_password);
            }
        }
    }

    fn handle_sign_up(
        &mut self,
        server: url::Url,
        email: String,
        password: &str,
        invite: Option<String>,
    ) {
        self.sticky = None;
        self.emit_status(State::Working, None);
        let client = match Client::new(server) {
            Ok(c) => c,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let kdf = match KdfParams::generate() {
            Ok(k) => k,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let stretched = match keys::stretch(password, &kdf) {
            Ok(s) => s,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let (auth_key, wrap_key) = stretched.split();
        let account_key = match AccountKey::generate() {
            Ok(k) => k,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let device_id = DeviceId(ulid::Ulid::new());
        let kdf_wire = KdfInfo {
            alg: KDF_ALG_ARGON2ID.to_owned(),
            m_kib: kdf.m_kib,
            t: kdf.t,
            p: kdf.p,
            salt: BASE64URL_NOPAD.encode(&kdf.salt),
        };
        let auth_b64 = auth_key.to_base64url();

        let mut created = None;
        for _ in 0..3 {
            let account_id = match AccountId::generate() {
                Ok(id) => id,
                Err(err) => {
                    self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    );
                    return;
                }
            };
            let wrapped = match account_key.wrap(&wrap_key, account_id, 1) {
                Ok(w) => w,
                Err(err) => {
                    self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    );
                    return;
                }
            };
            let mut req = SignUp {
                email: email.clone(),
                kdf: kdf_wire.clone(),
                auth_key: (*auth_b64).clone(),
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped.0),
                account_id: account_id.to_string(),
                device_id: device_id.to_string(),
                invite: invite.clone().filter(|s| !s.trim().is_empty()),
            };
            let result = client.sign_up(&req);
            req.auth_key.zeroize();
            match result {
                Ok(signed_up) => {
                    created = Some((account_id, signed_up));
                    break;
                }
                Err(ClientError::Conflict(msg)) if msg.to_lowercase().contains("account_id") => {
                    continue;
                }
                Err(err) => {
                    self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    );
                    return;
                }
            }
        }
        let Some((account_id, signed_up)) = created else {
            self.emit_status(
                State::Failed {
                    message: "Could not allocate an account id.".to_owned(),
                },
                None,
            );
            return;
        };
        let token = match SessionToken::new(signed_up.token) {
            Ok(t) => t,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        self.finish_enrollment(
            client,
            account_id,
            email,
            signed_up.key_epoch,
            device_id,
            token,
            account_key,
            false,
            false,
        );
    }

    fn handle_sign_in(
        &mut self,
        server: url::Url,
        email: String,
        password: &str,
        all_rows: bool,
        resume: Option<DeviceId>,
    ) {
        self.handle_sign_in_with(server, email, password, all_rows, resume, false);
    }

    fn handle_sign_in_with(
        &mut self,
        server: url::Url,
        email: String,
        password: &str,
        all_rows: bool,
        resume: Option<DeviceId>,
        best_effort_save: bool,
    ) {
        self.sticky = None;
        self.emit_status(State::Working, None);
        let client = match Client::new(server) {
            Ok(c) => c,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let kdf_wire = match client.prelogin(&email) {
            Ok(k) => k,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let kdf = match parse_kdf_info(&kdf_wire) {
            Ok(k) => k,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let stretched = match keys::stretch(password, &kdf) {
            Ok(s) => s,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let (auth_key, wrap_key) = stretched.split();
        let auth_b64 = auth_key.to_base64url();
        let sign_in = |device_id: DeviceId| {
            let mut req = SignIn {
                email: email.clone(),
                auth_key: (*auth_b64).clone(),
                device_id: device_id.to_string(),
            };
            let result = client.sign_in(&req);
            req.auth_key.zeroize();
            result
        };
        let mut device_id = resume.unwrap_or_else(|| DeviceId(ulid::Ulid::new()));
        let mut signed_in = sign_in(device_id);
        if resume.is_some() && matches!(signed_in, Err(ClientError::Conflict(_))) {
            // The device was removed while this installation was closed: enroll a new one.
            device_id = DeviceId(ulid::Ulid::new());
            signed_in = sign_in(device_id);
        }
        let session = match signed_in {
            Ok(s) => s,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let account_id: AccountId = match session.account_id.parse() {
            Ok(id) => id,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: format!("Invalid account id from server: {err}"),
                    },
                    None,
                );
                return;
            }
        };
        let wrapped_bytes = match BASE64URL_NOPAD.decode(session.wrapped_key.as_bytes()) {
            Ok(b) => WrappedKey(b),
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: format!("Invalid wrapped key from server: {err}"),
                    },
                    None,
                );
                return;
            }
        };
        let account_key =
            match AccountKey::unwrap(&wrapped_bytes, &wrap_key, account_id, session.key_epoch) {
                Ok(k) => k,
                Err(err) => {
                    self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    );
                    return;
                }
            };
        let token = match SessionToken::new(session.token) {
            Ok(t) => t,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        self.finish_enrollment(
            client,
            account_id,
            email,
            session.key_epoch,
            device_id,
            token,
            account_key,
            all_rows,
            best_effort_save,
        );
    }

    fn handle_change_password(&mut self, current: Secret, new: Secret) {
        self.sticky = None;
        if current.expose().is_empty() || new.expose().is_empty() {
            self.emit_status(
                State::Failed {
                    message: "Password cannot be empty.".to_owned(),
                },
                None,
            );
            return;
        }
        let Some((client, email, account_id, key_epoch, token, account_key)) =
            self.session.as_ref().map(|s| {
                (
                    s.client.clone(),
                    s.blob.email.clone(),
                    s.blob.account_id,
                    s.blob.key_epoch,
                    Zeroizing::new(s.blob.session_token.expose().to_owned()),
                    AccountKey::from_bytes(s.blob.account_key.as_bytes()),
                )
            })
        else {
            self.emit_status(
                State::Failed {
                    message: "Sign in before changing your password.".to_owned(),
                },
                None,
            );
            return;
        };
        self.emit_status(State::Working, None);
        let kdf_wire = match client.prelogin(&email) {
            Ok(k) => k,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let current_kdf = match parse_kdf_info(&kdf_wire) {
            Ok(k) => k,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let current_stretched = match keys::stretch(current.expose(), &current_kdf) {
            Ok(s) => s,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let (current_auth, _) = current_stretched.split();
        let current_auth_b64 = current_auth.to_base64url();
        let new_creds = match make_credentials(new.expose(), &account_key, account_id, key_epoch) {
            Ok(c) => c,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let new_salt = new_creds.kdf.salt.clone();
        let mut req = PasswordChange {
            auth_key: (*current_auth_b64).clone(),
            new: new_creds,
        };
        let res = client.change_password(&token, &req);
        req.auth_key.zeroize();
        req.new.auth_key.zeroize();
        match res {
            Ok(()) => {
                self.sticky = Some(Notice::PasswordChanged);
                self.emit_status(
                    State::UpToDate { at_ms: now_ms() },
                    Some(Notice::PasswordChanged),
                );
            }
            Err(ClientError::Unauthorized(lost)) => self.lose_session(lost),
            Err(ClientError::StaleEpoch(_)) => self.handle_stale_epoch(),
            Err(ClientError::BadCredentials(_)) => {
                self.emit_status(
                    State::Failed {
                        message: "Current password is incorrect.".to_owned(),
                    },
                    None,
                );
            }
            Err(err) if err.reply_lost() => {
                if landed(&client, &email, &new_salt) == Some(true) {
                    self.sticky = Some(Notice::PasswordChanged);
                    self.emit_status(
                        State::UpToDate { at_ms: now_ms() },
                        Some(Notice::PasswordChanged),
                    );
                } else {
                    self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    );
                }
            }
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
            }
        }
    }

    fn handle_make_recovery_key(&mut self, password: Secret) {
        self.sticky = None;
        if password.expose().is_empty() {
            self.emit_status(
                State::Failed {
                    message: "Password cannot be empty.".to_owned(),
                },
                None,
            );
            return;
        }
        let Some((client, email, account_id, key_epoch, token, account_key)) =
            self.session.as_ref().map(|s| {
                (
                    s.client.clone(),
                    s.blob.email.clone(),
                    s.blob.account_id,
                    s.blob.key_epoch,
                    Zeroizing::new(s.blob.session_token.expose().to_owned()),
                    AccountKey::from_bytes(s.blob.account_key.as_bytes()),
                )
            })
        else {
            self.emit_status(
                State::Failed {
                    message: "Sign in before creating a recovery key.".to_owned(),
                },
                None,
            );
            return;
        };
        self.emit_status(State::Working, None);
        let kdf_wire = match client.prelogin(&email) {
            Ok(k) => k,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let kdf = match parse_kdf_info(&kdf_wire) {
            Ok(k) => k,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let stretched = match keys::stretch(password.expose(), &kdf) {
            Ok(s) => s,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let (auth_key, _) = stretched.split();
        let auth_b64 = auth_key.to_base64url();
        let recovery_secret = match RecoverySecret::generate() {
            Ok(r) => r,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let (rec_auth, rec_wrap) = recovery_secret.split();
        let rec_auth_b64 = rec_auth.to_base64url();
        let rec_wrapped = match account_key.wrap_recovery(&rec_wrap, account_id, key_epoch) {
            Ok(w) => w,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let mut req = RecoverySet {
            auth_key: (*auth_b64).clone(),
            recovery_auth: (*rec_auth_b64).clone(),
            recovery_wrapped_key: BASE64URL_NOPAD.encode(&rec_wrapped.0),
        };
        let res = client.set_recovery(&token, &req);
        req.auth_key.zeroize();
        req.recovery_auth.zeroize();
        match res {
            Ok(()) => {
                let display_key = recovery_secret.display();
                if let Some(session) = self.session.as_mut() {
                    session.has_recovery = true;
                }
                self.sticky = Some(Notice::RecoveryKey(display_key.clone()));
                self.emit_status(
                    State::UpToDate { at_ms: now_ms() },
                    Some(Notice::RecoveryKey(display_key)),
                );
            }
            Err(ClientError::Unauthorized(lost)) => self.lose_session(lost),
            Err(ClientError::StaleEpoch(_)) => self.handle_stale_epoch(),
            Err(ClientError::BadCredentials(_)) => {
                self.emit_status(
                    State::Failed {
                        message: "Password is incorrect.".to_owned(),
                    },
                    None,
                );
            }
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
            }
        }
    }

    fn handle_recover(
        &mut self,
        server: url::Url,
        email: String,
        recovery_key: Secret,
        new_password: Secret,
    ) {
        self.sticky = None;
        let email = email.trim().to_owned();
        if email.is_empty() || new_password.expose().is_empty() {
            self.emit_status(
                State::Failed {
                    message: "Email and new password are required.".to_owned(),
                },
                None,
            );
            return;
        }
        let client = match Client::new(server) {
            Ok(c) => c,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let rec_secret = match RecoverySecret::parse(recovery_key.expose()) {
            Ok(r) => r,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };

        let suspended = self.suspend_session();
        self.emit_status(State::Working, None);

        let (rec_auth, rec_wrap) = rec_secret.split();
        let rec_auth_b64 = rec_auth.to_base64url();
        let mut begin_req = RecoveryBegin {
            email: email.clone(),
            recovery_auth: (*rec_auth_b64).clone(),
        };
        let begin_res = client.recovery_begin(&begin_req);
        begin_req.recovery_auth.zeroize();
        let mut begun = match begin_res {
            Ok(b) => b,
            Err(err) => {
                self.restore_session(suspended);
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let account_id: AccountId = match begun.account_id.parse() {
            Ok(id) => id,
            Err(err) => {
                begun.reset_token.zeroize();
                self.restore_session(suspended);
                self.emit_status(
                    State::Failed {
                        message: format!("Invalid account id from server: {err}"),
                    },
                    None,
                );
                return;
            }
        };
        let wrapped_bytes = match BASE64URL_NOPAD.decode(begun.recovery_wrapped_key.as_bytes()) {
            Ok(b) => RecoveryWrappedKey(b),
            Err(err) => {
                begun.reset_token.zeroize();
                self.restore_session(suspended);
                self.emit_status(
                    State::Failed {
                        message: format!("Invalid recovery wrapped key from server: {err}"),
                    },
                    None,
                );
                return;
            }
        };
        let account_key = match AccountKey::unwrap_recovery(
            &wrapped_bytes,
            &rec_wrap,
            account_id,
            begun.key_epoch,
        ) {
            Ok(k) => k,
            Err(err) => {
                begun.reset_token.zeroize();
                self.restore_session(suspended);
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let new_creds =
            match make_credentials(new_password.expose(), &account_key, account_id, begun.key_epoch)
            {
                Ok(c) => c,
                Err(err) => {
                    begun.reset_token.zeroize();
                    self.restore_session(suspended);
                    self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    );
                    return;
                }
            };
        let new_salt = new_creds.kdf.salt.clone();
        let device_id = DeviceId(ulid::Ulid::new());
        let mut reset_req = RecoveryReset {
            reset_token: begun.reset_token,
            new: new_creds,
            device_id: device_id.to_string(),
        };
        let res = client.recovery_reset(&reset_req);
        reset_req.reset_token.zeroize();
        reset_req.new.auth_key.zeroize();
        match res {
            Ok(session) => {
                let token = match SessionToken::new(session.token) {
                    Ok(t) => t,
                    Err(err) => {
                        self.restore_session(suspended);
                        self.emit_status(
                            State::Failed {
                                message: err.to_string(),
                            },
                            None,
                        );
                        return;
                    }
                };
                self.finish_enrollment(
                    client,
                    account_id,
                    email,
                    session.key_epoch,
                    device_id,
                    token,
                    account_key,
                    false,
                    true,
                );
            }
            Err(err) if err.reply_lost() => {
                if landed(&client, &email, &new_salt) == Some(true) {
                    self.handle_sign_in_with(
                        client.server().clone(),
                        email,
                        new_password.expose(),
                        false,
                        None,
                        true,
                    );
                } else {
                    self.restore_session(suspended);
                    self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    );
                }
            }
            Err(err) => {
                self.restore_session(suspended);
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
            }
        }
    }

    fn handle_reset_account(
        &mut self,
        server: url::Url,
        email: String,
        code: String,
        new_password: Secret,
    ) {
        self.sticky = None;
        let email = email.trim().to_owned();
        let mut code = Zeroizing::new(code.trim().to_owned());
        if email.is_empty() || code.is_empty() || new_password.expose().is_empty() {
            self.emit_status(
                State::Failed {
                    message: "Email, reset code, and new password are required.".to_owned(),
                },
                None,
            );
            return;
        }
        let client = match Client::new(server) {
            Ok(c) => c,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };

        let suspended = self.suspend_session();
        self.emit_status(State::Working, None);

        let mut begin_req = ResetBegin {
            email: email.clone(),
            code: std::mem::take(&mut *code),
        };
        let begin_res = client.reset_begin(&begin_req);
        begin_req.code.zeroize();
        let mut begun = match begin_res {
            Ok(b) => b,
            Err(err) => {
                self.restore_session(suspended);
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let account_id: AccountId = match begun.account_id.parse() {
            Ok(id) => id,
            Err(err) => {
                begun.reset_token.zeroize();
                self.restore_session(suspended);
                self.emit_status(
                    State::Failed {
                        message: format!("Invalid account id from server: {err}"),
                    },
                    None,
                );
                return;
            }
        };
        let account_key = match AccountKey::generate() {
            Ok(k) => k,
            Err(err) => {
                begun.reset_token.zeroize();
                self.restore_session(suspended);
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let new_creds =
            match make_credentials(new_password.expose(), &account_key, account_id, begun.key_epoch)
            {
                Ok(c) => c,
                Err(err) => {
                    begun.reset_token.zeroize();
                    self.restore_session(suspended);
                    self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    );
                    return;
                }
            };
        let new_salt = new_creds.kdf.salt.clone();
        let device_id = DeviceId(ulid::Ulid::new());
        let mut reset_req = Reset {
            reset_token: begun.reset_token,
            new: new_creds,
            device_id: device_id.to_string(),
        };
        let res = client.wipe_reset(&reset_req);
        reset_req.reset_token.zeroize();
        reset_req.new.auth_key.zeroize();
        match res {
            Ok(session) => {
                let token = match SessionToken::new(session.token) {
                    Ok(t) => t,
                    Err(err) => {
                        self.restore_session(suspended);
                        self.emit_status(
                            State::Failed {
                                message: err.to_string(),
                            },
                            None,
                        );
                        return;
                    }
                };
                self.finish_enrollment(
                    client,
                    account_id,
                    email,
                    session.key_epoch,
                    device_id,
                    token,
                    account_key,
                    true,
                    true,
                );
            }
            Err(err) if err.reply_lost() => {
                if landed(&client, &email, &new_salt) == Some(true) {
                    self.handle_sign_in_with(
                        client.server().clone(),
                        email,
                        new_password.expose(),
                        true,
                        None,
                        true,
                    );
                } else {
                    self.restore_session(suspended);
                    self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    );
                }
            }
            Err(err) => {
                self.restore_session(suspended);
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_enrollment(
        &mut self,
        client: Client,
        account_id: AccountId,
        email: String,
        key_epoch: u32,
        device_id: DeviceId,
        token: SessionToken,
        account_key: AccountKey,
        all_rows: bool,
        best_effort_save: bool,
    ) {
        let device_key = account_key.device_key();
        match seal_device_label(&device_key, account_id, device_id, &self.device) {
            Ok(meta_b64) => {
                if let Err(err) = client.put_device_meta(token.expose(), device_id, meta_b64) {
                    if !best_effort_save {
                        self.emit_status(
                            State::Failed {
                                message: err.to_string(),
                            },
                            None,
                        );
                        return;
                    }
                }
            }
            Err(err) => {
                if !best_effort_save {
                    self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    );
                    return;
                }
            }
        }
        let blob = VaultBlob {
            version: VAULT_VERSION,
            server: client.server().clone(),
            account_id,
            email,
            key_epoch,
            device_id,
            session_token: token,
            account_key,
        };
        if let Err(SecretError::Failed(msg)) = self.save_vault(blob.encode()) {
            if !best_effort_save {
                self.unsaved = None;
                self.emit_status(State::Failed { message: msg }, None);
                return;
            }
        }
        let mut active = ActiveSession::new(client, blob);
        let mut retired_devices = Vec::new();
        let mut retired_streams = HashMap::new();
        if let Ok(view) = active
            .client
            .get_account(active.blob.session_token.expose())
        {
            active.has_recovery = view.has_recovery;
            active.used_bytes = view.used_bytes;
            active.quota_bytes = view.quota_bytes;
            active.devices =
                decode_devices(&active.device_key, active.blob.account_id, &view.devices);
            retired_streams = retired_stream_heads(&view.devices);
            retired_devices = active
                .devices
                .iter()
                .filter(|d| d.retired)
                .map(|d| d.id)
                .collect();
        }
        let bound_to = active.bound_to();
        let devices = active.devices.clone();
        let logins_key = active.logins_key();
        self.session = Some(active);
        self.unlock_target = None;
        self.signing_out = None;
        self.retry_upload = None;
        self.retry_at = None;
        self.rebind = None;
        self.offline_since = None;
        self.backoff = self.timings.initial_backoff;
        self.emit(Event::Devices {
            devices,
            retired_streams,
        });
        self.emit(Event::SessionEstablished {
            bound_to,
            device: device_id,
            retired_devices,
            all_rows,
        });
        self.emit(Event::LoginsKey(Some(logins_key)));
        self.publish_puller_session(true);
        self.emit_status(State::Working, None);
        self.forget_signed_out();
    }

    fn handle_sign_out(&mut self) {
        self.sticky = None;
        if self.session.is_none() {
            match self.unlock_target.take().and_then(|t| t.resume) {
                Some(device) => {
                    let _ = self.secrets.clear();
                    self.forget.push(device);
                    self.emit(Event::LoginsKey(None));
                    self.emit(Event::Disconnected(Disconnect::SignOutPending));
                    self.emit_status(State::Off, Some(Notice::SignedOutLocally));
                }
                None => self.finish_sign_out(),
            }
            return;
        }
        self.emit(Event::SigningOut);
        self.signing_out = Some(SigningOut::Flushing {
            until: Instant::now() + self.timings.sign_out_flush,
        });
        self.debounce_until = None;
        self.emit(Event::Flush);
        self.emit_status(State::Working, None);
    }

    /// Revokes the token once the flush ended or timed out. The server answering 401 or 410
    /// means the token is already dead, which is what signing out wants.
    fn revoke(&mut self) {
        let Some(session) = self.session.as_ref() else {
            self.finish_sign_out();
            return;
        };
        let device = session.blob.device_id;
        match session.client.sign_out(session.blob.session_token.expose()) {
            Ok(())
            | Err(ClientError::Unauthorized(SessionLost::Revoked(_)) | ClientError::StaleEpoch(_)) =>
            {
                self.emit(Event::Forgotten(device));
                self.finish_sign_out();
            }
            Err(ClientError::Unauthorized(SessionLost::PasswordChanged)) => {
                self.finish_sign_out_locally(device);
            }
            Err(err) => {
                self.clear_puller_session();
                let delay = jittered(self.backoff);
                self.backoff = (self.backoff * 2).min(self.timings.max_backoff);
                self.signing_out = Some(SigningOut::RevokeAt(Instant::now() + delay));
                self.emit_status(
                    State::Failed {
                        message: format!(
                            "Could not sign out: {err}. Canopy keeps trying; this device stays on the account until then."
                        ),
                    },
                    None,
                );
            }
        }
    }

    fn finish_sign_out(&mut self) {
        self.clear_puller_session();
        self.session = None;
        self.signing_out = None;
        self.backoff = self.timings.initial_backoff;
        let _ = self.secrets.clear();
        self.retry_upload = None;
        self.retry_at = None;
        self.rebind = None;
        self.offline_since = None;
        self.debounce_until = None;
        self.unlock_target = None;
        self.sticky = None;
        self.emit(Event::LoginsKey(None));
        self.emit(Event::Disconnected(Disconnect::SignedOut));
        self.emit_status(State::Off, Some(Notice::SignedOut));
    }

    fn finish_sign_out_locally(&mut self, device: DeviceId) {
        self.clear_puller_session();
        self.session = None;
        self.signing_out = None;
        self.backoff = self.timings.initial_backoff;
        let _ = self.secrets.clear();
        self.retry_upload = None;
        self.retry_at = None;
        self.rebind = None;
        self.offline_since = None;
        self.debounce_until = None;
        self.unlock_target = None;
        self.sticky = None;
        self.forget.push(device);
        self.emit(Event::LoginsKey(None));
        self.emit(Event::Disconnected(Disconnect::SignOutPending));
        self.emit_status(State::Off, Some(Notice::SignedOutLocally));
    }

    /// `retire_old`: the old id is this installation's own past (a restored backup), so the
    /// rebind retires it. A 409 means another live copy writes that stream, and it keeps it.
    fn handle_reenroll(&mut self, rebind: bool, old: DeviceId, retire_old: bool) {
        self.retry_upload = None;
        self.retry_at = None;
        self.rebind = None;
        if !rebind {
            self.clear_puller_session();
            self.emit(Event::LoginsKey(None));
            if let Some(session) = self.session.take() {
                self.unlock_target = Some(UnlockTarget {
                    server: session.blob.server,
                    email: session.blob.email,
                    all_rows: false,
                    resume: None,
                });
            }
            self.emit_status(
                State::NeedsPassword {
                    reason: PasswordReason::CopiedProfile,
                },
                None,
            );
            return;
        }
        if self.session.is_none() {
            self.emit(Event::LoginsKey(None));
            self.emit_status(
                State::NeedsPassword {
                    reason: PasswordReason::CopiedProfile,
                },
                None,
            );
            return;
        }
        self.emit_status(State::Working, None);
        let session = self.session.as_mut().expect("session present");
        let new_device = DeviceId(ulid::Ulid::new());
        let meta_b64 = match seal_device_label(
            &session.device_key,
            session.blob.account_id,
            new_device,
            &self.device,
        ) {
            Ok(m) => m,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        let rebound = match session.client.rebind(
            session.blob.session_token.expose(),
            &Rebind {
                device: DeviceHello {
                    id: new_device.to_string(),
                    meta: meta_b64,
                },
                retire_old,
            },
        ) {
            Ok(r) => r,
            Err(ClientError::Unauthorized(lost)) => {
                self.lose_session(lost);
                return;
            }
            Err(ClientError::StaleEpoch(_)) => {
                self.handle_stale_epoch();
                return;
            }
            Err(err) if err.is_transient() => {
                let delay = jittered(self.backoff);
                self.backoff = (self.backoff * 2).min(self.timings.max_backoff);
                self.rebind = Some(PendingRebind {
                    old,
                    retire_old,
                    at: Some(Instant::now() + delay),
                });
                self.report_offline();
                return;
            }
            Err(err) => {
                self.rebind = Some(PendingRebind {
                    old,
                    retire_old,
                    at: None,
                });
                self.emit_status(
                    State::Failed {
                        message: format!(
                            "Could not move this copy to a new device id: {err}. Canopy tries again on Sync now."
                        ),
                    },
                    None,
                );
                return;
            }
        };
        let new_token = match SessionToken::new(rebound.token) {
            Ok(t) => t,
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        session.blob.device_id = new_device;
        session.blob.session_token = new_token;
        if let Ok(mut map) = session.sent_digests.lock() {
            map.clear();
        }
        let mut retired_devices = Vec::new();
        if rebound.old_retired {
            retired_devices.push(old);
        }
        let mut retired_streams = HashMap::new();
        if let Ok(view) = session
            .client
            .get_account(session.blob.session_token.expose())
        {
            session.has_recovery = view.has_recovery;
            session.used_bytes = view.used_bytes;
            session.quota_bytes = view.quota_bytes;
            session.devices =
                decode_devices(&session.device_key, session.blob.account_id, &view.devices);
            retired_streams = retired_stream_heads(&view.devices);
            for d in &session.devices {
                if d.retired && !retired_devices.contains(&d.id) {
                    retired_devices.push(d.id);
                }
            }
        }
        let bound_to = session.bound_to();
        let devices = session.devices.clone();
        let logins_key = session.logins_key();
        let encoded = session.blob.encode();
        self.emit(Event::Devices {
            devices,
            retired_streams,
        });
        self.emit(Event::SessionEstablished {
            bound_to,
            device: new_device,
            retired_devices,
            all_rows: false,
        });
        self.emit(Event::LoginsKey(Some(logins_key)));
        self.publish_puller_session(true);
        let _ = self.save_vault(encoded);
        self.emit_status(State::Working, None);
    }

    fn handle_rename_device(&mut self, name: String) {
        let trimmed = name.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        self.device.name = trimmed;
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match seal_device_label(
            &session.device_key,
            session.blob.account_id,
            session.blob.device_id,
            &self.device,
        ) {
            Ok(meta_b64) => {
                match session.client.put_device_meta(
                    session.blob.session_token.expose(),
                    session.blob.device_id,
                    meta_b64,
                ) {
                    Ok(()) => self.refresh_account_info(),
                    Err(ClientError::Unauthorized(lost)) => self.lose_session(lost),
                    Err(ClientError::StaleEpoch(_)) => self.handle_stale_epoch(),
                    Err(err) => self.emit_status(
                        State::Failed {
                            message: err.to_string(),
                        },
                        None,
                    ),
                }
            }
            Err(err) => self.emit_status(
                State::Failed {
                    message: err.to_string(),
                },
                None,
            ),
        }
    }

    fn handle_remove_device(&mut self, target: DeviceId) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        match session
            .client
            .delete_device(session.blob.session_token.expose(), target)
        {
            Ok(()) => self.refresh_account_info(),
            Err(ClientError::Unauthorized(lost)) => self.lose_session(lost),
            Err(ClientError::StaleEpoch(_)) => self.handle_stale_epoch(),
            Err(err) => self.emit_status(
                State::Failed {
                    message: err.to_string(),
                },
                None,
            ),
        }
    }

    fn refresh_account_info(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match session
            .client
            .get_account(session.blob.session_token.expose())
        {
            Ok(view) => {
                if view.key_epoch != session.blob.key_epoch {
                    self.handle_stale_epoch();
                    return;
                }
                let room_changed = (session.used_bytes, session.quota_bytes)
                    != (view.used_bytes, view.quota_bytes);
                session.has_recovery = view.has_recovery;
                session.used_bytes = view.used_bytes;
                session.quota_bytes = view.quota_bytes;
                session.devices =
                    decode_devices(&session.device_key, session.blob.account_id, &view.devices);
                let devices = session.devices.clone();
                let retired_streams = retired_stream_heads(&view.devices);
                if room_changed && self.retry_upload.is_some() && self.retry_at.is_none() {
                    self.retry_at = Some(Instant::now());
                }
                if let Some(pending) = self.rebind.as_mut().filter(|r| r.at.is_none()) {
                    if room_changed {
                        pending.at = Some(Instant::now());
                    }
                }
                self.emit(Event::Devices {
                    devices,
                    retired_streams,
                });
                let state = self.last_state.clone();
                self.emit_status(state, None);
            }
            Err(ClientError::Unauthorized(lost)) => self.lose_session(lost),
            Err(ClientError::StaleEpoch(_)) => self.handle_stale_epoch(),
            Err(err) if err.is_transient() => self.report_offline(),
            Err(err) => {
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
            }
        }
    }

    fn handle_upload(&mut self, item: Outgoing) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if matches!(self.signing_out, Some(SigningOut::RevokeAt(_))) {
            return;
        }
        if item.device != session.blob.device_id {
            return;
        }
        let item_kind = match item.kind {
            OutKind::Batch => ItemKind::Batch,
            OutKind::Snapshot => ItemKind::Snapshot,
        };
        let pos = Position {
            account: session.blob.account_id,
            epoch: session.blob.key_epoch,
            device: session.blob.device_id,
            kind: item_kind,
            seq: item.seq,
        };
        let digest = keys::digest(&session.digest_key, &item.body).to_base64url();
        if let Ok(mut map) = session.sent_digests.lock() {
            map.insert(item.seq, digest.clone());
        }
        let envelope = match keys::seal(&session.stream_key, &pos, &item.body) {
            Ok(e) => e,
            Err(err) => {
                self.retry_later(item);
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
                return;
            }
        };
        match session.client.put_stream_item(
            session.blob.session_token.expose(),
            session.blob.device_id,
            item.kind,
            item.seq,
            session.blob.key_epoch,
            &digest,
            &item.covers,
            &envelope.0,
        ) {
            Ok(PutStatus::Created | PutStatus::Duplicate) => {
                self.offline_since = None;
                self.backoff = self.timings.initial_backoff;
                self.emit(Event::Acked {
                    seq: item.seq,
                    bytes: item.body.len(),
                    is_snapshot: item.kind == OutKind::Snapshot,
                });
                self.emit_status(State::UpToDate { at_ms: now_ms() }, None);
            }
            Err(ClientError::Conflict(_)) => {
                let old = session.blob.device_id;
                self.handle_reenroll(true, old, false);
            }
            Err(ClientError::Unauthorized(lost)) => self.lose_session(lost),
            Err(ClientError::StaleEpoch(_)) => self.handle_stale_epoch(),
            Err(ClientError::PreconditionFailed(msg)) => {
                self.request_pull();
                self.retry_later(item);
                self.emit_status(
                    State::Failed {
                        message: format!("The server is behind this device ({msg}). Retrying."),
                    },
                    None,
                );
            }
            Err(err @ (ClientError::PayloadTooLarge(_) | ClientError::InsufficientStorage(_))) => {
                self.retry_upload = Some(item);
                self.retry_at = None;
                self.emit_status(
                    State::Failed {
                        message: format!(
                            "Sync paused: {err}. Canopy tries again on Sync now or at the next start."
                        ),
                    },
                    None,
                );
            }
            Err(err) if err.is_transient() => {
                let since_ms = *self.offline_since.get_or_insert_with(now_ms);
                self.retry_later(item);
                self.emit_status(
                    State::Offline {
                        since_ms,
                        pending: self.pending_count.max(1),
                    },
                    None,
                );
            }
            Err(err) => {
                self.retry_later(item);
                self.emit_status(
                    State::Failed {
                        message: err.to_string(),
                    },
                    None,
                );
            }
        }
    }

    /// Keeps `item` and sends it again after the current backoff, jittered, which then doubles
    /// up to `max_backoff`.
    fn retry_later(&mut self, item: Outgoing) {
        let delay = jittered(self.backoff);
        self.backoff = (self.backoff * 2).min(self.timings.max_backoff);
        self.retry_upload = Some(item);
        self.retry_at = Some(Instant::now() + delay);
    }

    fn request_pull(&self) {
        let (lock, cvar) = &*self.puller;
        if let Ok(mut guard) = lock.lock() {
            guard.immediate_pull = true;
        }
        cvar.notify_all();
    }

    fn lose_session(&mut self, lost: SessionLost) {
        match lost {
            SessionLost::Revoked(_) => self.handle_removed(),
            SessionLost::PasswordChanged => self.handle_password_changed(),
        }
    }

    fn handle_removed(&mut self) {
        self.clear_puller_session();
        self.session = None;
        self.signing_out = None;
        self.retry_upload = None;
        self.retry_at = None;
        self.rebind = None;
        self.offline_since = None;
        self.sticky = None;
        let _ = self.secrets.clear();
        self.emit(Event::LoginsKey(None));
        self.emit(Event::Disconnected(Disconnect::Removed));
        self.emit_status(State::Removed, None);
    }

    fn handle_password_changed(&mut self) {
        if self.signing_out.take().is_some() {
            if let Some(session) = self.session.as_ref() {
                let device = session.blob.device_id;
                self.finish_sign_out_locally(device);
                return;
            }
        }
        self.clear_puller_session();
        self.emit(Event::LoginsKey(None));
        self.retry_upload = None;
        self.retry_at = None;
        self.rebind = None;
        self.offline_since = None;
        self.debounce_until = None;
        self.sticky = None;
        if let Some(session) = self.session.take() {
            self.unlock_target = Some(UnlockTarget {
                server: session.blob.server,
                email: session.blob.email,
                all_rows: false,
                resume: Some(session.blob.device_id),
            });
        }
        // Keep the revoked token in secrets so a restart still hits the server's
        // password_changed marker instead of looking like a copied profile.
        self.emit_status(
            State::NeedsPassword {
                reason: PasswordReason::PasswordChanged,
            },
            None,
        );
    }

    fn handle_stale_epoch(&mut self) {
        self.clear_puller_session();
        self.emit(Event::LoginsKey(None));
        self.signing_out = None;
        self.sticky = None;
        if let Some(session) = self.session.take() {
            self.unlock_target = Some(UnlockTarget {
                server: session.blob.server,
                email: session.blob.email,
                all_rows: true,
                resume: None,
            });
        }
        self.retry_upload = None;
        self.retry_at = None;
        self.rebind = None;
        self.offline_since = None;
        let _ = self.secrets.clear();
        self.emit_status(
            State::NeedsPassword {
                reason: PasswordReason::AccountReset,
            },
            None,
        );
    }
}

enum PullError {
    Unauthorized(SessionLost),
    StaleEpoch,
    Transient(String),
    Fatal(String),
}

struct PullResult {
    items: Vec<Incoming>,
    devices: Vec<Device>,
    retired_streams: HashMap<DeviceId, u64>,
    own: OwnStream,
    digest_mismatch: bool,
    /// Streams whose next item could not be read, with why. Their later items were skipped.
    paused: Vec<(DeviceId, String)>,
}

fn run_puller(
    shared: Arc<(Mutex<PullerShared>, Condvar)>,
    to_pusher: mpsc::Sender<Command>,
    to_store: mpsc::Sender<Event>,
    wake: Waker,
    timings: Timings,
) {
    let mut backoff = timings.initial_backoff;
    let mut last_stalled_cursors: Option<Vec<(DeviceId, u64)>> = None;
    let mut paused: HashMap<DeviceId, String> = HashMap::new();
    let mut paused_generation = None;
    loop {
        let (session, generation, cursors_version, own_cursor, peer_cursors, wait_secs) = {
            let (lock, cvar) = &*shared;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            loop {
                if guard.shutdown {
                    return;
                }
                if guard.session.is_some()
                    && guard.cursors_ready
                    && (guard.foreground || guard.immediate_pull)
                {
                    let session = guard.session.clone().unwrap();
                    let wait = if guard.immediate_pull {
                        guard.immediate_pull = false;
                        0
                    } else {
                        timings.poll_wait_secs
                    };
                    break (
                        session,
                        guard.generation,
                        guard.cursors_version,
                        guard.own_cursor,
                        guard.peer_cursors.clone(),
                        wait,
                    );
                }
                guard = match cvar.wait(guard) {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
            }
        };

        if paused_generation != Some(generation) {
            paused.clear();
            paused_generation = Some(generation);
        }
        let skip: HashSet<DeviceId> = paused.keys().copied().collect();
        let result = fetch_all_streams(&session, own_cursor, &peer_cursors, &skip, wait_secs);

        let is_current = {
            let (lock, _) = &*shared;
            let guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            !guard.shutdown && guard.generation == generation
        };
        if !is_current {
            backoff = timings.initial_backoff;
            last_stalled_cursors = None;
            continue;
        }

        match result {
            Ok(batch) => {
                backoff = timings.initial_backoff;
                if !batch.paused.is_empty() {
                    paused.extend(batch.paused);
                    let _ = to_store.send(Event::Paused(
                        paused.iter().map(|(d, m)| (*d, m.clone())).collect(),
                    ));
                }
                let has_items = !batch.items.is_empty();
                let own_ahead = own_cursor.is_some_and(|(_, acked)| batch.own.head > acked);
                let _ = to_pusher.send(Command::PullerDevices(batch.devices.clone()));
                let _ = to_store.send(Event::Devices {
                    devices: batch.devices,
                    retired_streams: batch.retired_streams,
                });
                let _ = to_store.send(Event::OwnStream {
                    own: batch.own,
                    digest_mismatch: batch.digest_mismatch,
                });
                if has_items {
                    let _ = to_store.send(Event::Received(batch.items));
                }
                let _ = to_pusher.send(Command::PullerHealthy);
                (wake)();

                if has_items || batch.digest_mismatch || own_ahead {
                    let (lock, cvar) = &*shared;
                    let guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                    let (guard, _) = cvar
                        .wait_timeout_while(guard, Duration::from_secs(10), |g| {
                            !g.shutdown
                                && g.generation == generation
                                && g.cursors_version == cursors_version
                        })
                        .unwrap_or_else(|p| p.into_inner());
                    let new_peers = guard.peer_cursors.clone();
                    let same_gen = guard.generation == generation && !guard.shutdown;
                    drop(guard);
                    if same_gen && has_items && new_peers == peer_cursors {
                        let stall_delay = if last_stalled_cursors.as_ref() == Some(&peer_cursors) {
                            (backoff * 2).min(timings.max_backoff)
                        } else {
                            timings.initial_backoff
                        };
                        backoff = stall_delay;
                        last_stalled_cursors = Some(peer_cursors);
                        wait_interruptible(&shared, generation, stall_delay);
                    } else {
                        last_stalled_cursors = None;
                    }
                }
            }
            Err(PullError::Unauthorized(lost)) => {
                let _ = to_pusher.send(Command::PullerUnauthorized { generation, lost });
                wait_interruptible(&shared, generation, Duration::from_secs(60));
            }
            Err(PullError::StaleEpoch) => {
                let _ = to_pusher.send(Command::PullerStaleEpoch { generation });
                wait_interruptible(&shared, generation, Duration::from_secs(60));
            }
            Err(PullError::Transient(msg)) => {
                let _ = to_pusher.send(Command::PullerOffline(msg));
                wait_interruptible(&shared, generation, backoff);
                backoff = (backoff * 2).min(timings.max_backoff);
            }
            Err(PullError::Fatal(msg)) => {
                let _ = to_pusher.send(Command::PullerFailed(msg));
                wait_interruptible(&shared, generation, backoff);
                backoff = (backoff * 2).min(timings.max_backoff);
            }
        }
    }
}

fn wait_interruptible(
    shared: &Arc<(Mutex<PullerShared>, Condvar)>,
    generation: u64,
    delay: Duration,
) {
    let (lock, cvar) = &**shared;
    let guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let _ = cvar.wait_timeout_while(guard, delay, |g| {
        !g.shutdown && g.generation == generation && !g.immediate_pull
    });
}

/// Fetches every stream past the cursors. `skip` lists paused streams, asked for past their
/// end so the server sends none of their items. An item that cannot be read pauses its stream
/// only: the rest of that stream is skipped and reported in `PullResult::paused`.
fn fetch_all_streams(
    session: &PullerSession,
    own_cursor: Option<(DeviceId, u64)>,
    peer_cursors: &[(DeviceId, u64)],
    skip: &HashSet<DeviceId>,
    initial_wait_secs: u64,
) -> Result<PullResult, PullError> {
    let mut since_map: HashMap<DeviceId, u64> = peer_cursors.iter().copied().collect();
    if let Some((own_dev, acked)) = own_cursor {
        since_map.insert(own_dev, acked);
    }
    for &dev in skip {
        since_map.insert(dev, u64::MAX);
    }
    let mut paused: Vec<(DeviceId, String)> = Vec::new();
    let mut devices_after: Option<DeviceId> = None;
    let mut all_items = Vec::new();
    let mut all_devices = Vec::new();
    let mut retired_streams: HashMap<DeviceId, u64> = HashMap::new();
    let mut seen_devices = HashSet::new();
    let mut own_head = 0u64;
    let mut own_digests = Vec::new();
    let mut wait = initial_wait_secs;

    for page_idx in 0..64 {
        let mut since_vec: Vec<(DeviceId, u64)> = since_map.iter().map(|(&d, &s)| (d, s)).collect();
        since_vec.sort_by_key(|(d, _)| *d);

        let page = session
            .client
            .get_streams(
                session.token.expose(),
                &since_vec,
                devices_after,
                wait,
                page_idx > 0,
            )
            .map_err(|err| match err {
                ClientError::Unauthorized(lost) => PullError::Unauthorized(lost),
                ClientError::StaleEpoch(_) => PullError::StaleEpoch,
                other if other.is_transient() => PullError::Transient(other.to_string()),
                other => PullError::Fatal(other.to_string()),
            })?;

        if page.key_epoch != session.key_epoch {
            return Err(PullError::StaleEpoch);
        }

        own_head = own_head.max(page.own.head);
        for (seq, digest) in page.own.digests {
            let entry = since_map.entry(session.device_id).or_insert(0);
            *entry = (*entry).max(seq);
            own_digests.push((seq, digest));
        }

        for (id, head) in retired_stream_heads(&page.devices) {
            retired_streams
                .entry(id)
                .and_modify(|h| *h = (*h).max(head))
                .or_insert(head);
        }
        for decoded in decode_devices(&session.device_key, session.account_id, &page.devices) {
            if seen_devices.insert(decoded.id) {
                all_devices.push(decoded);
            }
        }

        for item in page.items {
            let dev: DeviceId = item
                .device
                .parse()
                .map_err(|e| PullError::Fatal(format!("Invalid stream device id: {e}")))?;
            if paused.iter().any(|(d, _)| *d == dev) {
                continue;
            }
            match open_item(session, dev, &item) {
                Ok(incoming) => {
                    let entry = since_map.entry(dev).or_insert(0);
                    *entry = (*entry).max(item.seq);
                    all_items.push(incoming);
                }
                Err(why) => {
                    since_map.insert(dev, u64::MAX);
                    paused.push((dev, format!("item {}: {why}", item.seq)));
                }
            }
        }

        devices_after = match page.devices_cursor {
            Some(ref raw) => Some(
                raw.parse()
                    .map_err(|e| PullError::Fatal(format!("Invalid devices_cursor: {e}")))?,
            ),
            None => None,
        };
        if !page.more {
            break;
        }
        wait = 0;
    }

    let mut digest_mismatch = false;
    if let Ok(sent) = session.sent_digests.lock() {
        for (seq, srv_digest) in &own_digests {
            if let Some(local_digest) = sent.get(seq) {
                if local_digest != srv_digest {
                    digest_mismatch = true;
                    break;
                }
            }
        }
    }

    Ok(PullResult {
        items: all_items,
        devices: all_devices,
        retired_streams,
        own: OwnStream {
            head: own_head,
            digests: own_digests,
        },
        digest_mismatch,
        paused,
    })
}

fn open_item(
    session: &PullerSession,
    dev: DeviceId,
    item: &canopy_sync_wire::StreamItem,
) -> Result<Incoming, String> {
    let (kind, snapshot) = match item.kind.as_str() {
        KIND_BATCH => (ItemKind::Batch, false),
        KIND_SNAPSHOT => (ItemKind::Snapshot, true),
        other => return Err(format!("unknown item kind {other}")),
    };
    let env_bytes = BASE64URL_NOPAD
        .decode(item.body.as_bytes())
        .map_err(|e| format!("invalid envelope encoding: {e}"))?;
    let pos = Position {
        account: session.account_id,
        epoch: session.key_epoch,
        device: dev,
        kind,
        seq: item.seq,
    };
    let plain = keys::open(&session.stream_key, &pos, &Envelope(env_bytes))
        .map_err(|e| format!("cannot be decrypted: {e}"))?;
    Incoming::decode_plain(dev, item.seq, snapshot, &plain)
        .map_err(|e| format!("cannot be read: {e}"))
}

/// `sync_state.bound_to`: `server|account id|email`. The email lets a start without a keyring
/// name the account and sign in again as the same device.
fn bound_to_string(server: &url::Url, account_id: AccountId, email: &str) -> String {
    format!(
        "{}|{account_id}|{email}",
        server.as_str().trim_end_matches('/')
    )
}

/// The server and email in a `bound_to` written by `bound_to_string`.
pub(super) fn parse_bound_to(bound_to: &str) -> Option<(url::Url, String)> {
    let mut parts = bound_to.splitn(3, '|');
    let server = url::Url::parse(parts.next()?).ok()?;
    let _account = parts.next()?;
    let email = parts.next()?.to_owned();
    Some((server, email))
}

fn make_credentials(
    password: &str,
    account_key: &AccountKey,
    account_id: AccountId,
    key_epoch: u32,
) -> anyhow::Result<Credentials> {
    let kdf = KdfParams::generate()?;
    let stretched = keys::stretch(password, &kdf)?;
    let (auth_key, wrap_key) = stretched.split();
    let wrapped = account_key.wrap(&wrap_key, account_id, key_epoch)?;
    let auth_b64 = auth_key.to_base64url();
    Ok(Credentials {
        kdf: KdfInfo {
            alg: KDF_ALG_ARGON2ID.to_owned(),
            m_kib: kdf.m_kib,
            t: kdf.t,
            p: kdf.p,
            salt: BASE64URL_NOPAD.encode(&kdf.salt),
        },
        auth_key: (*auth_b64).clone(),
        wrapped_key: BASE64URL_NOPAD.encode(&wrapped.0),
    })
}

fn landed(client: &Client, email: &str, expected_salt: &str) -> Option<bool> {
    client
        .prelogin(email)
        .ok()
        .map(|info| info.salt == expected_salt)
}

fn retired_stream_heads(raw: &[DeviceView]) -> HashMap<DeviceId, u64> {
    let mut out = HashMap::new();
    for view in raw {
        if view.retired && view.stream_head > 0 {
            if let Ok(id) = view.id.parse::<DeviceId>() {
                out.insert(id, view.stream_head);
            }
        }
    }
    out
}

fn parse_kdf_info(info: &KdfInfo) -> anyhow::Result<KdfParams> {
    anyhow::ensure!(
        info.alg == KDF_ALG_ARGON2ID,
        "Unsupported KDF algorithm: {}",
        info.alg
    );
    let salt_bytes = BASE64URL_NOPAD
        .decode(info.salt.as_bytes())
        .map_err(|err| anyhow::anyhow!("Invalid KDF salt encoding: {err}"))?;
    let salt: [u8; 16] = salt_bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("KDF salt must be 16 bytes"))?;
    Ok(KdfParams {
        m_kib: info.m_kib,
        t: info.t,
        p: info.p,
        salt,
    })
}

fn seal_device_label(
    key: &DeviceKey,
    account: AccountId,
    device: DeviceId,
    label: &DeviceLabel,
) -> anyhow::Result<String> {
    let payload = serde_json::json!({
        "name": label.name,
        "kind": label.kind.as_str(),
    });
    let bytes = Zeroizing::new(serde_json::to_vec(&payload)?);
    let sealed = keys::seal_device_meta(key, account, device, &bytes)?;
    Ok(BASE64URL_NOPAD.encode(&sealed.0))
}

fn decode_devices(key: &DeviceKey, account: AccountId, raw: &[DeviceView]) -> Vec<Device> {
    let mut out = Vec::with_capacity(raw.len());
    for view in raw {
        let Ok(id) = view.id.parse::<DeviceId>() else {
            continue;
        };
        let (name, kind) = if view.meta.is_empty() {
            ("Canopy device".to_owned(), DeviceKind::Desktop)
        } else {
            decode_single_meta(key, account, id, &view.meta)
                .unwrap_or_else(|| ("Canopy device".to_owned(), DeviceKind::Desktop))
        };
        out.push(Device {
            id,
            name,
            kind,
            last_seen_ms: view.last_seen_at.map(|secs| secs.saturating_mul(1000)),
            retired: view.retired,
        });
    }
    out
}

fn decode_single_meta(
    key: &DeviceKey,
    account: AccountId,
    device: DeviceId,
    meta_b64: &str,
) -> Option<(String, DeviceKind)> {
    let sealed = BASE64URL_NOPAD.decode(meta_b64.as_bytes()).ok()?;
    let plain = keys::open_device_meta(key, account, device, &SealedDeviceMeta(sealed)).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&plain).ok()?;
    let name = v.get("name")?.as_str()?.to_owned();
    let kind = v
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .and_then(|s| DeviceKind::parse(s).ok())
        .unwrap_or(DeviceKind::Desktop);
    Some((name, kind))
}

/// `delay` scaled by a random factor in [0.75, 1.25), so devices that failed together do not
/// retry together.
fn jittered(delay: Duration) -> Duration {
    let mut byte = [0u8; 1];
    let _ = getrandom::fill(&mut byte);
    delay.mul_f64(0.75 + f64::from(byte[0]) / 512.0)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
