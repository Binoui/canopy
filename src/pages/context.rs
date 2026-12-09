use std::{
    cell::RefCell,
    path::Path,
    rc::{Rc, Weak},
};

use anyhow::{Context, Result};
use url::Url;

use super::{
    blocking::Blocking,
    engine::{webkit::WebKitEngine, DownloadEvent, DownloadSink, Engine, Fetched},
    PageEvent,
};
use crate::{browser::VisitId, chrome::Favicons, logins::Login, ui::LoginSources};

type Observer = RefCell<Option<Rc<dyn Fn(PageEvent)>>>;
type RecordDownload = dyn Fn(VisitId, &Path, u64, Option<&Url>) -> Result<()>;

pub(crate) type FillShortcutCheck = Rc<dyn Fn(&gtk::Window, &gdk::EventKey) -> bool>;

pub(crate) struct PopupLogins {
    pub sources: Rc<LoginSources>,
    pub handoff_save: Rc<dyn Fn(Login)>,
    pub notify_info: Rc<dyn Fn(String)>,
    pub notify_error: Rc<dyn Fn(String)>,
    pub on_never_saved: Rc<dyn Fn()>,
    pub is_fill_shortcut: FillShortcutCheck,
}

/// What every page of one window shares: the engine's profile, content blocking, and where
/// page-wide events go.
pub struct PageContext {
    engine: Rc<dyn Engine>,
    pub(super) blocking: Rc<Blocking>,
    record: RefCell<Option<Rc<RecordDownload>>>,
    observer: Observer,
    popup_logins: RefCell<Option<Rc<PopupLogins>>>,
}

impl PageContext {
    pub fn new(data_dir: &Path) -> Result<Rc<Self>> {
        let engine: Rc<dyn Engine> = WebKitEngine::new(data_dir)?;
        let state = Rc::new_cyclic(|weak: &Weak<Self>| Self {
            blocking: Rc::new(Blocking::new(data_dir, weak.clone(), engine.clone())),
            engine,
            record: RefCell::new(None),
            observer: RefCell::new(None),
            popup_logins: RefCell::new(None),
        });
        let sink: Weak<dyn DownloadSink> = Rc::downgrade(&state) as Weak<Self>;
        state.engine.report_downloads(sink);
        Ok(state)
    }

    pub(super) fn engine(&self) -> &Rc<dyn Engine> {
        &self.engine
    }

    pub fn favicons(&self) -> Rc<Favicons> {
        self.engine.favicons()
    }

    pub fn observe(&self, callback: impl Fn(PageEvent) + 'static) {
        *self.observer.borrow_mut() = Some(Rc::new(callback));
    }

    pub(super) fn emit(&self, event: PageEvent) {
        let observer = self.observer.borrow().clone();
        if let Some(observer) = observer {
            observer(event);
        }
    }

    pub(super) fn record_downloads(
        &self,
        record: impl Fn(VisitId, &Path, u64, Option<&Url>) -> Result<()> + 'static,
    ) {
        *self.record.borrow_mut() = Some(Rc::new(record));
    }

    fn remember_download(&self, page: VisitId, path: &Path, source: Option<&Url>) -> Result<()> {
        let size = std::fs::metadata(path)?.len();
        let record = self
            .record
            .borrow()
            .clone()
            .context("Download writer is unavailable.")?;
        record(page, path, size, source)
    }

    pub(crate) fn set_popup_logins(&self, logins: Rc<PopupLogins>) {
        *self.popup_logins.borrow_mut() = Some(logins);
    }

    pub(super) fn popup_logins(&self) -> Option<Rc<PopupLogins>> {
        self.popup_logins.borrow().clone()
    }

    pub(super) fn fetch_without_cookies(
        &self,
        url: &Url,
        limit: usize,
    ) -> impl std::future::Future<Output = Result<Fetched>> + 'static {
        self.engine.fetch_without_cookies(url, limit)
    }
}

impl DownloadSink for PageContext {
    fn download(&self, event: DownloadEvent, page: Option<VisitId>, source: Option<&Url>) {
        if let (DownloadEvent::Saved(path), Some(page)) = (&event, page) {
            match self.remember_download(page, path, source) {
                Ok(()) => self.emit(PageEvent::Changed),
                Err(error) => self.emit(PageEvent::Error(format!(
                    "The file was saved, but could not be added to its page. {error}"
                ))),
            }
        }
        self.emit(PageEvent::Download(event));
    }
}
