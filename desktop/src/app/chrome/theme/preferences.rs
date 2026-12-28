use super::*;
use serde::{Deserialize, Serialize};

const FILE: &str = "theme.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Preset {
    #[default]
    Canopy,
    Glacier,
    Maple,
    Orchid,
    Graphite,
}

impl Preset {
    pub const ALL: [Self; 5] = [
        Self::Canopy,
        Self::Glacier,
        Self::Maple,
        Self::Orchid,
        Self::Graphite,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Canopy => "Canopy",
            Self::Glacier => "Glacier",
            Self::Maple => "Maple",
            Self::Orchid => "Orchid",
            Self::Graphite => "Graphite",
        }
    }

    pub fn recipe(self) -> Recipe {
        let (canvas, accent) = match self {
            Self::Canopy => (Colors::DARK.canvas(), Colors::DARK.green),
            Self::Glacier => (0x070f1e, 0x84c8ff),
            Self::Maple => (0x160d0a, 0xffac70),
            Self::Orchid => (0x130b1a, 0xdda6ff),
            Self::Graphite => (0x0d0d0d, 0xdedede),
        };
        Recipe {
            dark: Pair { canvas, accent },
            light: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Selection {
    Preset(Preset),
    Custom(Recipe),
}

impl Selection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Preset(p) => p.label(),
            Self::Custom(_) => "Custom",
        }
    }

    pub fn recipe(self) -> Recipe {
        match self {
            Self::Preset(p) => p.recipe(),
            Self::Custom(recipe) => recipe,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Themes {
    selected: Option<Preset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom: Option<Recipe>,
    #[serde(skip)]
    recover: bool,
}

impl Themes {
    pub fn load(dir: &Path) -> Self {
        local::load(dir, FILE).unwrap_or_else(|_| Self {
            recover: true,
            ..Self::default()
        })
    }

    pub fn active(&self) -> Selection {
        match (self.selected, self.custom) {
            (None, Some(recipe)) => Selection::Custom(recipe),
            (preset, _) => Selection::Preset(preset.unwrap_or_default()),
        }
    }

    pub fn choices(&self) -> impl Iterator<Item = Selection> {
        Preset::ALL
            .into_iter()
            .map(Selection::Preset)
            .chain(self.custom.map(Selection::Custom))
    }

    pub fn save(&mut self, dir: &Path, choice: Selection) -> Result<()> {
        let (selected, custom) = match choice {
            Selection::Preset(p) => (Some(p), self.custom),
            Selection::Custom(recipe) => (None, Some(recipe)),
        };
        let next = Self {
            selected,
            custom,
            recover: false,
        };
        local::save(dir, FILE, self.recover, Some(&next)).context("Could not save your theme.")?;
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn switching_presets_keeps_the_custom_theme_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let mut themes = Themes::load(path);
        assert_eq!(themes.active(), Selection::Preset(Preset::Canopy));
        let custom = Selection::Custom(Recipe {
            dark: Pair {
                canvas: 0x001122,
                accent: 0x7799ff,
            },
            light: Some(Pair {
                canvas: 0xf3eeee,
                accent: 0x204040,
            }),
        });
        themes.save(path, custom).unwrap();
        assert_eq!(Themes::load(path).active(), custom);
        let maple = Selection::Preset(Preset::Maple);
        themes.save(path, maple).unwrap();
        let mut themes = Themes::load(path);
        assert_eq!(themes.active(), maple);
        assert!(themes.choices().any(|choice| choice == custom));
        assert!(themes.save(&path.join("missing"), custom).is_err());
        assert_eq!(themes.active(), maple);
    }

    #[test]
    fn unreadable_preferences_survive_the_next_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        fs::write(path.join(FILE), b"broken").unwrap();
        let mut themes = Themes::load(path);
        assert_eq!(themes.active(), Selection::Preset(Preset::Canopy));
        let glacier = Selection::Preset(Preset::Glacier);
        themes.save(path, glacier).unwrap();
        assert_eq!(Themes::load(path).active(), glacier);
        assert!(
            fs::read_dir(path)
                .unwrap()
                .any(|entry| fs::read(entry.unwrap().path()).unwrap() == b"broken")
        );
    }
}
