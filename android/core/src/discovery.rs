use canopy::views;
use url::Url;

use super::{
    input_error, AddressScope, BrowserError, CaptureId, ElsewhereGroup, MobileBrowser, PageId,
    TreeBadge, TreeId,
};

#[uniffi::export]
impl MobileBrowser {
    pub fn omnibox(&self, query: OmniboxQuery) -> Result<Omnibox, BrowserError> {
        let mut views = self.lock()?;
        Ok(views.omnibox(query.try_into()?)?.into())
    }

    pub fn start(&self) -> Result<StartScreenData, BrowserError> {
        let mut views = self.lock()?;
        Ok(views.start()?.into())
    }

    pub fn bookmarks(&self, query: String) -> Result<BookmarksList, BrowserError> {
        let mut views = self.lock()?;
        Ok(views.bookmarks(&query)?.into())
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, uniffi::Record)]
pub struct BookmarkId {
    pub value: i64,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, uniffi::Record)]
pub struct SuggestionKey {
    pub key: String,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum OmniboxPick {
    Navigate { url: String, scope: AddressScope },
    Waiting { page: PageId },
    Visit { page: PageId },
    Bookmark { id: BookmarkId },
    Tree { tree: TreeId },
    Path { first: String, second: String },
    SavedText { page: PageId, capture: CaptureId },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum OmniboxIcon {
    Site { site: String, waiting: bool },
    Path { first: String, second: String },
    Web,
    Search,
    Saved,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct OmniboxQuery {
    pub text: String,
    pub scope: AddressScope,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum OmniboxGroup {
    Waiting,
    Suggested,
    Web,
    Bookmarks,
    Forest,
    SavedText,
    Elsewhere,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct OmniboxRow {
    pub key: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: OmniboxIcon,
    pub pick: OmniboxPick,
    pub is_default: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct OmniboxSection {
    pub group: OmniboxGroup,
    pub heading: String,
    pub rows: Vec<OmniboxRow>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct Omnibox {
    pub query: OmniboxQuery,
    pub sections: Vec<OmniboxSection>,
    pub default_pick: Option<OmniboxPick>,
    pub bookmark_count: u32,
    pub input_hint: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ShelfCard {
    pub tree: TreeBadge,
    pub pages: u32,
    pub waiting: u32,
    pub sites: String,
    pub when: String,
    pub open_on: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct BookmarkRow {
    pub id: BookmarkId,
    pub title: String,
    pub label: String,
    pub url: String,
    pub site: String,
    pub folder: Option<String>,
    pub open: OmniboxPick,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct BookmarkSection {
    pub key: String,
    pub heading: Option<String>,
    pub folder: Option<String>,
    pub rows: Vec<BookmarkRow>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct BookmarksList {
    pub sections: Vec<BookmarkSection>,
    pub folders: Vec<String>,
    pub total: u32,
    pub empty: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum BookmarkFolder {
    Existing { name: String },
    Named { name: String },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct BookmarkDraft {
    pub url: String,
    pub title: String,
    pub folder: Option<BookmarkFolder>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct BookmarkSnapshot {
    pub id: BookmarkId,
    pub url: String,
    pub title: String,
    pub folder: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum BookmarkSelection {
    One { id: BookmarkId },
    Folder { name: String },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum BookmarkSlot {
    Before { id: BookmarkId },
    After { id: BookmarkId },
    End { folder: Option<BookmarkFolder> },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum BookmarkAction {
    Add {
        draft: BookmarkDraft,
    },
    Update {
        id: BookmarkId,
        expected: Option<BookmarkSnapshot>,
        draft: BookmarkDraft,
    },
    Place {
        what: BookmarkSelection,
        to: BookmarkSlot,
    },
    Remove {
        what: BookmarkSelection,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum SuggestionKind {
    Page,
    Tree,
    Path,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum SuggestionKeep {
    Bookmark { url: String, title: String },
    ShelveTree { tree: TreeId },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SuggestionCard {
    pub key: SuggestionKey,
    pub kind: SuggestionKind,
    pub title: String,
    pub why: String,
    pub icon: OmniboxIcon,
    pub open: OmniboxPick,
    pub keep: SuggestionKeep,
    pub keep_label: String,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ResumeCard {
    pub tree: TreeBadge,
    pub device: Option<String>,
    pub when_label: String,
    pub note: Option<String>,
    pub resume: super::PageBadge,
    pub source: Option<super::PageBadge>,
    pub excerpt: Option<String>,
    pub related: Vec<super::PageBadge>,
    pub other: Vec<super::PageBadge>,
    pub waiting: u32,
}

impl From<views::Continuation> for ResumeCard {
    fn from(card: views::Continuation) -> Self {
        Self {
            tree: card.tree.into(),
            device: card.device,
            when_label: card.when,
            note: card.note,
            resume: card.resume.into(),
            source: card.source.map(Into::into),
            excerpt: card.excerpt,
            related: card.related.into_iter().map(Into::into).collect(),
            other: card.other.into_iter().map(Into::into).collect(),
            waiting: card.waiting as u32,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct StartScreenData {
    pub continuations: Vec<ResumeCard>,
    pub recent: Vec<super::PageBadge>,
    pub pins: Vec<super::PageBadge>,
    pub shelf: Vec<ShelfCard>,
    pub elsewhere: Vec<ElsewhereGroup>,
    pub bookmarks: Vec<BookmarkRow>,
    pub suggestions: Vec<SuggestionCard>,
}

fn parse_web_url(url: &str) -> Result<Url, BrowserError> {
    canopy::address::web_url(url).map_err(|error| BrowserError::Input(error.to_string()))
}

impl BookmarkId {
    pub(super) fn parse(self) -> Result<canopy::browser::BookmarkId, BrowserError> {
        let Self { value } = self;
        if value <= 0 {
            return Err(input_error("bookmark id", &value.to_string()));
        }
        Ok(canopy::browser::BookmarkId::from_raw(value))
    }
}

impl SuggestionKey {
    pub(super) fn parse(self) -> Result<views::SuggestionKey, BrowserError> {
        let Self { key } = self;
        key.parse().map_err(|_| input_error("suggestion key", &key))
    }
}

impl OmniboxPick {
    pub(super) fn parse(self) -> Result<views::OmniboxPick, BrowserError> {
        Ok(match self {
            Self::Navigate { url, scope } => views::OmniboxPick::Navigate {
                url: parse_web_url(&url)?,
                scope: scope.parse()?,
            },
            Self::Waiting { page } => views::OmniboxPick::Waiting(page.parse()?),
            Self::Visit { page } => views::OmniboxPick::Visit(page.parse()?),
            Self::Bookmark { id } => views::OmniboxPick::Bookmark(id.parse()?),
            Self::Tree { tree } => views::OmniboxPick::Tree(tree.parse()?),
            Self::Path { first, second } => views::OmniboxPick::Path {
                first: parse_web_url(&first)?,
                second: parse_web_url(&second)?,
            },
            Self::SavedText { page, capture } => views::OmniboxPick::SavedText {
                page: page.parse()?,
                capture: capture.parse()?,
            },
        })
    }
}

impl SuggestionKeep {
    pub(super) fn parse(self) -> Result<views::SuggestionKeep, BrowserError> {
        Ok(match self {
            Self::Bookmark { url, title } => views::SuggestionKeep::Bookmark {
                url: parse_web_url(&url)?,
                title,
            },
            Self::ShelveTree { tree } => views::SuggestionKeep::ShelveTree {
                tree: tree.parse()?,
            },
        })
    }
}

impl From<canopy::browser::BookmarkId> for BookmarkId {
    fn from(id: canopy::browser::BookmarkId) -> Self {
        Self { value: id.get() }
    }
}

impl From<views::SuggestionKey> for SuggestionKey {
    fn from(key: views::SuggestionKey) -> Self {
        Self {
            key: key.to_string(),
        }
    }
}

impl From<views::OmniboxPick> for OmniboxPick {
    fn from(pick: views::OmniboxPick) -> Self {
        match pick {
            views::OmniboxPick::Navigate { url, scope } => Self::Navigate {
                url: url.into(),
                scope: scope.into(),
            },
            views::OmniboxPick::Waiting(page) => Self::Waiting { page: page.into() },
            views::OmniboxPick::Visit(page) => Self::Visit { page: page.into() },
            views::OmniboxPick::Bookmark(id) => Self::Bookmark { id: id.into() },
            views::OmniboxPick::Tree(tree) => Self::Tree { tree: tree.into() },
            views::OmniboxPick::Path { first, second } => Self::Path {
                first: first.into(),
                second: second.into(),
            },
            views::OmniboxPick::SavedText { page, capture } => Self::SavedText {
                page: page.into(),
                capture: capture.into(),
            },
        }
    }
}

impl From<views::OmniboxIcon> for OmniboxIcon {
    fn from(icon: views::OmniboxIcon) -> Self {
        match icon {
            views::OmniboxIcon::Site { site, waiting } => Self::Site { site, waiting },
            views::OmniboxIcon::Path { first, second } => Self::Path { first, second },
            views::OmniboxIcon::Web => Self::Web,
            views::OmniboxIcon::Search => Self::Search,
            views::OmniboxIcon::Saved => Self::Saved,
        }
    }
}

impl TryFrom<OmniboxQuery> for views::OmniboxQuery {
    type Error = BrowserError;
    fn try_from(OmniboxQuery { text, scope }: OmniboxQuery) -> Result<Self, BrowserError> {
        Ok(Self {
            text,
            scope: scope.parse()?,
        })
    }
}

impl From<views::OmniboxQuery> for OmniboxQuery {
    fn from(views::OmniboxQuery { text, scope }: views::OmniboxQuery) -> Self {
        Self {
            text,
            scope: scope.into(),
        }
    }
}

impl From<views::OmniboxGroup> for OmniboxGroup {
    fn from(group: views::OmniboxGroup) -> Self {
        match group {
            views::OmniboxGroup::Waiting => Self::Waiting,
            views::OmniboxGroup::Suggested => Self::Suggested,
            views::OmniboxGroup::Web => Self::Web,
            views::OmniboxGroup::Bookmarks => Self::Bookmarks,
            views::OmniboxGroup::Forest => Self::Forest,
            views::OmniboxGroup::SavedText => Self::SavedText,
            views::OmniboxGroup::Elsewhere => Self::Elsewhere,
        }
    }
}

impl From<views::OmniboxRow> for OmniboxRow {
    fn from(
        views::OmniboxRow {
            key,
            title,
            subtitle,
            icon,
            pick,
            is_default,
        }: views::OmniboxRow,
    ) -> Self {
        Self {
            key,
            title,
            subtitle,
            icon: icon.into(),
            pick: pick.into(),
            is_default,
        }
    }
}

impl From<views::OmniboxSection> for OmniboxSection {
    fn from(
        views::OmniboxSection {
            group,
            heading,
            rows,
        }: views::OmniboxSection,
    ) -> Self {
        Self {
            group: group.into(),
            heading,
            rows: rows.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<views::Omnibox> for Omnibox {
    fn from(
        views::Omnibox {
            query,
            sections,
            default_pick,
            bookmark_count,
            input_hint,
        }: views::Omnibox,
    ) -> Self {
        Self {
            query: query.into(),
            sections: sections.into_iter().map(Into::into).collect(),
            default_pick: default_pick.map(Into::into),
            bookmark_count: u32::try_from(bookmark_count).unwrap_or(u32::MAX),
            input_hint,
        }
    }
}

impl From<views::ShelfCard> for ShelfCard {
    fn from(
        views::ShelfCard {
            tree,
            pages,
            waiting,
            sites,
            when,
            open_on,
        }: views::ShelfCard,
    ) -> Self {
        Self {
            tree: tree.into(),
            pages: u32::try_from(pages).unwrap_or(u32::MAX),
            waiting: u32::try_from(waiting).unwrap_or(u32::MAX),
            sites,
            when,
            open_on,
        }
    }
}

impl BookmarkFolder {
    pub(super) fn parse(self) -> Result<Option<views::FolderName>, BrowserError> {
        match self {
            Self::Existing { name } => {
                let folder = views::FolderName::from_existing(&name)
                    .ok_or_else(|| input_error("bookmark folder", &name))?;
                Ok(Some(folder))
            }
            Self::Named { name } => Ok(views::FolderName::parse(&name)),
        }
    }
}

impl BookmarkDraft {
    pub(super) fn parse(self) -> Result<views::BookmarkDraft, BrowserError> {
        let url = views::BookmarkUrl::parse(&self.url)
            .map_err(|err| BrowserError::Input(err.to_string()))?;
        let folder = self
            .folder
            .map(BookmarkFolder::parse)
            .transpose()?
            .flatten();
        Ok(views::BookmarkDraft::new(url, &self.title, folder))
    }
}

impl BookmarkSnapshot {
    pub(super) fn parse(self) -> Result<views::Bookmark, BrowserError> {
        let Self {
            id,
            url,
            title,
            folder,
        } = self;
        Ok(views::Bookmark {
            added_at: None,
            id: id.parse()?,
            url: parse_web_url(&url)?,
            title,
            folder,
        })
    }
}

impl BookmarkSelection {
    pub(super) fn parse(self) -> Result<views::BookmarkSelection, BrowserError> {
        Ok(match self {
            Self::One { id } => views::BookmarkSelection::One(id.parse()?),
            Self::Folder { name } => {
                let folder = views::FolderName::from_existing(&name)
                    .ok_or_else(|| input_error("bookmark folder", &name))?;
                views::BookmarkSelection::Folder(folder)
            }
        })
    }
}

impl BookmarkSlot {
    pub(super) fn parse(self) -> Result<views::BookmarkSlot, BrowserError> {
        Ok(match self {
            Self::Before { id } => views::BookmarkSlot::Before(id.parse()?),
            Self::After { id } => views::BookmarkSlot::After(id.parse()?),
            Self::End { folder } => {
                views::BookmarkSlot::End(folder.map(BookmarkFolder::parse).transpose()?.flatten())
            }
        })
    }
}

impl BookmarkAction {
    pub(super) fn parse(self) -> Result<views::BookmarkAction, BrowserError> {
        Ok(match self {
            Self::Add { draft } => views::BookmarkAction::Add(draft.parse()?),
            Self::Update {
                id,
                expected,
                draft,
            } => views::BookmarkAction::Update {
                id: id.parse()?,
                expected: expected.map(BookmarkSnapshot::parse).transpose()?,
                draft: draft.parse()?,
            },
            Self::Place { what, to } => views::BookmarkAction::Place {
                what: what.parse()?,
                to: to.parse()?,
            },
            Self::Remove { what } => views::BookmarkAction::Remove(what.parse()?),
        })
    }
}

impl From<views::BookmarkRow> for BookmarkRow {
    fn from(
        views::BookmarkRow {
            id,
            title,
            label,
            url,
            site,
            folder,
            open,
        }: views::BookmarkRow,
    ) -> Self {
        Self {
            id: id.into(),
            title,
            label,
            url: url.into(),
            site,
            folder,
            open: open.into(),
        }
    }
}

impl From<views::BookmarkSection> for BookmarkSection {
    fn from(
        views::BookmarkSection {
            key,
            heading,
            folder,
            rows,
        }: views::BookmarkSection,
    ) -> Self {
        Self {
            key,
            heading,
            folder,
            rows: rows.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<views::BookmarksList> for BookmarksList {
    fn from(
        views::BookmarksList {
            sections,
            folders,
            total,
            empty,
        }: views::BookmarksList,
    ) -> Self {
        Self {
            sections: sections.into_iter().map(Into::into).collect(),
            folders,
            total: u32::try_from(total).unwrap_or(u32::MAX),
            empty,
        }
    }
}

impl From<views::SuggestionKind> for SuggestionKind {
    fn from(kind: views::SuggestionKind) -> Self {
        match kind {
            views::SuggestionKind::Page => Self::Page,
            views::SuggestionKind::Tree => Self::Tree,
            views::SuggestionKind::Path => Self::Path,
        }
    }
}

impl From<views::SuggestionKeep> for SuggestionKeep {
    fn from(keep: views::SuggestionKeep) -> Self {
        match keep {
            views::SuggestionKeep::Bookmark { url, title } => Self::Bookmark {
                url: url.into(),
                title,
            },
            views::SuggestionKeep::ShelveTree { tree } => Self::ShelveTree { tree: tree.into() },
        }
    }
}

impl From<views::SuggestionCard> for SuggestionCard {
    fn from(
        views::SuggestionCard {
            key,
            kind,
            title,
            why,
            icon,
            open,
            keep,
            keep_label,
        }: views::SuggestionCard,
    ) -> Self {
        Self {
            key: key.into(),
            kind: kind.into(),
            title,
            why,
            icon: icon.into(),
            open: open.into(),
            keep: keep.into(),
            keep_label,
        }
    }
}

impl From<views::Start> for StartScreenData {
    fn from(
        views::Start {
            continuations,
            recent,
            pins,
            shelf,
            elsewhere,
            bookmarks,
            suggestions,
        }: views::Start,
    ) -> Self {
        Self {
            continuations: continuations.into_iter().map(Into::into).collect(),
            recent: recent.into_iter().map(Into::into).collect(),
            pins: pins.into_iter().map(Into::into).collect(),
            shelf: shelf.into_iter().map(Into::into).collect(),
            elsewhere: elsewhere.into_iter().map(Into::into).collect(),
            bookmarks: bookmarks.into_iter().map(Into::into).collect(),
            suggestions: suggestions.into_iter().map(Into::into).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BrowserInput, ChromeEffect, EngineEffect, EngineHistory, Observation, Operation, Showing,
        TreeAct, ViewAct, ViewKey,
    };

    fn observe(view: ViewKey, observation: Observation) -> BrowserInput {
        BrowserInput::Observe {
            view,
            at_ms: 1,
            observation,
        }
    }

    fn first_issue(effects: &[EngineEffect]) -> (ViewKey, u64, String) {
        for effect in effects {
            if let EngineEffect::Issue {
                view,
                id,
                operation: Operation::LoadUrl { url },
            } = effect
            {
                return (*view, *id, url.clone());
            }
        }
        panic!("expected a LoadUrl issue in {effects:?}");
    }

    fn commit_load(
        browser: &MobileBrowser,
        view: ViewKey,
        issue: u64,
        url: &str,
        title: &str,
    ) -> (Showing, Vec<EngineEffect>) {
        let mut frame = None;
        let mut all_effects = Vec::new();
        for input in [
            BrowserInput::Issued {
                view,
                issue,
                accepted: true,
            },
            observe(view, Observation::Started { url: url.into() }),
            observe(
                view,
                Observation::HistoryChanged {
                    url: url.into(),
                    history: EngineHistory {
                        entries: vec![url.into()],
                        index: 0,
                    },
                },
            ),
            observe(
                view,
                Observation::Title {
                    url: url.into(),
                    title: title.into(),
                },
            ),
        ] {
            let update = browser.send(input).unwrap();
            all_effects.extend(update.engine);
            frame = update.frame.or(frame);
        }
        (frame.unwrap().showing.unwrap(), all_effects)
    }

    #[test]
    fn new_tab_targets_another_session_and_its_close_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let open = || MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        let browser = open();
        browser.send(BrowserInput::Resume).unwrap();
        let navigate = |address: &str, scope, title: &str| {
            let pick = browser
                .omnibox(OmniboxQuery {
                    text: address.into(),
                    scope,
                })
                .unwrap()
                .default_pick
                .unwrap();
            let update = browser.send(BrowserInput::Pick { pick }).unwrap();
            let (view, issue, url) = first_issue(&update.engine);
            commit_load(&browser, view, issue, &url, title).0
        };
        let first = navigate("garden.example.org", AddressScope::NewTree, "Garden");
        let tree = first.tree.unwrap().id;
        navigate("travel.example.org", AddressScope::NewTree, "Travel");
        let third = navigate(
            "garden.example.org/tools",
            AddressScope::Branch {
                tree: tree.clone(),
                parent: None,
            },
            "Tools",
        );
        assert_eq!(third.tree.unwrap().id, tree);
        let groups = browser.open_tabs(String::new()).unwrap();
        assert_eq!(groups.len(), 2);
        let garden = groups.iter().find(|group| group.tree.id == tree).unwrap();
        assert_eq!(garden.rows.len(), 2);
        let tools = browser.open_tabs("TOOLS".into()).unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].rows.len(), 1);
        assert_eq!(tools[0].rows[0].page.id, third.page.unwrap().id);

        let page = first.page.unwrap().id;
        let closed = browser
            .send(BrowserInput::CloseTab { page: page.clone() })
            .unwrap();
        let frame = closed.frame.unwrap();
        assert_eq!((frame.open_trees, frame.open_tabs), (2, 2));
        drop(browser);

        let browser = open();
        let resume = browser.send(BrowserInput::Resume).unwrap();
        assert_eq!(resume.frame.unwrap().open_tabs, 2);
        let groups = browser.open_tabs(String::new()).unwrap();
        assert_eq!(groups.len(), 2);
        assert!(groups.iter().all(|group| group.rows.len() == 1));
        assert!(groups.iter().all(|group| group.rows[0].page.id != page));
        assert!(browser
            .outline(Some(tree), String::new())
            .unwrap()
            .iter()
            .any(|row| row.page.id == page));
        let stale = browser.send(BrowserInput::SelectTab { page }).unwrap();
        assert!(stale.engine.is_empty());
    }

    #[test]
    fn omnibox_start_and_bookmarks_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();

        let empty_bookmarks = browser.bookmarks(String::new()).unwrap();
        assert_eq!(empty_bookmarks.total, 0);
        assert!(empty_bookmarks.sections.is_empty());
        assert!(empty_bookmarks.empty.is_some());

        let opened = browser
            .send(BrowserInput::Address {
                text: "example.org".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let (view, issue, url) = first_issue(&opened.engine);
        let (showing, _) = commit_load(&browser, view, issue, &url, "Example Domain");
        let tree_id = showing.tree.unwrap().id;

        browser
            .send(BrowserInput::ViewAct {
                view,
                act: ViewAct::SetBookmark { on: true },
            })
            .unwrap();

        let list = browser.bookmarks(String::new()).unwrap();
        assert_eq!(list.total, 1);
        assert_eq!(list.empty, None);
        assert_eq!(list.sections.len(), 1);
        let row = &list.sections[0].rows[0];
        assert_eq!(row.url, "https://example.org/");
        assert_eq!(row.label, "Example Domain");
        assert_eq!(row.site, "example.org");
        assert_eq!(row.open, OmniboxPick::Bookmark { id: row.id });

        let matched = browser.bookmarks("example".into()).unwrap();
        assert_eq!(matched.total, 1);
        assert_eq!(matched.sections.len(), 1);
        assert_eq!(matched.sections[0].rows.len(), 1);

        let no_match = browser.bookmarks("zzzz-unmatched".into()).unwrap();
        assert_eq!(no_match.total, 1);
        assert!(no_match.sections.is_empty());
        assert!(no_match.empty.is_some());

        let query = OmniboxQuery {
            text: "example".into(),
            scope: AddressScope::ThisTree,
        };
        let omnibox = browser.omnibox(query.clone()).unwrap();
        assert_eq!(omnibox.query, query);
        assert_eq!(omnibox.bookmark_count, 1);
        assert!(omnibox
            .sections
            .iter()
            .any(|s| s.group == OmniboxGroup::Bookmarks));
        assert!(omnibox
            .sections
            .iter()
            .any(|s| s.group == OmniboxGroup::Forest));

        let nav_omnibox = browser
            .omnibox(OmniboxQuery {
                text: "rust-lang.org".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        assert_eq!(
            nav_omnibox.default_pick,
            Some(OmniboxPick::Navigate {
                url: "https://rust-lang.org/".into(),
                scope: AddressScope::NewTree,
            })
        );

        browser
            .send(BrowserInput::TreeAct {
                tree: tree_id.clone(),
                act: TreeAct::Shelve,
            })
            .unwrap();

        let start = browser.start().unwrap();
        assert_eq!(start.bookmarks.len(), 1);
        assert_eq!(start.bookmarks[0].url, "https://example.org/");
        assert_eq!(start.shelf.len(), 1);
        assert_eq!(start.shelf[0].tree.id, tree_id);
        assert_eq!(start.shelf[0].pages, 1);
    }

    #[test]
    fn boundary_parsing_rejects_invalid_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();

        let bad_inputs = [
            BrowserInput::RemoveBookmark {
                id: BookmarkId { value: 0 },
            },
            BrowserInput::RemoveBookmark {
                id: BookmarkId { value: -42 },
            },
            BrowserInput::DeclineSuggestion {
                key: SuggestionKey { key: String::new() },
            },
            BrowserInput::DeclineSuggestion {
                key: SuggestionKey {
                    key: "unknown https://example.org/".into(),
                },
            },
            BrowserInput::DeclineSuggestion {
                key: SuggestionKey {
                    key: "page javascript:alert(1)".into(),
                },
            },
            BrowserInput::DeclineSuggestion {
                key: SuggestionKey {
                    key: "tree not-a-ulid".into(),
                },
            },
            BrowserInput::DeclineSuggestion {
                key: SuggestionKey {
                    key: "path only-one-site".into(),
                },
            },
            BrowserInput::Pick {
                pick: OmniboxPick::Navigate {
                    url: "javascript:alert(1)".into(),
                    scope: AddressScope::NewTree,
                },
            },
            BrowserInput::Pick {
                pick: OmniboxPick::Navigate {
                    url: "file:///etc/passwd".into(),
                    scope: AddressScope::NewTree,
                },
            },
            BrowserInput::Pick {
                pick: OmniboxPick::Path {
                    first: "mailto:a@example.org".into(),
                    second: "https://example.org/".into(),
                },
            },
            BrowserInput::Pick {
                pick: OmniboxPick::Path {
                    first: "https://example.org/".into(),
                    second: "not a url".into(),
                },
            },
            BrowserInput::Pick {
                pick: OmniboxPick::Waiting {
                    page: PageId {
                        ulid: "not-a-ulid".into(),
                    },
                },
            },
            BrowserInput::Pick {
                pick: OmniboxPick::Visit {
                    page: PageId {
                        ulid: "not-a-ulid".into(),
                    },
                },
            },
            BrowserInput::Pick {
                pick: OmniboxPick::Bookmark {
                    id: BookmarkId { value: 0 },
                },
            },
            BrowserInput::Pick {
                pick: OmniboxPick::Tree {
                    tree: TreeId {
                        root_ulid: "not-a-ulid".into(),
                    },
                },
            },
            BrowserInput::KeepSuggestion {
                keep: SuggestionKeep::Bookmark {
                    url: "javascript:alert(1)".into(),
                    title: "Bad".into(),
                },
            },
            BrowserInput::KeepSuggestion {
                keep: SuggestionKeep::ShelveTree {
                    tree: TreeId {
                        root_ulid: "not-a-ulid".into(),
                    },
                },
            },
        ];

        for input in bad_inputs {
            let result = browser.send(input.clone());
            assert!(
                matches!(result, Err(BrowserError::Input(_))),
                "expected Input error for {input:?}, got {result:?}"
            );
        }
    }

    #[test]
    fn pick_navigate_bookmark_visit_and_path_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();

        let nav = browser
            .send(BrowserInput::Pick {
                pick: OmniboxPick::Navigate {
                    url: "https://alpha.example/".into(),
                    scope: AddressScope::NewTree,
                },
            })
            .unwrap();
        assert!(nav.chrome.contains(&ChromeEffect::EnterPage));
        let (view, issue, url) = first_issue(&nav.engine);
        assert_eq!(url, "https://alpha.example/");
        let (showing, _) = commit_load(&browser, view, issue, &url, "Alpha");
        let page_a = showing.page.unwrap().id;
        let tree_a = showing.tree.unwrap().id;

        browser
            .send(BrowserInput::KeepSuggestion {
                keep: SuggestionKeep::Bookmark {
                    url: "https://beta.example/".into(),
                    title: "Beta".into(),
                },
            })
            .unwrap();
        let bookmark_id = browser.bookmarks(String::new()).unwrap().sections[0].rows[0].id;

        let from_bookmark = browser
            .send(BrowserInput::Pick {
                pick: OmniboxPick::Bookmark { id: bookmark_id },
            })
            .unwrap();
        assert!(from_bookmark.chrome.contains(&ChromeEffect::EnterPage));
        let (_, _, bookmark_url) = first_issue(&from_bookmark.engine);
        assert_eq!(bookmark_url, "https://beta.example/");

        browser
            .send(BrowserInput::TreeAct {
                tree: tree_a,
                act: TreeAct::Shelve,
            })
            .unwrap();

        let reopened = browser
            .send(BrowserInput::Pick {
                pick: OmniboxPick::Visit {
                    page: page_a.clone(),
                },
            })
            .unwrap();
        assert!(reopened
            .chrome
            .contains(&ChromeEffect::Reading { page: page_a }));

        let path = browser
            .send(BrowserInput::Pick {
                pick: OmniboxPick::Path {
                    first: "https://first.example/".into(),
                    second: "https://second.example/".into(),
                },
            })
            .unwrap();
        assert!(path.chrome.contains(&ChromeEffect::EnterPage));
        let (path_view, path_issue, first_url) = first_issue(&path.engine);
        assert_eq!(first_url, "https://first.example/");
        let (_, follow_up) = commit_load(&browser, path_view, path_issue, &first_url, "First");
        let (_, _, second_url) = first_issue(&follow_up);
        assert_eq!(second_url, "https://second.example/");
    }

    #[test]
    fn remove_bookmark_undo_keep_and_decline_suggestion_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();

        browser
            .send(BrowserInput::KeepSuggestion {
                keep: SuggestionKeep::Bookmark {
                    url: "https://kept.example/".into(),
                    title: "Kept".into(),
                },
            })
            .unwrap();
        let list = browser.bookmarks(String::new()).unwrap();
        assert_eq!(list.total, 1);
        let id = list.sections[0].rows[0].id;

        let removed = browser.send(BrowserInput::RemoveBookmark { id }).unwrap();
        let undo = removed
            .chrome
            .into_iter()
            .find_map(|effect| match effect {
                ChromeEffect::Undoable { undo } => Some(undo),
                _ => None,
            })
            .expect("removing a bookmark should offer undo");
        assert_eq!(browser.bookmarks(String::new()).unwrap().total, 0);

        browser
            .send(BrowserInput::Undo { token: undo.token })
            .unwrap();
        assert_eq!(browser.bookmarks(String::new()).unwrap().total, 1);

        let opened = browser
            .send(BrowserInput::Address {
                text: "shelf-me.example".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let (view, issue, url) = first_issue(&opened.engine);
        let (showing, _) = commit_load(&browser, view, issue, &url, "Shelf Me");
        let tree_id = showing.tree.unwrap().id;

        browser
            .send(BrowserInput::KeepSuggestion {
                keep: SuggestionKeep::ShelveTree {
                    tree: tree_id.clone(),
                },
            })
            .unwrap();
        let start = browser.start().unwrap();
        assert_eq!(start.shelf.len(), 1);
        assert_eq!(start.shelf[0].tree.id, tree_id);

        for key in [
            "page https://kept.example/",
            &format!("tree {}", tree_id.root_ulid),
            "path first.example second.example",
        ] {
            browser
                .send(BrowserInput::DeclineSuggestion {
                    key: SuggestionKey { key: key.into() },
                })
                .unwrap();
        }
    }

    #[test]
    fn bookmark_actions_round_trip_through_uniffi_door() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();

        assert!(matches!(
            browser.send(BrowserInput::Bookmark {
                action: BookmarkAction::Add {
                    draft: BookmarkDraft {
                        url: "javascript:alert(1)".into(),
                        title: "Bad".into(),
                        folder: None,
                    },
                },
            }),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            browser.send(BrowserInput::Bookmark {
                action: BookmarkAction::Remove {
                    what: BookmarkSelection::Folder { name: "   ".into() },
                },
            }),
            Err(BrowserError::Input(_))
        ));

        browser
            .send(BrowserInput::Bookmark {
                action: BookmarkAction::Add {
                    draft: BookmarkDraft {
                        url: "alpha.example".into(),
                        title: "Alpha".into(),
                        folder: Some(BookmarkFolder::Named {
                            name: " Work ".into(),
                        }),
                    },
                },
            })
            .unwrap();
        browser
            .send(BrowserInput::Bookmark {
                action: BookmarkAction::Add {
                    draft: BookmarkDraft {
                        url: "https://beta.example/".into(),
                        title: "Beta".into(),
                        folder: Some(BookmarkFolder::Existing {
                            name: "Work".into(),
                        }),
                    },
                },
            })
            .unwrap();

        let list = browser.bookmarks(String::new()).unwrap();
        assert_eq!(list.total, 2);
        assert_eq!(list.folders, vec!["Work".to_owned()]);
        assert_eq!(list.sections[0].folder.as_deref(), Some("Work"));
        let alpha = list.sections[0].rows[0].clone();
        let beta = list.sections[0].rows[1].clone();
        assert_eq!(alpha.title, "Alpha");

        browser
            .send(BrowserInput::Bookmark {
                action: BookmarkAction::Update {
                    id: alpha.id,
                    expected: Some(BookmarkSnapshot {
                        id: alpha.id,
                        url: alpha.url.clone(),
                        title: alpha.title.clone(),
                        folder: alpha.folder.clone(),
                    }),
                    draft: BookmarkDraft {
                        url: "https://alpha.example/guide".into(),
                        title: "Alpha Guide".into(),
                        folder: Some(BookmarkFolder::Existing {
                            name: "Work".into(),
                        }),
                    },
                },
            })
            .unwrap();

        browser
            .send(BrowserInput::Bookmark {
                action: BookmarkAction::Place {
                    what: BookmarkSelection::One { id: beta.id },
                    to: BookmarkSlot::Before { id: alpha.id },
                },
            })
            .unwrap();

        let reordered = browser.bookmarks(String::new()).unwrap();
        assert_eq!(reordered.sections[0].rows[0].id, beta.id);
        assert_eq!(reordered.sections[0].rows[1].id, alpha.id);
        assert_eq!(reordered.sections[0].rows[1].title, "Alpha Guide");

        browser
            .send(BrowserInput::Bookmark {
                action: BookmarkAction::Place {
                    what: BookmarkSelection::Folder {
                        name: "Work".into(),
                    },
                    to: BookmarkSlot::End {
                        folder: Some(BookmarkFolder::Named {
                            name: "Reading".into(),
                        }),
                    },
                },
            })
            .unwrap();
        let renamed = browser.bookmarks(String::new()).unwrap();
        assert_eq!(renamed.folders, vec!["Reading".to_owned()]);
        assert_eq!(renamed.sections[0].folder.as_deref(), Some("Reading"));

        let removed = browser
            .send(BrowserInput::Bookmark {
                action: BookmarkAction::Remove {
                    what: BookmarkSelection::Folder {
                        name: "Reading".into(),
                    },
                },
            })
            .unwrap();
        let undo = removed
            .chrome
            .into_iter()
            .find_map(|e| match e {
                ChromeEffect::Undoable { undo } => Some(undo),
                _ => None,
            })
            .expect("folder delete should offer undo");
        assert_eq!(browser.bookmarks(String::new()).unwrap().total, 0);

        browser
            .send(BrowserInput::Undo { token: undo.token })
            .unwrap();
        let restored = browser.bookmarks(String::new()).unwrap();
        assert_eq!(restored.total, 2);
        assert_eq!(restored.folders, vec!["Reading".to_owned()]);
        assert_eq!(restored.sections[0].rows[0].id, beta.id);
        assert_eq!(restored.sections[0].rows[1].id, alpha.id);
    }

    #[test]
    fn padded_existing_folder_preserved_on_edit_and_move() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();

        assert!(matches!(
            browser.send(BrowserInput::Bookmark {
                action: BookmarkAction::Add {
                    draft: BookmarkDraft {
                        url: "https://invalid.example/".into(),
                        title: "Blank Existing".into(),
                        folder: Some(BookmarkFolder::Existing { name: "   ".into() }),
                    },
                },
            }),
            Err(BrowserError::Input(_))
        ));

        browser
            .send(BrowserInput::Bookmark {
                action: BookmarkAction::Add {
                    draft: BookmarkDraft {
                        url: "https://alpha.example/".into(),
                        title: "Alpha".into(),
                        folder: Some(BookmarkFolder::Existing {
                            name: " Work ".into(),
                        }),
                    },
                },
            })
            .unwrap();
        browser
            .send(BrowserInput::Bookmark {
                action: BookmarkAction::Add {
                    draft: BookmarkDraft {
                        url: "https://beta.example/".into(),
                        title: "Beta".into(),
                        folder: None,
                    },
                },
            })
            .unwrap();

        let initial = browser.bookmarks(String::new()).unwrap();
        assert_eq!(initial.folders, vec![" Work ".to_owned()]);
        let alpha = initial
            .sections
            .iter()
            .flat_map(|section| &section.rows)
            .find(|row| row.url == "https://alpha.example/")
            .unwrap()
            .clone();
        let beta = initial
            .sections
            .iter()
            .flat_map(|section| &section.rows)
            .find(|row| row.url == "https://beta.example/")
            .unwrap()
            .clone();
        assert_eq!(alpha.folder.as_deref(), Some(" Work "));

        browser
            .send(BrowserInput::Bookmark {
                action: BookmarkAction::Update {
                    id: alpha.id,
                    expected: Some(BookmarkSnapshot {
                        id: alpha.id,
                        url: alpha.url.clone(),
                        title: alpha.title.clone(),
                        folder: alpha.folder.clone(),
                    }),
                    draft: BookmarkDraft {
                        url: alpha.url.clone(),
                        title: "Alpha Renamed".into(),
                        folder: Some(BookmarkFolder::Existing {
                            name: " Work ".into(),
                        }),
                    },
                },
            })
            .unwrap();

        let after_edit = browser.bookmarks(String::new()).unwrap();
        assert_eq!(after_edit.folders, vec![" Work ".to_owned()]);
        let edited_alpha = after_edit
            .sections
            .iter()
            .flat_map(|section| &section.rows)
            .find(|row| row.id == alpha.id)
            .unwrap();
        assert_eq!(edited_alpha.title, "Alpha Renamed");
        assert_eq!(edited_alpha.folder.as_deref(), Some(" Work "));

        browser
            .send(BrowserInput::Bookmark {
                action: BookmarkAction::Place {
                    what: BookmarkSelection::One { id: beta.id },
                    to: BookmarkSlot::End {
                        folder: Some(BookmarkFolder::Existing {
                            name: " Work ".into(),
                        }),
                    },
                },
            })
            .unwrap();

        let after_move = browser.bookmarks(String::new()).unwrap();
        assert_eq!(after_move.folders, vec![" Work ".to_owned()]);
        assert_eq!(after_move.sections.len(), 1);
        assert_eq!(after_move.sections[0].folder.as_deref(), Some(" Work "));
        assert_eq!(after_move.sections[0].rows.len(), 2);
        assert_eq!(after_move.sections[0].rows[1].id, beta.id);
    }
}
