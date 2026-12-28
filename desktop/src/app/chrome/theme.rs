mod palette;
mod preferences;
mod recipe;

use super::*;
use canopy::browser::ThemeMode;
use gpui::{BoxShadow, Rgba, WindowAppearance, rgba};
pub(super) use preferences::Selection;
pub(crate) use preferences::Themes;
pub(super) use recipe::{Pair, Recipe, parse_hex};

#[derive(Clone, Copy)]
pub(crate) struct Colors {
    /// The window itself: the sidebar, page headers and the gutters around a page.
    pub chrome: u32,
    /// What floats on it: page cards, menus and dialogs.
    pub bg: u32,
    /// Fields and buttons raised from a card.
    pub tile: u32,
    pub hover: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub faint: u32,
    /// Lines, marks and fills. Accent text uses `ink`.
    pub green: u32,
    pub ink: u32,
    pub active: u32,
    /// The open page's row in the sidebar.
    pub here: u32,
    pub danger: u32,
    pub selection: u32,
    pub voice: u32,
    pub waiting: u32,
    dark: bool,
}

struct Applied {
    recipe: Recipe,
    dark: bool,
    colors: Colors,
}

impl gpui::Global for Applied {}

fn shadow(y: f32, blur: f32, spread: f32, color: Rgba) -> BoxShadow {
    BoxShadow::new(px(0.), px(y), color.into())
        .blur_radius(px(blur))
        .spread_radius(px(spread))
}

pub(crate) fn colors(cx: &App) -> Colors {
    cx.try_global::<Applied>()
        .map_or(Colors::DARK, |a| a.colors)
}

impl Colors {
    const DARK: Self = Self {
        chrome: 0x080a09,
        bg: 0x131513,
        tile: 0x1d201e,
        hover: 0x1a1c1b,
        border: 0x292c2a,
        text: 0xeef1ef,
        muted: 0x969b98,
        faint: 0x717673,
        green: 0x3fcf7d,
        ink: 0xc4f4d4,
        active: 0x12311f,
        here: 0x12311f,
        danger: 0xff9c92,
        selection: 0x234934,
        voice: 0xcbb1ff,
        waiting: 0xf0b95b,
        dark: true,
    };
    const LIGHT: Self = Self {
        chrome: 0xe6eae7,
        bg: 0xffffff,
        tile: 0xf1f4f2,
        hover: 0xdae0dc,
        border: 0xd3dad5,
        text: 0x151916,
        muted: 0x545e58,
        faint: 0x747f79,
        green: 0x1b864f,
        ink: 0x0d5a34,
        active: 0xd9f1e2,
        here: 0xffffff,
        danger: 0xb3312f,
        selection: 0xb9e3c9,
        voice: 0x7042ad,
        waiting: 0x8f5a00,
        dark: false,
    };

    /// The color a theme is made from. Dark themes start at the window shell and
    /// light ones at the page card, so the rest of each palette steps toward the middle.
    pub(super) fn canvas(self) -> u32 {
        if self.dark { self.chrome } else { self.bg }
    }

    /// Light shells are close to the card, so a page needs a shadow to float.
    pub(in crate::app) fn lift(self) -> Vec<BoxShadow> {
        if self.dark {
            return Vec::new();
        }
        vec![shadow(10., 24., -14., rgba(0x14281c59))]
    }

    /// For dialogs, windows and anything else large above the page.
    pub(in crate::app) fn float(self) -> Vec<BoxShadow> {
        vec![if self.dark {
            shadow(24., 60., -12., rgba(0x00000099))
        } else {
            shadow(24., 60., -16., rgba(0x10241866))
        }]
    }

    /// For menus, strips and labels, which a large shadow would drown.
    pub(in crate::app) fn near(self) -> Vec<BoxShadow> {
        vec![if self.dark {
            shadow(8., 24., -6., rgba(0x0000008c))
        } else {
            shadow(8., 22., -8., rgba(0x10241852))
        }]
    }

    /// The small shadow under the open page's row, white on a pale sidebar.
    pub(super) fn rest(self) -> Vec<BoxShadow> {
        if self.dark {
            return Vec::new();
        }
        vec![shadow(1., 3., 0., rgba(0x14281c29))]
    }

    /// A menu, a dialog or any other panel above the page.
    pub(in crate::app) fn panel(self, radius: f32) -> Div {
        div()
            .rounded(px(radius))
            .bg(rgb(self.bg))
            .border_1()
            .border_color(rgb(self.border))
            .shadow(if radius > 12. {
                self.float()
            } else {
                self.near()
            })
    }

    /// Dims the window behind something that wants an answer first.
    pub(in crate::app) fn veil(self) -> Rgba {
        if self.dark {
            rgb(self.chrome).alpha(0.62)
        } else {
            rgba(0x141e1838)
        }
    }

    pub(super) fn muted(self) -> Div {
        div().text_color(rgb(self.muted)).text_size(px(12.))
    }
    /// Names in a list, a step below the ones that count.
    pub(in crate::app) fn soft(self) -> Rgba {
        rgb(self.text).blend(rgb(self.muted).alpha(0.28))
    }

    /// Something to type in, raised in the dark and outlined in the light.
    pub(in crate::app) fn field(self) -> Div {
        let (fill, edge) = if self.dark {
            (self.tile, self.tile)
        } else {
            (self.bg, self.border)
        };
        row()
            .rounded(px(10.))
            .bg(rgb(fill))
            .border_1()
            .border_color(rgb(edge))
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
                (0x080a09, 0x131513, 0x3fcf7d, 0x12311f),
                (0xe6eae7, 0xffffff, 0x1b864f, 0xd9f1e2),
            ),
            (
                Glacier,
                (0x070f1e, 0x111b2c, 0x84c8ff, 0x1f3249),
                (0xe0e5ef, 0xf9fbff, 0x2a6ea0, 0xd8e4f0),
            ),
            (
                Maple,
                (0x160d0a, 0x231815, 0xffac70, 0x422b1d),
                (0xece2e0, 0xfefaf9, 0x9d5209, 0xeedfd3),
            ),
            (
                Orchid,
                (0x130b1a, 0x1f1627, 0xdda6ff, 0x392846),
                (0xe7e2ee, 0xfcfaff, 0x824fa0, 0xe8dff0),
            ),
            (
                Graphite,
                (0x0d0d0d, 0x181818, 0xdedede, 0x353535),
                (0xe5e5e5, 0xfbfbfb, 0x696969, 0xe4e4e4),
            ),
        ] {
            for (is_dark, expected) in [(true, dark), (false, light)] {
                let c = palette::resolve(preset.recipe().pair(is_dark), is_dark);
                assert_eq!((c.chrome, c.bg, c.green, c.active), expected, "{preset:?}");
            }
        }
    }

    #[test]
    fn a_black_theme_keeps_its_shell_and_lifts_the_card() {
        let c = palette::resolve(
            Pair {
                canvas: 0,
                accent: 0x400300,
            },
            true,
        );
        assert_eq!((c.canvas(), c.chrome, c.bg), (0, 0, 0x121212));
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
            for surface in [c.bg, c.tile, c.chrome, c.hover, c.active, c.here].map(rgb) {
                for text in [c.text, c.ink, c.muted] {
                    assert_contrast(rgb(text), surface, 4.5);
                }
                for mark in [c.green, c.faint, c.waiting] {
                    assert_contrast(rgb(mark), surface, 3.);
                }
            }
        }
    }
}
