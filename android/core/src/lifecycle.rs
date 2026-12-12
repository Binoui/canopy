use canopy::views;

use super::{BrowserError, MobileBrowser, PageBadge, PageId, TreeBadge, TreeId};

#[uniffi::export]
impl MobileBrowser {
    pub fn library(&self, query: LibraryQuery) -> Result<LibraryList, BrowserError> {
        let query = query.into();
        let search = self.lock()?.library(query)?;
        Ok(search().into())
    }

    pub fn queue(&self) -> Result<Option<Queue>, BrowserError> {
        let mut views = self.lock()?;
        Ok(views.queue()?.map(Into::into))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum PageAct {
    Keep,
    Unkeep,
    Dismiss,
    PutAway,
    Delete,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum TreeAct {
    ContinueHere,
    Tidy,
    Shelve,
    Settle,
    Rename { name: String },
    Note { text: String },
    Delete,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum Subject {
    Page { page: PageId },
    Tree { tree: TreeId },
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, uniffi::Record)]
pub struct UndoToken {
    pub value: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct Undo {
    pub token: UndoToken,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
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

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct PageChoice {
    pub act: PageAct,
    pub label: String,
    pub detail: Option<String>,
    pub destructive: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct TreeChoice {
    pub act: TreeAct,
    pub label: String,
    pub detail: Option<String>,
    pub destructive: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ZoneChange {
    pub at_ms: i64,
    pub offset_seconds: i32,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct LocalZone {
    pub before_seconds: i32,
    pub changes: Vec<ZoneChange>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum LibraryPlace {
    Shelf,
    History,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct LibraryQuery {
    pub place: LibraryPlace,
    pub text: String,
    pub limit: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct LibraryList {
    pub place: LibraryPlace,
    pub sections: Vec<LibrarySection>,
    pub matched: u32,
    pub total: u32,
    pub more: bool,
    pub empty: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct LibrarySection {
    pub key: String,
    pub heading: Option<String>,
    pub rows: Vec<LibraryRow>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct LibraryRow {
    pub tree: TreeBadge,
    pub pages: u32,
    pub waiting: u32,
    pub sites: String,
    pub when: String,
    pub open_on: Option<String>,
    pub hit: Option<PageBadge>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct Queue {
    pub tree: TreeBadge,
    pub rows: Vec<QueueRow>,
    pub below: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct QueueRow {
    pub page: PageBadge,
    pub kept: bool,
    pub quick: PageAct,
}

impl Subject {
    pub(super) fn parse(self) -> Result<views::Subject, BrowserError> {
        Ok(match self {
            Self::Page { page } => views::Subject::Page(page.parse()?),
            Self::Tree { tree } => views::Subject::Tree(tree.parse()?),
        })
    }
}

impl LocalZone {
    pub(super) fn parse(self) -> Result<views::Transitions, BrowserError> {
        let Self {
            before_seconds,
            changes,
        } = self;
        let changes = changes
            .into_iter()
            .map(
                |ZoneChange {
                     at_ms,
                     offset_seconds,
                 }| (at_ms, offset_seconds),
            )
            .collect();
        views::Transitions::new(before_seconds, changes)
            .ok_or_else(|| BrowserError::Input("Not a valid local time zone.".into()))
    }
}

impl From<PageAct> for views::PageAct {
    fn from(act: PageAct) -> Self {
        match act {
            PageAct::Keep => Self::Keep,
            PageAct::Unkeep => Self::Unkeep,
            PageAct::Dismiss => Self::Dismiss,
            PageAct::PutAway => Self::PutAway,
            PageAct::Delete => Self::Delete,
        }
    }
}

impl From<views::PageAct> for PageAct {
    fn from(act: views::PageAct) -> Self {
        match act {
            views::PageAct::Keep => Self::Keep,
            views::PageAct::Unkeep => Self::Unkeep,
            views::PageAct::Dismiss => Self::Dismiss,
            views::PageAct::PutAway => Self::PutAway,
            views::PageAct::Delete => Self::Delete,
        }
    }
}

impl From<TreeAct> for views::TreeAct {
    fn from(act: TreeAct) -> Self {
        match act {
            TreeAct::ContinueHere => Self::ContinueHere,
            TreeAct::Tidy => Self::Tidy,
            TreeAct::Shelve => Self::Shelve,
            TreeAct::Settle => Self::Settle,
            TreeAct::Rename { name } => Self::Rename { name },
            TreeAct::Note { text } => Self::Note { text },
            TreeAct::Delete => Self::Delete,
        }
    }
}

impl From<views::TreeAct> for TreeAct {
    fn from(act: views::TreeAct) -> Self {
        match act {
            views::TreeAct::ContinueHere => Self::ContinueHere,
            views::TreeAct::Tidy => Self::Tidy,
            views::TreeAct::Shelve => Self::Shelve,
            views::TreeAct::Settle => Self::Settle,
            views::TreeAct::Rename { name } => Self::Rename { name },
            views::TreeAct::Note { text } => Self::Note { text },
            views::TreeAct::Delete => Self::Delete,
        }
    }
}

impl From<UndoToken> for views::UndoToken {
    fn from(UndoToken { value }: UndoToken) -> Self {
        Self(value)
    }
}

impl From<views::UndoToken> for UndoToken {
    fn from(views::UndoToken(value): views::UndoToken) -> Self {
        Self { value }
    }
}

impl From<views::Undo> for Undo {
    fn from(views::Undo { token, message }: views::Undo) -> Self {
        Self {
            token: token.into(),
            message,
        }
    }
}

impl From<views::ActionSheet> for ActionSheet {
    fn from(sheet: views::ActionSheet) -> Self {
        match sheet {
            views::ActionSheet::Page {
                page,
                tree,
                choices,
            } => Self::Page {
                page: page.into(),
                tree,
                choices: choices.into_iter().map(Into::into).collect(),
            },
            views::ActionSheet::Tree {
                tree,
                place,
                choices,
            } => Self::Tree {
                tree: tree.into(),
                place,
                choices: choices.into_iter().map(Into::into).collect(),
            },
        }
    }
}

impl From<views::PageChoice> for PageChoice {
    fn from(
        views::PageChoice {
            act,
            label,
            detail,
            destructive,
        }: views::PageChoice,
    ) -> Self {
        Self {
            act: act.into(),
            label,
            detail,
            destructive,
        }
    }
}

impl From<views::TreeChoice> for TreeChoice {
    fn from(
        views::TreeChoice {
            act,
            label,
            detail,
            destructive,
        }: views::TreeChoice,
    ) -> Self {
        Self {
            act: act.into(),
            label,
            detail,
            destructive,
        }
    }
}

impl From<LibraryPlace> for views::LibraryPlace {
    fn from(place: LibraryPlace) -> Self {
        match place {
            LibraryPlace::Shelf => Self::Shelf,
            LibraryPlace::History => Self::History,
        }
    }
}

impl From<views::LibraryPlace> for LibraryPlace {
    fn from(place: views::LibraryPlace) -> Self {
        match place {
            views::LibraryPlace::Shelf => Self::Shelf,
            views::LibraryPlace::History => Self::History,
        }
    }
}

impl From<LibraryQuery> for views::LibraryQuery {
    fn from(LibraryQuery { place, text, limit }: LibraryQuery) -> Self {
        Self {
            place: place.into(),
            text,
            limit: limit as usize,
        }
    }
}

impl From<views::Library> for LibraryList {
    fn from(
        views::Library {
            place,
            sections,
            matched,
            total,
            more,
            empty,
        }: views::Library,
    ) -> Self {
        Self {
            place: place.into(),
            sections: sections.into_iter().map(Into::into).collect(),
            matched: u32::try_from(matched).unwrap_or(u32::MAX),
            total: u32::try_from(total).unwrap_or(u32::MAX),
            more,
            empty,
        }
    }
}

impl From<views::LibrarySection> for LibrarySection {
    fn from(views::LibrarySection { key, heading, rows }: views::LibrarySection) -> Self {
        Self {
            key,
            heading,
            rows: rows.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<views::LibraryRow> for LibraryRow {
    fn from(
        views::LibraryRow {
            tree,
            pages,
            waiting,
            sites,
            when,
            open_on,
            hit,
        }: views::LibraryRow,
    ) -> Self {
        Self {
            tree: tree.into(),
            pages: u32::try_from(pages).unwrap_or(u32::MAX),
            waiting: u32::try_from(waiting).unwrap_or(u32::MAX),
            sites,
            when,
            open_on,
            hit: hit.map(Into::into),
        }
    }
}

impl From<views::Queue> for Queue {
    fn from(views::Queue { tree, rows, below }: views::Queue) -> Self {
        Self {
            tree: tree.into(),
            rows: rows.into_iter().map(Into::into).collect(),
            below: u32::try_from(below).unwrap_or(u32::MAX),
        }
    }
}

impl From<views::QueueRow> for QueueRow {
    fn from(views::QueueRow { page, kept, quick }: views::QueueRow) -> Self {
        Self {
            page: page.into(),
            kept,
            quick: quick.into(),
        }
    }
}
