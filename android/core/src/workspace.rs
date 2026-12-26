use super::{session_id, AddressScope, BrowserError, MobileBrowser, PageId, Update};
use canopy::{browser, views};

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum TabKind {
    Web,
    Note,
    Image,
}

impl From<browser::TabKind> for TabKind {
    fn from(kind: browser::TabKind) -> Self {
        match kind {
            browser::TabKind::Web => Self::Web,
            browser::TabKind::Note => Self::Note,
            browser::TabKind::Image => Self::Image,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct NoteVersion {
    pub revision: String,
    pub text: String,
}

impl From<browser::NoteVersion> for NoteVersion {
    fn from(browser::NoteVersion { revision, text }: browser::NoteVersion) -> Self {
        Self { revision, text }
    }
}

#[derive(uniffi::Record)]
pub struct SavedNote {
    pub version: NoteVersion,
    pub update: Update,
}

#[derive(uniffi::Record)]
pub struct ImageTab {
    pub preview: Option<String>,
    pub original: Option<String>,
    pub keep: bool,
    pub status: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum ImageDownload {
    OnDemand,
    Wifi,
    Always,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ImageSettings {
    pub upload_originals: bool,
    pub download: ImageDownload,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum WorkspaceAction {
    CreateNote {
        scope: AddressScope,
    },
    CreateImage {
        scope: AddressScope,
        title: String,
        bytes: Vec<u8>,
    },
    KeepSessionImages {
        session: String,
        keep: bool,
    },
    RequestImage {
        page: PageId,
    },
    KeepImage {
        page: PageId,
        keep: bool,
    },
    SetImageSettings {
        settings: ImageSettings,
    },
    ClearImageCache,
    SetImageWifi {
        wifi: bool,
    },
}

impl WorkspaceAction {
    pub(super) fn parse(self) -> Result<views::WorkspaceAction, BrowserError> {
        use views::WorkspaceAction as Action;
        Ok(match self {
            Self::CreateNote { scope } => Action::CreateNote(scope.parse()?),
            Self::CreateImage {
                scope,
                title,
                bytes,
            } => Action::CreateImage {
                scope: scope.parse()?,
                title,
                bytes,
            },
            Self::KeepSessionImages { session, keep } => Action::KeepSessionImages {
                session: session_id(session)?,
                keep,
            },
            Self::RequestImage { page } => Action::RequestImage(page.parse()?),
            Self::KeepImage { page, keep } => Action::KeepImage {
                page: page.parse()?,
                keep,
            },
            Self::SetImageSettings { settings } => {
                Action::SetImageSettings(browser::ImageSettings {
                    upload_originals: settings.upload_originals,
                    download: match settings.download {
                        ImageDownload::OnDemand => browser::ImageDownload::OnDemand,
                        ImageDownload::Wifi => browser::ImageDownload::Wifi,
                        ImageDownload::Always => browser::ImageDownload::Always,
                    },
                })
            }
            Self::ClearImageCache => Action::ClearImageCache,
            Self::SetImageWifi { wifi } => Action::SetImageWifi(wifi),
        })
    }
}

#[uniffi::export]
impl MobileBrowser {
    pub fn note_versions(&self, page: PageId) -> Result<Vec<NoteVersion>, BrowserError> {
        Ok(self
            .lock()?
            .note_versions(page.parse()?)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub fn note_history(&self, page: PageId) -> Result<Vec<String>, BrowserError> {
        Ok(self.lock()?.note_history(page.parse()?)?)
    }

    pub fn save_note(
        &self,
        page: PageId,
        revisions: Vec<String>,
        text: String,
    ) -> Result<SavedNote, BrowserError> {
        let (version, update) = self.lock()?.save_note(page.parse()?, &revisions, &text)?;
        Ok(SavedNote {
            version: version.into(),
            update: update.into(),
        })
    }

    pub fn image_tab(&self, page: PageId) -> Result<ImageTab, BrowserError> {
        let browser::ImageTab {
            preview,
            original,
            keep,
            status,
        } = self.lock()?.image_tab(page.parse()?)?;
        Ok(ImageTab {
            preview: preview.map(|p| p.to_string_lossy().into_owned()),
            original: original.map(|p| p.to_string_lossy().into_owned()),
            keep,
            status,
        })
    }

    pub fn image_settings(&self) -> Result<ImageSettings, BrowserError> {
        let settings = self.lock()?.image_settings()?;
        Ok(ImageSettings {
            upload_originals: settings.upload_originals,
            download: match settings.download {
                browser::ImageDownload::OnDemand => ImageDownload::OnDemand,
                browser::ImageDownload::Wifi => ImageDownload::Wifi,
                browser::ImageDownload::Always => ImageDownload::Always,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BrowserInput, EngineEffect, EngineHistory, Observation, OmniboxPick, Operation, PaneAction,
        PaneEntry, PaneSession,
    };

    fn new_note(browser: &MobileBrowser, scope: AddressScope) -> crate::Showing {
        let created = browser
            .send(BrowserInput::Workspace {
                action: WorkspaceAction::CreateNote { scope },
            })
            .unwrap();
        assert!(created.engine.iter().all(|effect| matches!(
            effect,
            EngineEffect::Show { .. } | EngineEffect::Retire { .. }
        )));
        let showing = created.frame.unwrap().showing.unwrap();
        assert_eq!(showing.address, None);
        assert_eq!(showing.document, None);
        let page = showing.page.as_ref().unwrap();
        assert_eq!(page.kind, TabKind::Note);
        assert!(page.url.is_empty());
        showing
    }

    #[test]
    fn grouping_open_trees_preserves_closed_members_and_ungroup_keeps_the_trees() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();
        let first = new_note(&browser, AddressScope::NewTree).tree.unwrap().id;
        let second = new_note(&browser, AddressScope::NewTree).tree.unwrap().id;
        let edit = |action| browser.send(BrowserInput::Pane { action }).unwrap();
        let session = || {
            let entries = browser.pane(String::new()).unwrap();
            entries.into_iter().find_map(|entry| match entry {
                PaneEntry::Session { session } => Some(session),
                PaneEntry::Tree { .. } => None,
            })
        };
        edit(PaneAction::NewSession {
            tree: first.clone(),
            with: None,
        });
        let id = session().unwrap().id;
        edit(PaneAction::RenameSession {
            session: id.clone(),
            title: "Journey".into(),
        });
        edit(PaneAction::MoveTree {
            tree: second.clone(),
            session: Some(id.clone()),
        });
        browser
            .send(BrowserInput::Workspace {
                action: WorkspaceAction::KeepSessionImages {
                    session: id.clone(),
                    keep: true,
                },
            })
            .unwrap();
        assert!(session().unwrap().keep_images);
        assert_eq!(browser.tabs("JOURNEY").len(), 2);
        browser
            .send(BrowserInput::TreeAct {
                tree: first.clone(),
                act: crate::TreeAct::Settle,
            })
            .unwrap();
        let trees = |session: PaneSession| {
            let trees = session.trees.into_iter().map(|group| group.tree.id);
            trees.collect::<Vec<_>>()
        };
        assert_eq!(trees(session().unwrap()), [second.clone()]);
        browser
            .send(BrowserInput::OpenTree {
                tree: first.clone(),
                page: None,
            })
            .unwrap();
        assert_eq!(trees(session().unwrap()), [first.clone(), second]);
        browser
            .send(BrowserInput::TreeAct {
                tree: first.clone(),
                act: crate::TreeAct::Settle,
            })
            .unwrap();
        edit(PaneAction::Ungroup { session: id });
        assert!(session().is_none());
        browser
            .send(BrowserInput::OpenTree {
                tree: first,
                page: None,
            })
            .unwrap();
        assert_eq!(browser.tabs("").len(), 2);
    }

    #[test]
    fn stale_note_edits_are_reviewable_and_only_reviewed_versions_are_merged() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();
        let page = new_note(&browser, AddressScope::NewTree).page.unwrap().id;
        let original = browser
            .note_versions(page.clone())
            .unwrap()
            .remove(0)
            .revision;
        let first = browser
            .save_note(page.clone(), vec![original.clone()], "Title\nBody".into())
            .unwrap();
        assert_eq!(
            first
                .update
                .frame
                .unwrap()
                .showing
                .unwrap()
                .page
                .unwrap()
                .name,
            "Title"
        );
        browser
            .save_note(page.clone(), vec![original.clone()], "Offline".into())
            .unwrap();
        assert_eq!(browser.tabs("body")[0].rows[0].page.id, page);
        let versions = browser.note_versions(page.clone()).unwrap();
        assert_eq!(versions.len(), 2);
        browser
            .save_note(page.clone(), vec![original], "Later edit".into())
            .unwrap();
        let reviewed = versions
            .into_iter()
            .map(|version| version.revision)
            .collect();
        browser
            .save_note(page.clone(), reviewed, "Merged\n".into())
            .unwrap();
        let remaining = browser.note_versions(page).unwrap();
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().any(|version| version.text == "Later edit"));
        assert!(remaining.iter().any(|version| version.text == "Merged\n"));
    }

    #[test]
    fn native_tabs_close_reopen_and_resume_without_a_webview() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_string_lossy().into_owned();
        let browser = MobileBrowser::open(path.clone()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();
        let root = new_note(&browser, AddressScope::NewTree);
        let child = new_note(&browser, AddressScope::ThisTree);
        assert_eq!(
            root.tree.as_ref().unwrap().id,
            child.tree.as_ref().unwrap().id
        );
        let root = root.page.unwrap().id;
        let child = child.page.unwrap().id;
        assert_eq!(browser.tabs("")[0].rows.len(), 2);
        let closed = browser
            .send(BrowserInput::CloseTab {
                page: child.clone(),
            })
            .unwrap();
        assert_eq!(
            closed.frame.unwrap().showing.unwrap().page.unwrap().id,
            root
        );
        let reopened = browser
            .send(BrowserInput::OpenPage {
                page: child.clone(),
            })
            .unwrap();
        assert_eq!(reopened.frame.unwrap().open_tabs, 2);
        drop(browser);
        let browser = MobileBrowser::open(path).unwrap();
        let resumed = browser.send(BrowserInput::Resume).unwrap();
        assert!(matches!(
            resumed.engine.as_slice(),
            [EngineEffect::Show { .. }]
        ));
        let shown = resumed.frame.unwrap().showing.unwrap();
        assert_eq!(shown.page.unwrap().id, child);
        let back = browser
            .send(BrowserInput::Back {
                view: shown.view,
                history: EngineHistory {
                    entries: vec![],
                    index: -1,
                },
            })
            .unwrap();
        assert_eq!(back.frame.unwrap().showing.unwrap().page.unwrap().id, root);
    }

    #[test]
    fn a_note_link_opens_a_web_child_and_back_returns_to_the_note() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();
        let note = new_note(&browser, AddressScope::NewTree);
        let root = note.page.unwrap().id;
        let tree = note.tree.unwrap().id;
        let url = "https://example.org/".to_owned();
        let link = browser
            .send(BrowserInput::Pick {
                pick: OmniboxPick::Navigate {
                    url: url.clone(),
                    scope: AddressScope::Branch {
                        tree: tree.clone(),
                        parent: Some(root.clone()),
                    },
                },
            })
            .unwrap();
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, operation, .. }, EngineEffect::Show { .. }] =
            link.engine.as_slice()
        else {
            panic!("expected a new web child");
        };
        assert_eq!(operation, &Operation::LoadUrl { url: url.clone() });
        let history = EngineHistory {
            entries: vec![url.clone()],
            index: 0,
        };
        browser
            .send(BrowserInput::Issued {
                view: *view,
                issue: *id,
                accepted: true,
            })
            .unwrap();
        for observation in [
            Observation::Started { url: url.clone() },
            Observation::HistoryChanged {
                url,
                history: history.clone(),
            },
        ] {
            browser
                .send(BrowserInput::Observe {
                    view: *view,
                    at_ms: 1,
                    observation,
                })
                .unwrap();
        }
        let map = browser.flow().unwrap().unwrap();
        let child = map.cards.iter().find(|card| card.here).unwrap();
        assert_eq!(child.parent.as_ref(), Some(&root));
        let back = browser
            .send(BrowserInput::Back {
                view: *view,
                history,
            })
            .unwrap();
        assert!(!back
            .engine
            .iter()
            .any(|e| matches!(e, EngineEffect::Issue { .. })));
        assert_eq!(back.frame.unwrap().showing.unwrap().page.unwrap().id, root);
    }
}
