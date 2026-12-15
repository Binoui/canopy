use rustix::net::{self, AddressFamily, SocketFlags, SocketType, sockopt};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::{
    fs::{FileTypeExt, PermissionsExt},
    process::CommandExt,
};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub(crate) struct Display {
    child: Child,
    runtime: tempfile::TempDir,
}

impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Display {
    pub(crate) fn connect(command: &mut Command) -> Option<(Self, OwnedFd)> {
        let private = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/weston/weston");
        let prepared = private.is_file();
        let enabled = std::env::var_os("CANOPY_GPU").map_or(prepared, |value| value == "1");
        if !enabled {
            return None;
        }
        let weston = if prepared {
            Command::new(private)
        } else {
            Command::new("weston")
        };
        match Self::attach(command, weston) {
            Ok(pair) => Some(pair),
            Err(error) => {
                eprintln!("Canopy: using software frames ({error})");
                None
            }
        }
    }

    fn attach(command: &mut Command, mut weston: Command) -> io::Result<(Self, OwnedFd)> {
        let runtime = tempfile::Builder::new()
            .prefix("canopy-wl-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into()))?;
        weston
            .args([
                "--backend=headless",
                "--fake-seat",
                "--shell=kiosk-shell.so",
                "--socket=page",
                "--renderer=gl",
                "--no-config",
                "--idle-time=0",
            ])
            .env("XDG_RUNTIME_DIR", runtime.path())
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: prctl changes only the forked child. Keep the compositor tied to the shell on crashes.
        unsafe {
            weston.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut display = Self {
            child: weston.spawn()?,
            runtime,
        };
        let socket = display.runtime.path().join("page");
        let deadline = Instant::now() + Duration::from_secs(2);
        while !socket
            .symlink_metadata()
            .is_ok_and(|s| s.file_type().is_socket())
        {
            if display.child.try_wait()?.is_some() || Instant::now() > deadline {
                return Err(io::Error::other("private Wayland display unavailable"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let (host, helper) = net::socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC,
            None,
        )?;
        for timeout in [sockopt::Timeout::Recv, sockopt::Timeout::Send] {
            sockopt::set_socket_timeout(&host, timeout, Some(Duration::from_secs(3)))?;
        }
        command.env("CANOPY_GPU_DISPLAY", socket);
        // SAFETY: the closure owns the socket. dup2(fd, fd) would leave CLOEXEC set.
        unsafe {
            command.pre_exec(move || {
                let fd = helper.as_raw_fd();
                let result = if fd == 6 {
                    libc::fcntl(fd, libc::F_SETFD, 0)
                } else {
                    libc::dup2(fd, 6)
                };
                if result < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok((display, host))
    }
}
