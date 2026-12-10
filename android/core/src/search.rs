use canopy::address;

use crate::BrowserError;

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum SearchPreset {
    DuckDuckGo,
    Google,
    Kagi,
    Brave,
    Startpage,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum SearchEngine {
    Preset { preset: SearchPreset },
    Custom { template: String },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SearchPresetInfo {
    pub preset: SearchPreset,
    pub label: String,
    pub template: String,
}

#[uniffi::export]
pub fn search_presets() -> Vec<SearchPresetInfo> {
    address::SearchPreset::ALL
        .into_iter()
        .map(|preset| SearchPresetInfo {
            preset: preset.into(),
            label: preset.label().to_owned(),
            template: preset.template().to_owned(),
        })
        .collect()
}

#[uniffi::export]
pub fn search_engine_label(engine: SearchEngine) -> String {
    match engine.parse() {
        Ok(parsed) => parsed.label(),
        Err(_) => "Custom".to_owned(),
    }
}

#[uniffi::export]
pub fn validate_custom_search_template(template: String) -> Result<String, BrowserError> {
    address::CustomSearchTemplate::parse(&template)
        .map(|parsed| parsed.as_str().to_owned())
        .map_err(|error| BrowserError::Input(error.to_string()))
}

impl SearchEngine {
    pub(crate) fn parse(self) -> Result<address::SearchEngine, BrowserError> {
        match self {
            Self::Preset { preset } => Ok(address::SearchEngine::Preset(preset.into())),
            Self::Custom { template } => address::CustomSearchTemplate::parse(&template)
                .map(address::SearchEngine::Custom)
                .map_err(|error| BrowserError::Input(error.to_string())),
        }
    }
}

impl From<SearchPreset> for address::SearchPreset {
    fn from(preset: SearchPreset) -> Self {
        match preset {
            SearchPreset::DuckDuckGo => Self::DuckDuckGo,
            SearchPreset::Google => Self::Google,
            SearchPreset::Kagi => Self::Kagi,
            SearchPreset::Brave => Self::Brave,
            SearchPreset::Startpage => Self::Startpage,
        }
    }
}

impl From<address::SearchPreset> for SearchPreset {
    fn from(preset: address::SearchPreset) -> Self {
        match preset {
            address::SearchPreset::DuckDuckGo => Self::DuckDuckGo,
            address::SearchPreset::Google => Self::Google,
            address::SearchPreset::Kagi => Self::Kagi,
            address::SearchPreset::Brave => Self::Brave,
            address::SearchPreset::Startpage => Self::Startpage,
        }
    }
}

impl From<address::SearchEngine> for SearchEngine {
    fn from(engine: address::SearchEngine) -> Self {
        match engine {
            address::SearchEngine::Preset(preset) => Self::Preset {
                preset: preset.into(),
            },
            address::SearchEngine::Custom(custom) => Self::Custom {
                template: custom.as_str().to_owned(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AddressScope, BrowserInput, EngineEffect, MobileBrowser, OmniboxPick, OmniboxQuery,
        Operation,
    };

    #[test]
    fn mobile_browser_persists_search_engine_and_rejects_invalid_custom_templates() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();

        let browser = MobileBrowser::open(data_dir.clone()).unwrap();
        let initial = browser.send(BrowserInput::Resume).unwrap();
        assert_eq!(
            initial.frame.unwrap().search_engine,
            SearchEngine::Preset {
                preset: SearchPreset::DuckDuckGo,
            }
        );

        let err = browser
            .send(BrowserInput::SetSearchEngine {
                engine: SearchEngine::Custom {
                    template: "http://example.org/?q=%s".into(),
                },
            })
            .unwrap_err();
        assert!(matches!(err, BrowserError::Input(_)));

        let kagi_update = browser
            .send(BrowserInput::SetSearchEngine {
                engine: SearchEngine::Preset {
                    preset: SearchPreset::Kagi,
                },
            })
            .unwrap();
        assert_eq!(
            kagi_update.frame.unwrap().search_engine,
            SearchEngine::Preset {
                preset: SearchPreset::Kagi,
            }
        );

        let custom = SearchEngine::Custom {
            template: "https://search.example.org/q?hl=en&s=%s".into(),
        };
        let custom_update = browser
            .send(BrowserInput::SetSearchEngine {
                engine: custom.clone(),
            })
            .unwrap();
        assert_eq!(custom_update.frame.unwrap().search_engine, custom);

        let reopened = MobileBrowser::open(data_dir).unwrap();
        let resumed = reopened.send(BrowserInput::Resume).unwrap();
        assert_eq!(resumed.frame.unwrap().search_engine, custom);

        let omnibox = reopened
            .omnibox(OmniboxQuery {
                text: "rust + trees".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let Some(OmniboxPick::Navigate { url, .. }) = omnibox.default_pick else {
            panic!("expected navigate pick for search query");
        };
        assert_eq!(
            url,
            "https://search.example.org/q?hl=en&s=rust%20%2B%20trees"
        );

        let address_update = reopened
            .send(BrowserInput::Address {
                text: "canopy browser".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let loaded = address_update
            .engine
            .iter()
            .find_map(|effect| match effect {
                EngineEffect::Issue {
                    operation: Operation::LoadUrl { url },
                    ..
                } => Some(url.as_str()),
                _ => None,
            })
            .expect("address search loads configured engine URL");
        assert_eq!(
            loaded,
            "https://search.example.org/q?hl=en&s=canopy%20browser"
        );
    }

    #[test]
    fn exported_search_helpers_report_presets_labels_and_validation() {
        assert_eq!(search_presets().len(), 5);
        assert_eq!(
            search_engine_label(SearchEngine::Preset {
                preset: SearchPreset::Brave,
            }),
            "Brave"
        );
        assert_eq!(
            search_engine_label(SearchEngine::Custom {
                template: "https://search.example.org/?q=%s".into(),
            }),
            "search.example.org"
        );
        assert_eq!(
            validate_custom_search_template("  HTTPS://search.example.org/?q=%s  ".into()).unwrap(),
            "https://search.example.org/?q=%s"
        );
        assert!(validate_custom_search_template("https://search.example.org/".into()).is_err());
    }
}
