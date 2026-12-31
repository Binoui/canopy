//! The UniFFI door between Canopy's core and the Android app.
//!
//! Every type here mirrors one in `canopy::views`, and every conversion names each field,
//! so a field added in the core fails this build until it has a mirror. Ids and addresses
//! are parsed here. An engine notice that cannot be parsed is dropped like a stale one; an
//! app action that cannot be parsed is an input error. No tree rule lives here.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use canopy::{browser::Browser, views};
use url::Url;

mod blocking;
mod discovery;
mod lifecycle;
mod maps;
mod memory;
mod pane;
mod profiles;
mod search;
mod sync;
mod vault;
mod workspace;

pub use blocking::*;
pub use discovery::*;
pub use lifecycle::*;
pub use memory::*;
pub use pane::*;
pub use profiles::*;
pub use search::*;
pub use sync::*;
pub use vault::*;
pub use workspace::*;

uniffi::setup_scaffolding!();

/// Kotlin reads the text for the person from the exception's `message`.
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum BrowserError {
    /// The person's input cannot be used.
    Input(String),
    /// The page or tree asked for is not in an open tree any more.
    Gone(String),
    /// The database failed.
    Store(String),
}

impl std::fmt::Display for BrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input(message) | Self::Gone(message) | Self::Store(message) => {
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for BrowserError {}

impl From<views::Error> for BrowserError {
    fn from(error: views::Error) -> Self {
        match error {
            views::Error::Input(message) => Self::Input(message),
            views::Error::Gone(message) => Self::Gone(message),
            views::Error::Store(error) => Self::Store(format!("{error:#}")),
        }
    }
}

/// The phone's browser: the forest database and every web view's navigation state.
#[derive(uniffi::Object)]
pub struct MobileBrowser {
    views: Mutex<views::Views>,
    blocker: canopy::blocking::RequestBlocker,
    refresher: canopy::blocking::BlocklistRefresher,
}

#[uniffi::export]
impl MobileBrowser {
    /// Opens `forest.sqlite3` in `data_dir`. Call it off the main thread.
    #[uniffi::constructor]
    pub fn open(data_dir: String) -> Result<Arc<Self>, BrowserError> {
        let data_path = Path::new(&data_dir);
        let browser = Browser::open(&data_path.join("forest.sqlite3"))
            .map_err(|error| BrowserError::Store(format!("{error:#}")))?;
        Ok(Self::from_views(data_path, views::Views::new(browser)))
    }

    /// Applies one input, in the order the host's mailbox received them.
    pub fn send(&self, input: BrowserInput) -> Result<Update, BrowserError> {
        let Some(input) = input.parse()? else {
            return Ok(Update::default());
        };
        let mut views = self.lock()?;
        Ok(views.send(input)?.into())
    }

    /// Recorded downloads, newest first.
    pub fn downloads(&self) -> Result<Vec<DownloadEntry>, BrowserError> {
        let views = self.lock()?;
        Ok(views
            .downloads()?
            .into_iter()
            .map(DownloadEntry::from)
            .collect())
    }
}

impl MobileBrowser {
    pub(crate) fn from_views(data_dir: &Path, views: views::Views) -> Arc<Self> {
        let (prefs, blocker, refresher) =
            canopy::blocking::MobileBlocking::open(data_dir).into_parts();
        refresher.load_cached();
        let search_engine = canopy::address::SearchEngineStore::load(data_dir);
        Arc::new(Self {
            views: Mutex::new(
                views
                    .with_tabs(data_dir)
                    .with_blocking(prefs)
                    .with_search_engine(search_engine),
            ),
            blocker,
            refresher,
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, views::Views>, BrowserError> {
        self.views.lock().map_err(|_| {
            BrowserError::Store(
                "An earlier failure left the browser unusable. Restart Canopy.".into(),
            )
        })
    }
}

/// Answers `shouldOverrideUrlLoading` on the main thread without touching the store.
#[uniffi::export]
pub fn decide(url: String, main_frame: bool) -> Decision {
    views::decide(&url, main_frame).into()
}

/// Decides from memory alone how to handle a popup window on the main thread.
#[uniffi::export]
pub fn plan_popup(opener: PopupOpener, first: PopupFirst) -> PopupPlan {
    views::plan_popup(opener.into(), first.into()).into()
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SiteIdentity {
    pub host: String,
    pub https: bool,
}

#[uniffi::export]
pub fn site_identity(address: String) -> Option<SiteIdentity> {
    let url = canopy::address::web_url(&address).ok()?;
    Some(SiteIdentity {
        host: url[url::Position::BeforeHost..url::Position::AfterPort].to_owned(),
        https: url.scheme() == "https",
    })
}

#[uniffi::export]
pub fn site_initial(site: String) -> String {
    canopy::naming::site_initial(&site)
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, uniffi::Record)]
pub struct ViewKey {
    pub value: u64,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, uniffi::Record)]
pub struct PageId {
    pub ulid: String,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, uniffi::Record)]
pub struct TreeId {
    pub root_ulid: String,
}

/// Pass it back as the frame gave it: `generation` names the document, not only the page.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct DocumentKey {
    pub view: ViewKey,
    pub page: PageId,
    pub generation: u64,
}

/// `WebView.copyBackForwardList()`: the entries' addresses and `currentIndex`, -1 when empty.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct EngineHistory {
    pub entries: Vec<String>,
    pub index: i32,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum AddressScope {
    ThisTree,
    Branch {
        tree: TreeId,
        parent: Option<PageId>,
    },
    NewTree,
    InSession {
        session: String,
    },
    NewSession {
        title: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum LinkChoice {
    Later,
    Open,
    NewTree,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum ViewAct {
    Reload,
    Stop,
    Forward { to: PageId },
    SetBookmark { on: bool },
    DesktopSite { on: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum CertificateProblem {
    Untrusted,
    Expired,
    NotYetValid,
    WrongHost,
    Invalid,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum FailureReason {
    Offline,
    HostNotFound,
    CannotConnect,
    TimedOut,
    TooManyRedirects,
    Unsafe,
    Certificate { problem: CertificateProblem },
    Other { description: String },
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct Failure {
    pub url: String,
    pub reason: FailureReason,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum EngineFailure {
    Request { code: i32, description: String },
    Certificate { primary_error: i32 },
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum BrowserInput {
    Workspace {
        action: WorkspaceAction,
    },
    Pane {
        action: PaneAction,
    },
    Resume,
    DetachHost,
    LiveLimit {
        limit: u32,
    },
    Address {
        text: String,
        scope: AddressScope,
    },
    Pick {
        pick: OmniboxPick,
    },
    RemoveBookmark {
        id: BookmarkId,
    },
    Bookmark {
        action: BookmarkAction,
    },
    KeepSuggestion {
        keep: SuggestionKeep,
    },
    DeclineSuggestion {
        key: SuggestionKey,
    },
    Incoming {
        url: String,
    },
    Retry {
        view: ViewKey,
        url: String,
    },
    CloseBranch {
        expected: PageId,
    },
    Next {
        expected: PageId,
    },
    OpenSitePin {
        token: u64,
        tree: TreeId,
        address: String,
        saved: bool,
    },
    OpenPage {
        page: PageId,
    },
    SelectTab {
        page: PageId,
    },
    CloseTab {
        page: PageId,
    },
    OpenTree {
        tree: TreeId,
        page: Option<PageId>,
    },
    ContinueTree {
        tree: TreeId,
    },
    PageAct {
        page: PageId,
        act: PageAct,
    },
    TreeAct {
        tree: TreeId,
        act: TreeAct,
    },
    Undo {
        token: UndoToken,
    },
    ForgetUndo {
        token: UndoToken,
    },
    ShowActions {
        subject: Subject,
    },
    LocalZone {
        zone: LocalZone,
    },
    /// System Back, with the view shown when it was pressed and that view's list.
    Back {
        view: ViewKey,
        history: EngineHistory,
    },
    OfferLink {
        from: DocumentKey,
        url: String,
        text: String,
    },
    OfferImage {
        from: DocumentKey,
        src: String,
    },
    ChooseLink {
        offer: u64,
        choice: LinkChoice,
    },
    Saved {
        page: PageId,
        file: SavedFile,
    },
    RemoveDownload {
        id: i64,
    },
    Observe {
        view: ViewKey,
        at_ms: u64,
        observation: Observation,
    },
    Issued {
        view: ViewKey,
        issue: u64,
        accepted: bool,
    },
    PageAsked {
        from: DocumentKey,
        url: String,
    },
    ViewLost {
        view: ViewKey,
    },
    ViewAct {
        view: ViewKey,
        act: ViewAct,
    },
    Theme {
        mode: ThemeMode,
    },
    SetBlocking {
        on: bool,
    },
    SetSiteBlocking {
        document: DocumentKey,
        on: bool,
    },
    BlockingUpdated,
    SetCaptureEnabled {
        enabled: bool,
    },
    SetSearchEngine {
        engine: SearchEngine,
    },
    Captured {
        ticket: CaptureTicket,
        raw_json: String,
    },
    RememberSelection {
        document: DocumentKey,
        raw_json: String,
    },
    OpenSavedLive {
        capture: CaptureId,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum Observation {
    Press,
    Requested {
        url: String,
        redirect: bool,
    },
    FormPost,
    Started {
        url: String,
    },
    HistoryChanged {
        url: String,
        history: EngineHistory,
    },
    Title {
        url: String,
        title: String,
    },
    Finished {
        url: String,
    },
    Failed {
        url: String,
        failure: EngineFailure,
    },
    Scrolled {
        url: String,
        y: i64,
    },
    /// The view registered AndroidX's navigation listener. Send it once, before the view's
    /// first issue runs, and then stop sending `Requested`, `Started`, `HistoryChanged` and
    /// `Failed` for it.
    Listening,
    NavigationStarted {
        event: NavigationEvent,
    },
    NavigationRedirected {
        event: NavigationEvent,
    },
    /// With the view's list read in the callback.
    NavigationCompleted {
        event: NavigationEvent,
        history: EngineHistory,
    },
}

/// One `androidx.webkit.Navigation` as a listener callback sees it.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct NavigationEvent {
    /// The same for every callback of one `Navigation` object, and never reused in the view.
    pub navigation: u64,
    pub url: String,
    /// The `Page` it commits into, with an id kept for that object; null before it commits.
    pub page: Option<u64>,
    pub same_document: bool,
    pub reload: bool,
    pub history: bool,
    pub back: bool,
    pub forward: bool,
    pub initiated_by_page: bool,
    pub committed: bool,
    pub error_page: bool,
    pub status: i32,
    pub error_code: Option<i32>,
    pub error_description: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, uniffi::Record)]
pub struct Update {
    pub engine: Vec<EngineEffect>,
    pub chrome: Vec<ChromeEffect>,
    pub frame: Option<Frame>,
    pub site_link: Option<SiteLink>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SiteLink {
    pub token: u64,
    pub tree: TreeId,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum EngineEffect {
    Mount {
        view: ViewKey,
    },
    Retire {
        view: ViewKey,
    },
    Issue {
        view: ViewKey,
        id: u64,
        operation: Operation,
    },
    Show {
        view: ViewKey,
    },
    ScrollTo {
        view: ViewKey,
        y: i64,
    },
    ForgetPages {
        pages: Vec<PageId>,
    },
    Stop {
        view: ViewKey,
    },
    Configure {
        view: ViewKey,
        desktop: bool,
    },
    Capture {
        ticket: CaptureTicket,
        kind: CaptureKind,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum Operation {
    LoadUrl { url: String },
    Traverse { expected: EngineHistory, index: i32 },
    Reload { expected: String },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum ChromeEffect {
    LinkSheet {
        offer: LinkOffer,
    },
    ImageSheet {
        offer: ImageOffer,
    },
    Undoable {
        undo: Undo,
    },
    Actions {
        sheet: ActionSheet,
    },
    Reading {
        page: PageId,
    },
    EnterPage,
    LaterRefused,
    AtTreeStart,
    SavedText {
        page: PageId,
        capture: Option<CaptureId>,
    },
    Notice {
        message: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct LinkOffer {
    pub id: u64,
    pub url: String,
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ImageOffer {
    pub id: u64,
    pub page: PageId,
    pub url: String,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct SavedFile {
    pub path: String,
    pub size: u64,
    pub source: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct DownloadEntry {
    pub id: i64,
    pub visit: PageId,
    pub filename: String,
    pub path: String,
    pub size: u64,
    pub source_url: Option<String>,
    pub saved_at: i64,
    pub file_exists: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct Frame {
    pub revision: u64,
    pub open_trees: u32,
    pub open_tabs: u32,
    pub theme: ThemeMode,
    pub blocking: BlockingState,
    pub capture_enabled: bool,
    pub search_engine: SearchEngine,
    pub showing: Option<Showing>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct Showing {
    pub view: ViewKey,
    pub document: Option<DocumentKey>,
    pub page: Option<PageBadge>,
    pub opening: Option<PageId>,
    pub address: Option<String>,
    pub tree: Option<TreeBadge>,
    pub status: Status,
    pub next: Option<NextUp>,
    pub pinned: bool,
    pub can_close_branch: bool,
    pub pages: u32,
    pub bookmarked: bool,
    pub forward: Option<PageBadge>,
    pub desktop: bool,
    pub site_blocking: Option<bool>,
    pub has_saved_text: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum Status {
    Ready,
    Loading { url: String },
    Failed { failure: Failure },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct PageBadge {
    pub kind: TabKind,
    pub id: PageId,
    pub name: String,
    pub url: String,
    pub site: String,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct TreeBadge {
    pub id: TreeId,
    pub name: String,
    pub site: String,
    pub kind: TabKind,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct NextUp {
    pub page: PageBadge,
    pub waiting: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum Decision {
    Proceed,
    Outside,
    Refuse,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum PopupOpener {
    Script,
    Link { href: Option<String> },
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum PopupFirst {
    NotYet,
    TimedOut,
    Address { url: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum PopupPlan {
    Child,
    Overlay,
    Outside,
    Wait,
    Refuse,
}

fn input_error(what: &str, value: &str) -> BrowserError {
    BrowserError::Input(format!("Not a valid {what}: {value:?}"))
}

impl PageId {
    fn parse(self) -> Result<canopy::browser::VisitId, BrowserError> {
        self.ulid
            .parse()
            .map_err(|_| input_error("page id", &self.ulid))
    }
}

impl TreeId {
    fn parse(self) -> Result<canopy::browser::TreeId, BrowserError> {
        self.root_ulid
            .parse()
            .map_err(|_| input_error("tree id", &self.root_ulid))
    }
}

impl DocumentKey {
    fn parse(self) -> Result<views::DocumentKey, BrowserError> {
        let Self {
            view,
            page,
            generation,
        } = self;
        Ok(views::DocumentKey {
            view: view.into(),
            page: page.parse()?,
            generation,
        })
    }
}

impl EngineHistory {
    /// `Some(None)` for the empty list, `None` for a list that cannot be read.
    fn parse(self) -> Option<Option<views::EngineHistory>> {
        let Self { entries, index } = self;
        if entries.is_empty() && index == -1 {
            return Some(None);
        }
        let entries = entries
            .iter()
            .map(|entry| Url::parse(entry).ok())
            .collect::<Option<Vec<_>>>()?;
        views::EngineHistory::new(entries, usize::try_from(index).ok()?).map(Some)
    }
}

impl BrowserInput {
    fn parse(self) -> Result<Option<views::Input>, BrowserError> {
        let web = |url: &str| Url::parse(url).ok();
        Ok(Some(match self {
            Self::Workspace { action } => views::Input::Workspace(action.parse()?),
            Self::Pane { action } => views::Input::Pane(action.parse()?),
            Self::Resume => views::Input::Resume,
            Self::DetachHost => views::Input::DetachHost,
            Self::LiveLimit { limit } => views::Input::LiveLimit(limit as usize),
            Self::Address { text, scope } => views::Input::Address {
                text,
                scope: scope.parse()?,
            },
            Self::Pick { pick } => views::Input::Pick(pick.parse()?),
            Self::RemoveBookmark { id } => views::Input::RemoveBookmark(id.parse()?),
            Self::Bookmark { action } => views::Input::Bookmark(action.parse()?),
            Self::KeepSuggestion { keep } => views::Input::KeepSuggestion(keep.parse()?),
            Self::DeclineSuggestion { key } => views::Input::DeclineSuggestion(key.parse()?),
            Self::Incoming { url } => {
                let url = canopy::address::web_url(&url)
                    .map_err(|error| BrowserError::Input(error.to_string()))?;
                views::Input::Incoming(url)
            }
            Self::Retry { view, url } => {
                let Some(url) = web(&url) else {
                    return Ok(None);
                };
                views::Input::Retry {
                    view: view.into(),
                    url,
                }
            }
            Self::CloseBranch { expected } => views::Input::CloseBranch {
                expected: expected.parse()?,
            },
            Self::Next { expected } => views::Input::Next {
                expected: expected.parse()?,
            },
            Self::OpenSitePin {
                token,
                tree,
                address,
                saved,
            } => views::Input::OpenSitePin {
                token,
                tree: tree.parse()?,
                address: canopy::address::web_url(&address)
                    .map_err(|error| BrowserError::Input(error.to_string()))?,
                saved,
            },
            Self::OpenPage { page } => views::Input::OpenPage(page.parse()?),
            Self::SelectTab { page } => views::Input::SelectTab(page.parse()?),
            Self::CloseTab { page } => views::Input::CloseTab(page.parse()?),
            Self::OpenTree { tree, page } => views::Input::OpenTree {
                tree: tree.parse()?,
                page: page.map(PageId::parse).transpose()?,
            },
            Self::ContinueTree { tree } => views::Input::ContinueTree(tree.parse()?),
            Self::PageAct { page, act } => views::Input::PageAct {
                page: page.parse()?,
                act: act.into(),
            },
            Self::TreeAct { tree, act } => views::Input::TreeAct {
                tree: tree.parse()?,
                act: act.into(),
            },
            Self::Undo { token } => views::Input::Undo(token.into()),
            Self::ForgetUndo { token } => views::Input::ForgetUndo(token.into()),
            Self::ShowActions { subject } => views::Input::ShowActions(subject.parse()?),
            Self::LocalZone { zone } => views::Input::LocalZone(zone.parse()?),
            Self::Back { view, history } => {
                let Some(history) = history.parse() else {
                    return Ok(None);
                };
                views::Input::Back {
                    view: view.into(),
                    history,
                }
            }
            Self::OfferLink { from, url, text } => {
                let from = from.parse()?;
                let Some(url) = web(&url) else {
                    return Ok(None);
                };
                views::Input::OfferLink { from, url, text }
            }
            Self::OfferImage { from, src } => {
                let from = from.parse()?;
                let Some(src) = web(&src) else {
                    return Ok(None);
                };
                views::Input::OfferImage { from, src }
            }
            Self::ChooseLink { offer, choice } => views::Input::ChooseLink {
                offer,
                choice: choice.into(),
            },
            Self::Saved { page, file } => {
                let page = page.parse()?;
                let path = file.path.trim();
                if path.is_empty() || path.contains('\0') {
                    return Err(input_error("saved file path", &file.path));
                }
                views::Input::Saved {
                    page,
                    file: views::SavedFile {
                        path: PathBuf::from(path),
                        size: file.size,
                        source: file.source.and_then(|s| Url::parse(&s).ok()),
                    },
                }
            }
            Self::RemoveDownload { id } => {
                if id <= 0 {
                    return Err(input_error("download id", &id.to_string()));
                }
                views::Input::RemoveDownload(id)
            }
            Self::Observe {
                view,
                at_ms,
                observation,
            } => {
                let Some(observation) = observation.parse() else {
                    return Ok(None);
                };
                views::Input::Observe {
                    view: view.into(),
                    at_ms,
                    observation,
                }
            }
            Self::Issued {
                view,
                issue,
                accepted,
            } => views::Input::Issued {
                view: view.into(),
                issue,
                accepted,
            },
            Self::PageAsked { from, url } => {
                let from = from.parse()?;
                let Some(url) = web(&url) else {
                    return Ok(None);
                };
                views::Input::PageAsked { from, url }
            }
            Self::ViewLost { view } => views::Input::ViewLost(view.into()),
            Self::ViewAct { view, act } => views::Input::ViewAct {
                view: view.into(),
                act: act.parse()?,
            },
            Self::Theme { mode } => views::Input::Theme(mode.into()),
            Self::SetBlocking { on } => views::Input::SetBlocking(on),
            Self::SetSiteBlocking { document, on } => views::Input::SetSiteBlocking {
                document: document.parse()?,
                on,
            },
            Self::BlockingUpdated => views::Input::BlockingUpdated,
            Self::SetCaptureEnabled { enabled } => views::Input::SetCaptureEnabled(enabled),
            Self::SetSearchEngine { engine } => views::Input::SetSearchEngine(engine.parse()?),
            Self::Captured { ticket, raw_json } => {
                let Some(ticket) = ticket.parse()? else {
                    return Ok(None);
                };
                views::Input::Captured { ticket, raw_json }
            }
            Self::RememberSelection { document, raw_json } => views::Input::RememberSelection {
                document: document.parse()?,
                raw_json,
            },
            Self::OpenSavedLive { capture } => views::Input::OpenSavedLive(capture.parse()?),
        }))
    }
}

impl ViewAct {
    fn parse(self) -> Result<views::ViewAct, BrowserError> {
        Ok(match self {
            Self::Reload => views::ViewAct::Reload,
            Self::Stop => views::ViewAct::Stop,
            Self::Forward { to } => views::ViewAct::Forward { to: to.parse()? },
            Self::SetBookmark { on } => views::ViewAct::SetBookmark { on },
            Self::DesktopSite { on } => views::ViewAct::DesktopSite { on },
        })
    }
}

impl EngineFailure {
    fn into_reason(self) -> views::FailureReason {
        match self {
            Self::Request { code, description } => parse_request_error(code, &description),
            Self::Certificate { primary_error } => parse_certificate_error(primary_error),
            Self::Unknown => views::FailureReason::Unknown,
        }
    }
}

fn parse_request_error(code: i32, description: &str) -> views::FailureReason {
    let trimmed = description.trim();
    if trimmed.contains("ERR_INTERNET_DISCONNECTED") {
        return views::FailureReason::Offline;
    }
    if trimmed.contains("ERR_NAME_NOT_RESOLVED") {
        return views::FailureReason::HostNotFound;
    }
    if trimmed.contains("ERR_CONNECTION_TIMED_OUT") || trimmed.contains("ERR_TIMED_OUT") {
        return views::FailureReason::TimedOut;
    }
    if trimmed.contains("ERR_CONNECTION_REFUSED")
        || trimmed.contains("ERR_CONNECTION_RESET")
        || trimmed.contains("ERR_ADDRESS_UNREACHABLE")
    {
        return views::FailureReason::CannotConnect;
    }
    if trimmed.contains("ERR_TOO_MANY_REDIRECTS") {
        return views::FailureReason::TooManyRedirects;
    }
    match code {
        -2 => views::FailureReason::HostNotFound,
        -6 => views::FailureReason::CannotConnect,
        -8 => views::FailureReason::TimedOut,
        -9 => views::FailureReason::TooManyRedirects,
        -16 => views::FailureReason::Unsafe,
        _ if !trimmed.is_empty() => views::FailureReason::Other(trimmed.to_owned()),
        _ => views::FailureReason::Unknown,
    }
}

fn parse_certificate_error(primary_error: i32) -> views::FailureReason {
    let problem = match primary_error {
        0 => views::CertificateProblem::NotYetValid,
        1 => views::CertificateProblem::Expired,
        2 => views::CertificateProblem::WrongHost,
        3 => views::CertificateProblem::Untrusted,
        4 | 5 => views::CertificateProblem::Invalid,
        _ => views::CertificateProblem::Invalid,
    };
    views::FailureReason::Certificate(problem)
}

impl Observation {
    fn parse(self) -> Option<views::Observation> {
        let web = |url: String| Url::parse(&url).ok();
        Some(match self {
            Self::Press => views::Observation::Press,
            Self::Requested { url, redirect } => views::Observation::Requested {
                url: web(url)?,
                redirect,
            },
            Self::FormPost => views::Observation::FormPost,
            Self::Started { url } => views::Observation::Started { url: web(url)? },
            Self::HistoryChanged { url, history } => {
                let url = web(url)?;
                let history = history
                    .parse()
                    .flatten()
                    .filter(|history| *history.current() == url)?;
                views::Observation::HistoryChanged { url, history }
            }
            Self::Title { url, title } => views::Observation::Title {
                url: web(url)?,
                title,
            },
            Self::Finished { url } => views::Observation::Finished { url: web(url)? },
            Self::Failed { url, failure } => views::Observation::Failed {
                url: web(url)?,
                reason: failure.into_reason(),
            },
            Self::Scrolled { url, y } => views::Observation::Scrolled { url: web(url)?, y },
            Self::Listening => views::Observation::Listening,
            Self::NavigationStarted { event } => views::Observation::NavigationStarted {
                navigation: event.navigation,
                flags: event.flags(),
                url: web(event.url)?,
            },
            Self::NavigationRedirected { event } => views::Observation::NavigationRedirected {
                navigation: event.navigation,
                url: web(event.url)?,
            },
            Self::NavigationCompleted { event, history } => {
                views::Observation::NavigationCompleted {
                    navigation: event.navigation,
                    flags: event.flags(),
                    end: match (event.committed, event.error_page) {
                        (true, false) => views::NavigationEnd::Committed { page: event.page },
                        (true, true) => {
                            let reason =
                                match (event.error_code, event.error_description.as_deref()) {
                                    (Some(code), description) => {
                                        Some(parse_request_error(code, description.unwrap_or("")))
                                    }
                                    (None, Some(description)) if !description.trim().is_empty() => {
                                        Some(parse_request_error(0, description))
                                    }
                                    (None, _) => None,
                                };
                            views::NavigationEnd::ErrorPage {
                                page: event.page,
                                reason,
                            }
                        }
                        (false, _) => views::NavigationEnd::NotCommitted,
                    },
                    url: web(event.url)?,
                    history: history.parse().flatten(),
                }
            }
        })
    }
}

impl NavigationEvent {
    fn flags(&self) -> views::NavigationFlags {
        views::NavigationFlags {
            same_document: self.same_document,
            reload: self.reload,
            history: self.history,
            initiated_by_page: self.initiated_by_page,
        }
    }
}

impl From<ViewKey> for views::ViewKey {
    fn from(ViewKey { value }: ViewKey) -> Self {
        Self(value)
    }
}

impl From<views::ViewKey> for ViewKey {
    fn from(views::ViewKey(value): views::ViewKey) -> Self {
        Self { value }
    }
}

impl From<views::DocumentKey> for DocumentKey {
    fn from(
        views::DocumentKey {
            view,
            page,
            generation,
        }: views::DocumentKey,
    ) -> Self {
        Self {
            view: view.into(),
            page: page.into(),
            generation,
        }
    }
}

impl From<canopy::browser::VisitId> for PageId {
    fn from(id: canopy::browser::VisitId) -> Self {
        Self {
            ulid: id.to_string(),
        }
    }
}

impl From<canopy::browser::TreeId> for TreeId {
    fn from(id: canopy::browser::TreeId) -> Self {
        Self {
            root_ulid: id.root().to_string(),
        }
    }
}

impl AddressScope {
    fn parse(self) -> Result<views::AddressScope, BrowserError> {
        Ok(match self {
            Self::ThisTree => views::AddressScope::ThisTree,
            Self::NewTree => views::AddressScope::NewTree,
            Self::Branch { tree, parent } => views::AddressScope::Branch {
                tree: tree.parse()?,
                parent: parent.map(PageId::parse).transpose()?,
            },
            Self::InSession { session } => views::AddressScope::InSession(session_id(session)?),
            Self::NewSession { title } => views::AddressScope::NewSession(title),
        })
    }
}

impl From<views::AddressScope> for AddressScope {
    fn from(scope: views::AddressScope) -> Self {
        match scope {
            views::AddressScope::ThisTree => Self::ThisTree,
            views::AddressScope::NewTree => Self::NewTree,
            views::AddressScope::Branch { tree, parent } => Self::Branch {
                tree: tree.into(),
                parent: parent.map(Into::into),
            },
            views::AddressScope::InSession(session) => Self::InSession {
                session: session.to_string(),
            },
            views::AddressScope::NewSession(title) => Self::NewSession { title },
        }
    }
}

impl From<ThemeMode> for views::ThemeMode {
    fn from(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::System => Self::System,
            ThemeMode::Light => Self::Light,
            ThemeMode::Dark => Self::Dark,
        }
    }
}

impl From<views::ThemeMode> for ThemeMode {
    fn from(mode: views::ThemeMode) -> Self {
        match mode {
            views::ThemeMode::System => Self::System,
            views::ThemeMode::Light => Self::Light,
            views::ThemeMode::Dark => Self::Dark,
        }
    }
}

impl From<views::CertificateProblem> for CertificateProblem {
    fn from(problem: views::CertificateProblem) -> Self {
        match problem {
            views::CertificateProblem::Untrusted => Self::Untrusted,
            views::CertificateProblem::Expired => Self::Expired,
            views::CertificateProblem::NotYetValid => Self::NotYetValid,
            views::CertificateProblem::WrongHost => Self::WrongHost,
            views::CertificateProblem::Invalid => Self::Invalid,
        }
    }
}

impl From<views::FailureReason> for FailureReason {
    fn from(reason: views::FailureReason) -> Self {
        match reason {
            views::FailureReason::Offline => Self::Offline,
            views::FailureReason::HostNotFound => Self::HostNotFound,
            views::FailureReason::CannotConnect => Self::CannotConnect,
            views::FailureReason::TimedOut => Self::TimedOut,
            views::FailureReason::TooManyRedirects => Self::TooManyRedirects,
            views::FailureReason::Unsafe => Self::Unsafe,
            views::FailureReason::Certificate(problem) => Self::Certificate {
                problem: problem.into(),
            },
            views::FailureReason::Other(description) => Self::Other { description },
            views::FailureReason::Unknown => Self::Unknown,
        }
    }
}

impl From<views::Failure> for Failure {
    fn from(views::Failure { url, reason }: views::Failure) -> Self {
        Self {
            url: url.into(),
            reason: reason.into(),
        }
    }
}

impl From<LinkChoice> for views::LinkChoice {
    fn from(choice: LinkChoice) -> Self {
        match choice {
            LinkChoice::Later => Self::Later,
            LinkChoice::Open => Self::Open,
            LinkChoice::NewTree => Self::NewTree,
        }
    }
}

impl From<views::EngineHistory> for EngineHistory {
    fn from(history: views::EngineHistory) -> Self {
        Self {
            entries: history.entries().iter().map(Url::to_string).collect(),
            index: engine_index(history.index()),
        }
    }
}

fn engine_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

impl From<views::Update> for Update {
    fn from(
        views::Update {
            engine,
            chrome,
            frame,
            site_link,
        }: views::Update,
    ) -> Self {
        Self {
            engine: engine.into_iter().map(Into::into).collect(),
            chrome: chrome.into_iter().map(Into::into).collect(),
            frame: frame.map(Into::into),
            site_link: site_link.map(|link| SiteLink {
                token: link.token,
                tree: link.tree.into(),
            }),
        }
    }
}

impl From<views::EngineEffect> for EngineEffect {
    fn from(effect: views::EngineEffect) -> Self {
        match effect {
            views::EngineEffect::Mount(view) => Self::Mount { view: view.into() },
            views::EngineEffect::Retire(view) => Self::Retire { view: view.into() },
            views::EngineEffect::Issue {
                view,
                id,
                operation,
            } => Self::Issue {
                view: view.into(),
                id,
                operation: operation.into(),
            },
            views::EngineEffect::Show(view) => Self::Show { view: view.into() },
            views::EngineEffect::ScrollTo { view, y } => Self::ScrollTo {
                view: view.into(),
                y,
            },
            views::EngineEffect::ForgetPages(pages) => Self::ForgetPages {
                pages: pages.into_iter().map(Into::into).collect(),
            },
            views::EngineEffect::Stop(view) => Self::Stop { view: view.into() },
            views::EngineEffect::Configure { view, desktop } => Self::Configure {
                view: view.into(),
                desktop,
            },
            views::EngineEffect::Capture { ticket, kind } => Self::Capture {
                ticket: ticket.into(),
                kind: kind.into(),
            },
        }
    }
}

impl From<views::Operation> for Operation {
    fn from(operation: views::Operation) -> Self {
        match operation {
            views::Operation::LoadUrl(url) => Self::LoadUrl { url: url.into() },
            views::Operation::Traverse { expected, index } => Self::Traverse {
                expected: expected.into(),
                index: engine_index(index),
            },
            views::Operation::Reload { expected } => Self::Reload {
                expected: expected.into(),
            },
        }
    }
}

impl From<views::ChromeEffect> for ChromeEffect {
    fn from(effect: views::ChromeEffect) -> Self {
        match effect {
            views::ChromeEffect::LinkSheet(views::LinkOffer { id, url, text }) => Self::LinkSheet {
                offer: LinkOffer {
                    id,
                    url: url.into(),
                    text,
                },
            },
            views::ChromeEffect::ImageSheet(views::ImageOffer { id, page, url }) => {
                Self::ImageSheet {
                    offer: ImageOffer {
                        id,
                        page: page.into(),
                        url: url.into(),
                    },
                }
            }
            views::ChromeEffect::Undoable(undo) => Self::Undoable { undo: undo.into() },
            views::ChromeEffect::Actions(sheet) => Self::Actions {
                sheet: sheet.into(),
            },
            views::ChromeEffect::Reading(page) => Self::Reading { page: page.into() },
            views::ChromeEffect::EnterPage => Self::EnterPage,
            views::ChromeEffect::LaterRefused => Self::LaterRefused,
            views::ChromeEffect::AtTreeStart => Self::AtTreeStart,
            views::ChromeEffect::SavedText { page, capture } => Self::SavedText {
                page: page.into(),
                capture: capture.map(Into::into),
            },
            views::ChromeEffect::Notice(message) => Self::Notice { message },
        }
    }
}

impl From<views::Frame> for Frame {
    fn from(
        views::Frame {
            revision,
            open_trees,
            open_tabs,
            theme,
            blocking,
            capture_enabled,
            search_engine,
            showing,
        }: views::Frame,
    ) -> Self {
        Self {
            revision,
            open_trees: u32::try_from(open_trees).unwrap_or(u32::MAX),
            open_tabs: u32::try_from(open_tabs).unwrap_or(u32::MAX),
            theme: theme.into(),
            blocking: blocking.into(),
            capture_enabled,
            search_engine: search_engine.into(),
            showing: showing.map(Into::into),
        }
    }
}

impl From<views::Showing> for Showing {
    fn from(
        views::Showing {
            view,
            document,
            page,
            opening,
            address,
            tree,
            status,
            next,
            pinned,
            can_close_branch,
            pages,
            bookmarked,
            forward,
            desktop,
            site_blocking,
            has_saved_text,
        }: views::Showing,
    ) -> Self {
        Self {
            view: view.into(),
            document: document.map(Into::into),
            page: page.map(Into::into),
            opening: opening.map(Into::into),
            address: address.map(Into::into),
            tree: tree.map(Into::into),
            status: status.into(),
            next: next.map(Into::into),
            pinned,
            can_close_branch,
            pages: u32::try_from(pages).unwrap_or(u32::MAX),
            bookmarked,
            forward: forward.map(Into::into),
            desktop,
            site_blocking,
            has_saved_text,
        }
    }
}

impl From<views::Status> for Status {
    fn from(status: views::Status) -> Self {
        match status {
            views::Status::Ready => Self::Ready,
            views::Status::Loading(url) => Self::Loading { url: url.into() },
            views::Status::Failed(failure) => Self::Failed {
                failure: failure.into(),
            },
        }
    }
}

impl From<views::PageBadge> for PageBadge {
    fn from(
        views::PageBadge {
            id,
            name,
            url,
            site,
        }: views::PageBadge,
    ) -> Self {
        let kind = TabKind::from(canopy::browser::tab_kind(&url));
        Self {
            kind,
            id: id.into(),
            name,
            url: if kind == TabKind::Web {
                url.into()
            } else {
                String::new()
            },
            site,
        }
    }
}

impl From<views::TreeBadge> for TreeBadge {
    fn from(
        views::TreeBadge {
            id,
            name,
            site,
            kind,
        }: views::TreeBadge,
    ) -> Self {
        Self {
            id: id.into(),
            name,
            site,
            kind: kind.into(),
        }
    }
}

impl From<views::NextUp> for NextUp {
    fn from(views::NextUp { page, waiting }: views::NextUp) -> Self {
        Self {
            page: page.into(),
            waiting: u32::try_from(waiting).unwrap_or(u32::MAX),
        }
    }
}

impl From<views::DownloadEntry> for DownloadEntry {
    fn from(
        views::DownloadEntry {
            id,
            visit,
            filename,
            path,
            size,
            source,
            saved_at,
            file_exists,
        }: views::DownloadEntry,
    ) -> Self {
        Self {
            id,
            visit: visit.into(),
            filename,
            path: path.to_string_lossy().into_owned(),
            size,
            source_url: source.map(|url| url.to_string()),
            saved_at,
            file_exists,
        }
    }
}

impl From<views::Decision> for Decision {
    fn from(decision: views::Decision) -> Self {
        match decision {
            views::Decision::Proceed => Self::Proceed,
            views::Decision::Outside => Self::Outside,
            views::Decision::Refuse => Self::Refuse,
        }
    }
}

impl From<PopupOpener> for views::PopupOpener {
    fn from(opener: PopupOpener) -> Self {
        match opener {
            PopupOpener::Script => Self::Script,
            PopupOpener::Link { href } => Self::Link { href },
        }
    }
}

impl From<PopupFirst> for views::PopupFirst {
    fn from(first: PopupFirst) -> Self {
        match first {
            PopupFirst::NotYet => Self::NotYet,
            PopupFirst::TimedOut => Self::TimedOut,
            PopupFirst::Address { url } => Self::Address(url),
        }
    }
}

impl From<views::PopupPlan> for PopupPlan {
    fn from(plan: views::PopupPlan) -> Self {
        match plan {
            views::PopupPlan::Child => Self::Child,
            views::PopupPlan::Overlay => Self::Overlay,
            views::PopupPlan::Outside => Self::Outside,
            views::PopupPlan::Wait => Self::Wait,
            views::PopupPlan::Refuse => Self::Refuse,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_identity_uses_only_the_web_authority() {
        for (address, host) in [
            ("https://www.example.org/notes", "www.example.org"),
            (
                "https://user:pass@api.example.org:8443/[a]?q=%#bank.example",
                "api.example.org:8443",
            ),
            (
                "https://bücher.example/a b#https://bank.example",
                "xn--bcher-kva.example",
            ),
            ("https://[2001:db8::1]:8080/a|b#[]", "[2001:db8::1]:8080"),
            (r"https://actual.example\@bank.example", "actual.example"),
        ] {
            assert_eq!(
                site_identity(address.into()),
                Some(SiteIdentity {
                    host: host.into(),
                    https: true
                })
            );
        }
        assert_eq!(
            site_identity("http://example.org".into()),
            Some(SiteIdentity {
                host: "example.org".into(),
                https: false
            })
        );
        for invalid in [
            "https://",
            "https://[broken]/bank.example",
            "https://a:70000/#bank.example",
            "about:blank",
            "data:text/html,https://bank.example",
        ] {
            assert_eq!(site_identity(invalid.into()), None);
        }
    }

    fn observe(view: ViewKey, observation: Observation) -> BrowserInput {
        BrowserInput::Observe {
            view,
            at_ms: 1,
            observation,
        }
    }

    #[test]
    fn listener_events_cross_the_door_and_commit_the_page() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();
        let update = browser
            .send(BrowserInput::Address {
                text: "example.org".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, .. }, EngineEffect::Show { .. }] =
            &update.engine[..]
        else {
            panic!("mount, issue, show: {:?}", update.engine);
        };
        let (view, id) = (*view, *id);
        let example = "https://example.org/".to_owned();
        let event = NavigationEvent {
            navigation: 1,
            url: example.clone(),
            page: None,
            same_document: false,
            reload: false,
            history: false,
            back: false,
            forward: false,
            initiated_by_page: false,
            committed: false,
            error_page: false,
            status: 0,
            error_code: None,
            error_description: None,
        };
        let mut frame = None;
        for input in [
            observe(view, Observation::Listening),
            BrowserInput::Issued {
                view,
                issue: id,
                accepted: true,
            },
            observe(
                view,
                Observation::NavigationStarted {
                    event: event.clone(),
                },
            ),
            // A classic notice from a listening view changes nothing.
            observe(
                view,
                Observation::Started {
                    url: example.clone(),
                },
            ),
            observe(
                view,
                Observation::NavigationCompleted {
                    event: NavigationEvent {
                        page: Some(2),
                        committed: true,
                        status: 200,
                        ..event
                    },
                    history: EngineHistory {
                        entries: vec![example.clone()],
                        index: 0,
                    },
                },
            ),
        ] {
            frame = browser.send(input).unwrap().frame.or(frame);
        }
        let showing = frame.unwrap().showing.unwrap();
        assert_eq!(showing.page.unwrap().url, example);
        assert_eq!(showing.status, Status::Ready);
        assert!(showing.document.is_some());
    }

    #[test]
    fn a_typed_address_crosses_the_door_and_comes_back_as_a_page() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        let start = browser.send(BrowserInput::Resume).unwrap().frame.unwrap();
        assert_eq!(start.showing, None);
        let update = browser
            .send(BrowserInput::Address {
                text: "example.org".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, operation, .. }, EngineEffect::Show { .. }] =
            &update.engine[..]
        else {
            panic!("mount, issue, show: {:?}", update.engine);
        };
        let (view, id) = (*view, *id);
        let example = "https://example.org/".to_owned();
        assert_eq!(
            operation,
            &Operation::LoadUrl {
                url: example.clone()
            }
        );
        let history = EngineHistory {
            entries: vec![example.clone()],
            index: 0,
        };
        for input in [
            BrowserInput::Issued {
                view,
                issue: id,
                accepted: true,
            },
            observe(
                view,
                Observation::Started {
                    url: example.clone(),
                },
            ),
            observe(
                view,
                Observation::HistoryChanged {
                    url: example.clone(),
                    history,
                },
            ),
            observe(
                view,
                Observation::Title {
                    url: example.clone(),
                    title: "Example Domain".into(),
                },
            ),
        ] {
            browser.send(input).unwrap();
        }
        let back = browser
            .send(BrowserInput::Back {
                view,
                history: EngineHistory {
                    entries: vec![example.clone()],
                    index: 0,
                },
            })
            .unwrap();
        assert_eq!(back.chrome, [ChromeEffect::AtTreeStart]);

        let reopened = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        let update = reopened.send(BrowserInput::Resume).unwrap();
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, operation, .. }, EngineEffect::Show { .. }] =
            &update.engine[..]
        else {
            panic!("mount, issue, show: {:?}", update.engine);
        };
        assert_eq!(
            operation,
            &Operation::LoadUrl {
                url: example.clone()
            }
        );
        let (view, id) = (*view, *id);
        let mut frame = None;
        for input in [
            BrowserInput::Issued {
                view,
                issue: id,
                accepted: true,
            },
            observe(
                view,
                Observation::Started {
                    url: example.clone(),
                },
            ),
            observe(
                view,
                Observation::HistoryChanged {
                    url: example.clone(),
                    history: EngineHistory {
                        entries: vec![example.clone()],
                        index: 0,
                    },
                },
            ),
        ] {
            frame = reopened.send(input).unwrap().frame.or(frame);
        }
        let showing = frame.unwrap().showing.unwrap();
        let page = showing.page.unwrap();
        assert_eq!(
            (page.url, page.name),
            (example, "Example Domain".to_owned())
        );
        assert_eq!(showing.status, Status::Ready);
        assert_eq!(showing.tree.unwrap().id.root_ulid, page.id.ulid);
    }

    #[test]
    fn unreadable_ids_are_errors_and_unreadable_notices_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();
        let open = browser.send(BrowserInput::OpenPage {
            page: PageId {
                ulid: "not-an-id".into(),
            },
        });
        assert!(matches!(open, Err(BrowserError::Input(_))));
        let started = browser.send(observe(
            ViewKey { value: 9 },
            Observation::Started {
                url: "not a url".into(),
            },
        ));
        assert_eq!(started.unwrap(), Update::default());
        assert_eq!(
            decide("mailto:someone@example.org".into(), true),
            Decision::Outside
        );
    }

    #[test]
    fn invalid_local_zone_returns_input_error() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        let invalid_zones = [
            LocalZone {
                before_seconds: 64_801,
                changes: Vec::new(),
            },
            LocalZone {
                before_seconds: -64_801,
                changes: Vec::new(),
            },
            LocalZone {
                before_seconds: 0,
                changes: vec![ZoneChange {
                    at_ms: 1_000,
                    offset_seconds: 64_801,
                }],
            },
            LocalZone {
                before_seconds: 0,
                changes: vec![
                    ZoneChange {
                        at_ms: 2_000,
                        offset_seconds: 3_600,
                    },
                    ZoneChange {
                        at_ms: 1_000,
                        offset_seconds: 7_200,
                    },
                ],
            },
            LocalZone {
                before_seconds: 0,
                changes: vec![
                    ZoneChange {
                        at_ms: 1_000,
                        offset_seconds: 3_600,
                    },
                    ZoneChange {
                        at_ms: 1_000,
                        offset_seconds: 7_200,
                    },
                ],
            },
        ];
        for zone in invalid_zones {
            let result = browser.send(BrowserInput::LocalZone { zone });
            assert!(matches!(result, Err(BrowserError::Input(_))));
        }
    }

    #[test]
    fn lifecycle_library_and_queue_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();
        browser
            .send(BrowserInput::LocalZone {
                zone: LocalZone {
                    before_seconds: 3_600,
                    changes: vec![ZoneChange {
                        at_ms: 1_774_746_000_000,
                        offset_seconds: 7_200,
                    }],
                },
            })
            .unwrap();

        let opened = browser
            .send(BrowserInput::Address {
                text: "example.org".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, .. }, EngineEffect::Show { .. }] =
            &opened.engine[..]
        else {
            panic!("mount, issue, show: {:?}", opened.engine);
        };
        let (view, issue) = (*view, *id);
        let example = "https://example.org/".to_owned();
        let mut frame = None;
        for input in [
            BrowserInput::Issued {
                view,
                issue,
                accepted: true,
            },
            observe(
                view,
                Observation::Started {
                    url: example.clone(),
                },
            ),
            observe(
                view,
                Observation::HistoryChanged {
                    url: example.clone(),
                    history: EngineHistory {
                        entries: vec![example.clone()],
                        index: 0,
                    },
                },
            ),
            observe(
                view,
                Observation::Title {
                    url: example.clone(),
                    title: "Example".into(),
                },
            ),
        ] {
            frame = browser.send(input).unwrap().frame.or(frame);
        }
        let showing = frame.unwrap().showing.unwrap();
        let document = showing.document.unwrap();
        let page = showing.page.unwrap().id;
        let tree = showing.tree.unwrap().id;

        let offered = browser
            .send(BrowserInput::OfferLink {
                from: document,
                url: "https://example.org/later".into(),
                text: "Read later".into(),
            })
            .unwrap();
        let [ChromeEffect::LinkSheet { offer }] = &offered.chrome[..] else {
            panic!("expected link sheet: {:?}", offered.chrome);
        };
        let queued = browser
            .send(BrowserInput::ChooseLink {
                offer: offer.id,
                choice: LinkChoice::Later,
            })
            .unwrap();
        assert!(matches!(
            queued.chrome.as_slice(),
            [ChromeEffect::Undoable { .. }]
        ));

        let queue = browser.queue().unwrap().expect("queue for shown tree");
        assert_eq!(queue.tree.id, tree);
        assert_eq!(queue.below, 1);
        assert_eq!(queue.rows.len(), 1);
        assert_eq!(queue.rows[0].page.url, "https://example.org/later");
        assert!(!queue.rows[0].kept);
        assert_eq!(queue.rows[0].quick, PageAct::Dismiss);
        assert_eq!(queued.frame.unwrap().open_tabs, 2);
        let tabs = browser.tabs("");
        let waiting = tabs[0].rows.iter().find(|row| row.waiting).unwrap();
        assert_eq!(waiting.page.id, queue.rows[0].page.id);

        let page_actions = browser
            .send(BrowserInput::ShowActions {
                subject: Subject::Page { page: page.clone() },
            })
            .unwrap();
        assert!(matches!(
            page_actions.chrome.as_slice(),
            [ChromeEffect::Actions {
                sheet: ActionSheet::Page { .. }
            }]
        ));

        let tree_actions = browser
            .send(BrowserInput::ShowActions {
                subject: Subject::Tree { tree: tree.clone() },
            })
            .unwrap();
        let [ChromeEffect::Actions {
            sheet: ActionSheet::Tree { choices, .. },
        }] = &tree_actions.chrome[..]
        else {
            panic!("expected tree action sheet: {:?}", tree_actions.chrome);
        };
        assert!(choices.iter().any(|choice| choice.act == TreeAct::Settle));

        let settled = browser
            .send(BrowserInput::TreeAct {
                tree: tree.clone(),
                act: TreeAct::Settle,
            })
            .unwrap();
        let [ChromeEffect::Undoable { undo }] = &settled.chrome[..] else {
            panic!("expected undoable settle: {:?}", settled.chrome);
        };
        assert!(browser.tabs("").is_empty());
        assert_eq!(browser.queue().unwrap(), None);

        let history = browser
            .library(LibraryQuery {
                place: LibraryPlace::History,
                text: String::new(),
                limit: 20,
            })
            .unwrap();
        assert_eq!(history.place, LibraryPlace::History);
        assert_eq!(
            (history.matched, history.total, history.more),
            (1, 1, false)
        );
        assert_eq!(history.sections.len(), 1);
        assert_eq!(history.sections[0].rows.len(), 1);
        assert_eq!(history.sections[0].rows[0].tree.id, tree);

        let undone = browser
            .send(BrowserInput::Undo { token: undo.token })
            .unwrap();
        assert!(undone
            .chrome
            .contains(&ChromeEffect::Reading { page: page.clone() }));
        assert_eq!(browser.tabs(""), tabs);

        let resettled = browser
            .send(BrowserInput::TreeAct {
                tree: tree.clone(),
                act: TreeAct::Settle,
            })
            .unwrap();
        let [ChromeEffect::Undoable { undo: forgotten }] = &resettled.chrome[..] else {
            panic!("expected undoable settle: {:?}", resettled.chrome);
        };
        browser
            .send(BrowserInput::ForgetUndo {
                token: forgotten.token,
            })
            .unwrap();
        let after_forget = browser
            .send(BrowserInput::Undo {
                token: forgotten.token,
            })
            .unwrap();
        assert_eq!(after_forget, Update::default());
        assert!(browser.tabs("").is_empty());

        let reopened = browser
            .send(BrowserInput::OpenTree {
                tree: tree.clone(),
                page: Some(page.clone()),
            })
            .unwrap();
        assert!(reopened
            .chrome
            .contains(&ChromeEffect::Reading { page: page.clone() }));
        assert_eq!(browser.tabs("").len(), 1);
    }

    #[test]
    fn android_error_codes_and_ssl_errors_map_to_failure_reasons() {
        assert_eq!(
            parse_request_error(-2, "net::ERR_INTERNET_DISCONNECTED"),
            views::FailureReason::Offline
        );
        assert_eq!(
            parse_request_error(-2, "net::ERR_NAME_NOT_RESOLVED"),
            views::FailureReason::HostNotFound
        );
        assert_eq!(
            parse_request_error(-2, ""),
            views::FailureReason::HostNotFound
        );
        assert_eq!(
            parse_request_error(-6, "net::ERR_CONNECTION_REFUSED"),
            views::FailureReason::CannotConnect
        );
        assert_eq!(
            parse_request_error(-6, ""),
            views::FailureReason::CannotConnect
        );
        assert_eq!(
            parse_request_error(-8, "net::ERR_TIMED_OUT"),
            views::FailureReason::TimedOut
        );
        assert_eq!(parse_request_error(-8, ""), views::FailureReason::TimedOut);
        assert_eq!(
            parse_request_error(-9, ""),
            views::FailureReason::TooManyRedirects
        );
        assert_eq!(parse_request_error(-16, ""), views::FailureReason::Unsafe);
        assert_eq!(
            parse_request_error(-1, "  net::ERR_BLOCKED_BY_CLIENT  "),
            views::FailureReason::Other("net::ERR_BLOCKED_BY_CLIENT".into())
        );
        assert_eq!(
            parse_request_error(-1, "   "),
            views::FailureReason::Unknown
        );

        assert_eq!(
            parse_certificate_error(0),
            views::FailureReason::Certificate(views::CertificateProblem::NotYetValid)
        );
        assert_eq!(
            parse_certificate_error(1),
            views::FailureReason::Certificate(views::CertificateProblem::Expired)
        );
        assert_eq!(
            parse_certificate_error(2),
            views::FailureReason::Certificate(views::CertificateProblem::WrongHost)
        );
        assert_eq!(
            parse_certificate_error(3),
            views::FailureReason::Certificate(views::CertificateProblem::Untrusted)
        );
        assert_eq!(
            parse_certificate_error(4),
            views::FailureReason::Certificate(views::CertificateProblem::Invalid)
        );
        assert_eq!(
            parse_certificate_error(5),
            views::FailureReason::Certificate(views::CertificateProblem::Invalid)
        );
        assert_eq!(
            parse_certificate_error(99),
            views::FailureReason::Certificate(views::CertificateProblem::Invalid)
        );
    }

    #[test]
    fn theme_view_actions_and_frame_fields_cross_the_door() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        let start = browser.send(BrowserInput::Resume).unwrap().frame.unwrap();
        assert_eq!(start.theme, ThemeMode::Dark);
        assert_eq!(start.showing, None);

        let light = browser
            .send(BrowserInput::Theme {
                mode: ThemeMode::Light,
            })
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(light.theme, ThemeMode::Light);

        let opened = browser
            .send(BrowserInput::Address {
                text: "example.org".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, .. }, EngineEffect::Show { .. }] =
            &opened.engine[..]
        else {
            panic!("mount, issue, show: {:?}", opened.engine);
        };
        let (view, issue) = (*view, *id);
        let example = "https://example.org/".to_owned();
        let mut frame = None;
        for input in [
            BrowserInput::Issued {
                view,
                issue,
                accepted: true,
            },
            observe(
                view,
                Observation::Started {
                    url: example.clone(),
                },
            ),
            observe(
                view,
                Observation::HistoryChanged {
                    url: example.clone(),
                    history: EngineHistory {
                        entries: vec![example.clone()],
                        index: 0,
                    },
                },
            ),
        ] {
            frame = browser.send(input).unwrap().frame.or(frame);
        }
        let showing = frame.unwrap().showing.unwrap();
        assert_eq!(showing.address.as_deref(), Some(example.as_str()));
        assert!(!showing.bookmarked);
        assert!(!showing.desktop);
        assert_eq!(showing.forward, None);

        let bookmarked = browser
            .send(BrowserInput::ViewAct {
                view,
                act: ViewAct::SetBookmark { on: true },
            })
            .unwrap()
            .frame
            .unwrap()
            .showing
            .unwrap();
        assert!(bookmarked.bookmarked);

        let desktop = browser
            .send(BrowserInput::ViewAct {
                view,
                act: ViewAct::DesktopSite { on: true },
            })
            .unwrap();
        assert_eq!(
            desktop.engine.len(),
            2,
            "configure then reload: {:?}",
            desktop.engine
        );
        assert_eq!(
            desktop.engine[0],
            EngineEffect::Configure {
                view,
                desktop: true
            }
        );
        assert!(matches!(
            &desktop.engine[1],
            EngineEffect::Issue {
                view: issued_view,
                operation: Operation::Reload { expected },
                ..
            } if *issued_view == view && expected == &example
        ));
        assert!(desktop.frame.unwrap().showing.unwrap().desktop);

        let bad_forward = browser.send(BrowserInput::ViewAct {
            view,
            act: ViewAct::Forward {
                to: PageId {
                    ulid: "not-a-ulid".into(),
                },
            },
        });
        assert!(matches!(bad_forward, Err(BrowserError::Input(_))));

        let reopened = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        let resumed = reopened.send(BrowserInput::Resume).unwrap().frame.unwrap();
        assert_eq!(resumed.theme, ThemeMode::Light);
    }

    #[test]
    fn incoming_links_and_page_asked_cross_the_door() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();

        for rejected in [
            "not a url",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "mailto:hello@example.org",
        ] {
            let err = browser.send(BrowserInput::Incoming {
                url: rejected.into(),
            });
            assert!(
                matches!(err, Err(BrowserError::Input(_))),
                "incoming must reject {rejected:?}: {err:?}"
            );
        }

        let external = "https://example.org/from-outside".to_owned();
        let incoming = browser
            .send(BrowserInput::Incoming {
                url: external.clone(),
            })
            .unwrap();
        assert_eq!(incoming.chrome, [ChromeEffect::EnterPage]);
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, operation, .. }, EngineEffect::Show { .. }] =
            &incoming.engine[..]
        else {
            panic!("expected mount, issue, show: {:?}", incoming.engine);
        };
        assert_eq!(
            operation,
            &Operation::LoadUrl {
                url: external.clone()
            }
        );
        let (view, issue) = (*view, *id);

        let mut frame = None;
        for input in [
            BrowserInput::Issued {
                view,
                issue,
                accepted: true,
            },
            observe(
                view,
                Observation::Started {
                    url: external.clone(),
                },
            ),
            observe(
                view,
                Observation::HistoryChanged {
                    url: external.clone(),
                    history: EngineHistory {
                        entries: vec![external.clone()],
                        index: 0,
                    },
                },
            ),
        ] {
            frame = browser.send(input).unwrap().frame.or(frame);
        }
        let doc = frame.unwrap().showing.unwrap().document.unwrap();

        let child_url = "https://example.org/child".to_owned();
        let asked = browser
            .send(BrowserInput::PageAsked {
                from: doc.clone(),
                url: child_url.clone(),
            })
            .unwrap();
        assert!(matches!(
            asked.engine.as_slice(),
            [EngineEffect::Issue {
                view: issued_view,
                operation: Operation::LoadUrl { url },
                ..
            }] if *issued_view == view && url == &child_url
        ));

        let invalid_url = browser
            .send(BrowserInput::PageAsked {
                from: doc,
                url: "not a url".into(),
            })
            .unwrap();
        assert_eq!(invalid_url, Update::default());
    }

    #[test]
    fn plan_popup_crosses_the_door() {
        assert_eq!(
            plan_popup(PopupOpener::Script, PopupFirst::NotYet),
            PopupPlan::Overlay
        );
        assert_eq!(
            plan_popup(
                PopupOpener::Link {
                    href: Some("https://example.org/a".into()),
                },
                PopupFirst::NotYet,
            ),
            PopupPlan::Wait
        );
        assert_eq!(
            plan_popup(
                PopupOpener::Link {
                    href: Some("https://example.org/a".into()),
                },
                PopupFirst::Address {
                    url: "https://example.org/a#top".into(),
                },
            ),
            PopupPlan::Child
        );
        assert_eq!(
            plan_popup(
                PopupOpener::Link {
                    href: Some("https://example.org/a".into()),
                },
                PopupFirst::Address {
                    url: "https://oauth.example.net/authorize".into(),
                },
            ),
            PopupPlan::Overlay
        );
        assert_eq!(
            plan_popup(
                PopupOpener::Link { href: None },
                PopupFirst::Address {
                    url: "mailto:hello@example.org".into(),
                },
            ),
            PopupPlan::Outside
        );
        assert_eq!(
            plan_popup(
                PopupOpener::Link { href: None },
                PopupFirst::Address {
                    url: "file:///etc/passwd".into(),
                },
            ),
            PopupPlan::Refuse
        );
    }

    #[test]
    fn saved_download_crosses_the_door_idempotently_and_rejects_bad_paths() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();

        let opened = browser
            .send(BrowserInput::Address {
                text: "example.org".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, .. }, EngineEffect::Show { .. }] =
            &opened.engine[..]
        else {
            panic!("mount, issue, show: {:?}", opened.engine);
        };
        let (view, issue) = (*view, *id);
        let example = "https://example.org/".to_owned();
        let mut frame = None;
        for input in [
            BrowserInput::Issued {
                view,
                issue,
                accepted: true,
            },
            observe(
                view,
                Observation::Started {
                    url: example.clone(),
                },
            ),
            observe(
                view,
                Observation::HistoryChanged {
                    url: example.clone(),
                    history: EngineHistory {
                        entries: vec![example.clone()],
                        index: 0,
                    },
                },
            ),
        ] {
            frame = browser.send(input).unwrap().frame.or(frame);
        }
        let page = frame.unwrap().showing.unwrap().page.unwrap().id;

        for bad_path in ["", "   ", "/tmp/bad\0file.pdf"] {
            let err = browser.send(BrowserInput::Saved {
                page: page.clone(),
                file: SavedFile {
                    path: bad_path.into(),
                    size: 12,
                    source: None,
                },
            });
            assert!(
                matches!(err, Err(BrowserError::Input(_))),
                "saved must reject path {bad_path:?}: {err:?}"
            );
        }

        let saved_file = SavedFile {
            path: "/storage/emulated/0/Download/report.pdf".into(),
            size: 4096,
            source: Some("https://example.org/report.pdf".into()),
        };
        browser
            .send(BrowserInput::Saved {
                page: page.clone(),
                file: saved_file.clone(),
            })
            .unwrap();
        browser
            .send(BrowserInput::Saved {
                page: page.clone(),
                file: saved_file,
            })
            .unwrap();

        let store = Browser::open(&dir.path().join("forest.sqlite3")).unwrap();
        let downloads = store.downloads().unwrap();
        assert_eq!(downloads.len(), 1, "duplicate Saved is idempotent");
        assert_eq!(downloads[0].visit.to_string(), page.ulid);
        assert_eq!(
            downloads[0].path,
            PathBuf::from("/storage/emulated/0/Download/report.pdf")
        );
        assert_eq!(downloads[0].size, 4096);
        assert_eq!(
            downloads[0].source.as_ref().map(Url::as_str),
            Some("https://example.org/report.pdf")
        );

        let present_path = dir.path().join("local-file.txt");
        std::fs::write(&present_path, b"content").unwrap();
        browser
            .send(BrowserInput::Saved {
                page: page.clone(),
                file: SavedFile {
                    path: present_path.to_string_lossy().into_owned(),
                    size: 7,
                    source: Some("https://example.org/local-file.txt".into()),
                },
            })
            .unwrap();

        let listed = browser.downloads().unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].filename, "local-file.txt");
        assert!(listed[0].file_exists);
        assert_eq!(listed[1].filename, "report.pdf");
        assert!(!listed[1].file_exists);

        assert!(matches!(
            browser.send(BrowserInput::RemoveDownload { id: 0 }),
            Err(BrowserError::Input(_))
        ));
        assert!(matches!(
            browser.send(BrowserInput::RemoveDownload { id: -5 }),
            Err(BrowserError::Input(_))
        ));

        browser
            .send(BrowserInput::RemoveDownload { id: listed[1].id })
            .unwrap();
        let after_remove = browser.downloads().unwrap();
        assert_eq!(after_remove.len(), 1);
        assert_eq!(after_remove[0].id, listed[0].id);
    }

    #[test]
    fn offer_image_emits_sheet_opens_child_and_ignores_later() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();

        let opened = browser
            .send(BrowserInput::Address {
                text: "example.org".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, .. }, EngineEffect::Show { .. }] =
            &opened.engine[..]
        else {
            panic!("mount, issue, show: {:?}", opened.engine);
        };
        let (view, issue) = (*view, *id);
        let example = "https://example.org/".to_owned();
        let mut frame = None;
        for input in [
            BrowserInput::Issued {
                view,
                issue,
                accepted: true,
            },
            observe(
                view,
                Observation::Started {
                    url: example.clone(),
                },
            ),
            observe(
                view,
                Observation::HistoryChanged {
                    url: example.clone(),
                    history: EngineHistory {
                        entries: vec![example.clone()],
                        index: 0,
                    },
                },
            ),
        ] {
            frame = browser.send(input).unwrap().frame.or(frame);
        }
        let showing = frame.unwrap().showing.unwrap();
        let doc = showing.document.unwrap();
        let page = showing.page.unwrap().id;
        let image_url = "https://example.org/photo.jpg".to_owned();

        let invalid = browser
            .send(BrowserInput::OfferImage {
                from: doc.clone(),
                src: "not a url".into(),
            })
            .unwrap();
        assert_eq!(invalid, Update::default());

        let offered = browser
            .send(BrowserInput::OfferImage {
                from: doc.clone(),
                src: image_url.clone(),
            })
            .unwrap();
        let [ChromeEffect::ImageSheet { offer }] = &offered.chrome[..] else {
            panic!("expected ImageSheet: {:?}", offered.chrome);
        };
        assert_eq!(offer.page, page);
        assert_eq!(offer.url, image_url);

        let later = browser
            .send(BrowserInput::ChooseLink {
                offer: offer.id,
                choice: LinkChoice::Later,
            })
            .unwrap();
        assert_eq!(later, Update::default(), "Later on image offer is a no-op");

        let offered_again = browser
            .send(BrowserInput::OfferImage {
                from: doc,
                src: image_url.clone(),
            })
            .unwrap();
        let [ChromeEffect::ImageSheet { offer }] = &offered_again.chrome[..] else {
            panic!("expected ImageSheet: {:?}", offered_again.chrome);
        };
        let open = browser
            .send(BrowserInput::ChooseLink {
                offer: offer.id,
                choice: LinkChoice::Open,
            })
            .unwrap();
        assert!(matches!(
            open.engine.as_slice(),
            [EngineEffect::Issue {
                view: issued_view,
                operation: Operation::LoadUrl { url },
                ..
            }] if *issued_view == view && url == &image_url
        ));
    }
}

#[cfg(test)]
mod review {
    use super::*;

    #[test]
    fn malformed_back_snapshot_is_not_an_empty_webview_history() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_str().unwrap().into()).unwrap();
        let address = "https://example.org/";
        let update = browser
            .send(BrowserInput::Address {
                text: address.into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, .. }, EngineEffect::Show { .. }] =
            update.engine.as_slice()
        else {
            panic!("expected a new view and load");
        };
        let valid = EngineHistory {
            entries: vec![address.into()],
            index: 0,
        };
        for input in [
            BrowserInput::Issued {
                view: *view,
                issue: *id,
                accepted: true,
            },
            BrowserInput::Observe {
                view: *view,
                at_ms: 1,
                observation: Observation::Started {
                    url: address.into(),
                },
            },
            BrowserInput::Observe {
                view: *view,
                at_ms: 2,
                observation: Observation::HistoryChanged {
                    url: address.into(),
                    history: valid.clone(),
                },
            },
        ] {
            browser.send(input).unwrap();
        }

        let malformed = browser
            .send(BrowserInput::Back {
                view: *view,
                history: EngineHistory {
                    index: i32::MAX,
                    ..valid
                },
            })
            .unwrap();
        assert_eq!(malformed, Update::default());
        let empty = browser
            .send(BrowserInput::Back {
                view: *view,
                history: EngineHistory {
                    entries: Vec::new(),
                    index: -1,
                },
            })
            .unwrap();
        assert_eq!(empty.chrome, [ChromeEffect::AtTreeStart]);
    }
}

#[cfg(test)]
mod review_round2 {
    use super::*;

    #[test]
    fn history_callback_must_match_the_active_snapshot_entry() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_str().unwrap().into()).unwrap();
        let a = "https://example.org/a";
        let b = "https://example.org/b";
        let address = browser
            .send(BrowserInput::Address {
                text: a.into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let [EngineEffect::Mount { view }, EngineEffect::Issue { id, .. }, EngineEffect::Show { .. }] =
            address.engine.as_slice()
        else {
            panic!("expected a new view and load");
        };
        browser
            .send(BrowserInput::Issued {
                view: *view,
                issue: *id,
                accepted: true,
            })
            .unwrap();
        browser
            .send(BrowserInput::Observe {
                view: *view,
                at_ms: u64::MAX - 1,
                observation: Observation::Started { url: a.into() },
            })
            .unwrap();

        let update = browser
            .send(BrowserInput::Observe {
                view: *view,
                at_ms: u64::MAX,
                observation: Observation::HistoryChanged {
                    url: a.into(),
                    history: EngineHistory {
                        entries: vec![a.into(), b.into()],
                        index: 1,
                    },
                },
            })
            .unwrap();

        assert!(
            update.frame.is_none(),
            "contradictory snapshot published {:?}",
            update.frame
        );
    }

    #[test]
    fn extreme_and_stale_back_inputs_do_not_mutate_the_browser() {
        let dir = tempfile::tempdir().unwrap();
        let browser = MobileBrowser::open(dir.path().to_str().unwrap().into()).unwrap();
        browser.send(BrowserInput::Resume).unwrap();
        for (entries, index) in [
            (vec![], i32::MIN),
            (vec!["https://example.org/".into()], i32::MAX),
            (vec!["https://[broken".into()], 0),
            (vec![], -1),
            (vec!["about:blank".into()], 0),
        ] {
            let update = browser
                .send(BrowserInput::Back {
                    view: ViewKey { value: u64::MAX },
                    history: EngineHistory { entries, index },
                })
                .unwrap();
            assert!(update.engine.is_empty() && update.chrome.is_empty() && update.frame.is_none());
        }
    }
}
