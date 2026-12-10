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

fn non_empty_env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn xdg_config_home() -> Option<PathBuf> {
    non_empty_env_path("XDG_CONFIG_HOME")
        .or_else(|| non_empty_env_path("HOME").map(|home| home.join(".config")))
}

pub(super) fn standard_chrome_root() -> Option<PathBuf> {
    Some(xdg_config_home()?.join("google-chrome"))
}

pub(super) fn discover_profiles() -> Vec<DiscoveredProfile> {
    let home = non_empty_env_path("HOME");
    let config_home = xdg_config_home();
    discover_profiles_in(home.as_deref(), config_home.as_deref())
}

pub(super) fn discover_profiles_in(
    home: Option<&Path>,
    config_home: Option<&Path>,
) -> Vec<DiscoveredProfile> {
    let mut profiles = Vec::new();
    if let Some(config_home) = config_home {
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
    }

    if let Some(home) = home {
        let firefox_roots = [
            home.join(".mozilla/firefox"),
            home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"),
            home.join("snap/firefox/common/.mozilla/firefox"),
        ];
        let mut firefox_found = Vec::new();
        for (root_idx, root) in firefox_roots.iter().enumerate() {
            collect_firefox_profiles(root, root_idx, &mut firefox_found);
        }
        firefox_found.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.name.cmp(&b.2.name))
                .then_with(|| a.2.path.cmp(&b.2.path))
        });
        profiles.extend(firefox_found.into_iter().map(|(_, _, profile)| profile));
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

fn collect_firefox_profiles(
    root: &Path,
    root_idx: usize,
    out: &mut Vec<(u8, usize, DiscoveredProfile)>,
) {
    if !root.is_dir() {
        return;
    }

    #[derive(Clone, Copy, Eq, PartialEq)]
    enum SectionKind {
        Other,
        Profile,
        Install,
    }

    struct RawProfile {
        name: String,
        path: PathBuf,
        is_default: bool,
    }

    let mut install_defaults = std::collections::HashSet::new();
    let mut raw_profiles = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let canonical_or_self =
        |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

    let ini_path = root.join("profiles.ini");
    if let Ok(ini) = std::fs::read_to_string(&ini_path) {
        let mut section = SectionKind::Other;
        let mut name: Option<String> = None;
        let mut rel_path: Option<String> = None;
        let mut is_relative = true;
        let mut is_default = false;

        let flush = |section: SectionKind,
                     name: &mut Option<String>,
                     rel_path: &mut Option<String>,
                     is_relative: &mut bool,
                     is_default: &mut bool,
                     raw_profiles: &mut Vec<RawProfile>,
                     seen: &mut std::collections::HashSet<PathBuf>| {
            if section == SectionKind::Profile {
                if let Some(raw_path) = rel_path.take() {
                    let path = if *is_relative {
                        root.join(&raw_path)
                    } else {
                        PathBuf::from(&raw_path)
                    };
                    if path.join("places.sqlite").is_file() && seen.insert(canonical_or_self(&path))
                    {
                        let display = name.take().filter(|s| !s.is_empty()).unwrap_or(raw_path);
                        raw_profiles.push(RawProfile {
                            name: display,
                            path,
                            is_default: *is_default,
                        });
                    }
                }
            }
            *name = None;
            *rel_path = None;
            *is_relative = true;
            *is_default = false;
        };

        for line in ini.lines().map(str::trim) {
            if line.starts_with('[') && line.ends_with(']') {
                flush(
                    section,
                    &mut name,
                    &mut rel_path,
                    &mut is_relative,
                    &mut is_default,
                    &mut raw_profiles,
                    &mut seen,
                );
                let header = &line[1..line.len() - 1];
                section = if header.starts_with("Profile") {
                    SectionKind::Profile
                } else if header.starts_with("Install") {
                    SectionKind::Install
                } else {
                    SectionKind::Other
                };
            } else if section == SectionKind::Install {
                if let Some(val) = line.strip_prefix("Default=") {
                    let raw = val.trim();
                    if !raw.is_empty() {
                        let resolved = if Path::new(raw).is_absolute() {
                            PathBuf::from(raw)
                        } else {
                            root.join(raw)
                        };
                        install_defaults.insert(canonical_or_self(&resolved));
                    }
                }
            } else if section == SectionKind::Profile {
                if let Some(val) = line.strip_prefix("Name=") {
                    name = Some(val.trim().to_owned());
                } else if let Some(val) = line.strip_prefix("Path=") {
                    rel_path = Some(val.trim().to_owned());
                } else if let Some(val) = line.strip_prefix("IsRelative=") {
                    is_relative = val.trim() != "0";
                } else if let Some(val) = line.strip_prefix("Default=") {
                    is_default = val.trim() == "1";
                }
            }
        }
        flush(
            section,
            &mut name,
            &mut rel_path,
            &mut is_relative,
            &mut is_default,
            &mut raw_profiles,
            &mut seen,
        );
    }

    for profile in raw_profiles {
        let key = canonical_or_self(&profile.path);
        let priority = if install_defaults.contains(&key) {
            0
        } else if profile.is_default {
            1
        } else {
            2
        };
        out.push((
            priority,
            root_idx,
            DiscoveredProfile {
                browser: BrowserKind::Firefox,
                name: profile.name,
                path: profile.path,
            },
        ));
    }

    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            let key = canonical_or_self(&path);
            if path.is_dir() && path.join("places.sqlite").is_file() && seen.insert(key.clone()) {
                let display = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("default")
                    .to_owned();
                let priority = if install_defaults.contains(&key) {
                    0
                } else {
                    2
                };
                out.push((
                    priority,
                    root_idx,
                    DiscoveredProfile {
                        browser: BrowserKind::Firefox,
                        name: display,
                        path,
                    },
                ));
            }
        }
    }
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
