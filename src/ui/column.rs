use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::window_layout::{Arrangement, ChromeMode, ColumnRest, SidePlacement};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnIntent {
    SetRest(ColumnRest),
    ToggleHidden,
    Show { keyboard: bool },
    RowActivated,
    RailPresence { inside: bool, session: u64 },
}

pub(super) struct WindowColumn {
    path: PathBuf,
    available: bool,
    fullscreen: bool,
    rest: ColumnRest,
    width: i32,
    disclosure: Disclosure,
    rail_session: u64,
}

enum Disclosure {
    Hidden { open: bool },
    Rail(RailDisclosure),
    Docked,
}

#[derive(Clone, Copy)]
enum RailDisclosure {
    Resting,
    Hovered,
    Requested,
    SuppressedUntilLeave,
}

pub(super) enum NativeColumnEvent {
    PagePress,
    PointerLeftColumn,
    Escape { column_focused: bool },
    TreeAvailable(bool),
    Fullscreen(bool),
}

pub(super) enum ColumnFocus {
    Keep,
    CurrentRow { keyboard: bool },
    Page,
}

impl From<ColumnRest> for Disclosure {
    fn from(rest: ColumnRest) -> Self {
        match rest {
            ColumnRest::Hidden => Self::Hidden { open: false },
            ColumnRest::Rail => Self::Rail(RailDisclosure::Resting),
            ColumnRest::Open => Self::Docked,
        }
    }
}

impl WindowColumn {
    pub(super) fn load(data_dir: &Path, width: i32) -> Self {
        let path = data_dir.join("column");
        let rest = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| ColumnRest::parse(text.trim()))
            .unwrap_or_default();
        Self {
            path,
            available: false,
            fullscreen: false,
            rest,
            width,
            disclosure: rest.at_width(width).into(),
            rail_session: 0,
        }
    }

    pub(super) fn rest(&self) -> ColumnRest {
        self.rest
    }

    pub(super) fn resize(&mut self, width: i32) {
        let previous = self.rest.at_width(self.width);
        self.width = width;
        if previous != self.rest.at_width(width) {
            self.reset();
        }
    }

    pub(super) fn rail_session(&self) -> u64 {
        self.rail_session
    }

    pub(super) fn placement(&self) -> SidePlacement {
        if !self.available || self.fullscreen {
            return SidePlacement::Unavailable;
        }
        match self.disclosure {
            Disclosure::Hidden { open: false } => SidePlacement::Hidden,
            Disclosure::Hidden { open: true } => SidePlacement::HiddenOverlay,
            Disclosure::Rail(RailDisclosure::Hovered | RailDisclosure::Requested) => {
                SidePlacement::RailOverlay
            }
            Disclosure::Rail(_) => SidePlacement::Rail,
            Disclosure::Docked => SidePlacement::Docked,
        }
    }

    pub(super) fn arrangement(&self, mode: ChromeMode) -> Arrangement {
        if self.fullscreen {
            return Arrangement::Fullscreen {
                mode,
                rest: self.rest,
            };
        }
        match mode {
            ChromeMode::Left => Arrangement::Left {
                rest: self.rest,
                placement: self.placement(),
            },
            ChromeMode::Top => Arrangement::Top { rest: self.rest },
        }
    }

    pub(super) fn reset_for_mode_change(&mut self) {
        self.reset();
    }

    fn reset(&mut self) {
        self.disclosure = self.rest.at_width(self.width).into();
        self.rail_session = self.rail_session.wrapping_add(1);
    }

    fn set_rest(&mut self, rest: ColumnRest) -> Result<()> {
        if rest != self.rest() {
            crate::atomic_file::write(&self.path, format!("{}\n", rest.as_str()))
                .context("Could not save the Column setting")?;
            self.rest = rest;
            self.reset();
        }
        Ok(())
    }

    pub(super) fn command(&mut self, intent: ColumnIntent) -> Result<ColumnFocus> {
        if let ColumnIntent::SetRest(rest) = intent {
            self.set_rest(rest)?;
            return Ok(ColumnFocus::Keep);
        }
        if !self.available || self.fullscreen {
            return Ok(ColumnFocus::Keep);
        }
        let focus = match intent {
            ColumnIntent::SetRest(_) => unreachable!(),
            ColumnIntent::ToggleHidden => {
                if let Disclosure::Hidden { open } = &mut self.disclosure {
                    *open = !*open;
                    if !*open {
                        return Ok(ColumnFocus::Page);
                    }
                }
                ColumnFocus::Keep
            }
            ColumnIntent::Show { keyboard } => {
                match &mut self.disclosure {
                    Disclosure::Hidden { open } => *open = true,
                    Disclosure::Rail(rail) if !matches!(rail, RailDisclosure::Hovered) => {
                        *rail = RailDisclosure::Requested;
                    }
                    Disclosure::Rail(_) | Disclosure::Docked => {}
                }
                ColumnFocus::CurrentRow { keyboard }
            }
            ColumnIntent::RowActivated => {
                self.close_requested();
                ColumnFocus::Keep
            }
            ColumnIntent::RailPresence { inside, session } => {
                if session == self.rail_session {
                    if let Disclosure::Rail(rail) = &mut self.disclosure {
                        use RailDisclosure::*;
                        *rail = match (*rail, inside) {
                            (Resting, true) => Hovered,
                            (Hovered | SuppressedUntilLeave, false) => Resting,
                            (state, _) => state,
                        };
                    }
                }
                ColumnFocus::Keep
            }
        };
        Ok(focus)
    }

    pub(super) fn native_event(&mut self, event: NativeColumnEvent) -> Option<ColumnFocus> {
        use Disclosure::*;
        use NativeColumnEvent::*;
        use RailDisclosure::*;
        match event {
            TreeAvailable(available) if self.available != available => {
                self.available = available;
                self.reset();
            }
            Fullscreen(fullscreen) if self.fullscreen != fullscreen => {
                self.fullscreen = fullscreen;
                self.reset();
            }
            PagePress if self.available && !self.fullscreen && self.close_requested() => {}
            PointerLeftColumn if self.available && !self.fullscreen => {
                let Rail(rail) = &mut self.disclosure else {
                    return None;
                };
                if !matches!(rail, Requested) {
                    *rail = Resting;
                }
                // Drop a WebKit enter report queued before the native crossing.
                self.rail_session = self.rail_session.wrapping_add(1);
            }
            Escape { column_focused } if self.available && !self.fullscreen => {
                match &mut self.disclosure {
                    Hidden { open: open @ true } => *open = false,
                    Rail(rail @ Hovered) => *rail = SuppressedUntilLeave,
                    Rail(rail @ Requested) => *rail = Resting,
                    _ if !column_focused => return None,
                    _ => {}
                }
                return Some(ColumnFocus::Page);
            }
            _ => return None,
        }
        Some(ColumnFocus::Keep)
    }

    fn close_requested(&mut self) -> bool {
        match &mut self.disclosure {
            Disclosure::Hidden { open: open @ true } => *open = false,
            Disclosure::Rail(rail @ RailDisclosure::Requested) => *rail = RailDisclosure::Resting,
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_invalid_preferences_default_to_open_while_existing_values_hold() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            WindowColumn::load(dir.path(), 1240).rest(),
            ColumnRest::Open
        );
        for contents in [b"unknown".as_slice(), b"\xff"] {
            std::fs::write(dir.path().join("column"), contents).unwrap();
            assert_eq!(
                WindowColumn::load(dir.path(), 1240).rest(),
                ColumnRest::Open
            );
        }
        for (raw, expected) in [
            ("rail\n", ColumnRest::Rail),
            ("hidden\n", ColumnRest::Hidden),
            ("open\n", ColumnRest::Open),
        ] {
            std::fs::write(dir.path().join("column"), raw).unwrap();
            assert_eq!(WindowColumn::load(dir.path(), 1240).rest(), expected);
        }
    }

    #[test]
    fn preference_survives_restart_and_a_failed_write_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path(), 1240);
        for rest in [ColumnRest::Hidden, ColumnRest::Rail, ColumnRest::Open] {
            column.set_rest(rest).unwrap();
            assert_eq!(WindowColumn::load(dir.path(), 1240).rest(), rest);
        }
        column.set_rest(ColumnRest::Rail).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let err = column.set_rest(ColumnRest::Open);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(err.is_err());
        assert_eq!(column.rest(), ColumnRest::Rail);
        assert_eq!(
            WindowColumn::load(dir.path(), 1240).rest(),
            ColumnRest::Rail
        );
    }

    #[test]
    fn a_late_rail_report_cannot_reopen_after_fullscreen_or_mode_change() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path(), 1240);
        column.set_rest(ColumnRest::Rail).unwrap();
        column.native_event(NativeColumnEvent::TreeAvailable(true));
        let session = column.rail_session();
        let enter = ColumnIntent::RailPresence {
            inside: true,
            session,
        };
        column.command(enter).unwrap();
        assert_eq!(column.placement(), SidePlacement::RailOverlay);
        column.native_event(NativeColumnEvent::Fullscreen(true));
        assert_eq!(
            column.arrangement(ChromeMode::Left),
            Arrangement::Fullscreen {
                mode: ChromeMode::Left,
                rest: ColumnRest::Rail,
            }
        );
        column.native_event(NativeColumnEvent::Fullscreen(false));
        column.command(enter).unwrap();
        assert_eq!(column.placement(), SidePlacement::Rail);
        let session = column.rail_session();
        column
            .command(ColumnIntent::SetRest(ColumnRest::Open))
            .unwrap();
        assert_eq!(column.placement(), SidePlacement::Docked);
        column
            .command(ColumnIntent::SetRest(ColumnRest::Rail))
            .unwrap();
        column
            .command(ColumnIntent::RailPresence {
                inside: true,
                session,
            })
            .unwrap();
        assert_eq!(column.placement(), SidePlacement::Rail);
        let before_mode_switch = column.rail_session();
        column
            .command(ColumnIntent::RailPresence {
                inside: true,
                session: before_mode_switch,
            })
            .unwrap();
        assert_eq!(column.placement(), SidePlacement::RailOverlay);
        column.reset_for_mode_change();
        assert_ne!(column.rail_session(), before_mode_switch);
        assert_eq!(column.placement(), SidePlacement::Rail);
        assert_eq!(
            column.arrangement(ChromeMode::Top),
            Arrangement::Top {
                rest: ColumnRest::Rail,
            }
        );
    }

    #[test]
    fn page_press_closes_requested_rail_and_hidden_overlays() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path(), 1240);
        column.set_rest(ColumnRest::Rail).unwrap();
        column.native_event(NativeColumnEvent::TreeAvailable(true));
        assert!(matches!(
            column
                .command(ColumnIntent::Show { keyboard: true })
                .unwrap(),
            ColumnFocus::CurrentRow { keyboard: true }
        ));
        assert_eq!(column.placement(), SidePlacement::RailOverlay);
        column.native_event(NativeColumnEvent::PagePress);
        assert_eq!(column.placement(), SidePlacement::Rail);
        column
            .command(ColumnIntent::SetRest(ColumnRest::Hidden))
            .unwrap();
        column.command(ColumnIntent::ToggleHidden).unwrap();
        assert_eq!(column.placement(), SidePlacement::HiddenOverlay);
        column.native_event(NativeColumnEvent::PagePress);
        assert_eq!(column.placement(), SidePlacement::Hidden);
    }

    #[test]
    fn leaving_the_window_closes_hover_and_discards_late_presence_reports() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path(), 1240);
        column.set_rest(ColumnRest::Rail).unwrap();
        column.native_event(NativeColumnEvent::TreeAvailable(true));
        let enter = ColumnIntent::RailPresence {
            inside: true,
            session: column.rail_session(),
        };
        column.command(enter).unwrap();
        assert_eq!(column.placement(), SidePlacement::RailOverlay);
        column.native_event(NativeColumnEvent::PointerLeftColumn);
        column.command(enter).unwrap();
        assert_eq!(column.placement(), SidePlacement::Rail);
    }

    #[test]
    fn narrow_open_has_rail_disclosure_and_retains_the_open_preference() {
        use crate::window_layout::{Size, WindowLayout};
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path(), 1240);
        column.native_event(NativeColumnEvent::TreeAvailable(true));
        for (width, column_width, page_x) in [(899, 44, 44), (900, 264, 264)] {
            column.resize(width);
            let size = Size { width, height: 800 };
            let layout = WindowLayout::new(size, column.arrangement(ChromeMode::Left));
            assert_eq!(layout.rest(), ColumnRest::Open);
            assert_eq!(layout.column().unwrap().width, column_width);
            assert_eq!(
                (layout.content().x, layout.content().width),
                (page_x, width - page_x)
            );
            if width == 899 {
                column
                    .command(ColumnIntent::Show { keyboard: true })
                    .unwrap();
                assert_eq!(column.placement(), SidePlacement::RailOverlay);
            }
        }
        assert_eq!(
            WindowColumn::load(dir.path(), 1240).rest(),
            ColumnRest::Open
        );
    }

    #[test]
    fn activating_a_row_dismisses_the_requested_rail_even_after_pointer_entry() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path(), 1240);
        column.set_rest(ColumnRest::Rail).unwrap();
        column.native_event(NativeColumnEvent::TreeAvailable(true));
        let enter = ColumnIntent::RailPresence {
            inside: true,
            session: column.rail_session(),
        };
        column
            .command(ColumnIntent::Show { keyboard: true })
            .unwrap();
        column.command(enter).unwrap();
        column.command(ColumnIntent::RowActivated).unwrap();
        assert_eq!(column.placement(), SidePlacement::Rail);
        column.command(enter).unwrap();
        column.command(ColumnIntent::RowActivated).unwrap();
        assert_eq!(column.placement(), SidePlacement::RailOverlay);
    }

    #[test]
    fn escape_suppresses_hover_until_the_pointer_leaves() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path(), 1240);
        column.set_rest(ColumnRest::Rail).unwrap();
        column.native_event(NativeColumnEvent::TreeAvailable(true));
        let session = column.rail_session();
        let enter = ColumnIntent::RailPresence {
            inside: true,
            session,
        };
        column.command(enter).unwrap();
        assert!(matches!(
            column.native_event(NativeColumnEvent::Escape {
                column_focused: false
            }),
            Some(ColumnFocus::Page)
        ));
        column.command(enter).unwrap();
        assert_eq!(column.placement(), SidePlacement::Rail);
        column
            .command(ColumnIntent::RailPresence {
                inside: false,
                session,
            })
            .unwrap();
        column.command(enter).unwrap();
        assert_eq!(column.placement(), SidePlacement::RailOverlay);
    }
}
