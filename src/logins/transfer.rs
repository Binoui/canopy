use super::{Logins, MAX_CSV_IMPORT_BYTES};
use anyhow::{Context, Result};
use std::{
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

pub fn export_csv_atomic(vault: &Logins, destination: &Path) -> Result<usize> {
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let tmp_path = temp_export_path(parent);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp_path)
        .context("Could not create the export file.")?;
    let result = (|| -> Result<usize> {
        let count = vault.export_csv(&mut file)?;
        file.sync_all()
            .context("Could not flush the export file.")?;
        drop(file);
        std::fs::rename(&tmp_path, destination).context("Could not save the export file.")?;
        Ok(count)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

fn temp_export_path(dir: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    dir.join(format!(
        ".canopy-passwords-export-{}-{nanos}.tmp",
        std::process::id()
    ))
}

pub fn read_csv_bounded(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let file = std::fs::File::open(path).context("Could not open the CSV file.")?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take((MAX_CSV_IMPORT_BYTES as u64) + 1)
        .read_to_end(&mut bytes)
        .context("Could not read the CSV file.")?;
    if bytes.len() > MAX_CSV_IMPORT_BYTES {
        anyhow::bail!("The CSV file exceeds the 16 MB import limit.");
    }
    Ok(bytes)
}
