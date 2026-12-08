use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use canopy_sync_server::config::{Config, SignupMode};
use canopy_sync_server::store::Store;
use canopy_sync_server::{build_state, init_data_dir, serve};
use clap::{Parser, Subcommand, ValueEnum};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;
use url::Url;

#[derive(Parser)]
#[command(
    name = "canopy-sync-server",
    about = "Self-hostable, end-to-end encrypted sync server for Canopy."
)]
struct Cli {
    #[arg(
        long,
        global = true,
        env = "CANOPY_SYNC_DATA_DIR",
        default_value = "/var/lib/canopy-sync"
    )]
    data_dir: PathBuf,

    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum CliSignupMode {
    Open,
    Invite,
    Closed,
}

impl From<CliSignupMode> for SignupMode {
    fn from(mode: CliSignupMode) -> Self {
        match mode {
            CliSignupMode::Open => Self::Open,
            CliSignupMode::Invite => Self::Invite,
            CliSignupMode::Closed => Self::Closed,
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Initialize a data directory with config.toml, server.secret, and sync.sqlite3.
    Init {
        #[arg(long)]
        listen: Option<SocketAddr>,
        #[arg(long)]
        public_url: Option<Url>,
        #[arg(long, value_enum)]
        signup: Option<CliSignupMode>,
    },
    /// Run the HTTP sync server.
    Serve {
        #[arg(long)]
        listen: Option<SocketAddr>,
    },
    /// Generate one-time sign-up invite codes.
    Invite {
        #[arg(long, default_value_t = 1)]
        count: u32,
    },
    /// List registered accounts and their storage usage.
    ListAccounts,
    /// Generate a single-use password reset code for an account.
    ResetCode { email: String },
    /// Permanently delete an account and all its streams.
    DeleteAccount { email: String },
    /// Set the storage quota in bytes for an account (supports K, M, G suffixes).
    SetQuota { email: String, bytes: String },
}

fn parse_byte_size(raw: &str) -> Result<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("quota value cannot be empty");
    }
    if let Ok(plain) = trimmed.parse::<u64>() {
        return Ok(plain);
    }
    let upper = trimmed.to_ascii_uppercase();
    let suffixes: &[(&str, u64)] = &[
        ("GIB", 1024 * 1024 * 1024),
        ("GB", 1000 * 1000 * 1000),
        ("G", 1024 * 1024 * 1024),
        ("MIB", 1024 * 1024),
        ("MB", 1000 * 1000),
        ("M", 1024 * 1024),
        ("KIB", 1024),
        ("KB", 1000),
        ("K", 1024),
    ];
    for &(suffix, mult) in suffixes {
        if let Some(num) = upper.strip_suffix(suffix) {
            let value: u64 = num
                .trim()
                .parse()
                .with_context(|| format!("invalid byte size '{raw}'"))?;
            return value
                .checked_mul(mult)
                .context("byte size overflows u64");
        }
    }
    bail!("invalid byte size '{raw}'")
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sigterm) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sigterm.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Command::Init {
            listen,
            public_url,
            signup,
        } => {
            let cfg = init_data_dir(&cli.data_dir, listen, public_url, signup.map(Into::into))?;
            println!("Initialized data directory {}", cfg.data_dir.display());
            println!("Config: {}", cfg.config_path().display());
            println!("Database: {}", cfg.db_path().display());
            Ok(())
        }
        Command::Serve { listen } => {
            tracing_subscriber::fmt()
                .with_env_filter(
                    EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| EnvFilter::new("canopy_sync_server=info,tower_http=info")),
                )
                .init();

            let mut cfg = Config::from_data_dir(cli.data_dir)?;
            if let Some(addr) = listen {
                cfg.listen = addr;
            }
            let bind_addr = cfg.listen;
            let state = build_state(cfg)?;
            let listener = TcpListener::bind(bind_addr)
                .await
                .with_context(|| format!("Failed to bind {bind_addr}"))?;
            let bound = listener.local_addr()?;
            tracing::info!(%bound, "canopy-sync-server listening");
            serve(listener, state, shutdown_signal()).await
        }
        Command::Invite { count } => {
            let cfg = Config::from_data_dir(cli.data_dir)?;
            let store = Store::open(&cfg.db_path())?;
            for code in store.create_invites(count)? {
                println!("{code}");
            }
            Ok(())
        }
        Command::ListAccounts => {
            let cfg = Config::from_data_dir(cli.data_dir)?;
            let store = Store::open(&cfg.db_path())?;
            let accounts = store.list_accounts()?;
            if accounts.is_empty() {
                println!("No accounts.");
                return Ok(());
            }
            println!("EMAIL\tEPOCH\tUSED_BYTES\tQUOTA_BYTES\tACTIVE_DEVICES\tRETIRED_DEVICES\tCREATED_AT");
            for acct in accounts {
                println!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    acct.email,
                    acct.key_epoch,
                    acct.used_bytes,
                    acct.quota_bytes,
                    acct.active_devices,
                    acct.retired_devices,
                    acct.created_at
                );
            }
            Ok(())
        }
        Command::ResetCode { email } => {
            let cfg = Config::from_data_dir(cli.data_dir)?;
            let store = Store::open(&cfg.db_path())?;
            let code = store.create_reset_code(&email)?;
            println!("{code}");
            Ok(())
        }
        Command::DeleteAccount { email } => {
            let cfg = Config::from_data_dir(cli.data_dir)?;
            let store = Store::open(&cfg.db_path())?;
            store.delete_account(&email)?;
            println!("Deleted account {email}");
            Ok(())
        }
        Command::SetQuota { email, bytes } => {
            let quota = parse_byte_size(&bytes)?;
            let cfg = Config::from_data_dir(cli.data_dir)?;
            let store = Store::open(&cfg.db_path())?;
            store.set_quota(&email, quota)?;
            println!("Set quota for {email} to {quota} bytes");
            Ok(())
        }
    }
}
