use crate::BrowserError;
use canopy::profiles::Profiles;
use std::path::Path;

#[derive(uniffi::Record)]
pub struct LocalProfile {
    pub id: String,
    pub name: String,
    pub color: u32,
    pub data_dir: String,
}

#[derive(uniffi::Record)]
pub struct ProfileList {
    pub profiles: Vec<LocalProfile>,
    pub active_id: String,
    pub ask_on_startup: bool,
}

fn profiles(
    root: &str,
    change: impl FnOnce(&mut Profiles) -> Result<(), BrowserError>,
) -> Result<ProfileList, BrowserError> {
    let path = Path::new(root);
    let mut list = Profiles::open(path).map_err(|e| BrowserError::Store(e.to_string()))?;
    change(&mut list)?;
    Ok(ProfileList {
        profiles: list
            .entries()
            .iter()
            .map(|p| LocalProfile {
                id: p.id().into(),
                name: p.name().into(),
                color: p.color(),
                data_dir: p.directory(path).to_string_lossy().into_owned(),
            })
            .collect(),
        active_id: list.active().id().into(),
        ask_on_startup: list.ask_on_startup(),
    })
}

#[uniffi::export]
pub fn load_profiles(root: String) -> Result<ProfileList, BrowserError> {
    profiles(&root, |_| Ok(()))
}

#[uniffi::export]
pub fn create_profile(root: String, name: String) -> Result<ProfileList, BrowserError> {
    profiles(&root, |p| {
        p.create(&name)
            .map_err(|e| BrowserError::Input(e.to_string()))
    })
}

#[uniffi::export]
pub fn select_profile(root: String, id: String) -> Result<ProfileList, BrowserError> {
    profiles(&root, |p| {
        p.select(&id)
            .map_err(|e| BrowserError::Store(e.to_string()))
    })
}

#[uniffi::export]
pub fn rename_profile(root: String, id: String, name: String) -> Result<ProfileList, BrowserError> {
    profiles(&root, |p| {
        p.rename(&id, &name)
            .map_err(|e| BrowserError::Input(e.to_string()))
    })
}

#[uniffi::export]
pub fn set_profile_prompt(root: String, ask: bool) -> Result<ProfileList, BrowserError> {
    profiles(&root, |p| {
        p.set_prompt(ask)
            .map_err(|e| BrowserError::Store(e.to_string()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrowserInput, MobileBrowser, SearchEngine, SearchPreset};

    #[test]
    fn selections_round_trip_through_the_android_api() -> Result<(), BrowserError> {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().to_str().unwrap().to_string();
        let original = load_profiles(root.clone())?;
        assert_eq!(original.profiles[0].data_dir, root);
        let work = create_profile(root.clone(), "Work".into())?
            .profiles
            .pop()
            .unwrap();
        assert_ne!(work.data_dir, root);
        let browser = MobileBrowser::open(work.data_dir.clone())?;
        let engine = SearchEngine::Preset {
            preset: SearchPreset::Kagi,
        };
        browser.send(BrowserInput::SetSearchEngine {
            engine: engine.clone(),
        })?;
        drop(browser);
        select_profile(root.clone(), work.id.clone())?;
        rename_profile(root.clone(), work.id.clone(), "Office".into())?;
        set_profile_prompt(root.clone(), true)?;
        let reopened = load_profiles(root.clone())?;
        assert_eq!(reopened.active_id, work.id);
        assert!(reopened.ask_on_startup);
        assert_eq!(reopened.profiles[1].data_dir, work.data_dir);
        let personal = select_profile(root.clone(), original.active_id)?;
        assert_eq!(personal.profiles[0].data_dir, root);
        let search = |dir| -> Result<_, BrowserError> {
            Ok(MobileBrowser::open(dir)?
                .send(BrowserInput::Resume)?
                .frame
                .unwrap()
                .search_engine)
        };
        assert_eq!(search(work.data_dir)?, engine);
        assert_ne!(search(root)?, engine);
        Ok(())
    }
}
