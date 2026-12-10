use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde_json::{json, Value};

const FILE: &str = "window.json";
pub(crate) const DEFAULT_WIDTH: i32 = 1240;
pub(crate) const DEFAULT_HEIGHT: i32 = 800;
const MIN_WIDTH: i32 = 320;
const MIN_HEIGHT: i32 = 240;
const MAX_DIMENSION: i32 = 16_384;

/// Saved normal window dimensions and maximized state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowGeometry {
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            maximized: false,
        }
    }
}

impl WindowGeometry {
    fn clamped(width: i32, height: i32, maximized: bool) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        Some(Self {
            width: width.clamp(MIN_WIDTH, MAX_DIMENSION),
            height: height.clamp(MIN_HEIGHT, MAX_DIMENSION),
            maximized,
        })
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        if value["version"].as_u64()? != 1 {
            return None;
        }
        let width = i32::try_from(value["width"].as_i64()?).ok()?;
        let height = i32::try_from(value["height"].as_i64()?).ok()?;
        let maximized = value["maximized"].as_bool()?;
        Self::clamped(width, height, maximized)
    }

    fn encode(self) -> String {
        json!({
            "version": 1,
            "width": self.width,
            "height": self.height,
            "maximized": self.maximized,
        })
        .to_string()
    }
}

/// Tracks normal window size independently of maximized/fullscreen/tiled states and persists changes atomically.
pub(crate) struct WindowStateTracker {
    path: PathBuf,
    saved: WindowGeometry,
    current: WindowGeometry,
    abnormal: bool,
}

impl WindowStateTracker {
    pub(crate) fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(FILE);
        let geometry = fs::read(&path)
            .ok()
            .and_then(|bytes| WindowGeometry::parse(&bytes))
            .unwrap_or_default();
        Self {
            path,
            saved: geometry,
            current: geometry,
            abnormal: geometry.maximized,
        }
    }

    pub(crate) fn geometry(&self) -> WindowGeometry {
        self.current
    }

    /// Updates window state flags from a window-state transition.
    /// `changed_maximized` prevents non-WM environments (such as headless Xvfb) from clearing
    /// a restored maximized flag on initial unwithdrawn mapping.
    pub(crate) fn on_window_state(
        &mut self,
        changed_maximized: bool,
        is_maximized: bool,
        is_abnormal: bool,
    ) -> bool {
        if changed_maximized {
            self.current.maximized = is_maximized;
        }
        self.abnormal = is_abnormal || self.current.maximized;
        self.current != self.saved
    }

    /// Records the normal unmaximized size. Ignored while maximized, fullscreen, or tiled.
    pub(crate) fn record_size(&mut self, width: i32, height: i32) -> bool {
        if self.abnormal || self.current.maximized {
            return false;
        }
        let Some(clamped) = WindowGeometry::clamped(width, height, false) else {
            return false;
        };
        self.current.width = clamped.width;
        self.current.height = clamped.height;
        self.current != self.saved
    }

    pub(crate) fn save_if_changed(&mut self) -> Result<()> {
        if self.current == self.saved {
            return Ok(());
        }
        crate::atomic_file::write(&self.path, self.current.encode())
            .context("Could not save window geometry")?;
        self.saved = self.current;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_corrupt_and_invalid_files_fall_back_to_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            WindowStateTracker::load(dir.path()).geometry(),
            WindowGeometry::default()
        );

        let path = dir.path().join(FILE);
        fs::create_dir(&path).unwrap();
        assert_eq!(
            WindowStateTracker::load(dir.path()).geometry(),
            WindowGeometry::default()
        );
        fs::remove_dir(&path).unwrap();

        for raw in [
            &b"not json"[..],
            br#"{"version":2,"width":1000,"height":700,"maximized":false}"#,
            br#"{"version":1,"width":0,"height":700,"maximized":false}"#,
            br#"{"version":1,"width":1000,"height":-5,"maximized":false}"#,
            br#"{"version":1,"width":"wide","height":700,"maximized":false}"#,
            br#"{"version":1,"width":1000,"height":700}"#,
        ] {
            fs::write(&path, raw).unwrap();
            assert_eq!(
                WindowStateTracker::load(dir.path()).geometry(),
                WindowGeometry::default()
            );
        }
    }

    #[test]
    fn dimensions_clamp_at_the_boundary_and_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::write(
            &path,
            br#"{"version":1,"width":50,"height":99999,"maximized":true}"#,
        )
        .unwrap();
        let loaded = WindowStateTracker::load(dir.path());
        assert_eq!(
            loaded.geometry(),
            WindowGeometry {
                width: MIN_WIDTH,
                height: MAX_DIMENSION,
                maximized: true,
            }
        );

        let mut tracker = WindowStateTracker::load(dir.path());
        tracker.on_window_state(true, false, false);
        assert!(tracker.record_size(1024, 680));
        tracker.save_if_changed().unwrap();

        let restored = WindowStateTracker::load(dir.path());
        assert_eq!(
            restored.geometry(),
            WindowGeometry {
                width: 1024,
                height: 680,
                maximized: false,
            }
        );
    }

    #[test]
    fn maximized_and_fullscreen_preserve_normal_dimensions() {
        let dir = tempfile::tempdir().unwrap();
        let mut tracker = WindowStateTracker::load(dir.path());
        assert!(tracker.record_size(980, 640));

        assert!(tracker.on_window_state(true, true, true));
        assert!(!tracker.record_size(1920, 1080));
        tracker.save_if_changed().unwrap();

        let mut restored = WindowStateTracker::load(dir.path());
        assert_eq!(
            restored.geometry(),
            WindowGeometry {
                width: 980,
                height: 640,
                maximized: true,
            }
        );

        // Initial unwithdrawn event without a maximized change keeps maximized true.
        restored.on_window_state(false, false, false);
        assert!(restored.geometry().maximized);
        assert!(!restored.record_size(1920, 1080));

        // Fullscreen while unmaximized also leaves normal size untouched.
        restored.on_window_state(true, false, false);
        restored.on_window_state(false, false, true);
        assert!(!restored.record_size(2560, 1440));
        assert_eq!(restored.geometry().width, 980);
        assert_eq!(restored.geometry().height, 640);

        // Returning to normal state allows resizing again.
        restored.on_window_state(false, false, false);
        assert!(restored.record_size(1100, 720));
        assert_eq!(restored.geometry().width, 1100);
        assert_eq!(restored.geometry().height, 720);
    }

    #[test]
    fn failed_atomic_write_keeps_dirty_state_for_retry() {
        let dir = tempfile::tempdir().unwrap();
        let mut tracker = WindowStateTracker::load(dir.path());
        assert!(tracker.record_size(900, 600));
        fs::create_dir(dir.path().join(FILE).with_extension("tmp")).unwrap();
        assert!(tracker.save_if_changed().is_err());

        fs::remove_dir(dir.path().join(FILE).with_extension("tmp")).unwrap();
        tracker.save_if_changed().unwrap();
        assert_eq!(
            WindowStateTracker::load(dir.path()).geometry(),
            WindowGeometry {
                width: 900,
                height: 600,
                maximized: false,
            }
        );
    }
}
