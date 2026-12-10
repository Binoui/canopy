use std::path::{Path, PathBuf};

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use zeroize::Zeroizing;

use super::{BrowserKind, DiscoveredProfile, ImportError};

pub(super) struct ChromeKeys {
    application: &'static str,
    v10: Zeroizing<[u8; 16]>,
    v11: std::cell::OnceCell<Result<Zeroizing<[u8; 16]>, ImportError>>,
}

impl ChromeKeys {
    #[cfg(test)]
    pub(super) fn new() -> Self {
        Self::for_browser(BrowserKind::Chrome)
    }

    pub(super) fn for_browser(browser: BrowserKind) -> Self {
        let application = match browser {
            BrowserKind::Chrome => "chrome",
            BrowserKind::Chromium => "chromium",
            BrowserKind::Brave => "brave",
            BrowserKind::Firefox => "firefox",
        };
        Self {
            application,
            v10: derive(b"peanuts"),
            v11: std::cell::OnceCell::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn with_v11_password(password: &[u8]) -> Self {
        let keys = Self::new();
        let _ = keys.v11.set(Ok(derive(password)));
        keys
    }

    pub(super) fn decrypt(&self, value: &[u8]) -> Result<Zeroizing<Vec<u8>>, ImportError> {
        let key = match value.get(..3) {
            Some(b"v10") => &self.v10,
            Some(b"v11") => self
                .v11
                .get_or_init(|| {
                    let password = crate::key_store::read(&[("application", self.application)])
                        .map_err(|_| ImportError::KeyringUnavailable)?
                        .ok_or(ImportError::KeyringUnavailable)?;
                    Ok(derive(&password))
                })
                .as_ref()
                .map_err(|e| *e)?,
            _ => return Err(ImportError::Undecryptable),
        };
        let mut bytes = Zeroizing::new(value[3..].to_vec());
        let plain = cbc::Decryptor::<aes::Aes128>::new((&**key).into(), (&[b' '; 16]).into())
            .decrypt_padded_mut::<Pkcs7>(&mut bytes)
            .map_err(|_| ImportError::Undecryptable)?;
        let len = plain.len();
        bytes.truncate(len);
        Ok(bytes)
    }
}

pub(super) fn discover_profiles() -> Vec<DiscoveredProfile> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    discover_profiles_in(&home, &config_home)
}

pub(super) fn discover_profiles_in(home: &Path, config_home: &Path) -> Vec<DiscoveredProfile> {
    let mut profiles = Vec::new();
    let chromium_roots = [
        (BrowserKind::Chrome, config_home.join("google-chrome")),
        (BrowserKind::Chromium, config_home.join("chromium")),
        (
            BrowserKind::Brave,
            config_home.join("BraveSoftware/Brave-Browser"),
        ),
    ];
    for (browser, root) in chromium_roots {
        collect_chromium_profiles(browser, &root, &mut profiles);
    }

    let firefox_roots = [
        home.join(".mozilla/firefox"),
        home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"),
        home.join("snap/firefox/common/.mozilla/firefox"),
    ];
    for root in firefox_roots {
        collect_firefox_profiles(&root, &mut profiles);
    }

    profiles
}

fn collect_chromium_profiles(browser: BrowserKind, root: &Path, out: &mut Vec<DiscoveredProfile>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name != "Default" && !name.starts_with("Profile ") {
            continue;
        }
        let has_data = ["History", "Bookmarks", "Cookies", "Login Data"]
            .iter()
            .any(|file| path.join(file).is_file());
        if has_data {
            found.push(DiscoveredProfile {
                browser,
                name: name.to_owned(),
                path,
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    out.extend(found);
}

fn collect_firefox_profiles(root: &Path, out: &mut Vec<DiscoveredProfile>) {
    if !root.is_dir() {
        return;
    }
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let ini_path = root.join("profiles.ini");
    if let Ok(ini) = std::fs::read_to_string(&ini_path) {
        let mut name: Option<String> = None;
        let mut rel_path: Option<String> = None;
        let mut is_relative = true;
        let flush = |name: &mut Option<String>,
                     rel_path: &mut Option<String>,
                     is_relative: &mut bool,
                     found: &mut Vec<DiscoveredProfile>,
                     seen: &mut std::collections::HashSet<PathBuf>| {
            if let Some(raw_path) = rel_path.take() {
                let path = if *is_relative {
                    root.join(&raw_path)
                } else {
                    PathBuf::from(&raw_path)
                };
                if path.join("places.sqlite").is_file() && seen.insert(path.clone()) {
                    let display = name.take().filter(|s| !s.is_empty()).unwrap_or(raw_path);
                    found.push(DiscoveredProfile {
                        browser: BrowserKind::Firefox,
                        name: display,
                        path,
                    });
                }
            }
            *name = None;
            *is_relative = true;
        };
        for line in ini.lines().map(str::trim) {
            if line.starts_with('[') && line.ends_with(']') {
                flush(
                    &mut name,
                    &mut rel_path,
                    &mut is_relative,
                    &mut found,
                    &mut seen,
                );
            } else if let Some(val) = line.strip_prefix("Name=") {
                name = Some(val.trim().to_owned());
            } else if let Some(val) = line.strip_prefix("Path=") {
                rel_path = Some(val.trim().to_owned());
            } else if let Some(val) = line.strip_prefix("IsRelative=") {
                is_relative = val.trim() != "0";
            }
        }
        flush(
            &mut name,
            &mut rel_path,
            &mut is_relative,
            &mut found,
            &mut seen,
        );
    }

    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && path.join("places.sqlite").is_file() && seen.insert(path.clone()) {
                let display = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("default")
                    .to_owned();
                found.push(DiscoveredProfile {
                    browser: BrowserKind::Firefox,
                    name: display,
                    path,
                });
            }
        }
    }

    found.sort_by(|a, b| a.name.cmp(&b.name));
    out.extend(found);
}

fn derive(password: &[u8]) -> Zeroizing<[u8; 16]> {
    let mut key = Zeroizing::new([0; 16]);
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password, b"saltysalt", 1, &mut *key);
    key
}

#[cfg(test)]
pub(super) fn encrypt(password: &[u8], tag: &[u8], plaintext: &[u8]) -> Vec<u8> {
    use aes::cipher::BlockEncryptMut;
    let key = derive(password);
    let mut out = tag.to_vec();
    out.extend(
        cbc::Encryptor::<aes::Aes128>::new((&*key).into(), (&[b' '; 16]).into())
            .encrypt_padded_vec_mut::<Pkcs7>(plaintext),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linux_versions_and_redaction() {
        let keys = ChromeKeys::with_v11_password(b"fake-storage");
        for (password, tag) in [
            (b"peanuts".as_slice(), b"v10"),
            (b"fake-storage".as_slice(), b"v11"),
        ] {
            let encrypted = encrypt(password, tag, b"fake-password");
            let secret =
                crate::secret::Secret::from_utf8(keys.decrypt(&encrypted).unwrap()).unwrap();
            assert!(secret.expose() == "fake-password");
            assert!(!format!("{secret:?}").contains("fake-password"));
        }
    }
}
