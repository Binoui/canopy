//! Main-loop coordinator across pluggable mail sources.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

#[cfg(feature = "gui-smoke")]
use std::time::Duration;
use url::Url;

use super::{
    gmail::{GmailSource, Origin},
    helper::{self, HelperSource},
    Mail, MailAsk, MailSource, SignedOut, SourceSnapshot,
};
use crate::{
    pages::Pages,
    ui::mail_settings::{GmailMode, MailSettings},
};

pub struct MailWatch {
    me: Weak<Self>,
    gmail: Rc<GmailSource>,
    helpers: RefCell<Vec<Rc<HelperSource>>>,
    sources: RefCell<Vec<Rc<dyn MailSource>>>,
    #[cfg(feature = "gui-smoke")]
    helper_timeouts: Cell<Option<(Duration, Duration, Duration)>>,
    stopped: Cell<bool>,
    changed: Box<dyn Fn(Vec<SignedOut>)>,
}

impl MailWatch {
    pub fn start(
        pages: Rc<Pages>,
        origin: Option<Origin>,
        settings: MailSettings,
        changed: impl Fn(Vec<SignedOut>) + 'static,
        on_gmail_seen: impl Fn() + 'static,
    ) -> Rc<Self> {
        let initial_helpers = settings.helpers.clone();
        let gmail = GmailSource::new(pages, origin, settings, on_gmail_seen);
        let watch = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            gmail: gmail.clone(),
            helpers: RefCell::new(vec![]),
            sources: RefCell::new(vec![]),
            #[cfg(feature = "gui-smoke")]
            helper_timeouts: Cell::new(None),
            stopped: Cell::new(false),
            changed: Box::new(changed),
        });
        watch.register_source(gmail);
        if !initial_helpers.is_empty() {
            watch.set_helpers(&initial_helpers);
        }
        watch
    }

    fn register_source(&self, source: Rc<dyn MailSource>) {
        let weak = self.me.clone();
        source.connect_changed(Box::new(move |signed_out| {
            if let Some(watch) = weak.upgrade() {
                watch.source_changed(signed_out);
            }
        }));
        self.sources.borrow_mut().push(source);
    }

    pub fn add_source(&self, source: Rc<dyn MailSource>) {
        if self.stopped.get() {
            source.stop();
            return;
        }
        self.register_source(source);
        self.source_changed(vec![]);
    }

    fn source_changed(&self, signed_out: Vec<SignedOut>) {
        if self.stopped.get() {
            return;
        }
        (self.changed)(signed_out);
    }

    pub fn set_gmail_mode(&self, mode: GmailMode, gmail_seen: bool) {
        if self.stopped.get() {
            return;
        }
        self.gmail.set_mode(mode, gmail_seen);
    }

    pub fn set_helpers(&self, wanted: &[String]) {
        if self.stopped.get() {
            return;
        }
        let mut removed_ids = Vec::new();
        let mut stopped_helpers = Vec::new();
        {
            let mut helpers = self.helpers.borrow_mut();
            let mut kept = Vec::with_capacity(helpers.len());
            for helper in helpers.drain(..) {
                if wanted.iter().any(|name| name == helper.helper_name()) {
                    kept.push(helper);
                } else {
                    removed_ids.push(helper.id().clone());
                    stopped_helpers.push(helper);
                }
            }
            *helpers = kept;
        }
        if !removed_ids.is_empty() {
            self.sources
                .borrow_mut()
                .retain(|source| !removed_ids.iter().any(|id| id == source.id()));
            for helper in stopped_helpers {
                helper.stop();
            }
        }

        let mut added = false;
        for name in wanted {
            let already_running = self
                .helpers
                .borrow()
                .iter()
                .any(|h| h.helper_name() == name.as_str());
            if already_running {
                continue;
            }
            let Ok(discovered) = helper::find_helper(name) else {
                continue;
            };
            let source = HelperSource::new(discovered);
            #[cfg(feature = "gui-smoke")]
            if let Some((check, mark_read, unlock)) = self.helper_timeouts.get() {
                source.set_timeouts(check, mark_read, unlock);
            }
            self.helpers.borrow_mut().push(source.clone());
            self.register_source(source);
            added = true;
        }

        if !removed_ids.is_empty() || added {
            self.source_changed(vec![]);
        }
    }

    pub fn mail(&self) -> Mail {
        let snapshots: Vec<SourceSnapshot> = self
            .sources
            .borrow()
            .iter()
            .map(|source| source.snapshot())
            .collect();
        Mail::merge(&snapshots)
    }

    pub fn ask(&self, ask: MailAsk) {
        if self.stopped.get() {
            return;
        }
        match ask {
            MailAsk::Check => self.check_soon(),
            MailAsk::MarkRead {
                source,
                address,
                id,
            } => {
                let target = self
                    .sources
                    .borrow()
                    .iter()
                    .find(|s| s.id() == &source)
                    .cloned();
                if let Some(target) = target {
                    target.mark_read(&address, &id);
                }
            }
            MailAsk::Unlock { source } => {
                let target = self
                    .sources
                    .borrow()
                    .iter()
                    .find(|s| s.id() == &source)
                    .cloned();
                if let Some(target) = target {
                    target.unlock();
                }
            }
        }
    }

    pub fn check_soon(&self) {
        if self.stopped.get() {
            return;
        }
        let sources = self.sources.borrow().clone();
        for source in sources {
            source.check_soon();
        }
    }

    pub fn notice_page(&self, url: &Url, title: &str) {
        if self.stopped.get() {
            return;
        }
        let sources = self.sources.borrow().clone();
        for source in sources {
            source.notice_page(url, title);
        }
    }

    /// Permanently stops timers and in-flight requests. Late answers are ignored.
    pub fn stop(&self) {
        self.stopped.set(true);
        let sources = self.sources.borrow().clone();
        for source in sources {
            source.stop();
        }
    }

    #[cfg(feature = "gui-smoke")]
    pub fn set_helper_timeouts(&self, check: Duration, mark_read: Duration, unlock: Duration) {
        self.helper_timeouts.set(Some((check, mark_read, unlock)));
        for helper in self.helpers.borrow().iter() {
            helper.set_timeouts(check, mark_read, unlock);
        }
    }

    #[cfg(feature = "gui-smoke")]
    pub fn set_gap(&self, gap: Duration) {
        self.gmail.set_gap(gap);
    }

    #[cfg(feature = "gui-smoke")]
    pub fn set_mark_pace(
        &self,
        linger: Duration,
        settle: Duration,
        confirm: Duration,
        unconfirmed: Duration,
    ) {
        self.gmail
            .set_mark_pace(linger, settle, confirm, unconfirmed);
    }
}

impl Drop for MailWatch {
    fn drop(&mut self) {
        self.stop();
    }
}
