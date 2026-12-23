use super::*;
use anyhow::anyhow;
use canopy::{
    agent::{self, Ask, Host, TEXT_LIMIT},
    browser::{Browser, Held, Planted, Stow},
    instance::Reply,
    session::Seen,
};
use std::{cell::RefCell, collections::HashMap, time::Duration};

struct WindowAgent<'a, 'cx> {
    shell: RefCell<&'a mut Shell>,
    cx: RefCell<&'a mut Context<'cx, Shell>>,
}

impl Shell {
    pub(super) fn answer(&mut self, ask: Ask, reply: Reply, cx: &mut Context<Self>) {
        if self.shutting_down {
            return reply.send(Err(anyhow!("This profile is closing.")));
        }
        let host = WindowAgent {
            shell: RefCell::new(self),
            cx: RefCell::new(cx),
        };
        agent::answer(ask, &host, move |result| reply.send(result));
    }

    fn session_holds(&self) -> Vec<(Held, VisitId)> {
        let mut held = Vec::new();
        for view in [&self.tree.view, &self.panes.other.view]
            .into_iter()
            .chain(self.panes.reference.as_ref().map(|r| &r.page.view))
        {
            if let Some(page) = view.current() {
                held.push((Held::Shown, page.visit));
            }
            if let Some(page) = view.pending_anchor() {
                held.push((Held::Loading, page));
            }
        }
        if let Some((visit, _)) = self.pending_page {
            held.push((Held::Switching, visit));
        }
        for page in &self.live_pages {
            if page.playing {
                held.push((Held::Playing, page.committed.visit));
            }
        }
        held
    }
}

impl Host for WindowAgent<'_, '_> {
    fn look<T>(&self, read: impl FnOnce(&Browser, &Seen) -> Result<T>) -> Result<T> {
        let shell = self.shell.borrow();
        let (loaded, live) = shell
            .live_pages
            .iter()
            .filter(|page| Some(page.document) != shell.document)
            .map(|page| page.committed.visit)
            .partition(|&visit| shell.forest.is_waiting(visit));
        read(
            &shell.tree.browser,
            &Seen {
                forest: &shell.forest,
                live: &live,
                loaded: &loaded,
                pending: shell.tree.view.pending_target().as_ref(),
                loading: shell.loading.is_some(),
            },
        )
    }

    fn shown_text(&self, done: Box<dyn FnOnce(Result<String>)>) {
        let shown = self.shell.borrow().forest.current();
        self.read_text(
            shown,
            true,
            Box::new(move |text| done(text.unwrap_or_else(|| Err(anyhow!("No page is shown."))))),
        );
    }

    fn page_text(&self, page: VisitId, done: Box<dyn FnOnce(Option<Result<String>>)>) {
        self.read_text(Some(page), false, done);
    }

    fn writes_on(&self) -> bool {
        self.shell.borrow().agent_writes.on()
    }

    fn plant(&self, under: Option<VisitId>, urls: &[Url]) -> Result<Vec<Planted>> {
        let mut shell = self.shell.borrow_mut();
        let pages = shell.tree.browser.plant(under, urls)?;
        shell.refresh()?;
        self.cx.borrow_mut().notify();
        Ok(pages)
    }

    fn rename(&self, tree: TreeId, name: &str) -> Result<()> {
        let mut shell = self.shell.borrow_mut();
        shell.tree.browser.rename_tree(tree, name)?;
        shell.refresh()?;
        self.cx.borrow_mut().notify();
        Ok(())
    }

    fn stow(&self, tree: TreeId, to: Stow) -> Result<()> {
        let mut shell = self.shell.borrow_mut();
        let held = shell.session_holds();
        if shell.tree.browser.stow_tree(tree, to, &held)?.is_some() {
            shell.refresh()?;
            let mut cx = self.cx.borrow_mut();
            shell.prune_pairs(&mut cx);
            cx.notify();
        }
        Ok(())
    }
}

type TextReply = Box<dyn FnOnce(Option<Result<String>>)>;

struct Read {
    document: u32,
    visit: VisitId,
    shown: bool,
    done: TextReply,
}

#[derive(Default)]
pub(super) struct TextReads(HashMap<u32, Read>);

impl WindowAgent<'_, '_> {
    fn read_text(&self, visit: Option<VisitId>, shown: bool, done: TextReply) {
        let mut shell = self.shell.borrow_mut();
        let Some(visit) = visit else {
            return done(None);
        };
        let Some(document) = shell
            .doc_for(visit)
            .filter(|&doc| !shown || Some(doc) == shell.document)
        else {
            return done(None);
        };
        shell.next_request += 1;
        let request = shell.next_request;
        shell.text_reads.0.insert(
            request,
            Read {
                document,
                visit,
                shown,
                done,
            },
        );
        shell
            .page
            .send(format!("page-text {document} {request} {TEXT_LIMIT}"));
        self.cx
            .borrow_mut()
            .spawn(async move |this, cx| {
                async_io::Timer::after(Duration::from_secs(3)).await;
                let _ = this.update(cx, |shell, _| {
                    if let Some(read) = shell.text_reads.0.remove(&request) {
                        (read.done)(Some(Err(anyhow!(
                            "The page did not give its text in time."
                        ))));
                    }
                });
            })
            .detach();
    }
}

impl TextReads {
    pub(super) fn cancel(&mut self, document: Option<u32>) {
        for (_, read) in self
            .0
            .extract_if(|_, read| document.is_none_or(|doc| doc == read.document))
        {
            (read.done)(Some(Err(anyhow!(
                "The page closed or changed during the read."
            ))));
        }
    }
}

impl Shell {
    pub(super) fn receive_text(&mut self, document: u32, request: u32, mut text: String) {
        let Some(read) = self.text_reads.0.remove(&request) else {
            return;
        };
        let current = read.document == document
            && self.doc_for(read.visit) == Some(document)
            && (!read.shown || self.document == Some(document));
        let result = if current {
            if let Some((end, _)) = text.char_indices().nth(TEXT_LIMIT) {
                text.truncate(end);
            }
            Ok(text)
        } else {
            Err(anyhow!("The page changed during the read."))
        };
        (read.done)(Some(result));
    }
}
