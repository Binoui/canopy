use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};

const PREFERRED: &str = "gpui-default-profile";
const FOREST: &str = "forest.sqlite3";
const GPUI_FOREST: &str = "gpui.sqlite3";

#[derive(Debug)]
pub struct Profile {
    dir: PathBuf,
    database: &'static str,
    remember: bool,
}

impl Profile {
    pub fn default_in(home: &Path) -> Result<Self> {
        let standard = home.join("canopy");
        let previous = home.join("canopy-gpui");
        let preferred = exists(&previous.join(PREFERRED))?;
        if !preferred && let Some(profile) = Self::existing(&standard)? {
            return Ok(profile);
        }
        if let Some(mut profile) = Self::existing(&previous)? {
            profile.remember = !preferred;
            return Ok(profile);
        }
        ensure!(
            !preferred,
            "The preferred Canopy profile is missing from {}. Use --data-dir to choose a profile.",
            previous.display()
        );
        Self::in_directory(standard)
    }

    pub fn remember_default(&self) -> Result<()> {
        if self.remember {
            let marker = self.dir.join(PREFERRED);
            match std::fs::File::create_new(&marker) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && marker.is_file() => {}
                Err(e) => return Err(e).context("Could not remember the default Canopy profile"),
            }
        }
        Ok(())
    }

    pub fn in_directory(dir: PathBuf) -> Result<Self> {
        ensure!(
            !dir.as_os_str().is_empty(),
            "Use a nonempty profile directory"
        );
        Ok(Self::existing(&dir)?.unwrap_or(Self {
            dir,
            database: FOREST,
            remember: false,
        }))
    }

    fn existing(dir: &Path) -> Result<Option<Self>> {
        for database in [FOREST, GPUI_FOREST] {
            if exists(&dir.join(database))? {
                return Ok(Some(Self {
                    dir: dir.to_owned(),
                    database,
                    remember: false,
                }));
            }
        }
        Ok(None)
    }

    pub fn directory(&self) -> &Path {
        &self.dir
    }

    pub fn database(&self) -> PathBuf {
        self.dir.join(self.database)
    }
}

fn exists(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => {
            ensure!(
                path.is_file(),
                "Cannot open the profile database at {}",
                path.display()
            );
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("Cannot inspect {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn fresh_gtk_and_previous_gpui_profiles_keep_their_own_files() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let gtk = root.join("canopy/forest.sqlite3");
        let previous = root.join("canopy-gpui/gpui.sqlite3");
        assert_eq!(Profile::default_in(root)?.database(), gtk);
        assert!(!root.join("canopy").exists());

        fs::create_dir(root.join("canopy-gpui"))?;
        fs::write(&previous, "previous")?;
        assert_eq!(Profile::default_in(root)?.database(), previous);
        fs::create_dir(root.join("canopy"))?;
        fs::write(&gtk, "gtk")?;
        for _ in 0..2 {
            assert_eq!(Profile::default_in(root)?.database(), gtk);
            let custom = Profile::in_directory(root.join("canopy-gpui"))?;
            assert_eq!(custom.directory(), root.join("canopy-gpui"));
            assert_eq!(custom.database(), previous);
        }
        assert_eq!(fs::read(&previous)?, b"previous");
        assert_eq!(fs::read(&gtk)?, b"gtk");
        Ok(())
    }

    #[test]
    fn opening_the_gtk_fallback_later_does_not_change_the_default() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let dir = root.join("canopy-gpui");
        fs::create_dir(&dir)?;
        fs::write(dir.join(GPUI_FOREST), "gpui")?;
        Profile::in_directory(dir.clone())?.remember_default()?;
        assert!(!dir.join(PREFERRED).exists());

        let first = Profile::default_in(root)?;
        assert!(!dir.join(PREFERRED).exists());
        first.remember_default()?;
        first.remember_default()?;
        let gtk = root.join("canopy");
        fs::create_dir(&gtk)?;
        fs::write(gtk.join(FOREST), "gtk")?;
        assert_eq!(Profile::default_in(root)?.directory(), dir);
        assert_eq!(Profile::in_directory(gtk.clone())?.directory(), gtk);
        fs::remove_file(dir.join(GPUI_FOREST))?;
        assert!(Profile::default_in(root).is_err());
        Ok(())
    }

    #[test]
    fn custom_paths_never_search_siblings_or_replace_an_unreadable_forest() -> Result<()> {
        let home = tempfile::tempdir()?;
        let dir = home.path().join("custom");
        fs::create_dir(&dir)?;
        let open = || Profile::in_directory(dir.clone());
        assert_eq!(open()?.database(), dir.join(FOREST));
        fs::write(dir.join(GPUI_FOREST), "old")?;
        assert_eq!(open()?.database(), dir.join(GPUI_FOREST));
        fs::create_dir(dir.join(FOREST))?;
        assert!(open().is_err());
        assert!(Profile::in_directory(PathBuf::new()).is_err());
        Ok(())
    }
}
