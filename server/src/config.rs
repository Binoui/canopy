use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use url::Url;

pub const DEFAULT_LISTEN_PORT: u16 = 8787;
pub const DEFAULT_QUOTA_BYTES: u64 = 256 * 1024 * 1024;
pub const DEFAULT_MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;
pub const DEFAULT_SERVER_HASH_M_KIB: u32 = 19_456;
pub const DEFAULT_SERVER_HASH_T: u32 = 2;
pub const DEFAULT_SERVER_HASH_P: u32 = 1;
pub const DEFAULT_MAX_CONCURRENT_HASHES: usize = 4;
pub const DEFAULT_MAX_CONNECTIONS: usize = 1024;
pub const DEFAULT_MAX_WAITING_POLLS: usize = 512;
pub const DEFAULT_MAX_WAITING_POLLS_PER_ACCOUNT: usize = 8;
pub const DEFAULT_MAX_DEVICES_PER_ACCOUNT: usize = 64;

pub const CONFIG_FILE_NAME: &str = "config.toml";
pub const SECRET_FILE_NAME: &str = "server.secret";
pub const DB_FILE_NAME: &str = "sync.sqlite3";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignupMode {
    Open,
    #[default]
    Invite,
    Closed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RateLimitRule {
    pub capacity: u32,
    pub window_secs: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RateLimitConfig {
    pub prelogin_per_ip: RateLimitRule,
    pub prelogin_per_email: RateLimitRule,
    pub signup_per_ip: RateLimitRule,
    pub signup_per_email: RateLimitRule,
    pub signin_per_ip: RateLimitRule,
    pub signin_per_email: RateLimitRule,
    pub reset_per_ip: RateLimitRule,
    pub reset_per_email: RateLimitRule,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            prelogin_per_ip: RateLimitRule {
                capacity: 60,
                window_secs: 60,
            },
            prelogin_per_email: RateLimitRule {
                capacity: 20,
                window_secs: 60,
            },
            signup_per_ip: RateLimitRule {
                capacity: 10,
                window_secs: 3600,
            },
            signup_per_email: RateLimitRule {
                capacity: 5,
                window_secs: 3600,
            },
            signin_per_ip: RateLimitRule {
                capacity: 20,
                window_secs: 300,
            },
            signin_per_email: RateLimitRule {
                capacity: 10,
                window_secs: 300,
            },
            reset_per_ip: RateLimitRule {
                capacity: 15,
                window_secs: 900,
            },
            reset_per_email: RateLimitRule {
                capacity: 5,
                window_secs: 900,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ServerHashParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

impl Default for ServerHashParams {
    fn default() -> Self {
        Self {
            m_kib: DEFAULT_SERVER_HASH_M_KIB,
            t: DEFAULT_SERVER_HASH_T,
            p: DEFAULT_SERVER_HASH_P,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LimitsConfig {
    #[serde(default = "default_max_concurrent_hashes")]
    pub max_concurrent_hashes: usize,
    #[serde(default = "default_max_connections")]
    pub max_connections: usize,
    #[serde(default = "default_max_waiting_polls")]
    pub max_waiting_polls: usize,
    #[serde(default = "default_max_waiting_polls_per_account")]
    pub max_waiting_polls_per_account: usize,
    #[serde(default = "default_max_devices_per_account")]
    pub max_devices_per_account: usize,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            max_concurrent_hashes: DEFAULT_MAX_CONCURRENT_HASHES,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            max_waiting_polls: DEFAULT_MAX_WAITING_POLLS,
            max_waiting_polls_per_account: DEFAULT_MAX_WAITING_POLLS_PER_ACCOUNT,
            max_devices_per_account: DEFAULT_MAX_DEVICES_PER_ACCOUNT,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ConfigFile {
    #[serde(default = "default_listen")]
    pub listen: SocketAddr,
    #[serde(default = "default_public_url")]
    pub public_url: Url,
    #[serde(default)]
    pub signup: SignupMode,
    #[serde(default = "default_quota_bytes")]
    pub quota_bytes: u64,
    #[serde(default = "default_max_body_bytes")]
    pub max_body_bytes: u64,
    #[serde(default)]
    pub rate_limit: RateLimitConfig,
    #[serde(default)]
    pub limits: LimitsConfig,
    #[serde(default)]
    pub trusted_proxies: Vec<IpAddr>,
}

impl Default for ConfigFile {
    fn default() -> Self {
        Self {
            listen: default_listen(),
            public_url: default_public_url(),
            signup: SignupMode::Invite,
            quota_bytes: DEFAULT_QUOTA_BYTES,
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            rate_limit: RateLimitConfig::default(),
            limits: LimitsConfig::default(),
            trusted_proxies: Vec::new(),
        }
    }
}

impl ConfigFile {
    pub fn validate(&self) -> Result<()> {
        if !matches!(self.public_url.scheme(), "http" | "https") || !self.public_url.has_host() {
            bail!("public_url must be an http or https URL with a host");
        }
        if self.quota_bytes == 0 {
            bail!("quota_bytes must be greater than zero");
        }
        if self.max_body_bytes == 0 || self.max_body_bytes > 64 * 1024 * 1024 {
            bail!("max_body_bytes must be between 1 and 67108864");
        }
        for (name, rule) in [
            ("prelogin_per_ip", self.rate_limit.prelogin_per_ip),
            ("prelogin_per_email", self.rate_limit.prelogin_per_email),
            ("signup_per_ip", self.rate_limit.signup_per_ip),
            ("signup_per_email", self.rate_limit.signup_per_email),
            ("signin_per_ip", self.rate_limit.signin_per_ip),
            ("signin_per_email", self.rate_limit.signin_per_email),
            ("reset_per_ip", self.rate_limit.reset_per_ip),
            ("reset_per_email", self.rate_limit.reset_per_email),
        ] {
            if rule.capacity == 0 || rule.window_secs == 0 {
                bail!("rate_limit.{name} must have positive capacity and window_secs");
            }
        }
        if self.limits.max_concurrent_hashes == 0
            || self.limits.max_connections == 0
            || self.limits.max_waiting_polls == 0
            || self.limits.max_waiting_polls_per_account == 0
            || self.limits.max_devices_per_account == 0
        {
            bail!("all server limits must be greater than zero");
        }
        if self.limits.max_concurrent_hashes > tokio::sync::Semaphore::MAX_PERMITS
            || self.limits.max_connections > tokio::sync::Semaphore::MAX_PERMITS
        {
            bail!(
                "max_concurrent_hashes and max_connections must not exceed {}",
                tokio::sync::Semaphore::MAX_PERMITS
            );
        }
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read config at {}", path.display()))?;
        let parsed: Self = toml::from_str(&raw)
            .with_context(|| format!("Failed to parse config at {}", path.display()))?;
        parsed.validate()?;
        Ok(parsed)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let rendered = toml::to_string_pretty(self).context("Failed to serialize config")?;
        std::fs::write(path, rendered)
            .with_context(|| format!("Failed to write config to {}", path.display()))
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub listen: SocketAddr,
    pub data_dir: PathBuf,
    pub public_url: Url,
    pub signup: SignupMode,
    pub quota_bytes: u64,
    pub max_body_bytes: u64,
    pub rate_limit: RateLimitConfig,
    pub limits: LimitsConfig,
    pub trusted_proxies: Vec<IpAddr>,
    pub server_hash: ServerHashParams,
}

impl Config {
    pub fn from_data_dir(data_dir: PathBuf) -> Result<Self> {
        let file = ConfigFile::load(&data_dir.join(CONFIG_FILE_NAME))?;
        Ok(Self::from_parts(data_dir, file))
    }

    pub fn from_parts(data_dir: PathBuf, file: ConfigFile) -> Self {
        Self {
            listen: file.listen,
            data_dir,
            public_url: file.public_url,
            signup: file.signup,
            quota_bytes: file.quota_bytes,
            max_body_bytes: file.max_body_bytes,
            rate_limit: file.rate_limit,
            limits: file.limits,
            trusted_proxies: file.trusted_proxies,
            server_hash: ServerHashParams::default(),
        }
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join(DB_FILE_NAME)
    }

    pub fn secret_path(&self) -> PathBuf {
        self.data_dir.join(SECRET_FILE_NAME)
    }

    pub fn config_path(&self) -> PathBuf {
        self.data_dir.join(CONFIG_FILE_NAME)
    }
}

fn default_listen() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_LISTEN_PORT)
}

fn default_public_url() -> Url {
    Url::parse("http://127.0.0.1:8787").expect("default public_url is valid")
}

fn default_quota_bytes() -> u64 {
    DEFAULT_QUOTA_BYTES
}

fn default_max_body_bytes() -> u64 {
    DEFAULT_MAX_BODY_BYTES
}

fn default_max_concurrent_hashes() -> usize {
    DEFAULT_MAX_CONCURRENT_HASHES
}

fn default_max_connections() -> usize {
    DEFAULT_MAX_CONNECTIONS
}

fn default_max_waiting_polls() -> usize {
    DEFAULT_MAX_WAITING_POLLS
}

fn default_max_waiting_polls_per_account() -> usize {
    DEFAULT_MAX_WAITING_POLLS_PER_ACCOUNT
}

fn default_max_devices_per_account() -> usize {
    DEFAULT_MAX_DEVICES_PER_ACCOUNT
}
