use canopy::views;
use url::Url;

use super::{input_error, BrowserError, DocumentKey, MobileBrowser, PageId};

#[uniffi::export]
pub fn capture_script(kind: CaptureKind) -> String {
    canopy::capture::android_capture_script(kind.into()).to_owned()
}

#[uniffi::export]
impl MobileBrowser {
    pub fn saved_text(
        &self,
        page: PageId,
        selected: Option<CaptureId>,
    ) -> Result<Option<SavedTextView>, BrowserError> {
        let page = page.parse()?;
        let selected = selected.map(CaptureId::parse).transpose()?;
        let views = self.lock()?;
        Ok(views.saved_text(page, selected)?.map(Into::into))
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, uniffi::Enum)]
pub enum CaptureKind {
    Page,
    Selection,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, uniffi::Record)]
pub struct CaptureId {
    pub value: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct CaptureTicket {
    pub document: DocumentKey,
    pub expected_url: String,
    pub serial: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SavedCaptureSummary {
    pub id: CaptureId,
    pub kind: CaptureKind,
    pub when: String,
    pub captured_at_ms: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SavedCapture {
    pub id: CaptureId,
    pub kind: CaptureKind,
    pub title: String,
    pub document_url: String,
    pub citation_url: Option<String>,
    pub text: String,
    pub when: String,
    pub captured_at_ms: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SavedTextView {
    pub page: PageId,
    pub page_title: String,
    pub page_url: String,
    pub site: String,
    pub items: Vec<SavedCaptureSummary>,
    pub selected: SavedCapture,
}

impl CaptureId {
    pub(super) fn parse(self) -> Result<views::CaptureId, BrowserError> {
        let Self { value } = self;
        if value <= 0 {
            return Err(input_error("capture id", &value.to_string()));
        }
        Ok(views::CaptureId(value))
    }
}

impl CaptureTicket {
    pub(super) fn parse(self) -> Result<Option<views::CaptureTicket>, BrowserError> {
        let Self {
            document,
            expected_url,
            serial,
        } = self;
        let document = document.parse()?;
        let Some(expected_url) = Url::parse(&expected_url).ok() else {
            return Ok(None);
        };
        Ok(Some(views::CaptureTicket {
            document,
            expected_url,
            serial,
        }))
    }
}

impl From<CaptureKind> for views::CaptureKind {
    fn from(kind: CaptureKind) -> Self {
        match kind {
            CaptureKind::Page => Self::Page,
            CaptureKind::Selection => Self::Selection,
        }
    }
}

impl From<views::CaptureKind> for CaptureKind {
    fn from(kind: views::CaptureKind) -> Self {
        match kind {
            views::CaptureKind::Page => Self::Page,
            views::CaptureKind::Selection => Self::Selection,
        }
    }
}

impl From<views::CaptureId> for CaptureId {
    fn from(views::CaptureId(value): views::CaptureId) -> Self {
        Self { value }
    }
}

impl From<views::CaptureTicket> for CaptureTicket {
    fn from(
        views::CaptureTicket {
            document,
            expected_url,
            serial,
        }: views::CaptureTicket,
    ) -> Self {
        Self {
            document: document.into(),
            expected_url: expected_url.into(),
            serial,
        }
    }
}

impl From<views::SavedCaptureSummary> for SavedCaptureSummary {
    fn from(
        views::SavedCaptureSummary {
            id,
            kind,
            when,
            captured_at_ms,
        }: views::SavedCaptureSummary,
    ) -> Self {
        Self {
            id: id.into(),
            kind: kind.into(),
            when,
            captured_at_ms,
        }
    }
}

impl From<views::SavedCapture> for SavedCapture {
    fn from(
        views::SavedCapture {
            id,
            kind,
            title,
            document_url,
            citation_url,
            text,
            when,
            captured_at_ms,
        }: views::SavedCapture,
    ) -> Self {
        Self {
            id: id.into(),
            kind: kind.into(),
            title,
            document_url: document_url.into(),
            citation_url: citation_url.map(Into::into),
            text,
            when,
            captured_at_ms,
        }
    }
}

impl From<views::SavedTextView> for SavedTextView {
    fn from(
        views::SavedTextView {
            page,
            page_title,
            page_url,
            site,
            items,
            selected,
        }: views::SavedTextView,
    ) -> Self {
        Self {
            page: page.into(),
            page_title,
            page_url: page_url.into(),
            site,
            items: items.into_iter().map(Into::into).collect(),
            selected: selected.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        capture_script, AddressScope, BrowserInput, CaptureId, CaptureKind, ChromeEffect,
        DocumentKey, EngineEffect, EngineHistory, MobileBrowser, Observation, OmniboxGroup,
        OmniboxIcon, OmniboxPick, OmniboxQuery,
    };

    #[test]
    fn capture_script_returns_android_dom_capture_for_both_kinds() {
        let page = capture_script(CaptureKind::Page);
        let selection = capture_script(CaptureKind::Selection);
        assert!(page.contains("return capture(false);"));
        assert!(selection.contains("return capture(true);"));
        assert!(!page.contains("messageHandlers"));
        assert!(!selection.contains("messageHandlers"));
    }

    #[test]
    fn mobile_browser_captures_reads_saved_text_and_rejects_stale_document() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();

        let opened = browser
            .send(BrowserInput::Address {
                text: "https://example.org/essay".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let (view, issue) = opened
            .engine
            .iter()
            .find_map(|effect| match effect {
                EngineEffect::Issue { view, id, .. } => Some((*view, *id)),
                _ => None,
            })
            .unwrap();
        browser
            .send(BrowserInput::Issued {
                view,
                issue,
                accepted: true,
            })
            .unwrap();
        browser
            .send(BrowserInput::Observe {
                view,
                at_ms: 10,
                observation: Observation::Started {
                    url: "https://example.org/essay".into(),
                },
            })
            .unwrap();
        let committed = browser
            .send(BrowserInput::Observe {
                view,
                at_ms: 20,
                observation: Observation::HistoryChanged {
                    url: "https://example.org/essay".into(),
                    history: EngineHistory {
                        entries: vec!["https://example.org/essay".into()],
                        index: 0,
                    },
                },
            })
            .unwrap();
        let showing = committed.frame.unwrap().showing.unwrap();
        let page = showing.page.unwrap().id;
        let doc = showing.document.unwrap();
        assert!(!showing.has_saved_text);

        let finished = browser
            .send(BrowserInput::Observe {
                view,
                at_ms: 30,
                observation: Observation::Finished {
                    url: "https://example.org/essay".into(),
                },
            })
            .unwrap();
        let ticket = finished
            .engine
            .iter()
            .find_map(|effect| match effect {
                EngineEffect::Capture {
                    ticket,
                    kind: CaptureKind::Page,
                } => Some(ticket.clone()),
                _ => None,
            })
            .expect("auto capture ticket emitted");

        let saved = browser
            .send(BrowserInput::Captured {
                ticket,
                raw_json: r#"{"document_url":"https://example.org/essay","title":"Essay","text":"Ginkgo biloba leaves turn golden in autumn.","citation_url":null,"blocked":false}"#.into(),
            })
            .unwrap();
        assert!(saved.frame.unwrap().showing.unwrap().has_saved_text);

        let stale = browser
            .send(BrowserInput::RememberSelection {
                document: DocumentKey {
                    generation: doc.generation + 1,
                    ..doc.clone()
                },
                raw_json: r#"{"document_url":"https://example.org/essay","title":"Essay","text":"Stale selection should not save","citation_url":null,"blocked":false}"#.into(),
            })
            .unwrap();
        assert!(stale.chrome.is_empty());

        let reader = browser.saved_text(page.clone(), None).unwrap().unwrap();
        assert_eq!(reader.items.len(), 1);
        assert_eq!(reader.selected.kind, CaptureKind::Page);
        assert!(reader.selected.text.contains("Ginkgo biloba"));
        assert!(browser
            .saved_text(page.clone(), Some(CaptureId { value: 999_999 }))
            .unwrap()
            .is_none());

        let omni = browser
            .omnibox(OmniboxQuery {
                text: "ginkgo".into(),
                scope: AddressScope::ThisTree,
            })
            .unwrap();
        let section = omni
            .sections
            .iter()
            .find(|s| s.group == OmniboxGroup::SavedText)
            .expect("Saved text omnibox section");
        assert_eq!(section.rows.len(), 1);
        assert_eq!(section.rows[0].icon, OmniboxIcon::Saved);
        assert_eq!(
            section.rows[0].pick,
            OmniboxPick::SavedText {
                page: page.clone(),
                capture: reader.selected.id,
            }
        );

        let picked = browser
            .send(BrowserInput::Pick {
                pick: section.rows[0].pick.clone(),
            })
            .unwrap();
        assert!(picked.engine.is_empty());
        assert_eq!(
            picked.chrome,
            vec![ChromeEffect::SavedText {
                page,
                capture: Some(reader.selected.id),
            }]
        );
    }
}
