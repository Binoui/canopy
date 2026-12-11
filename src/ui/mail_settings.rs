use std::{
    cell::RefCell,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde_json::{json, Value};

use crate::mail::helper::{is_valid_helper_spec, label_for_spec};

const FILE: &str = "mail-settings";
const LEGACY_POPUP_FILE: &str = "mail-popup";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GmailMode {
    #[default]
    Auto,
    On,
    Off,
}

impl GmailMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "on",
            Self::Off => "off",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "auto" => Some(Self::Auto),
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::On => "Gmail",
            Self::Off => "Off",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MailSettings {
    pub gmail: GmailMode,
    pub gmail_seen: bool,
    pub helpers: Vec<String>,
}

impl MailSettings {
    pub fn gmail_active(&self) -> bool {
        matches!(self.gmail, GmailMode::On)
            || (matches!(self.gmail, GmailMode::Auto) && self.gmail_seen)
    }

    pub fn summary(&self) -> String {
        if self.helpers.is_empty() {
            return self.gmail.summary().to_owned();
        }
        let helper_part = if self.helpers.len() == 1 {
            label_for_spec(&self.helpers[0])
        } else {
            format!("{} helpers", self.helpers.len())
        };
        if self.gmail == GmailMode::Off {
            helper_part
        } else {
            format!("{} + {helper_part}", self.gmail.summary())
        }
    }

    fn parse(value: Value) -> Option<Self> {
        if value["version"].as_u64()? != 1 {
            return None;
        }
        let gmail = GmailMode::parse(value.get("gmail")?.as_str()?)?;
        let gmail_seen = value.get("gmailSeen")?.as_bool()?;
        let mut helpers = Vec::new();
        if let Some(raw_helpers) = value.get("helpers") {
            let items = raw_helpers.as_array()?;
            for item in items {
                let name = item.as_str()?;
                if is_valid_helper_spec(name) {
                    helpers.push(name.to_owned());
                }
            }
            helpers.sort();
            helpers.dedup();
        }
        Some(Self {
            gmail,
            gmail_seen,
            helpers,
        })
    }
}

pub fn configure_helpers(directory: &Path, name: Option<&str>) -> Result<MailSettings> {
    let setting = Setting::load(directory);
    match name {
        Some(name) => setting.set_helper_enabled(name, true),
        None => setting.clear_helpers(),
    }
}

pub(super) struct Setting {
    path: PathBuf,
    settings: RefCell<MailSettings>,
}

impl Setting {
    pub fn load(directory: &Path) -> Self {
        let path = directory.join(FILE);
        let settings = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .ok()
                .and_then(MailSettings::parse)
                .unwrap_or_default(),
            Err(err) if err.kind() == ErrorKind::NotFound => {
                if directory.join(LEGACY_POPUP_FILE).exists() {
                    MailSettings {
                        gmail: GmailMode::Auto,
                        gmail_seen: true,
                        helpers: vec![],
                    }
                } else {
                    MailSettings::default()
                }
            }
            Err(_) => MailSettings::default(),
        };
        Self {
            path,
            settings: RefCell::new(settings),
        }
    }

    pub fn get(&self) -> MailSettings {
        self.settings.borrow().clone()
    }

    pub fn set_gmail(&self, gmail: GmailMode) -> Result<MailSettings> {
        let mut next = self.settings.borrow().clone();
        if next.gmail != gmail {
            next.gmail = gmail;
            self.save(&next).context("Could not save mail settings.")?;
            *self.settings.borrow_mut() = next.clone();
        }
        Ok(next)
    }

    pub fn set_helper_enabled(&self, name: &str, enabled: bool) -> Result<MailSettings> {
        let mut next = self.settings.borrow().clone();
        let changed = if enabled {
            if is_valid_helper_spec(name) && !next.helpers.iter().any(|h| h == name) {
                next.helpers.push(name.to_owned());
                next.helpers.sort();
                true
            } else {
                false
            }
        } else {
            let before = next.helpers.len();
            next.helpers.retain(|h| h != name);
            next.helpers.len() != before
        };
        if changed {
            self.save(&next).context("Could not save mail settings.")?;
            *self.settings.borrow_mut() = next.clone();
        }
        Ok(next)
    }

    pub fn clear_helpers(&self) -> Result<MailSettings> {
        let mut next = self.settings.borrow().clone();
        if !next.helpers.is_empty() {
            next.helpers.clear();
            self.save(&next).context("Could not save mail settings.")?;
            *self.settings.borrow_mut() = next.clone();
        }
        Ok(next)
    }

    pub fn mark_gmail_seen(&self) -> Result<bool> {
        let mut next = self.settings.borrow().clone();
        if next.gmail_seen {
            return Ok(false);
        }
        next.gmail_seen = true;
        self.save(&next).context("Could not save mail settings.")?;
        *self.settings.borrow_mut() = next;
        Ok(true)
    }

    fn save(&self, settings: &MailSettings) -> std::io::Result<()> {
        let value = json!({
            "version": 1,
            "gmail": settings.gmail.name(),
            "gmailSeen": settings.gmail_seen,
            "helpers": settings.helpers,
        });
        crate::atomic_file::write(&self.path, value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_profile_defaults_to_inactive_auto() {
        let directory = tempfile::tempdir().unwrap();
        let setting = Setting::load(directory.path());
        assert_eq!(
            setting.get(),
            MailSettings {
                gmail: GmailMode::Auto,
                gmail_seen: false,
                helpers: vec![],
            }
        );
        assert!(!setting.get().gmail_active());
        assert_eq!(setting.get().summary(), "Auto");
    }

    #[test]
    fn existing_mail_popup_migrates_to_active_auto() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(
            directory.path().join(LEGACY_POPUP_FILE),
            br#"{"version":1,"openedAt":160000,"newAfter":100000}"#,
        )
        .unwrap();
        let setting = Setting::load(directory.path());
        assert_eq!(
            setting.get(),
            MailSettings {
                gmail: GmailMode::Auto,
                gmail_seen: true,
                helpers: vec![],
            }
        );
        assert!(setting.get().gmail_active());
        assert_eq!(setting.get().summary(), "Auto");
    }

    #[test]
    fn modes_and_gmail_seen_persist_and_compute_active_state() {
        let directory = tempfile::tempdir().unwrap();
        let setting = Setting::load(directory.path());

        let on = setting.set_gmail(GmailMode::On).unwrap();
        assert!(on.gmail_active());
        assert_eq!(on.summary(), "Gmail");
        assert_eq!(Setting::load(directory.path()).get(), on);

        let off = setting.set_gmail(GmailMode::Off).unwrap();
        assert!(!off.gmail_active());
        assert_eq!(off.summary(), "Off");
        assert_eq!(Setting::load(directory.path()).get(), off);

        let auto = setting.set_gmail(GmailMode::Auto).unwrap();
        assert!(!auto.gmail_active());
        assert!(setting.mark_gmail_seen().unwrap());
        assert!(!setting.mark_gmail_seen().unwrap());
        assert!(setting.get().gmail_active());
        assert_eq!(
            Setting::load(directory.path()).get(),
            MailSettings {
                gmail: GmailMode::Auto,
                gmail_seen: true,
                helpers: vec![],
            }
        );

        let off_after_seen = setting.set_gmail(GmailMode::Off).unwrap();
        assert!(!off_after_seen.gmail_active());
        assert!(off_after_seen.gmail_seen);
    }

    #[test]
    fn corrupt_or_unreadable_file_falls_back_to_default() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join(LEGACY_POPUP_FILE), b"{}").unwrap();
        let path = directory.path().join(FILE);

        fs::create_dir(&path).unwrap();
        assert_eq!(
            Setting::load(directory.path()).get(),
            MailSettings::default()
        );
        fs::remove_dir(&path).unwrap();

        for bytes in [
            &b"broken"[..],
            br#"{"version":2,"gmail":"on","gmailSeen":true}"#,
            br#"{"version":1,"gmail":"unknown","gmailSeen":true}"#,
            br#"{"version":1,"gmail":"on"}"#,
            br#"{"version":1,"gmail":"on","gmailSeen":"yes"}"#,
        ] {
            fs::write(&path, bytes).unwrap();
            assert_eq!(
                Setting::load(directory.path()).get(),
                MailSettings::default(),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
    }

    #[test]
    fn failed_save_preserves_in_memory_state() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let setting = Setting::load(directory.path());
        setting.set_gmail(GmailMode::On).unwrap();

        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o500)).unwrap();
        let err_mode = setting.set_gmail(GmailMode::Off);
        let err_seen = setting.mark_gmail_seen();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();

        assert!(err_mode.is_err());
        assert!(err_seen.is_err());
        assert_eq!(
            setting.get(),
            MailSettings {
                gmail: GmailMode::On,
                gmail_seen: false,
                helpers: vec![],
            }
        );
        assert_eq!(
            Setting::load(directory.path()).get(),
            MailSettings {
                gmail: GmailMode::On,
                gmail_seen: false,
                helpers: vec![],
            }
        );
    }

    #[test]
    fn helpers_persist_load_legacy_v1_and_format_summary() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(
            directory.path().join(FILE),
            br#"{"version":1,"gmail":"on","gmailSeen":true}"#,
        )
        .unwrap();
        let setting = Setting::load(directory.path());
        assert_eq!(setting.get().helpers, Vec::<String>::new());

        let with_one = setting.set_helper_enabled("fastmail", true).unwrap();
        assert_eq!(with_one.helpers, vec!["fastmail".to_owned()]);
        assert_eq!(with_one.summary(), "Gmail + Fastmail");

        let with_two = setting.set_helper_enabled("demo", true).unwrap();
        assert_eq!(
            with_two.helpers,
            vec!["demo".to_owned(), "fastmail".to_owned()]
        );
        assert_eq!(with_two.summary(), "Gmail + 2 helpers");

        let gmail_off = setting.set_gmail(GmailMode::Off).unwrap();
        assert_eq!(gmail_off.summary(), "2 helpers");

        let one_left = setting.set_helper_enabled("demo", false).unwrap();
        assert_eq!(one_left.helpers, vec!["fastmail".to_owned()]);
        assert_eq!(one_left.summary(), "Fastmail");
        assert_eq!(Setting::load(directory.path()).get(), one_left);

        let cleared = configure_helpers(directory.path(), None).unwrap();
        assert!(cleared.helpers.is_empty());
        assert_eq!(cleared.summary(), "Off");

        let added = configure_helpers(directory.path(), Some("jmap")).unwrap();
        assert_eq!(added.helpers, vec!["jmap".to_owned()]);
    }
}
