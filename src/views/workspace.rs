use super::{
    AddressScope, Arrival, BrowserStep, ChromeEffect, Error, Update, View, ViewKey, Views,
    Visibility, VisitId,
};
use crate::browser::{ImageSettings, ImageTab, NoteVersion, SessionId};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceAction {
    CreateNote(AddressScope),
    CreateImage {
        scope: AddressScope,
        title: String,
        bytes: Vec<u8>,
    },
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
                let target = self.navigation_target(&scope)?;
                let page = self.browser.create_note(target, "")?;
                return self.show_created(page, scope, update);
            }
            CreateImage {
                scope,
                title,
                bytes,
            } => {
                let target = self.navigation_target(&scope)?;
                let page = self.browser.create_image(target, &title, &bytes)?;
                return self.show_created(page, scope, update);
            }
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

    fn show_created(
        &mut self,
        page: VisitId,
        scope: AddressScope,
        update: &mut Update,
    ) -> Result<(), Error> {
        self.moved_places();
        self.open(page, update)?;
        let forest = self.forest()?;
        let from = forest.visit(page).and_then(|page| page.navigation_parent());
        if let Some(from) = from {
            self.tabs.place(&forest, page, from, true);
        }
        if let Some(home) = scope.home() {
            self.settle_in(page, home)?;
        }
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
        self.arrive(&forest, page, arrival);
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
