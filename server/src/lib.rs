pub mod config;
pub mod crypto;
pub mod domain;
pub mod error;
pub mod rate_limit;
pub mod routes;
pub mod store;

use std::net::SocketAddr;

use anyhow::{Context, Result};
use tokio::net::TcpListener;

use crate::config::{
    Config, ConfigFile, SignupMode, CONFIG_FILE_NAME, DB_FILE_NAME, SECRET_FILE_NAME,
};
use crate::crypto::ServerSecret;
use crate::routes::{router, AppState};
use crate::store::Store;

pub const SCHEMA: &str = include_str!("schema.sql");

pub fn init_data_dir(
    data_dir: &std::path::Path,
    listen: Option<SocketAddr>,
    public_url: Option<url::Url>,
    signup: Option<SignupMode>,
) -> Result<Config> {
    std::fs::create_dir_all(data_dir)
        .with_context(|| format!("Failed to create data dir {}", data_dir.display()))?;

    let config_path = data_dir.join(CONFIG_FILE_NAME);
    let file = if config_path.exists() {
        ConfigFile::load(&config_path)?
    } else {
        let mut cfg = ConfigFile::default();
        if let Some(addr) = listen {
            cfg.listen = addr;
        }
        if let Some(url) = public_url {
            cfg.public_url = url;
        }
        if let Some(mode) = signup {
            cfg.signup = mode;
        }
        cfg.save(&config_path)?;
        cfg
    };

    let _secret = ServerSecret::load_or_create(&data_dir.join(SECRET_FILE_NAME))?;
    let _store = Store::open(&data_dir.join(DB_FILE_NAME))?;
    Ok(Config::from_parts(data_dir.to_path_buf(), file))
}

pub fn build_state(config: Config) -> Result<AppState> {
    let store = Store::open(&config.db_path())?;
    let secret = ServerSecret::load_or_create(&config.secret_path())?;
    AppState::new(config, store, secret)
}

pub async fn serve(
    listener: TcpListener,
    state: AppState,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let app = router(state).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
        .context("HTTP server exited with error")
}
