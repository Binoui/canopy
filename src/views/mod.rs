//! Web views a host app owns and the core drives.
//!
//! The Android app is the first host. Kotlin owns each `WebView`, forwards its callbacks
//! and the person's actions as [`Input`]s, and carries out the [`Update`] each one returns.
//! Every tree decision is made here, with the rules the desktop also uses
//! ([`policy::clicked_route`], [`policy::back_target`], [`policy::startup_choice`],
//! [`Waiting`], [`forest::resting_visit`], [`forest::site_icon`]), so the phone grows the
//! same trees.
//!
//! The pipeline rests on Android System WebView's callback order, measured on WebView 113
//! and 134:
//! - `onPageStarted` reports a cross-document commit at its final address. A load that then
//!   fails reports `onReceivedError` right after it, so a start alone is not a page.
//! - `doUpdateVisitedHistory` follows. It is the commit point of a started load, and the
//!   only signal of a same-document change.
//! - `shouldOverrideUrlLoading` never fires for `loadUrl` or a traversal; a redirect fires
//!   it with its redirect flag before the start.
//!
//! No callback names the navigation it belongs to, so each view keeps its attempts: the
//! loads and traversals it issued, and the navigations its page announced through
//! `shouldOverrideUrlLoading`. A start belongs to the attempt that reached its address, and
//! only the history notice at that exact address commits it. A start no attempt announced
//! is a reload, a traversal or a form post of the page. When a start could belong to more
//! than one attempt, or to none of those, the view writes nothing for that document.
//!
//! A view whose engine has AndroidX's navigation listener takes the listener path instead
//! (`listener`): each navigation arrives as one object, so its document is attributed
//! exactly. Both paths share the slots, the in-page rule and every store write.

mod continuation;
mod discovery;
mod library;
mod lifecycle;
mod listener;
mod maps;
mod memory;
mod outline;
mod pane;
mod sync;
mod tabs;
mod view;
mod workspace;

use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use url::Url;

#[cfg(feature = "content-blocking")]
use crate::{address::WebOrigin, blocking::BlockingPrefs};
use crate::{
    address::{self, web_url, Destination, SearchEngine, SearchEngineStore},
    browser::{
        policy::{self, BackFrom, BackTarget, StartupPage},
        tab_kind, Browser, ForestScope, LinkPlan, LoadTicket, Navigation, NavigationTarget,
        SessionId, Sound, SourceContext, Step as BrowserStep, TabKind, TreeId, Visibility, Visit,
        VisitId,
    },
    forest::{self, waiting::Waiting, ForestProjection, TreeSummary},
    naming,
};
use pane::Pane;
use tabs::{Arrival, Tabs};
use view::{Attempt, Committing, Kind, Owner, Path, Screen, Step, View};

pub use crate::address::{CustomSearchTemplate, SearchPreset};
pub use crate::browser::{
    Bookmark, BookmarkAction, BookmarkDraft, BookmarkError, BookmarkId, BookmarkSelection,
    BookmarkSlot, BookmarkUrl, CaptureKind, FolderName, ThemeMode,
};
pub use crate::days::Transitions;
pub use crate::suggest::SuggestionKey;
pub use continuation::{continuations, Continuation};
pub use discovery::{
    BookmarkRow, BookmarkSection, BookmarksList, Omnibox, OmniboxGroup, OmniboxIcon, OmniboxPick,
    OmniboxQuery, OmniboxRow, OmniboxSection, ShelfCard, Start, SuggestionCard, SuggestionKeep,
    SuggestionKind,
};
pub use library::{
    Library, LibraryPlace, LibraryQuery, LibraryRow, LibrarySection, Queue, QueueRow,
};
pub use lifecycle::{
    ActionSheet, PageAct, PageChoice, Subject, TreeAct, TreeChoice, Undo, UndoToken,
};
pub use maps::SessionMap;
pub use memory::{CaptureId, CaptureTicket, SavedCapture, SavedCaptureSummary, SavedTextView};
pub use outline::OutlinePage;
pub use pane::{PaneAction, PaneEntry, PaneSession};
#[cfg(feature = "sync")]
pub use sync::SyncPump;
pub use sync::{DeviceId, DeviceKind, ElsewhereGroup, ElsewhereTree};
pub use tabs::{TabGroup, TabRow};
pub use workspace::WorkspaceAction;

const LIVE_LIMIT: usize = 2;

/// A web view the host owns. Keys are never reused, so a callback from a destroyed view
/// never reaches its successor.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ViewKey(pub u64);

/// A page as one view shows it. A long-press or a popup names the page it came from, so
/// an answer that arrives after the view moved on applies to that page or to nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DocumentKey {
    pub view: ViewKey,
    pub page: VisitId,
    /// Which document of the view shows the page. It moves when the engine starts another
    /// document, even for the same page, and stays through address changes inside one.
    pub generation: u64,
}

/// A web view's back-forward list, oldest first, as `copyBackForwardList` reports it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EngineHistory {
    entries: Vec<Url>,
    index: usize,
}

impl EngineHistory {
    /// `None` unless `index` names one of `entries`.
    pub fn new(entries: Vec<Url>, index: usize) -> Option<Self> {
        (index < entries.len()).then_some(Self { entries, index })
    }

    pub fn entries(&self) -> &[Url] {
        &self.entries
    }

    pub fn index(&self) -> usize {
        self.index
    }

    /// The entry the view shows.
    pub fn current(&self) -> &Url {
        &self.entries[self.index]
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AddressScope {
    /// A child of the page on screen. With no page on screen, a new tree.
    ThisTree,
    /// Start a separate path unless a page or tab was explicitly chosen.
    Branch {
        tree: TreeId,
        parent: Option<VisitId>,
    },
    NewTree,
    /// A new tree in a session.
    InSession(SessionId),
    /// A new tree in a session of its own. An empty title picks one.
    NewSession(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkChoice {
    /// Queue the link under the page that offered it, without leaving that page.
    Later,
    /// Follow the link as a child of the page that offered it.
    Open,
    NewTree,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewAct {
    Reload,
    Stop,
    Forward { to: VisitId },
    SetBookmark { on: bool },
    DesktopSite { on: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CertificateProblem {
    Untrusted,
    Expired,
    NotYetValid,
    WrongHost,
    Invalid,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FailureReason {
    Offline,
    HostNotFound,
    CannotConnect,
    TimedOut,
    TooManyRedirects,
    Unsafe,
    Certificate(CertificateProblem),
    Other(String),
    Unknown,
}

impl FailureReason {
    pub(super) fn leaves_page(&self) -> bool {
        matches!(self, Self::Certificate(_))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Failure {
    pub url: Url,
    pub reason: FailureReason,
}

/// One thing that happened: an action of the person, or a callback of one web view.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Input {
    Workspace(WorkspaceAction),
    Pane(PaneAction),
    /// The host is ready to show pages: at launch, and after it attached again.
    Resume,
    /// The host destroyed every web view. Nothing is shown until [`Input::Resume`].
    DetachHost,
    /// How many web views may stay alive, from the host's memory signals. At least 1.
    LiveLimit(usize),
    /// Typed text in the address bar: an address, or words to search for.
    Address {
        text: String,
        scope: AddressScope,
    },
    /// Runs a row picked from the omnibox, Start screen, or Bookmarks sheet.
    Pick(OmniboxPick),
    RemoveBookmark(BookmarkId),
    Bookmark(BookmarkAction),
    KeepSuggestion(SuggestionKeep),
    DeclineSuggestion(SuggestionKey),
    /// An external http(s) link opened from another app.
    Incoming(Url),
    Retry {
        view: ViewKey,
        url: Url,
    },
    /// The bar's Next, naming the waiting page the bar showed.
    Next {
        expected: VisitId,
    },
    CloseBranch {
        expected: VisitId,
    },
    OpenPage(VisitId),
    SelectTab(VisitId),
    CloseTab(VisitId),
    /// Opens an open tab or reopens a tree from Shelf, History or Elsewhere; prefers `page` when drawn in it.
    OpenTree {
        tree: TreeId,
        page: Option<VisitId>,
    },
    /// Claims a tree from another device (or reopens it) via `Move::Continue` and opens its newest arrival.
    ContinueTree(TreeId),
    PageAct {
        page: VisitId,
        act: PageAct,
    },
    TreeAct {
        tree: TreeId,
        act: TreeAct,
    },
    Undo(UndoToken),
    ForgetUndo(UndoToken),
    ShowActions(Subject),
    LocalZone(Transitions),
    /// System Back on the page `view` showed, with its list as the engine reported it then.
    /// `None` when the list is empty. Nothing happens once another view is shown.
    Back {
        view: ViewKey,
        history: Option<EngineHistory>,
    },
    /// A long-press on a link in `from`.
    OfferLink {
        from: DocumentKey,
        url: Url,
        text: String,
    },
    /// A long-press on an image in `from`.
    OfferImage {
        from: DocumentKey,
        src: Url,
    },
    ChooseLink {
        offer: u64,
        choice: LinkChoice,
    },
    /// A completed download attached to the page that started it.
    Saved {
        page: VisitId,
        file: SavedFile,
    },
    /// Removes one saved download record by its row id without touching disk files.
    RemoveDownload(i64),
    /// A callback of one web view, stamped with the host's monotonic clock when it fired.
    Observe {
        view: ViewKey,
        at_ms: u64,
        observation: Observation,
    },
    /// The host's answer to [`EngineEffect::Issue`], sent before it calls the engine.
    /// Callbacks the engine queued before that call can still come after it.
    Issued {
        view: ViewKey,
        issue: u64,
        accepted: bool,
    },
    /// The active page asked to open `url` in a new child visit.
    PageAsked {
        from: DocumentKey,
        url: Url,
    },
    /// The engine lost this view's renderer.
    ViewLost(ViewKey),
    ViewAct {
        view: ViewKey,
        act: ViewAct,
    },
    Theme(ThemeMode),
    SetBlocking(bool),
    SetSiteBlocking {
        document: DocumentKey,
        on: bool,
    },
    BlockingUpdated,
    SetCaptureEnabled(bool),
    SetSearchEngine(SearchEngine),
    Captured {
        ticket: CaptureTicket,
        raw_json: String,
    },
    RememberSelection {
        document: DocumentKey,
        raw_json: String,
    },
    OpenSavedLive(CaptureId),
}

/// One main-frame callback, with the values the driver reads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Observation {
    /// A tap in the page, not a scroll or a long-press, or the Enter key.
    Press,
    /// `shouldOverrideUrlLoading` for the main frame, after [`decide`] let it through.
    Requested { url: Url, redirect: bool },
    /// The main frame is about to send a POST request.
    FormPost,
    /// `onPageStarted`.
    Started { url: Url },
    /// `doUpdateVisitedHistory`, with the list as it is after the change.
    HistoryChanged { url: Url, history: EngineHistory },
    /// `onReceivedTitle`, with the view's address when it fired.
    Title { url: Url, title: String },
    /// `onPageFinished`.
    Finished { url: Url },
    /// `onReceivedError` for the main frame, or a certificate the host refused.
    Failed { url: Url, reason: FailureReason },
    /// Where the page is scrolled, in CSS pixels, reported when the view is hidden.
    Scrolled { url: Url, y: i64 },
    /// The host registered AndroidX's navigation listener on this view, before it ran the
    /// view's first issue. The listener's events then stand for `Requested`, `Started`,
    /// `HistoryChanged` and `Failed`, which the driver ignores for this view.
    Listening,
    /// `onNavigationStarted`. `navigation` names the listener's `Navigation` object.
    NavigationStarted {
        navigation: u64,
        url: Url,
        flags: NavigationFlags,
    },
    /// `onNavigationRedirected`, with the address the navigation goes to now.
    NavigationRedirected { navigation: u64, url: Url },
    /// `onNavigationCompleted`, with the list the host read when it fired. `None` when the
    /// host could not read it.
    NavigationCompleted {
        navigation: u64,
        url: Url,
        flags: NavigationFlags,
        end: NavigationEnd,
        history: Option<EngineHistory>,
    },
}

/// What a navigation the listener reports says about itself.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NavigationFlags {
    /// It stays in the document on screen: a fragment, `pushState` or `replaceState`.
    pub same_document: bool,
    pub reload: bool,
    /// It goes to another entry of the back-forward list.
    pub history: bool,
    /// The page began it, through a link, a script or a form, not the app.
    pub initiated_by_page: bool,
}

/// How a navigation ended. `page` names the listener's `Page` object for the document it
/// committed into, the same for every navigation inside that document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NavigationEnd {
    Committed {
        page: Option<u64>,
    },
    /// The engine committed its error page.
    ErrorPage {
        page: Option<u64>,
        reason: Option<FailureReason>,
    },
    /// It ended with no commit: another navigation replaced it, or it was a download.
    NotCommitted,
}

/// What the host does after an input, in order: engine effects, chrome effects, then the
/// frame when it changed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Update {
    pub engine: Vec<EngineEffect>,
    pub chrome: Vec<ChromeEffect>,
    pub frame: Option<Frame>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EngineEffect {
    /// Create this view's `WebView`, attached and invisible.
    Mount(ViewKey),
    /// Destroy this view's `WebView`. Its pages stay in the forest.
    Retire(ViewKey),
    /// Answer with [`Input::Issued`], then run the operation.
    Issue {
        view: ViewKey,
        id: u64,
        operation: Operation,
    },
    /// Make this view the visible one.
    Show(ViewKey),
    /// Scroll the page, in CSS pixels.
    ScrollTo { view: ViewKey, y: i64 },
    /// Drop cached thumbnails for deleted pages.
    ForgetPages(Vec<VisitId>),
    /// Stop the active load in this view.
    Stop(ViewKey),
    /// Apply view-level page settings before the next load or reload.
    Configure { view: ViewKey, desktop: bool },
    /// Evaluate the DOM capture script for this ticket's committed document.
    Capture {
        ticket: CaptureTicket,
        kind: CaptureKind,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Operation {
    LoadUrl(Url),
    /// Refuse unless the list still equals `expected`, then `goBackOrForward` to `index`.
    Traverse {
        expected: EngineHistory,
        index: usize,
    },
    /// Refuse unless the engine's current address still equals `expected`, then reload.
    Reload {
        expected: Url,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChromeEffect {
    /// Open the long-press sheet, Later first.
    LinkSheet(LinkOffer),
    /// Open the image long-press sheet.
    ImageSheet(ImageOffer),
    /// An action can be undone with this token until replaced or forgotten.
    Undoable(Undo),
    /// Open the action sheet for a page or tree.
    Actions(ActionSheet),
    /// Enter the page view after an explicit open, reopen or undo restore.
    Reading(VisitId),
    /// Enter the page view after a valid address bar navigation or incoming external link.
    EnterPage,
    /// Later was refused: the page that offered the link changed or is loading another.
    LaterRefused,
    /// Back has nothing left in this tree.
    AtTreeStart,
    /// Open the offline saved-text reader for `page` (optionally selecting `capture`).
    SavedText {
        page: VisitId,
        capture: Option<CaptureId>,
    },
    /// Show a transient user-facing notice.
    Notice(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinkOffer {
    pub id: u64,
    pub url: Url,
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageOffer {
    pub id: u64,
    pub page: VisitId,
    pub url: Url,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedFile {
    pub path: PathBuf,
    pub size: u64,
    pub source: Option<Url>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DownloadEntry {
    pub id: i64,
    pub visit: VisitId,
    pub filename: String,
    pub path: PathBuf,
    pub size: u64,
    pub source: Option<Url>,
    pub saved_at: i64,
    pub file_exists: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockingState {
    pub on: bool,
    pub detail: Option<String>,
}

impl Default for BlockingState {
    fn default() -> Self {
        Self {
            on: true,
            detail: None,
        }
    }
}

/// What the screen shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    /// Moves whenever the forest changed. The host re-reads its maps when it moves.
    pub revision: u64,
    pub open_trees: usize,
    pub open_tabs: usize,
    pub theme: ThemeMode,
    pub blocking: BlockingState,
    pub capture_enabled: bool,
    pub search_engine: SearchEngine,
    /// `None` on the start screen.
    pub showing: Option<Showing>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Showing {
    pub view: ViewKey,
    /// The document a long-press or a popup comes from. `None` while the engine shows
    /// another document over the page, or loads the first one.
    pub document: Option<DocumentKey>,
    /// The page the view committed. `None` while a new view loads its first page.
    pub page: Option<PageBadge>,
    /// The page on its way, when it already has its place in the tree. An error page shown
    /// instead of it does not change where the reader stands.
    pub opening: Option<VisitId>,
    /// The engine's current address inside the committed document, including same-document changes.
    pub address: Option<Url>,
    pub tree: Option<TreeBadge>,
    pub status: Status,
    /// The first waiting page of this tree, in the shared order.
    pub next: Option<NextUp>,
    pub pinned: bool,
    pub can_close_branch: bool,
    pub pages: usize,
    pub bookmarked: bool,
    pub forward: Option<PageBadge>,
    pub desktop: bool,
    pub site_blocking: Option<bool>,
    pub has_saved_text: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Status {
    Ready,
    Loading(Url),
    /// The engine shows its error page for this address, or refused to leave the page.
    Failed(Failure),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PageBadge {
    pub id: VisitId,
    pub name: String,
    pub url: Url,
    /// The key of the page's icon.
    pub site: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeBadge {
    pub id: TreeId,
    pub name: String,
    /// The key of the icon that stands for the tree.
    pub site: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NextUp {
    pub page: PageBadge,
    pub waiting: usize,
}

/// One open tree in the list of all trees.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeCard {
    pub tree: TreeBadge,
    /// The page the tree opens on.
    pub resting: PageBadge,
    pub pages: usize,
    pub waiting: usize,
    /// The page on screen belongs to this tree.
    pub here: bool,
}

/// Why an input was not carried out. A stale input is not an error: it changes nothing.
#[derive(Debug)]
pub enum Error {
    /// The person's input cannot be used. The message is for the person.
    Input(String),
    /// The page or tree asked for is not in an open tree any more.
    Gone(String),
    /// The database failed. Nothing was half written.
    Store(anyhow::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input(message) | Self::Gone(message) => f.write_str(message),
            Self::Store(error) => write!(f, "{error:#}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<anyhow::Error> for Error {
    fn from(error: anyhow::Error) -> Self {
        Self::Store(error)
    }
}

/// The answer to `shouldOverrideUrlLoading`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Proceed,
    /// Hand the address to another app.
    Outside,
    Refuse,
}

/// Decides a navigation from memory alone, so the host can answer on the main thread.
/// Subframes and web addresses go ahead; `mailto:`, `tel:`, `intent:` and other app
/// schemes go to other apps; the engine's own and local schemes are refused.
pub fn decide(url: &str, main_frame: bool) -> Decision {
    if url
        .trim_start()
        .split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("canopy"))
    {
        return Decision::Refuse;
    }
    if !main_frame || web_url(url).is_ok() {
        return Decision::Proceed;
    }
    match Url::parse(url).as_ref().map(Url::scheme) {
        Ok(
            "http" | "https" | "about" | "blob" | "chrome" | "chrome-error" | "content" | "data"
            | "file" | "filesystem" | "javascript" | "view-source" | "ws" | "wss",
        )
        | Err(_) => Decision::Refuse,
        Ok(_) => Decision::Outside,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PopupOpener {
    Script,
    Link { href: Option<String> },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PopupFirst {
    NotYet,
    TimedOut,
    Address(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PopupPlan {
    Child,
    Overlay,
    Outside,
    Wait,
    Refuse,
}

/// Decides from memory alone whether a popup window becomes an in-place child, stays in a
/// transient overlay, hands off to another app, waits for its first address, or is refused.
pub fn plan_popup(opener: PopupOpener, first: PopupFirst) -> PopupPlan {
    let PopupOpener::Link { href } = opener else {
        return PopupPlan::Overlay;
    };
    let address = match first {
        PopupFirst::NotYet => return PopupPlan::Wait,
        PopupFirst::TimedOut => return PopupPlan::Overlay,
        PopupFirst::Address(url) if url == "about:blank" => return PopupPlan::Wait,
        PopupFirst::Address(url) => url,
    };
    match decide(&address, true) {
        Decision::Outside => PopupPlan::Outside,
        Decision::Refuse => PopupPlan::Refuse,
        Decision::Proceed => match href {
            Some(href) => match (Url::parse(&address), Url::parse(&href)) {
                (Ok(first), Ok(link)) if address::same_resource(&first, &link) => PopupPlan::Child,
                _ => PopupPlan::Overlay,
            },
            None => PopupPlan::Child,
        },
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OfferKind {
    Link,
    Image,
}

struct Offer {
    id: u64,
    from: DocumentKey,
    url: Url,
    text: String,
    kind: OfferKind,
}

struct PageFacts {
    at: (u64, VisitId),
    bookmarked: bool,
    forward: Option<VisitId>,
    has_saved_text: bool,
}

/// The one owner of the forest and of every web view's navigation state.
pub struct Views {
    browser: Browser,
    tabs: Tabs,
    pane: Pane,
    views: BTreeMap<ViewKey, View>,
    shown: Option<ViewKey>,
    live_limit: usize,
    offer: Option<Offer>,
    serial: u64,
    revision: u64,
    placed: u64,
    theme: ThemeMode,
    capture_enabled: bool,
    search_engine: SearchEngineStore,
    desktop_trees: HashSet<TreeId>,
    forest: Option<(u64, Arc<ForestProjection>)>,
    all_forest: Option<(u64, Arc<ForestProjection>)>,
    library: Option<(u64, Arc<library::LibraryIndex>)>,
    suggested: Option<Vec<crate::suggest::Suggestion>>,
    page_facts: Option<PageFacts>,
    zone: Transitions,
    undoable: Option<(UndoToken, lifecycle::Pending)>,
    frame: Option<Frame>,
    #[cfg(feature = "sync")]
    sync: Option<crate::sync::Sync>,
    #[cfg(feature = "sync")]
    sync_devices_snapshot: Vec<crate::sync::Device>,
    #[cfg(feature = "vault")]
    logins: Option<Arc<crate::logins::Logins>>,
    #[cfg(feature = "content-blocking")]
    blocking: Option<BlockingPrefs>,
    #[cfg(test)]
    pub(crate) library_builds: u64,
}

impl Views {
    /// Nothing is shown until [`Input::Resume`].
    pub fn new(browser: Browser) -> Self {
        let theme = browser.theme_mode().unwrap_or(ThemeMode::System);
        let capture_enabled = browser.capture_enabled().unwrap_or(true);
        Self {
            browser,
            tabs: Tabs::default(),
            pane: Pane::default(),
            views: BTreeMap::new(),
            shown: None,
            live_limit: LIVE_LIMIT,
            offer: None,
            serial: 0,
            revision: 0,
            placed: 0,
            theme,
            capture_enabled,
            search_engine: SearchEngineStore::in_memory(),
            desktop_trees: HashSet::new(),
            forest: None,
            all_forest: None,
            library: None,
            suggested: None,
            page_facts: None,
            zone: Transitions::UTC,
            undoable: None,
            frame: None,
            #[cfg(feature = "sync")]
            sync: None,
            #[cfg(feature = "sync")]
            sync_devices_snapshot: Vec::new(),
            #[cfg(feature = "vault")]
            logins: None,
            #[cfg(feature = "content-blocking")]
            blocking: None,
            #[cfg(test)]
            library_builds: 0,
        }
    }

    #[cfg(feature = "content-blocking")]
    pub fn with_blocking(mut self, prefs: BlockingPrefs) -> Self {
        self.blocking = Some(prefs);
        self
    }

    pub fn with_search_engine(mut self, store: SearchEngineStore) -> Self {
        self.search_engine = store;
        self
    }

    pub fn search_engine(&self) -> &SearchEngine {
        self.search_engine.get()
    }

    /// The open trees in tab order. The host reads them when it shows its list of trees
    /// and again whenever `Frame.revision` moves.
    pub fn trees(&mut self) -> Result<Vec<TreeCard>, Error> {
        let forest = self.forest()?;
        let reading = self
            .shown
            .and_then(|key| self.views.get(&key))
            .and_then(View::page);
        let here = reading.and_then(|page| forest.tree_of(page));
        Ok(forest
            .tabs()
            .iter()
            .map(|tree| TreeCard {
                tree: tree_badge(&forest, tree, reading),
                resting: badge(
                    forest
                        .visit(self.tree_target(&forest, tree))
                        .expect("a page of an open tree"),
                ),
                pages: forest.drawn_pages(tree.id),
                waiting: forest.tree_waiting(tree.id),
                here: here == Some(tree.id),
            })
            .collect())
    }

    /// Recorded downloads, newest first, with a live check for whether each file is still on disk.
    pub fn downloads(&self) -> Result<Vec<DownloadEntry>, Error> {
        let mut rows = self.browser.downloads()?;
        rows.sort_by(|a, b| b.saved_at.cmp(&a.saved_at).then_with(|| b.id.cmp(&a.id)));
        Ok(rows
            .into_iter()
            .map(|download| {
                let filename = download.name();
                let file_exists = download.path.is_file();
                DownloadEntry {
                    id: download.id,
                    visit: download.visit,
                    filename,
                    path: download.path,
                    size: download.size,
                    source: download.source,
                    saved_at: download.saved_at,
                    file_exists,
                }
            })
            .collect())
    }

    /// Applies one input. Each store write in it is one short transaction.
    pub fn send(&mut self, input: Input) -> Result<Update, Error> {
        let mut update = Update::default();
        #[cfg(feature = "sync")]
        let revision_before = self.revision;
        #[cfg(feature = "sync")]
        let should_poke_without_revision = matches!(input, Input::DeclineSuggestion(_));
        #[cfg(feature = "sync")]
        let local_mutation = !matches!(
            input,
            Input::Resume
                | Input::DetachHost
                | Input::LocalZone(_)
                | Input::BlockingUpdated
                | Input::SetCaptureEnabled(_)
                | Input::SetSearchEngine(_)
                | Input::Captured { .. }
                | Input::RememberSelection { .. }
                | Input::Saved { .. }
                | Input::RemoveDownload(_)
        ) && !matches!(&input, Input::Pane(action) if action.is_local());
        match input {
            Input::Workspace(action) => self.workspace(action, &mut update)?,
            Input::Pane(action) => self.arrange(action, &mut update)?,
            Input::Resume => self.resume(&mut update)?,
            Input::DetachHost => {
                self.views.clear();
                self.shown = None;
                self.offer = None;
                self.undoable = None;
                self.all_forest = None;
                self.library = None;
                self.suggested = None;
                self.page_facts = None;
                self.frame = None;
                return Ok(update);
            }
            Input::LiveLimit(limit) => {
                self.live_limit = limit.max(1);
                self.retire_beyond_limit(&mut update);
            }
            Input::Address { text, scope } => self.address(&text, scope, &mut update)?,
            Input::Pick(pick) => self.pick(pick, &mut update)?,
            Input::RemoveBookmark(id) => self.bookmark_action(
                BookmarkAction::Remove(BookmarkSelection::One(id)),
                &mut update,
            )?,
            Input::Bookmark(action) => self.bookmark_action(action, &mut update)?,
            Input::KeepSuggestion(keep) => self.keep_suggestion(keep, &mut update)?,
            Input::DeclineSuggestion(key) => self.decline_suggestion(key)?,
            Input::Incoming(url) => self.incoming(url, &mut update)?,
            Input::Retry { view, url } => self.retry(view, url, &mut update)?,
            Input::CloseBranch { expected } => self.close_branch(expected, &mut update)?,
            Input::Next { expected } => self.next(expected, &mut update)?,
            Input::OpenPage(page) => {
                self.open(page, &mut update)?;
                update.chrome.push(ChromeEffect::Reading(page));
            }
            Input::SelectTab(page) => {
                let forest = self.forest()?;
                if self.tabs.position(&forest, page).is_some() {
                    self.open(page, &mut update)?;
                    update.chrome.push(ChromeEffect::Reading(page));
                }
            }
            Input::CloseTab(page) => self.close_tab(page, &mut update)?,
            Input::OpenTree { tree, page } => self.open_tree(tree, page, &mut update)?,
            Input::ContinueTree(tree) => self.continue_tree(tree, &mut update)?,
            Input::PageAct { page, act } => self.page_act(page, act, &mut update)?,
            Input::TreeAct { tree, act } => self.tree_act(tree, act, &mut update)?,
            Input::Undo(token) => self.undo(token, &mut update)?,
            Input::ForgetUndo(token) => self.forget_undo(token),
            Input::ShowActions(subject) => self.show_actions(subject, &mut update)?,
            Input::LocalZone(zone) => {
                if self.zone != zone {
                    self.zone = zone;
                    self.moved_places();
                }
            }
            Input::Back { view, history } => self.back(view, history, &mut update)?,
            Input::OfferLink { from, url, text } => self.offer_link(from, url, text, &mut update),
            Input::OfferImage { from, src } => self.offer_image(from, src, &mut update),
            Input::ChooseLink { offer, choice } => self.choose_link(offer, choice, &mut update)?,
            Input::Saved { page, file } => self.saved(page, file)?,
            Input::RemoveDownload(id) => self.remove_download(id)?,
            Input::Observe {
                view,
                at_ms,
                observation,
            } => self.observe(view, at_ms, observation, &mut update)?,
            Input::Issued {
                view,
                issue,
                accepted,
            } => self.issued(view, issue, accepted),
            Input::PageAsked { from, url } => self.page_asked(from, url, &mut update)?,
            Input::ViewLost(view) => self.view_lost(view, &mut update)?,
            Input::ViewAct { view, act } => self.view_act(view, act, &mut update)?,
            Input::Theme(mode) => {
                self.browser.set_theme_mode(mode)?;
                self.theme = mode;
            }
            Input::SetBlocking(on) => self.set_blocking(on)?,
            Input::SetSiteBlocking { document, on } => {
                self.set_site_blocking(document, on, &mut update)?
            }
            Input::BlockingUpdated => {}
            Input::SetCaptureEnabled(enabled) => self.set_capture_enabled(enabled, &mut update)?,
            Input::SetSearchEngine(engine) => self.search_engine.set(engine)?,
            Input::Captured { ticket, raw_json } => self.captured(ticket, raw_json)?,
            Input::RememberSelection { document, raw_json } => {
                self.remember_selection(document, raw_json, &mut update)?
            }
            Input::OpenSavedLive(id) => self.open_saved_live(id, &mut update)?,
        }
        #[cfg(feature = "sync")]
        if local_mutation && (self.revision != revision_before || should_poke_without_revision) {
            self.poke_sync();
        }
        self.publish(update)
    }

    fn publish(&mut self, mut update: Update) -> Result<Update, Error> {
        let frame = self.frame_now()?;
        let forest = self.forest()?;
        if let Some(tree) = self
            .shown
            .and_then(|key| view_tree(&self.views[&key], &forest))
        {
            self.pane.show(tree);
        }
        self.tabs.save(&mut update);
        self.pane.save(&mut update);
        if self.frame.as_ref() != Some(&frame) {
            self.frame = Some(frame.clone());
            update.frame = Some(frame);
        }
        Ok(update)
    }

    fn resume(&mut self, update: &mut Update) -> Result<(), Error> {
        let choice = policy::startup_choice(&mut self.browser)?;
        self.theme = self.browser.theme_mode()?;
        self.capture_enabled = self.browser.capture_enabled()?;
        self.moved_places();
        let page = match choice.page {
            StartupPage::Reload => self.forest()?.current(),
            StartupPage::Show(page) => Some(page),
            StartupPage::Blank => None,
        };
        let views = std::mem::take(&mut self.views);
        update
            .engine
            .extend(views.into_keys().map(EngineEffect::Retire));
        self.shown = None;
        self.offer = None;
        self.all_forest = None;
        self.suggested = None;
        self.page_facts = None;
        self.frame = None;
        let forest = self.forest()?;
        if let Some(page) = page.and_then(|id| self.tabs.target(&forest, id)) {
            self.open(page, update)?;
        }
        Ok(())
    }

    fn address(
        &mut self,
        text: &str,
        scope: AddressScope,
        update: &mut Update,
    ) -> Result<(), Error> {
        let url = match address::destination_with(text, self.search_engine())
            .map_err(|error| Error::Input(error.to_string()))?
        {
            Destination::Address(url) | Destination::Search(url) => url,
        };
        self.navigate_address(url, scope, update)
    }

    fn navigation_target(&mut self, scope: &AddressScope) -> Result<NavigationTarget, Error> {
        match (scope, self.shown_page()) {
            (&AddressScope::Branch { tree, parent }, shown) => {
                let forest = self.forest()?;
                if !forest.tree(tree).is_some_and(|tree| tree.place.is_tab())
                    || parent.is_some_and(|id| {
                        let offered = shown.is_some_and(|(_, here)| here == id)
                            || self.tabs.rows(tree).contains(&id)
                            || forest.standing(id) == Some(crate::browser::Standing::Pinned);
                        !offered || forest.tree_of(id) != Some(tree) || !forest.is_drawn(id)
                    })
                {
                    return Err(Error::Gone(
                        "This starting page is no longer available.".into(),
                    ));
                }
                Ok(parent.map_or(NavigationTarget::Branch(tree), NavigationTarget::ChildOf))
            }
            (AddressScope::ThisTree, Some((_, page))) => Ok(NavigationTarget::ChildOf(page)),
            _ => Ok(NavigationTarget::Root),
        }
    }

    fn navigate_address(
        &mut self,
        url: Url,
        scope: AddressScope,
        update: &mut Update,
    ) -> Result<(), Error> {
        let target = self.navigation_target(&scope)?;
        let (reuse, arrival) = match (&scope, self.shown_page()) {
            (AddressScope::ThisTree, Some((view, page))) if !self.views[&view].is_native() => {
                (Some(view), Arrival::Replace(page))
            }
            _ => (None, Arrival::Add),
        };
        let key = self.load(reuse, arrival, update, |browser, navigation| {
            browser.navigate(navigation, url, target)
        })?;
        self.views.get_mut(&key).expect("loaded").home = scope.home();
        self.show(key, update);
        update.chrome.push(ChromeEffect::EnterPage);
        Ok(())
    }

    fn incoming(&mut self, url: Url, update: &mut Update) -> Result<(), Error> {
        let url = web_url(url.as_str()).map_err(|error| Error::Input(error.to_string()))?;
        self.new_tree(url, update)?;
        update.chrome.push(ChromeEffect::EnterPage);
        Ok(())
    }

    fn new_tree(&mut self, url: Url, update: &mut Update) -> Result<(), Error> {
        let key = self.load(None, Arrival::Add, update, |browser, navigation| {
            browser.navigate(navigation, url, NavigationTarget::Root)
        })?;
        self.show(key, update);
        Ok(())
    }

    fn retry(&mut self, key: ViewKey, url: Url, update: &mut Update) -> Result<(), Error> {
        if self.shown != Some(key) {
            return Ok(());
        }
        let view = self.views.get_mut(&key).expect("the shown view is live");
        if view.screen.failed() != Some(&url) || view.issued_pending() {
            return Ok(());
        }
        let attempt = match &view.screen {
            Screen::Error { retry, .. } | Screen::Unreached { retry, .. } => retry.as_ref(),
            Screen::Committing(Committing {
                owner: Owner::Attempt(attempt),
                ..
            }) => Some(attempt),
            _ => None,
        };
        let forget_earlier = attempt.is_some_and(|attempt| attempt.forget_earlier);
        let ticket = if let Some(ticket) = attempt.and_then(Attempt::ticket) {
            ticket
        } else if let Some(document) = view
            .navigation
            .current
            .as_ref()
            .filter(|doc| doc.page_url == url)
        {
            let visit = document.visit;
            return self.open(visit, update);
        } else {
            view.navigation.native_request(url.clone())
        };
        self.issue(key, Kind::Load(ticket), Operation::LoadUrl(url), update);
        self.views
            .get_mut(&key)
            .and_then(View::newest_issued)
            .expect("just issued")
            .forget_earlier = forget_earlier;
        Ok(())
    }

    fn next(&mut self, expected: VisitId, update: &mut Update) -> Result<(), Error> {
        let forest = self.forest()?;
        let Some((_, here)) = self.shown_page() else {
            return Ok(());
        };
        if Waiting::of_at(&forest, here)
            .pages()
            .iter()
            .find(|p| forest.is_waiting(p.id))
            .map(|page| page.id)
            == Some(expected)
        {
            self.open(expected, update)?;
        }
        Ok(())
    }

    /// The page a tree opens on. As on the desktop, it is the page the tree's most recently
    /// shown view holds, even one that view reached while hidden, else the page it was left on.
    fn tree_target(&self, forest: &ForestProjection, tree: &TreeSummary) -> VisitId {
        self.views
            .values()
            .filter_map(|view| Some((view.shown_at, view.page()?)))
            .filter(|&(_, page)| self.tabs.rows(tree.id).contains(&page))
            .max_by_key(|&(shown_at, _)| shown_at)
            .map(|(_, page)| page)
            .or_else(|| self.tabs.target(forest, tree.last_visit))
            .unwrap_or(tree.last_visit)
    }

    fn open(&mut self, page: VisitId, update: &mut Update) -> Result<(), Error> {
        self.open_with_step(page, BrowserStep::Switch, Arrival::Add, update)
    }

    fn open_with_step(
        &mut self,
        page: VisitId,
        step: BrowserStep,
        arrival: Arrival,
        update: &mut Update,
    ) -> Result<(), Error> {
        let forest = self.forest()?;
        if !forest.is_drawn(page) {
            return Err(Error::Gone(
                "This page is not in an open tree any more.".into(),
            ));
        }
        if is_native_page(&forest, page) {
            return self.open_native(page, step, arrival, update);
        }
        let warm = self.views.iter().find(|(_, view)| {
            view.page() == Some(page)
                && !view.issued_pending()
                && matches!(view.screen, Screen::Page)
        });
        if let Some((&key, view)) = warm {
            let document = view
                .navigation
                .current
                .clone()
                .expect("a warm view has a page");
            self.browser
                .select_document(&view.navigation, &document, step)?;
            self.arrive(&forest, page, arrival);
            self.touch();
            self.show(key, update);
            return Ok(());
        }
        let tree = forest.tree_of(page);
        let target = self
            .views
            .iter()
            .filter(|(_, view)| view_tree(view, &forest) == tree)
            .max_by_key(|(_, view)| view.shown_at)
            .map(|(&key, _)| key);
        let scroll = self.browser.scroll(page)?;
        let key = self.load(target, arrival, update, |browser, navigation| {
            browser.restore_with_step(navigation, page, step)
        })?;
        self.views.get_mut(&key).expect("loaded").scroll_after_load = scroll.map(|y| (page, y));
        self.show(key, update);
        Ok(())
    }

    fn restore_into_tree(
        &mut self,
        page: VisitId,
        tree: TreeId,
        update: &mut Update,
    ) -> Result<(), Error> {
        let forest = self.forest()?;
        if is_native_page(&forest, page) {
            return self.open_native(page, BrowserStep::Switch, Arrival::Add, update);
        }
        let target = self
            .views
            .iter()
            .filter(|(_, view)| view_tree(view, &forest) == Some(tree))
            .max_by_key(|(_, view)| view.shown_at)
            .map(|(&key, _)| key);
        let scroll = self.browser.scroll(page)?;
        let key = self.load(target, Arrival::Add, update, |browser, navigation| {
            browser.restore(navigation, page)
        })?;
        self.views.get_mut(&key).expect("loaded").scroll_after_load = scroll.map(|y| (page, y));
        self.show(key, update);
        Ok(())
    }

    fn back(
        &mut self,
        key: ViewKey,
        history: Option<EngineHistory>,
        update: &mut Update,
    ) -> Result<(), Error> {
        if self.shown != Some(key) {
            return Ok(());
        }
        let forest = self.forest()?;
        let view = self.views.get_mut(&key).expect("the shown view is live");
        view.path_continuation = None;
        match &history {
            Some(history) => {
                view.slots.follow(history);
            }
            None => view.slots.clear(),
        }
        if matches!(view.screen, Screen::Unreached { .. }) {
            let Screen::Unreached { url, retry } = std::mem::take(&mut view.screen) else {
                unreachable!("matched above");
            };
            if let Some(ticket) = retry.and_then(|attempt| attempt.ticket()) {
                view.navigation.failed(ticket);
            }
            if view.failure.as_ref().is_some_and(|note| note.url == url) {
                view.failure = None;
            }
            if view.page().is_none() {
                update.chrome.push(ChromeEffect::AtTreeStart);
            }
            return Ok(());
        }
        let Some(page) = view.page() else {
            update.chrome.push(ChromeEffect::AtTreeStart);
            return Ok(());
        };
        let under_error_page = view.screen.failed().and(view.slots.earlier_entry_of(page));
        let target = match under_error_page {
            Some(entry) => BackTarget::Engine(entry),
            None => policy::back_target(
                &forest,
                BackFrom::Shown {
                    visit: page,
                    earlier: &view.slots.earlier(),
                },
            ),
        };
        match target {
            BackTarget::Engine(entry) | BackTarget::InPage(entry) => {
                let (Some(history), Some(index)) = (history, view.slots.index()) else {
                    return Ok(());
                };
                let ticket = match target {
                    BackTarget::Engine(_) => {
                        self.browser.restore_with_step(
                            &mut view.navigation,
                            entry.visit,
                            BrowserStep::Back {
                                left: Sound::Silent,
                            },
                        )?;
                        view.navigation.pending_ticket()
                    }
                    _ => None,
                };
                let index = index - entry.steps;
                self.issue(
                    key,
                    Kind::Traverse { index, ticket },
                    Operation::Traverse {
                        expected: history,
                        index,
                    },
                    update,
                );
            }
            BackTarget::Parent(parent) => {
                if view.is_native() || is_native_page(&forest, parent) {
                    return self.open_with_step(
                        parent,
                        BrowserStep::Back {
                            left: Sound::Silent,
                        },
                        Arrival::Add,
                        update,
                    );
                }
                self.load(
                    Some(key),
                    Arrival::Replace(page),
                    update,
                    |browser, navigation| {
                        browser.restore_with_step(
                            navigation,
                            parent,
                            BrowserStep::Back {
                                left: Sound::Silent,
                            },
                        )
                    },
                )?;
                let attempt = self.views.get_mut(&key).and_then(View::newest_issued);
                attempt.expect("Back just issued a load").forget_earlier = true;
            }
            BackTarget::Boundary => update.chrome.push(ChromeEffect::AtTreeStart),
        }
        Ok(())
    }

    fn offer_link(&mut self, from: DocumentKey, url: Url, text: String, update: &mut Update) {
        if !self.active_document(from) || web_url(url.as_str()).is_err() {
            return;
        }
        let id = self.next_serial();
        update.chrome.push(ChromeEffect::LinkSheet(LinkOffer {
            id,
            url: url.clone(),
            text: text.clone(),
        }));
        self.offer = Some(Offer {
            id,
            from,
            url,
            text,
            kind: OfferKind::Link,
        });
    }

    fn offer_image(&mut self, from: DocumentKey, src: Url, update: &mut Update) {
        if !self.active_document(from) || web_url(src.as_str()).is_err() {
            return;
        }
        let id = self.next_serial();
        update.chrome.push(ChromeEffect::ImageSheet(ImageOffer {
            id,
            page: from.page,
            url: src.clone(),
        }));
        self.offer = Some(Offer {
            id,
            from,
            url: src,
            text: String::new(),
            kind: OfferKind::Image,
        });
    }

    fn saved(&mut self, page: VisitId, file: SavedFile) -> Result<(), Error> {
        if !self.browser.contains_visit(page)? {
            return Ok(());
        }
        if self.browser.has_download(page, &file.path)? {
            return Ok(());
        }
        self.browser
            .record_download(page, &file.path, file.size, file.source.as_ref())?;
        self.touch();
        Ok(())
    }

    fn remove_download(&mut self, id: i64) -> Result<(), Error> {
        if self.browser.remove_download(id)? {
            self.touch();
        }
        Ok(())
    }

    fn choose_link(
        &mut self,
        offer: u64,
        choice: LinkChoice,
        update: &mut Update,
    ) -> Result<(), Error> {
        let Some(offer) = self.offer.take_if(|open| open.id == offer) else {
            return Ok(());
        };
        let from = offer.from;
        let document = self
            .views
            .get(&from.view)
            .filter(|view| view.document(from.view) == Some(from))
            .and_then(|view| {
                view.navigation
                    .current
                    .as_ref()
                    .map(|document| (view, document))
            });
        match choice {
            LinkChoice::Later => {
                if offer.kind == OfferKind::Image {
                    return Ok(());
                }
                let queued = match document {
                    Some((view, document)) => self.browser.queue_from_document(
                        &view.navigation,
                        document,
                        offer.url,
                        &offer.text,
                    )?,
                    None => None,
                };
                match queued {
                    Some(page) => {
                        self.touch();
                        self.leave_undo(
                            lifecycle::Pending::Later { page },
                            "Saved for later".into(),
                            update,
                        );
                    }
                    None => update.chrome.push(ChromeEffect::LaterRefused),
                }
            }
            LinkChoice::Open => {
                let Some((_, document)) = document else {
                    return Ok(());
                };
                let source = SourceContext {
                    page_url: document.page_url.clone(),
                    citation_url: None,
                    link_text: offer.text,
                    excerpt: String::new(),
                };
                let plan = {
                    let view = self.views.get_mut(&from.view).expect("a live view");
                    self.browser
                        .follow_link(&mut view.navigation, from.page, offer.url, source)?
                };
                match plan {
                    LinkPlan::Navigate(url) => {
                        self.finish_load(from.view, url, Arrival::Replace(from.page), update)?;
                        self.show(from.view, update);
                    }
                    LinkPlan::Beside(child) => {
                        let forest = self.forest()?;
                        if let Some(tree) = forest.tree_of(from.page) {
                            self.tabs.defer_waiting_tab(tree, child);
                        }
                        self.touch();
                        let key =
                            self.load(None, Arrival::Add, update, |browser, navigation| {
                                browser.restore(navigation, child)
                            })?;
                        self.show(key, update);
                    }
                }
            }
            LinkChoice::NewTree => self.new_tree(offer.url, update)?,
        }
        Ok(())
    }

    fn page_asked(
        &mut self,
        from: DocumentKey,
        url: Url,
        update: &mut Update,
    ) -> Result<(), Error> {
        if !self.active_document(from) || web_url(url.as_str()).is_err() {
            return Ok(());
        }
        self.load(
            Some(from.view),
            Arrival::Replace(from.page),
            update,
            |_, navigation| {
                navigation.native_request(url.clone());
                Ok(url)
            },
        )?;
        self.show(from.view, update);
        Ok(())
    }

    fn view_lost(&mut self, key: ViewKey, update: &mut Update) -> Result<(), Error> {
        let Some(view) = self.views.remove(&key) else {
            return Ok(());
        };
        update.engine.push(EngineEffect::Retire(key));
        if self.shown != Some(key) {
            return Ok(());
        }
        self.shown = None;
        let forest = self.forest()?;
        let page = view
            .page()
            .or_else(|| view.pending_restore())
            .or(forest.current())
            .and_then(|id| self.tabs.target(&forest, id));
        match page.map(|page| self.open(page, update)) {
            Some(Err(Error::Gone(_))) | None => Ok(()),
            Some(result) => result,
        }
    }

    fn view_act(&mut self, key: ViewKey, act: ViewAct, update: &mut Update) -> Result<(), Error> {
        if self.shown != Some(key) {
            return Ok(());
        }
        if self.views[&key].is_native() && !matches!(act, ViewAct::Forward { .. }) {
            return Ok(());
        }
        match act {
            ViewAct::Reload => self.reload(key, update),
            ViewAct::Stop => self.stop(key, update),
            ViewAct::Forward { to } => self.forward(key, to, update),
            ViewAct::SetBookmark { on } => self.set_bookmark(key, on),
            ViewAct::DesktopSite { on } => self.desktop_site(key, on, update),
        }
    }

    fn reload(&mut self, key: ViewKey, update: &mut Update) -> Result<(), Error> {
        let Some(view) = self.views.get_mut(&key) else {
            return Ok(());
        };
        if let Some(url) = view.screen.failed().cloned() {
            return self.retry(key, url, update);
        }
        if !matches!(view.screen, Screen::Page) || view.loading().is_some() {
            return Ok(());
        }
        let Some(expected) = view
            .navigation
            .current
            .as_ref()
            .map(|document| document.page_url.clone())
        else {
            return Ok(());
        };
        if self.browser.reload(&mut view.navigation)?.is_none() {
            return Ok(());
        }
        let ticket = view
            .navigation
            .pending_ticket()
            .expect("reload requested a load");
        self.issue(
            key,
            Kind::Load(ticket),
            Operation::Reload { expected },
            update,
        );
        Ok(())
    }

    fn stop(&mut self, key: ViewKey, update: &mut Update) -> Result<(), Error> {
        let Some(view) = self.views.get_mut(&key) else {
            return Ok(());
        };
        view.stop();
        if !view.holds_a_page() {
            self.views.remove(&key);
            self.shown = None;
            update.engine.push(EngineEffect::Retire(key));
            let forest = self.forest()?;
            if let Some(page) = forest
                .current()
                .and_then(|id| self.tabs.target(&forest, id))
            {
                match self.open(page, update) {
                    Ok(()) | Err(Error::Gone(_)) => {}
                    Err(error) => return Err(error),
                }
            }
            return Ok(());
        }
        update.engine.push(EngineEffect::Stop(key));
        Ok(())
    }

    fn forward(&mut self, key: ViewKey, to: VisitId, update: &mut Update) -> Result<(), Error> {
        let forest = self.forest()?;
        let Some(view) = self.views.get_mut(&key) else {
            return Ok(());
        };
        if !matches!(view.screen, Screen::Page) || view.issued_pending() {
            return Ok(());
        }
        let Some(page) = view.page() else {
            return Ok(());
        };
        if self.browser.forward(&forest, page)? != Some(to) {
            return Ok(());
        }
        if let (Some(target_index), Some(expected)) =
            (view.slots.later_entry_of(to), view.slots.history())
        {
            self.browser.forward_to(&mut view.navigation, to)?;
            let ticket = view.navigation.pending_ticket();
            self.issue(
                key,
                Kind::Traverse {
                    index: target_index,
                    ticket,
                },
                Operation::Traverse {
                    expected,
                    index: target_index,
                },
                update,
            );
        } else {
            self.open_with_step(to, BrowserStep::Advance, Arrival::Replace(page), update)?;
        }
        Ok(())
    }

    fn set_bookmark(&mut self, key: ViewKey, on: bool) -> Result<(), Error> {
        let Some(view) = self.views.get(&key) else {
            return Ok(());
        };
        if !matches!(view.screen, Screen::Page) {
            return Ok(());
        }
        let Some(document) = view.navigation.current.clone() else {
            return Ok(());
        };
        if self.browser.is_bookmarked(document.visit)? == on {
            return Ok(());
        }
        self.browser
            .select_document(&view.navigation, &document, BrowserStep::Switch)?;
        self.browser.toggle_current_bookmark()?;
        self.touch();
        Ok(())
    }

    fn desktop_site(&mut self, key: ViewKey, on: bool, update: &mut Update) -> Result<(), Error> {
        let forest = self.forest()?;
        let Some(view) = self.views.get_mut(&key) else {
            return Ok(());
        };
        if let Some(tree) = view_tree(view, &forest) {
            if on {
                self.desktop_trees.insert(tree);
            } else {
                self.desktop_trees.remove(&tree);
            }
        }
        if view.desktop != on {
            view.desktop = on;
            update.engine.push(EngineEffect::Configure {
                view: key,
                desktop: on,
            });
            self.reload(key, update)?;
        }
        Ok(())
    }

    fn set_blocking(&mut self, on: bool) -> Result<(), Error> {
        #[cfg(feature = "content-blocking")]
        if let Some(prefs) = self.blocking.as_mut() {
            prefs.set_on(on)?;
        }
        #[cfg(not(feature = "content-blocking"))]
        let _ = on;
        Ok(())
    }

    fn set_site_blocking(
        &mut self,
        document: DocumentKey,
        on: bool,
        update: &mut Update,
    ) -> Result<(), Error> {
        #[cfg(feature = "content-blocking")]
        {
            if !self.shows(document) {
                return Ok(());
            }
            let Some(view) = self.views.get(&document.view) else {
                return Ok(());
            };
            if !matches!(view.screen, Screen::Page) || view.loading().is_some() {
                return Ok(());
            }
            let Some(origin) = view
                .navigation
                .current
                .as_ref()
                .and_then(|current| WebOrigin::of(&current.page_url))
            else {
                return Ok(());
            };
            let changed = match self.blocking.as_mut() {
                Some(prefs) => prefs.set_site(origin, on)?,
                None => false,
            };
            if changed {
                self.reload(document.view, update)?;
            }
        }
        #[cfg(not(feature = "content-blocking"))]
        let _ = (document, on, update);
        Ok(())
    }

    fn blocking_state(&self) -> BlockingState {
        #[cfg(feature = "content-blocking")]
        if let Some(prefs) = self.blocking.as_ref() {
            let status = prefs.status();
            return BlockingState {
                on: status.on,
                detail: status.detail,
            };
        }
        BlockingState::default()
    }

    fn site_blocking_for(&self, address: Option<&Url>) -> Option<bool> {
        #[cfg(feature = "content-blocking")]
        {
            self.blocking
                .as_ref()
                .and_then(|prefs| address.and_then(|url| prefs.site_blocking(url)))
        }
        #[cfg(not(feature = "content-blocking"))]
        {
            let _ = address;
            None
        }
    }

    fn issued(&mut self, key: ViewKey, issue: u64, accepted: bool) {
        if let Some(view) = self.views.get_mut(&key) {
            view.acknowledged(issue, accepted);
        }
    }

    fn observe(
        &mut self,
        key: ViewKey,
        at_ms: u64,
        observation: Observation,
        update: &mut Update,
    ) -> Result<(), Error> {
        let Some(view) = self.views.get_mut(&key) else {
            return Ok(());
        };
        if view.is_native() {
            return Ok(());
        }
        match observation {
            Observation::Press => view.press_at_ms = Some(at_ms),
            Observation::Requested { url, redirect } => {
                if let Path::Classic(classic) = &mut view.path {
                    if redirect {
                        classic.redirected(url);
                    } else {
                        self.serial += 1;
                        classic.announced(Attempt::page(self.serial, url), &mut view.navigation);
                        if let Some(cont) = &view.path_continuation {
                            if classic.attempt.as_ref().map(|a| a.id) != Some(cont.issue) {
                                view.path_continuation = None;
                            }
                        }
                    }
                }
            }
            Observation::FormPost => view.form_post = true,
            Observation::Started { url } => view.started(url),
            Observation::HistoryChanged { url, history } => {
                if matches!(view.path, Path::Classic(_)) {
                    self.history_changed(key, at_ms, url, &history, update)?;
                }
            }
            Observation::Title { url, title } => match &mut view.screen {
                Screen::Committing(committing) if committing.url == url && !committing.failed => {
                    committing.title = Some(title);
                }
                Screen::Page => {
                    if let Some(document) = view
                        .navigation
                        .current
                        .as_ref()
                        .filter(|document| document.page_url == url)
                    {
                        self.browser
                            .title_for_document(&view.navigation, document, &title)?;
                        self.touch();
                    }
                }
                _ => {}
            },
            Observation::Finished { url } => match &mut view.screen {
                Screen::Committing(committing) if committing.url == url => {
                    committing.finished = true;
                }
                Screen::Page
                    if view
                        .navigation
                        .current
                        .as_ref()
                        .is_some_and(|document| document.page_url == url) =>
                {
                    let page = view.page();
                    if let Some((_, y)) =
                        view.scroll_after_load.take_if(|(at, _)| Some(*at) == page)
                    {
                        update.engine.push(EngineEffect::ScrollTo { view: key, y });
                    }
                    self.maybe_auto_capture(key, update);
                }
                _ => {
                    if matches!(view.path, Path::Listener(_)) {
                        view.finished_url = Some(url);
                    }
                }
            },
            Observation::Failed { url, reason } => view.failed(url, reason),
            Observation::Scrolled { url, y } => {
                if let Some(document) = view.navigation.current.as_ref().filter(|document| {
                    matches!(view.screen, Screen::Page) && document.page_url == url
                }) {
                    self.browser
                        .scroll_for_document(&view.navigation, document, y)?;
                }
            }
            Observation::Listening => view.listen(),
            Observation::NavigationStarted {
                navigation,
                url,
                flags,
            } => self.navigation_started(key, navigation, &url, flags),
            Observation::NavigationRedirected { navigation, url } => {
                self.navigation_redirected(key, navigation, url);
            }
            Observation::NavigationCompleted {
                navigation,
                url,
                flags,
                end,
                history,
            } => {
                self.navigation_completed(key, at_ms, navigation, url, flags, end, history, update)?
            }
        }
        Ok(())
    }

    fn history_changed(
        &mut self,
        key: ViewKey,
        at_ms: u64,
        url: Url,
        history: &EngineHistory,
        update: &mut Update,
    ) -> Result<(), Error> {
        // The host reads the list when the callback runs, after the page may have moved on.
        if *history.current() != url {
            return Ok(());
        }
        let forest = self.forest()?;
        let view = self.views.get_mut(&key).expect("observed views are live");
        let step = view.slots.follow(history);
        if web_url(url.as_str()).is_err() {
            return Ok(());
        }
        if let Screen::Committing(committing) = &view.screen {
            if committing.url != url || !committing.owner.lands_at(history.index()) {
                return Ok(());
            }
            let Screen::Committing(committing) = std::mem::take(&mut view.screen) else {
                unreachable!("matched above");
            };
            return self.document_committed(key, committing, history.index(), &forest, update);
        }
        if !matches!(view.screen, Screen::Page) {
            return Ok(());
        }
        let Some(document) = view.navigation.current.as_ref() else {
            return Ok(());
        };
        let Path::Classic(classic) = &mut view.path else {
            return Ok(());
        };
        let ended = classic
            .attempt
            .take_if(|attempt| attempt.ends_in_page(&url, history.index(), &document.page_url));
        self.in_page(key, at_ms, url, step, ended, &forest, update)
    }

    /// A change of address inside the recorded document on screen, once the slots followed
    /// it: the end of a load or traversal the driver issued that stayed in the document
    /// (`ended`), a route the last press made, a move to an entry another page of the tree
    /// owns, or a new address for the page.
    #[allow(clippy::too_many_arguments)]
    fn in_page(
        &mut self,
        key: ViewKey,
        at_ms: u64,
        url: Url,
        step: Step,
        ended: Option<Attempt>,
        forest: &ForestProjection,
        update: &mut Update,
    ) -> Result<(), Error> {
        let shown = self.shown == Some(key);
        let view = self.views.get_mut(&key).expect("a live view");
        let document = view
            .navigation
            .current
            .clone()
            .expect("the document on screen is recorded");
        let pressed = match step {
            Step::Same => None,
            _ => view.press_at_ms.take(),
        };
        let added_in_page = match step {
            Step::Same => None,
            _ => view.added_in_page_at_ms.take(),
        };
        if let Some(attempt) = ended {
            match attempt.kind {
                Kind::Traverse {
                    ticket: Some(ticket),
                    ..
                }
                | Kind::Load(ticket)
                    if view.pending_restore().is_some() =>
                {
                    return self
                        .commit(
                            key,
                            ticket,
                            url,
                            attempt.forget_earlier,
                            false,
                            None,
                            update,
                        )
                        .map(drop);
                }
                Kind::Load(ticket) => view.navigation.failed(ticket),
                Kind::Traverse { .. } | Kind::Page => {}
            }
        }
        if !view.issued_pending() {
            let route_press = match step {
                Step::Added => pressed,
                Step::ReplacedCurrent if added_in_page.is_some() => pressed.or(added_in_page),
                _ => None,
            };
            let elapsed = |pressed| Duration::from_millis(at_ms.saturating_sub(pressed));
            if let Some(route) = route_press.and_then(|pressed| {
                policy::clicked_route(elapsed(pressed), !shown, &document.page_url, url.as_str())
            }) {
                let ticket = view.navigation.native_request(route.clone());
                return self
                    .commit(key, ticket, route, false, false, None, update)
                    .map(drop);
            }
            if step == Step::Added && shown && address::same_resource(&url, &document.page_url) {
                view.added_in_page_at_ms =
                    pressed.filter(|&pressed| elapsed(pressed) <= policy::ROUTE_AFTER_PRESS);
            }
            let target = match step {
                Step::Moved => match view
                    .bound_page(forest)
                    .filter(|&visit| visit != document.visit)
                {
                    Some(visit) => {
                        self.browser.restore(&mut view.navigation, visit)?;
                        let ticket = view.navigation.pending_ticket();
                        Some((ticket.expect("restore requests a load"), url.clone()))
                    }
                    None => None,
                },
                _ => None,
            };
            if let Some((ticket, url)) = target {
                return self
                    .commit(key, ticket, url, false, false, None, update)
                    .map(drop);
            }
        }
        if view
            .slots
            .current()
            .is_some_and(|visit| visit != document.visit)
        {
            return Ok(());
        }
        view.navigation.same_document(url);
        view.slots.bind(document.visit);
        Ok(())
    }

    /// The history notice at `index` of a document that started: it commits for the attempt
    /// that owns it, as a reload, traversal or form post the page began, or not at all.
    fn document_committed(
        &mut self,
        key: ViewKey,
        committing: Committing,
        index: usize,
        forest: &ForestProjection,
        update: &mut Update,
    ) -> Result<(), Error> {
        let Committing {
            url,
            owner,
            failed,
            finished,
            title,
        } = committing;
        let owner = match owner {
            // The page's navigation makes a new entry or replaces the current one, so only the
            // traversal lands back at its entry.
            Owner::Contested(traversal) if traversal.lands_at(index) => Owner::Attempt(traversal),
            Owner::Contested(_) => Owner::Nobody,
            owner => owner,
        };
        let view = self.views.get_mut(&key).expect("a live view");
        if failed {
            let retry = match owner {
                Owner::Attempt(attempt) => Some(attempt),
                Owner::Unannounced { .. } | Owner::Nobody | Owner::Contested(_) => None,
            };
            view.screen = Screen::Error { url, retry };
            return Ok(());
        }
        let request = match owner {
            Owner::Attempt(attempt) => match attempt.kind {
                Kind::Load(ticket)
                | Kind::Traverse {
                    ticket: Some(ticket),
                    ..
                } => Some((ticket, attempt.forget_earlier)),
                Kind::Traverse { ticket: None, .. } => None,
                Kind::Page => (!view.issued_pending())
                    .then(|| (view.navigation.native_request(url.clone()), false)),
            },
            Owner::Unannounced { form_post } => match view.navigation.current.as_ref() {
                Some(_) if !view.issued_pending() => {
                    if let Some(visit) = view.bound_page(forest).filter(|_| !form_post) {
                        self.browser.restore(&mut view.navigation, visit)?;
                        view.navigation
                            .pending_ticket()
                            .map(|ticket| (ticket, false))
                    } else if form_post {
                        // A page reports every navigation but a form post before it starts.
                        let ticket = view.navigation.native_request(url.clone());
                        view.navigation.started(ticket);
                        if form_post {
                            view.navigation.mark_form_post(ticket);
                        }
                        Some((ticket, false))
                    } else {
                        None
                    }
                }
                _ => None,
            },
            Owner::Nobody | Owner::Contested(_) => None,
        };
        let committed = match request {
            Some((ticket, forget_earlier)) => {
                self.commit(key, ticket, url, forget_earlier, finished, title, update)?
            }
            None => false,
        };
        let view = self.views.get_mut(&key).expect("a live view");
        if !committed {
            view.screen = Screen::Foreign;
        } else if finished {
            self.maybe_auto_capture(key, update);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn commit(
        &mut self,
        key: ViewKey,
        ticket: LoadTicket,
        url: Url,
        forget_earlier: bool,
        finished: bool,
        title: Option<String>,
        update: &mut Update,
    ) -> Result<bool, Error> {
        let open_before = self.forest()?;
        let visibility = if self.shown == Some(key) {
            Visibility::Selected
        } else {
            Visibility::Hidden
        };
        let view = self.views.get_mut(&key).expect("a live view");
        let arrival = match view.tab_arrival {
            Some((bound, arrival)) if bound == ticket => arrival,
            _ => view.page().map_or(Arrival::Add, Arrival::Replace),
        };
        view.navigation.started(ticket);
        if !self
            .browser
            .commit_load(&mut view.navigation, ticket, url, visibility)?
        {
            return Ok(false);
        }
        view.failure = None;
        view.tab_arrival = None;
        let page = view.page().expect("a commit publishes its page");
        view.slots.bind(page);
        if forget_earlier {
            view.slots.forget_earlier();
        }
        if finished {
            if let Some((_, y)) = view.scroll_after_load.take_if(|(at, _)| *at == page) {
                update.engine.push(EngineEffect::ScrollTo { view: key, y });
            }
        }
        if let (Some(title), Some(document)) = (title, view.navigation.current.as_ref()) {
            self.browser
                .title_for_document(&view.navigation, document, &title)?;
        }
        let continuation = view.path_continuation.take();
        if open_before.visit(page).is_some() && !open_before.is_drawn(page) {
            self.moved_places();
        } else {
            self.touch();
        }
        let forest = self.forest()?;
        self.arrive(&forest, page, arrival);
        if let Some(home) = self.views.get_mut(&key).and_then(|view| view.home.take()) {
            self.settle_in(page, home)?;
        }
        if let Some(cont) = continuation {
            if cont.ticket == ticket && self.shown == Some(key) {
                self.load(
                    Some(key),
                    Arrival::Replace(page),
                    update,
                    |browser, navigation| {
                        browser.navigate(navigation, cont.second, NavigationTarget::ChildOf(page))
                    },
                )?;
            }
        }
        Ok(true)
    }

    fn load(
        &mut self,
        target: Option<ViewKey>,
        arrival: Arrival,
        update: &mut Update,
        request: impl FnOnce(&mut Browser, &mut Navigation) -> anyhow::Result<Url>,
    ) -> Result<ViewKey, Error> {
        let (key, url) = match target.filter(|key| !self.views[key].is_native()) {
            Some(key) => {
                let view = self.views.get_mut(&key).expect("a live view");
                (key, request(&mut self.browser, &mut view.navigation)?)
            }
            None => {
                let mut view = View::default();
                let url = request(&mut self.browser, &mut view.navigation)?;
                self.make_room(update);
                let key = ViewKey(self.next_serial());
                self.views.insert(key, view);
                update.engine.push(EngineEffect::Mount(key));
                (key, url)
            }
        };
        self.finish_load(key, url, arrival, update)?;
        Ok(key)
    }

    fn finish_load(
        &mut self,
        key: ViewKey,
        url: Url,
        arrival: Arrival,
        update: &mut Update,
    ) -> Result<(), Error> {
        let forest = self.forest()?;
        let wish = view_tree(&self.views[&key], &forest)
            .is_some_and(|tree| self.desktop_trees.contains(&tree));
        let view = self.views.get_mut(&key).expect("a live view");
        if view.desktop != wish {
            view.desktop = wish;
            update.engine.push(EngineEffect::Configure {
                view: key,
                desktop: wish,
            });
        }
        let ticket = view
            .navigation
            .pending_ticket()
            .expect("a load was requested");
        view.tab_arrival = Some((ticket, arrival));
        self.issue(key, Kind::Load(ticket), Operation::LoadUrl(url), update);
        Ok(())
    }

    fn issue(&mut self, key: ViewKey, kind: Kind, operation: Operation, update: &mut Update) {
        let id = self.next_serial();
        let url = match &operation {
            Operation::LoadUrl(url) => url.clone(),
            Operation::Traverse { expected, index } => expected.entries()[*index].clone(),
            Operation::Reload { expected } => expected.clone(),
        };
        let view = self.views.get_mut(&key).expect("a live view");
        view.begin(Attempt::issued(id, kind, url));
        update.engine.push(EngineEffect::Issue {
            view: key,
            id,
            operation,
        });
    }

    fn show(&mut self, key: ViewKey, update: &mut Update) {
        self.suggested = None;
        if self.shown == Some(key) {
            return;
        }
        if let Some(old) = self.shown {
            if let Some(view) = self.views.get_mut(&old) {
                view.path_continuation = None;
            }
        }
        let at = self.next_serial();
        self.views.get_mut(&key).expect("a live view").shown_at = at;
        self.shown = Some(key);
        update.engine.push(EngineEffect::Show(key));
    }

    /// Retires views before a new one mounts, so the host never holds more than the cap.
    fn make_room(&mut self, update: &mut Update) {
        while self.views.len() >= self.live_limit && self.retire_least_recent(None, update) {}
    }

    fn retire_beyond_limit(&mut self, update: &mut Update) {
        while self.views.len() > self.live_limit && self.retire_least_recent(self.shown, update) {}
    }

    /// Retires the view other than `keep` that holds no page, else the least recently shown.
    fn retire_least_recent(&mut self, keep: Option<ViewKey>, update: &mut Update) -> bool {
        let Some(key) = self
            .views
            .iter()
            .filter(|(&key, _)| Some(key) != keep)
            .min_by_key(|(_, view)| (view.holds_a_page(), view.shown_at))
            .map(|(&key, _)| key)
        else {
            return false;
        };
        self.views.remove(&key);
        if self.shown == Some(key) {
            self.shown = None;
        }
        update.engine.push(EngineEffect::Retire(key));
        true
    }

    /// Gives a page its tab. A tab that is new shows, even in a folded tree.
    fn arrive(&mut self, forest: &ForestProjection, page: VisitId, arrival: Arrival) {
        if self.tabs.arrive(forest, page, arrival) {
            let tree = forest.tree_of(page).expect("a tab belongs to a tree");
            self.pane.unfold(tree);
            self.pane.reveal(tree);
        }
    }

    /// The shown view and its page, which an error page can cover.
    fn shown_page(&self) -> Option<(ViewKey, VisitId)> {
        let view = self.shown?;
        Some((view, self.views.get(&view)?.page()?))
    }

    /// Where the reader stands in the forest: at the page on its way, or else at the one shown.
    fn shown_place(&self) -> Option<VisitId> {
        let view = self.views.get(&self.shown?)?;
        view.pending_restore().or_else(|| view.page())
    }

    fn active_document(&self, document: DocumentKey) -> bool {
        self.shown == Some(document.view) && self.shows(document)
    }

    fn shows(&self, document: DocumentKey) -> bool {
        self.views
            .get(&document.view)
            .and_then(|view| view.document(document.view))
            == Some(document)
    }

    fn next_serial(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    fn touch(&mut self) {
        self.revision += 1;
    }

    fn moved_places(&mut self) {
        self.touch();
        self.placed += 1;
        self.library = None;
    }

    fn forest(&mut self) -> Result<Arc<ForestProjection>, Error> {
        if let Some((revision, forest)) = &self.forest {
            if *revision == self.revision {
                return Ok(forest.clone());
            }
        }
        let forest = Arc::new(self.browser.forest(ForestScope::Open)?);
        self.tabs.reconcile(&forest);
        self.forest = Some((self.revision, forest.clone()));
        Ok(forest)
    }

    fn all_forest(&mut self) -> Result<Arc<ForestProjection>, Error> {
        if let Some((revision, forest)) = &self.all_forest {
            if *revision == self.revision {
                return Ok(forest.clone());
            }
        }
        let forest = Arc::new(self.browser.forest(ForestScope::All)?);
        self.all_forest = Some((self.revision, forest.clone()));
        Ok(forest)
    }

    fn frame_now(&mut self) -> Result<Frame, Error> {
        let blocking = self.blocking_state();
        let forest = self.forest()?;
        let open_trees = forest.tabs().len();
        let open_tabs = forest
            .tabs()
            .iter()
            .map(|t| self.tabs.rows(t.id).len())
            .sum();
        let Some(key) = self.shown else {
            return Ok(Frame {
                revision: self.revision,
                open_trees,
                open_tabs,
                theme: self.theme,
                blocking,
                capture_enabled: self.capture_enabled,
                search_engine: self.search_engine().clone(),
                showing: None,
            });
        };
        let view = &self.views[&key];
        let view_page = view.page();
        let opening = view.pending_restore();
        let place = view_page.or(opening);
        let display_forest = if place.is_some_and(|p| forest.visit(p).is_none()) {
            self.all_forest()?
        } else {
            forest.clone()
        };
        let view = &self.views[&key];
        let status = match (view.loading(), view.screen.failed(), &view.screen) {
            (Some(url), _, _) => Status::Loading(url.clone()),
            (_, Some(url), _) => Status::Failed(view.failure_for(url)),
            (_, None, Screen::Committing(committing)) => Status::Loading(committing.url.clone()),
            _ => Status::Ready,
        };
        let document = view.document(key);
        let address = match view.screen {
            Screen::Page if !view.is_native() => view
                .navigation
                .current
                .as_ref()
                .map(|doc| doc.page_url.clone()),
            _ => None,
        };
        let desktop = view.desktop;
        let page = view_page.and_then(|page| display_forest.visit(page));
        let tree = place
            .and_then(|page| display_forest.tree_of(page))
            .and_then(|tree| display_forest.tree(tree));
        let next = page.and_then(|page| {
            let waiting = Waiting::of_at(&display_forest, page.id);
            waiting
                .pages()
                .iter()
                .find(|p| display_forest.is_waiting(p.id))
                .map(|first| NextUp {
                    page: badge(first),
                    waiting: tree.map_or(0, |t| display_forest.tree_waiting(t.id)),
                })
        });
        let (bookmarked, forward_id, has_saved_text) =
            if let Some(page_id) = page.map(|visit| visit.id) {
                let at = (self.revision, page_id);
                if self.page_facts.as_ref().is_none_or(|facts| facts.at != at) {
                    let bookmarked = self.browser.is_bookmarked(page_id)?;
                    let forward = self.browser.forward(&display_forest, page_id)?;
                    let has_saved_text = self.browser.saved_text_id(page_id)?.is_some();
                    self.page_facts = Some(PageFacts {
                        at,
                        bookmarked,
                        forward,
                        has_saved_text,
                    });
                }
                let facts = self.page_facts.as_ref().expect("just populated");
                (facts.bookmarked, facts.forward, facts.has_saved_text)
            } else {
                (false, None, false)
            };
        let forward = forward_id
            .and_then(|id| display_forest.visit(id))
            .map(badge);
        let site_blocking = self.site_blocking_for(address.as_ref());
        Ok(Frame {
            revision: self.revision,
            open_trees,
            open_tabs,
            theme: self.theme,
            blocking,
            capture_enabled: self.capture_enabled,
            search_engine: self.search_engine().clone(),
            showing: Some(Showing {
                view: key,
                document,
                page: page.map(|page| self.pane.named(badge(page))),
                opening,
                address,
                tree: tree.map(|tree| tree_badge(&display_forest, tree, page.map(|page| page.id))),
                next,
                pinned: page.is_some_and(|p| {
                    display_forest.standing(p.id) == Some(crate::browser::Standing::Pinned)
                }),
                can_close_branch: status == Status::Ready
                    && page.is_some_and(|p| forest.current() == Some(p.id))
                    && forest.closable_branch(&HashSet::new()).is_some(),
                pages: tree.map_or(0, |t| display_forest.drawn_pages(t.id)),
                status,
                bookmarked,
                forward,
                desktop,
                site_blocking,
                has_saved_text,
            }),
        })
    }
}

fn is_native_page(forest: &ForestProjection, page: VisitId) -> bool {
    forest
        .visit(page)
        .is_some_and(|p| tab_kind(&p.url) != TabKind::Web)
}

fn view_tree(view: &View, forest: &ForestProjection) -> Option<TreeId> {
    let anchor = view.page().or_else(|| view.navigation.pending_anchor())?;
    forest.tree_of(anchor)
}

fn tree_badge(
    forest: &ForestProjection,
    tree: &TreeSummary,
    reading: Option<VisitId>,
) -> TreeBadge {
    let root = forest.visit(tree.id.root()).expect("a tree has its root");
    let rest = forest::resting_visit(forest, tree, reading);
    TreeBadge {
        id: tree.id,
        name: tree.title.clone(),
        site: naming::site_key(&forest::site_icon(forest, root, rest).url).to_owned(),
    }
}

fn badge(page: &Visit) -> PageBadge {
    PageBadge {
        id: page.id,
        name: match tab_kind(&page.url) {
            TabKind::Web => naming::page_name(&page.title, &page.url),
            TabKind::Note | TabKind::Image => page.title.clone(),
        },
        url: page.url.clone(),
        site: naming::site_key(&page.url).to_owned(),
    }
}

#[cfg(test)]
mod replay;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_lets_the_web_through_and_hands_app_schemes_out() {
        for (url, main_frame, decision) in [
            ("https://example.org/", true, Decision::Proceed),
            ("http://localhost:8080/", true, Decision::Proceed),
            ("mailto:someone@example.org", true, Decision::Outside),
            ("tel:+33100000000", true, Decision::Outside),
            (
                "intent://scan/#Intent;scheme=zxing;package=com.google.zxing.client.android;end",
                true,
                Decision::Outside,
            ),
            ("market://details?id=org.example", true, Decision::Outside),
            ("about:blank", true, Decision::Refuse),
            ("file:///sdcard/secret", true, Decision::Refuse),
            ("canopy:note/hello", true, Decision::Refuse),
            ("CANOPY:image/hello", false, Decision::Refuse),
            ("javascript:alert(1)", true, Decision::Refuse),
            ("chrome-error://chromewebdata/", true, Decision::Refuse),
            ("content://contacts/people", true, Decision::Refuse),
            ("https://", true, Decision::Refuse),
            ("not a url", true, Decision::Refuse),
            ("about:blank", false, Decision::Proceed),
        ] {
            assert_eq!(decide(url, main_frame), decision, "{url}");
        }
    }

    #[test]
    fn a_history_index_must_name_an_entry() {
        let url = Url::parse("https://example.org/").unwrap();
        assert!(EngineHistory::new(vec![url.clone()], 0).is_some());
        assert!(EngineHistory::new(vec![url], 1).is_none());
        assert!(EngineHistory::new(Vec::new(), 0).is_none());
    }

    #[test]
    fn plan_popup_covers_script_link_wait_outside_refuse_and_divergence() {
        let cases = [
            (
                PopupOpener::Script,
                PopupFirst::NotYet,
                PopupPlan::Overlay,
                "script opener always uses overlay before first address",
            ),
            (
                PopupOpener::Script,
                PopupFirst::Address("https://example.org/auth".into()),
                PopupPlan::Overlay,
                "script opener uses overlay even for web address",
            ),
            (
                PopupOpener::Script,
                PopupFirst::TimedOut,
                PopupPlan::Overlay,
                "script opener uses overlay on timeout",
            ),
            (
                PopupOpener::Link {
                    href: Some("https://example.org/article".into()),
                },
                PopupFirst::NotYet,
                PopupPlan::Wait,
                "link opener waits before first address",
            ),
            (
                PopupOpener::Link { href: None },
                PopupFirst::Address("about:blank".into()),
                PopupPlan::Wait,
                "link opener waits on initial about:blank",
            ),
            (
                PopupOpener::Link {
                    href: Some("https://example.org/article".into()),
                },
                PopupFirst::TimedOut,
                PopupPlan::Overlay,
                "link opener falls back to overlay on timeout",
            ),
            (
                PopupOpener::Link {
                    href: Some("https://example.org/share".into()),
                },
                PopupFirst::Address("mailto:hello@example.org".into()),
                PopupPlan::Outside,
                "link opener hands app schemes outside",
            ),
            (
                PopupOpener::Link { href: None },
                PopupFirst::Address("javascript:alert(1)".into()),
                PopupPlan::Refuse,
                "link opener refuses unsafe schemes",
            ),
            (
                PopupOpener::Link {
                    href: Some("https://example.org/article#top".into()),
                },
                PopupFirst::Address("https://example.org/article#section".into()),
                PopupPlan::Child,
                "link opener matching href resource becomes in-place child",
            ),
            (
                PopupOpener::Link {
                    href: Some("https://example.org/login".into()),
                },
                PopupFirst::Address("https://accounts.example.net/oauth".into()),
                PopupPlan::Overlay,
                "anchor opening a different URL stays in overlay",
            ),
            (
                PopupOpener::Link {
                    href: Some("not a valid url".into()),
                },
                PopupFirst::Address("https://example.org/article".into()),
                PopupPlan::Overlay,
                "unparseable href falls back to overlay",
            ),
            (
                PopupOpener::Link { href: None },
                PopupFirst::Address("https://example.org/article".into()),
                PopupPlan::Child,
                "link opener with no href promotes web URL to child",
            ),
        ];
        for (opener, first, expected, why) in cases {
            assert_eq!(plan_popup(opener, first), expected, "{why}");
        }
    }

    #[test]
    fn views_search_engine_persists_across_restart_and_drives_omnibox_and_address() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("forest.sqlite3");

        let mut views = Views::new(Browser::open(&db).unwrap())
            .with_search_engine(SearchEngineStore::load(dir.path()));
        let resumed = views.send(Input::Resume).unwrap();
        assert_eq!(
            resumed.frame.unwrap().search_engine,
            SearchEngine::Preset(SearchPreset::DuckDuckGo)
        );

        let custom = SearchEngine::Custom(
            CustomSearchTemplate::parse("https://search.example.org/find?hl=en&q=%s").unwrap(),
        );
        let updated = views.send(Input::SetSearchEngine(custom.clone())).unwrap();
        assert_eq!(updated.frame.unwrap().search_engine, custom);

        let mut restarted = Views::new(Browser::open(&db).unwrap())
            .with_search_engine(SearchEngineStore::load(dir.path()));
        let restarted_frame = restarted.send(Input::Resume).unwrap().frame.unwrap();
        assert_eq!(restarted_frame.search_engine, custom);

        let omnibox = restarted
            .omnibox(OmniboxQuery {
                text: "rust & trees".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let Some(OmniboxPick::Navigate { url, .. }) = omnibox.default_pick else {
            panic!("expected default navigate pick for search words");
        };
        assert_eq!(
            url.as_str(),
            "https://search.example.org/find?hl=en&q=rust%20%26%20trees"
        );
        assert_eq!(
            omnibox.sections[0].rows[0].subtitle.as_deref(),
            Some("search.example.org")
        );

        let address_omnibox = restarted
            .omnibox(OmniboxQuery {
                text: "example.org".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let search_row = address_omnibox.sections[0]
            .rows
            .iter()
            .find(|row| row.icon == OmniboxIcon::Search)
            .expect("address query also offers a web search row");
        let OmniboxPick::Navigate { url, .. } = &search_row.pick else {
            panic!("expected navigate pick for web search row");
        };
        assert_eq!(
            url.as_str(),
            "https://search.example.org/find?hl=en&q=example.org"
        );

        let addr_update = restarted
            .send(Input::Address {
                text: "canopy browser".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let loaded_url = addr_update
            .engine
            .iter()
            .find_map(|effect| match effect {
                EngineEffect::Issue {
                    operation: Operation::LoadUrl(url),
                    ..
                } => Some(url.as_str()),
                _ => None,
            })
            .expect("address search issues a LoadUrl effect");
        assert_eq!(
            loaded_url,
            "https://search.example.org/find?hl=en&q=canopy%20browser"
        );
    }
}
