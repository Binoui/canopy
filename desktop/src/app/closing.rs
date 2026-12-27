//! Gives pages with unsaved changes a chance to stop their tab from closing.

use super::*;

/// How long a page may take to answer. A page that hangs must still close.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(3);

pub(super) struct Closing {
    change: Change,
    request: u32,
    /// The page being asked. Pages are asked in turn, so only one warning shows at a time.
    document: u32,
    rest: Vec<u32>,
    /// The page to return to if a warning had to bring another one forward.
    from: Option<VisitId>,
}

impl Shell {
    pub(super) fn change(&mut self, change: Change, cx: &mut Context<Self>) {
        self.flush_notes();
        cx.notify();
        let mut rest = self.closes(&change);
        if let Some(&document) = rest
            .iter()
            .find(|doc| self.dialogs.get(doc).is_some_and(|d| d.leaving))
        {
            return self.reveal_dialog(document, cx);
        }
        if self.closing.iter().any(|c| rest.contains(&c.document)) {
            return;
        }
        rest.sort_by_key(|doc| self.viewing(*doc));
        self.ask_next(
            Closing {
                change,
                request: 0,
                document: 0,
                rest,
                from: None,
            },
            cx,
        );
    }

    /// The live pages this change would discard.
    fn closes(&self, change: &Change) -> Vec<u32> {
        let closes = |visit| match *change {
            Change::ClosePage(id) => visit == id,
            Change::Close(tree) => self.forest.tree_of(visit) == Some(tree),
            Change::PinPage(_)
            | Change::PinTree(_)
            | Change::Bookmark(_)
            | Change::MoveTab(_)
            | Change::Undo => false,
        };
        self.live_pages
            .iter()
            .filter(|p| closes(p.committed.visit))
            .map(|p| p.document)
            .collect()
    }

    fn ask_next(&mut self, mut closing: Closing, cx: &mut Context<Self>) {
        if let Some(document) = closing.rest.pop() {
            self.next_request += 1;
            closing.request = self.next_request;
            closing.document = document;
            self.page
                .send(format!("ask-close {} {document}", closing.request));
            let request = closing.request;
            self.closing.push(closing);
            return cx
                .spawn(async move |this, cx| {
                    async_io::Timer::after(PATIENCE).await;
                    let _ = this.update(cx, |s, cx| s.give_up(request, cx));
                })
                .detach();
        }
        if let Err(e) = self.apply(closing.change, cx) {
            return self.failure(e.to_string(), cx);
        }
        if let Some(from) = closing.from
            && self.forest.current() != Some(from)
            && !self.organization.closed.contains(&from)
            && let Some(tree) = self.forest.tree_of(from)
            && self.forest.tree(tree).is_some_and(|t| t.place.is_tab())
        {
            self.navigate(Act::Select(from), cx);
        }
    }

    pub(super) fn close_allowed(&mut self, request: u32, cx: &mut Context<Self>) {
        if let Some(index) = self.closing.iter().position(|c| c.request == request) {
            let closing = self.closing.remove(index);
            self.ask_next(closing, cx);
        }
    }

    fn give_up(&mut self, request: u32, cx: &mut Context<Self>) {
        let hung = self
            .closing
            .iter()
            .any(|c| c.request == request && !self.dialogs.contains_key(&c.document));
        if hung {
            self.close_allowed(request, cx);
            cx.notify();
        }
    }

    pub(super) fn keep_open(&mut self, document: u32) {
        self.closing.retain(|c| c.document != document);
    }

    /// Brings a page forward if it objects to closing while something else is showing.
    pub(super) fn show_closing(&mut self, document: u32, cx: &mut Context<Self>) {
        let current = self.forest.current();
        if let Some(closing) = self.closing.iter_mut().find(|c| c.document == document) {
            closing.from = closing.from.or(current);
            self.reveal_dialog(document, cx);
        }
    }

    fn reveal_dialog(&mut self, document: u32, cx: &mut Context<Self>) {
        if self.focused_dialog() != Some(document)
            && let Some(page) = self.live_pages.iter().find(|p| p.document == document)
        {
            self.navigate(Act::Select(page.committed.visit), cx);
        }
    }
}
