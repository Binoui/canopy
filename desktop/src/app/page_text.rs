use super::*;
use canopy::{
    browser::CaptureKind,
    capture::{DomCapture, parse_dom_value},
};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Schedule {
    checks: Option<std::collections::VecDeque<Instant>>,
    pending: Option<u32>,
}

impl Schedule {
    pub fn cancel(&mut self) {
        self.pending = None;
    }

    pub fn loaded(&mut self, now: Instant) {
        self.checks
            .get_or_insert_with(|| [0, 1, 3].map(|s| now + Duration::from_secs(s)).into());
    }

    pub fn route(&mut self, now: Instant) -> Instant {
        self.pending = None;
        let due = now + Duration::from_secs(3);
        self.checks = Some([due].into());
        due
    }

    fn request(&mut self, now: Instant, request: u32) -> bool {
        let Some(checks) = &mut self.checks else {
            return false;
        };
        if checks.front().is_none_or(|&due| due > now) {
            return false;
        }
        while checks.front().is_some_and(|&due| due <= now) {
            checks.pop_front();
        }
        self.pending = Some(request);
        true
    }
}

impl Shell {
    pub(super) fn reading<'a>(
        active: Option<u32>,
        tree: &'a tree::View,
        panes: &'a panes::Panes,
        document: u32,
    ) -> Option<&'a tree::View> {
        if active == Some(document) {
            return (!tree.pending()).then_some(tree);
        }
        let side = if panes.other.doc == Some(document) {
            &panes.other
        } else {
            &panes.reference.as_ref()?.page
        };
        (side.doc == Some(document) && side.loading.is_none() && !side.view.pending())
            .then_some(&side.view)
    }

    pub(super) fn save_page_text(&mut self, cx: &mut Context<Self>) {
        if !self.remember_pages || self.shutting_down {
            return;
        }
        let now = Instant::now();
        for document in [self.document, self.panes.other.doc, self.reference_doc()]
            .into_iter()
            .flatten()
        {
            let Some(view) = Self::reading(
                self.document.filter(|_| self.loading.is_none()),
                &self.tree.view,
                &self.panes,
                document,
            ) else {
                continue;
            };
            let Some(page) = self
                .live_pages
                .iter_mut()
                .find(|p| p.document == document && Some(&p.committed) == view.current())
            else {
                continue;
            };
            let schedule = &mut page.text;
            let request = self.next_request + 1;
            if schedule.request(now, request) {
                self.next_request = request;
                self.page.send(format!("save-text {document} {request}"));
                if let Some(&next) = schedule.checks.as_ref().and_then(|c| c.front()) {
                    Self::wake_text(next, cx);
                }
            }
        }
    }

    pub(super) fn wake_text(at: Instant, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            async_io::Timer::at(at).await;
            let _ = this.update(cx, |s, cx| s.save_page_text(cx));
        })
        .detach();
    }

    pub(super) fn receive_page_text(
        &mut self,
        document: u32,
        request: u32,
        value: serde_json::Value,
    ) {
        if !self.remember_pages {
            return;
        }
        let Some(view) = Self::reading(
            self.document.filter(|_| self.loading.is_none()),
            &self.tree.view,
            &self.panes,
            document,
        ) else {
            return;
        };
        let Some(page) = self.live_pages.iter().find(|p| {
            p.document == document
                && Some(&p.committed) == view.current()
                && p.text.pending == Some(request)
        }) else {
            return;
        };
        let Ok(DomCapture::Ready(payload)) = parse_dom_value(value, CaptureKind::Page) else {
            return;
        };
        if payload.document_url != page.committed.page_url {
            return;
        }
        if let Ok(Some(_)) =
            self.tree
                .browser
                .capture_for_document(&view.navigation, &page.committed, *payload)
        {
            self.replication.engine.poke();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_content_and_hidden_pages() {
        let mut schedule = Schedule::default();
        let now = Instant::now();
        assert!(!schedule.request(now, 1));
        schedule.loaded(now);
        assert!(schedule.request(now, 1));
        assert!(!schedule.request(now, 2));
        assert!(schedule.request(now + Duration::from_secs(1), 2));
        assert!(schedule.request(now + Duration::from_secs(3), 3));
        assert!(!schedule.request(now + Duration::from_secs(4), 4));
        let mut hidden = Schedule::default();
        hidden.loaded(now);
        assert!(hidden.request(now + Duration::from_secs(5), 1));
        assert!(!hidden.request(now + Duration::from_secs(5), 2));
    }

    #[test]
    fn route_invalidates_pending_text_and_waits_even_if_load_finishes() {
        let mut schedule = Schedule::default();
        let now = Instant::now();
        schedule.loaded(now);
        assert!(schedule.request(now, 1));
        schedule.route(now);
        schedule.loaded(now);
        assert_eq!(schedule.pending, None);
        assert!(!schedule.request(now + Duration::from_secs(2), 2));
        assert!(schedule.request(now + Duration::from_secs(3), 2));
        assert!(!schedule.request(now + Duration::from_secs(5), 3));
    }
}
