use std::path::Path;
#[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// Platform secret storage holding one opaque secret blob.
pub trait SecretStore: Send + 'static {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError>;
    fn save(&self, blob: &[u8]) -> Result<(), SecretError>;
    fn clear(&self) -> Result<(), SecretError>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SecretError {
    Unavailable(String),
    Failed(String),
}

impl std::fmt::Display for SecretError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(msg) | Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for SecretError {}

/// Whether a missing secret may be minted or must already exist.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyNeed {
    ExistingOnly,
    CreateIfMissing,
}

/// Loads a secret from `store`, creating and saving one only when `store` reports
/// absence and `need` is `KeyNeed::CreateIfMissing`. Read errors never trigger creation.
pub fn load_or_create(
    store: &dyn SecretStore,
    need: KeyNeed,
    create: impl FnOnce() -> Zeroizing<Vec<u8>>,
) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
    if let Some(existing) = store.load()? {
        return Ok(Some(existing));
    }
    match need {
        KeyNeed::ExistingOnly => Ok(None),
        KeyNeed::CreateIfMissing => {
            let created = create();
            store.save(&created)?;
            Ok(Some(created))
        }
    }
}

/// Identifies which secret slot a platform store accesses for a given data directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Purpose {
    Sync,
    Logins,
}

impl Purpose {
    #[cfg(all(target_os = "linux", feature = "desktop-profile"))]
    fn attr_key(self) -> &'static str {
        match self {
            Self::Sync => "canopy-sync",
            Self::Logins => "canopy-vault",
        }
    }

    #[cfg(all(target_os = "linux", feature = "desktop-profile"))]
    fn keyring_label(self) -> &'static str {
        match self {
            Self::Sync => "Canopy Sync",
            Self::Logins => "Canopy Safe Storage",
        }
    }

    #[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
    fn file_prefix(self) -> &'static str {
        match self {
            Self::Sync => "sync-vault",
            Self::Logins => "logins-key",
        }
    }
}

#[cfg(any(
    test,
    debug_assertions,
    feature = "gui-smoke",
    feature = "desktop-profile"
))]
pub(crate) fn data_dir_namespace(data_dir: &Path) -> String {
    let canonical = data_dir
        .canonicalize()
        .unwrap_or_else(|_| data_dir.to_path_buf());
    Sha256::digest(canonical.as_os_str().as_encoded_bytes())[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// File-backed secret store for tests and debug runs. Keyed by the canonical data
/// directory hash so copying a data directory does not transfer its binding.
#[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
pub struct FileSecret {
    path: PathBuf,
}

#[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
impl FileSecret {
    pub fn new(data_dir: &Path, purpose: Purpose) -> Self {
        let namespace = data_dir_namespace(data_dir);
        let prefix = purpose.file_prefix();
        Self {
            path: data_dir.join(format!("{prefix}-{namespace}.bin")),
        }
    }

    pub fn for_data_dir(data_dir: &Path) -> Self {
        Self::new(data_dir, Purpose::Sync)
    }
}

#[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
impl SecretStore for FileSecret {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(SecretError::Failed(format!(
                "Could not read secret file: {err}"
            ))),
        }
    }

    fn save(&self, blob: &[u8]) -> Result<(), SecretError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                SecretError::Failed(format!("Could not create secret directory: {err}"))
            })?;
        }
        let tmp = self.path.with_extension("bin.tmp");
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|err| {
                    SecretError::Failed(format!("Could not write secret file: {err}"))
                })?;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(|err| {
                    SecretError::Failed(format!("Could not secure secret file: {err}"))
                })?;
            file.write_all(blob)
                .and_then(|()| file.sync_all())
                .map_err(|err| {
                    SecretError::Failed(format!("Could not write secret file: {err}"))
                })?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp, blob).map_err(|err| {
                SecretError::Failed(format!("Could not write secret file: {err}"))
            })?;
        }
        std::fs::rename(&tmp, &self.path)
            .map_err(|err| SecretError::Failed(format!("Could not replace secret file: {err}")))?;
        Ok(())
    }

    fn clear(&self) -> Result<(), SecretError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(SecretError::Failed(format!(
                "Could not remove secret file: {err}"
            ))),
        }
    }
}

/// Linux Secret Service store keyed by the data directory's canonical hash.
#[cfg(all(target_os = "linux", feature = "desktop-profile"))]
pub struct KeyringSecret {
    namespace: String,
    purpose: Purpose,
}

#[cfg(all(target_os = "linux", feature = "desktop-profile"))]
impl KeyringSecret {
    pub fn new(data_dir: &Path, purpose: Purpose) -> Self {
        Self {
            namespace: data_dir_namespace(data_dir),
            purpose,
        }
    }

    pub fn for_data_dir(data_dir: &Path) -> Self {
        Self::new(data_dir, Purpose::Sync)
    }

    fn attributes(&self) -> [(&str, &str); 2] {
        [
            ("application", "canopy"),
            (self.purpose.attr_key(), self.namespace.as_str()),
        ]
    }
}

#[cfg(all(target_os = "linux", feature = "desktop-profile"))]
impl SecretStore for KeyringSecret {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        crate::key_store::read(&self.attributes())
            .map_err(|()| SecretError::Unavailable("System keyring is unavailable".to_owned()))
    }

    fn save(&self, blob: &[u8]) -> Result<(), SecretError> {
        crate::key_store::write_labeled(self.purpose.keyring_label(), &self.attributes(), blob)
            .map_err(|()| SecretError::Unavailable("System keyring is unavailable".to_owned()))
    }

    fn clear(&self) -> Result<(), SecretError> {
        crate::key_store::delete(&self.attributes())
            .map_err(|()| SecretError::Unavailable("System keyring is unavailable".to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct StubStore {
        load_result: Result<Option<Vec<u8>>, SecretError>,
        saved: Mutex<Vec<Vec<u8>>>,
    }

    impl StubStore {
        fn new(load_result: Result<Option<Vec<u8>>, SecretError>) -> Self {
            Self {
                load_result,
                saved: Mutex::new(Vec::new()),
            }
        }

        fn saved(&self) -> Vec<Vec<u8>> {
            self.saved.lock().unwrap().clone()
        }
    }

    impl SecretStore for StubStore {
        fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
            self.load_result.clone().map(|opt| opt.map(Zeroizing::new))
        }

        fn save(&self, blob: &[u8]) -> Result<(), SecretError> {
            self.saved.lock().unwrap().push(blob.to_vec());
            Ok(())
        }

        fn clear(&self) -> Result<(), SecretError> {
            Ok(())
        }
    }

    #[test]
    fn file_secret_round_trip_and_isolation() {
        let dir = tempfile::tempdir().unwrap();
        let sync_store = FileSecret::for_data_dir(dir.path());
        let logins_store = FileSecret::new(dir.path(), Purpose::Logins);
        let ns = data_dir_namespace(dir.path());

        assert_eq!(
            sync_store.path,
            dir.path().join(format!("sync-vault-{ns}.bin"))
        );
        assert_eq!(
            logins_store.path,
            dir.path().join(format!("logins-key-{ns}.bin"))
        );
        assert_eq!(sync_store.load().unwrap(), None);
        assert_eq!(logins_store.load().unwrap(), None);

        sync_store.save(b"sync-blob").unwrap();
        logins_store.save(b"logins-key").unwrap();

        assert_eq!(
            sync_store.load().unwrap().as_deref().map(Vec::as_slice),
            Some(b"sync-blob".as_slice())
        );
        assert_eq!(
            logins_store.load().unwrap().as_deref().map(Vec::as_slice),
            Some(b"logins-key".as_slice())
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&sync_store.path, &logins_store.path] {
                let mode = std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }
        }

        logins_store.clear().unwrap();
        assert_eq!(logins_store.load().unwrap(), None);
        assert_eq!(
            sync_store.load().unwrap().as_deref().map(Vec::as_slice),
            Some(b"sync-blob".as_slice())
        );
        logins_store.clear().unwrap();
    }

    #[cfg(all(target_os = "linux", feature = "desktop-profile"))]
    #[test]
    fn keyring_secret_preserves_purpose_attributes_and_labels() {
        let dir = tempfile::tempdir().unwrap();
        let ns = data_dir_namespace(dir.path());

        let sync = KeyringSecret::for_data_dir(dir.path());
        assert_eq!(
            sync.attributes(),
            [("application", "canopy"), ("canopy-sync", ns.as_str())]
        );
        assert_eq!(sync.purpose.keyring_label(), "Canopy Sync");

        let logins = KeyringSecret::new(dir.path(), Purpose::Logins);
        assert_eq!(
            logins.attributes(),
            [("application", "canopy"), ("canopy-vault", ns.as_str())]
        );
        assert_eq!(logins.purpose.keyring_label(), "Canopy Safe Storage");
    }

    #[test]
    fn load_or_create_respects_key_need_and_errors() {
        let store = StubStore::new(Ok(None));
        let created = load_or_create(&store, KeyNeed::CreateIfMissing, || {
            Zeroizing::new(vec![9; 32])
        })
        .unwrap();
        assert_eq!(
            created.as_deref().map(Vec::as_slice),
            Some([9; 32].as_slice())
        );
        assert_eq!(store.saved(), vec![vec![9; 32]]);

        let store = StubStore::new(Ok(Some(vec![7; 32])));
        let loaded = load_or_create(&store, KeyNeed::CreateIfMissing, || {
            panic!("must not create when a secret already exists")
        })
        .unwrap();
        assert_eq!(
            loaded.as_deref().map(Vec::as_slice),
            Some([7; 32].as_slice())
        );
        assert!(store.saved().is_empty());

        let store = StubStore::new(Ok(None));
        let missing = load_or_create(&store, KeyNeed::ExistingOnly, || {
            panic!("must not create when ExistingOnly")
        })
        .unwrap();
        assert_eq!(missing, None);
        assert!(store.saved().is_empty());

        let store = StubStore::new(Err(SecretError::Unavailable("locked".into())));
        let err = load_or_create(&store, KeyNeed::CreateIfMissing, || {
            panic!("must not create on read error")
        })
        .unwrap_err();
        assert_eq!(err, SecretError::Unavailable("locked".into()));
        assert!(store.saved().is_empty());

        let store = StubStore::new(Err(SecretError::Failed("io".into())));
        let err = load_or_create(&store, KeyNeed::ExistingOnly, || {
            panic!("must not create on read error")
        })
        .unwrap_err();
        assert_eq!(err, SecretError::Failed("io".into()));
        assert!(store.saved().is_empty());
    }
}
