use std::path::Path;
#[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{SecretError, SecretStore};

pub(crate) fn data_dir_namespace(data_dir: &Path) -> String {
    let canonical = data_dir
        .canonicalize()
        .unwrap_or_else(|_| data_dir.to_path_buf());
    Sha256::digest(canonical.as_os_str().as_encoded_bytes())[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// File-backed vault for tests and private `canopy-verify` runs. It holds the account key in
/// plaintext, so release builds leave it out.
/// Keyed by the canonical data directory hash so copying a data dir does not transfer its binding.
#[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
pub struct FileSecret {
    path: PathBuf,
}

#[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
impl FileSecret {
    pub fn for_data_dir(data_dir: &Path) -> Self {
        let namespace = data_dir_namespace(data_dir);
        Self {
            path: data_dir.join(format!("sync-vault-{namespace}.bin")),
        }
    }
}

#[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
impl SecretStore for FileSecret {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(SecretError::Failed(format!(
                "Could not read sync vault file: {err}"
            ))),
        }
    }

    fn save(&self, blob: &[u8]) -> Result<(), SecretError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                SecretError::Failed(format!("Could not create vault directory: {err}"))
            })?;
        }
        let tmp = self.path.with_extension("bin.tmp");
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|err| SecretError::Failed(format!("Could not write sync vault: {err}")))?;
            file.write_all(blob)
                .and_then(|()| file.sync_all())
                .map_err(|err| SecretError::Failed(format!("Could not write sync vault: {err}")))?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp, blob)
                .map_err(|err| SecretError::Failed(format!("Could not write sync vault: {err}")))?;
        }
        std::fs::rename(&tmp, &self.path)
            .map_err(|err| SecretError::Failed(format!("Could not replace sync vault: {err}")))?;
        Ok(())
    }

    fn clear(&self) -> Result<(), SecretError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(SecretError::Failed(format!(
                "Could not remove sync vault file: {err}"
            ))),
        }
    }
}

/// Linux Secret Service vault keyed by the data directory's canonical hash.
#[cfg(feature = "desktop-profile")]
pub struct KeyringSecret {
    namespace: String,
}

#[cfg(feature = "desktop-profile")]
impl KeyringSecret {
    pub fn for_data_dir(data_dir: &Path) -> Self {
        Self {
            namespace: data_dir_namespace(data_dir),
        }
    }

    fn attributes(&self) -> [(&str, &str); 2] {
        [
            ("application", "canopy"),
            ("canopy-sync", self.namespace.as_str()),
        ]
    }
}

#[cfg(feature = "desktop-profile")]
impl SecretStore for KeyringSecret {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        crate::key_store::read(&self.attributes())
            .map_err(|()| SecretError::Unavailable("System keyring is unavailable".to_owned()))
    }

    fn save(&self, blob: &[u8]) -> Result<(), SecretError> {
        crate::key_store::write_labeled("Canopy Sync", &self.attributes(), blob)
            .map_err(|()| SecretError::Unavailable("System keyring is unavailable".to_owned()))
    }

    fn clear(&self) -> Result<(), SecretError> {
        crate::key_store::delete(&self.attributes())
            .map_err(|()| SecretError::Unavailable("System keyring is unavailable".to_owned()))
    }
}
