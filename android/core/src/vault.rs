use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use canopy::{
    address::{destination, web_url, Destination, WebOrigin},
    atomic_file,
    logins::{
        autofill::{Answer, Autofill, Looked, SaveOffer, Seen, Settled, Step},
        Change, CsvConflictPolicy, CsvImportError, CsvImportOutcome, CsvImportPreview,
        DeletedLogin, Entry, Login, LoginId, Logins, LoginsError, Reply, Source, Summary,
        FIELDS_SCRIPT, VAULT_NAME,
    },
    secret::Secret,
    secrets::{Purpose, SecretError, SecretStore},
};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

const FIELD_LIMIT: usize = 4096;
const MAX_UNDO_TOKENS: usize = 8;
const AUTOFILL_PREF_FILE: &str = "autofill.json";
const AUTOFILL_PREF_VERSION: u64 = 1;

#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum SecretFailure {
    Unavailable(String),
    Failed(String),
}

impl fmt::Display for SecretFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(msg) | Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for SecretFailure {}

impl From<uniffi::UnexpectedUniFFICallbackError> for SecretFailure {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed(error.reason)
    }
}

#[uniffi::export(callback_interface)]
pub trait PlatformSecrets: Send + Sync {
    fn load(&self, name: String) -> Result<Option<Vec<u8>>, SecretFailure>;
    fn save(&self, name: String, blob: Vec<u8>) -> Result<(), SecretFailure>;
    fn clear(&self, name: String) -> Result<(), SecretFailure>;
}

pub struct PlatformSecretSlot {
    secrets: Arc<dyn PlatformSecrets>,
    name: &'static str,
}

impl PlatformSecretSlot {
    pub fn new(secrets: Arc<dyn PlatformSecrets>, purpose: Purpose) -> Self {
        let name = match purpose {
            Purpose::Logins => "logins",
            Purpose::Sync => "sync",
        };
        Self { secrets, name }
    }
}

impl SecretStore for PlatformSecretSlot {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        self.secrets
            .load(self.name.to_owned())
            .map(|opt| opt.map(Zeroizing::new))
            .map_err(map_secret_failure)
    }

    fn save(&self, blob: &[u8]) -> Result<(), SecretError> {
        self.secrets
            .save(self.name.to_owned(), blob.to_vec())
            .map_err(map_secret_failure)
    }

    fn clear(&self) -> Result<(), SecretError> {
        self.secrets
            .clear(self.name.to_owned())
            .map_err(map_secret_failure)
    }
}

fn map_secret_failure(error: SecretFailure) -> SecretError {
    match error {
        SecretFailure::Unavailable(msg) => SecretError::Unavailable(msg),
        SecretFailure::Failed(msg) => SecretError::Failed(msg),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum VaultCsvConflictPolicy {
    Skip,
    Overwrite,
}

impl From<VaultCsvConflictPolicy> for CsvConflictPolicy {
    fn from(value: VaultCsvConflictPolicy) -> Self {
        match value {
            VaultCsvConflictPolicy::Skip => Self::Skip,
            VaultCsvConflictPolicy::Overwrite => Self::Overwrite,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Record)]
pub struct VaultCsvImportPreview {
    pub total_rows: u32,
    pub new_count: u32,
    pub conflict_count: u32,
    pub skipped_invalid: u32,
}

impl From<CsvImportPreview> for VaultCsvImportPreview {
    fn from(value: CsvImportPreview) -> Self {
        Self {
            total_rows: u32::try_from(value.total_rows).unwrap_or(u32::MAX),
            new_count: u32::try_from(value.new_count).unwrap_or(u32::MAX),
            conflict_count: u32::try_from(value.conflict_count).unwrap_or(u32::MAX),
            skipped_invalid: u32::try_from(value.skipped_invalid).unwrap_or(u32::MAX),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Record)]
pub struct VaultCsvImportOutcome {
    pub added: u32,
    pub updated: u32,
    pub skipped_conflicts: u32,
    pub skipped_invalid: u32,
}

impl From<CsvImportOutcome> for VaultCsvImportOutcome {
    fn from(value: CsvImportOutcome) -> Self {
        Self {
            added: u32::try_from(value.added).unwrap_or(u32::MAX),
            updated: u32::try_from(value.updated).unwrap_or(u32::MAX),
            skipped_conflicts: u32::try_from(value.skipped_conflicts).unwrap_or(u32::MAX),
            skipped_invalid: u32::try_from(value.skipped_invalid).unwrap_or(u32::MAX),
        }
    }
}

impl From<CsvImportError> for VaultError {
    fn from(value: CsvImportError) -> Self {
        match value {
            CsvImportError::Vault(err) => err.into(),
            other => Self::InvalidInput(other.to_string()),
        }
    }
}

#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum VaultError {
    KeyringUnavailable(String),
    KeyLost(String),
    InvalidInput(String),
    Duplicate(String),
    NotFound(String),
    Corrupt(String),
    Storage(String),
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeyringUnavailable(msg)
            | Self::KeyLost(msg)
            | Self::InvalidInput(msg)
            | Self::Duplicate(msg)
            | Self::NotFound(msg)
            | Self::Corrupt(msg)
            | Self::Storage(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<LoginsError> for VaultError {
    fn from(error: LoginsError) -> Self {
        let message = error.to_string();
        match error {
            LoginsError::KeyringUnavailable => Self::KeyringUnavailable(message),
            LoginsError::KeyLost => Self::KeyLost(message),
            LoginsError::Corrupt => Self::Corrupt(message),
            LoginsError::Storage => Self::Storage(message),
            LoginsError::Gone => Self::NotFound(message),
            LoginsError::Taken => Self::Duplicate(message),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct VaultLoginEntry {
    pub id: i64,
    pub origin: String,
    pub host: String,
    pub username: String,
    pub imported: bool,
    pub source: String,
    pub last_used: i64,
    pub changed_ms: i64,
}

impl From<Entry> for VaultLoginEntry {
    fn from(entry: Entry) -> Self {
        let host = Url::parse(entry.origin.as_str())
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default();
        let (imported, source) = match entry.source {
            Source::Saved => (false, "canopy".to_owned()),
            Source::Imported { from } => (true, from),
        };
        Self {
            id: entry.id.value(),
            origin: entry.origin.as_str().to_owned(),
            host,
            username: entry.username,
            imported,
            source,
            last_used: entry.last_used,
            changed_ms: entry.changed_ms,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Record)]
pub struct VaultSummary {
    pub accounts: u32,
    pub never_save: u32,
    pub held: u32,
    pub revision: u64,
}

impl From<Summary> for VaultSummary {
    fn from(summary: Summary) -> Self {
        Self {
            accounts: u32::try_from(summary.accounts).unwrap_or(u32::MAX),
            never_save: u32::try_from(summary.never_save).unwrap_or(u32::MAX),
            held: u32::try_from(summary.held).unwrap_or(u32::MAX),
            revision: summary.revision,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct VaultSaveOffer {
    pub id: u64,
    pub site: String,
    pub username: String,
    pub update: bool,
    pub keeper: String,
}

impl From<SaveOffer> for VaultSaveOffer {
    fn from(offer: SaveOffer) -> Self {
        Self {
            id: offer.id,
            site: offer.site,
            username: offer.username,
            update: offer.update,
            keeper: offer.keeper,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum VaultSaveDecision {
    Save,
    NotNow,
    Never,
}

impl From<VaultSaveDecision> for Answer {
    fn from(decision: VaultSaveDecision) -> Self {
        match decision {
            VaultSaveDecision::Save => Self::Save,
            VaultSaveDecision::NotNow => Self::NotNow,
            VaultSaveDecision::Never => Self::Never,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SurfaceLoginState {
    pub surface_id: u64,
    pub offer_id: u64,
    pub usernames: Vec<String>,
    pub locked: Option<String>,
    pub save_offer: Option<VaultSaveOffer>,
}

impl SurfaceLoginState {
    fn empty(surface_id: u64) -> Self {
        Self {
            surface_id,
            offer_id: 0,
            usernames: Vec::new(),
            locked: None,
            save_offer: None,
        }
    }
}

#[derive(Clone, Eq, PartialEq, uniffi::Record)]
pub struct FillPayload {
    pub origin: String,
    pub username: String,
    pub password: String,
}

impl fmt::Debug for FillPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FillPayload")
            .field("origin", &self.origin)
            .field("username", &self.username)
            .field("password", &"..")
            .finish()
    }
}

struct SurfaceSession {
    autofill: Autofill,
    current_origin: Option<WebOrigin>,
    state: SurfaceLoginState,
}

impl SurfaceSession {
    fn new(surface_id: u64) -> Self {
        Self {
            autofill: Autofill::new(VAULT_NAME.to_owned()),
            current_origin: None,
            state: SurfaceLoginState::empty(surface_id),
        }
    }

    fn clear(&mut self) {
        let surface_id = self.state.surface_id;
        self.autofill = Autofill::new(VAULT_NAME.to_owned());
        self.current_origin = None;
        self.state = SurfaceLoginState::empty(surface_id);
    }

    fn apply_direct_steps(&mut self, steps: Vec<Step>) {
        for step in steps {
            match step {
                Step::LookUp { .. } => {}
                Step::Offer { offer, usernames } => {
                    self.state.offer_id = offer;
                    self.state.usernames = usernames;
                }
                Step::Locked(locked) => {
                    self.state.locked = locked;
                }
                Step::AskSave(offer) => {
                    self.state.save_offer = offer.map(VaultSaveOffer::from);
                }
            }
        }
    }

    fn drive(&mut self, logins: &Logins, steps: Vec<Step>, now: Instant) {
        for step in steps {
            match step {
                Step::LookUp { ticket, page } => {
                    let accounts = logins.for_page(&page).map(Reply::Ready).map_err(Into::into);
                    let saves_allowed = WebOrigin::of(&page)
                        .is_some_and(|origin| logins.saves_allowed(&origin).unwrap_or(true));
                    let next = self.autofill.looked(
                        ticket,
                        Looked {
                            accounts,
                            saves_allowed,
                        },
                        logins,
                        now,
                    );
                    self.apply_direct_steps(next);
                }
                other => self.apply_direct_steps(vec![other]),
            }
        }
    }
}

struct VaultSession {
    data_dir: PathBuf,
    autofill_enabled: bool,
    surfaces: HashMap<u64, SurfaceSession>,
    undo: HashMap<u64, DeletedLogin>,
    next_undo: u64,
}

impl VaultSession {
    fn new(data_dir: PathBuf, autofill_enabled: bool) -> Self {
        Self {
            data_dir,
            autofill_enabled,
            surfaces: HashMap::new(),
            undo: HashMap::new(),
            next_undo: 0,
        }
    }
    fn surface_mut(&mut self, surface_id: u64) -> &mut SurfaceSession {
        self.surfaces
            .entry(surface_id)
            .or_insert_with(|| SurfaceSession::new(surface_id))
    }

    fn store_undo(&mut self, deleted: DeletedLogin) -> u64 {
        if self.undo.len() >= MAX_UNDO_TOKENS {
            if let Some(&oldest) = self.undo.keys().min() {
                self.undo.remove(&oldest);
            }
        }
        self.next_undo += 1;
        let token = self.next_undo;
        self.undo.insert(token, deleted);
        token
    }
}

#[derive(uniffi::Object)]
pub struct MobileVault {
    logins: Arc<Logins>,
    session: Mutex<VaultSession>,
}

impl MobileVault {
    pub fn logins_arc(&self) -> Arc<Logins> {
        Arc::clone(&self.logins)
    }

    fn lock_session(&self) -> MutexGuard<'_, VaultSession> {
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn entry_by_id(&self, id: LoginId) -> Result<VaultLoginEntry, VaultError> {
        self.logins
            .entries("")?
            .into_iter()
            .find(|entry| entry.id == id)
            .map(VaultLoginEntry::from)
            .ok_or_else(|| VaultError::NotFound("That saved login is no longer there.".into()))
    }

    fn sweep_at(&self, now: Instant) -> Vec<SurfaceLoginState> {
        let mut session = self.lock_session();
        let mut changed = Vec::new();
        for surface in session.surfaces.values_mut() {
            let steps = surface.autofill.sweep(now);
            if !steps.is_empty() {
                surface.apply_direct_steps(steps);
                changed.push(surface.state.clone());
            }
        }
        changed
    }
}

#[uniffi::export]
impl MobileVault {
    #[uniffi::constructor]
    pub fn open(
        data_dir: String,
        secrets: Box<dyn PlatformSecrets>,
    ) -> Result<Arc<Self>, VaultError> {
        let data_path = PathBuf::from(&data_dir);
        let slot = PlatformSecretSlot::new(Arc::from(secrets), Purpose::Logins);
        let logins = Logins::open_with(&data_path, Box::new(slot))?;
        let autofill_enabled = load_autofill_enabled(&data_path);
        Ok(Arc::new(Self {
            logins: Arc::new(logins),
            session: Mutex::new(VaultSession::new(data_path, autofill_enabled)),
        }))
    }

    pub fn autofill_enabled(&self) -> bool {
        self.lock_session().autofill_enabled
    }

    pub fn set_autofill_enabled(&self, enabled: bool) -> Result<(), VaultError> {
        let mut session = self.lock_session();
        save_autofill_enabled(&session.data_dir, enabled)?;
        session.autofill_enabled = enabled;
        if !enabled {
            for surface in session.surfaces.values_mut() {
                surface.clear();
            }
        }
        Ok(())
    }

    pub fn login_fields_script(&self) -> String {
        FIELDS_SCRIPT.to_owned()
    }

    pub fn entries(&self, query: String) -> Result<Vec<VaultLoginEntry>, VaultError> {
        Ok(self
            .logins
            .entries(&query)?
            .into_iter()
            .map(VaultLoginEntry::from)
            .collect())
    }

    pub fn reveal_password(&self, id: i64) -> Result<String, VaultError> {
        let secret = self.logins.secret(LoginId::new(id))?;
        Ok(secret.expose().to_owned())
    }

    pub fn add(
        &self,
        origin: String,
        username: String,
        mut password: String,
    ) -> Result<VaultLoginEntry, VaultError> {
        let origin = parse_origin_input(&origin)?;
        if password.is_empty() {
            password.zeroize();
            return Err(VaultError::InvalidInput("Password cannot be empty.".into()));
        }
        let id = self.logins.add(Login {
            origin,
            username,
            password: Secret::new(password),
            last_used: now_ms(),
        })?;
        self.entry_by_id(id)
    }

    pub fn update(
        &self,
        id: i64,
        origin: String,
        username: String,
        password: Option<String>,
    ) -> Result<VaultLoginEntry, VaultError> {
        let origin = parse_origin_input(&origin)?;
        let secret = match password {
            Some(mut raw) => {
                if raw.is_empty() {
                    raw.zeroize();
                    return Err(VaultError::InvalidInput("Password cannot be empty.".into()));
                }
                Some(Secret::new(raw))
            }
            None => None,
        };
        let login_id = LoginId::new(id);
        self.logins.change(
            login_id,
            Change {
                origin: Some(origin),
                username: Some(username),
                password: secret,
            },
        )?;
        self.entry_by_id(login_id)
    }

    pub fn delete(&self, id: i64) -> Result<u64, VaultError> {
        let deleted = self.logins.delete(LoginId::new(id))?;
        let mut session = self.lock_session();
        Ok(session.store_undo(deleted))
    }

    pub fn restore(&self, undo_token: u64) -> Result<VaultLoginEntry, VaultError> {
        let deleted = {
            let mut session = self.lock_session();
            session.undo.remove(&undo_token)
        }
        .ok_or_else(|| {
            VaultError::NotFound("That deleted login can no longer be restored.".into())
        })?;
        let id = self.logins.restore(deleted)?;
        self.entry_by_id(id)
    }

    pub fn never_saves(&self) -> Result<Vec<String>, VaultError> {
        Ok(self
            .logins
            .never_saves()?
            .into_iter()
            .map(|origin| origin.as_str().to_owned())
            .collect())
    }

    pub fn never_save(&self, origin: String) -> Result<(), VaultError> {
        let origin = parse_origin_input(&origin)?;
        self.logins.never_save(&origin)?;
        Ok(())
    }

    pub fn allow_save(&self, origin: String) -> Result<(), VaultError> {
        let origin = parse_origin_input(&origin)?;
        self.logins.allow_save(&origin)?;
        Ok(())
    }

    pub fn summary(&self) -> Result<VaultSummary, VaultError> {
        Ok(self.logins.summary()?.into())
    }

    pub fn export_csv_fd(&self, fd: i32) -> Result<u32, VaultError> {
        if fd < 0 {
            return Err(VaultError::InvalidInput("Invalid file descriptor.".into()));
        }
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::fd::FromRawFd;

            let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
            let count = self.logins.export_csv(&mut file)?;
            file.flush().map_err(|_| {
                VaultError::Storage("Could not finish writing the CSV export.".into())
            })?;
            let _ = file.sync_all();
            Ok(u32::try_from(count).unwrap_or(u32::MAX))
        }
        #[cfg(not(unix))]
        {
            let _ = fd;
            Err(VaultError::Storage(
                "File descriptor CSV export is only supported on Unix platforms.".into(),
            ))
        }
    }

    pub fn preview_csv_import(
        &self,
        mut csv_bytes: Vec<u8>,
    ) -> Result<VaultCsvImportPreview, VaultError> {
        let result = self
            .logins
            .preview_csv_import(&csv_bytes)
            .map(VaultCsvImportPreview::from)
            .map_err(VaultError::from);
        csv_bytes.zeroize();
        result
    }

    pub fn import_csv(
        &self,
        mut csv_bytes: Vec<u8>,
        policy: VaultCsvConflictPolicy,
    ) -> Result<VaultCsvImportOutcome, VaultError> {
        let result = self
            .logins
            .import_csv(&csv_bytes, policy.into())
            .map(VaultCsvImportOutcome::from)
            .map_err(VaultError::from);
        csv_bytes.zeroize();
        result
    }

    pub fn on_new_document(&self, surface_id: u64) -> SurfaceLoginState {
        let now = Instant::now();
        let mut session = self.lock_session();
        let Some(surface) = session.surfaces.get_mut(&surface_id) else {
            return SurfaceLoginState::empty(surface_id);
        };
        surface.current_origin = None;
        let steps = surface.autofill.seen(Seen::NewDocument, now);
        surface.apply_direct_steps(steps);
        surface.state.clone()
    }

    pub fn on_fields(
        &self,
        surface_id: u64,
        committed_url: String,
        username: bool,
        password: bool,
        asks_password: bool,
    ) -> SurfaceLoginState {
        let now = Instant::now();
        let mut session = self.lock_session();
        if !session.autofill_enabled {
            return SurfaceLoginState::empty(surface_id);
        }
        let surface = session.surface_mut(surface_id);
        let parsed = Url::parse(&committed_url)
            .ok()
            .and_then(|url| WebOrigin::of(&url).map(|origin| (url, origin)));
        let Some((page, origin)) = parsed else {
            surface.current_origin = None;
            let steps = surface.autofill.seen(Seen::NewDocument, now);
            surface.apply_direct_steps(steps);
            return surface.state.clone();
        };
        surface.current_origin = Some(origin);
        let steps = surface.autofill.seen(
            Seen::Fields {
                page,
                username,
                password,
                asks: asks_password,
            },
            now,
        );
        surface.drive(&self.logins, steps, now);
        surface.state.clone()
    }

    pub fn on_sent(
        &self,
        surface_id: u64,
        committed_url: String,
        origin: String,
        username: String,
        mut password: String,
    ) {
        let now = Instant::now();
        let mut session = self.lock_session();
        if !session.autofill_enabled {
            password.zeroize();
            return;
        }
        let valid =
            !password.is_empty() && password.len() <= FIELD_LIMIT && username.len() <= FIELD_LIMIT;
        let committed_origin = valid
            .then(|| Url::parse(&committed_url).ok())
            .flatten()
            .and_then(|url| WebOrigin::of(&url))
            .filter(|committed| committed.as_str() == origin);
        let Some(committed_origin) = committed_origin else {
            password.zeroize();
            return;
        };
        let login = Login {
            origin: committed_origin,
            username,
            password: Secret::new(password),
            last_used: now_ms(),
        };
        let surface = session.surface_mut(surface_id);
        let steps = surface.autofill.seen(Seen::Sent(login), now);
        surface.apply_direct_steps(steps);
    }

    pub fn on_popup_script_close(&self, surface_id: u64) -> Option<VaultSaveOffer> {
        let now = Instant::now();
        let mut session = self.lock_session();
        if !session.autofill_enabled {
            return None;
        }
        let surface = session.surfaces.get_mut(&surface_id)?;
        surface.current_origin = None;
        let steps = surface.autofill.seen(Seen::ScriptClosed, now);
        surface.drive(&self.logins, steps, now);
        surface.state.save_offer.clone()
    }

    pub fn pick_login(
        &self,
        surface_id: u64,
        offer_id: u64,
        index: u32,
    ) -> Result<FillPayload, VaultError> {
        let saved = {
            let session = self.lock_session();
            let surface = session.surfaces.get(&surface_id).ok_or_else(|| {
                VaultError::NotFound("That login offer is no longer active.".into())
            })?;
            let saved = surface
                .autofill
                .pick(offer_id, index as usize)
                .ok_or_else(|| {
                    VaultError::NotFound("That login offer is no longer active.".into())
                })?;
            if surface.current_origin.as_ref() != Some(&saved.origin) {
                return Err(VaultError::InvalidInput(
                    "The page origin changed before the login could be filled.".into(),
                ));
            }
            saved
        };
        let password = self.logins.password(&saved)?;
        self.logins.touch_used(saved.id, now_ms())?;
        Ok(FillPayload {
            origin: saved.origin.as_str().to_owned(),
            username: saved.username,
            password: password.expose().to_owned(),
        })
    }

    pub fn answer_save(
        &self,
        surface_id: u64,
        offer_id: u64,
        decision: VaultSaveDecision,
    ) -> Result<SurfaceLoginState, VaultError> {
        let (settled, state) = {
            let mut session = self.lock_session();
            let Some(surface) = session.surfaces.get_mut(&surface_id) else {
                return Ok(SurfaceLoginState::empty(surface_id));
            };
            let (settled, steps) = surface.autofill.answer(offer_id, decision.into());
            surface.apply_direct_steps(steps);
            (settled, surface.state.clone())
        };
        match settled {
            Settled::Save(login) => {
                self.logins.keep(login)?;
            }
            Settled::Never(origin) => {
                self.logins.never_save(&origin)?;
            }
            Settled::Nothing => {}
        }
        Ok(state)
    }

    pub fn sweep(&self) -> Vec<SurfaceLoginState> {
        self.sweep_at(Instant::now())
    }

    pub fn refresh_surfaces(&self) -> Vec<SurfaceLoginState> {
        let now = Instant::now();
        let mut session = self.lock_session();
        if !session.autofill_enabled {
            return session
                .surfaces
                .keys()
                .map(|&surface_id| SurfaceLoginState::empty(surface_id))
                .collect();
        }
        let mut changed = Vec::new();
        for surface in session.surfaces.values_mut() {
            let steps = surface.autofill.refresh();
            if !steps.is_empty() {
                surface.drive(&self.logins, steps, now);
                changed.push(surface.state.clone());
            }
        }
        changed
    }

    pub fn drop_surface(&self, surface_id: u64) {
        let mut session = self.lock_session();
        session.surfaces.remove(&surface_id);
    }
}

fn parse_origin_input(raw: &str) -> Result<WebOrigin, VaultError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(VaultError::InvalidInput(
            "Site address cannot be empty.".into(),
        ));
    }
    let url = if trimmed.contains("://") {
        web_url(trimmed).map_err(|err| VaultError::InvalidInput(err.to_string()))?
    } else {
        match destination(trimmed).map_err(|err| VaultError::InvalidInput(err.to_string()))? {
            Destination::Address(url) => url,
            Destination::Search(_) => {
                return Err(VaultError::InvalidInput(
                    "Enter a web address such as example.com or https://example.com.".into(),
                ));
            }
        }
    };
    WebOrigin::of(&url).ok_or_else(|| {
        VaultError::InvalidInput("Only HTTP and HTTPS origins are supported.".into())
    })
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

fn load_autofill_enabled(data_dir: &Path) -> bool {
    std::fs::read_to_string(data_dir.join(AUTOFILL_PREF_FILE))
        .ok()
        .and_then(|raw| parse_autofill_pref(&raw))
        .unwrap_or(true)
}

fn save_autofill_enabled(data_dir: &Path, enabled: bool) -> Result<(), VaultError> {
    std::fs::create_dir_all(data_dir)
        .map_err(|_| VaultError::Storage("Could not save autofill preference.".into()))?;
    let payload = format!("{{\"version\":{AUTOFILL_PREF_VERSION},\"enabled\":{enabled}}}");
    atomic_file::write(&data_dir.join(AUTOFILL_PREF_FILE), payload.as_bytes())
        .map_err(|_| VaultError::Storage("Could not save autofill preference.".into()))
}

fn parse_autofill_pref(raw: &str) -> Option<bool> {
    let mut rest = raw.trim();
    rest = rest.strip_prefix('{')?.trim_start();
    let mut version: Option<u64> = None;
    let mut enabled: Option<bool> = None;

    if rest.starts_with('}') {
        return None;
    }

    loop {
        rest = rest.strip_prefix('"')?;
        let key_end = rest.find('"')?;
        let key = &rest[..key_end];
        rest = rest[key_end + 1..]
            .trim_start()
            .strip_prefix(':')?
            .trim_start();

        let next = match key {
            "version" => {
                let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
                if digits == 0 {
                    return None;
                }
                version = rest[..digits].parse::<u64>().ok();
                version?;
                &rest[digits..]
            }
            "enabled" => {
                if let Some(after) = rest.strip_prefix("true") {
                    enabled = Some(true);
                    after
                } else if let Some(after) = rest.strip_prefix("false") {
                    enabled = Some(false);
                    after
                } else {
                    return None;
                }
            }
            _ => return None,
        };

        rest = next.trim_start();
        if let Some(after) = rest.strip_prefix(',') {
            rest = after.trim_start();
        } else if let Some(after) = rest.strip_prefix('}') {
            if !after.trim().is_empty() {
                return None;
            }
            break;
        } else {
            return None;
        }
    }

    if version != Some(AUTOFILL_PREF_VERSION) {
        return None;
    }
    enabled
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Seek, SeekFrom};
    use std::time::Duration;

    struct MemorySecrets {
        slots: Mutex<HashMap<String, Vec<u8>>>,
        load_error: Mutex<Option<SecretFailure>>,
    }

    impl MemorySecrets {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                slots: Mutex::new(HashMap::new()),
                load_error: Mutex::new(None),
            })
        }

        fn set_load_error(&self, error: Option<SecretFailure>) {
            *self.load_error.lock().unwrap() = error;
        }

        fn clear_slot_raw(&self, name: &str) {
            self.slots.lock().unwrap().remove(name);
        }

        fn overwrite_slot_raw(&self, name: &str, bytes: Vec<u8>) {
            self.slots.lock().unwrap().insert(name.to_owned(), bytes);
        }
    }

    struct SharedSecrets(Arc<MemorySecrets>);

    impl PlatformSecrets for SharedSecrets {
        fn load(&self, name: String) -> Result<Option<Vec<u8>>, SecretFailure> {
            if let Some(err) = self.0.load_error.lock().unwrap().as_ref() {
                return Err(match err {
                    SecretFailure::Unavailable(msg) => SecretFailure::Unavailable(msg.clone()),
                    SecretFailure::Failed(msg) => SecretFailure::Failed(msg.clone()),
                });
            }
            Ok(self.0.slots.lock().unwrap().get(&name).cloned())
        }

        fn save(&self, name: String, blob: Vec<u8>) -> Result<(), SecretFailure> {
            self.0.slots.lock().unwrap().insert(name, blob);
            Ok(())
        }

        fn clear(&self, name: String) -> Result<(), SecretFailure> {
            self.0.slots.lock().unwrap().remove(&name);
            Ok(())
        }
    }

    fn open_vault(dir: &Path, secrets: &Arc<MemorySecrets>) -> Arc<MobileVault> {
        MobileVault::open(
            dir.to_string_lossy().into_owned(),
            Box::new(SharedSecrets(Arc::clone(secrets))),
        )
        .unwrap()
    }

    #[test]
    fn crud_undo_never_save_and_summary() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = MemorySecrets::new();
        let vault = open_vault(dir.path(), &secrets);

        assert!(vault.login_fields_script().contains("canopyLoginBridge"));
        assert_eq!(vault.summary().unwrap().accounts, 0);

        let added = vault
            .add(
                "https://Example.COM:443/sign-in".into(),
                "alice".into(),
                "pass-1".into(),
            )
            .unwrap();
        assert_eq!(added.origin, "https://example.com");
        assert_eq!(added.host, "example.com");
        assert_eq!(added.username, "alice");
        assert!(!added.imported);
        assert_eq!(added.source, "canopy");
        assert_eq!(vault.reveal_password(added.id).unwrap(), "pass-1");

        let dup = vault.add("example.com".into(), "alice".into(), "other".into());
        assert!(matches!(dup, Err(VaultError::Duplicate(_))));

        let bad_origin = vault.add("javascript:alert(1)".into(), "a".into(), "p".into());
        assert!(matches!(bad_origin, Err(VaultError::InvalidInput(_))));

        let empty_pw = vault.add("https://example.com".into(), "bob".into(), "".into());
        assert!(matches!(empty_pw, Err(VaultError::InvalidInput(_))));

        let updated = vault
            .update(
                added.id,
                "https://login.example.com/auth".into(),
                "alice@example.com".into(),
                Some("pass-2".into()),
            )
            .unwrap();
        assert_eq!(updated.origin, "https://login.example.com");
        assert_eq!(updated.username, "alice@example.com");
        assert_eq!(vault.reveal_password(updated.id).unwrap(), "pass-2");

        let kept_pw = vault
            .update(
                updated.id,
                "https://login.example.com".into(),
                "alice2@example.com".into(),
                None,
            )
            .unwrap();
        assert_eq!(kept_pw.username, "alice2@example.com");
        assert_eq!(vault.reveal_password(kept_pw.id).unwrap(), "pass-2");

        assert_eq!(vault.entries("alice2".into()).unwrap().len(), 1);
        assert_eq!(vault.entries("nobody".into()).unwrap().len(), 0);

        let token = vault.delete(kept_pw.id).unwrap();
        assert!(vault.entries("".into()).unwrap().is_empty());
        assert!(matches!(
            vault.reveal_password(kept_pw.id),
            Err(VaultError::NotFound(_))
        ));

        let restored = vault.restore(token).unwrap();
        assert_eq!(restored.username, "alice2@example.com");
        assert_eq!(vault.reveal_password(restored.id).unwrap(), "pass-2");
        assert!(matches!(vault.restore(token), Err(VaultError::NotFound(_))));

        vault
            .never_save("https://private.example.org/login".into())
            .unwrap();
        assert_eq!(
            vault.never_saves().unwrap(),
            vec!["https://private.example.org".to_owned()]
        );
        let summary = vault.summary().unwrap();
        assert_eq!(summary.accounts, 1);
        assert_eq!(summary.never_save, 1);
        assert!(summary.revision > 0);

        vault
            .allow_save("https://private.example.org".into())
            .unwrap();
        assert!(vault.never_saves().unwrap().is_empty());
        assert_eq!(vault.logins_arc().entries("").unwrap().len(), 1);
    }

    #[test]
    fn autofill_lifecycle_and_save_decisions() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = MemorySecrets::new();
        let vault = open_vault(dir.path(), &secrets);

        vault
            .add(
                "https://app.example.test".into(),
                "alice".into(),
                "s3cr3t".into(),
            )
            .unwrap();

        let state = vault.on_fields(1, "https://app.example.test/login".into(), true, true, true);
        assert_eq!(state.surface_id, 1);
        assert_eq!(state.usernames, vec!["alice".to_owned()]);
        assert!(state.offer_id > 0);
        assert!(state.save_offer.is_none());

        let fill = vault.pick_login(1, state.offer_id, 0).unwrap();
        assert_eq!(fill.origin, "https://app.example.test");
        assert_eq!(fill.username, "alice");
        assert_eq!(fill.password, "s3cr3t");
        assert!(!format!("{fill:?}").contains("s3cr3t"));

        assert!(matches!(
            vault.pick_login(1, state.offer_id + 1, 0),
            Err(VaultError::NotFound(_))
        ));

        let cleared = vault.on_new_document(1);
        assert!(cleared.usernames.is_empty());
        assert!(matches!(
            vault.pick_login(1, state.offer_id, 0),
            Err(VaultError::NotFound(_))
        ));

        vault.on_sent(
            1,
            "https://other.example.test/login".into(),
            "https://evil.example.test".into(),
            "mallory".into(),
            "nope".into(),
        );
        let after_mismatch = vault.on_fields(
            1,
            "https://other.example.test/home".into(),
            false,
            false,
            false,
        );
        assert!(after_mismatch.save_offer.is_none());

        vault.on_sent(
            1,
            "https://new.example.test/login".into(),
            "https://new.example.test".into(),
            "bob".into(),
            "bob-pass".into(),
        );
        vault.on_new_document(1);
        let offered = vault.on_fields(
            1,
            "https://new.example.test/welcome".into(),
            false,
            false,
            false,
        );
        let save = offered.save_offer.expect("new login should be offered");
        assert_eq!(save.site, "new.example.test");
        assert_eq!(save.username, "bob");
        assert!(!save.update);

        let answered = vault
            .answer_save(1, save.id, VaultSaveDecision::Save)
            .unwrap();
        assert!(answered.save_offer.is_none());
        let saved_bob = vault
            .entries("bob".into())
            .unwrap()
            .into_iter()
            .find(|e| e.origin == "https://new.example.test")
            .unwrap();
        assert_eq!(vault.reveal_password(saved_bob.id).unwrap(), "bob-pass");

        vault.on_sent(
            1,
            "https://never.example.test/login".into(),
            "https://never.example.test".into(),
            "carol".into(),
            "carol-pass".into(),
        );
        let offered_never = vault.on_fields(
            1,
            "https://never.example.test/ok".into(),
            false,
            false,
            false,
        );
        let never_offer = offered_never.save_offer.unwrap();
        vault
            .answer_save(1, never_offer.id, VaultSaveDecision::Never)
            .unwrap();
        assert_eq!(
            vault.never_saves().unwrap(),
            vec!["https://never.example.test".to_owned()]
        );

        vault.on_sent(
            1,
            "https://never.example.test/login".into(),
            "https://never.example.test".into(),
            "carol".into(),
            "carol-pass-2".into(),
        );
        let suppressed = vault.on_fields(
            1,
            "https://never.example.test/ok".into(),
            false,
            false,
            false,
        );
        assert!(suppressed.save_offer.is_none());

        vault.on_sent(
            1,
            "https://skip.example.test/login".into(),
            "https://skip.example.test".into(),
            "dave".into(),
            "dave-pass".into(),
        );
        let offered_skip = vault.on_fields(
            1,
            "https://skip.example.test/ok".into(),
            false,
            false,
            false,
        );
        let skip_offer = offered_skip.save_offer.unwrap();
        let dismissed = vault
            .answer_save(1, skip_offer.id, VaultSaveDecision::NotNow)
            .unwrap();
        assert!(dismissed.save_offer.is_none());
        assert!(vault.entries("dave".into()).unwrap().is_empty());

        vault.on_sent(
            1,
            "https://expire.example.test/login".into(),
            "https://expire.example.test".into(),
            "erin".into(),
            "erin-pass".into(),
        );
        let offered_expire = vault.on_fields(
            1,
            "https://expire.example.test/ok".into(),
            false,
            false,
            false,
        );
        assert!(offered_expire.save_offer.is_some());
        assert!(vault.sweep().is_empty());
        let expired = vault.sweep_at(Instant::now() + Duration::from_secs(301));
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].surface_id, 1);
        assert!(expired[0].save_offer.is_none());
    }

    #[test]
    fn popup_script_close_offers_save_without_auto_saving() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = MemorySecrets::new();
        let vault = open_vault(dir.path(), &secrets);

        vault.on_sent(
            42,
            "https://sso.example.test/authorize".into(),
            "https://sso.example.test".into(),
            "sso-user".into(),
            "sso-pass".into(),
        );
        let offer = vault
            .on_popup_script_close(42)
            .expect("popup script-close should yield save offer");
        assert_eq!(offer.site, "sso.example.test");
        assert_eq!(offer.username, "sso-user");
        assert!(!offer.update);
        assert!(vault.entries("sso-user".into()).unwrap().is_empty());

        vault
            .answer_save(42, offer.id, VaultSaveDecision::Save)
            .unwrap();
        assert_eq!(vault.entries("sso-user".into()).unwrap().len(), 1);

        vault.drop_surface(42);
        assert!(vault.on_popup_script_close(42).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn export_csv_fd_streams_to_owned_fd_and_closes_once() {
        use std::os::fd::IntoRawFd;

        let dir = tempfile::tempdir().unwrap();
        let secrets = MemorySecrets::new();
        let vault = open_vault(dir.path(), &secrets);

        vault
            .add(
                "https://alpha.example.test".into(),
                "alice".into(),
                "p,a\"ss".into(),
            )
            .unwrap();
        vault
            .add(
                "https://beta.example.test".into(),
                "bob".into(),
                "plain".into(),
            )
            .unwrap();

        let export_path = dir.path().join("export.csv");
        let file = std::fs::File::create(&export_path).unwrap();
        let raw_fd = file.into_raw_fd();
        let count = vault.export_csv_fd(raw_fd).unwrap();
        assert_eq!(count, 2);

        let mut exported = String::new();
        let mut read_back = std::fs::File::open(&export_path).unwrap();
        read_back.seek(SeekFrom::Start(0)).unwrap();
        read_back.read_to_string(&mut exported).unwrap();
        assert!(exported.starts_with("name,url,username,password,note\r\n"));
        assert!(exported
            .contains("alpha.example.test,https://alpha.example.test,alice,\"p,a\"\"ss\",\r\n"));
        assert!(exported.contains("beta.example.test,https://beta.example.test,bob,plain,\r\n"));

        assert!(matches!(
            vault.export_csv_fd(-1),
            Err(VaultError::InvalidInput(_))
        ));
    }

    #[test]
    fn csv_import_preview_and_conflict_policies_work_through_mobile_vault() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = MemorySecrets::new();
        let vault = open_vault(dir.path(), &secrets);
        vault
            .add(
                "https://alpha.example.test".into(),
                "alice".into(),
                "old-pass".into(),
            )
            .unwrap();

        let csv = concat!(
            "name,url,username,password,note\r\n",
            "Alpha,https://alpha.example.test/login,alice,new-pass,\r\n",
            "Beta,https://beta.example.test,bob,\"p,a\"\"ss\",\r\n",
        )
        .as_bytes()
        .to_vec();

        let preview = vault.preview_csv_import(csv.clone()).unwrap();
        assert_eq!(preview.total_rows, 2);
        assert_eq!(preview.new_count, 1);
        assert_eq!(preview.conflict_count, 1);

        let skipped = vault
            .import_csv(csv.clone(), VaultCsvConflictPolicy::Skip)
            .unwrap();
        assert_eq!(skipped.added, 1);
        assert_eq!(skipped.updated, 0);
        assert_eq!(skipped.skipped_conflicts, 1);

        let overwritten = vault
            .import_csv(csv, VaultCsvConflictPolicy::Overwrite)
            .unwrap();
        assert_eq!(overwritten.added, 0);
        assert_eq!(overwritten.updated, 2);
        let alpha = vault
            .entries("alice".into())
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        assert_eq!(vault.reveal_password(alpha.id).unwrap(), "new-pass");
    }

    #[test]
    fn platform_secrets_errors_and_key_lost_never_mint_over_existing_vault() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = MemorySecrets::new();

        {
            let vault = open_vault(dir.path(), &secrets);
            vault
                .add(
                    "https://bank.example.test".into(),
                    "alice".into(),
                    "gold".into(),
                )
                .unwrap();
        }

        secrets.set_load_error(Some(SecretFailure::Unavailable("device locked".into())));
        {
            let vault = open_vault(dir.path(), &secrets);
            let entries = vault.entries("".into()).unwrap();
            assert_eq!(entries.len(), 1);
            assert!(matches!(
                vault.reveal_password(entries[0].id),
                Err(VaultError::KeyringUnavailable(_))
            ));
        }

        secrets.set_load_error(Some(SecretFailure::Failed("tag mismatch".into())));
        {
            let vault = open_vault(dir.path(), &secrets);
            let entries = vault.entries("".into()).unwrap();
            assert!(matches!(
                vault.reveal_password(entries[0].id),
                Err(VaultError::Storage(_))
            ));
        }

        secrets.set_load_error(None);
        let original_key = secrets
            .slots
            .lock()
            .unwrap()
            .get("logins")
            .cloned()
            .unwrap();
        secrets.clear_slot_raw("logins");
        {
            let vault = open_vault(dir.path(), &secrets);
            let entries = vault.entries("".into()).unwrap();
            assert!(matches!(
                vault.reveal_password(entries[0].id),
                Err(VaultError::KeyLost(_))
            ));
            assert!(secrets.slots.lock().unwrap().get("logins").is_none());
        }

        secrets.overwrite_slot_raw("logins", vec![0xAA; 32]);
        {
            let vault = open_vault(dir.path(), &secrets);
            let entries = vault.entries("".into()).unwrap();
            assert!(matches!(
                vault.reveal_password(entries[0].id),
                Err(VaultError::KeyLost(_))
            ));
        }

        secrets.overwrite_slot_raw("logins", original_key);
        let vault = open_vault(dir.path(), &secrets);
        let entries = vault.entries("".into()).unwrap();
        assert_eq!(vault.reveal_password(entries[0].id).unwrap(), "gold");
    }

    #[test]
    fn refresh_surfaces_recomputes_offers_after_vault_changes() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = MemorySecrets::new();
        let vault = open_vault(dir.path(), &secrets);

        let initial = vault.on_fields(
            7,
            "https://sync.example.test/login".into(),
            true,
            true,
            true,
        );
        assert!(initial.usernames.is_empty());

        let added = vault
            .add(
                "https://sync.example.test".into(),
                "synced-user".into(),
                "synced-secret".into(),
            )
            .unwrap();

        let refreshed = vault.refresh_surfaces();
        assert_eq!(refreshed.len(), 1);
        assert_eq!(refreshed[0].surface_id, 7);
        assert_eq!(refreshed[0].usernames, vec!["synced-user".to_owned()]);
        let filled = vault.pick_login(7, refreshed[0].offer_id, 0).unwrap();
        assert_eq!(filled.username, "synced-user");
        assert_eq!(filled.password, "synced-secret");

        vault.delete(added.id).unwrap();
        let cleared = vault.refresh_surfaces();
        assert_eq!(cleared.len(), 1);
        assert_eq!(cleared[0].surface_id, 7);
        assert!(cleared[0].usernames.is_empty());
    }

    #[test]
    fn autofill_preference_persists_and_falls_back_on_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = MemorySecrets::new();

        {
            let vault = open_vault(dir.path(), &secrets);
            assert!(vault.autofill_enabled());
            vault.set_autofill_enabled(false).unwrap();
            assert!(!vault.autofill_enabled());
        }

        let raw = std::fs::read_to_string(dir.path().join(AUTOFILL_PREF_FILE)).unwrap();
        assert_eq!(raw, r#"{"version":1,"enabled":false}"#);

        {
            let reopened = open_vault(dir.path(), &secrets);
            assert!(!reopened.autofill_enabled());
            reopened.set_autofill_enabled(true).unwrap();
            assert!(reopened.autofill_enabled());
        }

        {
            let reopened = open_vault(dir.path(), &secrets);
            assert!(reopened.autofill_enabled());
        }

        std::fs::write(dir.path().join(AUTOFILL_PREF_FILE), b"{not valid json").unwrap();
        let corrupt = open_vault(dir.path(), &secrets);
        assert!(corrupt.autofill_enabled());

        std::fs::write(
            dir.path().join(AUTOFILL_PREF_FILE),
            br#"{"version":99,"enabled":false}"#,
        )
        .unwrap();
        let wrong_version = open_vault(dir.path(), &secrets);
        assert!(wrong_version.autofill_enabled());
    }

    #[test]
    fn disabling_autofill_suppresses_prompts_and_preserves_vault_crud() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = MemorySecrets::new();
        let vault = open_vault(dir.path(), &secrets);

        let existing = vault
            .add(
                "https://app.example.test".into(),
                "alice".into(),
                "s3cr3t".into(),
            )
            .unwrap();

        let offered = vault.on_fields(1, "https://app.example.test/login".into(), true, true, true);
        assert_eq!(offered.usernames, vec!["alice".to_owned()]);
        assert!(offered.offer_id > 0);

        vault.on_sent(
            2,
            "https://sso.example.test/auth".into(),
            "https://sso.example.test".into(),
            "sso-user".into(),
            "sso-pass".into(),
        );

        vault.set_autofill_enabled(false).unwrap();

        assert!(matches!(
            vault.pick_login(1, offered.offer_id, 0),
            Err(VaultError::NotFound(_))
        ));
        assert!(vault.on_popup_script_close(2).is_none());

        let suppressed_fields =
            vault.on_fields(1, "https://app.example.test/login".into(), true, true, true);
        assert_eq!(suppressed_fields, SurfaceLoginState::empty(1));

        vault.on_sent(
            3,
            "https://new.example.test/login".into(),
            "https://new.example.test".into(),
            "bob".into(),
            "bob-pass".into(),
        );
        let after_sent = vault.on_fields(
            3,
            "https://new.example.test/home".into(),
            false,
            false,
            false,
        );
        assert!(after_sent.save_offer.is_none());
        assert!(vault.on_popup_script_close(3).is_none());

        let refreshed = vault.refresh_surfaces();
        assert!(refreshed
            .iter()
            .all(|s| s.usernames.is_empty() && s.save_offer.is_none() && s.locked.is_none()));

        assert_eq!(vault.reveal_password(existing.id).unwrap(), "s3cr3t");
        let created = vault
            .add(
                "https://manual.example.test".into(),
                "carol".into(),
                "carol-pw".into(),
            )
            .unwrap();
        assert_eq!(vault.entries("".into()).unwrap().len(), 2);
        let undo_token = vault.delete(created.id).unwrap();
        vault.restore(undo_token).unwrap();

        vault.set_autofill_enabled(true).unwrap();
        let resumed = vault.on_fields(1, "https://app.example.test/login".into(), true, true, true);
        assert_eq!(resumed.usernames, vec!["alice".to_owned()]);
        assert!(resumed.offer_id > 0);
    }
}
