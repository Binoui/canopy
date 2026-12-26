use std::collections::{HashMap, HashSet};

use crate::{
    browser::{
        ledger::SyncDeviceInfo, tidy_page_count, BranchBatch, DeleteId, Deleted, DeviceId, Landing,
        Move, PageInTree, Place, RemovedBookmarks, SessionVerb, Slot, TidyScope, TreeId, VisitId,
        VisitState,
    },
    forest::{Dot, ForestProjection, TreeSummary},
    naming,
};

use super::{
    badge,
    pane::Arranged,
    sync::{device_map, device_name},
    tabs::RemovedTabs,
    tree_badge, ChromeEffect, EngineEffect, Error, PageBadge, TreeBadge, Update, ViewKey, Views,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageAct {
    Keep,
    Unkeep,
    Dismiss,
    PutAway,
    Delete,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TreeAct {
    ContinueHere,
    Tidy,
    Shelve,
    Settle,
    Rename { name: String },
    Note { text: String },
    Delete,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Subject {
    Page(VisitId),
    Tree(TreeId),
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct UndoToken(pub u64);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Undo {
    pub token: UndoToken,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ActionSheet {
    Page {
        page: PageBadge,
        tree: String,
        choices: Vec<PageChoice>,
    },
    Tree {
        tree: TreeBadge,
        place: String,
        choices: Vec<TreeChoice>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PageChoice {
    pub act: PageAct,
    pub label: String,
    pub detail: Option<String>,
    pub destructive: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeChoice {
    pub act: TreeAct,
    pub label: String,
    pub detail: Option<String>,
    pub destructive: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ReturnTo {
    page: VisitId,
    landed: Landing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TreePrior {
    Tab { return_to: Option<ReturnTo> },
    Shelf,
    History,
}

pub(super) enum Pending {
    ClosedTab {
        at: PageInTree,
        index: usize,
        landed: Option<VisitId>,
    },
    Later {
        page: VisitId,
    },
    Placed {
        tree: TreeId,
        prior: TreePrior,
    },
    PutAway {
        batch: BranchBatch,
        tabs: RemovedTabs,
        return_to: Option<ReturnTo>,
    },
    Deleted {
        id: DeleteId,
        record: Deleted,
        tabs: RemovedTabs,
        return_to: Option<ReturnTo>,
    },
    RemovedBookmarks(RemovedBookmarks),
    Arranged(Box<Arranged>),
}

enum UndoOutcome {
    ReopenedTab(Option<VisitId>),
    Reconcile(Option<ReturnTo>),
    BookmarksRestored(bool),
}

pub(super) fn page_choices(forest: &ForestProjection, page: VisitId) -> Vec<PageChoice> {
    if !forest.is_drawn(page) {
        return Vec::new();
    }
    let Some(visit) = forest.visit(page) else {
        return Vec::new();
    };
    let mut choices = Vec::new();
    if visit.state == VisitState::Opened {
        match forest.dot(page) {
            Some(Dot::Kept { .. }) => choices.push(PageChoice {
                act: PageAct::Unkeep,
                label: "Unpin page".into(),
                detail: None,
                destructive: false,
            }),
            None => choices.push(PageChoice {
                act: PageAct::Keep,
                label: "Pin page".into(),
                detail: None,
                destructive: false,
            }),
            Some(Dot::Queued { .. }) => {}
        }
    }
    if forest.is_waiting(page) {
        choices.push(PageChoice {
            act: PageAct::Dismiss,
            label: "Dismiss".into(),
            detail: None,
            destructive: false,
        });
    } else {
        let waiting = forest.pending_descendant_count(page).unwrap_or(0);
        if waiting > 0 {
            choices.push(PageChoice {
                act: PageAct::Dismiss,
                label: format!("Dismiss {waiting} waiting"),
                detail: None,
                destructive: false,
            });
        }
    }
    if visit.parent.is_some() && !forest.is_waiting(page) {
        let under = drawn_descendants(forest, page);
        choices.push(PageChoice {
            act: PageAct::PutAway,
            label: "Put away".into(),
            detail: (under > 0).then(|| pages_under(under)),
            destructive: false,
        });
    }
    let (delete_label, delete_detail) = if visit.parent.is_none() {
        ("Delete tree", None)
    } else if forest.children(page).is_empty() {
        ("Delete page", None)
    } else {
        let below = forest.descendant_count(page).unwrap_or(0);
        ("Delete branch", (below > 0).then(|| pages_under(below)))
    };
    choices.push(PageChoice {
        act: PageAct::Delete,
        label: delete_label.into(),
        detail: delete_detail,
        destructive: true,
    });
    choices
}

pub(super) fn tree_choices(summary: &TreeSummary, tidy_count: usize) -> Vec<TreeChoice> {
    let mut choices = Vec::new();
    let rename = || TreeChoice {
        act: TreeAct::Rename {
            name: summary.title.clone(),
        },
        label: "Rename".into(),
        detail: None,
        destructive: false,
    };
    let note = || TreeChoice {
        act: TreeAct::Note {
            text: summary.note.clone().unwrap_or_default(),
        },
        label: if summary.note.is_some() {
            "Edit note"
        } else {
            "Add a note"
        }
        .into(),
        detail: None,
        destructive: false,
    };
    let shelve = || TreeChoice {
        act: TreeAct::Shelve,
        label: "Save for later".into(),
        detail: None,
        destructive: false,
    };
    let settle = || TreeChoice {
        act: TreeAct::Settle,
        label: if summary.place.is_tab() {
            "Close tree"
        } else {
            "Move to History"
        }
        .into(),
        detail: None,
        destructive: false,
    };
    let delete = |label: &str| TreeChoice {
        act: TreeAct::Delete,
        label: label.into(),
        detail: None,
        destructive: true,
    };
    match summary.place {
        Place::Tab { .. } => {
            if tidy_count > 0 {
                choices.push(TreeChoice {
                    act: TreeAct::Tidy,
                    label: "Tidy".into(),
                    detail: Some(format!("Put away {}", plural(tidy_count, "page"))),
                    destructive: false,
                });
            }
            choices.push(shelve());
            choices.push(settle());
            choices.push(rename());
            choices.push(note());
            choices.push(delete("Delete tree"));
        }
        Place::Shelf { open_on, .. } => {
            if open_on.is_some() {
                choices.push(TreeChoice {
                    act: TreeAct::ContinueHere,
                    label: "Continue here".into(),
                    detail: None,
                    destructive: false,
                });
            }
            choices.push(settle());
            choices.push(rename());
            choices.push(note());
            choices.push(delete("Delete tree"));
        }
        Place::History { .. } => {
            choices.push(shelve());
            choices.push(rename());
            choices.push(note());
            choices.push(delete("Delete"));
        }
        Place::Elsewhere { .. } => {
            choices.push(TreeChoice {
                act: TreeAct::ContinueHere,
                label: "Continue here".into(),
                detail: None,
                destructive: false,
            });
            choices.push(shelve());
            choices.push(settle());
            choices.push(rename());
            choices.push(note());
            choices.push(delete("Delete tree"));
        }
    }
    choices
}

impl Views {
    pub(super) fn open_tree(
        &mut self,
        tree: TreeId,
        page: Option<VisitId>,
        update: &mut Update,
    ) -> Result<(), Error> {
        let open = self.forest()?;
        if let Some(summary) = open.tree(tree) {
            let target = self.pick_tree_page(&open, summary, page);
            self.open(target, update)?;
            update.chrome.push(ChromeEffect::Reading(target));
            return Ok(());
        }
        let place = {
            let all = self.all_forest()?;
            all.tree(tree)
                .map(|summary| summary.place)
                .ok_or_else(|| Error::Gone("This tree no longer exists.".into()))?
        };
        let to = if place.open_elsewhere().is_some() {
            Move::Continue
        } else {
            Move::Open
        };
        self.browser.place_tree(tree, to)?;
        self.moved_places();
        let open = self.forest()?;
        let summary = open
            .tree(tree)
            .ok_or_else(|| Error::Gone("This tree is not open any more.".into()))?;
        if let Some(requested) = page {
            if !open.is_drawn(requested) && open.visit(requested).is_some() {
                self.restore_into_tree(requested, tree, update)?;
                update.chrome.push(ChromeEffect::Reading(requested));
                return Ok(());
            }
        }
        let target = self.pick_tree_page(
            &open,
            summary,
            page.or_else(|| (to == Move::Continue).then_some(summary.last_visit)),
        );
        self.open(target, update)?;
        update.chrome.push(ChromeEffect::Reading(target));
        Ok(())
    }

    pub(super) fn continue_tree(&mut self, tree: TreeId, update: &mut Update) -> Result<(), Error> {
        let open = self.forest()?;
        if let Some(summary) = open.tree(tree) {
            let target = self.tree_target(&open, summary);
            self.open(target, update)?;
            update.chrome.push(ChromeEffect::Reading(target));
            return Ok(());
        }
        {
            let all = self.all_forest()?;
            if all.tree(tree).is_none() {
                return Err(Error::Gone("This tree no longer exists.".into()));
            }
        }
        self.browser.place_tree(tree, Move::Continue)?;
        self.moved_places();
        let open = self.forest()?;
        let summary = open
            .tree(tree)
            .ok_or_else(|| Error::Gone("This tree is not open any more.".into()))?;
        let target = summary.last_visit;
        self.open(target, update)?;
        update.chrome.push(ChromeEffect::Reading(target));
        Ok(())
    }

    pub(super) fn show_actions(
        &mut self,
        subject: Subject,
        update: &mut Update,
    ) -> Result<(), Error> {
        match subject {
            Subject::Page(page) => {
                let open = self.forest()?;
                let choices = page_choices(&open, page);
                if choices.is_empty() {
                    return Ok(());
                }
                let visit = open.visit(page).expect("drawn page exists");
                let tree = open
                    .tree_of(page)
                    .and_then(|id| open.tree(id))
                    .expect("drawn page belongs to a tree");
                update.chrome.push(ChromeEffect::Actions(ActionSheet::Page {
                    page: badge(visit),
                    tree: tree.title.clone(),
                    choices,
                }));
            }
            Subject::Tree(tree) => {
                let open = self.forest()?;
                let devices = device_map(&self.browser)?;
                if let Some(summary) = open.tree(tree) {
                    let tidy = self.tidy_count(&open, tree);
                    let reading = self.shown_page().map(|(_, page)| page);
                    update.chrome.push(ChromeEffect::Actions(ActionSheet::Tree {
                        tree: tree_badge(&open, summary, reading),
                        place: place_label(summary.place, &devices),
                        choices: tree_choices(summary, tidy),
                    }));
                    return Ok(());
                }
                let all = self.all_forest()?;
                let Some(summary) = all.tree(tree) else {
                    return Ok(());
                };
                update.chrome.push(ChromeEffect::Actions(ActionSheet::Tree {
                    tree: tree_badge(&all, summary, None),
                    place: place_label(summary.place, &devices),
                    choices: tree_choices(summary, 0),
                }));
            }
        }
        Ok(())
    }

    pub(super) fn close_tab(&mut self, page: VisitId, update: &mut Update) -> Result<(), Error> {
        let forest = self.forest()?;
        let Some((at, index)) = self.tabs.position(&forest, page) else {
            return Ok(());
        };
        let rows = self.tabs.rows(at.tree);
        if rows.len() == 1 {
            return self.tree_act(at.tree, TreeAct::Settle, update);
        }
        let neighbor = rows
            .get(index + 1)
            .copied()
            .unwrap_or_else(|| rows[index - 1]);
        let mut landed = None;
        self.views.retain(|&key, view| {
            let restore = view.pending_restore();
            if view.page() != Some(page) && restore != Some(page) {
                return true;
            }
            if self.shown == Some(key) {
                self.shown = None;
                landed = Some(
                    restore
                        .into_iter()
                        .chain(view.page())
                        .find(|&id| id != page && rows.contains(&id))
                        .unwrap_or(neighbor),
                );
            }
            update.engine.push(EngineEffect::Retire(key));
            false
        });
        self.offer
            .take_if(|offer| !self.views.contains_key(&offer.from.view));
        let label = self.tab_name(&forest, page);
        self.tabs.remove(at, index, forest.is_waiting(page));
        self.touch();
        if let Some(target) = landed {
            self.open(target, update)?;
        }
        self.leave_undo(
            Pending::ClosedTab { at, index, landed },
            format!("Closed ‘{label}’"),
            update,
        );
        Ok(())
    }

    pub(super) fn close_branch(
        &mut self,
        expected: VisitId,
        update: &mut Update,
    ) -> Result<(), Error> {
        let Some((view, here)) = self.shown_page() else {
            return Ok(());
        };
        let forest = self.forest()?;
        if expected != here
            || forest.current() != Some(here)
            || self.views[&view].issued_pending()
            || !matches!(self.views[&view].screen, super::Screen::Page)
        {
            return Ok(());
        }
        let Some(head) = forest.closable_branch(&HashSet::new()) else {
            return Ok(());
        };
        let Some(mut put) = self.browser.put_away_branches(&[head])? else {
            return Ok(());
        };
        if let Some(next) = super::Waiting::of_at(&forest, here)
            .pages()
            .iter()
            .find(|p| forest.is_waiting(p.id) && !put.affected.contains(&p.id))
        {
            put.landing = Landing::Restore(next.id);
        }
        let message = if put.pages == 1 {
            "Closed page".into()
        } else {
            format!("Closed branch · {} pages", put.pages)
        };
        let tabs = self.tabs.take_matching(|page| put.affected.contains(&page));
        self.leave_undo(
            Pending::PutAway {
                tabs,
                batch: put.batch,
                return_to: Some(ReturnTo {
                    page: here,
                    landed: put.landing,
                }),
            },
            message,
            update,
        );
        self.reconcile(put.landing, update)
    }

    pub(super) fn page_act(
        &mut self,
        page: VisitId,
        act: PageAct,
        update: &mut Update,
    ) -> Result<(), Error> {
        let open = self.forest()?;
        if !page_choices(&open, page).iter().any(|c| c.act == act) {
            return Ok(());
        }
        let visit = open.visit(page).expect("eligible page exists");
        let label = naming::page_name(&visit.title, &visit.url);
        let tree_title = open
            .tree_of(page)
            .and_then(|id| open.tree(id))
            .map(|t| t.title.clone());
        match act {
            PageAct::Keep => {
                if let Some(tree) = open.tree_of(page) {
                    self.browser
                        .session(SessionVerb::Pin(PageInTree { tree, page }))?;
                    self.touch();
                }
            }
            PageAct::Unkeep => {
                if let Some(tree) = open.tree_of(page) {
                    self.browser
                        .session(SessionVerb::Unpin(PageInTree { tree, page }))?;
                    self.touch();
                }
            }
            PageAct::Dismiss => {
                self.browser.dismiss(page)?;
                self.reconcile(Landing::Unchanged, update)?;
            }
            PageAct::PutAway => {
                let shown = self.shown_anchor();
                let Some(put) = self.browser.put_away_branches(&[page])? else {
                    return Ok(());
                };
                let return_to = shown
                    .filter(|id| put.affected.contains(id))
                    .map(|page| ReturnTo {
                        page,
                        landed: put.landing,
                    });
                let mut message = format!("Put away ‘{label}’");
                append_dot_notice(&mut message, put.dotted);
                let tabs = self.tabs.take_matching(|page| put.affected.contains(&page));
                self.leave_undo(
                    Pending::PutAway {
                        tabs,
                        batch: put.batch,
                        return_to,
                    },
                    message,
                    update,
                );
                self.reconcile(put.landing, update)?;
            }
            PageAct::Delete => {
                let shown = self.shown_anchor();
                let Some((id, record, landing)) = self.browser.delete_branch(page)? else {
                    return Ok(());
                };
                let return_to = shown.filter(|&p| record.holds(p)).map(|page| ReturnTo {
                    page,
                    landed: landing,
                });
                let message = if !record.trees().is_empty() {
                    format!("Deleted ‘{}’", tree_title.as_deref().unwrap_or(&label))
                } else {
                    match record.pages() {
                        1 => format!("Deleted ‘{label}’"),
                        2 => format!("Deleted ‘{label}’ and 1 page under it"),
                        n => format!("Deleted ‘{label}’ and {} pages under it", n - 1),
                    }
                };
                emit_forget_pages(&record, update);
                let tabs = self.tabs.take_matching(|page| record.holds(page));
                self.leave_undo(
                    Pending::Deleted {
                        tabs,
                        id,
                        record,
                        return_to,
                    },
                    message,
                    update,
                );
                self.reconcile(landing, update)?;
            }
        }
        Ok(())
    }

    pub(super) fn tree_act(
        &mut self,
        tree: TreeId,
        act: TreeAct,
        update: &mut Update,
    ) -> Result<(), Error> {
        let open = self.forest()?;
        let (place, title, waiting, tidy_scope, choices) = if let Some(summary) = open.tree(tree) {
            let scope = self.tidy_scope(&open, tree);
            let tidy = scope.map_or(0, |s| tidy_page_count(&open, s, &HashSet::new()));
            (
                summary.place,
                summary.title.clone(),
                summary.dot_count,
                scope,
                tree_choices(summary, tidy),
            )
        } else {
            let index = self.library_index()?;
            let Some(summary) = index.forest.tree(tree) else {
                return Ok(());
            };
            (
                summary.place,
                summary.title.clone(),
                summary.dot_count,
                None,
                tree_choices(summary, 0),
            )
        };
        if !choices
            .iter()
            .any(|c| std::mem::discriminant(&c.act) == std::mem::discriminant(&act))
        {
            return Ok(());
        }
        match act {
            TreeAct::ContinueHere => {
                self.continue_tree(tree, update)?;
            }
            TreeAct::Tidy => {
                let Some(scope) = tidy_scope else {
                    return Ok(());
                };
                let shown = self.shown_anchor();
                let Some(put) = self.browser.tidy_current_tree(scope, &HashSet::new())? else {
                    return Ok(());
                };
                let return_to = shown
                    .filter(|id| put.affected.contains(id))
                    .map(|page| ReturnTo {
                        page,
                        landed: put.landing,
                    });
                let mut message = format!("Put away {}", plural(put.pages, "page"));
                append_dot_notice(&mut message, put.dotted);
                let tabs = self.tabs.take_matching(|page| put.affected.contains(&page));
                self.leave_undo(
                    Pending::PutAway {
                        tabs,
                        batch: put.batch,
                        return_to,
                    },
                    message,
                    update,
                );
                self.reconcile(put.landing, update)?;
            }
            TreeAct::Shelve | TreeAct::Settle => {
                let shown_in_tree = self
                    .shown_anchor()
                    .filter(|&p| open.tree_of(p) == Some(tree));
                let (to, message) = if act == TreeAct::Shelve {
                    (
                        Move::Shelf(Slot::First),
                        format!("Saved ‘{title}’ for later"),
                    )
                } else {
                    let mut message = match self.tabs.rows(tree) {
                        _ if !place.is_tab() => format!("Moved ‘{title}’ to History"),
                        [page] => format!("Closed ‘{}’", self.tab_name(&open, *page)),
                        pages => format!("Closed {} pages", pages.len()),
                    };
                    if waiting > 0 {
                        message.push_str(&format!(" · {waiting} waiting kept"));
                    }
                    (Move::History, message)
                };
                let landing = match self.browser.place_tree(tree, to)? {
                    Landing::Restore(page) => {
                        Landing::Restore(self.tabs.target(&open, page).unwrap_or(page))
                    }
                    other => other,
                };
                if let Some(prior) = prior_for(place, shown_in_tree, landing) {
                    self.leave_undo(Pending::Placed { tree, prior }, message, update);
                }
                self.reconcile(landing, update)?;
            }
            TreeAct::Rename { name } => {
                self.browser.rename_tree(tree, &name)?;
                self.moved_places();
            }
            TreeAct::Note { text } => {
                self.browser.set_tree_note(tree, &text)?;
                self.moved_places();
            }
            TreeAct::Delete => {
                let shown = self.shown_anchor();
                let deleted = if matches!(place, Place::History { .. }) {
                    self.browser.delete_trees(&[tree])?
                } else {
                    self.browser.delete_branch(tree.root())?
                };
                let Some((id, record, landing)) = deleted else {
                    return Ok(());
                };
                let return_to = shown.filter(|&p| record.holds(p)).map(|page| ReturnTo {
                    page,
                    landed: landing,
                });
                emit_forget_pages(&record, update);
                let tabs = self.tabs.take_matching(|page| record.holds(page));
                self.leave_undo(
                    Pending::Deleted {
                        tabs,
                        id,
                        record,
                        return_to,
                    },
                    format!("Deleted ‘{title}’"),
                    update,
                );
                self.reconcile(landing, update)?;
            }
        }
        Ok(())
    }

    pub(super) fn undo(&mut self, token: UndoToken, update: &mut Update) -> Result<(), Error> {
        let Some((saved, _)) = self.undoable.as_ref() else {
            return Ok(());
        };
        if *saved != token {
            return Ok(());
        }
        let outcome = self.apply_pending_undo()?;
        self.undoable = None;
        match outcome {
            UndoOutcome::ReopenedTab(page) => {
                if let Some(page) = page {
                    self.open(page, update)?;
                    update.chrome.push(ChromeEffect::Reading(page));
                }
            }
            UndoOutcome::BookmarksRestored(restored) => {
                if restored {
                    self.touch();
                }
            }
            UndoOutcome::Reconcile(reopen) => {
                self.reconcile(Landing::Unchanged, update)?;
                if let Some(rt) = reopen {
                    if self.still_at(rt.landed) && self.forest()?.is_drawn(rt.page) {
                        self.open(rt.page, update)?;
                        update.chrome.push(ChromeEffect::Reading(rt.page));
                    }
                }
            }
        }
        Ok(())
    }

    fn apply_pending_undo(&mut self) -> Result<UndoOutcome, Error> {
        let Some((_, pending)) = self.undoable.as_ref() else {
            return Ok(UndoOutcome::Reconcile(None));
        };
        Ok(match pending {
            Pending::ClosedTab { at, index, landed } => {
                let (at, index, landed) = (*at, *index, *landed);
                let forest = self.forest()?;
                let restored = self.tabs.reopen(&forest, at, index);
                if restored {
                    self.touch();
                }
                let focus =
                    restored && landed.is_some_and(|id| self.still_at(Landing::Restore(id)));
                UndoOutcome::ReopenedTab(focus.then_some(at.page))
            }
            Pending::Later { page } => {
                if self.browser.contains_visit(*page)?
                    && self.browser.visit(*page)?.state == VisitState::Queued
                {
                    self.browser.dismiss(*page)?;
                }
                UndoOutcome::Reconcile(None)
            }
            Pending::Placed { tree, prior } => UndoOutcome::Reconcile(match *prior {
                TreePrior::Tab { return_to } => {
                    self.browser.place_tree(*tree, Move::Open)?;
                    return_to
                }
                TreePrior::Shelf => {
                    self.browser.place_tree(*tree, Move::Shelf(Slot::First))?;
                    None
                }
                TreePrior::History => {
                    self.browser.place_tree(*tree, Move::History)?;
                    None
                }
            }),
            Pending::PutAway {
                batch,
                tabs,
                return_to,
            } => {
                let restored = self.browser.undo_put_away(batch)?;
                UndoOutcome::Reconcile(if restored.is_empty() {
                    None
                } else {
                    self.tabs.restore(tabs, None);
                    *return_to
                })
            }
            Pending::Deleted {
                tabs,
                id,
                record,
                return_to,
            } => {
                let copies = self.browser.undo_delete(*id, record)?;
                self.tabs.restore(tabs, Some(&copies));
                UndoOutcome::Reconcile(return_to.and_then(|rt| {
                    copies.get(&rt.page).copied().map(|page| ReturnTo {
                        page,
                        landed: rt.landed,
                    })
                }))
            }
            Pending::RemovedBookmarks(removed) => {
                let result = self.browser.restore_bookmarks(removed)?;
                UndoOutcome::BookmarksRestored(result.restored > 0)
            }
            Pending::Arranged(before) => {
                let before = Arranged::clone(before);
                self.undo_arranged(before)?;
                UndoOutcome::Reconcile(None)
            }
        })
    }

    pub(super) fn forget_undo(&mut self, token: UndoToken) {
        self.undoable.take_if(|(saved, _)| *saved == token);
    }

    pub(super) fn leave_undo(&mut self, pending: Pending, message: String, update: &mut Update) {
        let token = UndoToken(self.next_serial());
        self.undoable = Some((token, pending));
        update
            .chrome
            .push(ChromeEffect::Undoable(Undo { token, message }));
    }

    pub(super) fn reconcile(&mut self, landing: Landing, update: &mut Update) -> Result<(), Error> {
        self.moved_places();
        let open = self.forest()?;
        let gone: Vec<ViewKey> = self
            .views
            .iter()
            .filter(|(_, view)| {
                view.page().is_some_and(|p| !open.is_drawn(p))
                    || view
                        .navigation
                        .pending_anchor()
                        .is_some_and(|p| !open.is_drawn(p))
            })
            .map(|(&key, _)| key)
            .collect();
        let mut shown_gone = false;
        for key in &gone {
            self.views.remove(key);
            if self.shown == Some(*key) {
                self.shown = None;
                shown_gone = true;
            }
        }
        for key in gone {
            update.engine.push(EngineEffect::Retire(key));
        }
        for view in self.views.values_mut() {
            view.slots.unbind(|v| !open.is_drawn(v));
        }
        self.offer.take_if(|offer| {
            !self.views.contains_key(&offer.from.view) || !open.is_drawn(offer.from.page)
        });
        match landing {
            Landing::Restore(page) if open.is_drawn(page) => {
                self.open(page, update)?;
            }
            Landing::Restore(_) | Landing::Start => {
                self.shown = None;
            }
            Landing::Unchanged if shown_gone => {
                if let Some(current) = open.current().and_then(|p| self.tabs.target(&open, p)) {
                    self.open(current, update)?;
                } else {
                    self.shown = None;
                }
            }
            Landing::Unchanged => {}
        }
        Ok(())
    }

    fn pick_tree_page(
        &self,
        forest: &ForestProjection,
        summary: &TreeSummary,
        page: Option<VisitId>,
    ) -> VisitId {
        page.filter(|&p| forest.is_drawn(p) && forest.tree_of(p) == Some(summary.id))
            .unwrap_or_else(|| self.tree_target(forest, summary))
    }

    fn tidy_scope(&self, forest: &ForestProjection, tree: TreeId) -> Option<TidyScope> {
        let (_, here) = self.shown_page()?;
        (forest.current() == Some(here)
            && forest.tree_of(here) == Some(tree)
            && !forest.is_settled(here))
        .then_some(TidyScope { tree, here })
    }

    fn tidy_count(&self, forest: &ForestProjection, tree: TreeId) -> usize {
        self.tidy_scope(forest, tree)
            .map_or(0, |scope| tidy_page_count(forest, scope, &HashSet::new()))
    }

    fn shown_anchor(&self) -> Option<VisitId> {
        let view = self.views.get(&self.shown?)?;
        view.page().or_else(|| view.navigation.pending_anchor())
    }

    fn still_at(&self, landed: Landing) -> bool {
        match landed {
            Landing::Start => self.shown.is_none(),
            Landing::Restore(expected) => self
                .shown
                .and_then(|key| self.views.get(&key))
                .is_some_and(|view| {
                    if view.navigation.pending_ticket().is_some() {
                        view.pending_restore() == Some(expected)
                    } else {
                        view.page() == Some(expected)
                    }
                }),
            Landing::Unchanged => false,
        }
    }
}

fn prior_for(place: Place, shown_in_tree: Option<VisitId>, landing: Landing) -> Option<TreePrior> {
    match place {
        Place::Tab { .. } => Some(TreePrior::Tab {
            return_to: shown_in_tree.map(|page| ReturnTo {
                page,
                landed: landing,
            }),
        }),
        Place::Shelf { .. } => Some(TreePrior::Shelf),
        Place::History { .. } => Some(TreePrior::History),
        Place::Elsewhere { .. } => None,
    }
}

fn emit_forget_pages(record: &Deleted, update: &mut Update) {
    let mut forgotten: Vec<VisitId> = record.visits().collect();
    forgotten.sort_by_key(ToString::to_string);
    if !forgotten.is_empty() {
        update.engine.push(EngineEffect::ForgetPages(forgotten));
    }
}

fn drawn_descendants(forest: &ForestProjection, head: VisitId) -> usize {
    let mut count = 0;
    let mut stack: Vec<VisitId> = forest.children(head).to_vec();
    while let Some(id) = stack.pop() {
        if forest.is_settled(id) {
            continue;
        }
        if forest.is_drawn(id) {
            count += 1;
        }
        stack.extend_from_slice(forest.children(id));
    }
    count
}

fn place_label(place: Place, devices: &HashMap<DeviceId, SyncDeviceInfo>) -> String {
    match place {
        Place::Tab { .. } => "Open".into(),
        Place::Shelf {
            open_on: Some(device),
            ..
        } => format!("Saved for later · Open on {}", device_name(devices, device)),
        Place::Shelf { open_on: None, .. } => "Saved for later".into(),
        Place::History { .. } => "History".into(),
        Place::Elsewhere { device } => format!("On {}", device_name(devices, device)),
    }
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn pages_under(count: usize) -> String {
    format!("And {} under it", plural(count, "page"))
}

fn append_dot_notice(message: &mut String, dotted: usize) {
    match dotted {
        0 => {}
        1 => message.push_str(" · 1 page with a dot"),
        n => message.push_str(&format!(" · {n} pages with dots")),
    }
}
