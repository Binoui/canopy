use super::{strip::GAP, ChromeFrame};
use crate::browser::VisitId;

#[derive(Default)]
pub(super) struct PinSlots {
    pub playing: Vec<VisitId>,
    pub unread_mail: Option<u32>,
    pub zoom: bool,
}

const ICON: usize = 28;
const PLAYING: usize = 51;
const COMPACT: usize = 18;
const COMPACT_GAP: usize = 2;
const DIGIT: usize = 8;
const MAIL_COUNTED: usize = 46;
const PLAYING_COUNTED: usize = 63;

impl PinSlots {
    pub(super) fn of(frame: &ChromeFrame, here: Option<VisitId>) -> Self {
        let mut playing: Vec<_> = frame
            .playing
            .iter()
            .copied()
            .filter(|&id| Some(id) != here)
            .collect();
        playing.sort_by_key(|id| {
            (
                std::cmp::Reverse(frame.shown.last_shown(*id)),
                id.to_string(),
            )
        });
        Self {
            playing,
            unread_mail: (!frame.mail.accounts.is_empty()).then(|| frame.mail.unread()),
            zoom: here.is_some(),
        }
    }

    pub(super) fn reserved_width(&self, compact: bool) -> usize {
        if compact {
            let count = usize::from(!self.playing.is_empty())
                + usize::from(self.unread_mail.is_some())
                + usize::from(self.zoom);
            return count * COMPACT + count.saturating_sub(1) * COMPACT_GAP + GAP;
        }
        let playing = match self.playing.len() {
            0 => 0,
            1 => PLAYING + GAP,
            n => PLAYING_COUNTED + DIGIT * (n.ilog10() as usize + 1) + GAP,
        };
        let mail = match self.unread_mail {
            None => 0,
            Some(0) => ICON + GAP,
            Some(n) => MAIL_COUNTED + DIGIT * (n.ilog10() as usize + 1) + GAP,
        };
        playing + mail + usize::from(self.zoom) * (ICON + GAP)
    }
}

pub(super) fn stylesheet() -> String {
    format!(
        "#strip{{--pin-icon:{ICON}px;--pin-compact:{COMPACT}px;--pin-compact-gap:{COMPACT_GAP}px;--pin-playing:{PLAYING}px;--pin-digit:{DIGIT}px;          --pin-mail-counted:{MAIL_COUNTED}px;--pin-playing-counted:{PLAYING_COUNTED}px}}"
    )
}
