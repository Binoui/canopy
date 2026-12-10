use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let file_name = path.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "destination has no file name")
    })?;
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let pid = std::process::id();
    #[cfg(unix)]
    let existing_permissions = match fs::metadata(path) {
        Ok(meta) if meta.is_file() => Some(fs::Permissions::from_mode(
            meta.permissions().mode() & 0o777,
        )),
        Ok(_) => None,
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };

    for _ in 0..64 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temporary = temp_path(parent, file_name, pid, seq);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if existing_permissions.is_some() {
            options.mode(0o600);
        }
        match options.open(&temporary) {
            Ok(mut file) => {
                let result = (|| {
                    file.write_all(bytes.as_ref())?;
                    file.sync_all()?;
                    #[cfg(unix)]
                    if let Some(ref permissions) = existing_permissions {
                        file.set_permissions(permissions.clone())?;
                    }
                    drop(file);
                    fs::rename(&temporary, path)
                })();
                if result.is_err() {
                    let _ = fs::remove_file(&temporary);
                }
                return result;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique temporary file",
    ))
}

fn temp_path(parent: &Path, file_name: &std::ffi::OsStr, pid: u32, seq: u64) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(file_name);
    name.push(format!(".canopy-tmp-{pid}-{seq}"));
    parent.join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_preserves_sibling_tmp_file_and_cleans_up_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("bookmarks.html");
        let sibling_tmp = dir.path().join("bookmarks.tmp");
        fs::write(&sibling_tmp, b"keep-me").unwrap();

        write(&target, b"first").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"first");
        assert_eq!(fs::read(&sibling_tmp).unwrap(), b"keep-me");

        write(&target, b"second").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"second");
        assert_eq!(fs::read(&sibling_tmp).unwrap(), b"keep-me");

        let blocked_dir = dir.path().join("existing-dir");
        fs::create_dir(&blocked_dir).unwrap();
        assert!(write(&blocked_dir, b"fails").is_err());

        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".canopy-tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
    }

    #[cfg(unix)]
    #[test]
    fn write_preserves_existing_file_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("bookmarks.html");
        fs::write(&target, b"initial").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();

        write(&target, b"updated").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"updated");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );

        fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
        write(&target, b"again").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"again");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
