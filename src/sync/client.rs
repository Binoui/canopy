use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use canopy_sync_wire::{
    AccountView, DeviceMetaPut, ErrorBody, KdfInfo, PairingTicket, PasswordChange, Prelogin,
    Rebind, Rebound, RecoveryBegin, RecoveryBegun, RecoveryReset, RecoverySet, RedeemPairing,
    Reset, ResetBegin, ResetBegun, Session, SignIn, SignUp, SignedUp, StartPairing, StreamsPage,
    ERROR_CODE_INVALID_CREDENTIALS, ERROR_CODE_PASSWORD_CHANGED, HEADER_COVERS, HEADER_DIGEST,
    HEADER_EPOCH,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use url::Url;

use crate::browser::ledger::OutKind;
use crate::browser::DeviceId;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SessionLost {
    Revoked(String),
    PasswordChanged,
}

impl fmt::Display for SessionLost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Revoked(m) => f.write_str(m),
            Self::PasswordChanged => {
                f.write_str("Your account password was changed on another device.")
            }
        }
    }
}

#[derive(Debug)]
pub(crate) enum ClientError {
    InvalidServer(String),
    Unauthorized(SessionLost),
    BadCredentials(String),
    Conflict(String),
    StaleEpoch(String),
    PreconditionFailed(String),
    PayloadTooLarge(String),
    InsufficientStorage(String),
    Rejected { status: u16, message: String },
    Network(String),
    Protocol(String),
}

impl ClientError {
    pub(crate) fn is_transient(&self) -> bool {
        match self {
            Self::Network(_) => true,
            Self::Rejected { status, .. } => *status == 429 || *status >= 500,
            _ => false,
        }
    }

    pub(crate) fn reply_lost(&self) -> bool {
        match self {
            Self::Network(_) => true,
            Self::Rejected { status, .. } => *status >= 500,
            _ => false,
        }
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidServer(m)
            | Self::BadCredentials(m)
            | Self::Conflict(m)
            | Self::StaleEpoch(m)
            | Self::PreconditionFailed(m)
            | Self::PayloadTooLarge(m)
            | Self::InsufficientStorage(m)
            | Self::Network(m)
            | Self::Protocol(m) => f.write_str(m),
            Self::Unauthorized(lost) => fmt::Display::fmt(lost, f),
            Self::Rejected { status, message } => {
                write!(f, "Server rejected request ({status}): {message}")
            }
        }
    }
}

impl std::error::Error for ClientError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PutStatus {
    Created,
    Duplicate,
}

#[derive(Clone)]
pub(crate) struct Client {
    server: Url,
    agent: ureq::Agent,
}

pub(crate) fn validate_server_url(server: &Url) -> Result<Url, ClientError> {
    let host = server
        .host_str()
        .ok_or_else(|| ClientError::InvalidServer("Server URL must include a host".to_owned()))?;
    match server.scheme() {
        "https" => {}
        "http" if is_loopback_host(host) => {}
        "http" => {
            return Err(ClientError::InvalidServer(
                "Plain http:// is only allowed for loopback servers; use https://".to_owned(),
            ));
        }
        other => {
            return Err(ClientError::InvalidServer(format!(
                "Unsupported server URL scheme: {other}"
            )));
        }
    }
    let mut normalized = server.clone();
    normalized.set_query(None);
    normalized.set_fragment(None);
    Ok(normalized)
}

fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim_start_matches('[').trim_end_matches(']');
    if trimmed.eq_ignore_ascii_case("localhost") || trimmed.ends_with(".localhost") {
        return true;
    }
    trimmed
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

fn build_agent() -> ureq::Agent {
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(REQUEST_TIMEOUT))
        .build()
        .into()
}

fn parse_error(body: &str, status: u16) -> (Option<String>, String) {
    if let Ok(parsed) = serde_json::from_str::<ErrorBody>(body) {
        let message = if !parsed.error.trim().is_empty() {
            parsed.error
        } else {
            format!("HTTP {status}")
        };
        return (parsed.code, message);
    }
    let trimmed = body.trim();
    let message = if !trimmed.is_empty() && trimmed.len() <= 240 {
        trimmed.to_owned()
    } else {
        format!("HTTP {status}")
    };
    (None, message)
}

fn classify_error(status: u16, body: &str, authenticated: bool) -> ClientError {
    let (code, message) = parse_error(body, status);
    match status {
        401 => {
            if !authenticated || code.as_deref() == Some(ERROR_CODE_INVALID_CREDENTIALS) {
                ClientError::BadCredentials(message)
            } else if code.as_deref() == Some(ERROR_CODE_PASSWORD_CHANGED) {
                ClientError::Unauthorized(SessionLost::PasswordChanged)
            } else {
                ClientError::Unauthorized(SessionLost::Revoked(message))
            }
        }
        409 => ClientError::Conflict(message),
        410 => ClientError::StaleEpoch(message),
        412 => ClientError::PreconditionFailed(message),
        413 => ClientError::PayloadTooLarge(message),
        507 => ClientError::InsufficientStorage(message),
        _ => ClientError::Rejected { status, message },
    }
}

fn read_text(mut resp: ureq::http::Response<ureq::Body>) -> Result<(u16, String), ClientError> {
    let status = resp.status().as_u16();
    let text = resp
        .body_mut()
        .read_to_string()
        .map_err(|err| ClientError::Network(format!("Failed reading server response: {err}")))?;
    Ok((status, text))
}

fn decode_json<T: DeserializeOwned>(body: &str) -> Result<T, ClientError> {
    serde_json::from_str(body)
        .map_err(|err| ClientError::Protocol(format!("Invalid JSON from sync server: {err}")))
}

#[derive(Clone, Copy)]
enum JsonMethod {
    Post,
    Put,
}

pub(super) enum AssetRequest<'a> {
    Get { max_bytes: usize },
    Put(&'a [u8]),
    Delete,
}

impl Client {
    pub(crate) fn new(server: Url) -> Result<Self, ClientError> {
        let server = validate_server_url(&server)?;
        Ok(Self {
            server,
            agent: build_agent(),
        })
    }

    pub(crate) fn server(&self) -> &Url {
        &self.server
    }

    fn endpoint(&self, path: &str) -> String {
        let base = self.server.as_str().trim_end_matches('/');
        format!("{base}{path}")
    }

    fn send_json<Req: Serialize>(
        &self,
        method: JsonMethod,
        path: &str,
        token: Option<&str>,
        req: &Req,
        expected: &[u16],
    ) -> Result<String, ClientError> {
        let url = self.endpoint(path);
        let mut call = match method {
            JsonMethod::Post => self.agent.post(url),
            JsonMethod::Put => self.agent.put(url),
        };
        if let Some(tok) = token {
            call = call.header("Authorization", &format!("Bearer {tok}"));
        }
        let resp = call
            .send_json(req)
            .map_err(|err| ClientError::Network(format!("Sync request failed: {err}")))?;
        let (status, text) = read_text(resp)?;
        if expected.contains(&status) {
            Ok(text)
        } else {
            Err(classify_error(status, &text, token.is_some()))
        }
    }

    fn post_json<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        path: &str,
        token: Option<&str>,
        req: &Req,
        expected: &[u16],
    ) -> Result<Resp, ClientError> {
        let text = zeroize::Zeroizing::new(self.send_json(
            JsonMethod::Post,
            path,
            token,
            req,
            expected,
        )?);
        decode_json(&text)
    }

    pub(crate) fn prelogin(&self, email: &str) -> Result<KdfInfo, ClientError> {
        self.post_json(
            "/v1/prelogin",
            None,
            &Prelogin {
                email: email.to_owned(),
            },
            &[200],
        )
    }

    pub(crate) fn sign_up(&self, req: &SignUp) -> Result<SignedUp, ClientError> {
        self.post_json("/v1/accounts", None, req, &[201])
    }

    pub(crate) fn sign_in(&self, req: &SignIn) -> Result<Session, ClientError> {
        self.post_json("/v1/sessions", None, req, &[200])
    }

    pub(crate) fn start_pairing(
        &self,
        token: &str,
        req: &StartPairing,
    ) -> Result<PairingTicket, ClientError> {
        self.post_json("/v1/pairings", Some(token), req, &[200])
    }

    pub(crate) fn redeem_pairing(&self, req: &RedeemPairing) -> Result<Session, ClientError> {
        self.post_json("/v1/pairings/redeem", None, req, &[200])
    }

    pub(crate) fn rebind(&self, token: &str, req: &Rebind) -> Result<Rebound, ClientError> {
        self.post_json("/v1/sessions/rebind", Some(token), req, &[200])
    }

    pub(crate) fn change_password(
        &self,
        token: &str,
        req: &PasswordChange,
        change: canopy_sync_wire::CredentialChange,
    ) -> Result<(), ClientError> {
        self.send_json(JsonMethod::Post, change.path(), Some(token), req, &[204])?;
        Ok(())
    }

    pub(crate) fn set_recovery(&self, token: &str, req: &RecoverySet) -> Result<(), ClientError> {
        self.send_json(JsonMethod::Put, "/v1/recovery", Some(token), req, &[204])?;
        Ok(())
    }

    pub(crate) fn recovery_begin(&self, req: &RecoveryBegin) -> Result<RecoveryBegun, ClientError> {
        self.post_json("/v1/recovery/begin", None, req, &[200])
    }

    pub(crate) fn recovery_reset(&self, req: &RecoveryReset) -> Result<Session, ClientError> {
        self.post_json("/v1/recovery/reset", None, req, &[200])
    }

    pub(crate) fn reset_begin(&self, req: &ResetBegin) -> Result<ResetBegun, ClientError> {
        self.post_json("/v1/reset/begin", None, req, &[200])
    }

    pub(crate) fn wipe_reset(&self, req: &Reset) -> Result<Session, ClientError> {
        self.post_json("/v1/reset", None, req, &[200])
    }

    pub(crate) fn sign_out(&self, token: &str) -> Result<(), ClientError> {
        let resp = self
            .agent
            .delete(self.endpoint("/v1/sessions/current"))
            .header("Authorization", &format!("Bearer {token}"))
            .call()
            .map_err(|err| ClientError::Network(format!("Sign out request failed: {err}")))?;
        let (status, text) = read_text(resp)?;
        if status == 204 || status == 200 {
            Ok(())
        } else {
            Err(classify_error(status, &text, true))
        }
    }

    pub(crate) fn get_account(&self, token: &str) -> Result<AccountView, ClientError> {
        let resp = self
            .agent
            .get(self.endpoint("/v1/account"))
            .header("Authorization", &format!("Bearer {token}"))
            .call()
            .map_err(|err| ClientError::Network(format!("Account fetch failed: {err}")))?;
        let (status, text) = read_text(resp)?;
        if status == 200 {
            decode_json(&text)
        } else {
            Err(classify_error(status, &text, true))
        }
    }

    pub(crate) fn put_device_meta(
        &self,
        token: &str,
        device: DeviceId,
        meta_b64: String,
    ) -> Result<(), ClientError> {
        self.send_json(
            JsonMethod::Put,
            &format!("/v1/devices/{device}/meta"),
            Some(token),
            &DeviceMetaPut { meta: meta_b64 },
            &[204, 200],
        )?;
        Ok(())
    }

    pub(crate) fn delete_device(&self, token: &str, device: DeviceId) -> Result<(), ClientError> {
        let resp = self
            .agent
            .delete(self.endpoint(&format!("/v1/devices/{device}")))
            .header("Authorization", &format!("Bearer {token}"))
            .call()
            .map_err(|err| ClientError::Network(format!("Device removal failed: {err}")))?;
        let (status, text) = read_text(resp)?;
        if status == 204 || status == 200 {
            Ok(())
        } else {
            Err(classify_error(status, &text, true))
        }
    }

    pub(super) fn asset(
        &self,
        token: &str,
        epoch: u32,
        id: &str,
        request: AssetRequest<'_>,
    ) -> Result<Vec<u8>, ClientError> {
        let url = self.endpoint(&format!("/v1/assets/{id}"));
        let auth = format!("Bearer {token}");
        let mut response = match request {
            AssetRequest::Get { .. } => self
                .agent
                .get(url)
                .header("Authorization", &auth)
                .header(HEADER_EPOCH, epoch.to_string())
                .call(),
            AssetRequest::Delete => self
                .agent
                .delete(url)
                .header("Authorization", &auth)
                .header(HEADER_EPOCH, epoch.to_string())
                .call(),
            AssetRequest::Put(bytes) => self
                .agent
                .put(url)
                .header("Authorization", &auth)
                .header(HEADER_EPOCH, epoch.to_string())
                .header("Content-Type", "application/octet-stream")
                .send(bytes),
        }
        .map_err(|e| ClientError::Network(e.to_string()))?;
        if !response.status().is_success() {
            let (status, body) = read_text(response)?;
            return Err(classify_error(status, &body, true));
        }
        match request {
            AssetRequest::Get { max_bytes } => response
                .body_mut()
                .with_config()
                .limit(max_bytes as u64 + 256)
                .read_to_vec()
                .map_err(|e| ClientError::Network(e.to_string())),
            _ => Ok(Vec::new()),
        }
    }

    pub(crate) fn get_streams(
        &self,
        token: &str,
        since: &[(DeviceId, u64)],
        devices_after: Option<DeviceId>,
        wait_secs: u64,
        paging: bool,
    ) -> Result<StreamsPage, ClientError> {
        let mut req = self
            .agent
            .get(self.endpoint("/v1/streams"))
            .header("Authorization", &format!("Bearer {token}"));
        if !since.is_empty() {
            let encoded = since
                .iter()
                .map(|(dev, seq)| format!("{dev}:{seq}"))
                .collect::<Vec<_>>()
                .join(",");
            req = req.query("since", &encoded);
        }
        if let Some(after) = devices_after {
            req = req.query("devices_after", after.to_string());
        }
        if wait_secs > 0 {
            req = req.query("wait", wait_secs.to_string());
        }
        if paging {
            req = req.query("paging", "1");
        }
        let resp = req
            .call()
            .map_err(|err| ClientError::Network(format!("Streams fetch failed: {err}")))?;
        let (status, text) = read_text(resp)?;
        if status == 200 {
            decode_json(&text)
        } else {
            Err(classify_error(status, &text, true))
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn put_stream_item(
        &self,
        token: &str,
        device: DeviceId,
        kind: OutKind,
        seq: u64,
        epoch: u32,
        digest_b64: &str,
        covers: &[(DeviceId, u64)],
        body: &[u8],
    ) -> Result<PutStatus, ClientError> {
        let segment = match kind {
            OutKind::Batch => "batches",
            OutKind::Snapshot => "snapshot",
        };
        let path = format!("/v1/streams/{device}/{segment}/{seq}");
        let mut req = self
            .agent
            .put(self.endpoint(&path))
            .header("Authorization", &format!("Bearer {token}"))
            .header(HEADER_EPOCH, &epoch.to_string())
            .header(HEADER_DIGEST, digest_b64)
            .header("Content-Type", "application/octet-stream");
        if !covers.is_empty() {
            let encoded = covers
                .iter()
                .map(|(dev, seq)| format!("{dev}:{seq}"))
                .collect::<Vec<_>>()
                .join(",");
            req = req.header(HEADER_COVERS, &encoded);
        }
        let resp = req
            .send(body)
            .map_err(|err| ClientError::Network(format!("Upload failed: {err}")))?;
        let (status, text) = read_text(resp)?;
        match status {
            201 => Ok(PutStatus::Created),
            200 => Ok(PutStatus::Duplicate),
            _ => Err(classify_error(status, &text, true)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_url_allows_https_and_loopback_http_only() {
        assert!(validate_server_url(&Url::parse("https://alfred.ts.net").unwrap()).is_ok());
        assert!(validate_server_url(&Url::parse("http://127.0.0.1:8787").unwrap()).is_ok());
        assert!(validate_server_url(&Url::parse("http://[::1]:8787").unwrap()).is_ok());
        assert!(validate_server_url(&Url::parse("http://localhost:8787").unwrap()).is_ok());
        assert!(validate_server_url(&Url::parse("http://example.com:8787").unwrap()).is_err());
        assert!(validate_server_url(&Url::parse("ftp://example.com").unwrap()).is_err());
    }

    #[test]
    fn classify_error_matrix_and_reply_lost() {
        assert!(matches!(
            classify_error(
                401,
                r#"{"error":"password was changed","code":"password_changed"}"#,
                true
            ),
            ClientError::Unauthorized(SessionLost::PasswordChanged)
        ));
        assert!(matches!(
            classify_error(
                401,
                r#"{"error":"invalid current credentials","code":"invalid_credentials"}"#,
                true
            ),
            ClientError::BadCredentials(msg) if msg == "invalid current credentials"
        ));
        assert!(matches!(
            classify_error(401, r#"{"error":"invalid or revoked token"}"#, true),
            ClientError::Unauthorized(SessionLost::Revoked(msg)) if msg == "invalid or revoked token"
        ));
        assert!(matches!(
            classify_error(401, r#"{"error":"invalid credentials"}"#, false),
            ClientError::BadCredentials(msg) if msg == "invalid credentials"
        ));
        assert!(matches!(
            classify_error(410, r#"{"error":"account was reset"}"#, true),
            ClientError::StaleEpoch(msg) if msg == "account was reset"
        ));

        assert!(ClientError::Network("eof".to_owned()).reply_lost());
        assert!(ClientError::Rejected {
            status: 502,
            message: "bad gateway".to_owned(),
        }
        .reply_lost());
        assert!(!ClientError::Rejected {
            status: 429,
            message: "rate limit".to_owned(),
        }
        .reply_lost());
        assert!(!ClientError::BadCredentials("bad".to_owned()).reply_lost());
        assert!(!ClientError::Unauthorized(SessionLost::PasswordChanged).reply_lost());
    }
}
