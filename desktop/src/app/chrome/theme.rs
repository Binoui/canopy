mod palette;
mod preferences;
mod recipe;

use super::*;
use canopy::browser::ThemeMode;
use gpui::WindowAppearance;
pub(super) use preferences::Selection;
pub(crate) use preferences::Themes;
pub(super) use recipe::{Pair, Recipe, parse_hex};

pub(super) const SITE_TINT: f32 = 0.12;
pub(super) const KEY_TINT: f32 = 0.08;

#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub bg: u32,
    pub text: u32,
    pub muted: u32,
    pub chrome: u32,
    pub border: u32,
    pub tile: u32,
    pub hover: u32,
    pub green: u32,
    pub ink: u32,
    pub active: u32,
    pub faint: u32,
    pub danger: u32,
    pub selection: u32,
    pub voice: u32,
    pub waiting: u32,
    sites: [u32; 8],
}

struct Applied {
    recipe: Recipe,
    dark: bool,
    colors: Colors,
}

impl gpui::Global for Applied {}

pub(crate) fn colors(cx: &App) -> Colors {
    cx.try_global::<Applied>()
        .map_or(Colors::DARK, |a| a.colors)
}

impl Colors {
    const DARK: Self = Self {
        bg: 0x0d1417,
        text: 0xeaf2f1,
        muted: 0xa2b4b8,
        chrome: 0x141e22,
        border: 0x2d3b40,
        tile: 0x1d2a2f,
        hover: 0x26363c,
        green: 0x5cdeae,
        ink: 0x91f0ca,
        active: 0x1b4038,
        faint: 0x6f888f,
        danger: 0xffa49b,
        selection: 0x305b50,
        voice: 0xcbb1ff,
        waiting: 0xf6c477,
        sites: [
            0xffb49e, 0x9ccaff, 0xade1a2, 0xd3baff, 0xf6d18b, 0x8ddfe9, 0xffb3d2, 0xbfcfdf,
        ],
    };
    const LIGHT: Self = Self {
        bg: 0xfafcfb,
        text: 0x192f32,
        muted: 0x506365,
        chrome: 0xeff4f2,
        border: 0xd1dedb,
        tile: 0xffffff,
        hover: 0xdfe9e7,
        green: 0x087457,
        ink: 0x065e47,
        active: 0xd4efe3,
        faint: 0x748686,
        danger: 0xb13236,
        selection: 0xb7e6d3,
        voice: 0x7042ad,
        waiting: 0x936009,
        sites: [
            0x943c26, 0x26558e, 0x356324, 0x68439c, 0x795006, 0x0f5d6c, 0x91325c, 0x43576e,
        ],
    };

    pub(super) fn site(self, name: &str) -> u32 {
        let hash = name
            .bytes()
            .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
        self.sites[hash as usize % self.sites.len()]
    }

    pub(super) fn muted(self) -> Div {
        div().text_color(rgb(self.muted)).text_size(px(11.5))
    }

    pub(in crate::app) fn shortcut(self, text: &'static str) -> Div {
        self.muted()
            .flex_shrink_0()
            .line_height(px(18.))
            .border_1()
            .border_color(rgb(self.border))
            .bg(rgb(self.tile))
            .rounded(px(5.))
            .px(px(5.))
            .child(text)
    }
}

impl Shell {
    pub(super) fn dark(&self) -> bool {
        match self.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => matches!(
                self.appearance,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        }
    }

    pub(crate) fn sync_colors(&self, cx: &mut App) {
        let preview = match &self.mode {
            Mode::Settings(form) => form.preview(),
            _ => None,
        };
        let (recipe, dark) =
            preview.unwrap_or_else(|| (self.themes.active().recipe(), self.dark()));
        if cx
            .try_global::<Applied>()
            .is_none_or(|a| a.recipe != recipe || a.dark != dark)
        {
            cx.set_global(Applied {
                recipe,
                dark,
                colors: palette::resolve(recipe.pair(dark), dark),
            });
        }
    }

    pub(crate) fn apply_theme(&mut self, cx: &mut Context<Self>) {
        self.sync_colors(cx);
        let dark = self.dark();
        self.page
            .send(if dark { "theme dark" } else { "theme light" }.into());
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Rgba;

    fn luminance(color: Rgba) -> f32 {
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    fn assert_contrast(text: Rgba, surface: Rgba, minimum: f32) {
        let a = luminance(text);
        let b = luminance(surface);
        let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(
            contrast >= minimum,
            "{text:?} on {surface:?} has contrast {contrast:.2}"
        );
    }

    #[test]
    fn built_in_themes_match_the_preview_in_both_appearances() {
        use preferences::Preset::*;
        for (preset, dark, light) in [
            (
                Canopy,
                (0x0d1417, 0x141e22, 0x5cdeae, 0x1b4038),
                (0xfafcfb, 0xeff4f2, 0x087457, 0xd4efe3),
            ),
            (
                Glacier,
                (0x0e1729, 0x172032, 0x84c8ff, 0x2a3e56),
                (0xf2f7ff, 0xe8ecf4, 0x165e8f, 0xccd9e6),
            ),
            (
                Maple,
                (0x211613, 0x2a1f1c, 0xffac70, 0x50382b),
                (0xfdf4f2, 0xf2e9e8, 0x85470e, 0xe3d3cb),
            ),
            (
                Orchid,
                (0x1e1526, 0x271e2f, 0xdda6ff, 0x473654),
                (0xf9f4fe, 0xeee9f3, 0x723f8f, 0xddd2e5),
            ),
            (
                Graphite,
                (0x151515, 0x1e1e1e, 0xdedede, 0x404040),
                (0xf6f6f6, 0xebebeb, 0x595959, 0xd7d7d7),
            ),
        ] {
            for (is_dark, expected) in [(true, dark), (false, light)] {
                let c = palette::resolve(preset.recipe().pair(is_dark), is_dark);
                assert_eq!((c.bg, c.chrome, c.green, c.active), expected, "{preset:?}");
            }
        }
    }

    #[test]
    fn text_controls_and_status_dots_keep_contrast_in_both_themes() {
        let extremes = [0, 0xffffff, 0x808080, 0xff0000, 0x00ff00, 0x0000ff];
        let custom = extremes
            .into_iter()
            .flat_map(|canvas| extremes.map(|accent| Pair { canvas, accent }));
        let presets = preferences::Preset::ALL
            .into_iter()
            .map(|p| p.recipe().dark);
        for c in presets.chain(custom).flat_map(|seed| {
            [
                palette::resolve(seed, true),
                palette::resolve(palette::daylight(seed), false),
                palette::resolve(seed, false),
            ]
        }) {
            assert_contrast(rgb(c.bg), rgb(c.green), 4.5);
            assert_contrast(
                rgb(c.bg),
                rgb(c.green).blend(rgb(c.bg).alpha(KEY_TINT)),
                4.5,
            );
            for surface in [c.bg, c.tile, c.chrome, c.hover, c.active].map(rgb) {
                for text in [c.text, c.ink, c.muted, c.green] {
                    assert_contrast(rgb(text), surface, 4.5);
                }
                for mark in [c.faint, c.waiting] {
                    assert_contrast(rgb(mark), surface, 3.);
                }
                for site in c.sites {
                    assert_contrast(rgb(site), surface.blend(rgb(site).alpha(SITE_TINT)), 4.5);
                }
            }
        }
    }
}
