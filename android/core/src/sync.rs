use std::{path::Path, sync::Arc};

use canopy::{
    browser::Browser,
    secret::Secret,
    sync::{
        self, DeviceKind, DeviceLabel, Installation, SecretError, SecretStore, Start, SyncCode,
        SyncServer, Zeroizing,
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

#[uniffi::export]
pub fn sync_server_preset() -> Option<String> {
    SyncServer::preset().map(|server| server.url().to_string())
}

#[uniffi::export]
pub fn generate_sync_code(server: String) -> Result<String, BrowserError> {
    SyncServer::parse(&server)
        .and_then(SyncCode::generate)
        .map(|code| code.expose().to_owned())
        .map_err(|error| BrowserError::Input(error.to_string()))
}

#[derive(uniffi::Enum)]
pub enum SyncCodeAction {
    Scan,
    ShowQr,
    Replace,
}

#[derive(uniffi::Enum)]
pub enum SyncCodePreview {
    Pairing {
        server: String,
        code: String,
    },
    EmailPairing {
        server: String,
        email: String,
        text: String,
    },
    Qr {
        text: String,
    },
    Replacement {
        code: String,
    },
}

fn parse_sync_code(server: &str, input: &str) -> Result<SyncCode, BrowserError> {
    SyncServer::parse(server)
        .and_then(|server| SyncCode::parse(server, input))
        .map_err(|error| BrowserError::Input(error.to_string()))
}

fn preview_code(
    action: SyncCodeAction,
    input: &str,
    profile: Option<(Url, String)>,
) -> Result<SyncCodePreview, BrowserError> {
    let mismatch = || BrowserError::Input("Use the sync code for this profile.".into());
    let saved_code = || {
        let (server, login) = profile.as_ref().ok_or_else(mismatch)?;
        let code = parse_sync_code(server.as_str(), input)?;
        code.check_login(login).map_err(|_| mismatch())?;
        Ok::<_, BrowserError>(code)
    };
    Ok(match action {
        SyncCodeAction::Scan if input.starts_with("CANOPY-PAIR-1\n") => {
            if profile.is_some() {
                return Err(BrowserError::Input(
                    "Pair a new profile, or use your existing sign-in.".into(),
                ));
            }
            let pairing = sync::EmailPairing::parse(input)
                .map_err(|_| BrowserError::Input("Scan a valid Canopy pairing QR code.".into()))?;
            SyncCodePreview::EmailPairing {
                server: pairing.server().url().to_string(),
                email: pairing.email().to_owned(),
                text: input.to_owned(),
            }
        }
        SyncCodeAction::Scan => {
            let code = SyncCode::from_pairing(input)
                .map_err(|_| BrowserError::Input("Scan a Canopy Sync QR code.".into()))?;
            if let Some((server, login)) = profile {
                let bound = SyncServer::parse(server.as_str()).map_err(|_| mismatch())?;
                if code.server() != &bound {
                    return Err(mismatch());
                }
                code.check_login(&login).map_err(|_| mismatch())?;
            }
            SyncCodePreview::Pairing {
                server: code.server().url().to_string(),
                code: code.expose().to_owned(),
            }
        }
        SyncCodeAction::ShowQr => SyncCodePreview::Qr {
            text: saved_code()?.pairing_text().expose().to_owned(),
        },
        SyncCodeAction::Replace => SyncCodePreview::Replacement {
            code: saved_code()?
                .replacement()
                .map_err(|error| BrowserError::Input(error.to_string()))?
                .expose()
                .to_owned(),
        },
    })
}

#[derive(Clone, Eq, PartialEq, uniffi::Enum)]
pub enum SyncRequest {
    JoinPairing {
        text: String,
    },
    CreateWithCode {
        server: String,
        code: String,
        invite: Option<String>,
    },
    JoinWithCode {
        server: String,
        code: String,
    },
    UnlockWithCode {
        code: String,
    },
    RotateCode {
        current: String,
        replacement: String,
    },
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
    RenameDevice {
        name: String,
    },
    RemoveDevice {
        device_id: String,
    },
    ChangePassword {
        current: String,
        new_password: String,
    },
    MakeRecoveryKey {
        password: String,
    },
    Recover {
        server: String,
        email: String,
        recovery_key: String,
        new_password: String,
    },
    ResetAccount {
        server: String,
        email: String,
        code: String,
        new_password: String,
    },
    SignOut,
    SyncNow,
    DismissNotice,
    Foreground {
        foreground: bool,
    },
    Background,
}

impl std::fmt::Debug for SyncRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::JoinPairing { .. } => f.write_str("JoinPairing([REDACTED])"),
            Self::CreateWithCode { .. } => f.write_str("CreateWithCode([REDACTED])"),
            Self::JoinWithCode { .. } => f.write_str("JoinWithCode([REDACTED])"),
            Self::UnlockWithCode { .. } => f.write_str("UnlockWithCode([REDACTED])"),
            Self::RotateCode { .. } => f.write_str("RotateCode([REDACTED])"),
            Self::SignIn { server, email, .. } => f
                .debug_struct("SignIn")
                .field("server", server)
                .field("email", email)
                .field("password", &"[REDACTED]")
                .finish(),
            Self::SignUp {
                server,
                email,
                invite,
                ..
            } => f
                .debug_struct("SignUp")
                .field("server", server)
                .field("email", email)
                .field("password", &"[REDACTED]")
                .field("invite", &invite.as_ref().map(|_| "[REDACTED]"))
                .finish(),
            Self::Unlock { .. } => f
                .debug_struct("Unlock")
                .field("password", &"[REDACTED]")
                .finish(),
            Self::RenameDevice { name } => {
                f.debug_struct("RenameDevice").field("name", name).finish()
            }
            Self::RemoveDevice { device_id } => f
                .debug_struct("RemoveDevice")
                .field("device_id", device_id)
                .finish(),
            Self::ChangePassword { .. } => f
                .debug_struct("ChangePassword")
                .field("current", &"[REDACTED]")
                .field("new_password", &"[REDACTED]")
                .finish(),
            Self::MakeRecoveryKey { .. } => f
                .debug_struct("MakeRecoveryKey")
                .field("password", &"[REDACTED]")
                .finish(),
            Self::Recover { server, email, .. } => f
                .debug_struct("Recover")
                .field("server", server)
                .field("email", email)
                .field("recovery_key", &"[REDACTED]")
                .field("new_password", &"[REDACTED]")
                .finish(),
            Self::ResetAccount { server, email, .. } => f
                .debug_struct("ResetAccount")
                .field("server", server)
                .field("email", email)
                .field("code", &"[REDACTED]")
                .field("new_password", &"[REDACTED]")
                .finish(),
            Self::SignOut => f.write_str("SignOut"),
            Self::SyncNow => f.write_str("SyncNow"),
            Self::DismissNotice => f.write_str("DismissNotice"),
            Self::Foreground { foreground } => f
                .debug_struct("Foreground")
                .field("foreground", foreground)
                .finish(),
            Self::Background => f.write_str("Background"),
        }
    }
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
    Reconnect {
        server: String,
        email: Option<String>,
        error: Option<String>,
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
    pub email: Option<String>,
    pub this_device: String,
    pub devices: Vec<SyncDevice>,
    pub has_recovery_key: bool,
    pub used_bytes: u64,
    pub quota_bytes: u64,
}

#[derive(Clone, Eq, PartialEq, uniffi::Enum)]
pub enum SyncNotice {
    RecoveryKey {
        key: String,
    },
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

impl std::fmt::Debug for SyncNotice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RecoveryKey { .. } => f
                .debug_struct("RecoveryKey")
                .field("key", &"[REDACTED]")
                .finish(),
            Self::PasswordChanged => f.write_str("PasswordChanged"),
            Self::SignedOut => f.write_str("SignedOut"),
            Self::SignedOutLocally => f.write_str("SignedOutLocally"),
            Self::CredentialsNotSaved { reason } => f
                .debug_struct("CredentialsNotSaved")
                .field("reason", reason)
                .finish(),
            Self::ClockSkew {
                device_id,
                device_name,
            } => f
                .debug_struct("ClockSkew")
                .field("device_id", device_id)
                .field("device_name", device_name)
                .finish(),
            Self::MoveUndone {
                other_device_name,
                tree_count,
            } => f
                .debug_struct("MoveUndone")
                .field("other_device_name", other_device_name)
                .field("tree_count", tree_count)
                .finish(),
            Self::NewDevice { previous_device_id } => f
                .debug_struct("NewDevice")
                .field("previous_device_id", previous_device_id)
                .finish(),
        }
    }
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
        Ok(Self::from_views(
            data_path,
            views::Views::with_sync(browser, start)?,
        ))
    }

    pub fn attach_vault(&self, vault: Arc<crate::MobileVault>) -> Result<(), BrowserError> {
        let mut views = self.lock()?;
        views.attach_logins(vault.logins_arc());
        Ok(())
    }

    pub fn preview_sync_code(
        &self,
        action: SyncCodeAction,
        input: String,
    ) -> Result<SyncCodePreview, BrowserError> {
        let input = Zeroizing::new(input);
        let profile = self.lock()?.sync_identity()?;
        if matches!(action, SyncCodeAction::ShowQr)
            && profile
                .as_ref()
                .is_some_and(|(_, email)| !SyncCode::is_login(email))
        {
            let (send, receive) = std::sync::mpsc::channel();
            self.lock()?.sync_request(sync::Request::CreatePairing {
                done: Box::new(move |result| {
                    let _ = send.send(result);
                }),
            });
            let secret = receive
                .recv_timeout(std::time::Duration::from_secs(30))
                .map_err(|_| BrowserError::Input("Pairing timed out. Try again.".into()))?
                .map_err(BrowserError::Input)?;
            return Ok(SyncCodePreview::Qr {
                text: secret.expose().to_owned(),
            });
        }
        preview_code(action, &input, profile)
    }

    pub fn sync_request(&self, request: SyncRequest) -> Result<(), BrowserError> {
        let views = self.lock()?;
        let parsed = request.parse(|| views.sync_status().account)?;
        views.sync_request(parsed);
        Ok(())
    }

    pub fn sync_status(&self) -> Result<SyncStatus, BrowserError> {
        let views = self.lock()?;
        let mut status = SyncStatus::from(views.sync_status());
        status.resolve_profile(&views)?;
        Ok(status)
    }

    pub fn sync_pump(&self) -> Result<SyncPumpResult, BrowserError> {
        let mut views = self.lock()?;
        let mut pump = SyncPumpResult::from(views.sync_pump()?);
        if let Some(status) = &mut pump.status {
            status.resolve_profile(&views)?;
        }
        Ok(pump)
    }

    pub fn elsewhere(&self) -> Result<Vec<ElsewhereGroup>, BrowserError> {
        let mut views = self.lock()?;
        Ok(views.elsewhere()?.into_iter().map(Into::into).collect())
    }
}

impl SyncRequest {
    fn parse(
        self,
        account: impl FnOnce() -> Option<sync::Account>,
    ) -> Result<sync::Request, BrowserError> {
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
        let parse_password = |raw: String, prompt: &str| -> Result<Secret, BrowserError> {
            if raw.is_empty() {
                return Err(BrowserError::Input(prompt.into()));
            }
            Ok(Secret::new(raw))
        };
        let parse_non_empty = |raw: String, prompt: &str| -> Result<String, BrowserError> {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(BrowserError::Input(prompt.into()));
            }
            Ok(trimmed.to_owned())
        };
        Ok(match self {
            Self::JoinPairing { text } => {
                let pairing = sync::EmailPairing::parse(&Zeroizing::new(text)).map_err(|_| {
                    BrowserError::Input("Scan a valid Canopy pairing QR code.".into())
                })?;
                sync::Request::JoinPairing(pairing)
            }
            Self::CreateWithCode {
                server,
                code,
                invite,
            } => parse_sync_code(&server, &Zeroizing::new(code))?.create(invite),
            Self::JoinWithCode { server, code } => {
                parse_sync_code(&server, &Zeroizing::new(code))?.join()
            }
            Self::UnlockWithCode { code } => {
                let account = account().ok_or_else(|| {
                    BrowserError::Input("Join sync with your server and code.".into())
                })?;
                parse_sync_code(account.server.as_str(), &Zeroizing::new(code))?
                    .unlock(&account.email)
                    .map_err(|error| BrowserError::Input(error.to_string()))?
            }
            Self::RotateCode {
                current,
                replacement,
            } => {
                let current = Zeroizing::new(current);
                let replacement = Zeroizing::new(replacement);
                let account = account().ok_or_else(|| {
                    BrowserError::Input("Sign in before changing the sync code.".into())
                })?;
                let server = account.server.as_str();
                parse_sync_code(server, &current)?
                    .rotate(&parse_sync_code(server, &replacement)?, &account.email)
                    .map_err(|error| BrowserError::Input(error.to_string()))?
            }
            Self::SignIn {
                server,
                email,
                password,
            } => sync::Request::SignIn {
                server: parse_server(server)?,
                email: parse_email(email)?,
                password: parse_password(password, "Enter a password.")?,
            },
            Self::SignUp {
                server,
                email,
                password,
                invite,
            } => sync::Request::SignUp {
                server: parse_server(server)?,
                email: parse_email(email)?,
                password: parse_password(password, "Enter a password.")?,
                invite: invite
                    .map(|code| code.trim().to_owned())
                    .filter(|code| !code.is_empty()),
            },
            Self::Unlock { password } => sync::Request::Unlock {
                password: parse_password(password, "Enter a password.")?,
            },
            Self::RenameDevice { name } => {
                sync::Request::RenameDevice(parse_non_empty(name, "Enter a device name.")?)
            }
            Self::RemoveDevice { device_id } => {
                let id = device_id
                    .trim()
                    .parse::<sync::DeviceId>()
                    .map_err(|_| BrowserError::Input("Invalid device ID.".into()))?;
                sync::Request::RemoveDevice(id)
            }
            Self::ChangePassword {
                current,
                new_password,
            } => sync::Request::ChangePassword {
                current: parse_password(current, "Enter your current password.")?,
                new: parse_password(new_password, "Enter a new password.")?,
            },
            Self::MakeRecoveryKey { password } => sync::Request::MakeRecoveryKey {
                password: parse_password(password, "Enter your password.")?,
            },
            Self::Recover {
                server,
                email,
                recovery_key,
                new_password,
            } => sync::Request::Recover {
                server: parse_server(server)?,
                email: parse_email(email)?,
                recovery_key: Secret::new(parse_non_empty(recovery_key, "Enter a recovery key.")?),
                new_password: parse_password(new_password, "Enter a new password.")?,
            },
            Self::ResetAccount {
                server,
                email,
                code,
                new_password,
            } => sync::Request::ResetAccount {
                server: parse_server(server)?,
                email: parse_email(email)?,
                code: parse_non_empty(code, "Enter a reset code.")?,
                new_password: parse_password(new_password, "Enter a new password.")?,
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
            email: (!SyncCode::is_login(&email)).then_some(email),
            this_device: this_device.to_string(),
            devices,
            has_recovery_key,
            used_bytes,
            quota_bytes,
        }
    }
}

impl SyncStatus {
    fn resolve_profile(&mut self, views: &views::Views) -> Result<(), BrowserError> {
        if self.account.is_some() {
            return Ok(());
        }
        let error = match &self.state {
            SyncState::NeedsPassword { .. } => None,
            SyncState::Failed { message } => Some(message.clone()),
            _ => return Ok(()),
        };
        if let Some((server, login)) = views.sync_identity()? {
            self.state = SyncState::Reconnect {
                server: server.into(),
                email: (!SyncCode::is_login(&login)).then_some(login),
                error,
            };
        }
        Ok(())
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
            sync::Notice::RecoveryKey(secret) => SyncNotice::RecoveryKey {
                key: secret.expose().to_owned(),
            },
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
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::SignUp {
                server: "https://sync.example.org".into(),
                email: "   ".into(),
                password: "secret".into(),
                invite: None,
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::Unlock {
                password: String::new(),
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(SyncRequest::SignUp {
            server: "http://127.0.0.1:8080".into(),
            email: "alice@example.org".into(),
            password: "correct horse".into(),
            invite: Some("  INVITE-1  ".into()),
        }
        .parse(|| None)
        .is_ok());
        assert!(SyncRequest::Foreground { foreground: true }
            .parse(|| None)
            .is_ok());
        assert!(SyncRequest::Background.parse(|| None).is_ok());
    }

    #[test]
    fn one_time_scan_previews_only_on_a_new_profile_and_redacts_the_join_request() {
        let text = concat!("CANOPY-PAIR-1\nhttps://sync.example.org/group\n", "dGVzdEBleGFtcGxlLm9yZw\n", "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0-P3HksSM");
        let SyncCodePreview::EmailPairing {
            server,
            email,
            text: saved,
        } = preview_code(SyncCodeAction::Scan, text, None).unwrap()
        else {
            panic!("expected email QR")
        };
        assert_eq!(email, "test@example.org");
        assert_eq!(server, "https://sync.example.org/group");
        assert!(preview_code(
            SyncCodeAction::Scan,
            text,
            Some((server.parse().unwrap(), email))
        )
        .is_err());
        let request = SyncRequest::JoinPairing { text: saved };
        assert!(!format!("{request:?}").contains("CANOPY-PAIR"));
        assert!(matches!(
            request.parse(|| None),
            Ok(sync::Request::JoinPairing(_))
        ));
        assert!(SyncRequest::JoinPairing {
            text: text.replace("/group", "/other")
        }
        .parse(|| None)
        .is_err());
    }

    #[test]
    fn scans_preview_the_destination_and_reject_another_profile() {
        let server = SyncServer::parse("https://sync.example.org/group").unwrap();
        let code = SyncCode::generate(server.clone()).unwrap();
        let sync::Request::SignIn {
            server: url, email, ..
        } = code.join()
        else {
            unreachable!()
        };
        let wrong_server = Url::parse("https://sync.example.org/other").unwrap();
        let other_profile = Some((wrong_server, email.clone()));
        let profile = Some((url.clone(), email));
        let SyncCodePreview::Qr { text } =
            preview_code(SyncCodeAction::ShowQr, code.expose(), profile.clone()).unwrap()
        else {
            panic!("expected QR text")
        };
        assert!(preview_code(SyncCodeAction::Scan, &text, other_profile).is_err());
        for identity in [None, profile.clone()] {
            assert!(matches!(
                preview_code(SyncCodeAction::Scan, &text, identity),
                Ok(SyncCodePreview::Pairing { server, code: saved })
                    if server == url.as_str() && saved == code.expose()
            ));
        }
        let other = SyncCode::generate(server).unwrap();
        for action in [SyncCodeAction::ShowQr, SyncCodeAction::Replace] {
            assert!(preview_code(action, other.expose(), profile.clone()).is_err());
        }
        assert!(
            preview_code(SyncCodeAction::Scan, other.pairing_text().expose(), profile).is_err()
        );
        let invalid = format!("https://example.org/{}", code.expose());
        let Err(error) = preview_code(SyncCodeAction::Scan, &invalid, None) else {
            panic!("a URL is not a pairing code")
        };
        assert!(!error.to_string().contains(code.expose()));
    }

    #[test]
    fn rotation_rechecks_the_current_profile_and_redacts_both_codes() {
        let server = SyncServer::parse("https://sync.example.org").unwrap();
        let code = SyncCode::generate(server.clone()).unwrap();
        let sync::Request::SignIn {
            server: url,
            email,
            password,
        } = code.join()
        else {
            unreachable!()
        };
        let SyncCodePreview::Replacement { code: replacement } = preview_code(
            SyncCodeAction::Replace,
            code.expose(),
            Some((url.clone(), email.clone())),
        )
        .unwrap() else {
            panic!("expected replacement")
        };
        let account = sync::Account {
            server: url,
            email,
            this_device: "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse().unwrap(),
            devices: Vec::new(),
            has_recovery_key: false,
            used_bytes: 0,
            quota_bytes: 0,
        };
        let rotate = |next: &str| SyncRequest::RotateCode {
            current: code.expose().to_owned(),
            replacement: next.to_owned(),
        };
        let sync::Request::SignIn {
            password: expected, ..
        } = SyncCode::parse(server.clone(), &replacement)
            .unwrap()
            .join()
        else {
            unreachable!()
        };
        let request = rotate(&replacement);
        let debug = format!("{request:?}");
        assert!(!debug.contains(code.expose()) && !debug.contains(&replacement));
        assert!(matches!(
            request.parse(|| Some(account.clone())),
            Ok(sync::Request::RotateCode { current, new })
                if current.expose() == password.expose() && new.expose() == expected.expose()
        ));
        assert!(rotate(&replacement).parse(|| None).is_err());
        assert!(rotate(code.expose())
            .parse(|| Some(account.clone()))
            .is_err());
        let other = SyncCode::generate(server).unwrap();
        assert!(rotate(other.expose()).parse(|| Some(account)).is_err());
    }

    #[test]
    fn code_setup_joins_and_unlocks_only_the_matching_profile_without_exposing_the_alias() {
        let server = "https://sync.example.org/group".to_string();
        let code = generate_sync_code(server.clone()).unwrap();
        let create = SyncRequest::CreateWithCode {
            server: server.clone(),
            code: code.clone(),
            invite: Some("  invitation  ".into()),
        };
        let join = SyncRequest::JoinWithCode {
            server: server.clone(),
            code: code.clone(),
        };
        let unlock = SyncRequest::UnlockWithCode { code: code.clone() };
        for request in [&create, &join, &unlock] {
            let debug = format!("{request:?}");
            assert!(!debug.contains(&code));
            assert!(!debug.contains("invitation"));
        }
        let sync::Request::SignUp {
            email,
            password,
            invite,
            server: url,
        } = create.parse(|| None).unwrap()
        else {
            panic!("expected registration");
        };
        assert_eq!(invite.as_deref(), Some("invitation"));
        assert_eq!(url.as_str(), server);
        assert!(matches!(
            join.parse(|| None),
            Ok(sync::Request::SignIn { email: login, password: secret, server: target })
                if email == login && password.expose() == secret.expose() && url == target
        ));
        let account = sync::Account {
            server: url,
            email,
            this_device: "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse().unwrap(),
            devices: Vec::new(),
            has_recovery_key: false,
            used_bytes: 0,
            quota_bytes: 0,
        };
        assert!(SyncAccount::from(account.clone()).email.is_none());
        assert!(matches!(
            unlock.parse(|| Some(account.clone())),
            Ok(sync::Request::Unlock { password: secret }) if password.expose() == secret.expose()
        ));
        let other = generate_sync_code(server).unwrap();
        assert!(SyncRequest::UnlockWithCode { code: other }
            .parse(|| Some(account))
            .is_err());
        assert!(SyncRequest::JoinWithCode {
            server: "https://other.example.org".into(),
            code,
        }
        .parse(|| None)
        .is_err());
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
        assert_eq!(acct.email.as_deref(), Some("alice@canopy.test"));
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

    #[test]
    fn sync_request_parses_and_validates_account_lifecycle_requests() {
        let device_ulid = "01ARZ3NDEKTSV4RRFFQ69G5FAW";
        assert!(matches!(
            SyncRequest::RenameDevice { name: "   ".into() }.parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::RenameDevice {
                name: "  Work Phone  ".into(),
            }
            .parse(|| None),
            Ok(sync::Request::RenameDevice(name)) if name == "Work Phone"
        ));

        assert!(matches!(
            SyncRequest::RemoveDevice {
                device_id: "not-a-ulid".into(),
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::RemoveDevice {
                device_id: format!(" {device_ulid} "),
            }
            .parse(|| None),
            Ok(sync::Request::RemoveDevice(id)) if id.to_string() == device_ulid
        ));

        assert!(matches!(
            SyncRequest::ChangePassword {
                current: String::new(),
                new_password: "next".into(),
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::ChangePassword {
                current: "old".into(),
                new_password: String::new(),
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::ChangePassword {
                current: "old-pass".into(),
                new_password: "new-pass".into(),
            }
            .parse(|| None),
            Ok(sync::Request::ChangePassword { current, new })
                if current.expose() == "old-pass" && new.expose() == "new-pass"
        ));

        assert!(matches!(
            SyncRequest::MakeRecoveryKey {
                password: String::new(),
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::MakeRecoveryKey {
                password: "pw".into(),
            }
            .parse(|| None),
            Ok(sync::Request::MakeRecoveryKey { password }) if password.expose() == "pw"
        ));

        assert!(matches!(
            SyncRequest::Recover {
                server: "bad-url".into(),
                email: "alice@example.org".into(),
                recovery_key: "ABCD-EFGH".into(),
                new_password: "next".into(),
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::Recover {
                server: "https://sync.example.org".into(),
                email: "alice@example.org".into(),
                recovery_key: "   ".into(),
                new_password: "next".into(),
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::Recover {
                server: "https://sync.example.org".into(),
                email: "alice@example.org".into(),
                recovery_key: "  ABCD-EFGH  ".into(),
                new_password: String::new(),
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::Recover {
                server: "https://sync.example.org".into(),
                email: " alice@example.org ".into(),
                recovery_key: "  ABCD-EFGH  ".into(),
                new_password: "fresh-password".into(),
            }
            .parse(|| None),
            Ok(sync::Request::Recover {
                server,
                email,
                recovery_key,
                new_password,
            }) if server.as_str() == "https://sync.example.org/"
                && email == "alice@example.org"
                && recovery_key.expose() == "ABCD-EFGH"
                && new_password.expose() == "fresh-password"
        ));

        assert!(matches!(
            SyncRequest::ResetAccount {
                server: "https://sync.example.org".into(),
                email: "alice@example.org".into(),
                code: "   ".into(),
                new_password: "next".into(),
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::ResetAccount {
                server: "https://sync.example.org".into(),
                email: "alice@example.org".into(),
                code: "RESET-42".into(),
                new_password: String::new(),
            }
            .parse(|| None),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            SyncRequest::ResetAccount {
                server: "https://sync.example.org".into(),
                email: "alice@example.org".into(),
                code: "  RESET-42  ".into(),
                new_password: "brand-new".into(),
            }
            .parse(|| None),
            Ok(sync::Request::ResetAccount {
                server,
                email,
                code,
                new_password,
            }) if server.as_str() == "https://sync.example.org/"
                && email == "alice@example.org"
                && code == "RESET-42"
                && new_password.expose() == "brand-new"
        ));
    }

    #[test]
    fn recovery_key_notice_preserves_key_and_redacts_debug_output() {
        let raw_key = "ABCD-EFGH-JKLM-NPQR-STVW-XYZ0-1234-5678";
        let status = sync::Status {
            state: sync::State::UpToDate { at_ms: 1000 },
            account: None,
            notice: Some(sync::Notice::RecoveryKey(Secret::new(raw_key.to_owned()))),
        };
        let converted: SyncStatus = status.into();
        assert_eq!(
            converted.notice,
            Some(SyncNotice::RecoveryKey {
                key: raw_key.to_owned(),
            })
        );
        let debug_notice = format!("{:?}", converted.notice);
        assert!(
            !debug_notice.contains(raw_key),
            "SyncNotice Debug must not leak recovery key: {debug_notice}"
        );
        assert!(debug_notice.contains("[REDACTED]"));

        let recover_req = SyncRequest::Recover {
            server: "https://sync.example.org".into(),
            email: "alice@example.org".into(),
            recovery_key: raw_key.into(),
            new_password: "super-secret-password".into(),
        };
        let debug_req = format!("{recover_req:?}");
        assert!(!debug_req.contains(raw_key));
        assert!(!debug_req.contains("super-secret-password"));
        assert!(debug_req.contains("[REDACTED]"));
    }
}
