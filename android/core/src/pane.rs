use canopy::{layout, views};

use super::{input_error, BrowserError, MobileBrowser, PageBadge, PageId, TreeBadge, TreeId};

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum PaneEntry {
    Tree { group: TabGroup },
    Session { session: PaneSession },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct PaneSession {
    pub id: String,
    pub title: String,
    pub folded: bool,
    pub keep_images: bool,
    pub trees: Vec<TabGroup>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct TabGroup {
    pub tree: TreeBadge,
    pub folded: bool,
    /// The tab the tree opens on.
    pub rest: PageId,
    pub rows: Vec<TabRow>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct TabRow {
    pub page: PageBadge,
    pub pinned: bool,
    pub waiting: bool,
    /// The file of an image tab's picture.
    pub picture: Option<String>,
}

/// An entry of the pane to put another one beside. `Session` names one of its trees.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum PaneAnchor {
    Tree { tree: TreeId },
    Session { tree: TreeId },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct PaneGap {
    pub beside: PaneAnchor,
    pub after: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum PaneAction {
    FoldTree {
        tree: TreeId,
        folded: bool,
    },
    FoldSession {
        session: String,
        folded: bool,
    },
    RenameTab {
        page: PageId,
        name: String,
    },
    RenameSession {
        session: String,
        title: String,
    },
    Ungroup {
        session: String,
    },
    NewSession {
        tree: TreeId,
        with: Option<TreeId>,
    },
    MoveTree {
        tree: TreeId,
        session: Option<String>,
    },
    PlaceTree {
        tree: TreeId,
        gap: PaneGap,
    },
    PlaceSession {
        session: String,
        gap: PaneGap,
    },
    PlaceTab {
        page: PageId,
        beside: PageId,
        after: bool,
    },
    MoveTab {
        page: PageId,
        tree: TreeId,
    },
    DetachTab {
        page: PageId,
        gap: Option<PaneGap>,
    },
}

pub(super) fn session_id(id: String) -> Result<canopy::browser::SessionId, BrowserError> {
    id.parse().map_err(|_| input_error("session", &id))
}

impl PaneGap {
    fn parse(self) -> Result<(layout::Anchor, bool), BrowserError> {
        let Self { beside, after } = self;
        let beside = match beside {
            PaneAnchor::Tree { tree } => layout::Anchor::Tree(tree.parse()?),
            PaneAnchor::Session { tree } => layout::Anchor::Session(tree.parse()?),
        };
        Ok((beside, after))
    }
}

impl PaneAction {
    pub(super) fn parse(self) -> Result<views::PaneAction, BrowserError> {
        use views::PaneAction as Action;
        Ok(match self {
            Self::FoldTree { tree, folded } => Action::FoldTree {
                tree: tree.parse()?,
                folded,
            },
            Self::FoldSession { session, folded } => Action::FoldSession {
                session: session_id(session)?,
                folded,
            },
            Self::RenameTab { page, name } => Action::RenameTab {
                page: page.parse()?,
                name,
            },
            Self::RenameSession { session, title } => Action::RenameSession {
                session: session_id(session)?,
                title,
            },
            Self::Ungroup { session } => Action::Ungroup(session_id(session)?),
            Self::NewSession { tree, with } => Action::NewSession {
                tree: tree.parse()?,
                with: with.map(TreeId::parse).transpose()?,
            },
            Self::MoveTree { tree, session } => Action::MoveTree {
                tree: tree.parse()?,
                session: session.map(session_id).transpose()?,
            },
            Self::PlaceTree { tree, gap } => {
                let (beside, after) = gap.parse()?;
                Action::PlaceTree {
                    tree: tree.parse()?,
                    beside,
                    after,
                }
            }
            Self::PlaceSession { session, gap } => {
                let (beside, after) = gap.parse()?;
                Action::PlaceSession {
                    session: session_id(session)?,
                    beside,
                    after,
                }
            }
            Self::PlaceTab {
                page,
                beside,
                after,
            } => Action::PlaceTab {
                page: page.parse()?,
                beside: beside.parse()?,
                after,
            },
            Self::MoveTab { page, tree } => Action::MoveTab {
                page: page.parse()?,
                tree: tree.parse()?,
            },
            Self::DetachTab { page, gap } => Action::DetachTab {
                page: page.parse()?,
                beside: gap.map(PaneGap::parse).transpose()?,
            },
        })
    }
}

#[uniffi::export]
impl MobileBrowser {
    pub fn site_pin_page(
        &self,
        tree: TreeId,
        address: String,
        saved: bool,
    ) -> Result<Option<PageId>, BrowserError> {
        let address = canopy::address::web_url(&address)
            .map_err(|error| BrowserError::Input(error.to_string()))?;
        Ok(self
            .lock()?
            .site_pin_page(tree.parse()?, &address, saved)?
            .map(Into::into))
    }

    pub fn session_pin_tree(&self, session: String) -> Result<Option<TreeId>, BrowserError> {
        Ok(self
            .lock()?
            .session_pin_tree(session_id(session)?)?
            .map(Into::into))
    }

    /// The side pane. Read it when showing it and again whenever `Frame.revision` moves.
    pub fn pane(&self, query: String) -> Result<Vec<PaneEntry>, BrowserError> {
        let entries = self.lock()?.pane(&query)?;
        Ok(entries.into_iter().map(Into::into).collect())
    }
}

impl From<views::PaneEntry> for PaneEntry {
    fn from(entry: views::PaneEntry) -> Self {
        match entry {
            views::PaneEntry::Tree(group) => Self::Tree {
                group: group.into(),
            },
            views::PaneEntry::Session(views::PaneSession {
                id,
                title,
                folded,
                keep_images,
                trees,
            }) => Self::Session {
                session: PaneSession {
                    id: id.to_string(),
                    title,
                    folded,
                    keep_images,
                    trees: trees.into_iter().map(Into::into).collect(),
                },
            },
        }
    }
}

impl From<views::TabGroup> for TabGroup {
    fn from(
        views::TabGroup {
            tree,
            folded,
            rest,
            rows,
        }: views::TabGroup,
    ) -> Self {
        Self {
            tree: tree.into(),
            folded,
            rest: rest.into(),
            rows: rows.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<views::TabRow> for TabRow {
    fn from(
        views::TabRow {
            page,
            pinned,
            waiting,
            picture,
        }: views::TabRow,
    ) -> Self {
        Self {
            page: page.into(),
            pinned,
            waiting,
            picture: picture.map(|path| path.to_string_lossy().into_owned()),
        }
    }
}

#[cfg(test)]
impl MobileBrowser {
    /// The trees of the pane, sessions included.
    pub(crate) fn tabs(&self, query: &str) -> Vec<TabGroup> {
        let entries = self.pane(query.into()).unwrap();
        entries
            .into_iter()
            .flat_map(|entry| match entry {
                PaneEntry::Tree { group } => vec![group],
                PaneEntry::Session { session } => session.trees,
            })
            .collect()
    }
}
