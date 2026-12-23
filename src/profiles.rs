//! Local browser profiles. The original profile always owns the installation root.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT: &str = "default";
const FILE: &str = "profiles.json";
const COLORS: [u32; 8] = [
    0x62dbb0, 0x93c5fd, 0xcbb1ff, 0xf6be74, 0xffb0c9, 0x77d9e8, 0xbada85, 0xffaa90,
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    id: String,
    name: String,
    color: u32,
}

impl Profile {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn color(&self) -> u32 {
        self.color
    }

    pub fn directory(&self, root: &Path) -> PathBuf {
        if self.id == DEFAULT {
            root.to_owned()
        } else {
            root.join("profiles").join(&self.id)
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Data {
    profiles: Vec<Profile>,
    active: String,
    ask_on_startup: bool,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            profiles: vec![Profile {
                id: DEFAULT.into(),
                name: "Personal".into(),
                color: COLORS[0],
            }],
            active: DEFAULT.into(),
            ask_on_startup: false,
        }
    }
}

pub struct Profiles {
    root: PathBuf,
    data: Data,
}

fn name(input: &str) -> Result<&str> {
    let name = input.trim();
    ensure!(!name.is_empty(), "Enter a profile name.");
    ensure!(name.chars().count() <= 40, "Use at most 40 characters.");
    ensure!(
        !name.chars().any(char::is_control),
        "Use a single line for the profile name."
    );
    Ok(name)
}

fn private_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(e)
            if e.kind() == std::io::ErrorKind::AlreadyExists
                && path.symlink_metadata()?.is_dir() =>
        {
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

impl Profiles {
    pub fn open(root: &Path) -> Result<Self> {
        let data: Data = match fs::read(root.join(FILE)) {
            Ok(raw) => serde_json::from_slice(&raw).context("Could not read the profile list.")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Data::default(),
            Err(e) => return Err(e.into()),
        };
        let mut ids = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for p in &data.profiles {
            ensure!(
                p.id == DEFAULT
                    || ulid::Ulid::from_string(&p.id).is_ok_and(|id| id.to_string() == p.id),
                "Invalid profile ID."
            );
            ensure!(
                ids.insert(p.id.as_str())
                    && names.insert(name(&p.name)?.to_lowercase())
                    && p.color <= 0xffffff,
                "Invalid profile list."
            );
        }
        ensure!(
            ids.contains(DEFAULT) && ids.contains(data.active.as_str()),
            "Missing browser profile."
        );
        if data.profiles.len() > 1 {
            private_dir(&root.join("profiles"))?;
            for p in &data.profiles {
                if p.id != DEFAULT {
                    private_dir(&p.directory(root))?;
                }
            }
        }
        Ok(Self {
            root: root.into(),
            data,
        })
    }

    pub fn entries(&self) -> &[Profile] {
        &self.data.profiles
    }

    pub fn active_index(&self) -> usize {
        self.entries()
            .iter()
            .position(|p| p.id == self.data.active)
            .expect("validated profile")
    }

    pub fn active(&self) -> &Profile {
        &self.entries()[self.active_index()]
    }

    pub fn ask_on_startup(&self) -> bool {
        self.data.ask_on_startup
    }

    fn save(&mut self, data: Data) -> Result<()> {
        crate::atomic_file::write(&self.root.join(FILE), serde_json::to_vec(&data)?)
            .context("Could not save your profile list.")?;
        self.data = data;
        Ok(())
    }

    pub fn set_prompt(&mut self, ask: bool) -> Result<()> {
        self.save(Data {
            ask_on_startup: ask,
            ..self.data.clone()
        })
    }

    pub fn select(&mut self, id: &str) -> Result<()> {
        if self.data.active == id {
            return Ok(());
        }
        ensure!(
            self.entries().iter().any(|p| p.id == id),
            "Unknown profile."
        );
        self.save(Data {
            active: id.into(),
            ..self.data.clone()
        })
    }

    fn unique_name(&self, input: &str, except: Option<&str>) -> Result<String> {
        let name = name(input)?;
        let key = name.to_lowercase();
        ensure!(
            !self
                .entries()
                .iter()
                .any(|p| Some(p.id()) != except && p.name.to_lowercase() == key),
            "A profile with that name already exists."
        );
        Ok(name.to_owned())
    }

    pub fn create(&mut self, input: &str) -> Result<()> {
        let p = Profile {
            id: ulid::Ulid::new().to_string(),
            name: self.unique_name(input, None)?,
            color: COLORS[self.entries().len() % COLORS.len()],
        };
        private_dir(&self.root.join("profiles"))?;
        private_dir(&p.directory(&self.root))?;
        let mut data = self.data.clone();
        data.profiles.push(p);
        self.save(data)
    }

    pub fn rename(&mut self, id: &str, input: &str) -> Result<()> {
        let mut data = self.data.clone();
        let entry = data
            .profiles
            .iter_mut()
            .find(|p| p.id == id)
            .context("Unknown profile.")?;
        entry.name = self.unique_name(input, Some(id))?;
        self.save(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{BookmarkDraft, Browser};

    #[test]
    fn switch_rename_and_reopen_keep_the_original_bookmarks_in_place() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let db = root.join("forest.sqlite3");
        Browser::open(&db)?.add_bookmark(BookmarkDraft::from_input(
            "https://personal.example/",
            "Home",
            None,
        )?)?;
        let mut list = Profiles::open(root)?;
        assert_eq!(list.active().directory(root), root);
        assert!(!list.ask_on_startup());
        list.rename(DEFAULT, "Perso")?;
        list.create(" Work ")?;
        assert_eq!(list.active().name(), "Perso");
        let work = list.entries()[1].clone();
        assert_eq!(work.name(), "Work");
        let path = work.directory(root);
        let mut browser = Browser::open(&path.join("forest.sqlite3"))?;
        assert!(browser.bookmarks()?.is_empty());
        browser.add_bookmark(BookmarkDraft::from_input(
            "https://work.example/",
            "Office",
            None,
        )?)?;
        list.select(work.id())?;
        list.rename(work.id(), "Office")?;
        list.set_prompt(true)?;
        let mut list = Profiles::open(root)?;
        assert!(list.ask_on_startup());
        assert_eq!(list.active().directory(root), path);
        assert_eq!(list.active().name(), "Office");
        list.select(DEFAULT)?;
        let saved = Browser::open(&db)?.bookmarks()?;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].title, "Home");
        Ok(())
    }

    #[test]
    fn a_failed_save_does_not_change_the_active_profile() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let mut list = Profiles::open(root)?;
        list.create("Work")?;
        let work = list.entries()[1].id().to_owned();
        fs::rename(root.join(FILE), root.join("previous"))?;
        fs::create_dir(root.join(FILE))?;
        assert!(list.select(&work).is_err());
        assert_eq!(list.active().id(), DEFAULT);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_link_cannot_point_a_profile_into_another_forest() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let mut list = Profiles::open(root)?;
        list.create("Work")?;
        let path = list.entries()[1].directory(root);
        fs::rename(&path, root.join("original"))?;
        std::os::unix::fs::symlink(root, path)?;
        assert!(Profiles::open(root).is_err());
        Ok(())
    }

    #[test]
    fn invalid_changes_and_corrupt_metadata_never_fall_back_to_another_user() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut list = Profiles::open(dir.path())?;
        list.create("Work")?;
        for input in ["", "   ", "work", "Pers\no", &"a".repeat(41)] {
            assert!(list.create(input).is_err());
        }
        assert!(list.rename(DEFAULT, "WORK").is_err());
        assert!(list.select("absent").is_err());
        let file = dir.path().join(FILE);
        let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&file)?)?;
        data["profiles"][1]["id"] = "../bad".into();
        fs::write(&file, data.to_string())?;
        assert!(Profiles::open(dir.path()).is_err());
        Ok(())
    }
}
