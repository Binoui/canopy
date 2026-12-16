use super::*;
use canopy::browser::ThemeMode;
use gpui::WindowAppearance;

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
    sites: &'static [u32; 8],
}

impl gpui::Global for Colors {}

pub(crate) fn colors(cx: &App) -> Colors {
    *cx.global::<Colors>()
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
        faint: 0x61777d,
        danger: 0xffa49b,
        selection: 0x305b50,
        voice: 0xcbb1ff,
        waiting: 0xf6c477,
        sites: &[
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
        faint: 0x798c8c,
        danger: 0xb13236,
        selection: 0xb7e6d3,
        voice: 0x7042ad,
        waiting: 0x936009,
        sites: &[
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

    pub(super) fn shortcut(self, text: &'static str) -> Div {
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
    pub(crate) fn apply_theme(&mut self, cx: &mut Context<Self>) {
        let dark = match self.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => matches!(
                self.appearance,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        cx.set_global(if dark { Colors::DARK } else { Colors::LIGHT });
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

    fn assert_readable(text: Rgba, surface: Rgba) {
        let a = luminance(text);
        let b = luminance(surface);
        let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(
            contrast >= 4.5,
            "{text:?} on {surface:?} has contrast {contrast:.2}"
        );
    }

    #[test]
    fn pane_numbers_shortcuts_and_site_initials_keep_contrast_in_both_themes() {
        for c in [Colors::DARK, Colors::LIGHT] {
            assert_readable(rgb(c.bg), rgb(c.green));
            assert_readable(rgb(c.text), rgb(c.hover));
            assert_readable(rgb(c.bg), rgb(c.green).blend(rgb(c.bg).alpha(KEY_TINT)));
            for surface in [c.bg, c.tile, c.chrome, c.hover, c.active].map(rgb) {
                assert_readable(rgb(c.muted), surface);
                for &site in c.sites {
                    assert_readable(rgb(site), surface.blend(rgb(site).alpha(SITE_TINT)));
                }
            }
        }
    }
}
