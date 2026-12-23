use anyhow::Result;
use serde_json::Value;

use super::Ui;
use crate::{
    agent::{self, Ask, Host, TEXT_LIMIT},
    browser::{Browser, Planted, Stow, TreeId, VisitId},
    forest::ForestProjection,
    session::Seen,
};

impl Ui {
    /// Answers one command from the socket, now or once a page has given its text.
    pub fn answer(&self, ask: Ask, done: impl FnOnce(Result<Value>) + 'static) {
        agent::answer(ask, self, done)
    }
}

impl Host for Ui {
    fn look<T>(&self, read: impl FnOnce(&Browser, &Seen) -> Result<T>) -> Result<T> {
        self.pages.read(|browser| {
            let forest =
                ForestProjection::from_snapshot(browser.snapshot()?, browser.tree_states()?)?;
            read(
                browser,
                &Seen {
                    forest: &forest,
                    live: &self.pages.hidden_visits(),
                    loaded: &self.pages.loaded_visits(),
                    pending: self.pages.pending_target().as_ref(),
                    loading: self.pages.selected_loading(),
                },
            )
        })
    }

    fn shown_text(&self, done: Box<dyn FnOnce(Result<String>)>) {
        self.pages.selected_text(TEXT_LIMIT, done)
    }

    fn page_text(&self, page: VisitId, done: Box<dyn FnOnce(Option<Result<String>>)>) {
        self.pages.page_text(page, TEXT_LIMIT, done)
    }

    fn writes_on(&self) -> bool {
        self.agent_writes.on()
    }

    fn plant(&self, under: Option<VisitId>, urls: &[url::Url]) -> Result<Vec<Planted>> {
        self.pages.plant(under, urls)
    }

    fn rename(&self, tree: TreeId, name: &str) -> Result<()> {
        self.pages.rename_tree(tree, name)?;
        self.schedule_refresh();
        Ok(())
    }

    fn stow(&self, tree: TreeId, to: Stow) -> Result<()> {
        self.pages.stow_tree(tree, to)
    }
}
