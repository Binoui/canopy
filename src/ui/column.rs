use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::window_layout::ColumnRest;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnIntent {
    SetRest(ColumnRest),
}

pub(super) struct WindowColumn {
    path: PathBuf,
    rest: ColumnRest,
}

impl WindowColumn {
    pub(super) fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("column");
        let rest = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| ColumnRest::parse(text.trim()))
            .unwrap_or_default();
        Self { path, rest }
    }

    pub(super) fn rest(&self) -> ColumnRest {
        self.rest
    }

    pub(super) fn set_rest(&mut self, rest: ColumnRest) -> Result<()> {
        if rest != self.rest() {
            crate::atomic_file::write(&self.path, format!("{}\n", rest.as_str()))
                .context("Could not save the Column setting")?;
            self.rest = rest;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_invalid_preferences_default_to_rail() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(WindowColumn::load(dir.path()).rest(), ColumnRest::Rail);
        for contents in [b"unknown".as_slice(), b"\xff"] {
            std::fs::write(dir.path().join("column"), contents).unwrap();
            assert_eq!(WindowColumn::load(dir.path()).rest(), ColumnRest::Rail);
        }
    }

    #[test]
    fn preference_survives_restart_and_a_failed_write_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path());
        for rest in [ColumnRest::Open, ColumnRest::Hidden, ColumnRest::Rail] {
            column.set_rest(rest).unwrap();
            assert_eq!(WindowColumn::load(dir.path()).rest(), rest);
        }
        std::fs::create_dir(dir.path().join("column.tmp")).unwrap();
        assert!(column.set_rest(ColumnRest::Open).is_err());
        assert_eq!(column.rest(), ColumnRest::Rail);
        assert_eq!(WindowColumn::load(dir.path()).rest(), ColumnRest::Rail);
    }
}
