use super::*;

const FILE: &str = "sidebar-width.json";
const MIN: Pixels = px(240.);
const DEFAULT: Pixels = px(264.);

#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) struct SidebarWidth {
    preferred: Pixels,
    preserve_original: bool,
}

impl SidebarWidth {
    pub(in crate::app) fn load(dir: &Path) -> Self {
        let (preferred, preserve_original) = match local::load::<Option<u32>>(dir, FILE) {
            Ok(Some(width)) if px(width as f32) >= MIN => (px(width as f32), false),
            Ok(None) => (DEFAULT, false),
            _ => (DEFAULT, true),
        };
        Self {
            preferred,
            preserve_original,
        }
    }

    pub(super) fn save(&mut self, dir: &Path) -> Result<()> {
        let value = (self.preferred != DEFAULT).then_some(f32::from(self.preferred) as u32);
        local::save(dir, FILE, self.preserve_original, value.as_ref())?;
        self.preserve_original = false;
        Ok(())
    }

    pub(in crate::app) fn effective(self, window: Pixels) -> Pixels {
        let available = (window - px(GUTTER)).max(Pixels::ZERO).floor();
        let pages = split::MIN_WIDTH * 2. + split::GAP;
        let minimum = MIN.min((available / 2.).floor());
        self.preferred.min((available - pages).max(minimum))
    }

    pub(super) fn moved_to(self, window: Pixels, x: Pixels) -> Self {
        let proposed = Self {
            preferred: x.round().max(MIN),
            ..self
        };
        let preferred = proposed.effective(window);
        if preferred == self.effective(window) {
            self
        } else {
            Self { preferred, ..self }
        }
    }

    pub(super) fn reset(&mut self) {
        self.preferred = DEFAULT;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clamped_click_preserves_the_saved_preference() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        let wide = px(1280.);
        let narrow = px(740.);
        let width = SidebarWidth::load(dir);
        assert_eq!(width.effective(wide), px(264.));
        assert_eq!(width.moved_to(wide, px(10.)).effective(wide), px(240.));
        width.moved_to(wide, px(400.3)).save(dir)?;
        let mut width = SidebarWidth::load(dir);
        let clamped = width.effective(narrow);
        assert_eq!(clamped, px(322.));
        width = width.moved_to(narrow, clamped);
        assert_eq!(width.effective(wide), px(400.));
        width.reset();
        width.save(dir)?;
        assert_eq!(SidebarWidth::load(dir).effective(wide), px(264.));
        Ok(())
    }

    #[test]
    fn an_unreadable_width_does_not_replace_sidebar_data() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        std::fs::write(dir.join("sidebar.json"), "existing tabs")?;
        std::fs::write(dir.join(FILE), "future format")?;
        let width = SidebarWidth::load(dir);
        assert_eq!(width.effective(px(1280.)), px(264.));
        width.moved_to(px(1280.), px(360.)).save(dir)?;
        assert_eq!(SidebarWidth::load(dir).effective(px(1280.)), px(360.));
        assert_eq!(
            std::fs::read_to_string(dir.join("sidebar.json"))?,
            "existing tabs"
        );
        assert!(std::fs::read_dir(dir)?.flatten().any(|entry| {
            std::fs::read_to_string(entry.path()).is_ok_and(|value| value == "future format")
        }));
        Ok(())
    }
}
