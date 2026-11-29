use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::window_layout::{ColumnPlacement, ColumnRest};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnIntent {
    SetRest(ColumnRest),
    ToggleHidden,
    Show,
    RailPresence { inside: bool, session: u64 },
}

pub(super) struct WindowColumn {
    path: PathBuf,
    available: bool,
    fullscreen: bool,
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
    Escape { column_focused: bool },
    TreeAvailable(bool),
    Fullscreen(bool),
}

pub(super) enum ColumnFocus {
    Keep,
    CurrentRow,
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
    pub(super) fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("column");
        let rest = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| ColumnRest::parse(text.trim()))
            .unwrap_or_default();
        Self {
            path,
            available: false,
            fullscreen: false,
            disclosure: rest.into(),
            rail_session: 0,
        }
    }

    pub(super) fn rest(&self) -> ColumnRest {
        match self.disclosure {
            Disclosure::Hidden { .. } => ColumnRest::Hidden,
            Disclosure::Rail(_) => ColumnRest::Rail,
            Disclosure::Docked => ColumnRest::Open,
        }
    }

    pub(super) fn rail_session(&self) -> u64 {
        self.rail_session
    }

    pub(super) fn placement(&self) -> ColumnPlacement {
        if self.fullscreen {
            return ColumnPlacement::Fullscreen(self.rest());
        }
        if !self.available {
            return ColumnPlacement::Unavailable(self.rest());
        }
        match self.disclosure {
            Disclosure::Hidden { open: false } => ColumnPlacement::Hidden,
            Disclosure::Hidden { open: true } => ColumnPlacement::HiddenOverlay,
            Disclosure::Rail(RailDisclosure::Hovered | RailDisclosure::Requested) => {
                ColumnPlacement::RailOverlay
            }
            Disclosure::Rail(_) => ColumnPlacement::Rail,
            Disclosure::Docked => ColumnPlacement::Docked,
        }
    }

    fn reset(&mut self, rest: ColumnRest) {
        self.disclosure = rest.into();
        self.rail_session = self.rail_session.wrapping_add(1);
    }

    fn set_rest(&mut self, rest: ColumnRest) -> Result<()> {
        if rest != self.rest() {
            crate::atomic_file::write(&self.path, format!("{}\n", rest.as_str()))
                .context("Could not save the Column setting")?;
            self.reset(rest);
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
            ColumnIntent::Show => {
                match &mut self.disclosure {
                    Disclosure::Hidden { open } => *open = true,
                    Disclosure::Rail(rail) => *rail = RailDisclosure::Requested,
                    Disclosure::Docked => {}
                }
                ColumnFocus::CurrentRow
            }
            ColumnIntent::RailPresence { inside, session } => {
                if session == self.rail_session {
                    if let Disclosure::Rail(rail) = &mut self.disclosure {
                        use RailDisclosure::*;
                        *rail = match (*rail, inside) {
                            (Resting | Requested, true) => Hovered,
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
                self.reset(self.rest());
            }
            Fullscreen(fullscreen) if self.fullscreen != fullscreen => {
                self.fullscreen = fullscreen;
                self.reset(self.rest());
            }
            PagePress if self.available && !self.fullscreen => match &mut self.disclosure {
                Hidden { open: open @ true } => *open = false,
                Rail(rail @ Requested) => *rail = Resting,
                _ => return None,
            },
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_invalid_preferences_default_to_rail() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(WindowColumn::load(dir.path()).rest(), ColumnRest::Rail);
        for contents in [b"unknown".as_slice(), b"\xff"] {
            std::fs::write(dir.path().join("column"), contents).unwrap();
            assert_eq!(WindowColumn::load(dir.path()).rest(), ColumnRest::Rail);
        }
    }

    #[test]
    fn preference_survives_restart_and_a_failed_write_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path());
        for rest in [ColumnRest::Open, ColumnRest::Hidden, ColumnRest::Rail] {
            column.set_rest(rest).unwrap();
            assert_eq!(WindowColumn::load(dir.path()).rest(), rest);
        }
        std::fs::create_dir(dir.path().join("column.tmp")).unwrap();
        assert!(column.set_rest(ColumnRest::Open).is_err());
        assert_eq!(column.rest(), ColumnRest::Rail);
        assert_eq!(WindowColumn::load(dir.path()).rest(), ColumnRest::Rail);
    }

    #[test]
    fn a_late_rail_report_cannot_reopen_after_fullscreen_or_mode_change() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path());
        column.native_event(NativeColumnEvent::TreeAvailable(true));
        let session = column.rail_session();
        let enter = ColumnIntent::RailPresence {
            inside: true,
            session,
        };
        column.command(enter).unwrap();
        assert_eq!(column.placement(), ColumnPlacement::RailOverlay);
        column.native_event(NativeColumnEvent::Fullscreen(true));
        assert_eq!(
            column.placement(),
            ColumnPlacement::Fullscreen(ColumnRest::Rail)
        );
        column.native_event(NativeColumnEvent::Fullscreen(false));
        column.command(enter).unwrap();
        assert_eq!(column.placement(), ColumnPlacement::Rail);
        let session = column.rail_session();
        column
            .command(ColumnIntent::SetRest(ColumnRest::Open))
            .unwrap();
        assert_eq!(column.placement(), ColumnPlacement::Docked);
        column
            .command(ColumnIntent::SetRest(ColumnRest::Rail))
            .unwrap();
        column
            .command(ColumnIntent::RailPresence {
                inside: true,
                session,
            })
            .unwrap();
        assert_eq!(column.placement(), ColumnPlacement::Rail);
    }

    #[test]
    fn page_press_closes_requested_rail_and_hidden_overlays() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path());
        column.native_event(NativeColumnEvent::TreeAvailable(true));
        assert!(matches!(
            column.command(ColumnIntent::Show).unwrap(),
            ColumnFocus::CurrentRow
        ));
        assert_eq!(column.placement(), ColumnPlacement::RailOverlay);
        column.native_event(NativeColumnEvent::PagePress);
        assert_eq!(column.placement(), ColumnPlacement::Rail);
        column
            .command(ColumnIntent::SetRest(ColumnRest::Hidden))
            .unwrap();
        column.command(ColumnIntent::ToggleHidden).unwrap();
        assert_eq!(column.placement(), ColumnPlacement::HiddenOverlay);
        column.native_event(NativeColumnEvent::PagePress);
        assert_eq!(column.placement(), ColumnPlacement::Hidden);
    }

    #[test]
    fn escape_suppresses_hover_until_the_pointer_leaves() {
        let dir = tempfile::tempdir().unwrap();
        let mut column = WindowColumn::load(dir.path());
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
        assert_eq!(column.placement(), ColumnPlacement::Rail);
        column
            .command(ColumnIntent::RailPresence {
                inside: false,
                session,
            })
            .unwrap();
        column.command(enter).unwrap();
        assert_eq!(column.placement(), ColumnPlacement::RailOverlay);
    }
}
