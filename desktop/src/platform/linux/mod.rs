pub(super) mod audio;
pub(super) mod capture;
pub(super) mod downloads;
pub(super) mod filter;
pub(super) mod icons;
pub(super) mod location;
mod migration;
pub(super) mod notifications;
pub(super) mod pointer;
pub(super) mod uploads;

use anyhow::{Context, Result, ensure};
use canopy::{
    instance::{self, Launch, Request},
    logins::Logins,
    secrets::{KeyringSecret, SecretStore},
};
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};
use url::Url;

pub(super) fn installation(dir: &Path) -> Option<canopy::sync::Installation> {
    canopy::sync::Installation::of(dir)
}

pub(super) fn data_home() -> Result<PathBuf> {
    dirs::data_dir().context("Set XDG_DATA_HOME or use --data-dir.")
}

pub(super) fn prepare_profile(dir: &Path) -> Result<()> {
    let mut profile = std::fs::DirBuilder::new();
    profile.mode(0o700);
    profile.recursive(true).create(dir)?;
    Ok(())
}

fn web_storage(dir: &Path) -> Result<PathBuf> {
    let web = dir.canonicalize()?.join("web");
    match std::fs::DirBuilder::new().mode(0o700).create(&web) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = web.symlink_metadata()?;
            ensure!(
                meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
                "Canopy needs a private directory at {}",
                web.display()
            );
        }
        result => result?,
    }
    Ok(web)
}

#[derive(Clone, Copy)]
pub(super) enum Store {
    Keyring,
    #[cfg(debug_assertions)]
    File,
}

impl Store {
    pub(super) fn open(self, dir: &Path) -> (Box<dyn SecretStore>, Option<Logins>) {
        match self {
            Self::Keyring => (
                Box::new(KeyringSecret::for_data_dir(dir)),
                Logins::open(dir).ok(),
            ),
            #[cfg(debug_assertions)]
            Self::File => {
                use canopy::secrets::{FileSecret, Purpose};
                (
                    Box::new(FileSecret::for_data_dir(dir)),
                    Logins::open_with(dir, Box::new(FileSecret::new(dir, Purpose::Logins))).ok(),
                )
            }
        }
    }
}

pub(super) struct InstanceGuard {
    // Drop gpui.lock before instance.lock so the next launch never wins instance.lock
    // and then trips on a still-held gpui.lock.
    _early_gpui_lock: File,
    _owner: instance::Lock,
}

pub(super) struct Listener {
    owner: async_io::Async<instance::Listener>,
}

pub(super) fn launch(dir: &Path, urls: &[Url]) -> Result<Option<(Listener, InstanceGuard)>> {
    let request = Request {
        urls: urls.to_vec(),
        activation: ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok()),
    };
    let Launch::Primary(owner) = instance::launch(dir, &request)? else {
        return Ok(None);
    };
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("gpui.lock"))?;
    lock.try_lock()
        .context("Canopy already has this profile open")?;
    let (listener, owner_lock) = owner.split();
    Ok(Some((
        Listener {
            owner: async_io::Async::new_nonblocking(listener)?,
        },
        InstanceGuard {
            _early_gpui_lock: lock,
            _owner: owner_lock,
        },
    )))
}

impl Listener {
    pub(super) async fn readable(&self) -> std::io::Result<()> {
        self.owner.readable().await
    }

    pub(super) fn answer(&self, mut open: impl FnMut(&[Url]) -> Result<()>) -> Result<()> {
        self.owner.get_ref().answer(
            |request| open(&request.urls),
            |_, reply| {
                reply.send(Err(anyhow::anyhow!(
                    "The session CLI requires the GTK browser."
                )))
            },
        )
    }
}

pub(super) struct Helper {
    web: PathBuf,
}

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

impl Helper {
    pub(super) fn prepare(dir: &Path) -> Result<Self> {
        let status = Command::new(Path::new(ROOT).join("cef/build"))
            .status()
            .context("Prepare the CEF runtime")?;
        ensure!(
            status.success(),
            "Could not build the CEF runtime ({status})"
        );
        Ok(Self {
            web: web_storage(dir)?,
        })
    }

    fn command(&self) -> Command {
        let mut command = Command::new(Path::new(ROOT).join("cef/helper"));
        command.env("CANOPY_WEB_DIR", &self.web);
        command
    }

    pub(super) fn import_webkit(&self, dir: &Path) -> Option<String> {
        migration::run(dir, || self.command())
    }

    pub(super) fn browser(&self) -> Command {
        let mut command = self.command();
        command.arg("--canopy");
        command
    }
}
