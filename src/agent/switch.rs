use anyhow::{Context, Result};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
};

const FILE: &str = "agent-writes";

/// Settings → Let agents change trees. Off unless the `agent-writes` file in the data
/// folder holds exactly `on`.
///
/// The file is read once, at start, and only the Settings row changes the value after
/// that. A program that writes the file changes nothing until the owner starts Canopy again.
pub struct Switch {
    directory: PathBuf,
    on: Cell<bool>,
}

impl Switch {
    pub fn load(directory: &Path) -> Self {
        let on = std::fs::read_to_string(directory.join(FILE)).is_ok_and(|text| text == "on");
        Self {
            directory: directory.to_owned(),
            on: Cell::new(on),
        }
    }

    pub fn on(&self) -> bool {
        self.on.get()
    }

    pub fn set(&self, on: bool) -> Result<()> {
        crate::atomic_file::write(&self.directory.join(FILE), if on { "on" } else { "off" })
            .context("Could not save whether agents may change trees")?;
        self.on.set(on);
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_off_unless_the_file_holds_exactly_on() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!Switch::load(dir.path()).on());
        for text in [&b"off"[..], b"", b"on\n", b" on", b"ON", b"true", b"\xff"] {
            std::fs::write(dir.path().join(FILE), text).unwrap();
            assert!(!Switch::load(dir.path()).on(), "{text:?}");
        }
        std::fs::remove_file(dir.path().join(FILE)).unwrap();
        std::fs::create_dir(dir.path().join(FILE)).unwrap();
        assert!(!Switch::load(dir.path()).on());
    }

    #[test]
    fn the_switch_survives_a_restart_and_a_failed_save_keeps_its_value() {
        let dir = tempfile::tempdir().unwrap();
        let switch = Switch::load(dir.path());
        switch.set(true).unwrap();
        assert!(switch.on());
        assert!(Switch::load(dir.path()).on());
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let err = switch.set(false);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(err.is_err());
        assert!(switch.on());
        switch.set(false).unwrap();
        assert!(!switch.on());
        assert!(!Switch::load(dir.path()).on());
    }

    #[test]
    fn writing_the_file_while_canopy_runs_changes_nothing_until_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let running = Switch::load(dir.path());
        std::fs::write(dir.path().join(FILE), "on").unwrap();
        assert!(!running.on());
        assert!(Switch::load(dir.path()).on());
    }
}
