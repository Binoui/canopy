use super::{
    AddressScope, Arrival, BrowserStep, ChromeEffect, Error, TreeId, Update, View, ViewKey, Views,
    Visibility, VisitId,
};
use crate::browser::{ImageSettings, ImageTab, NamedSession, NoteVersion, SessionId};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceAction {
    CreateNote(AddressScope),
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
        session: Option<SessionId>,
    },
    RenameSession {
        session: SessionId,
        title: String,
    },
    Ungroup(SessionId),
    KeepSessionImages {
        session: SessionId,
        keep: bool,
    },
    RequestImage(VisitId),
    KeepImage {
        page: VisitId,
        keep: bool,
    },
    SetImageSettings(ImageSettings),
    ClearImageCache,
    SetImageWifi(bool),
}

impl Views {
    pub fn named_sessions(&self) -> Result<Vec<NamedSession>, Error> {
        Ok(self.browser.named_sessions()?)
    }

    pub fn offline_sessions(&self) -> Result<std::collections::HashSet<SessionId>, Error> {
        Ok(self.browser.offline_sessions()?)
    }

    pub fn note_versions(&self, page: VisitId) -> Result<Vec<NoteVersion>, Error> {
        Ok(self.browser.note_versions(page)?)
    }

    pub fn note_history(&self, page: VisitId) -> Result<Vec<String>, Error> {
        Ok(self.browser.note_history(page)?)
    }

    pub fn save_note(
        &mut self,
        page: VisitId,
        revisions: &[String],
        text: &str,
    ) -> Result<(NoteVersion, Update), Error> {
        let version = match revisions {
            [] => return Err(Error::Input("Open the note before saving.".into())),
            [base] => self.browser.save_note(page, base, text)?,
            reviewed => self.browser.resolve_note(page, reviewed, text)?,
        };
        self.moved_places();
        #[cfg(feature = "sync")]
        self.poke_sync();
        Ok((version, self.publish(Update::default())?))
    }

    pub fn image_tab(&self, page: VisitId) -> Result<ImageTab, Error> {
        Ok(self.browser.image_tab(page)?)
    }

    pub fn image_settings(&self) -> Result<ImageSettings, Error> {
        Ok(self.browser.image_settings()?)
    }

    pub(super) fn workspace(
        &mut self,
        action: WorkspaceAction,
        update: &mut Update,
    ) -> Result<(), Error> {
        use WorkspaceAction::*;
        match action {
            CreateNote(scope) => {
                let target = self.navigation_target(scope)?;
                let page = self.browser.create_note(target, "")?;
                return self.show_created(page, update);
            }
            CreateImage {
                scope,
                title,
                bytes,
            } => {
                let target = self.navigation_target(scope)?;
                let page = self.browser.create_image(target, &title, &bytes)?;
                return self.show_created(page, update);
            }
            NewSession { tree, title } => self.edit_sessions(|groups| {
                remove_tree(groups, tree);
                groups.push(NamedSession {
                    id: SessionId::fresh(),
                    title,
                    trees: vec![tree],
                });
                Ok(())
            })?,
            MoveTree { tree, session } => self.edit_sessions(|groups| {
                if groups
                    .iter()
                    .any(|g| Some(g.id) == session && g.trees.contains(&tree))
                {
                    return Ok(());
                }
                remove_tree(groups, tree);
                if let Some(id) = session {
                    session_mut(groups, id)?.trees.push(tree);
                }
                Ok(())
            })?,
            RenameSession { session, title } => self.edit_sessions(|groups| {
                session_mut(groups, session)?.title = title;
                Ok(())
            })?,
            Ungroup(session) => self.edit_sessions(|groups| {
                groups.retain(|group| group.id != session);
                Ok(())
            })?,
            KeepSessionImages { session, keep } => {
                self.browser.keep_session_images(session, keep)?
            }
            RequestImage(page) => self.browser.request_image(page)?,
            KeepImage { page, keep } => self.browser.keep_image(page, keep)?,
            SetImageSettings(settings) => self.browser.set_image_settings(settings)?,
            ClearImageCache => self.browser.clear_image_cache()?,
            SetImageWifi(wifi) => self.browser.set_image_wifi(wifi)?,
        }
        self.touch();
        Ok(())
    }

    fn edit_sessions(
        &mut self,
        edit: impl FnOnce(&mut Vec<NamedSession>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let before = self.browser.named_sessions()?;
        let mut after = before.clone();
        edit(&mut after)?;
        self.browser.update_sessions(&before, &after)?;
        Ok(())
    }

    fn show_created(&mut self, page: VisitId, update: &mut Update) -> Result<(), Error> {
        self.moved_places();
        self.open(page, update)?;
        update.chrome.push(ChromeEffect::EnterPage);
        Ok(())
    }

    pub(super) fn open_native(
        &mut self,
        page: VisitId,
        step: BrowserStep,
        arrival: Arrival,
        update: &mut Update,
    ) -> Result<(), Error> {
        let mut view = View::default();
        self.browser
            .restore_with_step(&mut view.navigation, page, step)?;
        self.browser
            .select_native(&mut view.navigation, page, Visibility::Selected)?;
        self.moved_places();
        let forest = self.forest()?;
        self.tabs.arrive(&forest, page, arrival);
        let key = if let Some((&key, existing)) =
            self.views.iter().find(|(_, v)| v.page() == Some(page))
        {
            view.shown_at = existing.shown_at;
            key
        } else {
            self.make_room(update);
            ViewKey(self.next_serial())
        };
        self.views.insert(key, view);
        self.show(key, update);
        Ok(())
    }
}

fn session_mut(groups: &mut [NamedSession], id: SessionId) -> Result<&mut NamedSession, Error> {
    groups
        .iter_mut()
        .find(|g| g.id == id)
        .ok_or_else(|| Error::Gone("This session is no longer available.".into()))
}

fn remove_tree(groups: &mut Vec<NamedSession>, tree: TreeId) {
    groups.retain_mut(|group| {
        if group.trees.contains(&tree) {
            group.trees.retain(|id| *id != tree);
            !group.trees.is_empty()
        } else {
            true
        }
    });
}
