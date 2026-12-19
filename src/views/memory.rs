use url::Url;

use crate::{
    browser::{CaptureKind, Move, VisitId},
    capture::{parse_dom_capture, DomCapture},
    days::{self, Civil, Transitions},
    naming,
};

use super::{view_tree, ChromeEffect, DocumentKey, EngineEffect, Error, Update, ViewKey, Views};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CaptureId(pub i64);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CaptureTicket {
    pub document: DocumentKey,
    pub expected_url: Url,
    pub serial: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedCaptureSummary {
    pub id: CaptureId,
    pub kind: CaptureKind,
    pub when: String,
    pub captured_at_ms: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedCapture {
    pub id: CaptureId,
    pub kind: CaptureKind,
    pub title: String,
    pub document_url: Url,
    pub citation_url: Option<Url>,
    pub text: String,
    pub when: String,
    pub captured_at_ms: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedTextView {
    pub page: VisitId,
    pub page_title: String,
    pub page_url: Url,
    pub site: String,
    pub items: Vec<SavedCaptureSummary>,
    pub selected: SavedCapture,
}

pub(super) struct PendingCapture {
    pub ticket: CaptureTicket,
    pub kind: CaptureKind,
}

pub(super) fn capture_when(captured_at_ms: i64, today: &Civil, zone: &Transitions) -> String {
    let at = Civil::at(captured_at_ms, zone);
    format!("{} at {}", at.label(today), at.clock())
}

impl Views {
    pub fn saved_text(
        &self,
        page: VisitId,
        selected: Option<CaptureId>,
    ) -> Result<Option<SavedTextView>, Error> {
        self.saved_text_at(page, selected, days::now_ms())
    }

    pub(crate) fn saved_text_at(
        &self,
        page: VisitId,
        selected: Option<CaptureId>,
        now_ms: i64,
    ) -> Result<Option<SavedTextView>, Error> {
        if !self.browser.contains_visit(page)? {
            return Ok(None);
        }
        let captures = self.browser.captures(page)?;
        if captures.is_empty() {
            return Ok(None);
        }
        let chosen = match selected {
            Some(id) => match captures.iter().find(|capture| capture.id == id.0) {
                Some(capture) => capture,
                None => return Ok(None),
            },
            None => captures
                .iter()
                .find(|capture| capture.kind == CaptureKind::Page)
                .unwrap_or(&captures[0]),
        };
        let visit = self.browser.visit(page)?;
        let today = Civil::at(now_ms, &self.zone);
        let items = captures
            .iter()
            .map(|capture| SavedCaptureSummary {
                id: CaptureId(capture.id),
                kind: capture.kind,
                when: capture_when(capture.captured_at, &today, &self.zone),
                captured_at_ms: capture.captured_at,
            })
            .collect();
        let selected = SavedCapture {
            id: CaptureId(chosen.id),
            kind: chosen.kind,
            title: chosen.title.clone(),
            document_url: chosen.document_url.clone(),
            citation_url: chosen.citation_url.clone(),
            text: chosen.text.clone(),
            when: capture_when(chosen.captured_at, &today, &self.zone),
            captured_at_ms: chosen.captured_at,
        };
        Ok(Some(SavedTextView {
            page,
            page_title: naming::page_name(&visit.title, &visit.url),
            site: naming::site_key(&visit.url).to_owned(),
            page_url: visit.url,
            items,
            selected,
        }))
    }

    pub(super) fn maybe_auto_capture(&mut self, key: ViewKey, update: &mut Update) {
        if !self.capture_enabled || self.shown != Some(key) {
            return;
        }
        let Some((document, expected_url)) = self.views.get(&key).and_then(|view| {
            if view.issued_pending() {
                return None;
            }
            let document = view.document(key)?;
            let expected_url = view.navigation.current.as_ref()?.page_url.clone();
            if view.auto_captured.as_ref() == Some(&(document, expected_url.clone())) {
                return None;
            }
            if view.pending_capture.as_ref().is_some_and(|p| {
                p.ticket.document == document && p.ticket.expected_url == expected_url
            }) {
                return None;
            }
            Some((document, expected_url))
        }) else {
            return;
        };
        let serial = self.next_serial();
        let ticket = CaptureTicket {
            document,
            expected_url: expected_url.clone(),
            serial,
        };
        let view = self.views.get_mut(&key).expect("checked live");
        view.pending_capture = Some(PendingCapture {
            ticket: ticket.clone(),
            kind: CaptureKind::Page,
        });
        view.auto_captured = Some((document, expected_url));
        update.engine.push(EngineEffect::Capture {
            ticket,
            kind: CaptureKind::Page,
        });
    }

    pub(super) fn set_capture_enabled(
        &mut self,
        enabled: bool,
        update: &mut Update,
    ) -> Result<(), Error> {
        self.browser.set_capture_enabled(enabled)?;
        let was_enabled = self.capture_enabled;
        self.capture_enabled = enabled;
        if !enabled {
            for view in self.views.values_mut() {
                if let Some(pending) = view
                    .pending_capture
                    .take_if(|p| p.kind == CaptureKind::Page)
                {
                    if view.auto_captured.as_ref()
                        == Some(&(pending.ticket.document, pending.ticket.expected_url))
                    {
                        view.auto_captured = None;
                    }
                }
            }
        } else if !was_enabled {
            if let Some(shown) = self.shown {
                if let Some(view) = self.views.get_mut(&shown) {
                    view.auto_captured = None;
                }
                self.maybe_auto_capture(shown, update);
            }
        }
        Ok(())
    }

    pub(super) fn captured(
        &mut self,
        ticket: CaptureTicket,
        raw_json: String,
    ) -> Result<(), Error> {
        let Some(view) = self.views.get_mut(&ticket.document.view) else {
            return Ok(());
        };
        let Some(pending) = view.pending_capture.take_if(|p| p.ticket == ticket) else {
            return Ok(());
        };
        if pending.kind == CaptureKind::Page && !self.capture_enabled {
            return Ok(());
        }
        if !self.shows(ticket.document) {
            return Ok(());
        }
        let Ok(DomCapture::Ready(payload)) = parse_dom_capture(&raw_json, pending.kind) else {
            return Ok(());
        };
        let Some(view) = self.views.get(&ticket.document.view) else {
            return Ok(());
        };
        let Some(current) = view.navigation.current.as_ref() else {
            return Ok(());
        };
        if current.page_url != ticket.expected_url || payload.document_url != ticket.expected_url {
            return Ok(());
        }
        if self
            .browser
            .capture_for_document(&view.navigation, current, *payload)?
            .is_some()
        {
            self.page_facts = None;
            #[cfg(feature = "sync")]
            self.poke_sync();
        }
        Ok(())
    }

    pub(super) fn remember_selection(
        &mut self,
        document: DocumentKey,
        raw_json: String,
        update: &mut Update,
    ) -> Result<(), Error> {
        if !self.shows(document) {
            return Ok(());
        }
        let Some(view) = self.views.get(&document.view) else {
            return Ok(());
        };
        let Some(current) = view.navigation.current.as_ref() else {
            return Ok(());
        };
        match parse_dom_capture(&raw_json, CaptureKind::Selection) {
            Ok(DomCapture::Blocked) => {
                update.chrome.push(ChromeEffect::Notice(
                    "Form fields and pages with a password are never remembered.".into(),
                ));
            }
            Ok(DomCapture::Empty) => {
                update.chrome.push(ChromeEffect::Notice(
                    "Select the text of the post or article to remember.".into(),
                ));
            }
            Ok(DomCapture::Ready(payload)) => {
                if payload.document_url != current.page_url {
                    return Ok(());
                }
                if self
                    .browser
                    .capture_for_document(&view.navigation, current, *payload)?
                    .is_some()
                {
                    self.page_facts = None;
                    #[cfg(feature = "sync")]
                    self.poke_sync();
                    update
                        .chrome
                        .push(ChromeEffect::Notice("Selection saved.".into()));
                }
            }
            Err(_) => {}
        }
        Ok(())
    }

    pub(super) fn open_saved_live(
        &mut self,
        id: CaptureId,
        update: &mut Update,
    ) -> Result<(), Error> {
        let Some(capture) = self.browser.capture_optional(id.0)? else {
            return Err(Error::Gone("This saved text no longer exists.".into()));
        };
        if !self.browser.contains_visit(capture.visit)? {
            return Err(Error::Gone("This page no longer exists.".into()));
        }
        let visit = self.browser.visit(capture.visit)?;
        let (tree, place) = {
            let all = self.all_forest()?;
            let Some(tree) = all.tree_of(capture.visit) else {
                return Err(Error::Gone("This page no longer exists.".into()));
            };
            let Some(summary) = all.tree(tree) else {
                return Err(Error::Gone("This page no longer exists.".into()));
            };
            (tree, summary.place)
        };
        if !place.is_tab() {
            let to = if place.open_elsewhere().is_some() {
                Move::Continue
            } else {
                Move::Open
            };
            self.browser.place_tree(tree, to)?;
            self.moved_places();
        }
        let target = capture
            .citation_url
            .as_ref()
            .unwrap_or(&capture.document_url);
        if target == &visit.url {
            if self.forest()?.is_drawn(capture.visit) {
                self.open(capture.visit, update)?;
            } else {
                self.restore_into_tree(capture.visit, tree, update)?;
            }
        } else {
            let forest = self.forest()?;
            let target_view = self
                .views
                .iter()
                .filter(|(_, view)| view_tree(view, &forest) == Some(tree))
                .max_by_key(|(_, view)| view.shown_at)
                .map(|(&key, _)| key);
            let key = self.load(
                target_view,
                super::Arrival::Add,
                update,
                |browser, navigation| browser.open_saved_link(navigation, &capture),
            )?;
            self.show(key, update);
        }
        update.chrome.push(ChromeEffect::EnterPage);
        Ok(())
    }
}
