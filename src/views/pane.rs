//! The side pane: the open trees in this device's order, grouped into sessions, and what a
//! person can do with them there.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use super::{
    badge, lifecycle::Pending, tabs::TabGroup, AddressScope, ChromeEffect, Error, PageBadge,
    Update, Views,
};
use crate::{
    browser::{tab_kind, BranchReceipt, SessionId, TabKind, TreeId, VisitId},
    forest::{ForestProjection, TreeSummary},
    layout::{Anchor, Entry, Group, Layout},
    naming,
};

const FILE: &str = "pane-v1.json";

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PaneEntry {
    Tree(TabGroup),
    Session(PaneSession),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaneSession {
    pub id: SessionId,
    pub title: String,
    pub folded: bool,
    pub keep_images: bool,
    pub trees: Vec<TabGroup>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PaneAction {
    FoldTree {
        tree: TreeId,
        folded: bool,
    },
    FoldSession {
        session: SessionId,
        folded: bool,
    },
    /// Names a tab. The name of the first is its tree's, on every device. Others stay on
    /// this one. An empty name brings the page's own back.
    RenameTab {
        page: VisitId,
        name: String,
    },
    RenameSession {
        session: SessionId,
        title: String,
    },
    Ungroup(SessionId),
    /// Starts a session with this tree, and with the one it was dropped on.
    NewSession {
        tree: TreeId,
        with: Option<TreeId>,
    },
    MoveTree {
        tree: TreeId,
        session: Option<SessionId>,
    },
    PlaceTree {
        tree: TreeId,
        beside: Anchor,
        after: bool,
    },
    PlaceSession {
        session: SessionId,
        beside: Anchor,
        after: bool,
    },
    /// Reorders a tab inside its tree.
    PlaceTab {
        page: VisitId,
        beside: VisitId,
        after: bool,
    },
    /// Takes a tab and what was opened from it to another tree.
    MoveTab {
        page: VisitId,
        tree: TreeId,
    },
    /// Makes a tab and what was opened from it a tree of its own, in the gap given.
    DetachTab {
        page: VisitId,
        beside: Option<(Anchor, bool)>,
    },
}

impl PaneAction {
    /// Whether the action stays on this device.
    #[cfg(feature = "sync")]
    pub(super) fn is_local(&self) -> bool {
        matches!(
            self,
            Self::FoldTree { .. }
                | Self::FoldSession { .. }
                | Self::PlaceSession { .. }
                | Self::PlaceTab { .. }
        )
    }
}

/// Where a new tree belongs once its first page exists.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Home {
    Session(SessionId),
    NewSession(String),
}

impl AddressScope {
    pub(super) fn home(&self) -> Option<Home> {
        match self {
            Self::InSession(session) => Some(Home::Session(*session)),
            Self::NewSession(title) => Some(Home::NewSession(title.clone())),
            Self::ThisTree | Self::Branch { .. } | Self::NewTree => None,
        }
    }
}

/// The pane before a move, to put back.
#[derive(Clone)]
pub(super) struct Arranged {
    layout: Layout,
    moved: Option<MovedTab>,
}

#[derive(Clone)]
struct MovedTab {
    receipt: BranchReceipt,
    order: Vec<VisitId>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Saved {
    layout: Layout,
    folded: HashSet<TreeId>,
    names: HashMap<VisitId, String>,
}

#[derive(Default)]
pub(super) struct Pane {
    saved: Saved,
    file: Option<PathBuf>,
    dirty: bool,
    save_failed: bool,
    /// The revision the layout was last brought in step with.
    at: Option<u64>,
    /// The tree on screen.
    here: Option<TreeId>,
}

impl Pane {
    pub fn load(data_dir: &Path) -> Self {
        let file = data_dir.join(FILE);
        let saved = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            saved,
            file: Some(file),
            ..Self::default()
        }
    }

    pub fn folded(&self, tree: TreeId) -> bool {
        self.saved.folded.contains(&tree)
    }

    pub fn unfold(&mut self, tree: TreeId) {
        self.dirty |= self.saved.folded.remove(&tree);
    }

    /// Going to another tree unfolds its session.
    pub fn show(&mut self, tree: TreeId) {
        if self.here.replace(tree).is_some_and(|here| here != tree) {
            self.reveal(tree);
        }
    }

    /// Unfolds the session of `tree`.
    pub fn reveal(&mut self, tree: TreeId) {
        if self.session(tree).is_some_and(|session| session.folded) {
            self.saved.layout.reveal(tree);
            self.dirty = true;
        }
    }

    /// The session `tree` is in.
    pub fn session(&self, tree: TreeId) -> Option<&Group> {
        self.saved.layout.group(tree)
    }

    /// The person's names for single pages.
    pub fn names(&self) -> &HashMap<VisitId, String> {
        &self.saved.names
    }

    pub fn save(&mut self, update: &mut Update) {
        let Some(file) = &self.file else { return };
        if !self.dirty {
            return;
        }
        let bytes = serde_json::to_vec(&self.saved).expect("ids serialize as strings");
        if crate::atomic_file::write(file, bytes).is_ok() {
            self.dirty = false;
            self.save_failed = false;
        } else if !self.save_failed {
            self.save_failed = true;
            update.chrome.push(ChromeEffect::Notice(
                "Could not save the order of your tabs.".into(),
            ));
        }
    }
}

impl Views {
    pub(super) fn open_site_pin(
        &mut self,
        token: u64,
        tree: TreeId,
        address: url::Url,
        saved: bool,
        update: &mut Update,
    ) -> Result<(), Error> {
        let forest = self.forest()?;
        if forest.tree(tree).is_none() {
            self.open_pinned_root(token, address, update)?;
            update.chrome.push(ChromeEffect::EnterPage);
            return Ok(());
        }
        let site = naming::site_key(&address);
        let live = self
            .views
            .values()
            .filter_map(|view| view.warm_document())
            .find(|doc| {
                doc.page_url == address
                    && forest.tree_of(doc.visit) == Some(tree)
                    && forest.is_drawn(doc.visit)
            });
        if let Some(page) = live.filter(|_| saved).map(|doc| doc.visit) {
            self.open(page, update)?;
            update.chrome.push(ChromeEffect::Reading(page));
            return Ok(());
        }
        let mut pages = forest
            .session_pages(tree)
            .map(|(page, _)| page)
            .filter(|page| {
                page.state == crate::browser::VisitState::Opened
                    && page.dismissed_at.is_none()
                    && forest.is_drawn(page.id)
                    && naming::site_key(&page.url) == site
                    && (!saved || page.url == address)
            })
            .map(|page| page.id)
            .peekable();
        let first = pages.peek().copied();
        let page = self.browser.last_shown_among(pages)?.or(first);
        let Some(page) = page else {
            return self.navigate_address(
                address,
                AddressScope::Branch { tree, parent: None },
                update,
            );
        };
        if saved {
            self.restore_into_tree(page, tree, update)?;
        } else {
            self.open(page, update)?;
        }
        update.chrome.push(ChromeEffect::Reading(page));
        Ok(())
    }

    fn open_pinned_root(
        &mut self,
        token: u64,
        address: url::Url,
        update: &mut Update,
    ) -> Result<(), Error> {
        for (&key, view) in &mut self.views {
            let Some(pin) = view.site_pin.as_ref().filter(|pin| pin.token == token) else {
                continue;
            };
            if view.navigation.pending_ticket() == Some(pin.ticket)
                && view.screen.failed().is_none()
            {
                self.show(key, update);
                return Ok(());
            }
            view.site_pin = None;
        }
        let site = naming::site_key(&address).to_owned();
        let key = self.new_tree(address, update)?;
        let view = self.views.get_mut(&key).expect("loaded");
        view.site_pin = Some(super::view::PendingSitePin {
            ticket: view.navigation.pending_ticket().expect("requested root"),
            token,
            site,
        });
        Ok(())
    }

    pub fn session_pin_tree(&mut self, session: SessionId) -> Result<Option<TreeId>, Error> {
        self.arranged()?;
        let forest = self.all_forest()?;
        let Some(group) = self.pane.saved.layout.session(session) else {
            return Ok(None);
        };
        let members = group.trees.iter().filter_map(|&id| forest.tree(id));
        let local = members
            .clone()
            .filter(|tree| tree.place.open_elsewhere().is_none());
        let latest = self
            .browser
            .last_shown_among(local.map(|tree| tree.last_visit))?;
        Ok(latest.and_then(|page| forest.tree_of(page)).or_else(|| {
            members
                .max_by_key(|tree| (tree.place.open_elsewhere().is_none(), tree.last_event_at))
                .map(|tree| tree.id)
        }))
    }

    /// The open trees in the order of the pane. A query keeps the tabs that match it, and
    /// every tab of a tree or session whose name does.
    pub fn pane(&mut self, query: &str) -> Result<Vec<PaneEntry>, Error> {
        let forest = self.arranged()?;
        let kept = self.browser.offline_sessions()?;
        let mut trees: HashMap<_, _> = self
            .open_tabs(query)?
            .into_iter()
            .map(|group| (group.tree.id, group))
            .collect();
        let entries = self.pane.saved.layout.rows(&forest);
        Ok(entries
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Tree(tree) => trees.remove(&tree).map(PaneEntry::Tree),
                Entry::Group(group) => {
                    let trees: Vec<_> = group
                        .trees
                        .iter()
                        .filter_map(|tree| trees.remove(tree))
                        .collect();
                    (!trees.is_empty()).then_some(PaneEntry::Session(PaneSession {
                        id: group.id,
                        title: group.title,
                        folded: group.folded,
                        keep_images: kept.contains(&group.id),
                        trees,
                    }))
                }
            })
            .collect())
    }

    /// The open trees, with the layout brought in step with them and with the shared sessions.
    pub(super) fn arranged(&mut self) -> Result<Arc<ForestProjection>, Error> {
        let forest = self.forest()?;
        if self.pane.at == Some(self.revision) {
            return Ok(forest);
        }
        let sessions = self.browser.named_sessions()?;
        let members: HashSet<_> = sessions
            .iter()
            .flat_map(|session| session.trees.iter().copied())
            .collect();
        let Saved {
            layout,
            folded,
            names,
        } = &mut self.pane.saved;
        // A tree closed since the start holds its place for undo.
        let started = self.pane.at.is_some();
        let keep = |tree| started || members.contains(&tree);
        let mut changed = layout.is_empty() && layout.reconcile_keeping(&forest, keep);
        changed |= layout.apply_sessions(sessions);
        changed |= layout.reconcile_keeping(&forest, keep);
        if !started {
            let before = folded.len() + names.len();
            folded.retain(|&tree| forest.tree(tree).is_some() || members.contains(&tree));
            names.retain(|&page, _| self.browser.contains_visit(page).unwrap_or(true));
            changed |= before != folded.len() + names.len();
        }
        self.pane.dirty |= changed;
        self.pane.at = Some(self.revision);
        Ok(forest)
    }

    pub(super) fn arrange(&mut self, action: PaneAction, update: &mut Update) -> Result<(), Error> {
        let forest = self.arranged()?;
        let layout = &self.pane.saved.layout;
        // A session is named by one of its trees in the layout.
        let member = |session| {
            layout
                .session(session)
                .map(|group| group.trees[0])
                .ok_or_else(|| Error::Gone("This session is no longer available.".into()))
        };
        let home = |tree| layout.group(tree).map(|group| group.id);
        let open = |tree| match forest.tree(tree) {
            Some(_) => Ok(tree),
            None => Err(Error::Gone("This tree is not open any more.".into())),
        };
        match action {
            PaneAction::FoldTree { tree, folded } => {
                if folded {
                    self.pane.saved.folded.insert(tree);
                } else {
                    self.pane.saved.folded.remove(&tree);
                }
                self.pane.dirty = true;
                self.touch();
            }
            PaneAction::FoldSession { session, folded } => {
                let member = member(session)?;
                self.lay_out(None, update, |layout| {
                    if layout.group(member).is_some_and(|g| g.folded != folded) {
                        layout.toggle(member);
                    }
                })?;
            }
            PaneAction::RenameTab { page, name } => {
                let name = name.trim();
                let tree = forest
                    .tree_of(page)
                    .filter(|&tree| self.tabs.rows(tree).first() == Some(&page));
                let names = &mut self.pane.saved.names;
                self.pane.dirty = true;
                if let Some(tree) = tree {
                    names.remove(&page);
                    self.browser.rename_tree(tree, name)?;
                    self.moved_places();
                } else if name.is_empty() {
                    names.remove(&page);
                    self.touch();
                } else {
                    names.insert(page, name.to_owned());
                    self.touch();
                }
            }
            PaneAction::RenameSession { session, title } => {
                let member = member(session)?;
                let title = title.trim().to_owned();
                if !title.is_empty() {
                    self.lay_out(None, update, |layout| layout.rename(member, title))?;
                }
            }
            PaneAction::Ungroup(session) => {
                let member = member(session)?;
                let said = "Session ungrouped".into();
                self.lay_out(Some(said), update, |layout| layout.ungroup(member))?;
            }
            PaneAction::NewSession { tree, with } => {
                let tree = open(tree)?;
                let said = match with.and_then(home) {
                    None => Some("Session created".into()),
                    joined => moved_message(layout, home(tree), joined),
                };
                self.lay_out(said, update, |layout| match with {
                    Some(target) => layout.join(tree, target),
                    None => {
                        layout.move_to(tree, None);
                        layout.create(&[tree], layout.new_title());
                    }
                })?;
            }
            PaneAction::MoveTree { tree, session } => {
                let tree = open(tree)?;
                let destination = session.map(member).transpose()?;
                let said = moved_message(layout, home(tree), session);
                self.lay_out(said, update, |layout| {
                    layout.move_to(tree, destination);
                    layout.reveal(tree);
                })?;
            }
            PaneAction::PlaceTree {
                tree,
                beside,
                after,
            } => {
                let tree = open(tree)?;
                let to = match beside {
                    Anchor::Tree(target) => home(target),
                    Anchor::Session(_) => None,
                };
                let said = moved_message(layout, home(tree), to);
                self.lay_out(said, update, |layout| {
                    layout.place(tree, beside, after);
                    layout.reveal(tree);
                })?;
            }
            PaneAction::PlaceSession {
                session,
                beside,
                after,
            } => {
                let member = member(session)?;
                self.lay_out(None, update, |layout| {
                    layout.place_session(member, beside, after);
                })?;
            }
            PaneAction::PlaceTab {
                page,
                beside,
                after,
            } => {
                if self.tabs.place(&forest, page, beside, after) {
                    self.touch();
                }
            }
            PaneAction::MoveTab { page, tree } => {
                self.move_tab(page, Some(tree), None, update)?;
            }
            PaneAction::DetachTab { page, beside } => {
                self.move_tab(page, None, beside, update)?;
            }
        }
        Ok(())
    }

    /// Applies an edit to the layout, shares a change of sessions, and offers to undo an edit
    /// it can say.
    fn lay_out(
        &mut self,
        said: Option<String>,
        update: &mut Update,
        edit: impl FnOnce(&mut Layout),
    ) -> Result<(), Error> {
        let before = self.pane.saved.layout.clone();
        self.set_layout(edit)?;
        if let Some(message) = said {
            let before = Arranged {
                layout: before,
                moved: None,
            };
            self.leave_undo(Pending::Arranged(Box::new(before)), message, update);
        }
        Ok(())
    }

    fn set_layout(&mut self, edit: impl FnOnce(&mut Layout)) -> Result<(), Error> {
        let mut next = self.pane.saved.layout.clone();
        edit(&mut next);
        self.pane
            .saved
            .layout
            .update_sessions(&mut self.browser, &next)?;
        self.pane.saved.layout = next;
        self.pane.dirty = true;
        self.touch();
        Ok(())
    }

    fn move_tab(
        &mut self,
        page: VisitId,
        to: Option<TreeId>,
        beside: Option<(Anchor, bool)>,
        update: &mut Update,
    ) -> Result<(), Error> {
        let forest = self.forest()?;
        let Some((at, _)) = self.tabs.position(&forest, page) else {
            return Err(Error::Gone("This tab is not open any more.".into()));
        };
        let layout = self.pane.saved.layout.clone();
        let order = self.tabs.rows(at.tree).to_vec();
        let head = self.tabs.branch_head(&forest, page);
        let Some(receipt) = self.browser.transfer_branch(head, to)? else {
            return Err(Error::Input("This tab can’t move there.".into()));
        };
        let destination = receipt.destination();
        self.tabs.start(at.tree, head);
        self.pane.unfold(destination);
        self.moved_places();
        let forest = self.arranged()?;
        self.set_layout(|layout| {
            if let Some((beside, after)) = beside {
                layout.place(destination, beside, after);
            }
            layout.reveal(destination);
        })?;
        let session = beside.and_then(|_| self.pane.saved.layout.group(destination));
        let said = match (to, session) {
            (Some(tree), _) => {
                let first = self.tabs.rows(tree)[0];
                format!("Moved to ‘{}’", self.tab_name(&forest, first))
            }
            (None, Some(session)) => format!("Moved to ‘{}’", session.title),
            (None, None) => "Now its own tree".into(),
        };
        let before = Arranged {
            layout,
            moved: Some(MovedTab { receipt, order }),
        };
        self.leave_undo(Pending::Arranged(Box::new(before)), said, update);
        Ok(())
    }

    /// Puts the pane back as it was. Does nothing when a moved tab has changed since.
    pub(super) fn undo_arranged(&mut self, before: Arranged) -> Result<(), Error> {
        let Arranged { layout, moved } = before;
        if let Some(MovedTab { receipt, .. }) = &moved {
            if !self.browser.undo_branch_transfer(receipt)? {
                return Ok(());
            }
            self.moved_places();
        }
        self.arranged()?;
        self.set_layout(|current| *current = layout)?;
        if let Some(MovedTab { receipt, order }) = moved {
            self.arranged()?;
            self.tabs.reorder(receipt.source(), &order);
        }
        Ok(())
    }

    /// The page that stands for its tree: the first tab, or where a closed tree started.
    pub(super) fn first_tab(&self, tree: TreeId) -> VisitId {
        let rows = self.tabs.rows(tree);
        rows.first().copied().unwrap_or(tree.root())
    }

    /// The name the person gave to a page, or to the tree it stands for.
    pub(super) fn given_name<'a>(
        &'a self,
        tree: &'a TreeSummary,
        page: VisitId,
    ) -> Option<&'a str> {
        let name = self.pane.names().get(&page).map(String::as_str);
        let whole = tree.custom_name && self.first_tab(tree.id) == page;
        name.or(whole.then_some(tree.title.as_str()))
    }

    /// What the pane calls a tab. As on the desktop, a linked one leaves out what it shares
    /// with the page it came from.
    pub(super) fn tab(
        &self,
        forest: &ForestProjection,
        tree: &TreeSummary,
        page: PageBadge,
    ) -> PageBadge {
        let linked = self.first_tab(tree.id) != page.id;
        let name = match self.given_name(tree, page.id) {
            Some(name) => name.to_owned(),
            None if linked && tab_kind(&page.url) == TabKind::Web => {
                naming::short_name(forest, page.id)
            }
            None => return page,
        };
        PageBadge { name, ..page }
    }

    /// What the pane calls an open tab.
    pub(super) fn tab_name(&self, forest: &ForestProjection, page: VisitId) -> String {
        let tree = forest.tree_of(page).and_then(|tree| forest.tree(tree));
        let tree = tree.expect("a tab belongs to an open tree");
        let page = badge(forest.visit(page).expect("a tab is a page"));
        self.tab(forest, tree, page).name
    }

    /// Puts a tree that just got its first page in the session it was started for.
    pub(super) fn settle_in(&mut self, page: VisitId, home: Home) -> Result<(), Error> {
        let forest = self.arranged()?;
        let tree = TreeId(page);
        if forest.tree(tree).is_none() {
            return Ok(());
        }
        self.set_layout(|layout| match home {
            Home::Session(session) => {
                let member = layout.session(session).map(|group| group.trees[0]);
                if member.is_some() {
                    layout.move_to(tree, member);
                    layout.reveal(tree);
                }
            }
            Home::NewSession(title) => {
                let title = match title.trim() {
                    "" => layout.new_title(),
                    title => title.to_owned(),
                };
                layout.create(&[tree], title);
            }
        })
    }
}

/// What to say when a tree changes sessions, and nothing when it does not.
fn moved_message(
    layout: &Layout,
    from: Option<SessionId>,
    to: Option<SessionId>,
) -> Option<String> {
    if from == to {
        return None;
    }
    Some(match to.and_then(|id| layout.session(id)) {
        Some(session) => format!("Moved to ‘{}’", session.title),
        None => "Moved out of the session".into(),
    })
}
