use crate::window_layout::ChromeMode;
use anyhow::{Context, Result};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
};

const FILE: &str = "chrome-mode";

pub(super) struct Setting {
    directory: PathBuf,
    mode: Cell<ChromeMode>,
}

impl Setting {
    pub fn load(directory: &Path) -> Self {
        let mode = std::fs::read_to_string(directory.join(FILE))
            .ok()
            .and_then(|s| ChromeMode::parse(s.trim()))
            .unwrap_or_default();
        Self {
            directory: directory.to_owned(),
            mode: Cell::new(mode),
        }
    }

    pub fn get(&self) -> ChromeMode {
        self.mode.get()
    }

    pub fn save(&self, mode: ChromeMode) -> Result<()> {
        crate::atomic_file::write(&self.directory.join(FILE), format!("{}\n", mode.as_str()))
            .context("Could not save the chrome layout mode")?;
        self.mode.set(mode);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_unreadable_and_unknown_choices_default_to_left() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Setting::load(dir.path()).get(), ChromeMode::Left);
        std::fs::create_dir(dir.path().join(FILE)).unwrap();
        assert_eq!(Setting::load(dir.path()).get(), ChromeMode::Left);
        std::fs::remove_dir(dir.path().join(FILE)).unwrap();
        for text in [b"unknown".as_slice(), b"\xff"] {
            std::fs::write(dir.path().join(FILE), text).unwrap();
            assert_eq!(Setting::load(dir.path()).get(), ChromeMode::Left);
        }
    }

    #[test]
    fn choice_round_trips_and_failed_save_keeps_previous_choice() {
        let dir = tempfile::tempdir().unwrap();
        let setting = Setting::load(dir.path());
        for mode in [ChromeMode::Top, ChromeMode::Left] {
            setting.save(mode).unwrap();
            assert_eq!(setting.get(), mode);
            assert_eq!(Setting::load(dir.path()).get(), mode);
        }
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let err = setting.save(ChromeMode::Top);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(err.is_err());
        assert_eq!(setting.get(), ChromeMode::Left);
        assert_eq!(Setting::load(dir.path()).get(), ChromeMode::Left);
    }
}
