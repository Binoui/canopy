use super::*;
use canopy::browser::ThemeMode;
use gpui::WindowAppearance;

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
}

impl gpui::Global for Colors {}

pub(crate) fn colors(cx: &App) -> Colors {
    *cx.global::<Colors>()
}

impl Colors {
    const DARK: Self = Self {
        bg: 0x0f0f0f,
        text: 0xececec,
        muted: 0x959595,
        chrome: 0x141414,
        border: 0x292929,
        tile: 0x1c1c1c,
        hover: 0x242424,
        green: 0x3fcf7d,
        ink: 0x7fe3a9,
        active: 0x1a3024,
        faint: 0x5c5c5c,
        danger: 0xffaaaa,
        selection: 0x325940,
    };
    const LIGHT: Self = Self {
        bg: 0xffffff,
        text: 0x37352f,
        muted: 0x6b6a67,
        chrome: 0xfbfbfa,
        border: 0xe3e3e0,
        tile: 0xffffff,
        hover: 0xefefed,
        green: 0x2f9e5f,
        ink: 0x1d7443,
        active: 0xe4f3ea,
        faint: 0xb3b2ad,
        danger: 0xc63d38,
        selection: 0xb9e8cc,
    };

    pub(super) fn muted(self) -> Div {
        div().text_color(rgb(self.muted)).text_size(px(11.5))
    }

    pub(super) fn shortcut(self, text: &'static str) -> Div {
        self.muted()
            .border_1()
            .border_color(rgb(self.border))
            .rounded(px(4.))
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
