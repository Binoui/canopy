use async_process::Command;
use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
use std::{fs::File, os::fd::AsRawFd, path::Path, process::Stdio};

pub(super) async fn select(input: File, ranges: &[[i32; 2]]) -> Result<File, String> {
    for tool in ["bwrap", "python3", "pdfinfo", "pdftocairo", "pdfunite"] {
        if !Path::new("/usr/bin").join(tool).is_file() {
            return Err(format!("Printing a page range requires {tool}."));
        }
    }
    let failure = "Could not prepare the selected pages.";
    let output = File::from(
        memfd_create(
            "canopy-print",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )
        .map_err(|_| failure)?,
    );
    let status = Command::new("/usr/bin/bwrap")
        .env_clear()
        .args([
            "--unshare-all",
            "--unshare-user",
            "--die-with-parent",
            "--new-session",
            "--disable-userns",
        ])
        .args(["--ro-bind", "/usr", "/usr", "--ro-bind", "/lib", "/lib"])
        .args([
            "--ro-bind",
            "/lib64",
            "/lib64",
            "--ro-bind",
            "/etc/fonts",
            "/etc/fonts",
        ])
        .args([
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--dir",
            "/tmp",
            "--remount-ro",
            "/",
        ])
        .args(["--size", "536870912", "--tmpfs", "/tmp", "--chdir", "/tmp"])
        .args(["--setenv", "PATH", "/usr/bin", "--setenv", "HOME", "/tmp"])
        .args(["/usr/bin/python3", "-I", "-c", include_str!("pages.py")])
        .args(ranges.iter().map(|[a, b]| format!("{}-{}", a + 1, b + 1)))
        .stdin(input)
        .stdout(output.try_clone().map_err(|_| failure)?)
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status()
        .await
        .map_err(|_| failure)?;
    match status.code() {
        Some(44) => return Err("The selected range contains no pages.".into()),
        Some(0) => {}
        _ => return Err(failure.into()),
    }
    fcntl_add_seals(
        &output,
        SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL,
    )
    .map_err(|_| failure)?;
    let file = File::open(format!("/proc/self/fd/{}", output.as_raw_fd())).map_err(|_| failure)?;
    super::transport::checked(file).map_err(|_| failure.into())
}
