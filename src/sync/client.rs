#![allow(dead_code)]

use std::fmt;

use url::Url;

/// Classified errors from talking to the sync server.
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

/// Blocking HTTP client for the Canopy sync protocol.
#[derive(Clone)]
pub(crate) struct Client {
    pub(crate) server: Url,
    pub(crate) agent: ureq::Agent,
}
