pub mod config;
pub mod crypto;
pub mod domain;
pub mod error;
pub mod rate_limit;
pub mod routes;
pub mod store;

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};

use anyhow::{Context, Result};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::config::{
    Config, ConfigFile, SignupMode, CONFIG_FILE_NAME, DB_FILE_NAME, SECRET_FILE_NAME,
};
use crate::crypto::ServerSecret;
use crate::routes::{router, AppState};
use crate::store::Store;

pub const SCHEMA: &str = include_str!("schema.sql");

#[derive(Clone, Copy, Debug)]
pub struct PeerAddr(pub SocketAddr);

impl<'a> axum::extract::connect_info::Connected<axum::serve::IncomingStream<'a, LimitedListener>>
    for PeerAddr
{
    fn connect_info(stream: axum::serve::IncomingStream<'a, LimitedListener>) -> Self {
        Self(*stream.remote_addr())
    }
}

pub struct TrackedStream {
    inner: TcpStream,
    _permit: OwnedSemaphorePermit,
}

impl AsyncRead for TrackedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for TrackedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

pub struct LimitedListener {
    inner: TcpListener,
    semaphore: Arc<Semaphore>,
}

impl axum::serve::Listener for LimitedListener {
    type Io = TrackedStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.inner.accept().await {
                Ok((stream, addr)) => {
                    if let Ok(permit) = self.semaphore.clone().try_acquire_owned() {
                        return (
                            TrackedStream {
                                inner: stream,
                                _permit: permit,
                            },
                            addr,
                        );
                    }
                    tracing::warn!(%addr, "dropping connection: max_connections reached");
                    drop(stream);
                }
                Err(err) => {
                    tracing::warn!(error = %err, "TCP accept error");
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.inner.local_addr()
    }
}

pub fn init_data_dir(
    data_dir: &std::path::Path,
    listen: Option<SocketAddr>,
    public_url: Option<url::Url>,
    signup: Option<SignupMode>,
) -> Result<Config> {
    create_private_dir(data_dir)?;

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
        set_private_file_mode(&config_path)?;
        cfg
    };

    let _secret = ServerSecret::load_or_create(&data_dir.join(SECRET_FILE_NAME))?;
    let _store = Store::open(&data_dir.join(DB_FILE_NAME))?;
    Ok(Config::from_parts(data_dir.to_path_buf(), file))
}

pub(crate) fn create_private_dir(path: &std::path::Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .with_context(|| format!("Failed to create directory {}", path.display()))?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("Failed to set permissions on {}", path.display()))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)
            .with_context(|| format!("Failed to create directory {}", path.display()))?;
    }
    Ok(())
}

pub(crate) fn set_private_file_mode(path: &std::path::Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.exists() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("Failed to set permissions on {}", path.display()))?;
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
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
    let max_connections = state.config.limits.max_connections;
    if max_connections == 0 || max_connections > Semaphore::MAX_PERMITS {
        anyhow::bail!(
            "max_connections must be between 1 and {}",
            Semaphore::MAX_PERMITS
        );
    }
    let limited = LimitedListener {
        inner: listener,
        semaphore: Arc::new(Semaphore::new(max_connections)),
    };
    let app = router(state).into_make_service_with_connect_info::<PeerAddr>();
    axum::serve(limited, app)
        .with_graceful_shutdown(shutdown)
        .await
        .context("HTTP server exited with error")
}
