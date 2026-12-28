use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pair {
    #[serde(with = "hex")]
    pub canvas: u32,
    #[serde(with = "hex")]
    pub accent: u32,
}

mod hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(value: &u32, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("#{value:06X}"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
        super::parse_hex(&String::deserialize(d)?)
            .ok_or_else(|| D::Error::custom("Expected #RRGGBB"))
    }
}

pub(crate) fn parse_hex(text: &str) -> Option<u32> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Recipe {
    pub dark: Pair,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<Pair>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: Option<u32>,
    name: String,
    appearance: Option<String>,
    #[serde(with = "hex")]
    canvas: u32,
    #[serde(with = "hex")]
    accent: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    variants: Option<Variants>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Variants {
    light: Pair,
}

impl Recipe {
    pub fn swatch(self, dark: bool) -> Pair {
        let c = palette::resolve(self.pair(dark), dark);
        Pair {
            canvas: c.canvas(),
            accent: c.green,
        }
    }

    pub fn pair(self, dark: bool) -> Pair {
        if dark {
            self.dark
        } else {
            self.light.unwrap_or_else(|| palette::daylight(self.dark))
        }
    }

    pub fn set(&mut self, dark: bool, pair: Pair) {
        if dark {
            self.dark = pair;
        } else {
            self.light = (pair != palette::daylight(self.dark)).then_some(pair);
        }
    }

    pub fn json(self, name: &str) -> Result<String> {
        Ok(serde_json::to_string_pretty(&File {
            version: Some(1),
            name: name.into(),
            appearance: Some("dark".into()),
            canvas: self.dark.canvas,
            accent: self.dark.accent,
            variants: self.light.map(|light| Variants { light }),
        })?)
    }

    pub fn parse(json: &str) -> Result<Self> {
        let file: File = serde_json::from_str(json)
            .context("Paste a theme with canvas and accent in #RRGGBB.")?;
        ensure!(
            file.version.unwrap_or(1) == 1
                && file.appearance.as_deref().unwrap_or("dark") == "dark",
            "Use a version 1 theme with a dark base."
        );
        Ok(Self {
            dark: Pair {
                canvas: file.canvas,
                accent: file.accent,
            },
            light: file.variants.map(|v| v.light),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_and_copy_preserve_original_colors_and_light_overrides() {
        let json = r##"{"version":1,"appearance":"dark","name":"Mist","canvas":"#131623","accent":"#131623","variants":{"light":{"canvas":"#ffffff","accent":"#123456"}}}"##;
        let minimal =
            Recipe::parse(r##"{"name":"Mist","canvas":"#131623","accent":"#131623"}"##).unwrap();
        let mut recipe = Recipe::parse(json).unwrap();
        assert_eq!(minimal.dark, recipe.dark);
        assert!(minimal.light.is_none());
        let swatch = minimal.swatch(true);
        assert_ne!(swatch.canvas, swatch.accent);
        assert_eq!(recipe.dark.canvas, 0x131623);
        assert_eq!(recipe.pair(false).accent, 0x123456);
        assert_eq!(
            Recipe::parse(&recipe.json("Custom").unwrap()).unwrap(),
            recipe
        );
        recipe.light = None;
        let auto = recipe.pair(false);
        recipe.set(false, auto);
        assert_eq!(recipe.light, None);
        assert_eq!(
            Recipe::parse(&recipe.json("Custom").unwrap()).unwrap(),
            recipe
        );
        for bad in [
            json.replace("131623", "13"),
            json.replace("dark", "light"),
            json.replace(":1,", ":2,"),
            json.replace("131623", "+12345"),
            json.replace("name", "extra"),
        ] {
            assert!(Recipe::parse(&bad).is_err(), "{bad}");
        }
    }
}
