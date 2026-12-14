//! Tabs, the tree strip, the palette, menus, the new-tree page, the forest
//! and the saved-text reader, drawn in HTML by a transparent web view over the page.
//!
//! Rust owns the state and every decision: layouts, palette results, intents. The view paints
//! what `view` serializes and reports floating input over IPC. GTK gives the page
//! everything outside the chrome's native hit region.

mod column;
mod days;
mod favicon;
mod feedback;
mod find;
mod forest_pane;
pub use forest_pane::View as ForestView;
pub(crate) mod graph;
mod layer;
mod loading;
mod map_pictures;
mod miniature;
mod page_scale;
mod palette;
mod pinch;
mod pins;
mod sender_logos;
mod session;
mod start;
pub(crate) mod strip;
mod switcher;
mod tab_preview;
pub(crate) mod tabs;
mod tree_card;
mod view;

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::Mutex,
};

use anyhow::{Context, Result};
use serde_json::{json, Value};

use url::Url;
use wry::{
    dpi::{LogicalPosition, LogicalSize},
    http::{header::CONTENT_TYPE, Request, Response},
    Rect, WebView, WebViewBuilder,
};

pub use favicon::{FaviconSource, Favicons};
use layer::{Coverage, EscapeSurface, FocusScope, LayerReport};
use palette::{Group, PaletteItem};
use sender_logos::SenderLogos;

use crate::{
    browser::{
        Capture, Download, ImportedPage, MoveSet, MoveTo, NavigationTarget, PageInTree, SearchHit,
        SessionVerb, TabPlacement, ThemeMode, TreeId, Visit, VisitId, VisitPreview,
    },
    forest::ForestProjection,
    pages::ClickPoint,
    shortcuts::ShortcutSettings,
    window_layout::{ChromeMode, LayoutStamp, Rect as LayoutRect, WindowLayout},
};

const INDEX: &str = include_str!("assets/index.html");
const CSS: &str = include_str!("assets/chrome.css");
const SCRIPT: &str = include_str!("assets/chrome.js");
const INTER: &[u8] = include_bytes!("../../assets/fonts/InterVariable.ttf");

/// The request sequence and rows last sent to the start page.
type ShownPalette = (u64, Vec<(Group, PaletteItem)>);

pub use forest_pane::CanopyLayout;
pub use strip::Reading;
pub use view::{Grouping, MailView};

/// Everything the chrome shows, read from SQLite in one go.
pub struct ChromeFrame {
    pub canopy_layout: CanopyLayout,
    pub panes: Option<crate::pages::PanePair>,
    pub chrome_mode: ChromeMode,
    pub shown: crate::browser::Showings,
    pub mail: crate::mail::Mail,
    pub mail_view: MailView,
    pub mail_settings: crate::ui::mail_settings::MailSettings,
    pub mail_helpers: Vec<crate::mail::helper::DiscoveredHelper>,
    pub bookmarks: Vec<crate::browser::Bookmark>,
    pub forest: ForestProjection,
    /// Waiting pages that already have a live view. Nothing fills it yet: background
    /// loading will, and the chrome then shows those pages as loaded with no other change.
    pub loaded: std::collections::HashSet<VisitId>,
    /// Current documents retained in hidden, previously shown pages.
    pub live: std::collections::HashSet<VisitId>,
    /// Pages the owner can hear now. The chrome keeps each one in reach and marks it.
    pub playing: std::collections::HashSet<VisitId>,
    /// Pages muted by the owner.
    pub muted: std::collections::HashSet<VisitId>,
    /// Open tabs muted at the tree level by the owner.
    pub muted_trees: std::collections::HashSet<TreeId>,
    pub capture_enabled: bool,
    /// Settings → Let agents change trees.
    pub page_windows: bool,
    pub agent_writes: bool,
    pub blocking: crate::pages::BlockingView,
    pub permissions: Vec<crate::permissions::SitePermissions>,
    pub search_engine: crate::address::SearchEngine,
    pub trees_help: bool,
    pub theme: ThemeMode,
    pub declined: std::collections::HashSet<crate::suggest::SuggestionKey>,
    /// Files downloaded from the committed or shown tree, oldest first.
    pub files: Vec<PageFile>,
    /// The shown page and the targets used by the strip.
    pub reading: Option<Reading>,
    /// Where the page on screen is headed before it commits. The chrome shows that page,
    /// or a new tree's tab, as soon as the load is asked for.
    pub pending: Option<crate::browser::PendingTarget>,
    pub page_area: crate::pages::PageArea,
    /// Synced device labels known to the local store, for "On <device>" and "open on" marks.
    pub sync_devices:
        std::collections::HashMap<crate::browser::DeviceId, crate::browser::ledger::SyncDeviceInfo>,
}

fn parse_move_to(to: &Value) -> Option<MoveTo> {
    let id = |key: &str| to[key].as_str()?.parse::<VisitId>().ok();
    Some(match to["kind"].as_str()? {
        "page" => MoveTo::Page(id("id")?),
        "tree" => MoveTo::Tree(TreeId(id("id")?)),
        "own-tree" => MoveTo::OwnTree(match to["place"]["kind"].as_str()? {
            "end" => TabPlacement::End,
            "before" => TabPlacement::Before(TreeId(to["place"]["tree"].as_str()?.parse().ok()?)),
            _ => return None,
        }),
        _ => return None,
    })
}

/// A file downloaded from a page, and whether it is still where it was saved.
pub struct PageFile {
    pub download: Download,
    pub missing: bool,
}

pub use crate::palette::PaletteScope;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaletteSeed {
    Empty,
    CurrentAddress,
}

/// What the chrome asks the browser to do.
#[derive(Clone, Debug, PartialEq)]
pub enum ChromeIntent {
    Mail(crate::mail::MailAsk),
    MailOpened,
    SetMailGrouping(Grouping),
    SetMailGmail(crate::ui::mail_settings::GmailMode),
    ToggleMailHelper {
        name: String,
        enabled: bool,
    },
    RefreshMailHelpers,
    PageScale(crate::pages::PageScaleAction),
    AnswerFormReturn {
        question: u64,
        proceed: bool,
    },
    AnswerPermission {
        id: u64,
        decision: crate::permissions::PermissionDecision,
        remember: bool,
    },
    RevokePermission {
        origin: crate::address::WebOrigin,
        kind: crate::permissions::PermissionKind,
    },
    RevokeOriginPermissions(crate::address::WebOrigin),
    Stop,
    SelectTree(TreeId),
    SelectTab(TreeId),
    RestoreTabRow {
        tree: TreeId,
        page: VisitId,
    },
    PlaceTree {
        tree: TreeId,
        to: crate::browser::Move,
    },
    DeleteTrees(Vec<TreeId>),
    /// Delete a page and every page opened from it; a root deletes its tree.
    DeleteBranch(VisitId),
    UndoDelete(crate::browser::DeleteId),
    ForgetDeleted,
    Dismiss(VisitId),
    SetLater(VisitId, bool),
    DropLater(VisitId),
    Column(crate::ui::ColumnIntent),
    PutAwayBranch(VisitId),
    PutAwayDormant(crate::browser::DormantBatch),
    CloseColumnPage(VisitId, crate::pages::ColumnClose),
    Tidy(crate::browser::TidyScope),
    MoveBranch {
        head: VisitId,
        to: MoveTo,
    },
    Move {
        what: MoveSet,
        to: MoveTo,
    },
    Session(SessionVerb),
    OpenArchive(TreeId),
    SetChromeMode(ChromeMode),
    UndoSettle(crate::pages::SettleUndoId),
    CloseCurrentBranch,
    SettleCurrent,
    /// Name a tree; an empty name goes back to the automatic one.
    RenameTree(TreeId, String),
    SetTreeNote(TreeId, String),
    ContinuePage {
        tree: TreeId,
        page: VisitId,
    },
    OpenPath {
        first: Url,
        second: Url,
    },
    Bookmark {
        action: crate::browser::BookmarkAction,
        editor_token: Option<u64>,
    },
    Decline(crate::suggest::SuggestionKey),
    SetTheme(ThemeMode),
    SetSearchEngine {
        engine: crate::address::SearchEngine,
        revision: u64,
    },
    ImportBookmarksHtml,
    ExportBookmarksHtml,
    ListImportProfiles,
    ImportBrowserProfile {
        browser: crate::import::BrowserKind,
        path: std::path::PathBuf,
    },
    SetCanopyLayout(CanopyLayout),
    ShowTreesHelp(bool),
    Shortcuts(crate::shortcuts::EditorIntent),
    /// Open find on the page on screen.
    OpenFind,
    /// Open the web inspector for the page on screen.
    Inspect,
    /// Open the print dialog for the page on screen.
    Print,
    /// Mute or unmute a page.
    SetPageMuted {
        visit: VisitId,
        muted: bool,
    },
    /// Mute or unmute every page in an open tab.
    SetTreeMuted {
        tree: TreeId,
        muted: bool,
    },
    Quit,
    CancelContinuation,
    Restore(VisitId),
    ShowBeside {
        source: VisitId,
        visit: VisitId,
        target: crate::pages::PaneTarget,
    },
    PlacePage {
        source: VisitId,
        visit: VisitId,
        target: crate::pages::PaneTarget,
    },
    FillPane {
        source: VisitId,
        url: Url,
        target: crate::pages::PaneTarget,
    },
    DetachPane(bool),
    SinglePane,
    RestorePendingStep {
        shown: VisitId,
        target: VisitId,
    },
    Reload,
    /// What Alt+Left does: back to the parent page.
    Back,
    /// What Alt+Right does: the child shown most recently.
    Forward,
    /// Activate a queued page, then open a palette anchored on it once it commits.
    BranchFromQueued(VisitId),
    Navigate {
        url: Url,
        target: NavigationTarget,
    },
    OpenCitation(VisitId),
    ReadCapture(i64),
    ReadCaptures(VisitId),
    /// Load the live page a saved text came from.
    OpenSaved(i64),
    SetCaptureEnabled(bool),
    /// Allow or refuse the `canopy session` commands that change trees.
    SetPageWindows(bool),
    SetAgentWrites(bool),
    SetBlocking(bool),
    SetSiteBlocking {
        document: crate::browser::Document,
        on: bool,
    },
    ClearSiteData {
        categories: crate::pages::SiteDataCategories,
        scope: crate::pages::SiteDataScope,
        token: u64,
    },
    RememberSelection,
    /// Open a downloaded file with the app the desktop uses for it.
    OpenFile(i64),
    /// Open the folder a downloaded file was saved in.
    OpenFileFolder(i64),
    /// Fill one of the saved logins of offer number `offer` into the page.
    FillLogin {
        offer: u64,
        index: usize,
    },
    /// Unlock the password manager that holds the logins.
    UnlockLogins,
    SetPasswordProvider(PasswordChoice),
    /// Answer save offer number `offer`: keep the login, not now, or never for this site.
    AnswerSave {
        offer: u64,
        answer: SaveAnswer,
    },
    Passwords(PasswordsIntent),
    Find {
        session: crate::pages::FindId,
        action: crate::pages::FindAction,
    },
    #[cfg(feature = "sync")]
    Sync(SyncIntent),
}

#[cfg(feature = "sync")]
#[derive(Clone, Debug, PartialEq)]
pub enum SyncIntent {
    SignUp {
        server: Url,
        email: String,
        password: crate::secret::Secret,
        invite: Option<String>,
    },
    SignIn {
        server: Url,
        email: String,
        password: crate::secret::Secret,
    },
    SignOut,
    Unlock {
        password: crate::secret::Secret,
    },
    ChangePassword {
        current: crate::secret::Secret,
        new: crate::secret::Secret,
    },
    MakeRecoveryKey {
        password: crate::secret::Secret,
    },
    Recover {
        server: Url,
        email: String,
        recovery_key: crate::secret::Secret,
        new_password: crate::secret::Secret,
    },
    ResetAccount {
        server: Url,
        email: String,
        code: String,
        new_password: crate::secret::Secret,
    },
    RenameDevice(String),
    RemoveDevice(crate::browser::DeviceId),
    SyncNow,
    DismissNotice,
    CopyRecoveryKey,
}

#[cfg(feature = "sync")]
impl SyncIntent {
    pub fn into_request(self) -> Option<crate::sync::Request> {
        Some(match self {
            Self::SignUp {
                server,
                email,
                password,
                invite,
            } => crate::sync::Request::SignUp {
                server,
                email,
                password,
                invite,
            },
            Self::SignIn {
                server,
                email,
                password,
            } => crate::sync::Request::SignIn {
                server,
                email,
                password,
            },
            Self::SignOut => crate::sync::Request::SignOut,
            Self::Unlock { password } => crate::sync::Request::Unlock { password },
            Self::ChangePassword { current, new } => {
                crate::sync::Request::ChangePassword { current, new }
            }
            Self::MakeRecoveryKey { password } => {
                crate::sync::Request::MakeRecoveryKey { password }
            }
            Self::Recover {
                server,
                email,
                recovery_key,
                new_password,
            } => crate::sync::Request::Recover {
                server,
                email,
                recovery_key,
                new_password,
            },
            Self::ResetAccount {
                server,
                email,
                code,
                new_password,
            } => crate::sync::Request::ResetAccount {
                server,
                email,
                code,
                new_password,
            },
            Self::RenameDevice(name) => crate::sync::Request::RenameDevice(name),
            Self::RemoveDevice(id) => crate::sync::Request::RemoveDevice(id),
            Self::SyncNow => crate::sync::Request::SyncNow,
            Self::DismissNotice => crate::sync::Request::DismissNotice,
            Self::CopyRecoveryKey => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PasswordsIntent {
    Open,
    Close,
    Search(String),
    Reveal(crate::logins::LoginId),
    CopyPassword(crate::logins::LoginId),
    CopyUsername(crate::logins::LoginId),
    Add {
        origin: String,
        username: String,
        password: crate::secret::Secret,
    },
    Update {
        id: crate::logins::LoginId,
        origin: String,
        username: String,
        password: Option<crate::secret::Secret>,
    },
    Delete(crate::logins::LoginId),
    UndoDelete(u64),
    AllowSave(String),
    ExportCsv,
    ImportCsv,
    ConfirmImportCsv(crate::logins::CsvConflictPolicy),
    CancelImportCsv,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PasswordChoice {
    Vault,
    Off,
    Helper(String),
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PasswordActiveMode {
    Vault,
    Off,
    Helper,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SelectedPasswordProvider {
    Vault,
    Off,
    Helper {
        name: String,
        #[serde(rename = "displayName")]
        display_name: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PasswordHelperOption {
    pub name: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PasswordSettingsView {
    #[serde(rename = "activeMode")]
    pub active_mode: PasswordActiveMode,
    #[serde(rename = "activeName")]
    pub active_name: Option<String>,
    pub selected: SelectedPasswordProvider,
    pub helpers: Vec<PasswordHelperOption>,
}

pub use crate::logins::autofill::{Answer as SaveAnswer, SaveOffer};

pub enum Toast {
    Info(String),
    Error(String),
}

pub struct StartContent {
    pub bookmarks: Vec<crate::browser::Bookmark>,
    pub suggestions: Vec<crate::suggest::Suggestion>,
}

/// The side of the browser the chrome talks to: commands, and read-only queries.
pub trait ChromeHost {
    fn dispatch(&self, intent: ChromeIntent);
    fn start_content(&self, forest: &ForestProjection) -> Result<StartContent>;
    fn suggestions(&self, forest: &ForestProjection) -> Result<Vec<crate::suggest::Suggestion>> {
        Ok(self.start_content(forest)?.suggestions)
    }
    fn search(&self, query: &str) -> Result<Vec<SearchHit>>;
    /// Pages from imported browser history.
    fn search_imported(&self, query: &str) -> Result<Vec<ImportedPage>>;
    fn preview(&self, visit: VisitId) -> Result<VisitPreview>;
    /// Gives the keyboard back to the page.
    fn focus_page(&self);
}

pub struct HtmlChrome {
    inner: Rc<Inner>,
}

struct Inner {
    view: WebView,
    container: gtk::Fixed,
    me: Weak<Inner>,
    error_view: RefCell<Option<feedback::ErrorView>>,
    system_dark: Cell<bool>,
    host: RefCell<Option<Weak<dyn ChromeHost>>>,
    _favicons: Rc<Favicons>,
    _logos: Option<Rc<SenderLogos>>,
    ready: Cell<bool>,
    /// Calls made before the view loaded, replayed once it reports ready.
    queue: RefCell<Vec<String>>,
    layout: Cell<WindowLayout>,
    layout_stamp: Cell<LayoutStamp>,
    layer: RefCell<LayerReport>,
    viewport_covered: Cell<bool>,
    nav_seq: Cell<u64>,
    #[cfg(feature = "gui-smoke")]
    applied_input: RefCell<Vec<LayoutRect>>,
    errors: RefCell<feedback::Errors>,
    waiting: RefCell<Option<(VisitId, std::time::Instant, usize)>>,
    /// The find session the bar shows. Escape closes it even before the view reports.
    find: Cell<Option<crate::pages::FindId>>,
    frame: RefCell<Option<ChromeFrame>>,
    frame_revision: Cell<u64>,
    tab_preview_watch: Cell<Option<tab_preview::Watch>>,
    pages: Weak<crate::pages::Pages>,
    switcher: RefCell<switcher::Switcher>,
    map_pictures: RefCell<map_pictures::MapPictures>,
    tab_room: Cell<f64>,
    suggested: RefCell<Vec<crate::suggest::Suggestion>>,
    start: Cell<bool>,
    forest: RefCell<forest_pane::ForestPane>,
    palette_scope: Cell<Option<VisitId>>,
    /// The last palette results, so Enter runs exactly the row the view showed.
    palette: RefCell<Option<ShownPalette>>,
    pinch: gtk::GestureZoom,
}

impl HtmlChrome {
    pub fn mount(container: &gtk::Fixed, favicons: Rc<Favicons>) -> Result<Self> {
        use gtk::prelude::WidgetExt;
        let layout =
            crate::ui::standalone_layout(container.allocated_width(), container.allocated_height());
        Self::mount_inner(
            container,
            favicons,
            None,
            &ShortcutSettings::defaults(),
            layout,
            Weak::new(),
        )
    }

    pub(crate) fn mount_with_mail(
        container: &gtk::Fixed,
        pages: &Rc<crate::pages::Pages>,
        data: &std::path::Path,
        shortcuts: &ShortcutSettings,
        layout: WindowLayout,
    ) -> Result<Self> {
        let logos = Some(SenderLogos::new(pages, data));
        Self::mount_inner(
            container,
            pages.favicons(),
            logos,
            shortcuts,
            layout,
            Rc::downgrade(pages),
        )
    }

    fn mount_inner(
        container: &gtk::Fixed,
        favicons: Rc<Favicons>,
        logos: Option<Rc<SenderLogos>>,
        shortcuts: &ShortcutSettings,
        layout: WindowLayout,
        pages: Weak<crate::pages::Pages>,
    ) -> Result<Self> {
        use wry::WebViewBuilderExtUnix;
        let band = layout.band();

        // Wry requires a Send + Sync handler, but WebKitGTK calls it on the GTK thread.
        let icons = Mutex::new(glib::thread_guard::ThreadGuard::new((
            Rc::downgrade(&favicons),
            logos.as_ref().map(Rc::downgrade),
        )));
        let slot: Rc<RefCell<Weak<Inner>>> = Rc::default();
        let messages = slot.clone();
        let pictures = Mutex::new(glib::thread_guard::ThreadGuard::new(slot.clone()));
        let view = WebViewBuilder::new()
            .with_transparent(true)
            .with_bounds(rect(
                0.,
                0.,
                f64::from(layout.window().width),
                f64::from(band.height.max(1)),
            ))
            .with_custom_protocol("canopy".into(), move |_, request| {
                if request.uri().path().starts_with("/switcher-image/") {
                    let inner = pictures.lock().unwrap().get_ref().borrow().upgrade();
                    return switcher::picture_response(&request, inner.as_deref());
                }
                if request.uri().path().starts_with(tab_preview::IMAGE_PATH) {
                    let inner = pictures.lock().unwrap().get_ref().borrow().upgrade();
                    let pages = inner.and_then(|inner| inner.pages.upgrade());
                    return tab_preview::image_response(&request, pages.as_deref());
                }
                let (favicons, logos) = icons.lock().unwrap().get_ref().clone();
                let inner = pictures.lock().unwrap().get_ref().borrow().upgrade();
                serve(&request, &favicons, logos.as_ref(), inner.as_deref())
            })
            .with_ipc_handler(move |request: Request<String>| {
                let weak = messages.borrow().clone();
                // It can hold a sync password; wiped once handled.
                let body = zeroize::Zeroizing::new(request.into_body());
                // Out of WebKit's callback, so handling may call back into the view.
                glib::idle_add_local_once(move || {
                    if let Some(inner) = weak.upgrade() {
                        inner.message(&body);
                    }
                });
            })
            .with_url("canopy://localhost/index.html")
            .build_gtk(container)
            .context("Could not create the chrome view.")?;
        {
            use webkit2gtk::{HitTestResultExt, WebViewExt};
            use wry::WebViewExtUnix;
            view.webview().connect_context_menu(|_, _, _, hit| {
                !(hit.context_is_editable() || hit.context_is_selection())
            });
        }
        use wry::WebViewExtUnix;
        let pinch = gtk::GestureZoom::new(&view.webview());
        let inner = Rc::new_cyclic(|me| Inner {
            view,
            container: container.clone(),
            me: me.clone(),
            error_view: RefCell::new(None),
            system_dark: Cell::new(true),
            host: RefCell::new(None),
            _favicons: favicons.clone(),
            _logos: logos.clone(),
            ready: Cell::new(false),
            queue: RefCell::new(Vec::new()),
            layout: Cell::new(layout),
            layout_stamp: Cell::default(),
            layer: RefCell::default(),
            viewport_covered: Cell::new(false),
            nav_seq: Cell::new(0),
            #[cfg(feature = "gui-smoke")]
            applied_input: RefCell::default(),
            errors: RefCell::new(feedback::Errors::default()),
            waiting: RefCell::new(None),
            find: Cell::new(None),
            frame: RefCell::new(None),
            frame_revision: Cell::new(0),
            tab_preview_watch: Cell::new(None),
            pages,
            switcher: RefCell::default(),
            map_pictures: RefCell::default(),
            tab_room: Cell::new(0.),
            suggested: RefCell::new(Vec::new()),
            start: Cell::new(false),
            forest: RefCell::new(forest_pane::ForestPane::default()),
            palette_scope: Cell::new(None),
            palette: RefCell::new(None),
            pinch,
        });
        {
            use gtk::prelude::*;
            use wry::WebViewExtUnix;
            let weak = Rc::downgrade(&inner);
            inner
                .view
                .webview()
                .connect_query_tooltip(move |view, _, _, _, _| {
                    if weak
                        .upgrade()
                        .is_some_and(|inner| inner.layer.borrow().escape.is_some())
                    {
                        // WebKit caches title text on pointer motion, before a menu may open.
                        view.stop_signal_emission_by_name("query-tooltip");
                    }
                    false
                });
        }
        {
            use gtk::prelude::WidgetExt;
            let weak = Rc::downgrade(&inner);
            inner.view.webview().connect_map(move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.apply_bounds();
                }
            });
        }
        inner.call(
            "layout",
            &[view::layout_value(layout, inner.layout_stamp.get())],
        );
        inner.call("shortcuts", &[view::shortcuts(shortcuts.presentation())]);
        pinch::connect(&inner);
        *slot.borrow_mut() = Rc::downgrade(&inner);
        let weak = Rc::downgrade(&inner);
        favicons.connect_changed(move |url, revision| {
            if let Some(inner) = weak.upgrade() {
                inner.call("icons", &[json!(url), json!(revision)]);
            }
        });
        if let Some(logos) = logos {
            let weak = Rc::downgrade(&inner);
            logos.connect_changed(move |sites| {
                if let Some(inner) = weak.upgrade() {
                    inner.call("icons", &[Value::Null, Value::Null, json!(sites)]);
                }
            });
        }
        Ok(Self { inner })
    }

    /// Connects the browser the chrome sends its intents and queries to.
    pub fn attach(&self, host: Weak<dyn ChromeHost>) {
        *self.inner.host.borrow_mut() = Some(host);
    }

    pub(crate) fn present_shortcuts(
        &self,
        presentation: crate::shortcuts::Presentation,
        update: crate::shortcuts::EditorUpdate,
    ) {
        use crate::shortcuts::EditorUpdate;
        let inner = &self.inner;
        if update == EditorUpdate::Open {
            inner.finish_switcher(false);
            inner.cover_window();
            let _ = inner.view.focus();
        }
        let mut value = view::shortcuts(presentation);
        value["returnFocus"] = json!(matches!(update, EditorUpdate::Close { return_focus: true }));
        inner.call("shortcuts", &[value]);
    }

    pub fn present(&self, mut frame: ChromeFrame) {
        let inner = &self.inner;
        let committed = frame.forest.current();
        // A settled tree's page waits for its tree to reopen at commit; drawn earlier, it
        // would be current with no tab to stand under.
        if let Some(crate::browser::PendingTarget::Visit(visit)) = &frame.pending {
            let tree = frame.forest.tree_of(*visit);
            if frame.forest.tabs().iter().any(|t| Some(t.id) == tree) {
                frame.forest.show_current(*visit);
            }
        }
        let mut value = view::frame(
            &frame,
            &inner.suggested.borrow(),
            inner.layout.get(),
            view::Surfaces {
                start: inner.start.get(),
                palette: inner.palette_scope.get(),
            },
        );
        value["tabFit"] = tabs::layout(&frame.forest, inner.tab_room.get(), inner.start.get());
        // The page the window really shows, while `current` may already name the one opening.
        value["committed"] = json!(committed.map(|id| id.to_string()));
        value["unpaired"] = json!(inner.pages.upgrade().and_then(|p| p.unpaired_position()));
        let removed_trees: Vec<_> = inner
            .frame
            .borrow()
            .as_ref()
            .into_iter()
            .flat_map(|previous| previous.forest.trees())
            .filter(|tree| frame.forest.tree(tree.id).is_none())
            .map(|tree| tree.id.root().to_string())
            .collect();
        if !removed_trees.is_empty() {
            inner.call("forgetColumnFolds", &[json!([]), json!(removed_trees)]);
        }
        let reply = inner.forest.borrow_mut().present(&frame);
        inner.frame_revision.set(inner.frame_revision.get() + 1);
        if let Some(preview) = inner.tab_preview(&frame) {
            value["tabPreview"] = preview;
        }
        let covered = frame.page_area.is_veiled();
        if inner.viewport_covered.replace(covered) != covered {
            inner.apply_bounds();
        }
        value["navSeq"] = json!(inner.nav_seq.get());
        inner.call("present", &[value]);
        inner.forest_reply(reply);
        inner.switcher_frame_changed(&frame);
        *inner.frame.borrow_mut() = Some(frame);
        inner.present_error();
    }

    /// Sizes a chrome view mounted without a page window.
    pub fn resize(&self, width: f64, height: f64) {
        let layout = crate::ui::standalone_layout(width.round() as i32, height.round() as i32);
        let stamp = self.inner.layout_stamp.get();
        self.set_layout(
            layout,
            LayoutStamp {
                id: stamp.id.wrapping_add(1),
                ..stamp
            },
        );
    }

    pub(crate) fn set_layout(&self, layout: WindowLayout, stamp: LayoutStamp) {
        use gtk::prelude::WidgetExt;
        use wry::WebViewExtUnix;
        let inner = &self.inner;
        let previous = inner.layout.replace(layout);
        inner.layout_stamp.set(stamp);
        if previous.fullscreen() != layout.fullscreen() {
            if layout.fullscreen() {
                inner.finish_switcher(false);
            }
            inner.view.webview().set_visible(!layout.fullscreen());
        }
        inner.apply_bounds();
        inner.call("layout", &[view::layout_value(layout, stamp)]);
        if previous.window() != layout.window() || previous.content() != layout.content() {
            inner.relayout_switcher();
            inner.present_error();
        }
        if previous.window().width != layout.window().width
            || previous.shows_column_button() != layout.shows_column_button()
        {
            if let Some(frame) = inner.frame.borrow().as_ref() {
                inner.call("strip", &[view::strip(frame, layout)]);
                inner.call("session", &[session::value(frame, layout.window().width)]);
            }
        }
    }

    pub fn open_palette(&self, scope: PaletteScope, seed: PaletteSeed) {
        let inner = &self.inner;
        let text = match seed {
            PaletteSeed::Empty => String::new(),
            PaletteSeed::CurrentAddress => inner
                .frame
                .borrow()
                .as_ref()
                .and_then(|frame| frame.forest.current().and_then(|id| frame.forest.visit(id)))
                .map(|visit| visit.url.to_string())
                .unwrap_or_default(),
        };
        let scope = match scope {
            PaletteScope::NewTree => Value::Null,
            PaletteScope::From(id) => json!(id.to_string()),
        };
        use gtk::prelude::WidgetExt;
        use wry::WebViewExtUnix;
        let from_chrome = inner.view.webview().has_focus();
        inner.call(
            "openPalette",
            &[json!({ "scope": scope, "text": text, "fromChrome": from_chrome })],
        );
        let _ = inner.view.focus();
    }

    pub fn tab(&self, index: usize) -> Option<TreeId> {
        self.inner.call("tabSelected", &[]);
        self.inner
            .frame
            .borrow()
            .as_ref()?
            .forest
            .tabs()
            .get(index)
            .map(|t| t.id)
    }

    pub(crate) fn current_page(&self) -> Option<VisitId> {
        self.inner.frame.borrow().as_ref()?.forest.current()
    }

    pub fn current_tree(&self) -> Option<TreeId> {
        let frame = self.inner.frame.borrow();
        let forest = &frame.as_ref()?.forest;
        forest.current().and_then(|id| forest.tree_of(id))
    }

    pub fn form_return(&self, open: Option<u64>) {
        self.inner.call("formReturn", &[json!(open)]);
        if open.is_some() {
            let _ = self.inner.view.focus();
        }
    }

    pub fn permission_prompt(&self, prompt: Option<&crate::permissions::PermissionPrompt>) {
        let value = prompt.map_or(Value::Null, |prompt| {
            let requesting_domain = match &prompt.kind {
                crate::permissions::PermissionRequestKind::WebsiteDataAccess {
                    requesting_domain,
                    ..
                } => Some(requesting_domain.as_str()),
                _ => None,
            };
            json!({
                "id": prompt.id,
                "origin": prompt.origin.as_str(),
                "site": prompt.prompt_subject(),
                "kind": prompt.kind.as_str(),
                "action": prompt.prompt_action(),
                "canRemember": prompt.can_remember(),
                "requestingDomain": requesting_domain,
            })
        });
        self.inner.call("permissionPrompt", &[value]);
    }

    pub(crate) fn start_open(&self) -> bool {
        self.inner.start.get()
    }

    pub fn forest_open(&self) -> bool {
        self.inner.forest.borrow().is_open()
    }
    /// The forest shows a delete's Undo while it is open; otherwise a toast does.
    pub(crate) fn deleted(
        &self,
        id: Option<crate::browser::DeleteId>,
        text: String,
        visits: &[VisitId],
    ) {
        if !visits.is_empty() {
            let removed: Vec<_> = visits.iter().map(ToString::to_string).collect();
            self.inner
                .call("forgetColumnFolds", &[json!(removed), json!([])]);
        }
        if self.forest_open() {
            self.inner.forest.borrow_mut().deleted(id, text);
        } else if let Some(id) = id {
            self.inner.call(
                "toast",
                &[json!("deleted"), json!(text), json!(id.to_string())],
            );
        }
    }
    pub fn rerank_suggestions(&self, forest: &crate::forest::ForestProjection) {
        if let Some(host) = self.inner.host() {
            *self.inner.suggested.borrow_mut() = host.suggestions(forest).unwrap_or_default();
            self.inner.palette.borrow_mut().take();
        }
    }
    pub(crate) fn close_current(&self, intent: ChromeIntent) {
        let surface = self.inner.layer.borrow().escape;
        match surface {
            None => {
                if let Some(host) = self.inner.host() {
                    host.dispatch(intent);
                    host.focus_page();
                }
            }
            Some(surface) => self.inner.call("escape", &[json!(surface.name())]),
        }
    }

    pub(crate) fn focus_column(&self, keyboard: bool) {
        self.inner.layer.borrow_mut().focus = FocusScope::Column;
        let _ = self.inner.view.focus();
        self.inner.call("focusColumn", &[json!(keyboard)]);
    }

    pub(crate) fn column_focused(&self) -> bool {
        use gtk::prelude::WidgetExt;
        self.native().has_focus() && self.inner.layer.borrow().focus == FocusScope::Column
    }

    pub(crate) fn page_press(&self) {
        if matches!(
            self.inner.layer.borrow().escape,
            Some(EscapeSurface::Popover | EscapeSurface::TabPreview | EscapeSurface::Sidebar)
        ) || self
            .inner
            .tab_preview_watch
            .get()
            .is_some_and(tab_preview::Watch::active)
        {
            self.inner.call("pagePress", &[]);
        }
    }

    pub(crate) fn pointer_left_window(&self) {
        self.inner.call("tabPreviewPointerLeftWindow", &[]);
    }

    pub(crate) fn pointer_left_chrome(&self) {
        self.inner.call("tabPreviewPointerLeftChrome", &[]);
    }

    pub fn uncover(&self) {
        let _ = self.evaluate("uncover()");
    }

    pub fn leave_for_page(&self) {
        let seq = self.inner.nav_seq.get() + 1;
        self.inner.nav_seq.set(seq);
        self.inner.call("leaveForPage", &[json!(seq)]);
    }

    pub fn new_tree(&self) {
        self.inner.call("newTree", &[]);
        let _ = self.inner.view.focus();
    }

    pub fn toggle_forest(&self, view: ForestView) {
        use gtk::prelude::WidgetExt;
        use wry::WebViewExtUnix;
        let from_chrome = self.inner.view.webview().has_focus();
        self.inner
            .call("toggleForest", &[json!(view.name()), json!(from_chrome)]);
    }

    pub fn open_archive(&self, tree: TreeId) {
        use gtk::prelude::WidgetExt;
        use wry::WebViewExtUnix;
        if self.inner.forest.borrow().is_open() {
            let reply = self
                .inner
                .frame
                .borrow()
                .as_ref()
                .map(|frame| self.inner.forest.borrow_mut().open_archive(tree, frame));
            if let Some(reply) = reply {
                self.inner.forest_reply(reply);
            }
            return;
        }
        self.inner.forest.borrow_mut().queue_archive_focus(tree);
        let from_chrome = self.inner.view.webview().has_focus();
        self.inner.call(
            "toggleForest",
            &[json!(ForestView::Canopy.name()), json!(from_chrome)],
        );
    }

    /// Offers these saved accounts for the sign-in fields on the page. No account takes
    /// the offer away. `offer` comes back with the choice, so a choice made on an offer
    /// that has since been replaced can be told apart.
    pub fn offer_logins(&self, offer: u64, usernames: &[&str]) {
        self.inner
            .call("logins", &[json!({ "offer": offer, "names": usernames })]);
    }

    /// Offers to save the login the user just signed in with, or to update its saved
    /// password. `None` takes the offer away.
    pub fn offer_save(&self, offer: Option<&SaveOffer>) {
        let value = offer.map_or(Value::Null, |offer| {
            json!({ "offer": offer.id, "site": offer.site, "username": offer.username, "update": offer.update, "keeper": offer.keeper })
        });
        self.inner.call("saveLogin", &[value]);
    }

    /// Says that `keeper` has to be unlocked before it can offer the page its logins, or,
    /// with `None`, that it no longer has to.
    pub fn logins_locked(&self, keeper: Option<&str>) {
        self.inner.call("loginsLocked", &[json!(keeper)]);
    }

    pub(crate) fn password_settings(&self, view: &PasswordSettingsView) {
        self.inner.call("passwordSettings", &[json!(view)]);
    }

    pub(crate) fn passwords_state(&self, value: Value) {
        self.inner.call("passwords", &[value]);
    }

    pub(crate) fn import_profiles(&self, value: Value) {
        self.inner.call("importProfiles", &[value]);
    }

    pub(crate) fn passwords_revealed(
        &self,
        id: crate::logins::LoginId,
        secret: &crate::secret::Secret,
    ) {
        if !self.inner.ready.get() {
            return;
        }
        let Ok(encoded) = serde_json::to_string(secret.expose()) else {
            return;
        };
        let encoded = zeroize::Zeroizing::new(encoded);
        let script = zeroize::Zeroizing::new(format!(
            "canopy.passwordsRevealed({}, {})",
            id.value(),
            *encoded
        ));
        let _ = self.inner.view.evaluate_script(&script);
    }

    pub(crate) fn passwords_form_reply(&self, ok: bool, field: Option<&str>, error: Option<&str>) {
        self.inner.call(
            "passwordsFormReply",
            &[json!({ "ok": ok, "field": field, "error": error })],
        );
    }

    pub(crate) fn login_removed(&self, token: u64, text: String) {
        self.inner.call(
            "toast",
            &[json!("login-removed"), json!(text), json!(token)],
        );
    }

    #[cfg(feature = "sync")]
    pub(crate) fn sync_status(&self, status: &crate::sync::Status) {
        self.inner.call("syncStatus", &[sync_status_value(status)]);
    }

    /// Fills the only offered login, or opens the list when there are several.
    pub fn fill_login(&self) {
        self.inner.call("fillLogin", &[]);
    }

    pub fn queued(&self, child: VisitId, from: Option<ClickPoint>) {
        self.inner.call(
            "queued",
            &[json!({ "id": child.to_string(), "from": from.map(|p| [p.x, p.y]) })],
        );
    }

    pub fn waiting(&self, parent: VisitId, child: VisitId, label: &str) {
        if self
            .inner
            .frame
            .borrow()
            .as_ref()
            .and_then(|f| f.forest.current())
            != Some(parent)
        {
            return;
        }
        let now = std::time::Instant::now();
        let mut waiting = self.inner.waiting.borrow_mut();
        let count = waiting
            .as_ref()
            .filter(|(id, at, _)| *id == parent && now.duration_since(*at).as_millis() < 2600)
            .map_or(1, |(_, _, count)| count + 1);
        *waiting = Some((parent, now, count));
        let text = if count == 1 {
            format!("Waiting · {label}")
        } else {
            format!("{count} waiting from this page")
        };
        drop(waiting);
        self.inner
            .call("waiting", &[json!(text), json!(child.to_string())]);
    }

    pub(crate) fn settled(&self, notice: crate::pages::SettleNotice) {
        self.inner.call(
            "toast",
            &[
                json!("settled"),
                json!(notice.message),
                json!(notice.id.wire_id()),
            ],
        );
    }

    pub fn edit_bookmark(&self, bookmark: &crate::browser::Bookmark) {
        self.inner
            .call("editBookmark", &[view::bookmark_value(bookmark)]);
        let _ = self.inner.view.focus();
    }

    pub fn bookmark_reply(&self, reply: Value) {
        self.inner.call("bookmarkReply", &[reply]);
    }

    pub fn bookmark_removed(&self, id: crate::browser::BookmarkUndoId, text: String) {
        self.inner.call(
            "toast",
            &[json!("bookmark-removed"), json!(text), json!(id.wire_id())],
        );
    }

    pub fn toast(&self, toast: Toast) {
        let (kind, text) = match toast {
            Toast::Info(text) => ("info", text),
            Toast::Error(text) => ("error", text),
        };
        if kind == "error" {
            self.inner.report_text(&text);
        } else {
            self.inner.call("toast", &[json!(kind), json!(text)]);
        }
    }

    pub fn site_data_result(&self, token: u64, ok: bool, message: &str) {
        self.inner.call(
            "siteDataResult",
            &[json!({ "token": token, "ok": ok, "message": message })],
        );
    }

    pub fn search_engine_result(
        &self,
        ok: bool,
        engine: Option<&crate::address::SearchEngine>,
        error: Option<&str>,
        revision: u64,
    ) {
        self.inner.call(
            "searchEngineResult",
            &[json!({
                "ok": ok,
                "engine": engine.map(view::search_engine_value),
                "error": error,
                "revision": revision,
            })],
        );
    }

    pub fn show_trees_help(&self) {
        self.inner.call("showTreesHelp", &[]);
    }

    /// F6 moves keyboard focus between the page and the current node.
    pub fn toggle_focus(&self) {
        self.inner.call("toggleFocus", &[]);
    }

    /// Closes the topmost chrome surface. Returns false when there was none, so the page
    /// can have the key.
    pub fn escape(&self) -> bool {
        use gtk::prelude::WidgetExt;
        use wry::WebViewExtUnix;
        let surface = self.inner.layer.borrow().escape;
        if let Some(surface) = surface.filter(|&kind| kind != EscapeSurface::Shortcuts) {
            if surface == EscapeSurface::Overlay {
                if let Some(frame) = self.inner.frame.borrow().as_ref() {
                    let reply = self
                        .inner
                        .forest
                        .borrow_mut()
                        .input(forest_pane::Input::Escape, frame);
                    match reply {
                        forest_pane::Reply::Show(value) => {
                            self.inner.call("forest", &[value, json!(true)]);
                            return true;
                        }
                        forest_pane::Reply::Unchanged => {}
                        reply => {
                            self.inner.forest_reply(reply);
                            return true;
                        }
                    }
                }
            }
            self.inner.call("escape", &[json!(surface.name())]);
            return true;
        }
        if let Some(session) = self.inner.find.get() {
            // Closed now, not after a round trip through the view, so a quick Ctrl+F opens anew.
            if let Some(host) = self.inner.host() {
                host.dispatch(ChromeIntent::Find {
                    session,
                    action: crate::pages::FindAction::Close,
                });
            }
            return true;
        }
        let focused = self.inner.view.webview().has_focus()
            || self
                .inner
                .error_view
                .borrow()
                .as_ref()
                .is_some_and(|v| v.view.webview().has_focus());
        if focused && self.inner.errors.borrow().showing() {
            self.inner.errors.borrow_mut().act("dismiss");
            self.inner.errors_changed();
            return true;
        }
        false
    }

    /// Shows one saved text in the reader.
    pub fn read(&self, capture: &Capture, visit: &Visit, forest: &ForestProjection) {
        self.inner
            .call("reader", &[view::capture(capture, visit, forest)]);
        let _ = self.inner.view.focus();
    }

    /// Lets the user pick one of several saved texts for a page.
    pub fn choose(&self, captures: &[Capture]) {
        self.inner.call("readerList", &[view::captures(captures)]);
        let _ = self.inner.view.focus();
    }

    /// Whether `system` resolves to dark, from the desktop's preference.
    pub fn set_system_dark(&self, dark: bool) {
        self.inner.system_dark.set(dark);
        self.inner.call("systemDark", &[json!(dark)]);
        self.inner.present_error();
    }

    /// Puts the chrome back above the page, after the page moved or took focus.
    pub fn raise(&self) {
        self.inner.raise();
    }

    /// Runs `script` in the chrome view. For tests.
    pub fn evaluate(&self, script: &str) -> Result<()> {
        self.inner.view.evaluate_script(script)?;
        Ok(())
    }

    /// The chrome's WebKit view.
    pub fn native(&self) -> webkit2gtk::WebView {
        use wry::WebViewExtUnix;
        self.inner.view.webview()
    }

    /// Whether the chrome's own web content runs confined.
    pub fn sandbox_enabled(&self) -> bool {
        use webkit2gtk::{WebContextExt, WebViewExt};
        self.native()
            .context()
            .is_some_and(|c| c.is_sandbox_enabled())
    }

    /// The error toast lives in its own small native view. For tests.
    pub fn error_native(&self) -> Option<webkit2gtk::WebView> {
        use wry::WebViewExtUnix;
        self.inner
            .error_view
            .borrow()
            .as_ref()
            .map(|v| v.view.webview())
    }

    #[cfg(feature = "gui-smoke")]
    pub fn applied_input(&self) -> ChromeInput {
        use gtk::prelude::WidgetExt;
        let allocation = self.native().allocation();
        ChromeInput {
            allocation: LayoutRect {
                x: allocation.x(),
                y: allocation.y(),
                width: allocation.width(),
                height: allocation.height(),
            },
            input: self.inner.applied_input.borrow().clone(),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.inner.ready.get()
    }
}

#[cfg(feature = "gui-smoke")]
pub struct ChromeInput {
    pub allocation: LayoutRect,
    pub input: Vec<LayoutRect>,
}

#[cfg(feature = "gui-smoke")]
impl ChromeInput {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.input.iter().any(|rect| {
            (rect.x..rect.x + rect.width).contains(&x)
                && (rect.y..rect.y + rect.height).contains(&y)
        })
    }
}

impl Inner {
    fn tab_preview(&self, frame: &ChromeFrame) -> Option<Value> {
        self.tab_preview_watch.get()?.answer(
            frame,
            self.frame_revision.get(),
            self.start.get(),
            self.layout.get().fullscreen(),
            self.pages.upgrade().as_deref(),
        )
    }

    fn call(&self, function: &str, arguments: &[Value]) {
        let arguments: Vec<String> = arguments.iter().map(Value::to_string).collect();
        let script = format!("canopy.{function}({})", arguments.join(","));
        if self.ready.get() {
            let _ = self.view.evaluate_script(&script);
        } else {
            self.queue.borrow_mut().push(script);
        }
    }

    fn cover_window(&self) {
        self.layer.borrow_mut().coverage = Coverage::Window;
        self.apply_bounds();
    }

    fn apply_bounds(&self) {
        use gtk::{
            cairo::{RectangleInt, Region},
            prelude::WidgetExt,
        };
        use wry::WebViewExtUnix;

        let layout = self.layout.get();
        let region = Region::create();
        let union = |r: LayoutRect| {
            let _ = region.union_rectangle(&RectangleInt::new(r.x, r.y, r.width, r.height));
        };
        let native = self.view.webview();
        let window = layout.window();
        if !layout.fullscreen() {
            let layer = self.layer.borrow();
            let height =
                if self.viewport_covered.get() || matches!(layer.coverage, Coverage::Window) {
                    union(window);
                    window.height
                } else if let Coverage::Floating {
                    input,
                    paint_bottom,
                } = &layer.coverage
                {
                    let mut height = layout.band().height;
                    union(layout.band());
                    if let Some(column) = layout.column() {
                        union(column);
                        height = window.height;
                    }
                    if layer.layout_id == self.layout_stamp.get().id {
                        height = height.max(*paint_bottom);
                        for &rect in input {
                            union(rect);
                            height = height.max(rect.y + rect.height);
                        }
                    }
                    height.max(1)
                } else {
                    unreachable!()
                };
            drop(layer);
            if native.size_request() != (window.width, height) {
                native.set_size_request(window.width, height);
            }
            // Wry's bounds setter only recognizes a GtkFixed by its exact type name.
            let allocation = gtk::Allocation::new(0, 0, window.width, height);
            if native.allocation() != allocation {
                native.size_allocate(&allocation);
            }
        }
        if let Some(window) = native.window() {
            window.input_shape_combine_region(&region, 0, 0);
            #[cfg(feature = "gui-smoke")]
            {
                *self.applied_input.borrow_mut() = (0..region.num_rectangles())
                    .map(|i| {
                        let r = region.rectangle(i);
                        LayoutRect {
                            x: r.x(),
                            y: r.y(),
                            width: r.width(),
                            height: r.height(),
                        }
                    })
                    .collect();
            }
        }
        self.raise();
    }

    /// Keeps the chrome's window above the page's. WebKit can restack the page's window
    /// (on focus, on reallocation), and input then reaches the page through the chrome.
    fn raise(&self) {
        use wry::WebViewExtUnix;
        if let Some(window) = gtk::prelude::WidgetExt::window(&self.view.webview()) {
            window.raise();
        }
        if let Some(error) = self.error_view.borrow().as_ref() {
            self.place_error(error);
        }
    }

    fn host(&self) -> Option<Rc<dyn ChromeHost>> {
        self.host.borrow().as_ref()?.upgrade()
    }

    fn report_text(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.errors.borrow_mut().push(text);
        self.errors_changed();
    }

    fn present_error(&self) {
        if let Some(error) = self.error_view.borrow().as_ref().filter(|v| v.ready.get()) {
            let mode = self
                .frame
                .borrow()
                .as_ref()
                .map_or(ThemeMode::Dark, |f| f.theme);
            let dark =
                mode == ThemeMode::Dark || (mode == ThemeMode::System && self.system_dark.get());
            let _ = error.view.evaluate_script(&format!(
                "canopy.present({}, {}, {})",
                self.errors.borrow().value()["toast"],
                self.layout.get().content().width,
                dark
            ));
        }
    }

    fn place_error(&self, error: &feedback::ErrorView) {
        let layout = self.layout.get();
        error.bounds(
            layout.content(),
            self.errors.borrow().showing() && !layout.fullscreen(),
        );
    }

    fn errors_changed(&self) {
        if self.errors.borrow().showing() && self.error_view.borrow().is_none() {
            match feedback::ErrorView::new(&self.container, self.me.clone()) {
                Ok(view) => *self.error_view.borrow_mut() = Some(view),
                Err(error) => eprintln!("Could not create the error view: {error}"),
            }
        }
        self.call("errors", &[self.errors.borrow().value()]);
        self.present_error();
        if let Some(error) = self.error_view.borrow().as_ref() {
            self.place_error(error);
        }
    }

    fn report(&self, error: anyhow::Error) {
        self.report_text(&error.to_string());
    }

    fn message(self: &Rc<Self>, body: &str) {
        if let Err(error) = self.handle(body) {
            self.report(error);
        }
    }

    fn forest_reply(&self, reply: forest_pane::Reply) {
        match reply {
            forest_pane::Reply::Unchanged => {}
            forest_pane::Reply::Act(intent) => {
                if let Some(host) = self.host() {
                    host.dispatch(intent);
                }
            }
            forest_pane::Reply::Go(intent) => {
                self.call("navigated", &[]);
                if let Some(host) = self.host() {
                    host.dispatch(intent);
                    if !self.viewport_covered.get() {
                        host.focus_page();
                    }
                }
            }
            forest_pane::Reply::Return => {
                self.call("navigated", &[]);
                if let Some(host) = self.host() {
                    host.focus_page();
                }
            }
            forest_pane::Reply::Close => self.call("escape", &[json!("overlay")]),
            forest_pane::Reply::Show(value) => self.call("forest", &[value]),
        }
    }

    fn handle(self: &Rc<Self>, body: &str) -> Result<()> {
        let mut message: Value = serde_json::from_str(body)?;
        let kind = message["t"].as_str().unwrap_or_default().to_owned();
        match kind.as_str() {
            "ready" => {
                self.ready.set(true);
                let queued = std::mem::take(&mut *self.queue.borrow_mut());
                for script in queued {
                    self.view.evaluate_script(&script)?;
                }
            }
            "branch-move-choices" | "page-move-choices" => {
                if let Some((request, what)) = parse_move_choices_request(&kind, &message) {
                    let reply = self
                        .frame
                        .borrow()
                        .as_ref()
                        .map(|frame| move_choices_reply(&frame.forest, request, what));
                    if let Some(reply) = reply {
                        self.call("branchMoveChoices", &[reply]);
                    }
                }
            }
            "paletteScope" => {
                self.palette_scope
                    .set(message["id"].as_str().map(str::parse).transpose()?);
            }
            "tree" => {
                let tree = TreeId(message["tree"].as_str().context("Missing tree")?.parse()?);
                let act = tree_card::Act::parse(message["act"].as_str().unwrap_or_default())
                    .context("Unknown tree action")?;
                let intent = {
                    let frame = self.frame.borrow();
                    frame
                        .as_ref()
                        .and_then(|f| f.forest.tree(tree))
                        .and_then(|t| {
                            if t.place.is_tab() && matches!(act, tree_card::Act::Open) {
                                Some(ChromeIntent::SelectTab(tree))
                            } else {
                                tree_card::intent(t, act)
                            }
                        })
                };
                if let (Some(intent), Some(host)) = (intent, self.host()) {
                    host.dispatch(intent);
                }
            }
            "map-pictures" => {
                if !self
                    .frame
                    .borrow()
                    .as_ref()
                    .is_some_and(|frame| frame.page_windows)
                {
                    return Ok(());
                }
                let request = message["request"].as_u64().context("Missing map request")?;
                let visits = serde_json::from_value(message["visits"].take())?;
                self.request_map_pictures(request, visits);
            }
            "forest" => {
                let input = forest_pane::Input::parse(&message)?;
                let reply = {
                    let frame = self.frame.borrow();
                    frame
                        .as_ref()
                        .map(|frame| self.forest.borrow_mut().input(input, frame))
                };
                if let Some(reply) = reply {
                    self.forest_reply(reply);
                }
            }
            "suggestions" => {
                if self.start.get() {
                    let mut frame = self.frame.borrow_mut();
                    if let Some(frame) = frame.as_mut() {
                        let content = self
                            .host()
                            .context("The browser closed.")?
                            .start_content(&frame.forest)?;
                        // A separate import may have added bookmarks since the last frame.
                        frame.bookmarks = content.bookmarks;
                        *self.suggested.borrow_mut() = content.suggestions;
                        self.call(
                            "start",
                            &[json!({"start": start::value(frame, &self.suggested.borrow())})],
                        );
                    }
                }
            }
            "surface" => {
                let start = message["start"].as_bool().unwrap_or(false);
                if self.start.replace(start) != start {
                    if start {
                        self.freeze()?;
                    }
                    if let Some(frame) = self.frame.borrow().as_ref() {
                        self.call(
                            "tabsFit",
                            &[tabs::layout(&frame.forest, self.tab_room.get(), start)],
                        );
                    }
                }
            }
            "tab-room" => {
                if let Some(room) = message["room"]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v >= 0.)
                {
                    self.tab_room.set(room);
                    if let Some(frame) = self.frame.borrow().as_ref() {
                        self.call(
                            "tabsFit",
                            &[tabs::layout(&frame.forest, room, self.start.get())],
                        );
                    }
                }
            }
            "error-ready" => {
                if let Some(error) = self.error_view.borrow().as_ref() {
                    error.ready.set(true);
                }
                self.present_error();
            }
            "error-size" => {
                if let Some(error) = self.error_view.borrow().as_ref() {
                    error.size.set((
                        message["width"].as_i64().unwrap_or(0) as i32,
                        message["height"].as_i64().unwrap_or(0) as i32,
                    ));
                    *error.buttons.borrow_mut() =
                        serde_json::from_value(message["buttons"].clone())?;
                    self.place_error(error);
                }
            }
            "errors" => {
                let action = message["action"].as_str().unwrap_or_default();
                self.errors
                    .borrow_mut()
                    .act(if action == "open" { "read" } else { action });
                self.errors_changed();
                if action == "open" {
                    self.call("openErrors", &[]);
                    let _ = self.view.focus();
                }
            }
            "switcher" => self.switcher_pointer(&message),
            "layer" => {
                if let Some(report) = LayerReport::parse(&message, self.layout.get().window()) {
                    if report.coverage == Coverage::Window
                        || report.layout_id == self.layout_stamp.get().id
                    {
                        let mut previous = self.layer.borrow_mut();
                        let changed = previous.coverage != report.coverage
                            || previous.layout_id != report.layout_id;
                        let stamp = self.layout_stamp.get().id;
                        let preview = report.preview_geometry.filter(|_| {
                            report.layout_id == stamp
                                && !self.layout.get().fullscreen()
                                && (changed || previous.preview_geometry != report.preview_geometry)
                        });
                        *previous = report;
                        drop(previous);
                        if changed || preview.is_some() {
                            self.apply_bounds();
                        }
                        if let Some(serial) = preview {
                            use gtk::prelude::WidgetExt;
                            use wry::WebViewExtUnix;
                            if self.view.webview().window().is_some() {
                                self.call(
                                    "tabPreviewBoundsApplied",
                                    &[json!(stamp.to_string()), json!(serial.to_string())],
                                );
                            }
                        }
                    }
                }
            }
            "copy" => {
                if let Some(text) = message["text"].as_str() {
                    gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).set_text(text);
                }
            }
            "nav-seq" => {
                if let Some(seq) = message["seq"].as_u64() {
                    self.nav_seq.set(self.nav_seq.get().max(seq));
                }
            }
            "focus" => {
                if message["target"] == "page" {
                    if !self.viewport_covered.get() {
                        if let Some(host) = self.host() {
                            host.focus_page();
                        }
                    }
                } else {
                    self.view.focus()?;
                }
            }
            "form-return" => {
                if let Some(host) = self.host() {
                    if let Some(question) = message["question"].as_u64() {
                        host.dispatch(ChromeIntent::AnswerFormReturn {
                            question,
                            proceed: message["proceed"].as_bool().unwrap_or(false),
                        });
                    }
                }
            }
            "intent" => {
                if message["kind"].as_str() == Some("bookmark") {
                    if let Some(intent) = self.bookmark_intent(&message) {
                        if let Some(host) = self.host() {
                            host.dispatch(intent);
                        }
                    }
                    return Ok(());
                }
                if message["kind"].as_str() == Some("search-engine") {
                    if let Some(intent) = self.search_engine_intent(&message) {
                        if let Some(host) = self.host() {
                            host.dispatch(intent);
                        }
                    }
                    return Ok(());
                }
                let intent = self.intent(&message);
                if intent.is_none()
                    && matches!(message["kind"].as_str(), Some("open-mail" | "open-inbox"))
                {
                    return Ok(());
                }
                let intent = intent.context("The chrome sent an unknown action.")?;
                if let Some(host) = self.host() {
                    host.dispatch(intent);
                }
            }
            "passwords" => {
                let action = parse_passwords_intent(&mut message)?;
                if let Some(host) = self.host() {
                    host.dispatch(ChromeIntent::Passwords(action));
                }
            }
            #[cfg(feature = "sync")]
            "sync" => {
                let action = parse_sync_intent(&mut message)?;
                if let Some(host) = self.host() {
                    host.dispatch(ChromeIntent::Sync(action));
                }
            }
            "palette" => {
                let query = message["q"].as_str().unwrap_or_default();
                let scope = self
                    .palette_scope
                    .get()
                    .map_or(PaletteScope::NewTree, PaletteScope::From);
                let rows = {
                    let (items, first) =
                        self.palette_items(query, scope, message["branchTree"].is_string());
                    let frame = self.frame.borrow();
                    let frame = frame.as_ref().context("The chrome has no forest yet.")?;
                    let rows = json!({
                        "rows": view::palette_rows(&items, &frame.forest, &frame.search_engine),
                        "first": first,
                    });
                    *self.palette.borrow_mut() = Some((
                        message["seq"].as_u64().context("Missing search sequence")?,
                        items,
                    ));
                    rows
                };
                self.call("paletteResults", &[message["seq"].clone(), rows]);
            }
            "run" => {
                let query = message["q"].as_str().unwrap_or_default();
                let scope = search_scope(&message).context("Invalid search scope")?;
                let item = match (message["seq"].as_u64(), message["item"].as_u64()) {
                    (Some(seq), Some(index)) => self
                        .palette
                        .borrow()
                        .as_ref()
                        .filter(|(shown, _)| *shown == seq)
                        .and_then(|(_, items)| items.get(index as usize))
                        .map(|(_, item)| item.clone()),
                    _ => {
                        let (items, first) =
                            self.palette_items(query, scope, message["branchTree"].is_string());
                        items.into_iter().nth(first).map(|(_, item)| item)
                    }
                };
                let intent = item.and_then(|item| {
                    let frame = self.frame.borrow();
                    search_intent(&message, &item, &frame.as_ref()?.forest)
                });
                if let (Some(intent), Some(host)) = (intent, self.host()) {
                    host.dispatch(intent);
                }
            }
            "directory" => {
                if let Some(frame) = self.frame.borrow().as_ref() {
                    let pages = session::directory(
                        &frame.forest,
                        message["tree"].as_str(),
                        message["q"].as_str().unwrap_or_default(),
                    );
                    self.call("directoryResults", &[message["seq"].clone(), pages]);
                }
            }
            "watch-tab-preview" => {
                if let Some(watch) = tab_preview::Watch::parse(&message)
                    .filter(|watch| watch.accepts(self.tab_preview_watch.get()))
                {
                    self.tab_preview_watch.set(Some(watch));
                    if let Some(preview) = self
                        .frame
                        .borrow()
                        .as_ref()
                        .and_then(|frame| self.tab_preview(frame))
                    {
                        self.call("tabPreviewResult", &[preview]);
                    }
                }
            }
            "preview" => {
                let id: VisitId = message["id"].as_str().unwrap_or_default().parse()?;
                let host = self.host().context("The browser closed.")?;
                let preview = host.preview(id)?;
                let value = {
                    let frame = self.frame.borrow();
                    let forest = &frame
                        .as_ref()
                        .context("The chrome has no forest yet.")?
                        .forest;
                    view::preview(forest, id, &preview)
                };
                self.call("previewResult", &[message["seq"].clone(), value]);
            }
            other => anyhow::bail!("The chrome sent an unknown message: {other}"),
        }
        Ok(())
    }

    /// Fresh results for `query`, independent of the rows the view was last sent.
    fn palette_items(
        &self,
        query: &str,
        scope: PaletteScope,
        branch: bool,
    ) -> (Vec<(Group, PaletteItem)>, usize) {
        let (hits, imported) = match self.host() {
            Some(host) if !query.trim().is_empty() => (
                host.search(query).unwrap_or_default(),
                host.search_imported(query).unwrap_or_default(),
            ),
            _ => (Vec::new(), Vec::new()),
        };
        let frame = self.frame.borrow();
        let Some(frame) = frame.as_ref() else {
            return (Vec::new(), 0);
        };
        let (mut items, first) = palette::results(
            query,
            hits,
            imported,
            &frame.bookmarks,
            &frame.forest,
            scope,
            &frame.search_engine,
        );
        if query.trim().is_empty() {
            let suggestions = if self.start.get() {
                self.suggested.borrow().clone()
            } else {
                self.host()
                    .and_then(|h| h.suggestions(&frame.forest).ok())
                    .unwrap_or_default()
            };
            items.extend(
                suggestions
                    .into_iter()
                    .filter(|s| {
                        crate::suggest::admits(&frame.forest, &frame.bookmarks, &frame.declined, s)
                    })
                    .map(|s| (Group::Suggested, PaletteItem::Suggestion(s))),
            );
        }
        if branch {
            // A branch needs a destination URL. Saved text, suggested paths
            // and entire trees have their own non-navigation actions.
            let eligible = |(_, item): &(Group, PaletteItem)| {
                !matches!(
                    item,
                    PaletteItem::Saved { .. }
                        | PaletteItem::Suggestion(
                            crate::suggest::Suggestion::Tree { .. }
                                | crate::suggest::Suggestion::Path { .. }
                        )
                )
            };
            let first = items[..first].iter().filter(|row| eligible(row)).count();
            items.retain(eligible);
            let first = first.min(items.len().saturating_sub(1));
            return (items, first);
        }
        (items, first)
    }

    fn freeze(&self) -> Result<()> {
        let frame = self.frame.borrow();
        let Some(frame) = frame.as_ref() else {
            return Ok(());
        };
        self.suggested.borrow_mut().clear();
        self.call(
            "start",
            &[
                view::frame(
                    frame,
                    &self.suggested.borrow(),
                    self.layout.get(),
                    view::Surfaces {
                        start: true,
                        palette: self.palette_scope.get(),
                    },
                ),
                json!(true),
            ],
        );
        Ok(())
    }

    fn chip(&self, message: &Value) -> Option<crate::suggest::Suggestion> {
        let key: crate::suggest::SuggestionKey = message["key"].as_str()?.parse().ok()?;
        self.suggested
            .borrow()
            .iter()
            .find(|s| s.key() == key)
            .cloned()
    }

    fn search_engine_intent(&self, message: &Value) -> Option<ChromeIntent> {
        match parse_search_engine_intent(message) {
            SearchEngineIntentParse::Intent { engine, revision } => {
                Some(ChromeIntent::SetSearchEngine { engine, revision })
            }
            SearchEngineIntentParse::Error { error, revision } => {
                self.call(
                    "searchEngineResult",
                    &[json!({
                        "ok": false,
                        "engine": null,
                        "error": error,
                        "revision": revision,
                    })],
                );
                None
            }
            SearchEngineIntentParse::Ignore => None,
        }
    }

    fn bookmark_intent(&self, message: &Value) -> Option<ChromeIntent> {
        match parse_bookmark_intent(message) {
            BookmarkIntentParse::Intent {
                action,
                editor_token,
            } => Some(ChromeIntent::Bookmark {
                action: *action,
                editor_token,
            }),
            BookmarkIntentParse::Error {
                token,
                field,
                error,
            } => {
                if let Some(token) = token {
                    self.call(
                        "bookmarkReply",
                        &[json!({ "token": token, "ok": false, "field": field, "error": error })],
                    );
                }
                None
            }
            BookmarkIntentParse::Ignore => None,
        }
    }

    fn intent(&self, message: &Value) -> Option<ChromeIntent> {
        let id = |key: &str| message[key].as_str()?.parse::<VisitId>().ok();
        let frame = self.frame.borrow();
        let frame = frame.as_ref()?;
        let index = || message["index"].as_u64().map(|i| i as usize);
        let kind = message["kind"].as_str()?;
        if let Some(parsed) = parse_session_chrome_intent(kind, message) {
            return Some(parsed);
        }
        Some(match kind {
            "mail-opened" => ChromeIntent::MailOpened,
            "mail-grouping" => {
                ChromeIntent::SetMailGrouping(Grouping::parse(message["grouping"].as_str()?)?)
            }
            "mail-gmail-mode" => parse_mail_gmail_mode_intent(message)?,
            "mail-helper-toggle" => parse_mail_helper_toggle_intent(message)?,
            "mail-helpers-refresh" => ChromeIntent::RefreshMailHelpers,
            "unlock-mail" => parse_unlock_mail_intent(message)?,
            "check-mail" => ChromeIntent::Mail(crate::mail::MailAsk::Check),
            "mark-mail-read" => ChromeIntent::Mail(crate::mail::MailAsk::MarkRead {
                source: crate::mail::SourceId::new(message["source"].as_str()?),
                address: message["account"].as_str()?.to_owned(),
                id: message["id"].as_str()?.to_owned(),
            }),
            "open-mail" => ChromeIntent::Navigate {
                url: frame
                    .mail
                    .link_for(
                        message["source"].as_str()?,
                        message["account"].as_str()?,
                        message["id"].as_str()?,
                    )?
                    .clone(),
                target: NavigationTarget::Root,
            },
            "open-inbox" => ChromeIntent::Navigate {
                url: frame
                    .mail
                    .inbox(message["source"].as_str()?, message["account"].as_str()?)?
                    .clone(),
                target: NavigationTarget::Root,
            },
            "stop" => ChromeIntent::Stop,
            "dismiss" => ChromeIntent::Dismiss(id("id")?),
            "drop-later" => ChromeIntent::DropLater(id("id")?),
            "set-kept" => ChromeIntent::SetLater(id("id")?, message["kept"].as_bool()?),
            "column-row-activated" => ChromeIntent::Column(crate::ui::ColumnIntent::RowActivated),
            "show-column" => ChromeIntent::Column(crate::ui::ColumnIntent::Show {
                keyboard: message["keyboard"].as_bool()?,
            }),
            "toggle-hidden-column" => ChromeIntent::Column(crate::ui::ColumnIntent::ToggleHidden),
            "rail-presence" => ChromeIntent::Column(crate::ui::ColumnIntent::RailPresence {
                inside: message["inside"].as_bool()?,
                session: message["session"].as_str()?.parse().ok()?,
            }),
            "set-column-rest" => ChromeIntent::Column(crate::ui::ColumnIntent::SetRest(
                crate::ui::ColumnRest::parse(message["rest"].as_str()?)?,
            )),
            "keep-for-later" => ChromeIntent::SetLater(id("id")?, true),
            "remove-dot" => ChromeIntent::SetLater(id("id")?, false),
            "close-column-page" => ChromeIntent::CloseColumnPage(
                id("id")?,
                match message["expected"].as_str()? {
                    "dismiss" => crate::pages::ColumnClose::Dismiss,
                    "putAway" => crate::pages::ColumnClose::PutAway,
                    _ => return None,
                },
            ),
            "tidy" => ChromeIntent::Tidy(crate::browser::TidyScope {
                tree: TreeId(id("tree")?),
                here: id("here")?,
            }),
            "put-away-branch" => ChromeIntent::PutAwayBranch(id("id")?),
            "delete-branch" => ChromeIntent::DeleteBranch(id("id")?),
            "undo-delete" => ChromeIntent::UndoDelete(message["id"].as_str()?.parse().ok()?),
            "move-to-tree" => ChromeIntent::MoveBranch {
                head: id("id")?,
                to: MoveTo::OwnTree(TabPlacement::End),
            },
            "move-branch" => ChromeIntent::MoveBranch {
                head: id("head")?,
                to: parse_move_to(&message["to"])?,
            },
            "undo-settle" => ChromeIntent::UndoSettle(crate::pages::SettleUndoId::parse(
                message["id"].as_str()?,
            )?),

            "place-tree" => ChromeIntent::PlaceTree {
                tree: TreeId(id("id")?),
                to: match message["place"].as_str()? {
                    "tabs" => crate::browser::Move::Tabs(if message["before"].is_null() {
                        crate::browser::Slot::End
                    } else {
                        let before = TreeId(id("before")?);
                        if !frame.forest.tree(before)?.place.is_tab() {
                            return None;
                        }
                        crate::browser::Slot::Before(before)
                    }),
                    _ => return None,
                },
            },
            "settle-current" => ChromeIntent::SettleCurrent,
            "tree-note" => {
                ChromeIntent::SetTreeNote(TreeId(id("id")?), message["text"].as_str()?.to_owned())
            }
            "continue-page" => ChromeIntent::ContinuePage {
                tree: TreeId(id("tree")?),
                page: id("page")?,
            },
            "rename-tree" => {
                ChromeIntent::RenameTree(TreeId(id("id")?), message["name"].as_str()?.to_owned())
            }
            "restore" => ChromeIntent::Restore(id("id")?),
            "place-page" | "fill-pane" => {
                let source = id("source")?;
                if frame.forest.current() != Some(source) {
                    return None;
                }
                let target = serde_json::from_value(message["target"].clone()).ok()?;
                if kind == "place-page" {
                    ChromeIntent::PlacePage {
                        source,
                        visit: id("id")?,
                        target,
                    }
                } else {
                    let url = Url::parse(message["url"].as_str()?).ok()?;
                    if !matches!(url.scheme(), "http" | "https") {
                        return None;
                    }
                    ChromeIntent::FillPane {
                        source,
                        url,
                        target,
                    }
                }
            }
            "open-beside" | "open-detached" => ChromeIntent::ShowBeside {
                source: frame.forest.current()?,
                visit: id("id")?,
                target: if kind == "open-detached" {
                    crate::pages::PaneTarget::Window
                } else {
                    crate::pages::PaneTarget::Beside
                },
            },
            "pop-out" | "dock-pane" => ChromeIntent::DetachPane(kind == "pop-out"),
            "single-pane" => ChromeIntent::SinglePane,
            "restore-tab-row" => ChromeIntent::RestoreTabRow {
                tree: TreeId(id("tree")?),
                page: id("page")?,
            },
            "open-page-in-tree" => ChromeIntent::Navigate {
                url: frame.forest.visit(id("id")?)?.url.clone(),
                target: NavigationTarget::Root,
            },
            "page-scale" => page_scale::intent(message)?,
            "reload" => ChromeIntent::Reload,
            "back" | "forward" => {
                let back = kind == "back";
                match (&frame.pending, id("shown")) {
                    (Some(crate::browser::PendingTarget::Visit(pending)), Some(shown))
                        if *pending == shown =>
                    {
                        let reading = frame.reading.as_ref()?;
                        let target = if back {
                            reading.previous.as_ref().map(strip::Previous::page)
                        } else {
                            reading.next
                        };
                        ChromeIntent::RestorePendingStep {
                            shown,
                            target: target?,
                        }
                    }
                    _ if back => ChromeIntent::Back,
                    _ => ChromeIntent::Forward,
                }
            }
            "branch-queued" => ChromeIntent::BranchFromQueued(id("id")?),
            "open-citation" => ChromeIntent::OpenCitation(id("id")?),
            "read-captures" => ChromeIntent::ReadCaptures(id("id")?),
            "read-capture" => ChromeIntent::ReadCapture(message["capture"].as_i64()?),
            "open-saved" => ChromeIntent::OpenSaved(message["capture"].as_i64()?),
            "theme" => ChromeIntent::SetTheme(match message["mode"].as_str()? {
                "light" => ThemeMode::Light,
                "dark" => ThemeMode::Dark,
                _ => ThemeMode::System,
            }),
            "trees-help" => ChromeIntent::ShowTreesHelp(message["show"].as_bool()?),
            "shortcuts" => ChromeIntent::Shortcuts(crate::shortcuts::EditorIntent::parse(message)?),
            "find-open" => ChromeIntent::OpenFind,
            "import-bookmarks-html" => ChromeIntent::ImportBookmarksHtml,
            "export-bookmarks-html" => ChromeIntent::ExportBookmarksHtml,
            "list-import-profiles" => ChromeIntent::ListImportProfiles,
            "import-browser-profile" => ChromeIntent::ImportBrowserProfile {
                browser: crate::import::BrowserKind::from_id(message["browser"].as_str()?)?,
                path: std::path::PathBuf::from(message["path"].as_str()?),
            },
            "inspect" => ChromeIntent::Inspect,
            "print" => ChromeIntent::Print,
            "set-page-mute" => ChromeIntent::SetPageMuted {
                visit: id("id")?,
                muted: message["muted"].as_bool()?,
            },
            "set-tree-mute" => ChromeIntent::SetTreeMuted {
                tree: TreeId(id("id")?),
                muted: message["muted"].as_bool()?,
            },
            "quit" => ChromeIntent::Quit,
            "blocking" => ChromeIntent::SetBlocking(message["on"].as_bool()?),
            "block-site" if !self.start.get() => {
                let site = frame.blocking.site.as_ref()?;
                if message["origin"].as_str() != Some(site.origin.as_str())
                    || message["document"].as_str() != Some(site.document.identity().as_str())
                {
                    return None;
                }
                ChromeIntent::SetSiteBlocking {
                    document: site.document.clone(),
                    on: message["on"].as_bool()?,
                }
            }
            "clear-site-data" => parse_clear_site_data_intent(message)?,
            "capture" => ChromeIntent::SetCaptureEnabled(message["on"].as_bool()?),
            "page-windows" => ChromeIntent::SetPageWindows(message["on"].as_bool()?),
            "agent-writes" => ChromeIntent::SetAgentWrites(message["on"].as_bool()?),
            "remember" => ChromeIntent::RememberSelection,
            "open-file" => ChromeIntent::OpenFile(message["file"].as_i64()?),
            "open-file-folder" => ChromeIntent::OpenFileFolder(message["file"].as_i64()?),
            "unlock-logins" => ChromeIntent::UnlockLogins,
            "password-vault" => ChromeIntent::SetPasswordProvider(PasswordChoice::Vault),
            "password-off" => ChromeIntent::SetPasswordProvider(PasswordChoice::Off),
            "password-helper" => {
                let name = message["name"].as_str()?.trim();
                if name.is_empty() {
                    return None;
                }
                ChromeIntent::SetPasswordProvider(PasswordChoice::Helper(name.to_owned()))
            }
            "save-login" => ChromeIntent::AnswerSave {
                offer: message["offer"].as_u64()?,
                answer: match message["answer"].as_str() {
                    Some("save") => SaveAnswer::Save,
                    Some("not-now") => SaveAnswer::NotNow,
                    Some("never") => SaveAnswer::Never,
                    None => {
                        if message["save"].as_bool()? {
                            SaveAnswer::Save
                        } else {
                            SaveAnswer::NotNow
                        }
                    }
                    _ => return None,
                },
            },
            "fill-login" => ChromeIntent::FillLogin {
                offer: message["offer"].as_u64()?,
                index: index()?,
            },
            "search-google" | "open-bookmark" | "open-suggestion" => {
                let item = match kind {
                    "search-google" => start::google(message["q"].as_str()?)?,
                    "open-bookmark" => PaletteItem::Bookmark(
                        frame
                            .bookmarks
                            .iter()
                            .find(|b| Some(b.id.get()) == message["id"].as_i64())?
                            .clone(),
                    ),
                    _ => PaletteItem::Suggestion(self.chip(message)?),
                };
                search_intent(message, &item, &frame.forest)?
            }
            "cancel" => ChromeIntent::CancelContinuation,
            "keep-suggestion" => start::keep(&self.chip(message)?)?,
            "decline-suggestion" => ChromeIntent::Decline(self.chip(message)?.key()),
            "find" => find::intent(message)?,
            "answer-permission" => ChromeIntent::AnswerPermission {
                id: message["id"].as_u64()?,
                decision: crate::permissions::PermissionDecision::parse(
                    message["decision"].as_str()?,
                )?,
                remember: message["remember"].as_bool().unwrap_or(false),
            },
            "revoke-permission" => ChromeIntent::RevokePermission {
                origin: crate::address::WebOrigin::parse(message["origin"].as_str()?)?,
                kind: crate::permissions::PermissionKind::parse(message["permission"].as_str()?)?,
            },
            "revoke-origin-permissions" => ChromeIntent::RevokeOriginPermissions(
                crate::address::WebOrigin::parse(message["origin"].as_str()?)?,
            ),
            _ => return None,
        })
    }
}

/// The chrome's own files, its font, and page icons, on the `canopy://` scheme. Only the
/// chrome view registers it, so pages cannot read it.
const CHROME_ASSETS: &[(&str, &str, &[u8])] = &[
    (
        "/motion-plan.js",
        "text/javascript",
        include_bytes!("assets/motion-plan.js"),
    ),
    (
        "/motion.js",
        "text/javascript",
        include_bytes!("assets/motion.js"),
    ),
    (
        "/motion.css",
        "text/css",
        include_bytes!("assets/motion.css"),
    ),
    (
        "/tab-preview.js",
        "text/javascript",
        include_bytes!("assets/tab-preview.js"),
    ),
    (
        "/tab-preview.css",
        "text/css",
        include_bytes!("assets/tab-preview.css"),
    ),
    (
        "/column-rows.js",
        "text/javascript",
        include_bytes!("assets/column-rows.js"),
    ),
    (
        "/column.js",
        "text/javascript",
        include_bytes!("assets/column.js"),
    ),
    (
        "/column-outline.js",
        "text/javascript",
        include_bytes!("assets/column-outline.js"),
    ),
    (
        "/column.css",
        "text/css",
        include_bytes!("assets/column.css"),
    ),
    (
        "/session.js",
        "text/javascript",
        include_bytes!("assets/session.js"),
    ),
    (
        "/page-names.js",
        "text/javascript",
        include_bytes!("assets/page-names.js"),
    ),
    (
        "/strip.js",
        "text/javascript",
        include_bytes!("assets/strip.js"),
    ),
    (
        "/forest.js",
        "text/javascript",
        include_bytes!("assets/forest.js"),
    ),
    (
        "/forest.css",
        "text/css",
        include_bytes!("assets/forest.css"),
    ),
    (
        "/page-windows.js",
        "text/javascript",
        include_bytes!("assets/page-windows.js"),
    ),
    (
        "/page-windows.css",
        "text/css",
        include_bytes!("assets/page-windows.css"),
    ),
    (
        "/forest-canopy.js",
        "text/javascript",
        include_bytes!("assets/forest-canopy.js"),
    ),
    (
        "/forest-canopy.css",
        "text/css",
        include_bytes!("assets/forest-canopy.css"),
    ),
    (
        "/forest-history.js",
        "text/javascript",
        include_bytes!("assets/forest-history.js"),
    ),
    (
        "/forest-history.css",
        "text/css",
        include_bytes!("assets/forest-history.css"),
    ),
];

fn serve(
    request: &Request<Vec<u8>>,
    favicons: &Weak<Favicons>,
    logos: Option<&Weak<SenderLogos>>,
    inner: Option<&Inner>,
) -> Response<Cow<'static, [u8]>> {
    let respond = |kind: &str, body: Cow<'static, [u8]>| {
        Response::builder()
            .header(CONTENT_TYPE, kind)
            .body(body)
            .expect("a static response builds")
    };
    match request.uri().path() {
        "/" | "/index.html" => respond("text/html", Cow::Borrowed(INDEX.as_bytes())),
        "/error.html" => respond(
            "text/html",
            Cow::Borrowed(include_bytes!("assets/error.html")),
        ),
        "/chrome.css" => respond("text/css", Cow::Borrowed(CSS.as_bytes())),
        "/chrome.js" => respond("text/javascript", Cow::Borrowed(SCRIPT.as_bytes())),
        "/strip.css" => respond(
            "text/css",
            Cow::Owned(
                format!(
                    "{}{}{}",
                    strip::stylesheet(),
                    pins::stylesheet(),
                    include_str!("assets/strip.css"),
                )
                .into_bytes(),
            ),
        ),
        "/session.css" => respond(
            "text/css",
            Cow::Owned(
                format!(
                    "{}{}",
                    session::stylesheet(),
                    include_str!("assets/session.css"),
                )
                .into_bytes(),
            ),
        ),
        path if CHROME_ASSETS.iter().any(|(name, _, _)| *name == path) => {
            let (_, kind, bytes) = CHROME_ASSETS
                .iter()
                .find(|(name, _, _)| *name == request.uri().path())
                .unwrap();
            respond(kind, Cow::Borrowed(bytes))
        }
        "/inter.ttf" => respond("font/ttf", Cow::Borrowed(INTER)),
        "/icon" => {
            let query = request.uri().query().unwrap_or_default();
            let mut target = None;
            let mut opened = false;
            let mut sender = false;
            let mut source = None;
            for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
                match &*key {
                    "u" => target = Some(value),
                    "o" => opened = value == "1",
                    "sender" => sender = value == "1",
                    "s" => source = Some(value),
                    _ => {}
                }
            }
            let png = target.and_then(|target| {
                if sender {
                    let source = source?;
                    let frame = inner?.frame.borrow();
                    let policy = frame.as_ref()?.mail.logo_policy_for(&source)?;
                    logos?.upgrade()?.png(&target, policy)
                } else {
                    let url = Url::parse(&target).ok()?;
                    favicons.upgrade()?.png(&url, opened)
                }
            });
            let mut response = match png {
                Some(png) => respond("image/png", Cow::Owned(png.to_vec())),
                None => Response::builder()
                    .status(404)
                    .body(Cow::Borrowed(&[][..]))
                    .expect("a static response builds"),
            };
            if sender {
                use wry::http::header::{HeaderValue, CACHE_CONTROL};
                response
                    .headers_mut()
                    .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            }
            response
        }
        _ => Response::builder()
            .status(404)
            .body(Cow::Borrowed(&[][..]))
            .expect("a static response builds"),
    }
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect {
        position: LogicalPosition::new(x, y).into(),
        size: LogicalSize::new(width.max(1.), height.max(1.)).into(),
    }
}

fn parse_move_choices_request(kind: &str, message: &Value) -> Option<(u64, MoveSet)> {
    let request = message["request"].as_u64()?;
    let head = message["head"]
        .as_str()
        .or_else(|| message["id"].as_str())?
        .parse::<VisitId>()
        .ok()?;
    let what = match (kind, message["scope"].as_str()) {
        ("page-move-choices", _) | (_, Some("page")) => MoveSet::Page(head),
        (_, None | Some("branch")) => MoveSet::Branch(head),
        _ => return None,
    };
    Some((request, what))
}

fn move_choices_reply(forest: &ForestProjection, request: u64, what: MoveSet) -> Value {
    let head = what.head();
    let scope = match what {
        MoveSet::Branch(_) => "branch",
        MoveSet::Page(_) => "page",
    };
    let choices = forest.move_choices(what);
    let own_tree = choices.own_tree.map(|own| match own {
        crate::browser::OwnTreeMove::Detach => json!({"kind": "detach"}),
        crate::browser::OwnTreeMove::Reorder(tree) => {
            json!({"kind": "reorder", "tree": tree.root().to_string()})
        }
    });
    json!({
        "request": request,
        "scope": scope,
        "head": head.to_string(),
        "parents": choices.parents.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "trees": choices
            .trees
            .iter()
            .map(|t| json!({"id": t.tree.root().to_string(), "title": t.title}))
            .collect::<Vec<_>>(),
        "ownTree": own_tree,
        "warning": choices.warning,
    })
}

fn search_scope(message: &Value) -> Option<PaletteScope> {
    match message["scope"].as_str() {
        Some(id) => Some(PaletteScope::From(id.parse().ok()?)),
        None => Some(PaletteScope::NewTree),
    }
}

/// Grid clicks, Google and result rows use the same destination rules.
fn search_intent(
    message: &Value,
    item: &PaletteItem,
    forest: &crate::forest::ForestProjection,
) -> Option<ChromeIntent> {
    let scope = search_scope(message)?;
    let new_tree = message["newTree"].as_bool().unwrap_or(false);
    match message["branchTree"].as_str() {
        Some(tree) if !new_tree => palette::branch_intent(item, tree.parse().ok()?, scope, forest),
        _ => palette::intent(item, scope, new_tree, forest),
    }
}

fn parse_session_chrome_intent(kind: &str, message: &Value) -> Option<ChromeIntent> {
    let id = |key: &str| message[key].as_str()?.parse::<VisitId>().ok();
    Some(match kind {
        "session-pin" => {
            let target = PageInTree {
                tree: TreeId(id("tree")?),
                page: id("page")?,
            };
            let verb = if message["pinned"].as_bool()? {
                SessionVerb::Pin(target)
            } else {
                SessionVerb::Unpin(target)
            };
            ChromeIntent::Session(verb)
        }
        "session-archive" => ChromeIntent::Session(SessionVerb::Archive(PageInTree {
            tree: TreeId(id("tree")?),
            page: id("page")?,
        })),
        "open-archive" => ChromeIntent::OpenArchive(TreeId(id("tree")?)),
        "move-pages" => {
            let page_id = id("id")?;
            let what = match message["scope"].as_str()? {
                "branch" => MoveSet::Branch(page_id),
                "page" => MoveSet::Page(page_id),
                _ => return None,
            };
            ChromeIntent::Move {
                what,
                to: parse_move_to(&message["to"])?,
            }
        }
        "pop-page-own-tree" => ChromeIntent::Move {
            what: MoveSet::Page(id("id")?),
            to: MoveTo::OwnTree(TabPlacement::End),
        },
        "set-chrome-mode" => {
            ChromeIntent::SetChromeMode(ChromeMode::parse(message["mode"].as_str()?)?)
        }
        _ => return None,
    })
}

fn parse_mail_gmail_mode_intent(message: &Value) -> Option<ChromeIntent> {
    Some(ChromeIntent::SetMailGmail(
        crate::ui::mail_settings::GmailMode::parse(message["mode"].as_str()?)?,
    ))
}

fn parse_mail_helper_toggle_intent(message: &Value) -> Option<ChromeIntent> {
    let name = message["name"].as_str()?;
    if !crate::mail::helper::is_valid_helper_spec(name) {
        return None;
    }
    let enabled = message["enabled"].as_bool()?;
    Some(ChromeIntent::ToggleMailHelper {
        name: name.to_owned(),
        enabled,
    })
}

fn parse_unlock_mail_intent(message: &Value) -> Option<ChromeIntent> {
    let source = message["source"].as_str()?.trim();
    if source.is_empty() {
        return None;
    }
    Some(ChromeIntent::Mail(crate::mail::MailAsk::Unlock {
        source: crate::mail::SourceId::new(source),
    }))
}

fn parse_clear_site_data_intent(message: &Value) -> Option<ChromeIntent> {
    let categories = crate::pages::SiteDataCategories {
        cookies: message["cookies"].as_bool()?,
        cache: message["cache"].as_bool()?,
        storage: message["storage"].as_bool()?,
    };
    if categories.is_empty() {
        return None;
    }
    let scope = match message["scope"].as_str()? {
        "all" => crate::pages::SiteDataScope::All,
        "site" => {
            let raw = message["origin"].as_str()?;
            let url = Url::parse(raw).ok()?;
            let origin = crate::address::WebOrigin::of(&url)?;
            crate::pages::SiteDataScope::Origin(origin)
        }
        _ => return None,
    };
    let token = message["token"].as_u64().unwrap_or(0);
    Some(ChromeIntent::ClearSiteData {
        categories,
        scope,
        token,
    })
}

fn parse_passwords_intent(message: &mut Value) -> Result<PasswordsIntent> {
    use crate::{logins::LoginId, secret::Secret};
    let password = match message.get_mut("password").map(Value::take) {
        Some(Value::String(s)) => Some(Secret::new(s)),
        _ => None,
    };
    let message = &*message;
    let id = || -> Result<LoginId> {
        message["id"]
            .as_i64()
            .map(LoginId::new)
            .context("Missing login id")
    };
    let origin = || -> String { message["origin"].as_str().unwrap_or_default().to_owned() };
    let username = || -> String { message["username"].as_str().unwrap_or_default().to_owned() };
    match message["action"].as_str().unwrap_or_default() {
        "open" => Ok(PasswordsIntent::Open),
        "close" => Ok(PasswordsIntent::Close),
        "search" => Ok(PasswordsIntent::Search(
            message["query"].as_str().unwrap_or_default().to_owned(),
        )),
        "reveal" => Ok(PasswordsIntent::Reveal(id()?)),
        "copy-password" => Ok(PasswordsIntent::CopyPassword(id()?)),
        "copy-username" => Ok(PasswordsIntent::CopyUsername(id()?)),
        "add" => Ok(PasswordsIntent::Add {
            origin: origin(),
            username: username(),
            password: password.unwrap_or_else(|| Secret::new(String::new())),
        }),
        "update" => Ok(PasswordsIntent::Update {
            id: id()?,
            origin: origin(),
            username: username(),
            password: password.filter(|s| !s.expose().is_empty()),
        }),
        "delete" => Ok(PasswordsIntent::Delete(id()?)),
        "undo-delete" => Ok(PasswordsIntent::UndoDelete(
            message["token"].as_u64().context("Missing undo token")?,
        )),
        "allow-save" => Ok(PasswordsIntent::AllowSave(origin())),
        "export-csv" => Ok(PasswordsIntent::ExportCsv),
        "import-csv" => Ok(PasswordsIntent::ImportCsv),
        "confirm-import-csv" => {
            let policy = match message["policy"].as_str().unwrap_or("skip") {
                "overwrite" => crate::logins::CsvConflictPolicy::Overwrite,
                _ => crate::logins::CsvConflictPolicy::Skip,
            };
            Ok(PasswordsIntent::ConfirmImportCsv(policy))
        }
        "cancel-import-csv" => Ok(PasswordsIntent::CancelImportCsv),
        other => anyhow::bail!("Unknown passwords action: {other}"),
    }
}

#[cfg(feature = "sync")]
fn parse_sync_intent(message: &mut Value) -> Result<SyncIntent> {
    use crate::secret::Secret;
    let take_secret = |message: &mut Value, key: &str, trim_check: bool| -> Option<Secret> {
        match message.get_mut(key).map(Value::take) {
            Some(Value::String(s)) if !s.is_empty() && (!trim_check || !s.trim().is_empty()) => {
                Some(Secret::new(s))
            }
            _ => None,
        }
    };
    let password = take_secret(message, "password", false);
    let current = take_secret(message, "current", false);
    let new = take_secret(message, "new", false);
    let recovery_key = take_secret(message, "recoveryKey", true);
    let new_password = take_secret(message, "newPassword", false);
    let message = &*message;
    let text = |key: &str| -> Result<String> {
        let s = message[key]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .with_context(|| format!("Missing {key}"))?;
        Ok(s.to_owned())
    };
    let server = || -> Result<Url> {
        let raw = text("server")?;
        Url::parse(&raw).context("Enter a valid server URL (https://… or http://127.0.0.1:…)")
    };
    match message["action"].as_str().unwrap_or_default() {
        "signup" => Ok(SyncIntent::SignUp {
            server: server()?,
            email: text("email")?,
            password: password.context("Missing password")?,
            invite: message["invite"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        }),
        "signin" => Ok(SyncIntent::SignIn {
            server: server()?,
            email: text("email")?,
            password: password.context("Missing password")?,
        }),
        "signout" => Ok(SyncIntent::SignOut),
        "unlock" => Ok(SyncIntent::Unlock {
            password: password.context("Missing password")?,
        }),
        "change-password" => Ok(SyncIntent::ChangePassword {
            current: current.context("Missing current")?,
            new: new.context("Missing new")?,
        }),
        "make-recovery-key" => Ok(SyncIntent::MakeRecoveryKey {
            password: password.context("Missing password")?,
        }),
        "recover" => Ok(SyncIntent::Recover {
            server: server()?,
            email: text("email")?,
            recovery_key: recovery_key.context("Missing recoveryKey")?,
            new_password: new_password.context("Missing newPassword")?,
        }),
        "reset-account" => Ok(SyncIntent::ResetAccount {
            server: server()?,
            email: text("email")?,
            code: text("code")?,
            new_password: new_password.context("Missing newPassword")?,
        }),
        "rename" => Ok(SyncIntent::RenameDevice(text("name")?)),
        "remove" => Ok(SyncIntent::RemoveDevice(
            text("device")?.parse().context("Invalid device id")?,
        )),
        "sync-now" => Ok(SyncIntent::SyncNow),
        "dismiss" => Ok(SyncIntent::DismissNotice),
        "copy-recovery-key" => Ok(SyncIntent::CopyRecoveryKey),
        other => anyhow::bail!("Unknown sync action: {other}"),
    }
}

#[cfg(feature = "sync")]
fn sync_status_value(status: &crate::sync::Status) -> Value {
    use crate::sync::{Notice, PasswordReason, State};
    let state = match &status.state {
        State::Off => json!({ "kind": "off" }),
        State::Working => json!({ "kind": "working" }),
        State::UpToDate { at_ms } => json!({ "kind": "up_to_date", "atMs": at_ms }),
        State::Offline { since_ms, pending } => {
            json!({ "kind": "offline", "sinceMs": since_ms, "pending": pending })
        }
        State::NeedsPassword { reason } => json!({
            "kind": "needs_password",
            "reason": match reason {
                PasswordReason::KeyringUnavailable => "keyring_unavailable",
                PasswordReason::PasswordChanged => "password_changed",
                PasswordReason::AccountReset => "account_reset",
                PasswordReason::CopiedProfile => "copied_profile",
            }
        }),
        State::NeedsUpdate => json!({ "kind": "needs_update" }),
        State::ClockAhead { device, ahead_ms } => {
            let name = status
                .account
                .as_ref()
                .and_then(|a| a.devices.iter().find(|d| d.id == *device))
                .map(|d| d.name.as_str())
                .unwrap_or("another device");
            json!({ "kind": "clock_ahead", "device": name, "aheadMs": ahead_ms })
        }
        State::Removed => json!({ "kind": "removed" }),
        State::Failed { message } => json!({ "kind": "failed", "message": message }),
    };
    let account = status.account.as_ref().map(|acct| {
        json!({
            "server": acct.server.as_str(),
            "host": acct.server.host_str().unwrap_or(acct.server.as_str()),
            "email": acct.email,
            "thisDevice": acct.this_device.to_string(),
            "hasRecoveryKey": acct.has_recovery_key,
            "usedBytes": acct.used_bytes,
            "quotaBytes": acct.quota_bytes,
            "devices": acct.devices.iter().map(|d| json!({
                "id": d.id.to_string(),
                "name": d.name,
                "kind": match d.kind {
                    crate::sync::DeviceKind::Desktop => "desktop",
                    crate::sync::DeviceKind::Phone => "phone",
                },
                "lastSeenMs": d.last_seen_ms,
                "retired": d.retired,
                "current": d.id == acct.this_device,
            })).collect::<Vec<_>>(),
        })
    });
    let notice = status.notice.as_ref().map(|n| match n {
        Notice::SignedOut => json!({ "kind": "signed_out", "text": "Signed out of sync. Your local trees are kept." }),
        Notice::SignedOutLocally => json!({ "kind": "signed_out_locally", "text": "Signed out on this device. The server still lists it: Canopy tells the server at your next sign-in, or retries when the system keyring is available. Your local trees are kept." }),
        Notice::CredentialsNotSaved(why) => json!({ "kind": "credentials_not_saved", "dismissable": true, "text": format!("Could not save the sync sign-in to the system keyring ({why}). Sync goes on until Canopy closes; after a restart it asks for your password.") }),
        Notice::NewDevice { .. } => json!({ "kind": "new_device", "text": "This copy of Canopy now syncs as a new device." }),
        Notice::PasswordChanged => json!({ "kind": "password_changed", "dismissable": true, "text": "Sync password changed. Other devices will ask for the new password." }),
        Notice::RecoveryKey(secret) => json!({
            "kind": "recovery_key",
            "key": secret.expose(),
            "dismissable": true,
            "text": "Save this recovery key now. It will not be shown again, and Canopy cannot recover your data without it.",
        }),
        Notice::ClockSkew { .. } => json!({ "kind": "clock_skew", "text": "Another device's clock is ahead of this computer." }),
        Notice::MoveUndone { .. } => json!({ "kind": "move_undone", "text": "A conflicting move was placed in History." }),
    });
    json!({
        "state": state,
        "account": account,
        "notice": notice,
    })
}

enum SearchEngineIntentParse {
    Intent {
        engine: crate::address::SearchEngine,
        revision: u64,
    },
    Error {
        error: String,
        revision: u64,
    },
    Ignore,
}

fn parse_search_engine_intent(message: &Value) -> SearchEngineIntentParse {
    let revision = message["revision"].as_u64().unwrap_or(0);
    match message["mode"].as_str() {
        Some("preset") => message["preset"]
            .as_str()
            .and_then(crate::address::SearchPreset::parse)
            .map(crate::address::SearchEngine::Preset)
            .map_or(SearchEngineIntentParse::Ignore, |engine| {
                SearchEngineIntentParse::Intent { engine, revision }
            }),
        Some("custom") => match message["template"].as_str() {
            Some(raw) => match crate::address::CustomSearchTemplate::parse(raw) {
                Ok(custom) => SearchEngineIntentParse::Intent {
                    engine: crate::address::SearchEngine::Custom(custom),
                    revision,
                },
                Err(error) => SearchEngineIntentParse::Error {
                    error: error.to_string(),
                    revision,
                },
            },
            None => SearchEngineIntentParse::Ignore,
        },
        _ => SearchEngineIntentParse::Ignore,
    }
}

enum BookmarkIntentParse {
    Intent {
        action: Box<crate::browser::BookmarkAction>,
        editor_token: Option<u64>,
    },
    Error {
        token: Option<u64>,
        field: &'static str,
        error: String,
    },
    Ignore,
}

fn parse_bookmark_slot(value: &Value) -> Option<crate::browser::BookmarkSlot> {
    use crate::browser::{BookmarkId, BookmarkSlot, FolderName};
    let obj = value.as_object()?;
    if let Some(before) = obj.get("before") {
        return Some(BookmarkSlot::Before(BookmarkId::from_raw(before.as_i64()?)));
    }
    if let Some(after) = obj.get("after") {
        return Some(BookmarkSlot::After(BookmarkId::from_raw(after.as_i64()?)));
    }
    if let Some(end) = obj.get("end") {
        return match end {
            Value::Null => Some(BookmarkSlot::End(None)),
            Value::String(folder) => {
                Some(BookmarkSlot::End(Some(FolderName::from_existing(folder)?)))
            }
            _ => None,
        };
    }
    None
}

fn parse_bookmark_intent(message: &Value) -> BookmarkIntentParse {
    use crate::browser::{
        Bookmark, BookmarkAction, BookmarkDraft, BookmarkId, BookmarkSelection, BookmarkSlot,
        BookmarkUndoId, FolderName,
    };
    let Some(action) = message["action"].as_str() else {
        return BookmarkIntentParse::Ignore;
    };
    let editor_token = message["token"].as_u64();
    let ok = |action: BookmarkAction, editor_token: Option<u64>| BookmarkIntentParse::Intent {
        action: Box::new(action),
        editor_token,
    };
    match action {
        "add" => {
            let raw_url = message["url"].as_str().unwrap_or_default();
            let raw_title = message["title"].as_str().unwrap_or_default();
            let raw_folder = message["folder"].as_str();
            match BookmarkDraft::from_input(raw_url, raw_title, raw_folder) {
                Ok(draft) => ok(BookmarkAction::Add(draft), editor_token),
                Err(err) => BookmarkIntentParse::Error {
                    token: editor_token,
                    field: err.field(),
                    error: err.to_string(),
                },
            }
        }
        "current" => ok(BookmarkAction::BookmarkCurrent, None),
        "toggle" => ok(BookmarkAction::ToggleCurrent, None),
        "update" => {
            let Some(id) = message["id"].as_i64().map(BookmarkId::from_raw) else {
                return BookmarkIntentParse::Ignore;
            };
            let raw_url = message["url"].as_str().unwrap_or_default();
            let raw_title = message["title"].as_str().unwrap_or_default();
            let raw_folder = message["folder"].as_str();
            let draft = match BookmarkDraft::from_input(raw_url, raw_title, raw_folder) {
                Ok(draft) => draft,
                Err(err) => {
                    return BookmarkIntentParse::Error {
                        token: editor_token,
                        field: err.field(),
                        error: err.to_string(),
                    };
                }
            };
            let expected = message["original"].as_object().and_then(|orig| {
                let url = Url::parse(orig.get("url")?.as_str()?).ok()?;
                let title = orig.get("title")?.as_str()?.to_owned();
                let folder = orig
                    .get("folder")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                Some(Bookmark {
                    added_at: None,
                    id,
                    url,
                    title,
                    folder,
                })
            });
            ok(
                BookmarkAction::Update {
                    id,
                    expected,
                    draft,
                },
                editor_token,
            )
        }
        "move" => {
            let Some(id) = message["id"].as_i64().map(BookmarkId::from_raw) else {
                return BookmarkIntentParse::Ignore;
            };
            let Some(to) = parse_bookmark_slot(&message["to"]) else {
                return BookmarkIntentParse::Ignore;
            };
            ok(
                BookmarkAction::Place {
                    what: BookmarkSelection::One(id),
                    to,
                },
                editor_token,
            )
        }
        "rename-folder" => {
            let Some(from) = message["folder"]
                .as_str()
                .and_then(FolderName::from_existing)
            else {
                return BookmarkIntentParse::Ignore;
            };
            let to = match message.get("to") {
                Some(Value::Null) => None,
                Some(Value::String(raw)) => FolderName::parse(raw),
                _ => return BookmarkIntentParse::Ignore,
            };
            ok(
                BookmarkAction::Place {
                    what: BookmarkSelection::Folder(from),
                    to: BookmarkSlot::End(to),
                },
                editor_token,
            )
        }
        "remove" => {
            let Some(id) = message["id"].as_i64().map(BookmarkId::from_raw) else {
                return BookmarkIntentParse::Ignore;
            };
            ok(
                BookmarkAction::Remove(BookmarkSelection::One(id)),
                editor_token,
            )
        }
        "remove-folder" => {
            let Some(folder) = message["folder"]
                .as_str()
                .and_then(FolderName::from_existing)
            else {
                return BookmarkIntentParse::Ignore;
            };
            ok(
                BookmarkAction::Remove(BookmarkSelection::Folder(folder)),
                editor_token,
            )
        }
        "undo-remove" => {
            let Some(id) = message["id"].as_str().and_then(BookmarkUndoId::parse) else {
                return BookmarkIntentParse::Ignore;
            };
            ok(BookmarkAction::UndoRemove(id), None)
        }
        _ => BookmarkIntentParse::Ignore,
    }
}

#[cfg(test)]
mod forest_asset_tests {
    #[test]
    fn chrome_markup_calls_the_map_canopy() {
        assert!(INDEX.contains("title=\"Canopy\" data-shortcut-title=\"forest\""));
        assert!(INDEX.contains("aria-label=\"Canopy\""));
        assert!(INDEX.contains("data-view=\"canopy\">Canopy"));
        assert!(!INDEX.contains("forest-trees"));
        assert!(!INDEX.contains(">Forest<"));
        assert!(!SCRIPT.contains("<span>Forest</span>"));
    }

    #[test]
    fn chrome_assets_use_generated_window_shortcut_labels() {
        for (file, source, panel_local) in [
            (
                "index.html",
                INDEX,
                &[
                    "Previous match · Shift+Enter",
                    "Search Google (Shift+Enter)",
                    "aria-keyshortcuts=\"Shift+Enter\"",
                    "Shift ↵",
                ][..],
            ),
            (
                "chrome.js",
                SCRIPT,
                &[
                    "['Tab', 'ISO_Left_Tab'].includes(event.key)",
                    "event.code === 'Tab'",
                    "event.key === 'Escape'",
                    "event.key === 'F10'",
                    "event.key === 'F2'",
                ][..],
            ),
        ] {
            for (index, line) in source.lines().enumerate() {
                let text = panel_local
                    .iter()
                    .fold(line.to_owned(), |text, local| text.replace(local, ""));
                let literal = text
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .find(|word| {
                        matches!(
                            *word,
                            "Ctrl"
                                | "Control"
                                | "Alt"
                                | "Shift"
                                | "Super"
                                | "Esc"
                                | "Escape"
                                | "Tab"
                        ) || word
                            .strip_prefix('F')
                            .is_some_and(|digits| digits.parse::<u8>().is_ok())
                    });
                assert!(
                    literal.is_none(),
                    "{file}:{} spells a shortcut: {line}",
                    index + 1
                );
            }
        }
    }

    use super::*;
    #[test]
    fn split_assets_are_served_and_ready_waits_for_all_scripts() {
        for (name, _, bytes) in CHROME_ASSETS {
            assert!(INDEX.contains(&format!("\"{}\"", &name[1..])));
            assert!(!bytes.is_empty());
        }
        assert!(SCRIPT
            .contains("document.addEventListener('DOMContentLoaded', () => post({ t: 'ready' }))"));
        assert!(
            SCRIPT.find("  forest(value").unwrap()
                < SCRIPT.find("for (const kind of ['present'").unwrap()
        );
    }

    #[test]
    fn search_engine_intent_validates_presets_and_custom_templates() {
        let SearchEngineIntentParse::Intent { engine, revision } =
            parse_search_engine_intent(&json!({
                "mode": "preset",
                "preset": "kagi",
                "revision": 4,
            }))
        else {
            panic!("expected preset intent");
        };
        assert_eq!(
            engine,
            crate::address::SearchEngine::Preset(crate::address::SearchPreset::Kagi)
        );
        assert_eq!(revision, 4);

        let SearchEngineIntentParse::Intent {
            engine: custom,
            revision: default_revision,
        } = parse_search_engine_intent(&json!({
            "mode": "custom",
            "template": "https://search.example.org/?q=%s",
        }))
        else {
            panic!("expected custom intent");
        };
        assert_eq!(custom.label(), "search.example.org");
        assert_eq!(default_revision, 0);

        let SearchEngineIntentParse::Error {
            error: err,
            revision: err_revision,
        } = parse_search_engine_intent(&json!({
            "mode": "custom",
            "template": "http://insecure.example/?q=%s",
            "revision": 7,
        }))
        else {
            panic!("expected validation error");
        };
        assert!(err.contains("https://"));
        assert_eq!(err_revision, 7);

        assert!(matches!(
            parse_search_engine_intent(&json!({ "mode": "preset", "preset": "unknown" })),
            SearchEngineIntentParse::Ignore
        ));
    }

    #[test]
    fn bookmark_intent_parses_move_rename_and_remove_folder() {
        use crate::browser::{
            BookmarkAction, BookmarkId, BookmarkSelection, BookmarkSlot, FolderName,
        };

        let BookmarkIntentParse::Intent { action, .. } = parse_bookmark_intent(&json!({
            "action": "move",
            "id": 7,
            "to": { "before": 3 }
        })) else {
            panic!("expected move before intent");
        };
        assert_eq!(
            *action,
            BookmarkAction::Place {
                what: BookmarkSelection::One(BookmarkId::from_raw(7)),
                to: BookmarkSlot::Before(BookmarkId::from_raw(3)),
            }
        );

        let BookmarkIntentParse::Intent { action, .. } = parse_bookmark_intent(&json!({
            "action": "move",
            "id": 7,
            "to": { "end": null }
        })) else {
            panic!("expected move end unfiled intent");
        };
        assert_eq!(
            *action,
            BookmarkAction::Place {
                what: BookmarkSelection::One(BookmarkId::from_raw(7)),
                to: BookmarkSlot::End(None),
            }
        );

        let BookmarkIntentParse::Intent { action, .. } = parse_bookmark_intent(&json!({
            "action": "move",
            "id": 7,
            "to": { "end": " Work " }
        })) else {
            panic!("expected move end padded folder intent");
        };
        assert_eq!(
            *action,
            BookmarkAction::Place {
                what: BookmarkSelection::One(BookmarkId::from_raw(7)),
                to: BookmarkSlot::End(Some(FolderName::from_existing(" Work ").unwrap())),
            }
        );

        let BookmarkIntentParse::Intent {
            action,
            editor_token,
        } = parse_bookmark_intent(&json!({
            "action": "rename-folder",
            "folder": " Work ",
            "to": "  Team  ",
            "token": 42
        }))
        else {
            panic!("expected rename-folder intent");
        };
        assert_eq!(editor_token, Some(42));
        assert_eq!(
            *action,
            BookmarkAction::Place {
                what: BookmarkSelection::Folder(FolderName::from_existing(" Work ").unwrap()),
                to: BookmarkSlot::End(FolderName::parse("Team")),
            }
        );

        let BookmarkIntentParse::Intent { action, .. } = parse_bookmark_intent(&json!({
            "action": "rename-folder",
            "folder": "Team",
            "to": "   ",
            "token": 43
        })) else {
            panic!("expected unfile rename-folder intent");
        };
        assert_eq!(
            *action,
            BookmarkAction::Place {
                what: BookmarkSelection::Folder(FolderName::from_existing("Team").unwrap()),
                to: BookmarkSlot::End(None),
            }
        );

        let BookmarkIntentParse::Intent { action, .. } = parse_bookmark_intent(&json!({
            "action": "remove-folder",
            "folder": "Team"
        })) else {
            panic!("expected remove-folder intent");
        };
        assert_eq!(
            *action,
            BookmarkAction::Remove(BookmarkSelection::Folder(
                FolderName::from_existing("Team").unwrap()
            ))
        );

        for malformed in [
            json!({ "action": "move", "id": 7, "to": { "end": "   " } }),
            json!({ "action": "move", "id": 7, "to": {} }),
            json!({ "action": "rename-folder", "folder": "   ", "to": "Team" }),
            json!({ "action": "rename-folder", "folder": "Team" }),
            json!({ "action": "remove-folder", "folder": "" }),
        ] {
            assert!(
                matches!(
                    parse_bookmark_intent(&malformed),
                    BookmarkIntentParse::Ignore
                ),
                "expected Ignore for {malformed}"
            );
        }
    }

    #[cfg(feature = "sync")]
    #[test]
    fn sync_intent_parses_lifecycle_and_device_actions() {
        use crate::{browser::DeviceId, secret::Secret};

        let mut msg = json!({
            "action": "change-password",
            "current": "old pass",
            "new": "new pass",
        });
        assert_eq!(
            parse_sync_intent(&mut msg).unwrap(),
            SyncIntent::ChangePassword {
                current: Secret::new("old pass".into()),
                new: Secret::new("new pass".into()),
            }
        );
        assert!(msg["current"].is_null());
        assert!(msg["new"].is_null());

        let mut msg = json!({
            "action": "make-recovery-key",
            "password": "my secret",
        });
        assert_eq!(
            parse_sync_intent(&mut msg).unwrap(),
            SyncIntent::MakeRecoveryKey {
                password: Secret::new("my secret".into()),
            }
        );
        assert!(msg["password"].is_null());

        let mut msg = json!({
            "action": "recover",
            "server": " https://sync.example.com ",
            "email": " user@example.com ",
            "recoveryKey": "ABCD-EFGH-JKLM-NPQR-STVW-XYZ0-1234-5678",
            "newPassword": "fresh password",
        });
        let intent = parse_sync_intent(&mut msg).unwrap();
        assert_eq!(
            intent,
            SyncIntent::Recover {
                server: Url::parse("https://sync.example.com").unwrap(),
                email: "user@example.com".into(),
                recovery_key: Secret::new("ABCD-EFGH-JKLM-NPQR-STVW-XYZ0-1234-5678".into()),
                new_password: Secret::new("fresh password".into()),
            }
        );
        assert!(msg["recoveryKey"].is_null());
        assert!(msg["newPassword"].is_null());
        assert!(matches!(
            intent.into_request(),
            Some(crate::sync::Request::Recover { .. })
        ));

        let mut msg = json!({
            "action": "reset-account",
            "server": "http://127.0.0.1:8080",
            "email": "user@example.com",
            "code": " reset-123 ",
            "newPassword": "fresh password",
        });
        let intent = parse_sync_intent(&mut msg).unwrap();
        assert_eq!(
            intent,
            SyncIntent::ResetAccount {
                server: Url::parse("http://127.0.0.1:8080").unwrap(),
                email: "user@example.com".into(),
                code: "reset-123".into(),
                new_password: Secret::new("fresh password".into()),
            }
        );
        assert!(matches!(
            intent.into_request(),
            Some(crate::sync::Request::ResetAccount { .. })
        ));

        let mut msg = json!({ "action": "rename", "name": "  Work Laptop  " });
        assert_eq!(
            parse_sync_intent(&mut msg).unwrap(),
            SyncIntent::RenameDevice("Work Laptop".into())
        );

        let dev_id = DeviceId(ulid::Ulid::new());
        let mut msg = json!({ "action": "remove", "device": dev_id.to_string() });
        assert_eq!(
            parse_sync_intent(&mut msg).unwrap(),
            SyncIntent::RemoveDevice(dev_id)
        );

        let mut msg = json!({ "action": "copy-recovery-key" });
        let copy_intent = parse_sync_intent(&mut msg).unwrap();
        assert_eq!(copy_intent, SyncIntent::CopyRecoveryKey);
        assert!(copy_intent.into_request().is_none());

        let mut bad_url = json!({
            "action": "recover",
            "server": "not a url",
            "email": "user@example.com",
            "recoveryKey": "ABCD-EFGH",
            "newPassword": "secret",
        });
        assert!(parse_sync_intent(&mut bad_url).is_err());
        assert!(bad_url["recoveryKey"].is_null());
        assert!(bad_url["newPassword"].is_null());

        for invalid in [
            json!({ "action": "change-password", "current": "", "new": "x" }),
            json!({ "action": "change-password", "current": "x", "new": "" }),
            json!({ "action": "make-recovery-key", "password": "" }),
            json!({
                "action": "recover",
                "server": "https://sync.example.com",
                "email": "user@example.com",
                "recoveryKey": "   ",
                "newPassword": "x"
            }),
            json!({
                "action": "reset-account",
                "server": "https://sync.example.com",
                "email": "user@example.com",
                "code": "   ",
                "newPassword": "x"
            }),
            json!({ "action": "rename", "name": "   " }),
            json!({ "action": "remove", "device": "not-a-ulid" }),
        ] {
            let mut copy = invalid.clone();
            assert!(
                parse_sync_intent(&mut copy).is_err(),
                "expected error for {invalid}"
            );
        }
    }

    #[cfg(feature = "sync")]
    #[test]
    fn sync_status_serializes_recovery_key_and_account_metadata() {
        use crate::{
            browser::DeviceId,
            secret::Secret,
            sync::{Account, Device, DeviceKind, Notice, PasswordReason, State, Status},
        };

        let this_device = DeviceId(ulid::Ulid::new());
        let other_device = DeviceId(ulid::Ulid::new());
        let status = Status {
            state: State::UpToDate {
                at_ms: 1_700_000_000_000,
            },
            account: Some(Account {
                server: Url::parse("https://sync.example.com").unwrap(),
                email: "alice@example.com".into(),
                this_device,
                devices: vec![
                    Device {
                        id: this_device,
                        name: "ThinkPad".into(),
                        kind: DeviceKind::Desktop,
                        last_seen_ms: Some(1_700_000_000_000),
                        retired: false,
                    },
                    Device {
                        id: other_device,
                        name: "Pixel".into(),
                        kind: DeviceKind::Phone,
                        last_seen_ms: Some(1_700_000_000_000),
                        retired: false,
                    },
                ],
                has_recovery_key: true,
                used_bytes: 12_345,
                quota_bytes: 100_000_000,
            }),
            notice: Some(Notice::RecoveryKey(Secret::new(
                "ABCD-EFGH-JKLM-NPQR-STVW-XYZ0-1234-5678".into(),
            ))),
        };

        let value = sync_status_value(&status);
        assert_eq!(value["account"]["hasRecoveryKey"], true);
        assert_eq!(value["account"]["usedBytes"], 12_345);
        assert_eq!(value["account"]["quotaBytes"], 100_000_000);
        assert_eq!(value["notice"]["kind"], "recovery_key");
        assert_eq!(
            value["notice"]["key"],
            "ABCD-EFGH-JKLM-NPQR-STVW-XYZ0-1234-5678"
        );
        assert_eq!(value["notice"]["dismissable"], true);
        assert!(value["notice"]["text"]
            .as_str()
            .unwrap()
            .contains("will not be shown again"));

        let pw_changed = sync_status_value(&Status {
            state: State::NeedsPassword {
                reason: PasswordReason::PasswordChanged,
            },
            account: status.account.clone(),
            notice: Some(Notice::PasswordChanged),
        });
        assert_eq!(pw_changed["state"]["kind"], "needs_password");
        assert_eq!(pw_changed["state"]["reason"], "password_changed");
        assert_eq!(pw_changed["notice"]["kind"], "password_changed");
        assert_eq!(pw_changed["notice"]["dismissable"], true);
    }

    #[test]
    fn session_chrome_intents_parse_valid_payloads_and_reject_malformed() {
        let tree = TreeId(ulid::Ulid::new().to_string().parse().unwrap());
        let page: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
        let target_tree = TreeId(ulid::Ulid::new().to_string().parse().unwrap());

        assert_eq!(
            parse_session_chrome_intent(
                "session-pin",
                &json!({ "tree": tree.root().to_string(), "page": page.to_string(), "pinned": true }),
            ),
            Some(ChromeIntent::Session(SessionVerb::Pin(PageInTree {
                tree,
                page
            })))
        );
        assert_eq!(
            parse_session_chrome_intent(
                "session-pin",
                &json!({ "tree": tree.root().to_string(), "page": page.to_string(), "pinned": false }),
            ),
            Some(ChromeIntent::Session(SessionVerb::Unpin(PageInTree {
                tree,
                page
            })))
        );
        assert_eq!(
            parse_session_chrome_intent(
                "session-archive",
                &json!({ "tree": tree.root().to_string(), "page": page.to_string() }),
            ),
            Some(ChromeIntent::Session(SessionVerb::Archive(PageInTree {
                tree,
                page
            })))
        );
        assert_eq!(
            parse_session_chrome_intent(
                "open-archive",
                &json!({ "tree": tree.root().to_string() }),
            ),
            Some(ChromeIntent::OpenArchive(tree))
        );
        assert_eq!(
            parse_session_chrome_intent(
                "move-pages",
                &json!({
                    "scope": "page",
                    "id": page.to_string(),
                    "to": { "kind": "tree", "id": target_tree.root().to_string() }
                }),
            ),
            Some(ChromeIntent::Move {
                what: MoveSet::Page(page),
                to: MoveTo::Tree(target_tree),
            })
        );
        assert_eq!(
            parse_session_chrome_intent(
                "move-pages",
                &json!({
                    "scope": "branch",
                    "id": page.to_string(),
                    "to": { "kind": "own-tree", "place": { "kind": "end" } }
                }),
            ),
            Some(ChromeIntent::Move {
                what: MoveSet::Branch(page),
                to: MoveTo::OwnTree(TabPlacement::End),
            })
        );
        assert_eq!(
            parse_session_chrome_intent("pop-page-own-tree", &json!({ "id": page.to_string() }),),
            Some(ChromeIntent::Move {
                what: MoveSet::Page(page),
                to: MoveTo::OwnTree(TabPlacement::End),
            })
        );
        assert_eq!(
            parse_session_chrome_intent("set-chrome-mode", &json!({ "mode": "top" })),
            Some(ChromeIntent::SetChromeMode(ChromeMode::Top))
        );
        assert_eq!(
            parse_session_chrome_intent("set-chrome-mode", &json!({ "mode": "left" })),
            Some(ChromeIntent::SetChromeMode(ChromeMode::Left))
        );

        for (kind, payload) in [
            (
                "session-pin",
                json!({ "tree": tree.root().to_string(), "page": page.to_string() }),
            ),
            ("session-archive", json!({ "page": page.to_string() })),
            ("open-archive", json!({ "tree": "not-a-ulid" })),
            (
                "move-pages",
                json!({ "scope": "tree", "id": page.to_string(), "to": { "kind": "tree", "id": target_tree.root().to_string() } }),
            ),
            ("set-chrome-mode", json!({ "mode": "bottom" })),
        ] {
            assert_eq!(
                parse_session_chrome_intent(kind, &payload),
                None,
                "expected None for {kind} {payload}"
            );
        }
    }

    #[test]
    fn move_choices_request_supports_branch_and_single_page_scopes() {
        let id: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
        assert_eq!(
            parse_move_choices_request(
                "branch-move-choices",
                &json!({ "request": 1, "head": id.to_string() }),
            ),
            Some((1, MoveSet::Branch(id)))
        );
        assert_eq!(
            parse_move_choices_request(
                "branch-move-choices",
                &json!({ "request": 2, "scope": "page", "head": id.to_string() }),
            ),
            Some((2, MoveSet::Page(id)))
        );
        assert_eq!(
            parse_move_choices_request(
                "page-move-choices",
                &json!({ "request": 3, "id": id.to_string() }),
            ),
            Some((3, MoveSet::Page(id)))
        );
        assert_eq!(
            parse_move_choices_request(
                "branch-move-choices",
                &json!({ "request": 4, "scope": "invalid", "head": id.to_string() }),
            ),
            None
        );
    }

    #[test]
    fn parse_clear_site_data_intent_validates_scope_categories_and_origin() {
        use crate::{
            address::WebOrigin,
            pages::{SiteDataCategories, SiteDataScope},
        };

        let all = parse_clear_site_data_intent(&json!({
            "scope": "all",
            "token": 7,
            "cookies": true,
            "cache": true,
            "storage": false,
        }));
        assert_eq!(
            all,
            Some(ChromeIntent::ClearSiteData {
                categories: SiteDataCategories {
                    cookies: true,
                    cache: true,
                    storage: false,
                },
                scope: SiteDataScope::All,
                token: 7,
            })
        );

        let site = parse_clear_site_data_intent(&json!({
            "scope": "site",
            "origin": "http://a.localhost:8080",
            "cookies": true,
            "cache": false,
            "storage": true,
        }));
        assert_eq!(
            site,
            Some(ChromeIntent::ClearSiteData {
                categories: SiteDataCategories {
                    cookies: true,
                    cache: false,
                    storage: true,
                },
                scope: SiteDataScope::Origin(
                    WebOrigin::of(&Url::parse("http://a.localhost:8080").unwrap()).unwrap()
                ),
                token: 0,
            })
        );

        assert_eq!(
            parse_clear_site_data_intent(&json!({
                "scope": "all",
                "cookies": false,
                "cache": false,
                "storage": false,
            })),
            None
        );
        assert_eq!(
            parse_clear_site_data_intent(&json!({
                "scope": "site",
                "origin": "file:///etc/passwd",
                "cookies": true,
                "cache": false,
                "storage": false,
            })),
            None
        );
        assert_eq!(
            parse_clear_site_data_intent(&json!({
                "scope": "site",
                "cookies": true,
                "cache": false,
                "storage": false,
            })),
            None
        );
        assert_eq!(
            parse_clear_site_data_intent(&json!({
                "scope": "unknown",
                "cookies": true,
                "cache": true,
                "storage": true,
            })),
            None
        );
    }

    #[test]
    fn parse_mail_gmail_mode_intent_accepts_known_modes_and_rejects_others() {
        use crate::ui::mail_settings::GmailMode;
        assert_eq!(
            parse_mail_gmail_mode_intent(&json!({ "mode": "auto" })),
            Some(ChromeIntent::SetMailGmail(GmailMode::Auto))
        );
        assert_eq!(
            parse_mail_gmail_mode_intent(&json!({ "mode": "on" })),
            Some(ChromeIntent::SetMailGmail(GmailMode::On))
        );
        assert_eq!(
            parse_mail_gmail_mode_intent(&json!({ "mode": "off" })),
            Some(ChromeIntent::SetMailGmail(GmailMode::Off))
        );
        assert_eq!(
            parse_mail_gmail_mode_intent(&json!({ "mode": "imap" })),
            None
        );
        assert_eq!(parse_mail_gmail_mode_intent(&json!({})), None);
    }

    #[test]
    fn parse_mail_helper_and_unlock_intents_validate_inputs() {
        assert_eq!(
            parse_mail_helper_toggle_intent(&json!({ "name": "fastmail", "enabled": true })),
            Some(ChromeIntent::ToggleMailHelper {
                name: "fastmail".to_owned(),
                enabled: true,
            })
        );
        assert_eq!(
            parse_mail_helper_toggle_intent(&json!({ "name": "../bad", "enabled": true })),
            None
        );
        assert_eq!(
            parse_mail_helper_toggle_intent(&json!({ "name": "fastmail" })),
            None
        );
        assert_eq!(
            parse_unlock_mail_intent(&json!({ "source": "helper:fastmail" })),
            Some(ChromeIntent::Mail(crate::mail::MailAsk::Unlock {
                source: crate::mail::SourceId::new("helper:fastmail"),
            }))
        );
        assert_eq!(parse_unlock_mail_intent(&json!({ "source": "  " })), None);
    }
}
