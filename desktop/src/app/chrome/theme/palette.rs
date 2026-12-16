use super::{Colors, KEY_TINT, Pair, SITE_TINT};

pub(super) fn daylight(seed: Pair) -> Pair {
    Pair {
        canvas: if seed.canvas == Colors::DARK.bg {
            Colors::LIGHT.bg
        } else {
            tone(seed.canvas, 0.974, 0.54, 0.014)
        },
        accent: if seed.accent == Colors::DARK.green {
            Colors::LIGHT.green
        } else {
            tone(seed.accent, 0.465, 1.0, 0.141)
        },
    }
}

pub(super) fn resolve(src: Pair, dark: bool) -> Colors {
    let base = if dark { Colors::DARK } else { Colors::LIGHT };
    let lightness = oklab(src.canvas)[0];
    let l = if dark {
        lightness.clamp(0.08, 0.28)
    } else {
        lightness.clamp(0.925, 0.999)
    };
    let bg = if l == lightness {
        src.canvas
    } else {
        tone(src.canvas, l, 1.0, 0.062)
    };
    if bg == base.bg && src.accent == base.green {
        return base;
    }

    let neutral = |original, level, chroma| {
        if bg == base.bg {
            original
        } else {
            tone(bg, level, chroma, 0.058)
        }
    };
    let chrome = neutral(base.chrome, l + if dark { 0.039 } else { -0.032 }, 0.97);
    let tile = if dark {
        neutral(base.tile, l + 0.089, 1.06)
    } else {
        neutral(base.tile, (l + 0.03).min(0.997), 0.22)
    };
    let hover = neutral(base.hover, l + if dark { 0.134 } else { -0.067 }, 1.04);
    let border = neutral(base.border, l + if dark { 0.168 } else { -0.115 }, 1.08);

    let active_for = |accent| blend(chrome, accent, if dark { 0.177 } else { 0.135 });
    let green = legible(src.accent, dark, |accent| {
        [bg, chrome, tile, hover]
            .into_iter()
            .all(|s| contrast(accent, s) >= 4.55)
            && contrast(accent, active_for(accent)) >= 4.5
            && tinted_contrast(bg, accent, KEY_TINT) >= 4.5
    });
    let active = active_for(green);
    let surfaces = [bg, chrome, tile, hover, active];
    let foreground = |color, minimum| {
        legible(color, dark, |c| {
            surfaces.into_iter().all(|s| contrast(c, s) >= minimum)
        })
    };
    let text = foreground(
        neutral(base.text, if dark { 0.958 } else { 0.258 }, 0.37),
        7.0,
    );
    let ink = from_oklab(interpolate(
        oklab(green),
        oklab(text),
        if dark { 0.32 } else { 0.22 },
    ));
    let sites = base.sites.map(|site| {
        legible(site, dark, |c| {
            surfaces
                .into_iter()
                .all(|s| tinted_contrast(c, s, SITE_TINT) >= 4.5)
        })
    });

    Colors {
        bg,
        chrome,
        tile,
        hover,
        border,
        text,
        muted: foreground(
            neutral(base.muted, if dark { 0.755 } else { 0.447 }, 0.55),
            4.6,
        ),
        faint: foreground(
            neutral(base.faint, if dark { 0.59 } else { 0.597 }, 0.62),
            3.04,
        ),
        green,
        active,
        ink: foreground(ink, 5.25),
        selection: blend(hover, green, if dark { 0.25 } else { 0.19 }),
        danger: foreground(base.danger, 4.5),
        waiting: foreground(base.waiting, 3.0),
        voice: foreground(base.voice, 3.0),
        sites,
    }
}

fn legible(color: u32, dark: bool, passes: impl Fn(u32) -> bool) -> u32 {
    if passes(color) {
        return color;
    }
    let mut lo = oklab(color)[0];
    let mut hi = if dark { 1.0 } else { 0.0 };
    for _ in 0..13 {
        let mid = (lo + hi) / 2.0;
        if passes(tone(color, mid, 1.0, 0.16)) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    tone(color, hi, 1.0, 0.16)
}

fn rgb(color: u32) -> [f64; 3] {
    [16, 8, 0].map(|shift| ((color >> shift) & 255) as f64 / 255.0)
}

fn pack(rgb: [f64; 3]) -> u32 {
    let [r, g, b] = rgb.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u32);
    r << 16 | g << 8 | b
}

fn interpolate(x: [f64; 3], y: [f64; 3], t: f64) -> [f64; 3] {
    std::array::from_fn(|i| x[i] + (y[i] - x[i]) * t)
}

fn blend(x: u32, y: u32, t: f64) -> u32 {
    pack(interpolate(rgb(x), rgb(y), t))
}

fn linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb(c: f64) -> f64 {
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn luminance(color: [f64; 3]) -> f64 {
    let [r, g, b] = color.map(linear);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn ratio(a: f64, b: f64) -> f64 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn contrast(a: u32, b: u32) -> f64 {
    ratio(luminance(rgb(a)), luminance(rgb(b)))
}

fn tinted_contrast(fg: u32, bg: u32, tint: f32) -> f64 {
    let tinted = interpolate(rgb(bg), rgb(fg), tint.into());
    let continuous = ratio(luminance(rgb(fg)), luminance(tinted));
    let rounded = contrast(fg, pack(tinted));
    continuous.min(rounded)
}

fn oklab(color: u32) -> [f64; 3] {
    let [r, g, b] = rgb(color).map(linear);
    let x = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let y = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let z = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * x + 0.793617785 * y - 0.0040720468 * z,
        1.9779984951 * x - 2.428592205 * y + 0.4505937099 * z,
        0.0259040371 * x + 0.7827717662 * y - 0.808675766 * z,
    ]
}

fn from_oklab([l, a, b]: [f64; 3]) -> u32 {
    let mut t = 1.0;
    while t > 0.00001 {
        let x = (l + t * (0.3963377774 * a + 0.2158037573 * b)).powi(3);
        let y = (l - t * (0.1055613458 * a + 0.0638541728 * b)).powi(3);
        let z = (l - t * (0.0894841775 * a + 1.291485548 * b)).powi(3);
        let channels = [
            4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z,
            -1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z,
            -0.0041960863 * x - 0.7034186147 * y + 1.707614701 * z,
        ];
        if channels.iter().all(|v| (-0.000001..=1.000001).contains(v)) {
            return pack(channels.map(srgb));
        }
        t *= 0.93;
    }
    pack([srgb(l.powi(3)); 3])
}

fn tone(color: u32, level: f64, chroma: f64, cap: f64) -> u32 {
    let [_, a, b] = oklab(color);
    let scale = chroma.min(cap / a.hypot(b).max(0.00001));
    from_oklab([level.clamp(0.0, 1.0), a * scale, b * scale])
}
