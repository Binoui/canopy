use std::rc::{Rc, Weak};

use anyhow::{anyhow, Result};
use gtk::prelude::*;

use crate::browser::VisitId;

use super::{LivePage, Pages};

#[derive(Clone)]
pub(crate) struct SnapshotSource {
    owner: Weak<Pages>,
    page: Weak<LivePage>,
    identity: SnapshotIdentity,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SnapshotIdentity {
    view: crate::browser::ViewId,
    visit: VisitId,
    epoch: u64,
    sequence: u64,
}

impl Pages {
    fn snapshot_page(
        &self,
        visit: VisitId,
        view: Option<crate::browser::ViewId>,
    ) -> Option<Rc<LivePage>> {
        let live = self.branches.live.borrow();
        let hidden = self.branches.hidden.borrow();
        let background = self.branches.background.borrow();
        let hold = self.hold.borrow();
        let other = self.companion();
        live.iter()
            .chain(&other)
            .chain(hidden.iter().map(|h| &h.page))
            .chain(background.iter().map(|h| &h.page))
            .chain(hold.iter().map(|h| &h.outgoing))
            .find(|page| {
                page.current_visit() == Some(visit) && view.is_none_or(|id| page.view() == id)
            })
            .cloned()
    }

    pub(crate) fn snapshot_source(&self, visit: VisitId) -> Option<SnapshotSource> {
        self.snapshot_source_for(&self.snapshot_page(visit, None)?)
    }

    /// The visible text of `visit`, cut at `limit` characters, when a page here holds it:
    /// shown, hidden in memory, or loaded in the background. `None` when none does. Nothing
    /// is loaded or shown to answer.
    pub fn page_text(
        &self,
        visit: VisitId,
        limit: usize,
        done: impl FnOnce(Option<Result<String>>) + 'static,
    ) {
        let Some(page) = self.snapshot_page(visit, None) else {
            return done(None);
        };
        let Some(source) = self.snapshot_source_for(&page) else {
            return done(Some(Err(changing())));
        };
        let native = page.native.clone();
        // The page may move to another document while it answers. Its text is then not
        // this visit's.
        let late = "The page did not give its text in time.";
        super::visible_text(&*native, limit, late, move |text| {
            done(Some(text.and_then(|text| {
                if source.retained() {
                    Ok(text)
                } else {
                    Err(changing())
                }
            })))
        });
    }

    pub(super) fn snapshot_source_for(&self, page: &Rc<LivePage>) -> Option<SnapshotSource> {
        let (document, sequence) = page.capture_document()?;
        Some(SnapshotSource {
            owner: self.me.clone(),
            page: Rc::downgrade(page),
            identity: SnapshotIdentity {
                view: page.view(),
                visit: document.visit,
                epoch: document.epoch,
                sequence,
            },
        })
    }
}

fn changing() -> anyhow::Error {
    anyhow!("The page is moving to another document. Read it again in a moment.")
}

impl SnapshotSource {
    pub(super) fn identity(&self) -> SnapshotIdentity {
        self.identity
    }

    fn page(&self) -> Option<Rc<LivePage>> {
        let page = self.page.upgrade()?;
        let retained = self
            .owner
            .upgrade()?
            .snapshot_page(self.identity.visit, Some(self.identity.view))?;
        if !Rc::ptr_eq(&page, &retained) {
            return None;
        }
        let (document, sequence) = page.capture_document()?;
        (document.visit == self.identity.visit
            && document.epoch == self.identity.epoch
            && sequence == self.identity.sequence)
            .then_some(page)
    }

    pub(crate) fn retained(&self) -> bool {
        self.page().is_some()
    }

    pub(crate) fn allocation(&self) -> Option<(u64, i32)> {
        let page = self.page()?;
        let widget = page.native.widget();
        let scale = widget.scale_factor();
        let rect = widget.allocation();
        let bytes = u64::try_from(rect.width())
            .ok()?
            .checked_mul(u64::try_from(rect.height()).ok()?)?
            .checked_mul(u64::try_from(scale).ok()?.pow(2))?
            .checked_mul(4)?;
        Some((bytes, scale))
    }

    pub(crate) fn snapshot(
        &self,
        cancel: &gio::Cancellable,
        done: impl FnOnce(Option<gtk::cairo::Surface>) + 'static,
    ) {
        let Some(page) = self.page() else {
            done(None);
            return;
        };
        let source = self.clone();
        page.native.snapshot(
            Some(cancel),
            Box::new(move |result| {
                done(result.ok().filter(|_| source.retained()));
            }),
        );
    }
}
