use std::cell::RefCell;
use std::sync::{mpsc, Arc};

use url::Url;

pub(crate) mod client;
pub(crate) mod keys;
pub(crate) mod secret_store;
pub(crate) mod vault;
pub(crate) mod worker;

use crate::browser::ledger::OwnStream;
pub use crate::browser::ledger::{Applied, DeviceKind, SyncDeviceInfo};
pub use crate::browser::DeviceId;
use crate::browser::{Browser, TreeId};
use crate::secret::Secret;
pub use secret_store::FileSecret;
#[cfg(feature = "desktop-profile")]
pub use secret_store::KeyringSecret;

/// Called from a worker thread when the store owner should `pump`.
/// Must only schedule work on the store thread and return immediately.
pub type Waker = Arc<dyn Fn() + Send + std::marker::Sync>;

/// Platform secret storage holding one opaque `VaultBlob`.
pub trait SecretStore: Send + 'static {
    fn load(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, SecretError>;
    fn save(&self, blob: &[u8]) -> Result<(), SecretError>;
    fn clear(&self) -> Result<(), SecretError>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SecretError {
    Unavailable(String),
    Failed(String),
}

impl std::fmt::Display for SecretError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(msg) | Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for SecretError {}

pub struct Start {
    pub device: DeviceLabel,
    pub secrets: Box<dyn SecretStore>,
    pub wake: Waker,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceLabel {
    pub name: String,
    pub kind: DeviceKind,
}

/// Account actions and switches. Results arrive as `Status` from a later `pump`.
pub enum Request {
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
    ClockSkew { device: DeviceId },
    MoveUndone { other: DeviceId, trees: Vec<TreeId> },
    NewDevice { previous: DeviceId },
}

/// Key to the ledger exchange methods in `browser::ledger`. Only `canopy::sync` constructs it.
pub struct Pass(());

impl Pass {
    #[allow(dead_code)]
    pub(crate) fn new() -> Self {
        Self(())
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn for_test() -> Self {
        Self(())
    }
}

/// The sync handle. Lives beside `Browser` on the store thread.
pub struct Sync {
    #[allow(dead_code)]
    to_worker: mpsc::Sender<worker::Command>,
    #[allow(dead_code)]
    from_worker: mpsc::Receiver<worker::Event>,
    #[allow(dead_code)]
    state: RefCell<PumpState>,
    #[allow(dead_code)]
    threads: RefCell<Vec<std::thread::JoinHandle<()>>>,
}

#[allow(dead_code)]
struct PumpState {
    in_flight: Option<u64>,
    last_local_write_ms: Option<i64>,
    last_status: Option<Status>,
    vault: crate::browser::ledger::VaultBinding,
    own: Option<OwnStream>,
    reenrolling: bool,
    needs_initial_snapshot: bool,
    snapshot_all_rows: bool,
    batches_since_snapshot: usize,
    bytes_since_snapshot: usize,
    last_snapshot_bytes: usize,
}

impl Sync {
    pub fn start(start: Start) -> Self {
        let _ = start;
        let (to_worker, _rx) = mpsc::channel();
        let (_tx, from_worker) = mpsc::channel();
        Self {
            to_worker,
            from_worker,
            state: RefCell::new(PumpState {
                in_flight: None,
                last_local_write_ms: None,
                last_status: None,
                vault: crate::browser::ledger::VaultBinding::Empty,
                own: None,
                reenrolling: false,
                needs_initial_snapshot: false,
                snapshot_all_rows: false,
                batches_since_snapshot: 0,
                bytes_since_snapshot: 0,
                last_snapshot_bytes: 0,
            }),
            threads: RefCell::new(Vec::new()),
        }
    }

    pub fn request(&self, request: Request) {
        let _ = self.to_worker.send(worker::Command::Account(request));
    }

    pub fn poke(&self) {
        let _ = self.to_worker.send(worker::Command::Poke);
    }

    pub fn status(&self) -> Status {
        self.state.borrow().last_status.clone().unwrap_or_default()
    }

    pub fn pump(&self, _browser: &mut Browser) -> Pump {
        Pump::default()
    }
}
