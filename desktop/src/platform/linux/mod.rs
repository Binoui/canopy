pub(super) mod audio;
pub(super) mod capture;
pub(super) mod downloads;
pub(super) mod filter;
pub(super) mod icons;
pub(super) mod location;
mod migration;
pub(super) mod notifications;
mod parent;
pub(super) mod passkeys;
pub(super) mod pointer;
pub(super) mod printing;
pub(super) mod screen_share;
pub(super) mod uploads;

use anyhow::{Context, Result, ensure};
use canopy::{
    instance::{self, Launch, Request},
    logins::Logins,
    secrets::{KeyringSecret, SecretStore},
};
use std::{
    fs::{File, OpenOptions},
    io,
    os::{
        fd::AsRawFd,
        unix::{
            fs::{DirBuilderExt, PermissionsExt},
            net::UnixDatagram,
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::Command,
};
use url::Url;

const RESERVED_FDS: libc::c_int = 16;

pub(super) fn inherit_socket(
    command: &mut Command,
    target: libc::c_int,
) -> io::Result<UnixDatagram> {
    let (socket, helper) = UnixDatagram::pair()?;
    let helper = rustix::io::fcntl_dupfd_cloexec(helper, RESERVED_FDS)?;
    unsafe {
        command.pre_exec(move || {
            if libc::dup2(helper.as_raw_fd(), target) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(socket)
}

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

// Shared by the profile picker and every open shell. The picker waits for
// profiles closing in the background before releasing its reference.
pub(super) struct RootInstance {
    _guard: InstanceGuard,
}

impl InstanceGuard {
    pub(super) fn into_root(self) -> std::rc::Rc<RootInstance> {
        std::rc::Rc::new(RootInstance { _guard: self })
    }
}

pub(super) fn exit_deadline() {
    // GPUI can hang destroying the graphics device. Allow its two-second
    // atlas wait plus a second for the rest of platform teardown.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(3));
        // SAFETY: Only process teardown remains. Avoid re-entering exit
        // handlers that may themselves be stuck in the graphics driver.
        unsafe { libc::_exit(0) }
    });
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

    pub(super) fn answer(
        &self,
        mut open: impl FnMut(&[Url]) -> Result<()>,
        ask: impl FnMut(canopy::agent::Ask, instance::Reply),
    ) -> Result<()> {
        self.owner
            .get_ref()
            .answer(|request| open(&request.urls), ask)
    }
}

pub(super) enum Helper {
    Profile(PathBuf),
    Private,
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
        Ok(Self::Profile(web_storage(dir)?))
    }

    fn command(&self) -> Command {
        let mut command = Command::new(Path::new(ROOT).join("cef/helper"));
        if let Self::Profile(web) = self {
            command.env("CANOPY_WEB_DIR", web);
        }
        command
    }

    pub(super) fn import_webkit(&self, dir: &Path) -> Option<String> {
        match self {
            Self::Profile(_) => migration::run(dir, || self.command()),
            Self::Private => None,
        }
    }

    pub(super) fn browser(&self) -> Command {
        let mut command = self.command();
        match self {
            Self::Profile(_) => {
                command.arg("--canopy");
            }
            Self::Private => {
                command
                    .arg("--private")
                    .env_remove("CANOPY_WEB_DIR")
                    .env_remove("CANOPY_UPLOAD_DIR")
                    .stderr(std::process::Stdio::null());
            }
        }
        command
    }
}
