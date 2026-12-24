use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, StatusCode};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use canopy_sync_wire::{
    AccountView, CredentialChange, DeviceMetaPut, HealthView, KdfInfo, PairingTicket,
    PasswordChange, Prelogin, Rebind, Rebound, RecoveryBegin, RecoveryBegun, RecoveryReset,
    RecoverySet, RedeemPairing, Reset, ResetBegin, ResetBegun, ResetRequest, Session, SignIn,
    SignUp, SignedUp, StartPairing, StreamsPage, ERROR_CODE_INVALID_CREDENTIALS, HEADER_COVERS,
    HEADER_DIGEST, HEADER_EPOCH,
};
use serde::Deserialize;
use tokio::sync::{watch, Semaphore};
use tokio::time::Instant;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::trace::TraceLayer;

use crate::config::Config;
use crate::crypto::{hash_auth_secret, make_dummy_hash, sha256, verify_auth_secret, ServerSecret};
use crate::domain::{
    parse_bool_flag, parse_covers, parse_since, AccountId, AssetRequest, AuthContext, AuthSecret,
    DeviceId, DeviceMetaBytes, DigestBytes, Email, ItemKind, ResetTokenPurpose, ValidatedKdf,
    WrappedKeyBytes,
};
use crate::error::ApiError;
use crate::rate_limit::{LimitBucket, RateLimiter};
use crate::store::{
    CreateAccountInput, PutOutcome, Store, StreamsPageLimits, STREAMS_PAGE_BUDGET_BYTES,
    STREAMS_PAGE_DEVICE_LIMIT, STREAMS_PAGE_DIGEST_LIMIT, STREAMS_PAGE_ITEM_LIMIT,
};

const JSON_BODY_LIMIT_BYTES: usize = 64 * 1024;
const ASSET_BODY_LIMIT_BYTES: usize = 32 * 1024 * 1024 + 256;
const MAX_WAIT_SECS: u64 = 30;

pub struct WatchHub {
    channels: Mutex<HashMap<String, watch::Sender<u64>>>,
}

pub struct WatchGuard {
    hub: Arc<WatchHub>,
    account_id: String,
    rx: Option<watch::Receiver<u64>>,
}

impl WatchGuard {
    pub async fn changed(&mut self) -> Result<(), watch::error::RecvError> {
        self.rx
            .as_mut()
            .expect("watch receiver lives until drop")
            .changed()
            .await
    }
}

impl Drop for WatchGuard {
    fn drop(&mut self) {
        drop(self.rx.take());
        self.hub.prune_if_unused(&self.account_id);
    }
}

impl WatchHub {
    pub fn new() -> Self {
        Self {
            channels: Mutex::new(HashMap::new()),
        }
    }

    pub fn subscribe(self: &Arc<Self>, account_id: &str) -> WatchGuard {
        let rx = {
            let mut map = self
                .channels
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let tx = map
                .entry(account_id.to_owned())
                .or_insert_with(|| watch::channel(0).0);
            tx.subscribe()
        };
        WatchGuard {
            hub: Arc::clone(self),
            account_id: account_id.to_owned(),
            rx: Some(rx),
        }
    }

    pub fn notify(&self, account_id: &str) {
        let mut map = self
            .channels
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(tx) = map.get(account_id) {
            tx.send_modify(|v| *v = v.wrapping_add(1));
            if tx.receiver_count() == 0 {
                map.remove(account_id);
            }
        }
    }

    fn prune_if_unused(&self, account_id: &str) {
        let mut map = self
            .channels
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(tx) = map.get(account_id) {
            if tx.receiver_count() == 0 {
                map.remove(account_id);
            }
        }
    }

    pub fn active_accounts(&self) -> usize {
        self.channels
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

impl Default for WatchHub {
    fn default() -> Self {
        Self::new()
    }
}

struct PollLimiterInner {
    global: usize,
    per_account: HashMap<String, usize>,
}

pub struct PollLimiter {
    max_global: usize,
    max_per_account: usize,
    inner: Mutex<PollLimiterInner>,
}

pub struct PollGuard {
    limiter: Arc<PollLimiter>,
    account_id: String,
}

impl Drop for PollGuard {
    fn drop(&mut self) {
        let mut inner = self
            .limiter
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.global = inner.global.saturating_sub(1);
        if let Some(count) = inner.per_account.get_mut(&self.account_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                inner.per_account.remove(&self.account_id);
            }
        }
    }
}

impl PollLimiter {
    pub fn new(max_global: usize, max_per_account: usize) -> Self {
        Self {
            max_global,
            max_per_account,
            inner: Mutex::new(PollLimiterInner {
                global: 0,
                per_account: HashMap::new(),
            }),
        }
    }

    pub fn try_acquire(self: &Arc<Self>, account_id: &str) -> Result<PollGuard, ApiError> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let acct_count = inner.per_account.get(account_id).copied().unwrap_or(0);
        if acct_count >= self.max_per_account {
            return Err(ApiError::too_many_requests(1));
        }
        if inner.global >= self.max_global {
            return Err(ApiError::service_unavailable(1));
        }
        inner.global += 1;
        *inner.per_account.entry(account_id.to_owned()).or_insert(0) += 1;
        Ok(PollGuard {
            limiter: Arc::clone(self),
            account_id: account_id.to_owned(),
        })
    }
}

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    pub secret: ServerSecret,
    pub config: Config,
    pub dummy_hash: Arc<String>,
    pub rate_limiter: Arc<RateLimiter>,
    pub watchers: Arc<WatchHub>,
    pub hash_semaphore: Arc<Semaphore>,
    pub poll_limiter: Arc<PollLimiter>,
    pub streams_page_budget_bytes: usize,
    pub streams_page_item_limit: usize,
    pub streams_page_digest_limit: usize,
    pub streams_page_device_limit: usize,
}

impl AppState {
    pub fn new(config: Config, store: Store, secret: ServerSecret) -> anyhow::Result<Self> {
        if config.limits.max_concurrent_hashes == 0
            || config.limits.max_concurrent_hashes > Semaphore::MAX_PERMITS
        {
            anyhow::bail!(
                "max_concurrent_hashes must be between 1 and {}",
                Semaphore::MAX_PERMITS
            );
        }
        if config.limits.max_connections == 0
            || config.limits.max_connections > Semaphore::MAX_PERMITS
        {
            anyhow::bail!(
                "max_connections must be between 1 and {}",
                Semaphore::MAX_PERMITS
            );
        }
        let dummy_hash = make_dummy_hash(config.server_hash)?;
        let rate_limiter = Arc::new(RateLimiter::new(config.rate_limit.clone()));
        let hash_semaphore = Arc::new(Semaphore::new(config.limits.max_concurrent_hashes));
        let poll_limiter = Arc::new(PollLimiter::new(
            config.limits.max_waiting_polls,
            config.limits.max_waiting_polls_per_account,
        ));
        Ok(Self {
            store,
            secret,
            config,
            dummy_hash: Arc::new(dummy_hash),
            rate_limiter,
            watchers: Arc::new(WatchHub::new()),
            hash_semaphore,
            poll_limiter,
            streams_page_budget_bytes: STREAMS_PAGE_BUDGET_BYTES,
            streams_page_item_limit: STREAMS_PAGE_ITEM_LIMIT,
            streams_page_digest_limit: STREAMS_PAGE_DIGEST_LIMIT,
            streams_page_device_limit: STREAMS_PAGE_DEVICE_LIMIT,
        })
    }

    fn page_limits(&self) -> StreamsPageLimits {
        StreamsPageLimits {
            budget_bytes: self.streams_page_budget_bytes,
            max_items: self.streams_page_item_limit,
            max_digests: self.streams_page_digest_limit,
            max_devices: self.streams_page_device_limit,
        }
    }
}

pub struct ClientIp(pub IpAddr);

fn extract_forwarded_ip(headers: &HeaderMap, trusted: &[IpAddr]) -> Option<IpAddr> {
    let mut candidates = Vec::new();
    for value in headers.get_all("x-forwarded-for") {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for part in raw.split(',') {
            if let Ok(ip) = part.trim().parse::<IpAddr>() {
                candidates.push(ip);
            }
        }
    }
    candidates
        .into_iter()
        .rev()
        .find(|ip| !trusted.contains(ip))
}

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let peer_ip = parts
            .extensions
            .get::<ConnectInfo<crate::PeerAddr>>()
            .map(|ConnectInfo(crate::PeerAddr(addr))| addr.ip())
            .or_else(|| {
                parts
                    .extensions
                    .get::<ConnectInfo<SocketAddr>>()
                    .map(|ConnectInfo(addr)| addr.ip())
            });

        let ip = match peer_ip {
            Some(peer) if state.config.trusted_proxies.contains(&peer) => {
                extract_forwarded_ip(&parts.headers, &state.config.trusted_proxies).unwrap_or(peer)
            }
            Some(peer) => peer,
            None => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        };
        Ok(Self(ip))
    }
}

pub struct BearerAuth(pub AuthContext);

impl FromRequestParts<AppState> for BearerAuth {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header_value = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| ApiError::unauthorized("missing authorization header"))?;
        let token = header_value
            .strip_prefix("Bearer ")
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| ApiError::unauthorized("invalid authorization header"))?;
        let token_hash = sha256(token.as_bytes());
        let store = state.store.clone();
        let auth = run_blocking(move || store.authenticate(&token_hash)).await?;
        Ok(Self(auth))
    }
}

fn parse_epoch(headers: &HeaderMap) -> Result<u32, ApiError> {
    headers
        .get(HEADER_EPOCH)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| ApiError::bad_request("missing X-Canopy-Epoch header"))?
        .trim()
        .parse()
        .map_err(|_| ApiError::bad_request("invalid X-Canopy-Epoch header"))
}

impl FromRequestParts<AppState> for AssetRequest {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let BearerAuth(auth) = BearerAuth::from_request_parts(parts, state).await?;
        let epoch = parse_epoch(&parts.headers)?;
        let Path(id) = Path::<String>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::bad_request("invalid asset ID"))?;
        if id.len() != 64 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(ApiError::bad_request("invalid asset ID"));
        }
        Ok(Self { auth, id, epoch })
    }
}

pub fn router(state: AppState) -> Router {
    let upload_limit = usize::try_from(state.config.max_body_bytes).unwrap_or(4 * 1024 * 1024);

    let json_routes = Router::new()
        .route("/v1/health", get(health))
        .route("/v1/prelogin", post(prelogin))
        .route("/v1/accounts", post(sign_up))
        .route("/v1/sessions", post(sign_in))
        .route("/v1/pairings", post(start_pairing))
        .route("/v1/pairings/redeem", post(redeem_pairing))
        .route("/v1/sessions/rebind", post(rebind))
        .route("/v1/sessions/current", delete(sign_out))
        .route("/v1/account", get(get_account))
        .route("/v1/devices/{id}/meta", put(put_device_meta))
        .route("/v1/devices/{id}", delete(delete_device))
        .route(
            CredentialChange::Password.path(),
            post(change_password).layer(Extension(CredentialChange::Password)),
        )
        .route(
            CredentialChange::SyncCode.path(),
            post(change_password).layer(Extension(CredentialChange::SyncCode)),
        )
        .route("/v1/recovery", put(set_recovery))
        .route("/v1/recovery/begin", post(recovery_begin))
        .route("/v1/recovery/reset", post(recovery_reset))
        .route("/v1/reset/request", post(reset_request))
        .route("/v1/reset/begin", post(reset_begin))
        .route("/v1/reset", post(wipe_reset))
        .route("/v1/streams", get(get_streams))
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT_BYTES));

    let upload_routes = Router::new()
        .route("/v1/streams/{device}/batches/{seq}", put(put_batch))
        .route("/v1/streams/{device}/snapshot/{seq}", put(put_snapshot))
        .layer(DefaultBodyLimit::disable())
        .layer(RequestBodyLimitLayer::new(upload_limit));

    json_routes
        .merge(upload_routes)
        .route(
            "/v1/assets/{id}",
            get(get_asset)
                .put(put_asset)
                .delete(delete_asset)
                .layer(DefaultBodyLimit::max(ASSET_BODY_LIMIT_BYTES)),
        )
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn run_blocking<T, F>(f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|err| ApiError::from(anyhow::Error::from(err)))?
}

async fn run_hash_job<T, F>(state: &AppState, f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
{
    let permit = state
        .hash_semaphore
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::service_unavailable(1))?;
    run_blocking(move || {
        let _permit = permit;
        f()
    })
    .await
}

async fn health(State(state): State<AppState>) -> Result<Json<HealthView>, ApiError> {
    let store = state.store.clone();
    run_blocking(move || store.health_check()).await?;
    Ok(Json(HealthView { ok: true }))
}

async fn prelogin(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<Prelogin>,
) -> Result<Json<KdfInfo>, ApiError> {
    let email = Email::parse(&req.email)?;
    state
        .rate_limiter
        .check(LimitBucket::Prelogin, ip, Some(email.normalized()))?;

    let store = state.store.clone();
    let email_for_db = email.clone();
    let found = run_blocking(move || store.prelogin(&email_for_db)).await?;
    let info = match found {
        Some(kdf) => kdf,
        None => state.secret.fake_kdf(email.normalized()),
    };
    Ok(Json(info))
}

async fn sign_up(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<SignUp>,
) -> Result<(StatusCode, Json<SignedUp>), ApiError> {
    let email = Email::parse(&req.email)?;
    state
        .rate_limiter
        .check(LimitBucket::SignUp, ip, Some(email.normalized()))?;

    let account_id = AccountId::parse(&req.account_id)?;
    let device_id = DeviceId::parse(&req.device_id)?;
    let kdf = ValidatedKdf::parse(req.kdf)?;
    let auth_secret = AuthSecret::parse(&req.auth_key, "auth_key")?;
    let wrapped_key = WrappedKeyBytes::parse(&req.wrapped_key, "wrapped_key")?;
    let invite_hash = req
        .invite
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|code| sha256(code.as_bytes()));

    let signup_mode = state.config.signup;
    match signup_mode {
        crate::config::SignupMode::Closed => {
            return Err(ApiError::forbidden("sign-ups are closed"));
        }
        crate::config::SignupMode::Invite => {
            let Some(hash) = invite_hash else {
                return Err(ApiError::forbidden("an invite code is required"));
            };
            let store = state.store.clone();
            let valid = run_blocking(move || store.is_invite_available(&hash)).await?;
            if !valid {
                return Err(ApiError::forbidden("invalid or used invite code"));
            }
        }
        crate::config::SignupMode::Open => {}
    }

    let hash_params = state.config.server_hash;
    let auth_hash = run_hash_job(&state, move || {
        hash_auth_secret(auth_secret.as_bytes(), hash_params).map_err(ApiError::from)
    })
    .await?;

    let store = state.store.clone();
    let quota_bytes = state.config.quota_bytes;
    let signed_up = run_blocking(move || {
        store.create_account(CreateAccountInput {
            account_id,
            email,
            kdf,
            auth_hash,
            wrapped_key,
            device_id,
            invite_hash,
            signup_mode,
            quota_bytes,
        })
    })
    .await?;

    Ok((StatusCode::CREATED, Json(signed_up)))
}

async fn sign_in(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<SignIn>,
) -> Result<Json<Session>, ApiError> {
    let email = Email::parse(&req.email)?;
    state
        .rate_limiter
        .check(LimitBucket::SignIn, ip, Some(email.normalized()))?;

    let auth_secret = AuthSecret::parse(&req.auth_key, "auth_key")?;
    let device_id = DeviceId::parse(&req.device_id)?;

    let store = state.store.clone();
    let lookup = run_blocking(move || store.lookup_signin(&email)).await?;
    let dummy_hash = state.dummy_hash.clone();

    let (account_id, cred_version) = run_hash_job(&state, move || match lookup {
        Some(found) => {
            if verify_auth_secret(auth_secret.as_bytes(), &found.auth_hash) {
                Ok((found.account_id, found.cred_version))
            } else {
                Err(ApiError::unauthorized("invalid credentials"))
            }
        }
        None => {
            let _ = verify_auth_secret(auth_secret.as_bytes(), &dummy_hash);
            Err(ApiError::unauthorized("invalid credentials"))
        }
    })
    .await?;

    let store = state.store.clone();
    let account_for_notify = account_id.clone();
    let max_devices = state.config.limits.max_devices_per_account;
    let session = run_blocking(move || {
        store.finish_signin(&account_id, &device_id, cred_version, max_devices)
    })
    .await?;
    state.watchers.notify(&account_for_notify);
    Ok(Json(session))
}

async fn start_pairing(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    BearerAuth(auth): BearerAuth,
    Json(req): Json<StartPairing>,
) -> Result<Json<PairingTicket>, ApiError> {
    state.rate_limiter.check(LimitBucket::SignIn, ip, None)?;
    let wrapped = WrappedKeyBytes::parse(&req.wrapped_key, "wrapped_key")?;
    let token = run_blocking(move || state.store.start_pairing(&auth, &wrapped)).await?;
    Ok(Json(PairingTicket { token }))
}

async fn redeem_pairing(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<RedeemPairing>,
) -> Result<Json<Session>, ApiError> {
    let email = Email::parse(&req.email)?;
    state
        .rate_limiter
        .check(LimitBucket::SignIn, ip, Some(email.normalized()))?;
    let token = zeroize::Zeroizing::new(req.token);
    AuthSecret::parse(&token, "pairing token")?;
    let hash = sha256(token.as_bytes());
    let device_id = DeviceId::parse(&req.device_id)?;
    let max_devices = state.config.limits.max_devices_per_account;
    let session = run_blocking(move || {
        state
            .store
            .redeem_pairing(&hash, &email, &device_id, max_devices)
    })
    .await?;
    state.watchers.notify(&session.account_id);
    Ok(Json(session))
}

async fn rebind(
    State(state): State<AppState>,
    BearerAuth(auth): BearerAuth,
    Json(req): Json<Rebind>,
) -> Result<Json<Rebound>, ApiError> {
    let new_device = DeviceId::parse(&req.device.id)?;
    let meta = DeviceMetaBytes::parse(&req.device.meta)?;
    let store = state.store.clone();
    let account_id = auth.account_id.clone();
    let max_devices = state.config.limits.max_devices_per_account;
    let rebound = run_blocking(move || {
        store.rebind_session(&auth, &new_device, &meta, req.retire_old, max_devices)
    })
    .await?;
    state.watchers.notify(&account_id);
    Ok(Json(rebound))
}

async fn sign_out(
    State(state): State<AppState>,
    BearerAuth(auth): BearerAuth,
) -> Result<StatusCode, ApiError> {
    let store = state.store.clone();
    let account_id = auth.account_id.clone();
    run_blocking(move || store.sign_out(&auth)).await?;
    state.watchers.notify(&account_id);
    Ok(StatusCode::NO_CONTENT)
}

async fn get_account(
    State(state): State<AppState>,
    BearerAuth(auth): BearerAuth,
) -> Result<Json<AccountView>, ApiError> {
    let store = state.store.clone();
    let view = run_blocking(move || store.get_account(&auth)).await?;
    Ok(Json(view))
}

async fn put_device_meta(
    State(state): State<AppState>,
    BearerAuth(auth): BearerAuth,
    Path(path_device): Path<String>,
    Json(req): Json<DeviceMetaPut>,
) -> Result<StatusCode, ApiError> {
    let target = DeviceId::parse(&path_device)?;
    if target.as_str() != auth.device_id {
        return Err(ApiError::forbidden("cannot update another device's meta"));
    }
    let meta = DeviceMetaBytes::parse(&req.meta)?;
    let store = state.store.clone();
    let account_id = auth.account_id.clone();
    run_blocking(move || store.put_device_meta(&auth, &meta)).await?;
    state.watchers.notify(&account_id);
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_device(
    State(state): State<AppState>,
    BearerAuth(auth): BearerAuth,
    Path(path_device): Path<String>,
) -> Result<StatusCode, ApiError> {
    let target = DeviceId::parse(&path_device)?;
    let store = state.store.clone();
    let account_id = auth.account_id.clone();
    run_blocking(move || store.delete_device(&auth, &target)).await?;
    state.watchers.notify(&account_id);
    Ok(StatusCode::NO_CONTENT)
}

async fn change_password(
    Extension(change): Extension<CredentialChange>,
    State(state): State<AppState>,
    BearerAuth(auth): BearerAuth,
    Json(req): Json<PasswordChange>,
) -> Result<StatusCode, ApiError> {
    let current_secret = AuthSecret::parse(&req.auth_key, "auth_key")?;
    let new_kdf = ValidatedKdf::parse(req.new.kdf)?;
    let new_secret = AuthSecret::parse(&req.new.auth_key, "new.auth_key")?;
    let new_wrapped = WrappedKeyBytes::parse(&req.new.wrapped_key, "new.wrapped_key")?;

    let store = state.store.clone();
    let account_id = auth.account_id.clone();
    let stored = run_blocking(move || store.lookup_account_auth_hash(&account_id)).await?;
    let expected_cred_version = stored.cred_version;

    let hash_params = state.config.server_hash;
    let new_auth_hash = run_hash_job(&state, move || {
        if !verify_auth_secret(current_secret.as_bytes(), &stored.auth_hash) {
            return Err(ApiError::unauthorized_code(
                ERROR_CODE_INVALID_CREDENTIALS,
                "invalid current credentials",
            ));
        }
        hash_auth_secret(new_secret.as_bytes(), hash_params).map_err(ApiError::from)
    })
    .await?;

    let store = state.store.clone();
    let account_for_notify = auth.account_id.clone();
    run_blocking(move || {
        store.change_password(
            change,
            &auth,
            expected_cred_version,
            &new_kdf,
            &new_auth_hash,
            &new_wrapped,
        )
    })
    .await?;
    state.watchers.notify(&account_for_notify);
    Ok(StatusCode::NO_CONTENT)
}

async fn set_recovery(
    State(state): State<AppState>,
    BearerAuth(auth): BearerAuth,
    Json(req): Json<RecoverySet>,
) -> Result<StatusCode, ApiError> {
    let current_secret = AuthSecret::parse(&req.auth_key, "auth_key")?;
    let recovery_secret = AuthSecret::parse(&req.recovery_auth, "recovery_auth")?;
    let recovery_wrapped =
        WrappedKeyBytes::parse(&req.recovery_wrapped_key, "recovery_wrapped_key")?;

    let store = state.store.clone();
    let account_id = auth.account_id.clone();
    let stored = run_blocking(move || store.lookup_account_auth_hash(&account_id)).await?;
    let expected_cred_version = stored.cred_version;

    let hash_params = state.config.server_hash;
    let recovery_auth_hash = run_hash_job(&state, move || {
        if !verify_auth_secret(current_secret.as_bytes(), &stored.auth_hash) {
            return Err(ApiError::unauthorized_code(
                ERROR_CODE_INVALID_CREDENTIALS,
                "invalid current credentials",
            ));
        }
        hash_auth_secret(recovery_secret.as_bytes(), hash_params).map_err(ApiError::from)
    })
    .await?;

    let store = state.store.clone();
    run_blocking(move || {
        store.set_recovery(
            &auth,
            expected_cred_version,
            &recovery_auth_hash,
            &recovery_wrapped,
        )
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn recovery_begin(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<RecoveryBegin>,
) -> Result<Json<RecoveryBegun>, ApiError> {
    let email = Email::parse(&req.email)?;
    state
        .rate_limiter
        .check(LimitBucket::Reset, ip, Some(email.normalized()))?;

    let recovery_secret = AuthSecret::parse(&req.recovery_auth, "recovery_auth")?;
    let store = state.store.clone();
    let lookup = run_blocking(move || store.lookup_recovery(&email)).await?;
    let dummy_hash = state.dummy_hash.clone();

    let (account_id, cred_version) = run_hash_job(&state, move || match lookup {
        Some(found) => {
            if verify_auth_secret(recovery_secret.as_bytes(), &found.recovery_auth_hash) {
                Ok((found.account_id, found.cred_version))
            } else {
                Err(ApiError::unauthorized("invalid recovery credentials"))
            }
        }
        None => {
            let _ = verify_auth_secret(recovery_secret.as_bytes(), &dummy_hash);
            Err(ApiError::unauthorized("invalid recovery credentials"))
        }
    })
    .await?;

    let store = state.store.clone();
    let begun = run_blocking(move || store.begin_recovery(&account_id, cred_version)).await?;
    Ok(Json(begun))
}

async fn recovery_reset(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<RecoveryReset>,
) -> Result<Json<Session>, ApiError> {
    state.rate_limiter.check(LimitBucket::Reset, ip, None)?;

    if req.reset_token.trim().is_empty() {
        return Err(ApiError::unauthorized("missing reset token"));
    }
    let reset_token_hash = sha256(req.reset_token.trim().as_bytes());
    let new_kdf = ValidatedKdf::parse(req.new.kdf)?;
    let new_secret = AuthSecret::parse(&req.new.auth_key, "new.auth_key")?;
    let new_wrapped = WrappedKeyBytes::parse(&req.new.wrapped_key, "new.wrapped_key")?;
    let device_id = DeviceId::parse(&req.device_id)?;

    let store = state.store.clone();
    run_blocking(move || {
        store.validate_reset_token(&reset_token_hash, ResetTokenPurpose::Recovery)
    })
    .await?;

    let hash_params = state.config.server_hash;
    let new_auth_hash = run_hash_job(&state, move || {
        hash_auth_secret(new_secret.as_bytes(), hash_params).map_err(ApiError::from)
    })
    .await?;

    let store = state.store.clone();
    let max_devices = state.config.limits.max_devices_per_account;
    let (account_id, session) = run_blocking(move || {
        store.finish_recovery_reset(
            &reset_token_hash,
            &new_kdf,
            &new_auth_hash,
            &new_wrapped,
            &device_id,
            max_devices,
        )
    })
    .await?;
    state.watchers.notify(&account_id);
    Ok(Json(session))
}

async fn reset_request(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<ResetRequest>,
) -> Result<StatusCode, ApiError> {
    let email = Email::parse(&req.email)?;
    state
        .rate_limiter
        .check(LimitBucket::Reset, ip, Some(email.normalized()))?;
    Ok(StatusCode::ACCEPTED)
}

async fn reset_begin(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<ResetBegin>,
) -> Result<Json<ResetBegun>, ApiError> {
    let email = Email::parse(&req.email)?;
    state
        .rate_limiter
        .check(LimitBucket::Reset, ip, Some(email.normalized()))?;

    let code = req.code.trim();
    if code.is_empty() {
        return Err(ApiError::unauthorized("invalid or expired reset code"));
    }
    let code_hash = sha256(code.as_bytes());
    let store = state.store.clone();
    let begun = run_blocking(move || store.begin_wipe_reset(&email, &code_hash)).await?;
    Ok(Json(begun))
}

async fn wipe_reset(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(req): Json<Reset>,
) -> Result<Json<Session>, ApiError> {
    state.rate_limiter.check(LimitBucket::Reset, ip, None)?;

    if req.reset_token.trim().is_empty() {
        return Err(ApiError::unauthorized("missing reset token"));
    }
    let reset_token_hash = sha256(req.reset_token.trim().as_bytes());
    let new_kdf = ValidatedKdf::parse(req.new.kdf)?;
    let new_secret = AuthSecret::parse(&req.new.auth_key, "new.auth_key")?;
    let new_wrapped = WrappedKeyBytes::parse(&req.new.wrapped_key, "new.wrapped_key")?;
    let device_id = DeviceId::parse(&req.device_id)?;

    let store = state.store.clone();
    run_blocking(move || {
        store.validate_reset_token(&reset_token_hash, ResetTokenPurpose::WipeReset)
    })
    .await?;

    let hash_params = state.config.server_hash;
    let new_auth_hash = run_hash_job(&state, move || {
        hash_auth_secret(new_secret.as_bytes(), hash_params).map_err(ApiError::from)
    })
    .await?;

    let store = state.store.clone();
    let max_devices = state.config.limits.max_devices_per_account;
    let (account_id, session) = run_blocking(move || {
        store.finish_wipe_reset(
            &reset_token_hash,
            &new_kdf,
            &new_auth_hash,
            &new_wrapped,
            &device_id,
            max_devices,
        )
    })
    .await?;
    state.watchers.notify(&account_id);
    Ok(Json(session))
}

#[derive(Deserialize)]
struct StreamsQuery {
    since: Option<String>,
    devices_after: Option<String>,
    wait: Option<u64>,
    paging: Option<String>,
}

async fn get_streams(
    State(state): State<AppState>,
    BearerAuth(auth): BearerAuth,
    Query(query): Query<StreamsQuery>,
) -> Result<Json<StreamsPage>, ApiError> {
    let since = Arc::new(parse_since(query.since.as_deref())?);
    let devices_after = query
        .devices_after
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(DeviceId::parse)
        .transpose()?;
    let paging = parse_bool_flag(query.paging.as_deref(), "paging")?;
    let wait_secs = query.wait.unwrap_or(0).min(MAX_WAIT_SECS);
    let limits = state.page_limits();

    let mut rx = state.watchers.subscribe(&auth.account_id);

    let (initial, pruned) = {
        let store = state.store.clone();
        let auth_c = auth.clone();
        let since_c = since.clone();
        let devices_after_c = devices_after.clone();
        run_blocking(move || {
            store.get_streams(&auth_c, &since_c, devices_after_c.as_ref(), paging, limits)
        })
        .await?
    };
    if pruned {
        state.watchers.notify(&auth.account_id);
    }

    if !initial.items.is_empty()
        || !initial.own.digests.is_empty()
        || initial.more
        || devices_after.is_some()
        || wait_secs == 0
    {
        return Ok(Json(initial));
    }

    let _poll_guard = state.poll_limiter.try_acquire(&auth.account_id)?;

    let deadline = Instant::now() + Duration::from_secs(wait_secs);
    loop {
        let woke = tokio::select! {
            changed = rx.changed() => changed.is_ok(),
            _ = tokio::time::sleep_until(deadline) => false,
        };
        let (page, _) = {
            let store = state.store.clone();
            let auth_c = auth.clone();
            let since_c = since.clone();
            let devices_after_c = devices_after.clone();
            run_blocking(move || {
                store.get_streams(&auth_c, &since_c, devices_after_c.as_ref(), true, limits)
            })
            .await?
        };
        let changed = !page.items.is_empty()
            || !page.own.digests.is_empty()
            || page.more
            || page.key_epoch != initial.key_epoch
            || page.devices != initial.devices;
        if changed || !woke || Instant::now() >= deadline {
            return Ok(Json(page));
        }
    }
}

async fn put_asset(
    State(state): State<AppState>,
    req: AssetRequest,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    if body.is_empty() {
        return Err(ApiError::bad_request("upload body cannot be empty"));
    }
    match run_blocking(move || state.store.put_asset(&req, &body)).await? {
        PutOutcome::Created => Ok(StatusCode::CREATED),
        PutOutcome::Duplicate => Ok(StatusCode::OK),
    }
}

async fn get_asset(
    State(state): State<AppState>,
    req: AssetRequest,
) -> Result<impl axum::response::IntoResponse, ApiError> {
    let body = run_blocking(move || state.store.get_asset(&req)).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], body))
}

async fn delete_asset(
    State(state): State<AppState>,
    req: AssetRequest,
) -> Result<StatusCode, ApiError> {
    run_blocking(move || state.store.delete_asset(&req)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn put_batch(
    State(state): State<AppState>,
    BearerAuth(auth): BearerAuth,
    Path((device, seq)): Path<(String, u64)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    put_stream_item(state, auth, device, seq, ItemKind::Batch, headers, body).await
}

async fn put_snapshot(
    State(state): State<AppState>,
    BearerAuth(auth): BearerAuth,
    Path((device, seq)): Path<(String, u64)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    put_stream_item(state, auth, device, seq, ItemKind::Snapshot, headers, body).await
}

async fn put_stream_item(
    state: AppState,
    auth: AuthContext,
    path_device: String,
    seq: u64,
    kind: ItemKind,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let target = DeviceId::parse(&path_device)?;
    if target.as_str() != auth.device_id {
        return Err(ApiError::forbidden(
            "cannot append to another device's stream",
        ));
    }
    if body.is_empty() {
        return Err(ApiError::bad_request("upload body cannot be empty"));
    }
    if body.len() as u64 > state.config.max_body_bytes {
        return Err(ApiError::payload_too_large("upload exceeds max_body_bytes"));
    }

    let epoch = parse_epoch(&headers)?;

    let digest_raw = headers
        .get(HEADER_DIGEST)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| ApiError::bad_request("missing X-Canopy-Digest header"))?;
    let digest = DigestBytes::parse(digest_raw)?;

    let covers_raw = headers
        .get_all(HEADER_COVERS)
        .iter()
        .map(|v| {
            v.to_str()
                .map_err(|_| ApiError::bad_request("invalid X-Canopy-Covers header"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let combined_covers = covers_raw
        .iter()
        .copied()
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(",");
    let covers = if combined_covers.is_empty() {
        std::collections::BTreeMap::new()
    } else if kind == ItemKind::Batch {
        return Err(ApiError::bad_request(
            "X-Canopy-Covers is only allowed on snapshots",
        ));
    } else {
        parse_covers(Some(&combined_covers))?
    };

    let store = state.store.clone();
    let account_id = auth.account_id.clone();
    let outcome = run_blocking(move || {
        store.put_stream_item(&auth, kind, seq, epoch, digest, &body, &covers)
    })
    .await?;

    match outcome {
        PutOutcome::Created => {
            state.watchers.notify(&account_id);
            Ok(StatusCode::CREATED)
        }
        PutOutcome::Duplicate => Ok(StatusCode::OK),
    }
}
