use super::{input_error, AddressScope, BrowserError, MobileBrowser, PageId, TreeId, Update};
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
pub struct NamedSession {
    pub id: String,
    pub title: String,
    pub trees: Vec<TreeId>,
    pub keep_images: bool,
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
    NewSession {
        tree: TreeId,
        title: String,
    },
    MoveTree {
        tree: TreeId,
        session: Option<String>,
    },
    RenameSession {
        session: String,
        title: String,
    },
    Ungroup {
        session: String,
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
        let session_id = |id: String| id.parse().map_err(|_| input_error("session", &id));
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
            Self::NewSession { tree, title } => Action::NewSession {
                tree: tree.parse()?,
                title,
            },
            Self::MoveTree { tree, session } => Action::MoveTree {
                tree: tree.parse()?,
                session: session.map(session_id).transpose()?,
            },
            Self::RenameSession { session, title } => Action::RenameSession {
                session: session_id(session)?,
                title,
            },
            Self::Ungroup { session } => Action::Ungroup(session_id(session)?),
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
    pub fn named_sessions(&self) -> Result<Vec<NamedSession>, BrowserError> {
        let views = self.lock()?;
        let pins = views.offline_sessions()?;
        Ok(views
            .named_sessions()?
            .into_iter()
            .map(|group| NamedSession {
                id: group.id.to_string(),
                keep_images: pins.contains(&group.id),
                title: group.title,
                trees: group.trees.into_iter().map(Into::into).collect(),
            })
            .collect())
    }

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
    use crate::{BrowserInput, EngineEffect, EngineHistory, Observation, OmniboxPick, Operation};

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
        let edit = |action| browser.send(BrowserInput::Workspace { action }).unwrap();
        edit(WorkspaceAction::NewSession {
            tree: first.clone(),
            title: "Journey".into(),
        });
        let id = browser.named_sessions().unwrap().remove(0).id;
        edit(WorkspaceAction::MoveTree {
            tree: second.clone(),
            session: Some(id.clone()),
        });
        assert_eq!(browser.open_tabs("JOURNEY".into()).unwrap().len(), 2);
        browser
            .send(BrowserInput::TreeAct {
                tree: first.clone(),
                act: crate::TreeAct::Settle,
            })
            .unwrap();
        edit(WorkspaceAction::RenameSession {
            session: id.clone(),
            title: "Spring".into(),
        });
        let group = browser.named_sessions().unwrap().remove(0);
        assert_eq!(group.title, "Spring");
        assert!(group.trees.contains(&first) && group.trees.contains(&second));
        edit(WorkspaceAction::Ungroup { session: id });
        assert!(browser.named_sessions().unwrap().is_empty());
        browser
            .send(BrowserInput::OpenTree {
                tree: first,
                page: None,
            })
            .unwrap();
        assert_eq!(browser.open_tabs(String::new()).unwrap().len(), 2);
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
        assert_eq!(
            browser.open_tabs("body".into()).unwrap()[0].rows[0].page.id,
            page
        );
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
        assert_eq!(browser.open_tabs(String::new()).unwrap()[0].rows.len(), 2);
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
        let rows = browser.outline(Some(tree), String::new()).unwrap();
        assert_eq!(rows[1].parent.as_ref(), Some(&root));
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
