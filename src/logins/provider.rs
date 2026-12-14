use std::path::Path;

use anyhow::Result;

const PROVIDER_FILE: &str = "login-helper";

/// The password provider recorded in the data folder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConfiguredProvider {
    Vault,
    Off,
    Helper(String),
}

/// Returns the Canopy vault when the preference is missing or empty.
pub fn configured(data_dir: &Path) -> ConfiguredProvider {
    let Ok(raw) = std::fs::read_to_string(data_dir.join(PROVIDER_FILE)) else {
        return ConfiguredProvider::Vault;
    };
    match raw.trim() {
        "" => ConfiguredProvider::Vault,
        "off" => ConfiguredProvider::Off,
        name => ConfiguredProvider::Helper(name.to_owned()),
    }
}

/// Records the password provider in the data folder.
pub fn configure(data_dir: &Path, provider: &ConfiguredProvider) -> Result<()> {
    let path = data_dir.join(PROVIDER_FILE);
    match provider {
        ConfiguredProvider::Vault => {
            if path.exists() {
                std::fs::remove_file(path)?;
            }
        }
        ConfiguredProvider::Off => crate::atomic_file::write(&path, "off\n")?,
        ConfiguredProvider::Helper(name) => crate::atomic_file::write(&path, format!("{name}\n"))?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_provider_is_remembered_in_the_data_folder() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(configured(directory.path()), ConfiguredProvider::Vault);

        configure(directory.path(), &ConfiguredProvider::Helper("pass".into())).unwrap();
        assert_eq!(
            configured(directory.path()),
            ConfiguredProvider::Helper("pass".into())
        );

        configure(directory.path(), &ConfiguredProvider::Off).unwrap();
        assert_eq!(configured(directory.path()), ConfiguredProvider::Off);
        assert_eq!(
            std::fs::read_to_string(directory.path().join(PROVIDER_FILE)).unwrap(),
            "off\n"
        );

        configure(directory.path(), &ConfiguredProvider::Vault).unwrap();
        assert_eq!(configured(directory.path()), ConfiguredProvider::Vault);
        assert!(!directory.path().join(PROVIDER_FILE).exists());

        std::fs::write(directory.path().join(PROVIDER_FILE), "  \n").unwrap();
        assert_eq!(configured(directory.path()), ConfiguredProvider::Vault);
    }
}
