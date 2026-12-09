use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use canopy::{
    browser::Browser,
    secret::Secret,
    sync::{
        self, DeviceKind, DeviceLabel, Installation, SecretError, SecretStore, Start, Zeroizing,
    },
    views,
};
use url::Url;

use super::{BrowserError, MobileBrowser, PageBadge, TreeBadge, Update};

#[derive(Debug, uniffi::Error)]
pub enum SecretStoreError {
    Unavailable { reason: String },
    Failed { reason: String },
}

impl std::fmt::Display for SecretStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable { reason } | Self::Failed { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for SecretStoreError {}

impl From<uniffi::UnexpectedUniFFICallbackError> for SecretStoreError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed {
            reason: error.reason,
        }
    }
}

impl From<SecretStoreError> for SecretError {
    fn from(error: SecretStoreError) -> Self {
        match error {
            SecretStoreError::Unavailable { reason } => Self::Unavailable(reason),
            SecretStoreError::Failed { reason } => Self::Failed(reason),
        }
    }
}

/// Platform secret store implemented by Kotlin (Android Keystore + encrypted file in `filesDir`).
#[uniffi::export(callback_interface)]
pub trait SyncSecretStore: Send + std::marker::Sync {
    fn load(&self) -> Result<Option<Vec<u8>>, SecretStoreError>;
    fn save(&self, blob: Vec<u8>) -> Result<(), SecretStoreError>;
    fn clear(&self) -> Result<(), SecretStoreError>;
}

/// Wake hook called by the sync worker thread when the store thread should run `sync_pump`.
#[uniffi::export(callback_interface)]
pub trait SyncWaker: Send + std::marker::Sync {
    fn wake(&self);
}

struct BridgeSecretStore(Box<dyn SyncSecretStore>);

impl SecretStore for BridgeSecretStore {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        self.0
            .load()
            .map(|opt| opt.map(Zeroizing::new))
            .map_err(SecretError::from)
    }

    fn save(&self, blob: &[u8]) -> Result<(), SecretError> {
        self.0.save(blob.to_vec()).map_err(SecretError::from)
    }

    fn clear(&self) -> Result<(), SecretError> {
        self.0.clear().map_err(SecretError::from)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum SyncRequest {
    SignIn {
        server: String,
        email: String,
        password: String,
    },
    SignUp {
        server: String,
        email: String,
        password: String,
        invite: Option<String>,
    },
    Unlock {
        password: String,
    },
    SignOut,
    SyncNow,
    DismissNotice,
    Foreground {
        foreground: bool,
    },
    Background,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum SyncPasswordReason {
    KeyringUnavailable,
    PasswordChanged,
    AccountReset,
    CopiedProfile,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum SyncState {
    Off,
    Working,
    UpToDate {
        at_ms: i64,
    },
    Offline {
        since_ms: i64,
        pending: u32,
    },
    NeedsPassword {
        reason: SyncPasswordReason,
    },
    NeedsUpdate,
    ClockAhead {
        device_id: String,
        device_name: String,
        ahead_ms: i64,
    },
    Removed,
    Failed {
        message: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum SyncDeviceKind {
    Desktop,
    Phone,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SyncDevice {
    pub id: String,
    pub name: String,
    pub kind: SyncDeviceKind,
    pub last_seen_ms: Option<i64>,
    pub retired: bool,
    pub current: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SyncAccount {
    pub server: String,
    pub host: String,
    pub email: String,
    pub this_device: String,
    pub devices: Vec<SyncDevice>,
    pub has_recovery_key: bool,
    pub used_bytes: u64,
    pub quota_bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum SyncNotice {
    RecoveryKey,
    PasswordChanged,
    SignedOut,
    SignedOutLocally,
    CredentialsNotSaved {
        reason: String,
    },
    ClockSkew {
        device_id: String,
        device_name: String,
    },
    MoveUndone {
        other_device_name: Option<String>,
        tree_count: u32,
    },
    NewDevice {
        previous_device_id: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SyncStatus {
    pub state: SyncState,
    pub account: Option<SyncAccount>,
    pub notice: Option<SyncNotice>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, uniffi::Record)]
pub struct SyncPumpResult {
    pub update: Update,
    pub status: Option<SyncStatus>,
    pub logins_changed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ElsewhereTree {
    pub tree: TreeBadge,
    pub resting: PageBadge,
    pub pages: u32,
    pub waiting: u32,
    pub saved: bool,
    pub waiting_pages: Vec<PageBadge>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ElsewhereGroup {
    pub device_id: String,
    pub device_name: String,
    pub device_kind: Option<SyncDeviceKind>,
    pub last_seen_ms: Option<i64>,
    pub trees: Vec<ElsewhereTree>,
}

#[uniffi::export]
impl MobileBrowser {
    /// Opens `forest.sqlite3` in `data_dir` and starts the end-to-end encrypted sync driver.
    #[uniffi::constructor]
    pub fn open_with_sync(
        data_dir: String,
        device_name: String,
        installation_id: Option<String>,
        secrets: Box<dyn SyncSecretStore>,
        waker: Box<dyn SyncWaker>,
    ) -> Result<Arc<Self>, BrowserError> {
        let data_path = Path::new(&data_dir);
        let browser = Browser::open(&data_path.join("forest.sqlite3"))
            .map_err(|error| BrowserError::Store(format!("{error:#}")))?;
        let trimmed_name = device_name.trim();
        let name = if trimmed_name.is_empty() {
            "Android phone".to_owned()
        } else {
            trimmed_name.to_owned()
        };
        let installation = installation_id
            .as_deref()
            .and_then(|id| Installation::from_id(id, data_path));
        let start = Start {
            device: DeviceLabel {
                name,
                kind: DeviceKind::Phone,
            },
            secrets: Box::new(BridgeSecretStore(secrets)),
            wake: Arc::new(move || waker.wake()),
            installation,
        };
        Ok(Arc::new(Self {
            views: Mutex::new(views::Views::with_sync(browser, start)),
        }))
    }

    pub fn attach_vault(&self, vault: Arc<crate::MobileVault>) -> Result<(), BrowserError> {
        let mut views = self.lock()?;
        views.attach_logins(vault.logins_arc());
        Ok(())
    }

    pub fn sync_request(&self, request: SyncRequest) -> Result<(), BrowserError> {
        let parsed = request.parse()?;
        let views = self.lock()?;
        views.sync_request(parsed);
        Ok(())
    }

    pub fn sync_status(&self) -> Result<SyncStatus, BrowserError> {
        let views = self.lock()?;
        Ok(views.sync_status().into())
    }

    pub fn sync_pump(&self) -> Result<SyncPumpResult, BrowserError> {
        let mut views = self.lock()?;
        Ok(views.sync_pump()?.into())
    }

    pub fn elsewhere(&self) -> Result<Vec<ElsewhereGroup>, BrowserError> {
        let mut views = self.lock()?;
        Ok(views.elsewhere()?.into_iter().map(Into::into).collect())
    }
}

impl SyncRequest {
    fn parse(self) -> Result<sync::Request, BrowserError> {
        let parse_server = |raw: String| -> Result<Url, BrowserError> {
            let trimmed = raw.trim();
            Url::parse(trimmed).map_err(|_| {
                BrowserError::Input(
                    "Enter a valid server URL (https://… or http://127.0.0.1:…).".into(),
                )
            })
        };
        let parse_email = |raw: String| -> Result<String, BrowserError> {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(BrowserError::Input("Enter an email address.".into()));
            }
            Ok(trimmed.to_owned())
        };
        let parse_password = |raw: String| -> Result<Secret, BrowserError> {
            if raw.is_empty() {
                return Err(BrowserError::Input("Enter a password.".into()));
            }
            Ok(Secret::new(raw))
        };
        Ok(match self {
            Self::SignIn {
                server,
                email,
                password,
            } => sync::Request::SignIn {
                server: parse_server(server)?,
                email: parse_email(email)?,
                password: parse_password(password)?,
            },
            Self::SignUp {
                server,
                email,
                password,
                invite,
            } => sync::Request::SignUp {
                server: parse_server(server)?,
                email: parse_email(email)?,
                password: parse_password(password)?,
                invite: invite
                    .map(|code| code.trim().to_owned())
                    .filter(|code| !code.is_empty()),
            },
            Self::Unlock { password } => sync::Request::Unlock {
                password: parse_password(password)?,
            },
            Self::SignOut => sync::Request::SignOut,
            Self::SyncNow => sync::Request::SyncNow,
            Self::DismissNotice => sync::Request::DismissNotice,
            Self::Foreground { foreground } => sync::Request::Foreground(foreground),
            Self::Background => sync::Request::Background {
                done: Box::new(|_| {}),
            },
        })
    }
}

fn device_name_from_account(account: Option<&sync::Account>, id: sync::DeviceId) -> String {
    account
        .and_then(|acct| acct.devices.iter().find(|d| d.id == id))
        .map(|d| d.name.as_str())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("another device")
        .to_owned()
}

impl From<DeviceKind> for SyncDeviceKind {
    fn from(kind: DeviceKind) -> Self {
        match kind {
            DeviceKind::Desktop => Self::Desktop,
            DeviceKind::Phone => Self::Phone,
        }
    }
}

impl From<sync::PasswordReason> for SyncPasswordReason {
    fn from(reason: sync::PasswordReason) -> Self {
        match reason {
            sync::PasswordReason::KeyringUnavailable => Self::KeyringUnavailable,
            sync::PasswordReason::PasswordChanged => Self::PasswordChanged,
            sync::PasswordReason::AccountReset => Self::AccountReset,
            sync::PasswordReason::CopiedProfile => Self::CopiedProfile,
        }
    }
}

impl From<sync::Account> for SyncAccount {
    fn from(
        sync::Account {
            server,
            email,
            this_device,
            devices,
            has_recovery_key,
            used_bytes,
            quota_bytes,
        }: sync::Account,
    ) -> Self {
        let host = server
            .host_str()
            .unwrap_or_else(|| server.as_str())
            .to_owned();
        let devices = devices
            .into_iter()
            .map(
                |sync::Device {
                     id,
                     name,
                     kind,
                     last_seen_ms,
                     retired,
                 }| SyncDevice {
                    id: id.to_string(),
                    name,
                    kind: kind.into(),
                    last_seen_ms,
                    retired,
                    current: id == this_device,
                },
            )
            .collect();
        Self {
            server: server.into(),
            host,
            email,
            this_device: this_device.to_string(),
            devices,
            has_recovery_key,
            used_bytes,
            quota_bytes,
        }
    }
}

impl From<sync::Status> for SyncStatus {
    fn from(
        sync::Status {
            state,
            account,
            notice,
        }: sync::Status,
    ) -> Self {
        let state = match state {
            sync::State::Off => SyncState::Off,
            sync::State::Working => SyncState::Working,
            sync::State::UpToDate { at_ms } => SyncState::UpToDate { at_ms },
            sync::State::Offline { since_ms, pending } => SyncState::Offline {
                since_ms,
                pending: u32::try_from(pending).unwrap_or(u32::MAX),
            },
            sync::State::NeedsPassword { reason } => SyncState::NeedsPassword {
                reason: reason.into(),
            },
            sync::State::NeedsUpdate => SyncState::NeedsUpdate,
            sync::State::ClockAhead { device, ahead_ms } => SyncState::ClockAhead {
                device_id: device.to_string(),
                device_name: device_name_from_account(account.as_ref(), device),
                ahead_ms,
            },
            sync::State::Removed => SyncState::Removed,
            sync::State::Failed { message } => SyncState::Failed { message },
        };
        let notice = notice.map(|n| match n {
            sync::Notice::RecoveryKey(_) => SyncNotice::RecoveryKey,
            sync::Notice::PasswordChanged => SyncNotice::PasswordChanged,
            sync::Notice::SignedOut => SyncNotice::SignedOut,
            sync::Notice::SignedOutLocally => SyncNotice::SignedOutLocally,
            sync::Notice::CredentialsNotSaved(reason) => SyncNotice::CredentialsNotSaved { reason },
            sync::Notice::ClockSkew { device } => SyncNotice::ClockSkew {
                device_id: device.to_string(),
                device_name: device_name_from_account(account.as_ref(), device),
            },
            sync::Notice::MoveUndone { other, trees } => SyncNotice::MoveUndone {
                other_device_name: other.map(|d| device_name_from_account(account.as_ref(), d)),
                tree_count: u32::try_from(trees.len()).unwrap_or(u32::MAX),
            },
            sync::Notice::NewDevice { previous } => SyncNotice::NewDevice {
                previous_device_id: previous.to_string(),
            },
        });
        Self {
            state,
            account: account.map(Into::into),
            notice,
        }
    }
}

impl From<views::SyncPump> for SyncPumpResult {
    fn from(
        views::SyncPump {
            update,
            status,
            logins_changed,
        }: views::SyncPump,
    ) -> Self {
        Self {
            update: update.into(),
            status: status.map(Into::into),
            logins_changed,
        }
    }
}

impl From<views::ElsewhereTree> for ElsewhereTree {
    fn from(
        views::ElsewhereTree {
            tree,
            resting,
            pages,
            waiting,
            saved,
            waiting_pages,
        }: views::ElsewhereTree,
    ) -> Self {
        Self {
            tree: tree.into(),
            resting: resting.into(),
            pages: u32::try_from(pages).unwrap_or(u32::MAX),
            waiting: u32::try_from(waiting).unwrap_or(u32::MAX),
            saved,
            waiting_pages: waiting_pages.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<views::ElsewhereGroup> for ElsewhereGroup {
    fn from(
        views::ElsewhereGroup {
            device_id,
            device_name,
            device_kind,
            last_seen_ms,
            trees,
        }: views::ElsewhereGroup,
    ) -> Self {
        Self {
            device_id: device_id.to_string(),
            device_name,
            device_kind: device_kind.map(Into::into),
            last_seen_ms,
            trees: trees.into_iter().map(Into::into).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    };

    use super::*;

    struct MemorySecrets {
        blob: Mutex<Option<Vec<u8>>>,
        fail_unavailable: bool,
    }

    impl SyncSecretStore for MemorySecrets {
        fn load(&self) -> Result<Option<Vec<u8>>, SecretStoreError> {
            if self.fail_unavailable {
                return Err(SecretStoreError::Unavailable {
                    reason: "keystore locked".into(),
                });
            }
            Ok(self.blob.lock().unwrap().clone())
        }

        fn save(&self, blob: Vec<u8>) -> Result<(), SecretStoreError> {
            if self.fail_unavailable {
                return Err(SecretStoreError::Unavailable {
                    reason: "keystore locked".into(),
                });
            }
            *self.blob.lock().unwrap() = Some(blob);
            Ok(())
        }

        fn clear(&self) -> Result<(), SecretStoreError> {
            *self.blob.lock().unwrap() = None;
            Ok(())
        }
    }

    struct CountingWaker(Arc<AtomicUsize>);

    impl SyncWaker for CountingWaker {
        fn wake(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn open_with_sync_starts_driver_wakes_and_pumps_off_status() {
        let dir = tempfile::tempdir().unwrap();
        let wakes = Arc::new(AtomicUsize::new(0));
        let browser = MobileBrowser::open_with_sync(
            dir.path().to_string_lossy().into_owned(),
            "Pixel 8".into(),
            Some("android-install-1".into()),
            Box::new(MemorySecrets {
                blob: Mutex::new(None),
                fail_unavailable: false,
            }),
            Box::new(CountingWaker(wakes.clone())),
        )
        .unwrap();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while wakes.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            wakes.load(Ordering::SeqCst) > 0,
            "worker wakes store thread on startup"
        );
        let pumped = browser.sync_pump().unwrap();
        assert!(!pumped.logins_changed);
        let status = pumped
            .status
            .unwrap_or_else(|| browser.sync_status().unwrap());
        assert_eq!(status.state, SyncState::Off);
        assert!(status.account.is_none());
    }

    #[test]
    fn attach_vault_wires_mobile_vault_and_sync_pump() {
        use crate::{MobileVault, PlatformSecrets, SecretFailure};
        use std::collections::HashMap;

        struct MemoryVaultSecrets(Mutex<HashMap<String, Vec<u8>>>);
        impl PlatformSecrets for MemoryVaultSecrets {
            fn load(&self, name: String) -> Result<Option<Vec<u8>>, SecretFailure> {
                Ok(self.0.lock().unwrap().get(&name).cloned())
            }
            fn save(&self, name: String, blob: Vec<u8>) -> Result<(), SecretFailure> {
                self.0.lock().unwrap().insert(name, blob);
                Ok(())
            }
            fn clear(&self, name: String) -> Result<(), SecretFailure> {
                self.0.lock().unwrap().remove(&name);
                Ok(())
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let wakes = Arc::new(AtomicUsize::new(0));
        let browser = MobileBrowser::open_with_sync(
            dir.path().to_string_lossy().into_owned(),
            "Pixel 8".into(),
            Some("android-install-vault".into()),
            Box::new(MemorySecrets {
                blob: Mutex::new(None),
                fail_unavailable: false,
            }),
            Box::new(CountingWaker(wakes.clone())),
        )
        .unwrap();
        let vault = MobileVault::open(
            dir.path().to_string_lossy().into_owned(),
            Box::new(MemoryVaultSecrets(Mutex::new(HashMap::new()))),
        )
        .unwrap();

        browser.attach_vault(Arc::clone(&vault)).unwrap();
        assert!(!vault.logins_arc().take_changed());

        vault
            .add(
                "https://example.org".into(),
                "alice".into(),
                "hunter2".into(),
            )
            .unwrap();
        assert!(vault.logins_arc().take_changed());

        let pumped = browser.sync_pump().unwrap();
        assert!(!pumped.logins_changed);
    }

    #[test]
    fn sync_request_validates_inputs() {
        assert!(matches!(
            SyncRequest::SignIn {
                server: "not a url".into(),
                email: "a@b.c".into(),
                password: "secret".into(),
            }
            .parse(),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::SignUp {
                server: "https://sync.example.org".into(),
                email: "   ".into(),
                password: "secret".into(),
                invite: None,
            }
            .parse(),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::Unlock {
                password: String::new(),
            }
            .parse(),
            Err(BrowserError::Input(_))
        ));
        assert!(SyncRequest::SignUp {
            server: "http://127.0.0.1:8080".into(),
            email: "alice@example.org".into(),
            password: "correct horse".into(),
            invite: Some("  INVITE-1  ".into()),
        }
        .parse()
        .is_ok());
        assert!(SyncRequest::Foreground { foreground: true }.parse().is_ok());
        assert!(SyncRequest::Background.parse().is_ok());
    }

    #[test]
    fn secret_store_errors_map_distinctly() {
        assert_eq!(
            SecretError::from(SecretStoreError::Unavailable {
                reason: "locked".into()
            }),
            SecretError::Unavailable("locked".into())
        );
        assert_eq!(
            SecretError::from(SecretStoreError::Failed {
                reason: "corrupt".into()
            }),
            SecretError::Failed("corrupt".into())
        );
    }

    #[test]
    fn sync_status_converts_account_devices_clock_ahead_and_notices() {
        let me: sync::DeviceId = "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse().unwrap();
        let desktop: sync::DeviceId = "01ARZ3NDEKTSV4RRFFQ69G5FAW".parse().unwrap();
        let status = sync::Status {
            state: sync::State::ClockAhead {
                device: desktop,
                ahead_ms: 90_000,
            },
            account: Some(sync::Account {
                server: Url::parse("https://sync.canopy.test").unwrap(),
                email: "alice@canopy.test".into(),
                this_device: me,
                devices: vec![
                    sync::Device {
                        id: me,
                        name: "Pixel 8".into(),
                        kind: DeviceKind::Phone,
                        last_seen_ms: Some(1_700_000_000_000),
                        retired: false,
                    },
                    sync::Device {
                        id: desktop,
                        name: "Padman".into(),
                        kind: DeviceKind::Desktop,
                        last_seen_ms: Some(1_700_000_050_000),
                        retired: false,
                    },
                ],
                has_recovery_key: false,
                used_bytes: 2048,
                quota_bytes: 1024 * 1024,
            }),
            notice: Some(sync::Notice::CredentialsNotSaved("keystore locked".into())),
        };
        let converted: SyncStatus = status.into();
        assert_eq!(
            converted.state,
            SyncState::ClockAhead {
                device_id: desktop.to_string(),
                device_name: "Padman".into(),
                ahead_ms: 90_000,
            }
        );
        let acct = converted.account.unwrap();
        assert_eq!(acct.host, "sync.canopy.test");
        assert_eq!(acct.used_bytes, 2048);
        assert_eq!(acct.quota_bytes, 1024 * 1024);
        assert!(acct.devices[0].current);
        assert!(!acct.devices[1].current);
        assert_eq!(
            converted.notice,
            Some(SyncNotice::CredentialsNotSaved {
                reason: "keystore locked".into()
            })
        );
    }
}
