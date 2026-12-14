pub(super) use crate::browser::MutePolicy;

/// Combines automatic background/retired muting with the user's own mute toggle.
/// A system-muted view stays silent even when the user unmutes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MuteState {
    system: bool,
    user: bool,
}

impl MuteState {
    pub(crate) fn system_muted(self) -> bool {
        self.system
    }

    pub(crate) fn effective(self) -> bool {
        self.system || self.user
    }

    pub(crate) fn set_system(&mut self, muted: bool) -> bool {
        self.system = muted;
        self.effective()
    }

    pub(crate) fn set_user(&mut self, muted: bool) -> bool {
        self.user = muted;
        self.effective()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_mute_always_wins_over_user_unmute_and_preserves_user_mute() {
        let mut mute = MuteState::default();
        assert!(!mute.effective());

        assert!(mute.set_system(true));
        assert!(mute.set_user(false));
        assert!(mute.effective());

        assert!(mute.set_user(true));
        assert!(mute.set_system(false));
        assert!(mute.user);
        assert!(!mute.system_muted());

        assert!(!mute.set_user(false));
        assert!(mute.set_system(true));
    }
}
