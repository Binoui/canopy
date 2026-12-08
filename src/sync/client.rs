use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use canopy_sync_wire::{
    AccountView, DeviceMetaPut, ErrorBody, KdfInfo, Prelogin, Rebind, Rebound, Session, SignIn,
    SignUp, SignedUp, StreamsPage, HEADER_DIGEST, HEADER_EPOCH,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use url::Url;

use crate::browser::ledger::OutKind;
use crate::browser::DeviceId;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub(crate) enum ClientError {
    InvalidServer(String),
    Unauthorized(String),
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
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidServer(m)
            | Self::Unauthorized(m)
            | Self::Conflict(m)
            | Self::StaleEpoch(m)
            | Self::PreconditionFailed(m)
            | Self::PayloadTooLarge(m)
            | Self::InsufficientStorage(m)
            | Self::Network(m)
            | Self::Protocol(m) => f.write_str(m),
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
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(REQUEST_TIMEOUT))
        .build()
        .into()
}

fn parse_error_message(body: &str, status: u16) -> String {
    if let Ok(parsed) = serde_json::from_str::<ErrorBody>(body) {
        if !parsed.error.trim().is_empty() {
            return parsed.error;
        }
    }
    let trimmed = body.trim();
    if !trimmed.is_empty() && trimmed.len() <= 240 {
        trimmed.to_owned()
    } else {
        format!("HTTP {status}")
    }
}

fn classify_error(status: u16, body: &str) -> ClientError {
    let message = parse_error_message(body, status);
    match status {
        401 => ClientError::Unauthorized(message),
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

    fn post_json<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        path: &str,
        token: Option<&str>,
        req: &Req,
        expected: &[u16],
    ) -> Result<Resp, ClientError> {
        let mut call = self.agent.post(self.endpoint(path));
        if let Some(tok) = token {
            call = call.header("Authorization", &format!("Bearer {tok}"));
        }
        let resp = call
            .send_json(req)
            .map_err(|err| ClientError::Network(format!("Sync request failed: {err}")))?;
        let (status, text) = read_text(resp)?;
        if expected.contains(&status) {
            decode_json(&text)
        } else {
            Err(classify_error(status, &text))
        }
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

    pub(crate) fn rebind(&self, token: &str, req: &Rebind) -> Result<Rebound, ClientError> {
        self.post_json("/v1/sessions/rebind", Some(token), req, &[200])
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
            Err(classify_error(status, &text))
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
            Err(classify_error(status, &text))
        }
    }

    pub(crate) fn put_device_meta(
        &self,
        token: &str,
        device: DeviceId,
        meta_b64: String,
    ) -> Result<(), ClientError> {
        let resp = self
            .agent
            .put(self.endpoint(&format!("/v1/devices/{device}/meta")))
            .header("Authorization", &format!("Bearer {token}"))
            .send_json(&DeviceMetaPut { meta: meta_b64 })
            .map_err(|err| ClientError::Network(format!("Device metadata upload failed: {err}")))?;
        let (status, text) = read_text(resp)?;
        if status == 204 || status == 200 {
            Ok(())
        } else {
            Err(classify_error(status, &text))
        }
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
            Err(classify_error(status, &text))
        }
    }

    pub(crate) fn get_streams(
        &self,
        token: &str,
        since: &[(DeviceId, u64)],
        devices_after: Option<DeviceId>,
        wait_secs: u64,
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
        let resp = req
            .call()
            .map_err(|err| ClientError::Network(format!("Streams fetch failed: {err}")))?;
        let (status, text) = read_text(resp)?;
        if status == 200 {
            decode_json(&text)
        } else {
            Err(classify_error(status, &text))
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
        body: &[u8],
    ) -> Result<PutStatus, ClientError> {
        let segment = match kind {
            OutKind::Batch => "batches",
            OutKind::Snapshot => "snapshot",
        };
        let path = format!("/v1/streams/{device}/{segment}/{seq}");
        let resp = self
            .agent
            .put(self.endpoint(&path))
            .header("Authorization", &format!("Bearer {token}"))
            .header(HEADER_EPOCH, &epoch.to_string())
            .header(HEADER_DIGEST, digest_b64)
            .header("Content-Type", "application/octet-stream")
            .send(body)
            .map_err(|err| ClientError::Network(format!("Upload failed: {err}")))?;
        let (status, text) = read_text(resp)?;
        match status {
            201 => Ok(PutStatus::Created),
            200 => Ok(PutStatus::Duplicate),
            _ => Err(classify_error(status, &text)),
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
}
