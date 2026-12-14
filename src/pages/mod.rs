pub use engine::Fetched;
mod blocking;
mod context;
pub(crate) use context::PopupLogins;
mod engine;
mod errand;
pub mod external_uri;
pub use blocking::BlockingView;
pub use errand::{ErrandEnd, ErrandTicket};
mod live;
mod mute;
mod page_area;
mod panes;
pub(crate) use panes::split_content;
pub use panes::{PanePair, PaneTarget};
mod permissions;
mod resting_pictures;
mod snapshot;
pub use page_area::PageArea;
pub(crate) use resting_pictures::{RestImage, RestKey};
pub(crate) use snapshot::SnapshotSource;
pub(crate) mod stack;
#[cfg(feature = "gui-smoke")]
pub use permissions::NotificationPayload;

use crate::{
    address::WebOrigin,
    browser::{
        policy::{startup_choice, StartupPage as StartPage},
        BranchBatch, Browser, Document, DormantBatch, ForestScope, Landing, LoadTicket,
        MoveOutcome, MoveSet, MoveTo, NavigationTarget, PageInTree, PendingTarget, PutAway,
        SessionVerb, Standing, Step, TabPlacement, ThemeMode, TidyScope, TreeId, VisitId,
    },
    chrome::Favicons,
    forest::{waiting::Waiting, ForestProjection},
    logins::Login,
    secret::Secret,
    window_layout::{Rect, WindowLayout},
};
use anyhow::Result;
pub use engine::{CookieApplyError, DownloadEvent, SiteDataCategories, SiteDataScope};
use engine::{EngineView, World};
use gtk::prelude::*;
pub use live::find::{
    FindAction, FindClose, FindId, FindMatches, FindReadout, FindTarget, FindUpdate,
};
pub use live::loading::{LoadProgress, LoadStatus, LoadingReadout, Progress};
pub use live::page_scale::{PageScaleAction, PageScaleReadout};
use live::LivePage;
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::{Rc, Weak},
};
use url::Url;

#[cfg(feature = "sync")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SecretStoreKind {
    Keyring,
    /// The plaintext file vault, for tests and private verify runs only.
    #[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
    File,
}

#[cfg(feature = "sync")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyncConfig {
    pub secret_store: SecretStoreKind,
    pub device_name: Option<String>,
}

#[cfg(feature = "sync")]
impl SyncConfig {
    pub fn from_env() -> Self {
        #[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
        let secret_store = match std::env::var("CANOPY_SYNC_SECRET_STORE").ok().as_deref() {
            Some("file") => SecretStoreKind::File,
            _ => SecretStoreKind::Keyring,
        };
        #[cfg(not(any(test, debug_assertions, feature = "gui-smoke")))]
        let secret_store = SecretStoreKind::Keyring;
        let device_name = std::env::var("CANOPY_SYNC_DEVICE_NAME")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Self {
            secret_store,
            device_name,
        }
    }

    #[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
    pub fn for_tests() -> Self {
        Self {
            secret_store: SecretStoreKind::File,
            device_name: Some("Canopy Test".to_owned()),
        }
    }

    fn resolved_device_name(&self) -> String {
        if let Some(name) = self
            .device_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return name.to_owned();
        }
        if let Ok(raw) = std::fs::read_to_string("/etc/hostname") {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        if let Ok(raw) = std::env::var("HOSTNAME") {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        "Canopy".to_owned()
    }
}

pub enum Go {
    Visit(VisitId),
    Parent,
    Forward,
    Sibling { next: bool },
    Tree(TreeId),
    OpenTab(TreeId),
    RestoreTabRow { tree: TreeId, page: VisitId },
    Address { url: Url, target: NavigationTarget },
    AddressFromChrome { url: Url, target: NavigationTarget },
    Citation(VisitId),
    Saved(i64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClickPoint {
    pub x: f64,
    pub y: f64,
}

pub enum PageEvent {
    PageScale(PageScaleReadout),
    FormReturn(Option<u64>),
    Selected,
    PaneWindow(gtk::Window),
    Settled(SettleNotice),
    Info(String),
    AtTreeRoot,
    Deleted {
        id: Option<crate::browser::DeleteId>,
        text: String,
        visits: Vec<VisitId>,
    },
    Queued {
        child: VisitId,
        from: Option<ClickPoint>,
    },
    Waiting {
        parent: VisitId,
        child: VisitId,
        label: String,
    },
    Changed,
    BranchMoved,
    Loading(bool),
    LoadState(LoadingReadout),
    Error(String),
    BlockingError(String),
    BlockingStoreReady,
    Remembered(i64),
    Download(DownloadEvent),
    OpenBranchPalette {
        visit: VisitId,
    },
    Login(LoginEvent),
    Find(FindUpdate),
    PermissionPrompt(Option<crate::permissions::PermissionPrompt>),
    // The selected page went fullscreen (a video, say) or came back; the chrome steps aside.
    Fullscreen(bool),
    #[cfg(feature = "sync")]
    Sync(crate::sync::Status),
    #[cfg(feature = "sync")]
    LoginsChanged,
}

/// What the selected page reports about signing in.
pub enum LoginEvent {
    /// A new document replaced the page. Its fields are not known yet.
    NewDocument,
    /// The document on screen at `page` reported its fields: whether a saved user name or
    /// password can be filled, and whether it shows any password field at all.
    Fields {
        page: Url,
        username: bool,
        password: bool,
        asks_password: bool,
    },
    /// The user sent this login to the page.
    Sent(Login),
}

enum Continuation {
    BranchPalette,
    Path(Url),
    Saved(i64),
}
struct PendingContinuation {
    state: ContinuationState,
    action: Continuation,
}

#[derive(Clone, Copy)]
enum ContinuationState {
    Waiting(LoadTicket),
    Committed { ticket: LoadTicket, visit: VisitId },
    Ready { ticket: LoadTicket, visit: VisitId },
}

enum ContinuationEvent {
    Commit {
        ticket: LoadTicket,
        visit: VisitId,
        same_document: bool,
    },
    Finished,
    Pending(Option<LoadTicket>),
    Failed,
    Discard,
}

impl ContinuationState {
    fn ticket(self) -> LoadTicket {
        match self {
            Self::Waiting(ticket) | Self::Committed { ticket, .. } | Self::Ready { ticket, .. } => {
                ticket
            }
        }
    }

    fn transition(mut self, event: ContinuationEvent) -> Option<Self> {
        match event {
            ContinuationEvent::Commit {
                ticket,
                visit,
                same_document,
            } => {
                if !matches!(self, Self::Ready { .. })
                    && !self.committed(ticket, visit, same_document)
                {
                    return None;
                }
            }
            ContinuationEvent::Finished => {
                self.finished();
            }
            ContinuationEvent::Pending(pending) if self.invalidated_by(pending) => return None,
            ContinuationEvent::Failed if !matches!(self, Self::Ready { .. }) => return None,
            ContinuationEvent::Discard => return None,
            _ => {}
        }
        Some(self)
    }

    fn committed(&mut self, ticket: LoadTicket, visit: VisitId, same_document: bool) -> bool {
        if !matches!(*self, Self::Waiting(waiting) if waiting == ticket) {
            return false;
        }
        *self = if same_document {
            Self::Ready { ticket, visit }
        } else {
            Self::Committed { ticket, visit }
        };
        true
    }
    fn finished(&mut self) -> Option<LoadTicket> {
        if let Self::Committed { ticket, visit } = *self {
            *self = Self::Ready { ticket, visit };
            Some(ticket)
        } else {
            None
        }
    }

    fn invalidated_by(&self, pending: Option<LoadTicket>) -> bool {
        match *self {
            Self::Waiting(ticket) => pending != Some(ticket),
            Self::Committed { ticket, .. } => pending.is_some_and(|next| next != ticket),
            Self::Ready { .. } => false,
        }
    }
}

type Observer = Rc<dyn Fn(PageEvent)>;
#[cfg(feature = "gui-smoke")]
type PlacementObserver = Rc<dyn Fn(&engine::webkit::NativeView)>;

pub(crate) type DismissCompletion = Box<dyn FnOnce(Result<ForestProjection>)>;

struct QueuedGo {
    go: Go,
    continuation: Option<Continuation>,
    reparent: bool,
    heading: Option<PendingTarget>,
}

enum Command {
    Go(Box<QueuedGo>),
    Settle(TreeId, Away),
    CloseCurrentBranch(VisitId),
    PutAway(VisitId),
    PutAwayDormant(DormantBatch),
    CloseColumnPage(VisitId, ColumnClose),
    Tidy(TidyScope),
    Dismiss(VisitId, Option<DismissCompletion>),
    DropLater(VisitId, Option<DismissCompletion>),
    Session(SessionVerb),
    OpenBeside(VisitId),
    ShowBeside {
        source: VisitId,
        visit: VisitId,
        target: PaneTarget,
    },
    MovePages {
        what: MoveSet,
        to: MoveTo,
    },
    Reload(Option<Document>),
    #[cfg(feature = "sync")]
    SyncPump,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnClose {
    Dismiss,
    PutAway,
}

#[derive(Clone, Copy)]
enum Away {
    History,
    Shelf(crate::browser::Slot),
}
impl Away {
    fn to_move(self) -> crate::browser::Move {
        match self {
            Self::History => crate::browser::Move::History,
            Self::Shelf(s) => crate::browser::Move::Shelf(s),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettleUndoId(ulid::Ulid);

impl SettleUndoId {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        value.parse().ok().map(Self)
    }

    pub(crate) fn wire_id(self) -> String {
        self.0.to_string()
    }
}

pub enum UndoTarget {
    Latest,
    Toast(SettleUndoId),
}

pub struct SettleNotice {
    pub(crate) id: SettleUndoId,
    pub(crate) message: String,
}

struct SettleUndo {
    id: SettleUndoId,
    action: RestoreSettled,
}

enum RestoreSettled {
    Tree {
        tree: TreeId,
        reopen: VisitId,
    },
    Branches {
        batch: BranchBatch,
        return_to: Option<VisitId>,
    },
    Page(crate::browser::ArchiveReceipt),
}

impl RestoreSettled {
    fn branches(batch: BranchBatch, landing: Landing, previous: Option<VisitId>) -> Self {
        let return_to = match landing {
            Landing::Restore(_) => previous,
            _ => None,
        };
        Self::Branches { batch, return_to }
    }
}

struct Hidden {
    page: Rc<LivePage>,
    last_shown: u64,
}

struct Branches {
    hidden: RefCell<Vec<Hidden>>,
    background: RefCell<Vec<Hidden>>,
    queued: RefCell<Vec<(u64, VisitId)>>,
    clock: Cell<u64>,
    live: RefCell<Option<Rc<LivePage>>>,
    dormant: RefCell<Vec<live::Checkpoint>>,
    candidate: RefCell<Option<Rc<LivePage>>>,
    candidate_live: Cell<Option<u64>>,
    candidate_saved: RefCell<Option<(usize, live::Checkpoint)>>,
}

#[cfg(feature = "gui-smoke")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleasePhase {
    Holding,
    Hidden,
    Checkpointing,
    Released,
}
#[cfg(feature = "gui-smoke")]
#[derive(Clone, Copy, Debug)]
pub struct ReleaseEvent {
    pub view: crate::browser::ViewId,
    pub widget: usize,
    pub phase: ReleasePhase,
}
#[cfg(feature = "gui-smoke")]
type ReleaseObserver = Rc<dyn Fn(ReleaseEvent)>;

struct Hold {
    last_shown: u64,
    outgoing: Rc<LivePage>,
    cancel: gio::Cancellable,
    cap: Option<glib::SourceId>,
}

const BACKGROUND_PAGE_RESERVE: u64 = 256 * 1024 * 1024;

thread_local! {
    static BACKGROUND_WINDOWS: RefCell<Vec<Weak<Pages>>> = const { RefCell::new(Vec::new()) };
    static SCHEDULING_BACKGROUND: Cell<bool> = const { Cell::new(false) };
    static SAMPLE_STARTS: Cell<u64> = const { Cell::new(0) };
    static BACKGROUND_STARTS: Cell<u64> = const { Cell::new(0) };
    static BACKGROUND_TIMEOUT: Cell<std::time::Duration> = const { Cell::new(std::time::Duration::from_secs(20)) };
    static QUEUE_CLOCK: Cell<u64> = const { Cell::new(0) };
    static LATEST_MEMORY_SAMPLE: Cell<Option<u64>> = const { Cell::new(None) };
}

static MEMORY_DROP: std::sync::Mutex<()> = std::sync::Mutex::new(());
static MEMORY_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct MemoryDrop {
    _guard: std::sync::MutexGuard<'static, ()>,
}
impl Drop for MemoryDrop {
    fn drop(&mut self) {
        MEMORY_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

pub struct Pages {
    me: Weak<Pages>,
    browser: RefCell<Browser>,
    context: Rc<context::PageContext>,
    permissions: RefCell<permissions::Manager>,
    errands: Rc<errand::Errands>,
    branches: Branches,
    panes: panes::Panes,
    container: gtk::Fixed,
    layout: Cell<WindowLayout>,
    views: RefCell<Vec<glib::WeakRef<gtk::Widget>>>,
    scale_views: live::page_scale::Views,
    mute: RefCell<mute::MutePolicy>,
    hold: RefCell<Option<Hold>>,
    resting_pictures: RefCell<resting_pictures::RestingPictures>,
    chrome: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
    commands: RefCell<std::collections::VecDeque<Command>>,
    retiring: RefCell<Vec<Rc<LivePage>>>,
    #[cfg(feature = "gui-smoke")]
    checkpoint: RefCell<Option<live::Checkpoint>>,
    #[cfg(feature = "gui-smoke")]
    before_revival: RefCell<Option<Rc<dyn Fn()>>>,
    #[cfg(feature = "gui-smoke")]
    placement_observer: RefCell<Option<PlacementObserver>>,
    #[cfg(feature = "gui-smoke")]
    release_observer: RefCell<Option<ReleaseObserver>>,
    budget: crate::budget::Budget,
    loading_publish_scheduled: Cell<bool>,
    sampling: Cell<bool>,
    sample_started: Cell<Option<std::time::Instant>>,
    sample_scheduled: Cell<bool>,
    memory_epoch: Cell<u64>,
    cooling: Cell<bool>,
    releases: Cell<usize>,
    memory_drop: RefCell<Option<MemoryDrop>>,
    continuation: RefCell<Option<PendingContinuation>>,
    observer: RefCell<Option<Observer>>,
    start: Cell<Option<StartPage>>,
    settle_undo: RefCell<Option<SettleUndo>>,
    removed_bookmark: RefCell<
        Option<(
            crate::browser::BookmarkUndoId,
            crate::browser::RemovedBookmarks,
        )>,
    >,
    next_bookmark_undo: Cell<u64>,
    /// The page shown fullscreen: it covers the whole window, chrome included.
    fullscreen: RefCell<Option<Weak<dyn EngineView>>>,
    deleted: RefCell<Option<crate::browser::Deleted>>,
    #[cfg(feature = "sync")]
    sync: crate::sync::Sync,
    #[cfg(feature = "sync")]
    sync_logins: Option<std::sync::Arc<crate::logins::Logins>>,
    #[cfg(feature = "sync")]
    pumping_sync: Cell<bool>,
}

/// The visible text of the document in `native`, cut at `limit` characters. A page that has
/// not answered in 3 s gives the error `late`, so a stuck page cannot hold the asker.
fn visible_text(
    native: &dyn EngineView,
    limit: usize,
    late: &'static str,
    done: impl FnOnce(Result<String>) + 'static,
) {
    let done = Rc::new(RefCell::new(Some(done)));
    let cancel = gio::Cancellable::new();
    let timeout = glib::timeout_add_local_once(std::time::Duration::from_secs(3), {
        let (done, cancel) = (done.clone(), cancel.clone());
        move || {
            cancel.cancel();
            if let Some(done) = done.borrow_mut().take() {
                done(Err(anyhow::anyhow!(late)));
            }
        }
    });
    // An isolated world, so the page's own scripts cannot change what is read.
    native.evaluate(
        &format!("String(document.body ? document.body.innerText : '').slice(0, {limit})"),
        World::Session,
        Some(&cancel),
        Some(Box::new(move |value| {
            let Some(done) = done.borrow_mut().take() else {
                return;
            };
            timeout.remove();
            done(value.map_err(|error| anyhow::anyhow!("Could not read the page. {error}")));
        })),
    );
}

impl Pages {
    #[cfg(feature = "gui-smoke")]
    pub fn mount(container: &gtk::Fixed, browser: Browser, data_dir: &Path) -> Result<Rc<Self>> {
        let layout =
            crate::ui::standalone_layout(container.allocated_width(), container.allocated_height());
        #[cfg(feature = "sync")]
        let pages = Self::mount_in_window_with_sync(
            container,
            browser,
            data_dir,
            layout,
            SyncConfig::for_tests(),
            None,
        )?;
        #[cfg(not(feature = "sync"))]
        let pages = Self::mount_in_window(container, browser, data_dir, layout)?;
        let weak = Rc::downgrade(&pages);
        container.connect_size_allocate(move |container, allocation| {
            if let Some(pages) = weak.upgrade() {
                let size = container
                    .toplevel()
                    .and_then(|widget| widget.downcast::<gtk::Window>().ok())
                    .map_or((allocation.width(), allocation.height()), |window| {
                        (window.allocated_width(), window.allocated_height())
                    });
                pages.set_layout(crate::ui::standalone_layout(size.0, size.1));
            }
        });
        Ok(pages)
    }

    #[cfg(not(feature = "sync"))]
    pub(crate) fn mount_in_window(
        container: &gtk::Fixed,
        browser: Browser,
        data_dir: &Path,
        layout: WindowLayout,
    ) -> Result<Rc<Self>> {
        Self::mount_inner(container, browser, data_dir, layout)
    }

    #[cfg(feature = "sync")]
    pub(crate) fn mount_in_window_with_sync(
        container: &gtk::Fixed,
        browser: Browser,
        data_dir: &Path,
        layout: WindowLayout,
        sync_config: SyncConfig,
        logins: Option<std::sync::Arc<crate::logins::Logins>>,
    ) -> Result<Rc<Self>> {
        Self::mount_inner(container, browser, data_dir, layout, sync_config, logins)
    }

    fn mount_inner(
        container: &gtk::Fixed,
        browser: Browser,
        data_dir: &Path,
        layout: WindowLayout,
        #[cfg(feature = "sync")] sync_config: SyncConfig,
        #[cfg(feature = "sync")] logins: Option<std::sync::Arc<crate::logins::Logins>>,
    ) -> Result<Rc<Self>> {
        let context = context::PageContext::new(data_dir)?;
        let budget = crate::budget::Budget::of_machine()?;
        #[cfg(feature = "sync")]
        let (sync_tx, sync_rx) = async_channel::bounded::<()>(1);
        #[cfg(feature = "sync")]
        let sync = {
            let secrets: Box<dyn crate::sync::SecretStore> = match sync_config.secret_store {
                #[cfg(any(test, debug_assertions, feature = "gui-smoke"))]
                SecretStoreKind::File => Box::new(crate::sync::FileSecret::for_data_dir(data_dir)),
                SecretStoreKind::Keyring => {
                    Box::new(crate::sync::KeyringSecret::for_data_dir(data_dir))
                }
            };
            crate::sync::Sync::start(crate::sync::Start {
                device: crate::sync::DeviceLabel {
                    name: sync_config.resolved_device_name(),
                    kind: crate::sync::DeviceKind::Desktop,
                },
                secrets,
                wake: std::sync::Arc::new(move || {
                    let _ = sync_tx.try_send(());
                }),
                installation: crate::sync::Installation::of(data_dir),
            })
        };
        #[cfg(feature = "sync")]
        if let Some(vault) = logins.as_ref() {
            vault.set_wake(sync.poker());
        }
        let pages = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            browser: RefCell::new(browser),
            permissions: RefCell::new(permissions::Manager::new(
                data_dir,
                context.engine().clone(),
            )),
            errands: errand::Errands::new(context.clone()),
            context,
            panes: panes::Panes::load(data_dir),
            branches: Branches {
                hidden: RefCell::new(Vec::new()),
                background: RefCell::new(Vec::new()),
                queued: RefCell::new(Vec::new()),
                clock: Cell::new(0),
                live: RefCell::new(None),
                dormant: RefCell::new(Vec::new()),
                candidate: RefCell::new(None),
                candidate_live: Cell::new(None),
                candidate_saved: RefCell::new(None),
            },
            container: container.clone(),
            layout: Cell::new(layout),
            views: RefCell::new(Vec::new()),
            scale_views: live::page_scale::Views::default(),
            mute: RefCell::new(mute::MutePolicy::default()),
            hold: RefCell::new(None),
            resting_pictures: RefCell::default(),
            chrome: RefCell::new(None),
            commands: RefCell::new(std::collections::VecDeque::new()),
            retiring: RefCell::new(Vec::new()),
            #[cfg(feature = "gui-smoke")]
            checkpoint: RefCell::new(None),
            #[cfg(feature = "gui-smoke")]
            before_revival: RefCell::new(None),
            #[cfg(feature = "gui-smoke")]
            placement_observer: RefCell::new(None),
            #[cfg(feature = "gui-smoke")]
            release_observer: RefCell::new(None),
            budget,
            loading_publish_scheduled: Cell::new(false),
            sampling: Cell::new(false),
            sample_started: Cell::new(None),
            sample_scheduled: Cell::new(false),
            memory_epoch: Cell::new(0),
            cooling: Cell::new(false),
            releases: Cell::new(0),
            memory_drop: RefCell::new(None),
            continuation: RefCell::new(None),
            observer: RefCell::new(None),
            start: Cell::new(None),
            settle_undo: RefCell::new(None),
            removed_bookmark: RefCell::new(None),
            next_bookmark_undo: Cell::new(0),
            fullscreen: RefCell::new(None),
            deleted: RefCell::new(None),
            #[cfg(feature = "sync")]
            sync,
            #[cfg(feature = "sync")]
            sync_logins: logins,
            #[cfg(feature = "sync")]
            pumping_sync: Cell::new(false),
        });
        #[cfg(feature = "sync")]
        {
            let weak = Rc::downgrade(&pages);
            glib::MainContext::default().spawn_local(async move {
                while sync_rx.recv().await.is_ok() {
                    let Some(pages) = weak.upgrade() else { break };
                    pages.sync_pump();
                }
            });
        }
        let page = LivePage::new(container, Rc::downgrade(&pages), &pages.context)?;

        *pages.branches.live.borrow_mut() = Some(Rc::new(page));
        let weak = Rc::downgrade(&pages);
        pages.context.observe(move |event| {
            if let Some(pages) = weak.upgrade() {
                pages.receive(event);
            }
        });
        let weak = Rc::downgrade(&pages);
        pages
            .context
            .record_downloads(move |visit, path, size, source| {
                let pages = weak
                    .upgrade()
                    .ok_or_else(|| anyhow::anyhow!("The window was closed."))?;
                if !pages.read(|b| b.contains_visit(visit))? {
                    return Ok(());
                }
                let result = pages
                    .browser
                    .borrow_mut()
                    .record_download(visit, path, size, source);
                result.map(|_| ())
            });
        let weak = Rc::downgrade(&pages);
        glib::timeout_add_local(std::time::Duration::from_secs(5), move || {
            let Some(pages) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            pages.sample_memory();
            glib::ControlFlow::Continue
        });
        BACKGROUND_WINDOWS.with(|windows| windows.borrow_mut().push(Rc::downgrade(&pages)));
        pages.context.blocking.start();
        Ok(pages)
    }

    #[cfg(feature = "gui-smoke")]
    fn page(&self) -> Rc<LivePage> {
        self.branches
            .live
            .borrow()
            .as_ref()
            .expect("mounted page")
            .clone()
    }

    pub fn read<T>(&self, query: impl FnOnce(&Browser) -> T) -> T {
        query(&self.browser.borrow())
    }

    pub fn export_bookmarks_html(&self) -> Result<String> {
        self.browser.borrow().export_bookmarks_html()
    }

    pub fn import_bookmarks_html(&self, html: &str) -> Result<usize> {
        self.browser.borrow_mut().import_bookmarks_html(html)
    }

    pub fn import_pages(
        &self,
        source: &str,
        pages: &[crate::browser::ImportedPage],
        bookmarks: &[crate::browser::ImportedBookmark],
    ) -> Result<usize> {
        self.browser
            .borrow_mut()
            .import_pages(source, pages, bookmarks)
    }

    /// Fetches outside a page with its cookies, without redirects or disk storage.
    pub fn fetch(
        &self,
        url: &Url,
        cancel: Option<&gio::Cancellable>,
        done: impl FnOnce(Result<Fetched>) + 'static,
    ) {
        self.context.engine().fetch(url, cancel, Box::new(done));
    }

    pub(crate) async fn fetch_without_cookies(&self, url: &Url, limit: usize) -> Result<Fetched> {
        self.context.fetch_without_cookies(url, limit).await
    }

    #[cfg(feature = "gui-smoke")]
    pub fn check_blocklists(&self, now: std::time::SystemTime) {
        self.context.blocking.check(now);
    }

    /// Runs an unmapped page with shared website data and no Canopy visit or capture.
    /// Dropping its ticket cancels it without calling back.
    pub fn run_errand(
        &self,
        url: &Url,
        linger: std::time::Duration,
        done: impl FnOnce(ErrandEnd) + 'static,
    ) -> ErrandTicket {
        self.errands.run(url, linger, Box::new(done))
    }

    #[cfg(feature = "gui-smoke")]
    pub fn set_errand_load_limit(&self, limit: std::time::Duration) {
        self.errands.set_load_limit(limit);
    }

    #[cfg(feature = "gui-smoke")]
    pub fn errand_pages(&self) -> usize {
        self.errands.open_pages()
    }

    pub fn favicons(&self) -> Rc<Favicons> {
        self.context.favicons()
    }

    pub fn sandbox_enabled(&self) -> bool {
        self.context.engine().sandbox_enabled()
    }

    pub fn observe(&self, callback: impl Fn(PageEvent) + 'static) {
        *self.observer.borrow_mut() = Some(Rc::new(callback));
    }

    // Clone the observer and end every state borrow before WebKit, GTK or Ui can reenter.
    fn receive(&self, event: PageEvent) {
        if matches!(event, PageEvent::BlockingStoreReady) {
            self.drain_commands();
            self.start_background();
            return;
        }
        if matches!(event, PageEvent::Changed | PageEvent::BranchMoved) {
            self.reconcile_resting_pictures();
        }
        #[cfg(feature = "sync")]
        if matches!(
            event,
            PageEvent::Changed | PageEvent::BranchMoved | PageEvent::Deleted { .. }
        ) && !self.pumping_sync.get()
        {
            self.sync.poke();
        }
        let settled = matches!(event, PageEvent::Loading(false));
        let continuation_selected = self.continuation.borrow().as_ref().is_none_or(|c| {
            self.branches
                .live
                .borrow()
                .as_ref()
                .is_some_and(|page| page.owns(c.state.ticket()))
        });
        if continuation_selected {
            if matches!(event, PageEvent::Error(_)) {
                self.advance_continuation(ContinuationEvent::Failed);
            }
            if matches!(event, PageEvent::Loading(false)) {
                if let Some(ticket) = self.advance_continuation(ContinuationEvent::Finished) {
                    self.schedule_continuation(ticket);
                }
            }
            let pending = self
                .branches
                .live
                .borrow()
                .as_ref()
                .and_then(|page| page.pending_ticket());
            self.advance_continuation(ContinuationEvent::Pending(pending));
        }
        let observer = self.observer.borrow().clone();
        if let Some(observer) = observer {
            observer(event);
        }
        if settled {
            self.sample_memory();
        }
    }

    fn selected_changed(&self) {
        self.publish_loading();
        // Another page took the window; the fullscreen one cannot keep covering it.
        let fullscreen = self.fullscreen.borrow().as_ref().map(|w| w.upgrade());
        if let Some(view) = fullscreen {
            let selected = self
                .branches
                .live
                .borrow()
                .as_ref()
                .map(|p| p.native.clone());
            let shown = |v: &Rc<dyn EngineView>| {
                selected.as_ref().is_some_and(|s| s.widget() == v.widget())
            };
            if view.as_ref().is_none_or(|v| !shown(v)) {
                *self.fullscreen.borrow_mut() = None;
                self.fullscreen_changed(false);
            }
            if let Some(view) = view.filter(|v| !shown(v)) {
                view.evaluate(
                    "document.exitFullscreen?.().catch(() => {})",
                    World::Page,
                    None,
                    None,
                );
                if let Some(window) = self.container.toplevel().and_downcast::<gtk::Window>() {
                    window.unfullscreen();
                }
            }
        }
        let observer = self.observer.borrow().clone();
        if let Some(observer) = observer {
            observer(PageEvent::Selected);
        }
        self.publish_page_scale();
    }

    fn advance_continuation(&self, event: ContinuationEvent) -> Option<LoadTicket> {
        let mut pending = self.continuation.borrow_mut();
        let c = pending.as_mut()?;
        if let Some(state) = c.state.transition(event) {
            c.state = state;
            if let ContinuationState::Ready { ticket, .. } = state {
                return Some(ticket);
            }
        } else {
            pending.take();
        }
        None
    }

    fn committed(self: &Rc<Self>, ticket: LoadTicket, visit: VisitId) {
        self.select_candidate(ticket);
        if !self
            .branches
            .live
            .borrow()
            .as_ref()
            .is_some_and(|p| p.owns(ticket))
        {
            if self.companion().is_some_and(|p| p.owns(ticket)) {
                self.receive(PageEvent::Changed);
            }
            return;
        }
        self.cancel_stale_opening(visit);
        let same_document = self
            .branches
            .live
            .borrow()
            .as_ref()
            .is_some_and(|page| !page.native.is_loading());
        if let Some(ticket) = self.advance_continuation(ContinuationEvent::Commit {
            ticket,
            visit,
            same_document,
        }) {
            self.schedule_continuation(ticket);
        }
        self.receive(PageEvent::Changed);
    }

    fn schedule_continuation(&self, ticket: LoadTicket) {
        // Native commit handling must finish binding before the continuation runs.
        let weak = self.me.clone();
        glib::idle_add_local_once(move || {
            let Some(pages) = weak.upgrade() else { return };
            if pages.branches.live.borrow().is_none() {
                return;
            }
            let continuation = {
                let mut pending = pages.continuation.borrow_mut();
                if pending.as_ref().is_some_and(|c| matches!(c.state, ContinuationState::Ready { ticket: committed, .. } if committed == ticket)) {
                    pending.take()
                } else { None }
            };
            let Some(PendingContinuation {
                state: ContinuationState::Ready { visit, .. },
                action,
            }) = continuation
            else {
                return;
            };
            match action {
                Continuation::BranchPalette => {
                    pages.receive(PageEvent::OpenBranchPalette { visit })
                }
                Continuation::Saved(id) => {
                    if let Err(error) = pages.go(Go::Saved(id)) {
                        pages.receive(PageEvent::Error(error.to_string()));
                    }
                }
                Continuation::Path(second) => {
                    let result = pages.go(Go::Address {
                        url: second,
                        target: NavigationTarget::ChildOf(visit),
                    });
                    if let Err(error) = result {
                        pages.receive(PageEvent::Error(error.to_string()));
                    }
                }
            }
        });
    }

    pub fn cancel_path_continuation(&self) {
        if self
            .continuation
            .borrow()
            .as_ref()
            .is_some_and(|c| matches!(c.action, Continuation::Path(_)))
        {
            self.cancel_continuation();
        }
    }

    pub fn cancel_continuation(&self) {
        self.end_hold();
        self.advance_continuation(ContinuationEvent::Discard);
    }

    fn cancel_candidate(&self) {
        self.cancel_opening();
        self.publish_loading();
        let weak = self.me.clone();
        glib::idle_add_local_once(move || {
            let Some(pages) = weak.upgrade() else { return };
            if pages.retired_selected() && pages.branches.candidate.borrow().is_none() {
                let result = LivePage::new(&pages.container, pages.me.clone(), &pages.context);
                match result {
                    Ok(page) => {
                        if let Err(error) = pages.browser.borrow_mut().show_start() {
                            pages.receive(PageEvent::Error(error.to_string()));
                        }
                        pages.promote_live(Rc::new(page));
                    }
                    Err(error) => pages.receive(PageEvent::Error(error.to_string())),
                }
            }
        });
        self.end_hold();
        let page = self.branches.candidate.borrow_mut().take();
        if let Some(page) = page {
            if page.background_visit().is_some() {
                // Opened but left before it appeared: still unseen, so muted, in a slot and timed.
                page.unadopt();
                let stamp = page.last_shown.get();
                let view = page.view();
                self.branches.background.borrow_mut().push(Hidden {
                    page,
                    last_shown: stamp,
                });
                self.arm_background_timeout(view);
            } else if let Some(last_shown) = self.branches.candidate_live.take() {
                page.cancel_foreground();
                page.native.widget().set_child_visible(false);
                let mut hidden = self.branches.hidden.borrow_mut();
                let index = hidden
                    .iter()
                    .position(|h| h.last_shown > last_shown)
                    .unwrap_or(hidden.len());
                hidden.insert(index, Hidden { page, last_shown });
                drop(hidden);
                self.receive(PageEvent::Changed);
            } else {
                page.cancel();
            }
        }
        if let Some((_, saved)) = self.branches.candidate_saved.borrow_mut().take() {
            self.remember_checkpoint(saved);
        }
    }

    fn candidate_page(&self, visit: Option<VisitId>) -> Result<Rc<LivePage>> {
        self.cancel_candidate();
        let selected = self.branches.live.borrow().clone();
        if let Some(selected) = selected {
            selected.cancel_foreground();
        }
        self.prepare_candidate(visit)
    }

    fn prepare_candidate(&self, visit: Option<VisitId>) -> Result<Rc<LivePage>> {
        let saved = visit.and_then(|visit| {
            let mut dormant = self.branches.dormant.borrow_mut();
            let index = dormant
                .iter()
                .rposition(|saved| saved.entries.iter().any(|e| e.visit == visit))?;
            // A noncurrent restored POST cannot be replaced in WebKit's list by GET.
            // Keep this checkpoint intact and open that visit in a fresh branch instead.
            let saved = &dormant[index];
            if saved.entries.iter().any(|e| e.visit == visit && e.post)
                && saved
                    .entries
                    .get(saved.current)
                    .is_none_or(|e| e.visit != visit)
            {
                return None;
            }
            Some((index, dormant.remove(index)))
        });
        let page = match (saved.as_ref().map(|(_, saved)| saved), visit) {
            (Some(saved), Some(visit)) => {
                LivePage::revive(
                    &self.container,
                    self.me.clone(),
                    &self.context,
                    saved,
                    visit,
                )?
                .0
            }
            _ => LivePage::empty(&self.container, self.me.clone(), &self.context)?,
        };
        *self.branches.candidate_saved.borrow_mut() = saved;
        page.native.widget().set_child_visible(false);

        let page = Rc::new(page);
        *self.branches.candidate.borrow_mut() = Some(page.clone());
        Ok(page)
    }

    fn cold_restore(&self, visit: VisitId) -> Result<()> {
        self.cold_restore_with_step(visit, Step::Switch)
    }

    fn cold_restore_with_step(&self, visit: VisitId, step: Step) -> Result<()> {
        self.cancel_candidate();
        let selected = self.branches.live.borrow().clone();
        if let Some(selected) = selected {
            selected.cancel_foreground();
        }
        let page = Rc::new(LivePage::empty(
            &self.container,
            self.me.clone(),
            &self.context,
        )?);
        page.native.widget().set_child_visible(false);

        *self.branches.candidate.borrow_mut() = Some(page.clone());
        page.restore_with_step(visit, step)
    }

    fn route(&self, visit: VisitId) -> Result<()> {
        self.route_step(visit, Go::Visit(visit), Step::Switch)
    }

    fn route_with_retry(&self, visit: VisitId, retry: Go) -> Result<()> {
        self.route_step(visit, retry, Step::Switch)
    }

    pub(super) fn route_step(&self, visit: VisitId, retry: Go, step: Step) -> Result<()> {
        if self
            .companion()
            .is_some_and(|p| p.current_visit() == Some(visit))
        {
            self.focus_other(step)?;
            self.focus();
            return Ok(());
        }
        let retiring = self
            .retiring
            .borrow()
            .iter()
            .any(|page| page.contains(visit));
        let retired = self
            .branches
            .live
            .borrow()
            .clone()
            .filter(|page| page.retired());
        let target_retired = if let Some(page) = retired.filter(|page| page.contains(visit)) {
            let forest =
                self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
            page.current_visit() == Some(visit)
                || forest.is_settled(visit)
                || forest
                    .trees()
                    .iter()
                    .any(|t| Some(t.id) == forest.tree_of(visit) && !t.place.is_tab())
        } else {
            false
        };
        if retiring || target_retired {
            self.cancel_candidate();
            self.queue_go(retry, false);
            return Ok(());
        }
        let candidate = self.branches.candidate.borrow().clone();
        if candidate
            .as_ref()
            .is_some_and(|p| p.pending_visit() == Some(visit))
        {
            return Ok(());
        }
        self.cancel_candidate();
        self.branches
            .queued
            .borrow_mut()
            .retain(|(_, v)| *v != visit);
        let background = self
            .branches
            .background
            .borrow()
            .iter()
            .position(|h| h.page.background_visit() == Some(visit));
        if let Some(index) = background {
            let hidden = self.branches.background.borrow_mut().remove(index);
            hidden.page.adopt();
            if hidden.page.current_visit().is_some() {
                hidden.page.select_with_step(step)?;
                self.promote_live(hidden.page);
                self.receive(PageEvent::Changed);
            } else {
                *self.branches.candidate.borrow_mut() = Some(hidden.page);
            }
            self.start_background();
            return Ok(());
        }
        let selected = self
            .branches
            .live
            .borrow()
            .clone()
            .filter(|page| !page.retired());
        if let Some(page) = selected {
            if page.current_visit() == Some(visit) || page.pending_visit() == Some(visit) {
                return Ok(());
            }
            if self.read(|b| b.visit(visit))?.opened_at.is_some() && page.contains(visit) {
                return if page.requires_get(visit) {
                    self.cold_restore_with_step(visit, step)
                } else {
                    page.restore_with_step(visit, step)
                };
            }
        }
        let index = self
            .branches
            .hidden
            .borrow()
            .iter()
            .rposition(|h| h.page.contains(visit));
        let dormant_stamp = self
            .branches
            .dormant
            .borrow()
            .iter()
            .filter(|saved| saved.entries.iter().any(|e| e.visit == visit))
            .map(|saved| saved.last_shown)
            .max();
        let index = index.filter(|index| {
            dormant_stamp
                .is_none_or(|stamp| self.branches.hidden.borrow()[*index].last_shown >= stamp)
        });
        if let Some(index) = index {
            let hidden = self.branches.hidden.borrow_mut().remove(index);
            if hidden.page.current_visit() == Some(visit) {
                hidden.page.select_with_step(step)?;
                self.promote_live(hidden.page);
                self.receive(PageEvent::Changed);
                let loading = self
                    .branches
                    .live
                    .borrow()
                    .as_ref()
                    .is_some_and(|p| p.native.is_loading());
                self.receive(PageEvent::Loading(loading));
                return Ok(());
            }
            self.branches.candidate_live.set(Some(hidden.last_shown));
            *self.branches.candidate.borrow_mut() = Some(hidden.page.clone());
            self.receive(PageEvent::Changed);
            return hidden.page.restore_with_step(visit, step);
        }
        self.candidate_page(Some(visit))?
            .restore_revived_with_step(visit, step)
    }

    fn select_candidate(&self, ticket: LoadTicket) {
        let candidate = self.branches.candidate.borrow().clone();
        let Some(candidate) = candidate.filter(|p| p.owns(ticket)) else {
            return;
        };
        self.branches.candidate.borrow_mut().take();
        self.branches.candidate_live.take();
        self.branches.candidate_saved.borrow_mut().take();
        self.promote(candidate);
    }

    fn replace_selected_view(&self, incoming: &Rc<LivePage>) -> Option<Rc<LivePage>> {
        self.clear_pending_permissions();
        let outgoing = self.branches.live.borrow().clone();
        if let Some(outgoing) = &outgoing {
            self.capture_leaving_rest(outgoing, incoming);
        }
        self.branches.live.borrow_mut().replace(incoming.clone())
    }

    fn promote_live(&self, incoming: Rc<LivePage>) {
        self.answer_form_return(false);
        self.end_hold();
        let last_shown = self.branches.clock.get();
        self.branches.clock.set(last_shown + 1);
        incoming.last_shown.set(last_shown + 1);
        let old = self.replace_selected_view(&incoming);
        let focus = old.as_ref().is_some_and(|p| p.native.widget().is_focus());
        if let Some(old) = old.as_ref() {
            old.close_find();
        }
        let outgoing = self.place_selection(&incoming, old);
        incoming.show();
        if let Some(old) = outgoing {
            old.native.widget().set_child_visible(false);
            if old.retired() {
                self.release_outgoing(old);
            } else {
                // A later checkpoint of this page must sort where the hidden page did.
                old.last_shown.set(last_shown);
                self.branches.hidden.borrow_mut().push(Hidden {
                    page: old,
                    last_shown,
                });
            }
        }
        if focus {
            incoming.focus();
        }
        self.receive(PageEvent::Login(LoginEvent::NewDocument));
        incoming.refresh_login();
        self.selected_changed();
        let weak = self.me.clone();
        glib::idle_add_local_once(move || {
            if let Some(pages) = weak.upgrade() {
                pages.sample_memory();
            }
        });
    }

    fn promote(&self, candidate: Rc<LivePage>) {
        self.answer_form_return(false);
        if self.retired_selected() || self.changing_panes(&candidate) {
            self.promote_live(candidate);
            return;
        }
        self.end_hold();
        let last_shown = self.branches.clock.get();
        self.branches.clock.set(last_shown + 1);
        candidate.last_shown.set(last_shown + 1);
        let old = self.replace_selected_view(&candidate);
        let focus = old
            .as_ref()
            .is_some_and(|page| page.native.widget().is_focus());
        if let Some(old) = old {
            old.close_find();
            self.hold_page(old, &candidate, last_shown);
        } else {
            candidate.show();
        }
        if focus {
            candidate.focus();
        }
        self.selected_changed();
        // Native commit notification advances its continuation before emitting login events.
        candidate.refresh_login();
    }

    /// Only the real outgoing view covers the incoming view. All work belongs
    /// to this hold and is cancelled before the outgoing page is checkpointed.
    fn hold_page(&self, old: Rc<LivePage>, incoming: &LivePage, last_shown: u64) {
        incoming.show();
        let incoming = &incoming.native;
        let cancel = gio::Cancellable::new();
        *self.hold.borrow_mut() = Some(Hold {
            last_shown,
            outgoing: old.clone(),
            cancel: cancel.clone(),
            cap: None,
        });
        if let Some(window) = old.native.widget().window() {
            window.set_pass_through(true);
        }
        self.place_view(incoming.widget()); // also raises the chrome
        #[cfg(feature = "gui-smoke")]
        self.release_event(&old, ReleasePhase::Holding);
        let weak = self.me.clone();
        let cap = glib::timeout_add_local_once(std::time::Duration::from_millis(1000), move || {
            if let Some(pages) = weak.upgrade() {
                if let Some(hold) = pages.hold.borrow_mut().as_mut() {
                    hold.cap.take();
                }
                pages.end_hold();
            }
        });
        self.hold.borrow_mut().as_mut().unwrap().cap = Some(cap);
        let weak = self.me.clone();
        let target = Rc::downgrade(incoming);
        incoming.call_async(
            "while (!document.body) await new Promise(r => requestAnimationFrame(r)); await new Promise(r => requestAnimationFrame(r)); await new Promise(r => requestAnimationFrame(r)); return true;",
            World::Hold, Some(&cancel.clone()),
            Box::new(move |result| {
                if cancel.is_cancelled() || result.is_err() { return; }
                let Some(view) = target.upgrade() else { return; };
                let next_cancel = cancel.clone();
                view.snapshot(Some(&cancel),
                    Box::new(move |result| {
                        if next_cancel.is_cancelled() || result.is_err() { return; }
                        drop(result); // rendering signal only; never paint the image
                        let Some(view) = target.upgrade() else { return; };
                        let done_cancel = next_cancel.clone();
                        view.call_async(
                            "await new Promise(r => requestAnimationFrame(r)); return true;",
                            World::Hold, Some(&next_cancel),
                            Box::new(move |result| {
                                if !done_cancel.is_cancelled() && result.is_ok() {
                                    if let Some(pages) = weak.upgrade() { pages.end_hold(); }
                                }
                            }));
                    }));
            }));
    }

    fn end_hold(&self) {
        let hold = self.hold.borrow_mut().take();
        if let Some(hold) = hold {
            hold.cancel.cancel();
            if let Some(cap) = hold.cap {
                cap.remove();
            }
            hold.outgoing.native.widget().set_child_visible(false);
            #[cfg(feature = "gui-smoke")]
            self.release_event(&hold.outgoing, ReleasePhase::Hidden);
            if hold.outgoing.retired() {
                self.release_outgoing(hold.outgoing);
                self.receive(PageEvent::Changed);
                return;
            }
            if hold.outgoing.current_visit().is_some() {
                hold.outgoing.last_shown.set(hold.last_shown);
                self.branches.hidden.borrow_mut().push(Hidden {
                    page: hold.outgoing,
                    last_shown: hold.last_shown,
                });
            }
            self.receive(PageEvent::Changed);
            self.drain_commands();
            self.sample_memory();
        }
    }

    fn busy(&self) -> bool {
        self.releases.get() != 0 || self.hold.borrow().is_some()
    }

    fn drain_commands(&self) {
        self.publish_loading();
        let count = self.commands.borrow().len();
        for _ in 0..count {
            if self.context.blocking.startup_pending()
                || self.busy()
                || !self.retiring.borrow().is_empty()
                || self.retired_selected()
                    && matches!(
                        self.commands.borrow().front(),
                        Some(Command::Go(queued)) if queued.reparent
                    )
            {
                break;
            }
            let command = self.commands.borrow_mut().pop_front();
            let Some(command) = command else { break };
            let result = match command {
                Command::Go(queued) => {
                    let QueuedGo {
                        mut go,
                        continuation,
                        reparent,
                        ..
                    } = *queued;
                    if let Go::Address { target, .. } | Go::AddressFromChrome { target, .. } =
                        &mut go
                    {
                        if reparent && matches!(target, NavigationTarget::ChildOf(_)) {
                            *target = self
                                .read(|b| b.snapshot())
                                .ok()
                                .and_then(|s| s.current)
                                .map_or(NavigationTarget::Root, NavigationTarget::ChildOf);
                        }
                    }
                    let result = self.go(go);
                    if let Some(continuation) = continuation {
                        self.continue_with(continuation);
                    }
                    result
                }
                Command::Settle(tree, away) => self.settle_tree(tree, away),
                Command::CloseCurrentBranch(here) => self.close_current_branch(here),
                Command::PutAway(head) => self.put_away_branch(head),
                Command::PutAwayDormant(batch) => self.put_away_dormant(batch),
                Command::CloseColumnPage(head, expected) => self.close_column_page(head, expected),
                Command::Tidy(scope) => self.tidy(scope),
                Command::Dismiss(head, done) => self.dismiss_with(head, done),
                Command::DropLater(id, done) => self.drop_later(id, done),
                Command::Session(verb) => self.session(verb),
                Command::OpenBeside(child) => self.open_beside(child),
                Command::ShowBeside {
                    source,
                    visit,
                    target,
                } => self.show_beside(source, visit, target),
                Command::MovePages { what, to } => self.move_pages(what, to),
                Command::Reload(document) => self.reload_for(document),
                #[cfg(feature = "sync")]
                Command::SyncPump => {
                    self.sync_pump();
                    Ok(())
                }
            };
            if let Err(error) = result {
                self.receive(PageEvent::Error(error.to_string()));
            }
        }
    }

    #[cfg(feature = "gui-smoke")]
    pub fn background_view(&self, visit: VisitId) -> Option<engine::webkit::NativeView> {
        self.branches
            .background
            .borrow()
            .iter()
            .find(|h| h.page.background_visit() == Some(visit))
            .map(|h| engine::webkit::webkit_view_for_tests(&*h.page.native).clone())
    }

    /// The shown page is loading.
    pub fn selected_loading(&self) -> bool {
        self.branches
            .live
            .borrow()
            .as_ref()
            .is_some_and(|page| page.native.is_loading())
    }

    /// The shown page's visible text, cut at `limit` characters.
    pub fn selected_text(&self, limit: usize, done: impl FnOnce(Result<String>) + 'static) {
        let Some(native) = self
            .branches
            .live
            .borrow()
            .as_ref()
            .map(|p| p.native.clone())
        else {
            return done(Err(anyhow::anyhow!("No page is shown.")));
        };
        visible_text(
            &*native,
            limit,
            "The shown page did not give its text in time.",
            done,
        );
    }

    /// Current documents of retained, previously shown pages; no database reads.
    pub fn hidden_visits(&self) -> std::collections::HashSet<VisitId> {
        self.branches
            .hidden
            .borrow()
            .iter()
            .filter_map(|h| h.page.current_visit())
            .chain(self.companion().and_then(|p| p.current_visit()))
            .collect()
    }

    /// Pages the owner can hear: the selected page and hidden ones, when WebKit reports them
    /// playing sound and they are not muted. Never-seen background pages stay muted, so they
    /// never count.
    pub fn playing_visits(&self) -> std::collections::HashSet<VisitId> {
        let audible = |page: &LivePage| page.native.is_playing_audio() && !page.native.is_muted();
        let live = self.branches.live.borrow();
        let hidden = self.branches.hidden.borrow();
        live.iter()
            .map(|page| &**page)
            .chain(hidden.iter().map(|h| &*h.page))
            .chain(self.companion().as_deref())
            .filter(|page| audible(page))
            .filter_map(LivePage::current_visit)
            .collect()
    }

    pub fn muted_visits(&self) -> std::collections::HashSet<VisitId> {
        self.mute.borrow().muted_visits()
    }

    pub fn muted_trees(&self) -> std::collections::HashSet<TreeId> {
        self.mute.borrow().muted_trees()
    }

    pub(super) fn is_visit_user_muted(&self, visit: VisitId) -> bool {
        let tree = self
            .read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))
            .ok()
            .and_then(|forest| forest.tree_of(visit));
        self.mute.borrow().is_visit_muted(visit, tree)
    }

    pub fn set_page_muted(&self, visit: VisitId, muted: bool) -> Result<()> {
        let forest =
            self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
        self.mute
            .borrow_mut()
            .set_visit_muted(visit, forest.tree_of(visit), muted);
        self.sync_user_mutes(&forest);
        self.receive(PageEvent::Changed);
        Ok(())
    }

    pub fn set_tree_muted(&self, tree: TreeId, muted: bool) -> Result<()> {
        let forest =
            self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
        self.mute.borrow_mut().set_tree_muted(tree, &forest, muted);
        self.sync_user_mutes(&forest);
        self.receive(PageEvent::Changed);
        Ok(())
    }

    fn sync_user_mutes(&self, forest: &ForestProjection) {
        let policy = self.mute.borrow();
        let sync_page = |page: &LivePage| {
            let visit = page.current_visit().or_else(|| page.background_visit());
            let muted = visit.is_some_and(|id| policy.is_visit_muted(id, forest.tree_of(id)));
            page.set_user_muted(muted);
        };
        if let Some(page) = self.branches.live.borrow().as_ref() {
            sync_page(page);
        }
        if let Some(page) = self.companion() {
            sync_page(&page);
        }
        for hidden in self.branches.hidden.borrow().iter() {
            sync_page(&hidden.page);
        }
        if let Some(page) = self.branches.candidate.borrow().as_ref() {
            sync_page(page);
        }
        for bg in self.branches.background.borrow().iter() {
            sync_page(&bg.page);
        }
    }

    fn shown_live_view(&self) -> Option<Rc<dyn EngineView>> {
        let page = self.branches.live.borrow();
        let page = page.as_ref()?;
        (page.current_visit().is_some() && !page.retired()).then(|| page.native.clone())
    }

    pub fn show_inspector(&self) {
        if let Some(view) = self.shown_live_view() {
            view.show_inspector();
        }
    }

    pub fn toggle_inspector(&self) {
        if let Some(view) = self.shown_live_view() {
            view.toggle_inspector();
        }
    }

    pub fn print(&self) {
        if let Some(view) = self.shown_live_view() {
            glib::idle_add_local_once(move || view.print());
        }
    }

    /// The page Back would open from the selected page, for the chrome to name.
    pub(crate) fn back_target(
        &self,
        forest: &ForestProjection,
    ) -> Option<crate::chrome::strip::Previous> {
        let page = self.branches.live.borrow().clone()?;
        page.back_target(forest)
    }

    pub fn loaded_visits(&self) -> std::collections::HashSet<VisitId> {
        self.branches
            .background
            .borrow()
            .iter()
            .filter_map(|h| h.page.current_visit())
            .collect()
    }

    fn queue_background(&self, visit: VisitId) {
        let open = self
            .read(|b| {
                let forest = ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?)?;
                Ok::<_, anyhow::Error>(
                    forest.is_waiting(visit)
                        && forest.tree_of(visit).is_some_and(|id| {
                            forest
                                .trees()
                                .iter()
                                .any(|t| t.id == id && t.place.is_tab())
                        }),
                )
            })
            .unwrap_or(false);
        if open {
            let stamp = QUEUE_CLOCK.with(|clock| {
                let stamp = clock.get() + 1;
                clock.set(stamp);
                stamp
            });
            self.branches.queued.borrow_mut().push((stamp, visit));
            self.start_background();
            self.sample_memory();
        }
    }

    fn start_background(&self) {
        if SCHEDULING_BACKGROUND.with(|scheduling| scheduling.replace(true)) {
            return;
        }
        let windows: Vec<_> = BACKGROUND_WINDOWS.with(|registry| {
            let mut registry = registry.borrow_mut();
            registry.retain(|window| window.strong_count() != 0);
            registry.iter().filter_map(Weak::upgrade).collect()
        });
        loop {
            // A background page you opened keeps its slot until it commits.
            let running: usize = windows
                .iter()
                .map(|window| {
                    let opening = window
                        .branches
                        .candidate
                        .borrow()
                        .as_ref()
                        .is_some_and(|p| {
                            p.background_visit().is_some() && p.current_visit().is_none()
                        });
                    window
                        .branches
                        .background
                        .borrow()
                        .iter()
                        .filter(|h| {
                            h.page.never_seen().is_some() && h.page.current_visit().is_none()
                        })
                        .count()
                        + usize::from(opening)
                })
                .sum();
            if running >= 3 {
                break;
            }
            let window = windows
                .iter()
                .filter(|window| {
                    !window.context.blocking.startup_pending()
                        && !window.busy()
                        && !window.cooling.get()
                        && LATEST_MEMORY_SAMPLE
                            .with(|sample| sample.get())
                            .is_some_and(|used| {
                                let reserve = BACKGROUND_STARTS
                                    .with(|n| {
                                        n.get()
                                            .saturating_sub(SAMPLE_STARTS.with(Cell::get))
                                            .saturating_add(1)
                                    })
                                    .saturating_mul(BACKGROUND_PAGE_RESERVE);
                                used.saturating_add(reserve) <= window.budget.bytes()
                            })
                })
                .filter_map(|window| {
                    window
                        .branches
                        .queued
                        .borrow()
                        .last()
                        .map(|(stamp, _)| (*stamp, window))
                })
                .max_by_key(|(stamp, _)| *stamp)
                .map(|(_, window)| window);
            let Some(window) = window else { break };
            let (stamp, visit) = window.branches.queued.borrow_mut().pop().unwrap();
            let Ok(page) = LivePage::empty(&window.container, window.me.clone(), &window.context)
            else {
                continue;
            };
            let page = Rc::new(page);
            page.last_shown.set(stamp);
            window.branches.background.borrow_mut().push(Hidden {
                page: page.clone(),
                last_shown: stamp,
            });
            BACKGROUND_STARTS.with(|n| n.set(n.get() + 1));
            window.arm_background_timeout(page.view());
            if page.background(visit).is_err() {
                window.drop_background(page.view());
            }
        }
        SCHEDULING_BACKGROUND.with(|scheduling| scheduling.set(false));
    }

    /// Drops `view` if it is still an unseen background page with no document when the
    /// background time limit runs out.
    fn arm_background_timeout(&self, view: crate::browser::ViewId) {
        let weak = self.me.clone();
        glib::timeout_add_local_once(BACKGROUND_TIMEOUT.with(Cell::get), move || {
            if let Some(window) = weak.upgrade() {
                let expired = window.branches.background.borrow().iter().any(|h| {
                    h.page.view() == view
                        && h.page.never_seen().is_some()
                        && h.page.current_visit().is_none()
                });
                if expired {
                    window.drop_background(view);
                    window.start_background();
                }
            }
        });
    }

    fn drop_background(&self, view: crate::browser::ViewId) {
        let index = self
            .branches
            .background
            .borrow()
            .iter()
            .position(|h| h.page.view() == view);
        if let Some(index) = index {
            let hidden = self.branches.background.borrow_mut().remove(index);
            hidden.page.cancel();
            self.receive(PageEvent::Changed);
        }
    }

    fn sample_memory(&self) {
        if (self.branches.hidden.borrow().is_empty()
            && self.branches.background.borrow().is_empty()
            && self.branches.queued.borrow().is_empty())
            || self.busy()
            || self.cooling.get()
        {
            return;
        }
        if let Some(delay) =
            crate::budget::sample_delay(self.sample_started.get(), std::time::Instant::now())
        {
            if !self.sample_scheduled.replace(true) {
                let weak = self.me.clone();
                glib::timeout_add_local_once(delay, move || {
                    if let Some(pages) = weak.upgrade() {
                        pages.sample_scheduled.set(false);
                        pages.sample_memory();
                    }
                });
            }
            return;
        }
        if self.sampling.get() {
            return;
        }
        self.sample_started.set(Some(std::time::Instant::now()));
        self.sampling.set(true);
        let starts = BACKGROUND_STARTS.with(Cell::get);
        let epoch = self.memory_epoch.get();
        let errands = self.errands.generation();
        let global_epoch = MEMORY_EPOCH.load(std::sync::atomic::Ordering::Relaxed);
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(crate::budget::measure());
        });
        let weak = self.me.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(20), move || {
            let Some(pages) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let sample = match receive.try_recv() {
                Ok(sample) => sample,
                Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    pages.sampling.set(false);
                    return glib::ControlFlow::Break;
                }
            };
            pages.sampling.set(false);
            if pages.errands.generation() == errands
                && pages.memory_epoch.get() == epoch
                && MEMORY_EPOCH.load(std::sync::atomic::Ordering::Relaxed) == global_epoch
            {
                if let Ok(used) = sample {
                    pages.apply_sample_since(used, starts);
                }
            }
            glib::ControlFlow::Break
        });
    }

    #[cfg(feature = "gui-smoke")]
    fn apply_sample(&self, used: u64) {
        self.apply_sample_since(used, BACKGROUND_STARTS.with(Cell::get));
    }

    fn apply_sample_since(&self, used: u64, starts: u64) {
        LATEST_MEMORY_SAMPLE.with(|sample| sample.set(Some(used)));
        SAMPLE_STARTS.with(|n| n.set(starts));
        if self.busy() || self.cooling.get() || errand::budget_busy() {
            return;
        }
        let forest = self.read(|b| b.forest(ForestScope::All)).ok();
        let mut candidates: Vec<_> = self
            .branches
            .hidden
            .borrow()
            .iter()
            .filter(|h| !h.page.awaiting_download())
            .filter(|_| {
                self.branches
                    .candidate
                    .borrow()
                    .as_ref()
                    .is_none_or(|p| p.never_seen().is_none())
            })
            .map(|h| crate::budget::Droppable {
                page: h.page.view(),
                last_shown: h.last_shown,
                never_seen: false,
                audible: h.page.native.is_playing_audio(),
                standing: h
                    .page
                    .current_visit()
                    .and_then(|v| forest.as_ref().and_then(|f| f.standing(v)))
                    .unwrap_or(Standing::Archived),
            })
            .collect();
        candidates.extend(self.branches.background.borrow().iter().map(|h| {
            crate::budget::Droppable {
                page: h.page.view(),
                last_shown: h.last_shown,
                never_seen: true,
                audible: false,
                standing: Standing::Waiting,
            }
        }));
        if used <= self.budget.bytes() {
            self.start_background();
        }
        if let Some(view) = crate::budget::next_to_drop(used, self.budget, &candidates) {
            if self
                .branches
                .background
                .borrow()
                .iter()
                .any(|h| h.page.view() == view)
            {
                let Ok(guard) = MEMORY_DROP.try_lock() else {
                    return;
                };
                *self.memory_drop.borrow_mut() = Some(MemoryDrop { _guard: guard });
                self.drop_background(view);
                self.cooling.set(true);
                self.memory_epoch.set(self.memory_epoch.get() + 1);
                let weak = self.me.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(1), move || {
                    if let Some(pages) = weak.upgrade() {
                        pages.memory_drop.borrow_mut().take();
                        pages.cooling.set(false);
                        pages.sample_memory();
                    }
                });
                return;
            }
            let index = self
                .branches
                .hidden
                .borrow()
                .iter()
                .position(|h| h.page.view() == view);
            if let Some(index) = index {
                let Ok(guard) = MEMORY_DROP.try_lock() else {
                    return;
                };
                *self.memory_drop.borrow_mut() = Some(MemoryDrop { _guard: guard });
                let hidden = self.branches.hidden.borrow_mut().remove(index);
                self.release_outgoing(hidden.page);
                self.receive(PageEvent::Changed);
            }
        }
    }

    fn remember_checkpoint(&self, saved: live::Checkpoint) {
        if saved
            .entries
            .iter()
            .any(|e| !self.read(|b| b.contains_visit(e.visit)).unwrap_or(false))
        {
            return;
        }
        let mut dormant = self.branches.dormant.borrow_mut();
        let index = dormant
            .iter()
            .position(|other| other.last_shown > saved.last_shown)
            .unwrap_or(dormant.len());
        dormant.insert(index, saved);
    }

    fn release_outgoing(&self, old: Rc<LivePage>) {
        self.releases.set(self.releases.get() + 1);
        MEMORY_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.cooling.set(true);
        self.memory_epoch.set(self.memory_epoch.get() + 1);
        #[cfg(feature = "gui-smoke")]
        self.release_event(&old, ReleasePhase::Checkpointing);
        #[cfg(feature = "gui-smoke")]
        let event = ReleaseEvent {
            view: old.view(),
            widget: old.native.widget().as_ptr() as usize,
            phase: ReleasePhase::Released,
        };
        old.native.widget().set_child_visible(false);
        let weak = self.me.clone();
        let pending = old.clone();
        old.capture_checkpoint_scroll(move || {
            let saved = Self::release_page(pending);
            if let Some(pages) = weak.upgrade() {
                if let Ok(saved) = saved {
                    pages.remember_checkpoint(saved);
                }
                #[cfg(feature = "gui-smoke")]
                pages.emit_release(event);
                pages.releases.set(pages.releases.get() - 1);
                pages.drain_commands();
                let weak = pages.me.clone();
                glib::timeout_add_local_once(std::time::Duration::from_secs(1), move || {
                    if let Some(pages) = weak.upgrade() {
                        pages.memory_drop.borrow_mut().take();
                        pages.cooling.set(false);
                        pages.sample_memory();
                    }
                });
            }
        });
    }

    fn receive_view(&self, view: crate::browser::ViewId, empty: bool, event: PageEvent) {
        if self
            .branches
            .background
            .borrow()
            .iter()
            .any(|h| h.page.view() == view)
        {
            if matches!(event, PageEvent::Error(_))
                || empty && matches!(event, PageEvent::Loading(false))
            {
                self.drop_background(view);
            } else if matches!(event, PageEvent::Changed) {
                self.receive(PageEvent::Changed);
            }
            if matches!(
                event,
                PageEvent::Changed | PageEvent::Loading(false) | PageEvent::Error(_)
            ) {
                self.start_background();
                self.sample_memory();
            }
            return;
        }
        let candidate = self.branches.candidate.borrow().clone();
        if candidate.as_ref().is_some_and(|p| p.view() == view) {
            if matches!(event, PageEvent::Error(_))
                || matches!(event, PageEvent::Loading(false))
                    && empty
                    && !candidate.as_ref().unwrap().awaiting_download()
            {
                if candidate.as_ref().is_some_and(|p| p.never_seen().is_some()) {
                    self.cancel_opening();
                    if let Some(page) = self.branches.candidate.borrow_mut().take() {
                        page.cancel();
                    }
                    self.receive(PageEvent::Changed);
                    self.sample_memory();
                    return;
                }
                let failed = matches!(event, PageEvent::Error(_));
                self.cancel_candidate();
                self.receive(event);
                if failed {
                    self.receive(PageEvent::Loading(false));
                }
            }
            return;
        }
        let selected = self
            .branches
            .live
            .borrow()
            .as_ref()
            .is_some_and(|p| p.view() == view);
        if selected {
            let sensitive = self
                .branches
                .live
                .borrow()
                .as_ref()
                .is_some_and(|p| !p.retired());
            if sensitive {
                self.receive(event);
            }
        } else if matches!(event, PageEvent::Loading(false)) {
            self.sample_memory();
        } else if matches!(event, PageEvent::Changed) {
            let observer = self.observer.borrow().clone();
            if let Some(observer) = observer {
                observer(PageEvent::Changed);
            }
        }
    }

    fn tree_target(&self, tree: TreeId) -> Result<VisitId> {
        let forest =
            self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
        let mut targets: Vec<_> = self
            .branches
            .hidden
            .borrow()
            .iter()
            .filter_map(|h| h.page.current_visit().map(|visit| (h.last_shown, visit)))
            .collect();
        targets.extend(
            self.branches
                .live
                .borrow()
                .iter()
                .filter_map(|p| p.current_visit().map(|visit| (p.last_shown.get(), visit))),
        );
        targets.extend(
            self.retiring
                .borrow()
                .iter()
                .filter_map(|p| p.current_visit().map(|visit| (p.last_shown.get(), visit))),
        );
        targets.extend(self.branches.dormant.borrow().iter().filter_map(|saved| {
            saved
                .entries
                .get(saved.current)
                .map(|e| (saved.last_shown, e.visit))
        }));
        if let Some((_, visit)) = targets
            .into_iter()
            .filter(|(_, visit)| forest.tree_of(*visit) == Some(tree))
            .max_by_key(|(stamp, _)| *stamp)
        {
            return Ok(visit);
        }
        self.read(|b| b.tree_target(tree))
    }

    fn retired_selected(&self) -> bool {
        self.branches
            .live
            .borrow()
            .as_ref()
            .is_some_and(|p| p.retired())
    }

    pub fn answer_form_return_for(&self, question: u64, proceed: bool) {
        let page = self.branches.live.borrow().clone();
        if let Some(page) = page {
            page.answer_form_return_for(question, proceed);
        }
    }

    pub fn after_form_return_cancel(&self, action: impl FnOnce() + 'static) {
        let page = self.branches.live.borrow().clone();
        let mut action = Some(action);
        glib::timeout_add_local(std::time::Duration::from_millis(10), move || {
            if page
                .as_ref()
                .is_none_or(|p| p.form_return_cursor_restored())
            {
                action.take().unwrap()();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    pub fn has_form_return(&self) -> bool {
        self.branches
            .live
            .borrow()
            .as_ref()
            .is_some_and(|p| p.has_form_return())
    }

    pub fn answer_form_return(&self, proceed: bool) {
        let page = self.branches.live.borrow().clone();
        if let Some(page) = page {
            page.answer_form_return(proceed);
        }
    }

    fn queue_go(&self, go: Go, reparent: bool) {
        let heading = self.heading_of(&go);
        self.commands
            .borrow_mut()
            .push_back(Command::Go(Box::new(QueuedGo {
                go,
                continuation: None,
                reparent,
                heading,
            })));
        self.publish_loading();
    }

    fn heading_of(&self, go: &Go) -> Option<PendingTarget> {
        match go {
            Go::Visit(visit) | Go::RestoreTabRow { page: visit, .. } => {
                Some(PendingTarget::Visit(*visit))
            }
            Go::Tree(tree) => self.tree_target(*tree).ok().map(PendingTarget::Visit),
            Go::OpenTab(tree) => self
                .read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))
                .ok()
                .and_then(|forest| {
                    let tab = forest.tree(*tree).filter(|tab| tab.place.is_tab())?;
                    Some(PendingTarget::Visit(
                        crate::forest::resting_visit(&forest, tab, None).id,
                    ))
                }),
            Go::Address {
                url,
                target: NavigationTarget::Root,
            }
            | Go::AddressFromChrome {
                url,
                target: NavigationTarget::Root,
            } => Some(PendingTarget::NewTree(url.clone())),
            _ => None,
        }
    }

    pub(super) fn queued_heading(&self) -> Option<Option<PendingTarget>> {
        queued_heading_of(&self.commands.borrow())
    }

    fn stage(&self) -> page_area::Stage {
        let hold = self.hold.borrow();
        let shown = hold
            .as_ref()
            .map(|hold| hold.outgoing.current_visit())
            .unwrap_or_else(|| {
                self.branches
                    .live
                    .borrow()
                    .as_ref()
                    .and_then(|page| page.current_visit())
            });
        let heading = self.pending_target().or_else(|| {
            hold.as_ref().and_then(|_| {
                self.branches
                    .live
                    .borrow()
                    .as_ref()
                    .and_then(|page| page.current_visit())
                    .map(PendingTarget::Visit)
            })
        });
        page_area::Stage { shown, heading }
    }

    pub fn page_area(&self, forest: &ForestProjection) -> PageArea {
        PageArea::of(&self.stage(), forest)
    }

    fn cold_cross_tree_visit(&self, go: &Go) -> Option<VisitId> {
        if self.context.blocking.startup_pending()
            || self.busy()
            || self.has_form_return()
            || self.retired_selected()
            || !self.retiring.borrow().is_empty()
        {
            return None;
        }
        let forest = self
            .read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))
            .ok()?;
        let visit = match go {
            Go::Visit(visit) => forest.visit(*visit).map(|_| *visit)?,
            Go::OpenTab(tree) => {
                let tab = forest.tree(*tree).filter(|tab| tab.place.is_tab())?;
                crate::forest::resting_visit(&forest, tab, None).id
            }
            Go::Tree(tree) => {
                forest.tree(*tree)?;
                self.tree_target(*tree).ok()?
            }
            Go::RestoreTabRow { tree, page } => {
                let tab = forest
                    .tree(*tree)
                    .filter(|tab| tab.place.is_tab() && forest.tree_of(*page) == Some(*tree))?;
                let rest = crate::forest::resting_visit(&forest, tab, None).id;
                if *page != rest
                    && forest
                        .visit(*page)
                        .is_some_and(|visit| visit.dismissed_at.is_some())
                {
                    return None;
                }
                if forest.is_settled(*page) {
                    let reopened = forest.path(rest);
                    if forest.path(*page).iter().any(|id| {
                        forest
                            .visit(*id)
                            .is_some_and(|visit| visit.branch_settled_at.is_some())
                            && !reopened.contains(id)
                    }) {
                        return None;
                    }
                }
                *page
            }
            _ => return None,
        };
        let live = self.branches.live.borrow().clone();
        let shown = live.as_ref().and_then(|page| page.current_visit());
        if shown == Some(visit)
            || live
                .as_ref()
                .is_some_and(|page| page.pending_visit() == Some(visit))
        {
            return None;
        }
        let shown_tree = shown.and_then(|id| forest.tree_of(id));
        let target_tree = forest.tree_of(visit);
        if target_tree.is_some() && target_tree == shown_tree {
            return None;
        }
        if self
            .branches
            .candidate
            .borrow()
            .as_ref()
            .is_some_and(|page| page.pending_visit() == Some(visit))
        {
            return None;
        }
        if self.branches.background.borrow().iter().any(|hidden| {
            hidden.page.background_visit() == Some(visit) && hidden.page.current_visit().is_some()
        }) {
            return None;
        }
        let dormant_stamp = self
            .branches
            .dormant
            .borrow()
            .iter()
            .filter(|saved| saved.entries.iter().any(|entry| entry.visit == visit))
            .map(|saved| saved.last_shown)
            .max();
        let warm_hidden = self.branches.hidden.borrow().iter().any(|hidden| {
            hidden.page.current_visit() == Some(visit)
                && dormant_stamp.is_none_or(|stamp| hidden.last_shown >= stamp)
        });
        if warm_hidden {
            return None;
        }
        Some(visit)
    }

    fn schedule_deferred_drain(&self) {
        let weak = self.me.clone();
        let fired = Rc::new(Cell::new(false));
        let run = move |pages: Rc<Pages>| {
            pages.drain_commands();
        };
        if let Some(clock) = self
            .container
            .frame_clock()
            .filter(|_| self.container.is_mapped())
        {
            self.container.queue_draw();
            let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::new(RefCell::new(None));
            let signal_handler = handler.clone();
            let fired_paint = fired.clone();
            let weak_paint = weak.clone();
            let id = clock.connect_after_paint(move |clock| {
                if let Some(id) = signal_handler.borrow_mut().take() {
                    clock.disconnect(id);
                }
                if fired_paint.replace(true) {
                    return;
                }
                let weak = weak_paint.clone();
                glib::idle_add_local_once(move || {
                    if let Some(pages) = weak.upgrade() {
                        run(pages);
                    }
                });
            });
            *handler.borrow_mut() = Some(id);
            let clock_timeout = clock.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
                if let Some(id) = handler.borrow_mut().take() {
                    clock_timeout.disconnect(id);
                }
                if fired.replace(true) {
                    return;
                }
                if let Some(pages) = weak.upgrade() {
                    pages.drain_commands();
                }
            });
        } else {
            glib::idle_add_local_once(move || {
                if let Some(pages) = weak.upgrade() {
                    pages.drain_commands();
                }
            });
        }
    }

    fn drop_queued_gos(&self) -> bool {
        let mut commands = self.commands.borrow_mut();
        let before = commands.len();
        commands.retain(|command| !matches!(command, Command::Go(_)));
        commands.len() != before
    }

    pub(crate) fn go_deferring_cold_cross_tree(
        &self,
        go: Go,
        on_queued: impl FnOnce(),
    ) -> Result<()> {
        if self.cold_cross_tree_visit(&go).is_some() {
            self.drop_queued_gos();
            self.cancel_candidate();
            self.queue_go(go, false);
            on_queued();
            self.schedule_deferred_drain();
            return Ok(());
        }
        if !self.context.blocking.startup_pending()
            && !self.busy()
            && self.retiring.borrow().is_empty()
            && self.drop_queued_gos()
        {
            self.publish_loading();
            self.receive(PageEvent::Changed);
        }
        self.go(go)
    }

    pub fn permission_entries(&self) -> Vec<crate::permissions::SitePermissions> {
        self.permissions.borrow().entries()
    }

    pub fn answer_permission(
        &self,
        id: u64,
        decision: crate::permissions::PermissionDecision,
        remember: bool,
    ) -> Result<()> {
        let outcome = self.permissions.borrow_mut().answer(id, decision, remember);
        if let permissions::PromptChange::Show(prompt) = outcome.prompt {
            self.receive(PageEvent::PermissionPrompt(prompt));
        }
        if outcome.store_changed {
            self.receive(PageEvent::Changed);
        }
        match outcome.save_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub fn revoke_permission(
        &self,
        origin: &WebOrigin,
        kind: crate::permissions::PermissionKind,
    ) -> Result<()> {
        if self.permissions.borrow_mut().revoke(origin, kind)? {
            self.receive(PageEvent::Changed);
        }
        Ok(())
    }

    pub fn revoke_origin_permissions(&self, origin: &WebOrigin) -> Result<()> {
        if self.permissions.borrow_mut().revoke_origin(origin)? {
            self.receive(PageEvent::Changed);
        }
        Ok(())
    }

    pub fn clear_pending_permissions(&self) {
        let update = self.permissions.borrow_mut().clear_pending();
        if let permissions::PromptChange::Show(prompt) = update {
            self.receive(PageEvent::PermissionPrompt(prompt));
        }
    }

    pub(super) fn handle_permission_request(
        &self,
        view: crate::browser::ViewId,
        origin: WebOrigin,
        request: engine::PermissionRequest,
    ) {
        let update = self
            .permissions
            .borrow_mut()
            .handle_request(view, origin, request);
        if let permissions::PromptChange::Show(prompt) = update {
            self.receive(PageEvent::PermissionPrompt(prompt));
        }
    }

    pub(super) fn handle_web_notification(
        &self,
        view: crate::browser::ViewId,
        notification: engine::WebNotification,
        fallback_uri: Option<&str>,
    ) {
        self.permissions
            .borrow()
            .handle_notification(view, notification, fallback_uri);
    }

    pub(super) fn clear_pending_permissions_for_view(&self, view: crate::browser::ViewId) {
        let update = self.permissions.borrow_mut().clear_pending_for_view(view);
        if let permissions::PromptChange::Show(prompt) = update {
            self.receive(PageEvent::PermissionPrompt(prompt));
        }
    }

    pub(super) fn clear_permissions_for_view(&self, view: crate::browser::ViewId) {
        let update = self.permissions.borrow_mut().clear_view(view);
        if let permissions::PromptChange::Show(prompt) = update {
            self.receive(PageEvent::PermissionPrompt(prompt));
        }
    }

    #[cfg(feature = "gui-smoke")]
    pub fn current_permission_prompt(&self) -> Option<crate::permissions::PermissionPrompt> {
        self.permissions.borrow().current_prompt()
    }

    #[cfg(feature = "gui-smoke")]
    pub fn notification_counts(&self) -> (usize, usize) {
        self.permissions.borrow().notification_counts()
    }

    #[cfg(feature = "gui-smoke")]
    pub fn last_notification(&self) -> Option<NotificationPayload> {
        self.permissions.borrow().last_notification()
    }

    pub fn go(&self, go: Go) -> Result<()> {
        let target = match &go {
            Go::Visit(v) | Go::Citation(v) | Go::RestoreTabRow { page: v, .. } => Some(*v),
            Go::Tree(t) | Go::OpenTab(t) => Some(t.root()),
            Go::Address {
                target: NavigationTarget::ChildOf(v),
                ..
            }
            | Go::AddressFromChrome {
                target: NavigationTarget::ChildOf(v),
                ..
            } => Some(*v),
            _ => None,
        };
        if let Some(visit) = target {
            if !self.read(|b| b.contains_visit(visit))? {
                return Ok(());
            }
        }

        if self.has_form_return() {
            self.answer_form_return(false);
            let weak = self.me.clone();
            self.after_form_return_cancel(move || {
                if let Some(pages) = weak.upgrade() {
                    if let Err(error) = pages.go(go) {
                        pages.receive(PageEvent::Error(error.to_string()));
                    }
                }
            });
            return Ok(());
        }
        if self.retired_selected()
            && matches!(
                go,
                Go::Address {
                    target: NavigationTarget::ChildOf(_),
                    ..
                } | Go::AddressFromChrome {
                    target: NavigationTarget::ChildOf(_),
                    ..
                } | Go::Citation(_)
                    | Go::Saved(_)
                    | Go::Parent
                    | Go::Forward
                    | Go::Sibling { .. }
            )
        {
            self.queue_go(go, true);
            return Ok(());
        }
        let in_place = self.commands.borrow().is_empty()
            && match &go {
                Go::Address {
                    target: NavigationTarget::ChildOf(parent),
                    ..
                } => self
                    .branches
                    .live
                    .borrow()
                    .as_ref()
                    .is_some_and(|page| page.current_visit() == Some(*parent)),
                _ => false,
            };
        if self.context.blocking.startup_pending() || (self.busy() && !in_place) {
            self.queue_go(go, false);
            self.end_hold();
            return Ok(());
        }
        let page = self
            .branches
            .live
            .borrow()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No selected page."))?;
        if matches!(go, Go::Parent) {
            self.cancel_path_continuation();
        }
        let before = page.pending_ticket();
        let from_chrome = matches!(go, Go::AddressFromChrome { .. });
        let result = match go {
            Go::Visit(visit) => self.route(visit),
            Go::Forward | Go::Sibling { .. } => {
                let forest = self
                    .read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
                let target = if let Some(current) = forest.current() {
                    match go {
                        Go::Forward => self.read(|b| b.forward(&forest, current))?,
                        Go::Sibling { next } => {
                            let siblings: Vec<_> = forest
                                .siblings(current)
                                .into_iter()
                                .filter(|id| {
                                    !forest.is_settled(*id)
                                        && forest
                                            .visit(*id)
                                            .is_some_and(|v| v.dismissed_at.is_none())
                                })
                                .collect();
                            siblings
                                .iter()
                                .position(|id| *id == current)
                                .and_then(|i| {
                                    if next {
                                        siblings.get(i + 1)
                                    } else {
                                        i.checked_sub(1).and_then(|i| siblings.get(i))
                                    }
                                })
                                .copied()
                        }
                        _ => unreachable!(),
                    }
                } else {
                    None
                };
                if let Some(visit) = target {
                    match go {
                        Go::Forward => self.route_step(visit, Go::Forward, Step::Advance),
                        _ => self.route(visit),
                    }
                } else {
                    Ok(())
                }
            }
            Go::Parent => page.go_back(self),
            Go::OpenTab(tree) => {
                let forest = self
                    .read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
                if let Some(tab) = forest.tree(tree).filter(|tab| tab.place.is_tab()) {
                    self.route_with_retry(crate::forest::resting_visit(&forest, tab, None).id, go)
                } else {
                    Ok(())
                }
            }
            Go::RestoreTabRow { tree, page } => {
                let forest = self
                    .read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
                let Some(tab) = forest
                    .tree(tree)
                    .filter(|tab| tab.place.is_tab() && forest.tree_of(page) == Some(tree))
                else {
                    return Ok(());
                };
                let rest = crate::forest::resting_visit(&forest, tab, None).id;
                if page != rest
                    && forest
                        .visit(page)
                        .is_some_and(|visit| visit.dismissed_at.is_some())
                {
                    return Ok(());
                }
                if forest.is_settled(page) {
                    let reopened = forest.path(rest);
                    if forest.path(page).iter().any(|id| {
                        forest
                            .visit(*id)
                            .is_some_and(|visit| visit.branch_settled_at.is_some())
                            && !reopened.contains(id)
                    }) {
                        return Ok(());
                    }
                }
                self.route_with_retry(page, go)
            }
            Go::Tree(tree) => {
                self.browser
                    .borrow_mut()
                    .place_tree(tree, crate::browser::Move::Open)?;
                let visit = self.tree_target(tree)?;
                self.route(visit)
            }
            Go::Address { url, target } | Go::AddressFromChrome { url, target } => {
                let crossing_tree = if let NavigationTarget::ChildOf(parent) = target {
                    let forest = self.read(|b| {
                        ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?)
                    })?;
                    page.current_visit().and_then(|visit| forest.tree_of(visit))
                        != forest.tree_of(parent)
                } else {
                    false
                };
                // WebKit freezes the outgoing document's rendering during an in-place
                // provisional load. Keep it in its own view so it can still resize.
                if crossing_tree
                    || page.current_visit().is_some()
                        && (matches!(target, NavigationTarget::Root | NavigationTarget::Branch(_))
                            || from_chrome && !page.is_fragment_navigation(&url))
                {
                    self.candidate_page(None)?.navigate(url, target)
                } else {
                    self.cancel_candidate();
                    page.navigate(url, target)
                }
            }
            Go::Citation(visit) => {
                let parent = self.read(|b| b.visit(visit))?.parent;
                if parent.is_some() && parent == page.current_visit() {
                    page.open_citation(visit)
                } else {
                    self.candidate_page(None)?.open_citation(visit)
                }
            }
            Go::Saved(id) => {
                let capture = self.read(|b| b.capture(id))?;
                self.route(capture.visit)?;
                let target = capture
                    .citation_url
                    .as_ref()
                    .unwrap_or(&capture.document_url);
                if target != &self.read(|b| b.visit(capture.visit))?.url {
                    let selected = self.branches.live.borrow().clone();
                    if let Some(selected) =
                        selected.filter(|p| p.current_visit() == Some(capture.visit))
                    {
                        selected.open_saved(&capture)
                    } else {
                        self.continue_with(Continuation::Saved(id));
                        Ok(())
                    }
                } else {
                    Ok(())
                }
            }
        };
        if page.pending_ticket().is_some() && page.pending_ticket() != before {
            self.cancel_continuation();
        }
        result
    }

    pub fn branch_from_queued(&self, visit: VisitId) -> Result<()> {
        self.go(Go::Visit(visit))?;
        let pending = self
            .branches
            .candidate
            .borrow()
            .clone()
            .or_else(|| self.branches.live.borrow().clone())
            .and_then(|page| page.pending_ticket());
        if pending.is_none() && self.commands.borrow().is_empty() {
            // The chrome intent is followed by a page-focus message. Open the palette after
            // that input batch, just as the commit continuation does for a cold queued page.
            let weak = self.me.clone();
            glib::idle_add_local_once(move || {
                if let Some(pages) = weak.upgrade() {
                    if pages
                        .read(|browser| browser.snapshot())
                        .is_ok_and(|s| s.current == Some(visit))
                    {
                        pages.receive(PageEvent::OpenBranchPalette { visit });
                    }
                }
            });
        } else {
            self.continue_with(Continuation::BranchPalette);
        }
        Ok(())
    }
    pub fn open_path(&self, first: Url, second: Url) -> Result<()> {
        self.go(Go::Address {
            url: first,
            target: NavigationTarget::Root,
        })?;
        self.continue_with(Continuation::Path(second));
        Ok(())
    }
    fn continue_with(&self, action: Continuation) {
        if let Some(Command::Go(queued)) = self.commands.borrow_mut().back_mut() {
            queued.continuation = Some(action);
            return;
        }
        let page = self
            .branches
            .candidate
            .borrow()
            .clone()
            .or_else(|| self.branches.live.borrow().clone());
        *self.continuation.borrow_mut() =
            page.as_ref()
                .and_then(|page| page.pending_ticket())
                .map(|ticket| PendingContinuation {
                    state: ContinuationState::Waiting(ticket),
                    action,
                });
    }

    pub fn move_current_tree(&self, next: bool) -> Result<()> {
        let tree = self.read(|b| -> Result<Option<TreeId>> {
            let forest = ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?)?;
            Ok(forest.current().and_then(|id| forest.tree_of(id)))
        })?;
        if let Some(tree) = tree {
            self.step_tree(tree, next)?;
        }
        Ok(())
    }

    pub fn step_tree(&self, tree: TreeId, next: bool) -> Result<()> {
        let to = self.read(|b| b.tree_step(tree, next))?;
        if let Some(to) = to {
            self.place_tree(tree, to)?;
        }
        Ok(())
    }

    pub fn place_tree(&self, tree: TreeId, to: crate::browser::Move) -> Result<()> {
        use crate::browser::Move;
        let tab = self
            .read(|b| b.tree_states())?
            .iter()
            .any(|s| s.root == tree && s.spot.place().is_tab());
        if tab {
            match to {
                Move::History => return self.settle_tree(tree, Away::History),
                Move::Shelf(slot) => return self.settle_tree(tree, Away::Shelf(slot)),
                _ => {}
            }
        }
        let landing = self.browser.borrow_mut().place_tree(tree, to)?;
        self.receive(PageEvent::Changed);
        self.land(landing)
    }

    /// Puts `tree` away for a command. Unlike `place_tree` it never lands, offers no Undo
    /// and answers no form question. The page on screen, a pending load, a switch between
    /// pages and a page playing sound stay as they are, and a tree one of them touches is
    /// refused instead.
    pub fn stow_tree(&self, tree: TreeId, to: crate::browser::Stow) -> Result<()> {
        let held = self.held()?;
        let moved = self.browser.borrow_mut().stow_tree(tree, to, &held)?;
        let Some(forest) = moved else {
            return Ok(());
        };
        let contains = |id| forest.tree_of(id) == Some(tree);
        self.mute.borrow_mut().clear_tree(tree, &forest);
        self.drop_background_work(contains);
        self.release_settled_views(contains);
        self.receive(PageEvent::Changed);
        Ok(())
    }

    /// The pages the foreground holds at this moment, for a command that must leave them
    /// alone.
    fn held(&self) -> Result<Vec<(crate::browser::Held, VisitId)>> {
        use crate::browser::Held;
        let live = self.branches.live.borrow().clone();
        let candidate = self.branches.candidate.borrow().clone();
        // A queued command, or a navigation waiting for a form question answered no to
        // clear, will move the screen to a page nothing here can name yet.
        anyhow::ensure!(
            self.commands.borrow().is_empty()
                && !live
                    .as_ref()
                    .is_some_and(|page| page.form_return_settling()),
            "Canopy is switching pages, so try again in a moment."
        );
        let outgoing = self
            .hold
            .borrow()
            .as_ref()
            .map(|hold| hold.outgoing.clone());
        let start = match self.start.get() {
            Some(StartPage::Show(visit)) => Some(visit),
            _ => None,
        };
        let shown = live.as_ref().and_then(|page| page.current_visit());
        let other = self.companion();
        let loading = live
            .iter()
            .chain(&other)
            .chain(&candidate)
            .filter_map(|page| page.pending_anchor())
            .chain(start);
        let switching = candidate
            .iter()
            .flat_map(|page| [page.current_visit(), page.background_visit()])
            .chain([outgoing.and_then(|page| page.current_visit())])
            .flatten();
        Ok(shown
            .into_iter()
            .chain(other.as_ref().and_then(|page| page.current_visit()))
            .map(|visit| (Held::Shown, visit))
            .chain(loading.map(|visit| (Held::Loading, visit)))
            .chain(switching.map(|visit| (Held::Switching, visit)))
            .chain(
                self.playing_visits()
                    .into_iter()
                    .map(|visit| (Held::Playing, visit)),
            )
            .collect())
    }

    pub fn delete_trees(&self, trees: &[TreeId]) -> Result<()> {
        let forest =
            self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
        let result = self.browser.borrow_mut().delete_trees(trees)?;
        let Some((id, record, landing)) = result else {
            return Ok(());
        };
        let text = deleted_text(&forest, &record, None);
        self.finish_delete(id, record, landing, text)
    }
    /// Deletes a page and every page opened from it, from an open or settled tree.
    pub fn delete_branch(&self, head: VisitId) -> Result<()> {
        let forest =
            self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
        let result = self.browser.borrow_mut().delete_branch(head)?;
        let Some((id, record, landing)) = result else {
            return Ok(());
        };
        let text = deleted_text(&forest, &record, Some(head));
        self.finish_delete(id, record, landing, text)
    }
    #[cfg(feature = "sync")]
    pub fn sync_request(&self, request: crate::sync::Request) {
        self.sync.request(request);
    }

    #[cfg(feature = "sync")]
    pub fn sync_status(&self) -> crate::sync::Status {
        self.sync.status()
    }

    #[cfg(feature = "sync")]
    pub fn continue_here(&self, tree: TreeId) -> Result<()> {
        self.place_tree(tree, crate::browser::Move::Continue)
    }

    #[cfg(feature = "sync")]
    fn sync_pump(&self) {
        if self.busy() {
            if !self
                .commands
                .borrow()
                .iter()
                .any(|c| matches!(c, Command::SyncPump))
            {
                self.commands.borrow_mut().push_back(Command::SyncPump);
            }
            return;
        }
        let pump = self
            .sync
            .pump_with(&mut self.browser.borrow_mut(), self.sync_logins.as_deref());
        if let Some(applied) = pump.applied {
            let mut landing = Landing::Unchanged;
            if !applied.removed.is_empty() {
                if let Err(err) =
                    self.drop_pages_holding(|visit| applied.removed.contains(&visit), &mut landing)
                {
                    self.receive(PageEvent::Error(err.to_string()));
                }
            }
            self.pumping_sync.set(true);
            self.receive(PageEvent::Changed);
            self.pumping_sync.set(false);
            if landing != Landing::Unchanged {
                if let Err(err) = self.land(landing) {
                    self.receive(PageEvent::Error(err.to_string()));
                }
            }
        }
        if let Some(status) = pump.status {
            self.receive(PageEvent::Sync(status));
        }
        if pump.logins_changed {
            self.receive(PageEvent::LoginsChanged);
        }
    }

    fn drop_pages_holding(
        &self,
        holds: impl Fn(VisitId) -> bool,
        landing: &mut Landing,
    ) -> Result<()> {
        let belongs = |page: &LivePage| {
            page.current_visit()
                .into_iter()
                .chain(page.pending_anchor())
                .chain(page.background_visit())
                .chain(page.history_visits())
                .any(&holds)
        };
        self.branches
            .queued
            .borrow_mut()
            .retain(|(_, v)| !holds(*v));
        let mut canceled = Vec::new();
        self.commands.borrow_mut().retain_mut(|c| match c {
            Command::Go(queued) => match &queued.go {
                Go::Visit(v) | Go::Citation(v) => !holds(*v),
                Go::Address {
                    target: NavigationTarget::ChildOf(v),
                    ..
                } => !holds(*v),
                Go::Tree(t) | Go::OpenTab(t) => !holds(t.root()),
                Go::RestoreTabRow { tree, page } => !holds(tree.root()) && !holds(*page),
                _ => true,
            },
            Command::Settle(tree, _) => !holds(tree.root()),
            Command::CloseCurrentBranch(head)
            | Command::PutAway(head)
            | Command::CloseColumnPage(head, _) => !holds(*head),
            Command::PutAwayDormant(batch) => {
                if holds(batch.tree.root()) {
                    false
                } else {
                    batch.heads.retain(|head| !holds(*head));
                    !batch.heads.is_empty()
                }
            }
            Command::Tidy(scope) => !holds(scope.here),
            Command::Dismiss(v, done) | Command::DropLater(v, done) if holds(*v) => {
                canceled.extend(done.take());
                false
            }
            Command::Session(verb) => {
                !holds(verb.target().page) && !holds(verb.target().tree.root())
            }
            Command::OpenBeside(child) => !holds(*child),
            Command::ShowBeside { source, visit, .. } => !holds(*source) && !holds(*visit),
            Command::MovePages { what, to } => {
                !holds(what.head())
                    && match to {
                        MoveTo::Page(v) => !holds(*v),
                        MoveTo::Tree(t) | MoveTo::OwnTree(TabPlacement::Before(t)) => {
                            !holds(t.root())
                        }
                        MoveTo::OwnTree(TabPlacement::End) => true,
                    }
            }
            _ => true,
        });
        for done in canceled {
            done(Err(anyhow::anyhow!(
                "The page was deleted before it could be dismissed."
            )));
        }
        let mut removed = vec![];
        if self
            .hold
            .borrow()
            .as_ref()
            .is_some_and(|h| belongs(&h.outgoing))
        {
            if let Some(hold) = self.hold.borrow_mut().take() {
                hold.cancel.cancel();
                if let Some(cap) = hold.cap {
                    cap.remove();
                }
                removed.push(hold.outgoing);
            }
        }

        if self.companion().is_some_and(|p| belongs(&p))
            || self
                .branches
                .live
                .borrow()
                .as_ref()
                .is_some_and(|p| belongs(p))
        {
            self.close_pair();
        }
        for list in [&self.branches.hidden, &self.branches.background] {
            list.borrow_mut().retain(|h| {
                if belongs(&h.page) {
                    removed.push(h.page.clone());
                    false
                } else {
                    true
                }
            });
        }
        self.retiring.borrow_mut().retain(|p| {
            if belongs(p) {
                removed.push(p.clone());
                false
            } else {
                true
            }
        });
        if self
            .branches
            .candidate
            .borrow()
            .as_ref()
            .is_some_and(|p| belongs(p))
        {
            self.cancel_candidate();
        }
        if self
            .branches
            .live
            .borrow()
            .as_ref()
            .is_some_and(|p| belongs(p))
        {
            if *landing == Landing::Unchanged {
                if let Some(current) = self.browser.borrow().snapshot()?.current {
                    *landing = Landing::Restore(current);
                } else {
                    *landing = Landing::Start;
                }
            }
            if let Some(page) = self.branches.live.borrow_mut().take() {
                removed.push(page);
            }
            let page = Rc::new(LivePage::new(
                &self.container,
                self.me.clone(),
                &self.context,
            )?);
            self.promote(page);
        }
        self.mute.borrow_mut().clear_matching(&holds);
        for page in removed {
            page.discard_deleted();
        }
        self.branches
            .dormant
            .borrow_mut()
            .retain(|c| !c.entries.iter().any(|e| holds(e.visit)));
        if self
            .branches
            .candidate_saved
            .borrow()
            .as_ref()
            .is_some_and(|(_, c)| c.entries.iter().any(|e| holds(e.visit)))
        {
            self.branches.candidate_saved.borrow_mut().take();
        }
        #[cfg(feature = "gui-smoke")]
        if self
            .checkpoint
            .borrow()
            .as_ref()
            .is_some_and(|c| c.entries.iter().any(|e| holds(e.visit)))
        {
            self.checkpoint.borrow_mut().take();
        }
        if self
            .settle_undo
            .borrow()
            .as_ref()
            .is_some_and(|u| match &u.action {
                RestoreSettled::Tree { tree, reopen } => holds(tree.root()) || holds(*reopen),
                RestoreSettled::Page(receipt) => {
                    holds(receipt.page()) || holds(receipt.tree().root())
                }
                RestoreSettled::Branches { .. } => false,
            })
        {
            self.settle_undo.borrow_mut().take();
        }
        if self
            .continuation
            .borrow()
            .as_ref()
            .is_some_and(|c| match c.state {
                ContinuationState::Committed { visit, .. }
                | ContinuationState::Ready { visit, .. } => holds(visit),
                _ => false,
            })
        {
            self.cancel_continuation();
        }
        Ok(())
    }

    fn finish_delete(
        &self,
        id: crate::browser::DeleteId,
        record: crate::browser::Deleted,
        mut landing: Landing,
        text: String,
    ) -> Result<()> {
        let cleanup = self.drop_pages_holding(|v| record.holds(v), &mut landing);
        let visits = record.visits().collect();
        *self.deleted.borrow_mut() = Some(record);
        self.receive(PageEvent::Deleted {
            id: Some(id),
            text,
            visits,
        });
        self.receive(PageEvent::Changed);
        cleanup?;
        self.land(landing)
    }
    pub fn undo_delete(&self, id: crate::browser::DeleteId) -> Result<()> {
        {
            let deleted = self.deleted.borrow();
            let Some(record) = deleted.as_ref().filter(|r| r.id() == id) else {
                return Ok(());
            };
            let copies = self.browser.borrow_mut().undo_delete(id, record)?;
            if let Some(SettleUndo { action, .. }) = self.settle_undo.borrow_mut().as_mut() {
                match action {
                    RestoreSettled::Branches { batch, return_to } => {
                        batch.remap(&copies);
                        if let Some(copy) = return_to.and_then(|v| copies.get(&v)) {
                            *return_to = Some(*copy);
                        }
                    }
                    RestoreSettled::Page(receipt) => receipt.remap(&copies),
                    RestoreSettled::Tree { .. } => {}
                }
            }
        }
        self.deleted.borrow_mut().take();
        self.receive(PageEvent::Deleted {
            id: None,
            text: String::new(),
            visits: Vec::new(),
        });
        self.receive(PageEvent::Changed);
        Ok(())
    }
    pub fn forget_deleted(&self) {
        self.deleted.borrow_mut().take();
    }

    pub(crate) fn close_column_page(&self, head: VisitId, expected: ColumnClose) -> Result<()> {
        if self.busy() {
            self.commands
                .borrow_mut()
                .push_back(Command::CloseColumnPage(head, expected));
            self.end_hold();
            return Ok(());
        }
        let forest =
            self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
        if forest.is_settled(head)
            || !forest
                .visit(head)
                .is_some_and(|v| v.parent.is_some() && v.dismissed_at.is_none())
        {
            return Ok(());
        }
        let actual = if forest.is_waiting(head) {
            ColumnClose::Dismiss
        } else {
            ColumnClose::PutAway
        };
        if actual != expected {
            return Ok(());
        }
        match actual {
            ColumnClose::Dismiss => self.dismiss(head),
            ColumnClose::PutAway => self.put_away_branch(head),
        }
    }

    pub(crate) fn close_current_branch(&self, here: VisitId) -> Result<()> {
        self.answer_form_return(false);
        if self.busy() {
            self.commands
                .borrow_mut()
                .push_back(Command::CloseCurrentBranch(here));
            self.end_hold();
            return Ok(());
        }
        let forest = self.read(|b| b.forest(ForestScope::Open))?;
        if forest.current() != Some(here)
            || forest.is_settled(here)
            || self.pending_target().is_some()
        {
            return Ok(());
        }
        // A pin on a page already read also has a dot. Only advance through unread links.
        let next = Waiting::of_at(&forest, here)
            .pages()
            .iter()
            .find(|page| forest.is_waiting(page.id))
            .map(|page| page.id);
        let Some(head) = forest.closable_branch(&self.playing_visits()) else {
            if let Some(next) = next {
                return self.go(Go::Visit(next));
            }
            self.receive(if forest.tree_of(here) == Some(TreeId(here)) {
                PageEvent::AtTreeRoot
            } else if forest.standing(here) == Some(Standing::Pinned) {
                PageEvent::Info("Unpin this page to close its branch".into())
            } else {
                PageEvent::Info("This branch still has open pages below it".into())
            });
            return Ok(());
        };
        let Some(mut action) = self.browser.borrow_mut().put_away_branches(&[head])? else {
            return Ok(());
        };
        if let Some(next) = next.filter(|id| !action.affected.contains(id)) {
            action.landing = Landing::Restore(next);
        }
        let message = match action.pages {
            1 => "Closed page".to_owned(),
            count => format!("Closed branch · {count} pages"),
        };
        self.finish_put_away(action, Some(here), message)
    }

    pub fn put_away_branch(&self, head: VisitId) -> Result<()> {
        self.answer_form_return(false);
        if self.busy() {
            self.commands.borrow_mut().push_back(Command::PutAway(head));
            self.end_hold();
            return Ok(());
        }
        let snapshot = self.read(Browser::snapshot)?;
        let Some(visit) = snapshot.visits.iter().find(|visit| visit.id == head) else {
            return Ok(());
        };
        let result = self.browser.borrow_mut().put_away_branches(&[head])?;
        let Some(result) = result else { return Ok(()) };
        let name = visit.label();
        self.finish_put_away(result, snapshot.current, format!("Put away ‘{name}’"))
    }

    pub(crate) fn put_away_dormant(&self, batch: DormantBatch) -> Result<()> {
        self.answer_form_return(false);
        if self.busy() {
            self.commands
                .borrow_mut()
                .push_back(Command::PutAwayDormant(batch));
            self.end_hold();
            return Ok(());
        }
        let current = self.read(Browser::snapshot)?.current;
        let playing = self.playing_visits();
        let Some(action) = self
            .browser
            .borrow_mut()
            .put_away_dormant_branches(&batch, &playing)?
        else {
            return Ok(());
        };
        self.finish_put_away(action, current, batch.label)
    }

    pub(crate) fn tidy(&self, scope: TidyScope) -> Result<()> {
        if self.busy() {
            self.commands.borrow_mut().push_back(Command::Tidy(scope));
            self.end_hold();
            return Ok(());
        }
        let playing = self.playing_visits();
        let action = self
            .browser
            .borrow_mut()
            .tidy_current_tree(scope, &playing)?;
        if let Some(action) = action {
            let pages = action.pages;
            let noun = if pages == 1 { "page" } else { "pages" };
            self.finish_put_away(action, Some(scope.here), format!("Put away {pages} {noun}"))?;
        }
        Ok(())
    }

    fn finish_put_away(
        &self,
        action: PutAway,
        previous: Option<VisitId>,
        mut message: String,
    ) -> Result<()> {
        match action.dotted {
            0 => {}
            1 => message.push_str(" · 1 page with a dot"),
            dotted => message.push_str(&format!(" · {dotted} pages with dots")),
        }
        let contains = |id| action.affected.contains(&id);
        self.clear_settled_work(contains);
        let pending = self
            .branches
            .candidate
            .borrow()
            .as_ref()
            .and_then(|p| p.pending_anchor());
        if pending.is_some_and(contains) {
            self.cancel_candidate();
        }
        self.release_settled_views(contains);
        self.offer_settle_undo(
            RestoreSettled::branches(action.batch, action.landing, previous),
            message,
        );
        self.receive(PageEvent::Changed);
        self.land(action.landing)
    }

    fn offer_settle_undo(&self, action: RestoreSettled, message: String) {
        let id = SettleUndoId(ulid::Ulid::new());
        *self.settle_undo.borrow_mut() = Some(SettleUndo { id, action });
        self.receive(PageEvent::Settled(SettleNotice { id, message }));
    }

    pub fn undo_settle(&self, target: UndoTarget) -> Result<()> {
        let reopen = {
            let undo = self.settle_undo.borrow();
            let Some(undo) = undo.as_ref() else {
                return Ok(());
            };
            if matches!(target, UndoTarget::Toast(id) if id != undo.id) {
                return Ok(());
            }
            match &undo.action {
                RestoreSettled::Tree { tree, reopen } => {
                    self.browser
                        .borrow_mut()
                        .place_tree(*tree, crate::browser::Move::Open)?;
                    Some(*reopen)
                }
                RestoreSettled::Branches { batch, return_to } => {
                    let restored = self.browser.borrow_mut().undo_put_away(batch)?;
                    if restored.is_empty() {
                        None
                    } else {
                        *return_to
                    }
                }
                RestoreSettled::Page(receipt) => {
                    match self.browser.borrow_mut().undo_archive(receipt)? {
                        Landing::Restore(page) => Some(page),
                        _ => None,
                    }
                }
            }
        };
        self.settle_undo.borrow_mut().take();
        self.receive(PageEvent::Changed);
        if let Some(id) = reopen {
            self.go(Go::Visit(id))?;
        }
        Ok(())
    }

    pub fn session(&self, verb: SessionVerb) -> Result<()> {
        if self.busy() {
            self.commands.borrow_mut().push_back(Command::Session(verb));
            self.end_hold();
            return Ok(());
        }
        let outcome = self.browser.borrow_mut().session(verb)?;
        if outcome.changed {
            if let SessionVerb::Archive(target) = verb {
                self.drop_background_work(|id| id == target.page);
                let candidate_matches_archived = self
                    .branches
                    .candidate
                    .borrow()
                    .as_ref()
                    .and_then(|p| p.pending_anchor())
                    == Some(target.page);
                if candidate_matches_archived {
                    self.cancel_candidate();
                }
                let forest = self.read(|b| b.forest(ForestScope::All))?;
                if let Some(receipt) = outcome.receipt {
                    let title = if receipt.tree_put_away() {
                        forest
                            .tree(receipt.tree())
                            .map(|t| t.title.as_str())
                            .or_else(|| forest.visit(receipt.page()).map(|v| v.label()))
                            .unwrap_or_default()
                    } else {
                        forest
                            .visit(receipt.page())
                            .map(|v| v.label())
                            .unwrap_or_default()
                    };
                    self.offer_settle_undo(
                        RestoreSettled::Page(receipt),
                        format!("Put away ‘{title}’"),
                    );
                }
                if forest
                    .tree(target.tree)
                    .is_some_and(|tree| !tree.place.is_tab())
                {
                    let contains = |id| forest.tree_of(id) == Some(target.tree);
                    self.clear_settled_work(contains);
                    let candidate_target = self
                        .branches
                        .candidate
                        .borrow()
                        .as_ref()
                        .and_then(|p| p.pending_anchor());
                    if candidate_target.is_some_and(&contains) {
                        self.cancel_candidate();
                    }
                    self.release_settled_views(contains);
                }
            }
            self.receive(PageEvent::Changed);
        }
        self.land(outcome.landing)
    }

    pub fn open_beside(&self, child: VisitId) -> Result<()> {
        if self.busy() {
            self.commands
                .borrow_mut()
                .push_back(Command::OpenBeside(child));
            self.end_hold();
            return Ok(());
        }
        self.receive(PageEvent::Changed);
        self.candidate_page(Some(child))?.restore(child)
    }

    pub(crate) fn set_later(&self, id: VisitId, keep: bool) -> Result<()> {
        let forest = self.read(|b| b.forest(ForestScope::All))?;
        let Some(tree) = forest.tree_of(id) else {
            return Ok(());
        };
        let target = PageInTree { tree, page: id };
        let verb = if keep {
            SessionVerb::Pin(target)
        } else {
            SessionVerb::Unpin(target)
        };
        self.session(verb)
    }

    pub(crate) fn toggle_later(&self) -> Result<()> {
        let forest = self.read(|b| b.forest(ForestScope::All))?;
        if let Some(id) = forest.current() {
            let keep = forest.standing(id) != Some(Standing::Pinned);
            self.set_later(id, keep)?;
        }
        Ok(())
    }

    pub fn dismiss(&self, head: VisitId) -> Result<()> {
        self.dismiss_with(head, None)
    }

    pub(crate) fn dismiss_with(
        &self,
        head: VisitId,
        done: Option<DismissCompletion>,
    ) -> Result<()> {
        if self.busy() {
            self.commands
                .borrow_mut()
                .push_back(Command::Dismiss(head, done));
            self.end_hold();
            return Ok(());
        }
        let result = self.apply_dismiss(head);
        if let Some(done) = done {
            done(result);
            Ok(())
        } else {
            result.map(|_| ())
        }
    }

    pub(crate) fn drop_later(&self, id: VisitId, done: Option<DismissCompletion>) -> Result<()> {
        if self.busy() {
            self.commands
                .borrow_mut()
                .push_back(Command::DropLater(id, done));
            self.end_hold();
            return Ok(());
        }
        let result = (|| {
            let forest =
                self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
            match forest.dot(id) {
                Some(crate::forest::Dot::Queued { .. }) => self.apply_dismiss(id),
                Some(crate::forest::Dot::Kept { .. }) => {
                    self.set_later(id, false)?;
                    self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))
                }
                None => Ok(forest),
            }
        })();
        if let Some(done) = done {
            done(result);
            Ok(())
        } else {
            result.map(|_| ())
        }
    }

    fn apply_dismiss(&self, head: VisitId) -> Result<ForestProjection> {
        self.browser.borrow_mut().dismiss(head)?;
        let forest =
            self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
        self.branches
            .queued
            .borrow_mut()
            .retain(|(_, v)| forest.is_waiting(*v));
        let removed: Vec<_> = self
            .branches
            .background
            .borrow()
            .iter()
            .filter(|h| {
                h.page
                    .background_visit()
                    .is_some_and(|v| !forest.is_waiting(v))
            })
            .map(|h| h.page.view())
            .collect();
        for view in removed {
            self.drop_background(view);
        }
        self.receive(PageEvent::Changed);
        Ok(forest)
    }

    pub fn move_pages(&self, what: MoveSet, to: MoveTo) -> Result<()> {
        if self.busy() {
            self.commands
                .borrow_mut()
                .push_back(Command::MovePages { what, to });
            self.end_hold();
            return Ok(());
        }
        let outcome = self.browser.borrow_mut().move_pages(what, to)?;
        match outcome {
            MoveOutcome::Unchanged => {}
            MoveOutcome::TabReordered => self.receive(PageEvent::Changed),
            MoveOutcome::BranchMoved { .. } => {
                if self
                    .settle_undo
                    .borrow()
                    .as_ref()
                    .is_some_and(|undo| matches!(undo.action, RestoreSettled::Tree { .. }))
                {
                    self.settle_undo.borrow_mut().take();
                }
                self.receive(PageEvent::BranchMoved);
            }
        }
        Ok(())
    }

    fn settle_tree(&self, tree: TreeId, away: Away) -> Result<()> {
        self.answer_form_return(false);
        anyhow::ensure!(self.branches.live.borrow().is_some(), "No selected page.");
        let forest =
            self.read(|b| ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?))?;
        let contains = |id| forest.tree_of(id) == Some(tree);
        self.mute.borrow_mut().clear_tree(tree, &forest);
        self.clear_settled_work(contains);
        if self.busy() {
            self.commands
                .borrow_mut()
                .push_back(Command::Settle(tree, away));
            self.end_hold();
            return Ok(());
        }
        self.cancel_continuation();
        let candidate_target = self
            .branches
            .candidate
            .borrow()
            .as_ref()
            .and_then(|p| p.pending_anchor());
        if candidate_target.is_some_and(&contains) {
            self.cancel_candidate();
        }
        self.release_settled_views(contains);
        let summary = forest.tree(tree);
        let name = summary.map(|t| t.title.as_str()).unwrap_or_default();
        let waiting = self
            .read(|b| b.snapshot())?
            .visits
            .iter()
            .filter(|v| v.opened_at.is_none() && v.dismissed_at.is_none() && contains(v.id))
            .count();
        let landing = self.browser.borrow_mut().place_tree(tree, away.to_move())?;
        if matches!(away, Away::Shelf(_)) {
            self.receive(PageEvent::Info(format!("Saved ‘{name}’ for later")));
        } else {
            let reopen = forest
                .current()
                .filter(|id| contains(*id))
                .unwrap_or_else(|| summary.map_or(tree.root(), |t| t.last_visit));
            let message = if waiting > 0 {
                format!("Put away ‘{name}’ · {waiting} waiting kept")
            } else {
                format!("Put away ‘{name}’")
            };
            self.offer_settle_undo(RestoreSettled::Tree { tree, reopen }, message);
        }
        self.receive(PageEvent::Changed);
        self.land(landing)
    }

    fn clear_settled_work(&self, contains: impl Fn(VisitId) -> bool) {
        let candidate = self.branches.candidate.borrow().clone();
        if candidate
            .as_ref()
            .and_then(|p| p.background_visit())
            .is_some_and(&contains)
        {
            self.cancel_opening();
            if let Some(page) = self.branches.candidate.borrow_mut().take() {
                page.cancel();
            }
        }
        self.drop_background_work(&contains);
        let selected = self.branches.live.borrow().clone();
        if let Some(page) = selected.filter(|page| page.current_visit().is_some_and(&contains)) {
            page.retire();
            self.receive(PageEvent::Login(LoginEvent::NewDocument));
        }
    }

    /// Forgets the waiting pages `contains` holds: those queued to load, and those loading or
    /// loaded in the background. Nothing in the foreground is touched.
    fn drop_background_work(&self, contains: impl Fn(VisitId) -> bool) {
        self.branches
            .queued
            .borrow_mut()
            .retain(|(_, v)| !contains(*v));
        let removed: Vec<_> = self
            .branches
            .background
            .borrow()
            .iter()
            .filter(|h| h.page.background_visit().is_some_and(&contains))
            .map(|h| h.page.view())
            .collect();
        for view in removed {
            self.drop_background(view);
        }
    }

    fn release_settled_views(&self, contains: impl Fn(VisitId) -> bool) {
        let belongs = |page: &LivePage| page.current_visit().is_some_and(&contains);
        if self.companion().is_some_and(|p| belongs(&p))
            || self
                .branches
                .live
                .borrow()
                .as_ref()
                .is_some_and(|p| belongs(p))
        {
            self.close_pair();
        }
        let mut removed = Vec::new();
        self.branches.hidden.borrow_mut().retain(|hidden| {
            if belongs(&hidden.page) {
                removed.push(hidden.page.clone());
                false
            } else {
                true
            }
        });
        if !removed.is_empty() {
            self.memory_epoch.set(self.memory_epoch.get() + 1);
            self.cooling.set(true);
            let weak = self.me.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
                if let Some(pages) = weak.upgrade() {
                    pages.cooling.set(false);
                    pages.sample_memory();
                }
            });
        }
        self.retiring.borrow_mut().extend(removed.iter().cloned());
        for page in removed {
            let weak = self.me.clone();
            let view = page.view();
            page.mark_retired();
            let pending = page.clone();
            page.capture_checkpoint_scroll(move || {
                let Some(pages) = weak.upgrade() else { return };
                pages
                    .retiring
                    .borrow_mut()
                    .retain(|page| page.view() != view);
                if let Ok(saved) = Self::release_page(pending) {
                    pages.remember_checkpoint(saved);
                }
                pages.drain_commands();
            });
        }
    }

    fn land(&self, landing: Landing) -> Result<()> {
        match landing {
            Landing::Unchanged => Ok(()),
            Landing::Restore(visit) => self.go(Go::Visit(visit)),
            Landing::Start => {
                let page = Rc::new(LivePage::new(
                    &self.container,
                    self.me.clone(),
                    &self.context,
                )?);

                self.promote(page);
                Ok(())
            }
        }
    }

    pub fn prepare_resume(&self, urls: &[Url]) -> Result<()> {
        if !urls.is_empty() {
            self.start.set(Some(StartPage::Reload));
            return Ok(());
        }
        let choice = startup_choice(&mut self.browser.borrow_mut())?;
        if choice.notify_changed {
            self.receive(PageEvent::Changed);
        }
        self.start.set(Some(choice.page));
        Ok(())
    }
    pub fn resume(&self) -> Result<()> {
        if self.start.get().is_some() {
            anyhow::ensure!(self.branches.live.borrow().is_some(), "No selected page.");
        }
        match self.start.take() {
            Some(StartPage::Reload) => self.reload(),
            Some(StartPage::Show(visit)) => self.go(Go::Visit(visit)),
            Some(StartPage::Blank) => {
                self.cancel_continuation();
                let selected = self.branches.live.borrow().clone();
                if let Some(page) = selected {
                    page.blank();
                }
                Ok(())
            }
            None => Ok(()),
        }
    }
    pub fn open_roots(&self, urls: &[Url]) -> Result<()> {
        if !urls.is_empty() && self.start.get().is_none() {
            anyhow::ensure!(self.branches.live.borrow().is_some(), "No selected page.");
        }
        let roots = self.browser.borrow_mut().add_roots(urls)?;
        let Some(last) = roots.last().copied() else {
            return Ok(());
        };
        self.cancel_continuation();
        self.receive(PageEvent::Changed);
        if self.start.get().is_some() {
            self.start.set(Some(StartPage::Show(last)));
            Ok(())
        } else {
            self.go(Go::Visit(last))
        }
    }
    /// Puts `urls` in the forest for a command, as new trees or waiting under `under`. No
    /// page is shown, selected or focused, and the window is not raised.
    pub fn plant(
        &self,
        under: Option<VisitId>,
        urls: &[Url],
    ) -> Result<Vec<crate::browser::Planted>> {
        let planted = self.browser.borrow_mut().plant(under, urls)?;
        for page in planted.iter().filter(|page| page.new) {
            // Loads only a waiting page of an open tree, so a new tree's first page stays
            // unloaded until the owner arrives there.
            self.queue_background(page.id);
        }
        self.receive(PageEvent::Changed);
        Ok(planted)
    }
    pub fn reload(&self) -> Result<()> {
        self.reload_for(None)
    }

    fn reload_for(&self, document: Option<Document>) -> Result<()> {
        if document
            .as_ref()
            .is_some_and(|document| self.blocking_document().as_ref() != Some(document))
        {
            return Ok(());
        }
        self.answer_form_return(false);
        if self.retired_selected() {
            return Ok(());
        }
        if (self.context.blocking.startup_pending() || self.busy())
            && self.branches.live.borrow().is_some()
        {
            self.commands
                .borrow_mut()
                .push_back(Command::Reload(document));
            self.publish_loading();
            self.end_hold();
            return Ok(());
        }
        let page = self
            .branches
            .live
            .borrow()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No selected page."))?;
        self.cancel_path_continuation();
        let before = page.pending_ticket();
        let result = page.reload();
        if page.pending_ticket().is_some() && page.pending_ticket() != before {
            self.cancel_continuation();
        }
        result
    }
    pub fn remember_selection(&self) -> Result<()> {
        let page = self
            .branches
            .live
            .borrow()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No selected page."))?;
        page.remember_selection()
    }
    /// Types a saved login into the selected page, if it is still on `origin`.
    pub fn fill_login(
        &self,
        origin: &WebOrigin,
        username: &str,
        password: &Secret,
        done: impl FnOnce(Result<()>) + 'static,
    ) -> Result<()> {
        let page = self
            .branches
            .live
            .borrow()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No selected page."))?;
        page.fill_login(origin, username, password, done);
        Ok(())
    }
    fn blocking_document(&self) -> Option<Document> {
        self.branches.live.borrow().as_ref()?.document()
    }

    pub fn blocking_view(&self) -> BlockingView {
        self.context.blocking.view(self.blocking_document())
    }

    pub fn set_site_blocking(&self, document: Document, on: bool) -> Result<()> {
        if self.blocking_document().as_ref() != Some(&document) {
            return Ok(());
        }
        let Some(origin) = WebOrigin::of(&document.page_url) else {
            return Ok(());
        };
        if self.context.blocking.set_site(origin, on)? {
            self.reload_for(Some(document))?;
        }
        Ok(())
    }

    pub fn set_blocking(&self, on: bool) -> Result<()> {
        self.context.blocking.set_on(on)
    }

    pub fn set_capture_enabled(&self, enabled: bool) -> Result<()> {
        let page = self
            .branches
            .live
            .borrow()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No selected page."))?;
        page.set_capture_enabled(enabled)
    }
    pub fn set_trees_help(&self, show: bool) -> Result<()> {
        self.browser.borrow_mut().set_trees_help(show)
    }

    pub fn set_theme(&self, mode: ThemeMode) -> Result<()> {
        self.browser.borrow_mut().set_theme_mode(mode)
    }
    pub fn bookmark_action(
        &self,
        action: crate::browser::BookmarkAction,
    ) -> Result<crate::browser::BookmarkOutcome> {
        use crate::browser::{
            AddBookmarkResult, BookmarkAction, BookmarkOutcome, BookmarkToggle, BookmarkUndoId,
            PlaceResult, UpdateBookmarkResult,
        };
        let next_undo = || {
            let seq = self.next_bookmark_undo.get().wrapping_add(1).max(1);
            self.next_bookmark_undo.set(seq);
            BookmarkUndoId::new(seq)
        };
        match action {
            BookmarkAction::Add(draft) => match self.browser.borrow_mut().add_bookmark(draft)? {
                AddBookmarkResult::Added(bm) => Ok(BookmarkOutcome::Added(bm)),
                AddBookmarkResult::AlreadySaved(bm) => Ok(BookmarkOutcome::AlreadySaved(bm)),
            },
            BookmarkAction::BookmarkCurrent => {
                match self.browser.borrow_mut().bookmark_current()? {
                    Some(bm) => Ok(BookmarkOutcome::CurrentReady(bm)),
                    None => Ok(BookmarkOutcome::NoPage),
                }
            }
            BookmarkAction::ToggleCurrent => {
                match self.browser.borrow_mut().toggle_current_bookmark()? {
                    BookmarkToggle::Added(bm) => Ok(BookmarkOutcome::Added(bm)),
                    BookmarkToggle::Removed(removed) => {
                        let undo = next_undo();
                        let label = removed.label().to_owned();
                        *self.removed_bookmark.borrow_mut() = Some((undo, removed));
                        Ok(BookmarkOutcome::Removed { undo, label })
                    }
                    BookmarkToggle::NoPage => Ok(BookmarkOutcome::NoPage),
                }
            }
            BookmarkAction::Update {
                id,
                expected,
                draft,
            } => match self
                .browser
                .borrow_mut()
                .update_bookmark(id, expected.as_ref(), draft)?
            {
                UpdateBookmarkResult::Updated(bm) => Ok(BookmarkOutcome::Updated(bm)),
                UpdateBookmarkResult::Unchanged(bm) => Ok(BookmarkOutcome::Unchanged(bm)),
                UpdateBookmarkResult::AlreadySaved(bm) => Ok(BookmarkOutcome::AlreadySaved(bm)),
                UpdateBookmarkResult::ChangedElsewhere => Ok(BookmarkOutcome::ChangedElsewhere),
            },
            BookmarkAction::Place { what, to } => {
                match self.browser.borrow_mut().place_bookmarks(&what, &to)? {
                    PlaceResult::Placed(placement) => Ok(BookmarkOutcome::Placed(placement)),
                    PlaceResult::Unchanged => Ok(BookmarkOutcome::NoOp),
                    PlaceResult::Refused(err) => Ok(BookmarkOutcome::Refused(err)),
                }
            }
            BookmarkAction::Remove(what) => {
                match self.browser.borrow_mut().remove_bookmarks(&what)? {
                    Some(removed) => {
                        let undo = next_undo();
                        let label = removed.label();
                        *self.removed_bookmark.borrow_mut() = Some((undo, removed));
                        Ok(BookmarkOutcome::Removed { undo, label })
                    }
                    None => Ok(BookmarkOutcome::NoOp),
                }
            }
            BookmarkAction::UndoRemove(id) => {
                restore_bookmark_undo(&self.removed_bookmark, id, |removed| {
                    self.browser.borrow_mut().restore_bookmarks(removed)
                })
            }
        }
    }
    pub fn pending_bookmark_undo_label(
        &self,
        id: crate::browser::BookmarkUndoId,
    ) -> Option<String> {
        self.removed_bookmark
            .borrow()
            .as_ref()
            .and_then(|(stored, removed)| (*stored == id).then(|| removed.label()))
    }
    pub fn decline(&self, key: &crate::suggest::SuggestionKey) -> Result<()> {
        self.browser.borrow_mut().decline(key)
    }
    pub fn set_tree_note(&self, tree: TreeId, text: &str) -> Result<()> {
        self.browser.borrow_mut().set_tree_note(tree, text)
    }

    pub(crate) fn continue_page(
        &self,
        tree: TreeId,
        page: VisitId,
        on_queued: impl FnOnce(),
    ) -> Result<()> {
        let forest = self.read(|b| b.forest(crate::browser::ForestScope::All))?;
        let Some(summary) = forest.tree(tree) else {
            return Ok(());
        };
        if forest.tree_of(page) != Some(tree) || !forest.is_drawn(page) {
            return Ok(());
        }
        match summary.place {
            crate::browser::Place::Elsewhere { .. } => {
                self.place_tree(tree, crate::browser::Move::Continue)?
            }
            crate::browser::Place::Tab { .. } => {}
            _ => return Ok(()),
        }
        self.go_deferring_cold_cross_tree(Go::RestoreTabRow { tree, page }, on_queued)
    }

    pub fn rename_tree(&self, tree: TreeId, name: &str) -> Result<()> {
        self.browser.borrow_mut().rename_tree(tree, name)
    }
    pub fn focus(&self) {
        let selected = self.branches.live.borrow().clone();
        if let Some(page) = selected {
            if let Some(window) = page
                .native
                .widget()
                .toplevel()
                .and_downcast::<gtk::Window>()
            {
                if self.companion().is_some() && !window.is_active() {
                    window.present();
                }
            }
            page.focus();
        }
    }

    pub(crate) fn is_selected_page_target(&self, widget: &gtk::Widget) -> bool {
        self.branches.live.borrow().as_ref().is_some_and(|page| {
            let selected = page.native.widget();
            widget == selected || widget.is_ancestor(selected)
        })
    }

    pub(crate) fn has_focus(&self) -> bool {
        self.branches
            .live
            .borrow()
            .as_ref()
            .is_some_and(|page| page.native.widget().has_focus())
    }

    pub(crate) fn paste_plain_text(&self) {
        let Some(view) = self
            .branches
            .live
            .borrow()
            .as_ref()
            .map(|p| Rc::downgrade(&p.native))
        else {
            return;
        };
        gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).request_text(move |_, text| {
            let (Some(view), Some(text)) = (view.upgrade(), text) else {
                return;
            };
            if view.widget().has_focus() && !text.is_empty() {
                view.insert_text(text);
            }
        });
    }

    fn fullscreen_view(&self) -> Option<Rc<dyn EngineView>> {
        self.fullscreen.borrow().as_ref().and_then(|w| w.upgrade())
    }

    /// Whether `view` is the page shown fullscreen.
    fn is_fullscreen_view(&self, view: &gtk::Widget) -> bool {
        self.fullscreen_view().is_some_and(|v| v.widget() == view)
    }

    /// Whether a page covers the window, chrome included.
    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen_view().is_some()
    }

    /// The selected `view` entered fullscreen: it takes the whole window.
    fn fullscreen_entered(&self, view: &gtk::Widget) {
        if view.parent().as_ref() != Some(self.container.upcast_ref()) {
            return;
        }
        let selected = self
            .branches
            .live
            .borrow()
            .as_ref()
            .filter(|page| page.native.widget() == view)
            .map(|page| Rc::downgrade(&page.native));
        *self.fullscreen.borrow_mut() = selected;
        self.fullscreen_changed(true);
    }

    /// `view` left fullscreen, or must: it goes back below the chrome.
    fn fullscreen_left(&self, view: &gtk::Widget) {
        if !self.is_fullscreen_view(view) {
            return;
        }
        *self.fullscreen.borrow_mut() = None;
        self.fullscreen_changed(false);
    }

    fn fullscreen_changed(&self, on: bool) {
        if let Some(peer) = self.companion() {
            let widget = peer.native.widget();
            if widget.parent().as_ref() == Some(self.container.upcast_ref()) {
                widget.set_child_visible(!on);
            }
        }
        let observer = self.observer.borrow().clone();
        if let Some(observer) = observer {
            observer(PageEvent::Fullscreen(on));
        } else {
            self.place_views();
        }
    }

    fn content_rect_for(&self, view: &gtk::Widget) -> Rect {
        let layout = self.layout.get();
        if self.is_fullscreen_view(view) {
            layout.window()
        } else {
            self.pane_rect(view, layout.content())
        }
    }

    fn place_view(&self, view: &gtk::Widget) {
        if view.parent().as_ref() != Some(self.container.upcast_ref()) {
            return;
        }
        let Rect {
            x,
            y,
            width,
            height,
        } = self.content_rect_for(view);
        let rect = gtk::Allocation::new(x, y, width, height);
        if view.size_request() != (rect.width(), rect.height()) {
            view.set_size_request(rect.width(), rect.height());
        }
        if self.container.child_property::<i32>(view, "x") != rect.x()
            || self.container.child_property::<i32>(view, "y") != rect.y()
        {
            self.container.move_(view, rect.x(), rect.y());
        }
        if view.allocation() != rect {
            view.size_allocate(&rect);
        }
        let chrome = self.chrome.borrow().as_ref().and_then(|w| w.upgrade());
        let held = self
            .hold
            .borrow()
            .as_ref()
            .map(|h| h.outgoing.native.clone());
        stack::Stack::order(
            &self.container,
            chrome.as_ref(),
            held.as_ref().map(|w| w.widget()),
        );
        #[cfg(feature = "gui-smoke")]
        if view.is_mapped() {
            let observer = self.placement_observer.borrow().clone();
            if let (Some(observer), Some(view)) =
                (observer, view.downcast_ref::<engine::webkit::NativeView>())
            {
                observer(view);
            }
        }
    }

    #[cfg(feature = "gui-smoke")]
    pub fn live_visits(&self) -> Vec<VisitId> {
        let mut visits: Vec<_> = self
            .branches
            .hidden
            .borrow()
            .iter()
            .filter_map(|h| h.page.current_visit())
            .collect();
        visits.extend(
            self.branches
                .live
                .borrow()
                .iter()
                .filter_map(|p| p.current_visit()),
        );
        visits.extend(self.companion().and_then(|p| p.current_visit()));
        visits.extend(
            self.hold
                .borrow()
                .iter()
                .filter_map(|h| h.outgoing.current_visit()),
        );
        visits
    }

    #[cfg(feature = "gui-smoke")]
    pub fn inject_recent_memory_sample(&self, used: u64) {
        self.memory_epoch.set(self.memory_epoch.get() + 1);
        self.sample_started.set(Some(std::time::Instant::now()));
        self.apply_sample(used);
    }

    #[cfg(feature = "gui-smoke")]
    pub fn set_background_timeout(&self, timeout: std::time::Duration) {
        BACKGROUND_TIMEOUT.with(|limit| limit.set(timeout));
    }

    #[cfg(feature = "gui-smoke")]
    pub fn inject_memory_sample(&self, sample: Option<u64>) {
        if let Some(used) = sample {
            self.apply_sample(used);
        }
    }

    #[cfg(feature = "gui-smoke")]
    pub fn observe_release(&self, observer: impl Fn(ReleaseEvent) + 'static) {
        *self.release_observer.borrow_mut() = Some(Rc::new(observer));
    }

    #[cfg(feature = "gui-smoke")]
    fn release_event(&self, page: &LivePage, phase: ReleasePhase) {
        self.emit_release(ReleaseEvent {
            view: page.view(),
            widget: page.native.widget().as_ptr() as usize,
            phase,
        });
    }

    #[cfg(feature = "gui-smoke")]
    fn emit_release(&self, event: ReleaseEvent) {
        let observer = self.release_observer.borrow().clone();
        if let Some(observer) = observer {
            observer(event);
        }
    }

    #[cfg(feature = "gui-smoke")]
    pub fn observe_page_placement(&self, observer: impl Fn(&engine::webkit::NativeView) + 'static) {
        *self.placement_observer.borrow_mut() = Some(Rc::new(observer));
    }

    fn register_view(&self, view: &gtk::Widget) {
        self.views.borrow_mut().push(view.downgrade());
        let weak = self.me.clone();
        view.connect_unmap(move |view| {
            if let Some(pages) = weak.upgrade() {
                let selected = pages
                    .branches
                    .live
                    .borrow()
                    .as_ref()
                    .is_some_and(|page| page.native.widget() == view);
                if selected {
                    pages.end_hold();
                }
            }
        });
        let weak = self.me.clone();
        view.connect_event(move |view, event| {
            let input = matches!(
                event.event_type(),
                gdk::EventType::KeyPress
                    | gdk::EventType::KeyRelease
                    | gdk::EventType::ButtonPress
                    | gdk::EventType::ButtonRelease
                    | gdk::EventType::DoubleButtonPress
                    | gdk::EventType::TripleButtonPress
                    | gdk::EventType::MotionNotify
                    | gdk::EventType::Scroll
                    | gdk::EventType::TouchBegin
                    | gdk::EventType::TouchUpdate
                    | gdk::EventType::TouchEnd
            );
            let Some(pages) = weak.upgrade().filter(|_| input) else {
                return glib::Propagation::Proceed;
            };
            let selected = pages.is_selected_page_target(view);
            if !selected && pages.companion().is_some_and(|p| p.native.widget() == view) {
                if matches!(
                    event.event_type(),
                    gdk::EventType::ButtonPress
                        | gdk::EventType::TouchBegin
                        | gdk::EventType::KeyPress
                ) {
                    if let Err(error) = pages.focus_other(Step::Switch) {
                        pages.receive(PageEvent::Error(error.to_string()));
                        return glib::Propagation::Stop;
                    }
                }
                return glib::Propagation::Proceed;
            }
            if !selected {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });

        for map in [false, true] {
            let weak = self.me.clone();
            let place = move |view: &gtk::Widget| {
                if let Some(pages) = weak.upgrade() {
                    pages.place_view(view);
                }
            };
            if map {
                view.connect_map(place);
            } else {
                view.connect_show(place);
            }
        }
        self.place_view(view);
    }

    pub(crate) fn set_chrome(&self, chrome: &gtk::Widget) {
        *self.chrome.borrow_mut() = Some(chrome.downgrade());
    }

    pub(crate) fn set_popup_logins(&self, logins: Rc<PopupLogins>) {
        self.context.set_popup_logins(logins);
    }

    #[cfg(feature = "gui-smoke")]
    pub fn resize(&self, width: f64, height: f64) {
        self.set_layout(crate::ui::standalone_layout(
            width.round() as i32,
            height.round() as i32,
        ));
    }

    pub(crate) fn set_layout(&self, layout: WindowLayout) {
        let previous = self.layout.replace(layout);
        if previous.content() != layout.content()
            || previous.window() != layout.window()
            || previous.fullscreen() != layout.fullscreen()
        {
            self.place_views();
        }
    }

    fn place_views(&self) {
        let views: Vec<_> = self
            .views
            .borrow()
            .iter()
            .filter_map(|w| w.upgrade())
            .collect();
        self.views.borrow_mut().retain(|w| w.upgrade().is_some());
        for view in views {
            self.place_view(&view);
        }
    }
    pub fn apply_cookie_batches(
        &self,
        batches: Vec<crate::cookies::Batch>,
        done: impl FnOnce(std::result::Result<usize, CookieApplyError>) + 'static,
    ) {
        self.context
            .engine()
            .apply_cookie_batches(batches, Box::new(done));
    }

    pub fn clear_site_data(
        &self,
        categories: SiteDataCategories,
        scope: SiteDataScope,
        done: impl FnOnce(Result<()>) + 'static,
    ) {
        self.context
            .engine()
            .clear_site_data(categories, scope, Box::new(done));
    }
    // The per-branch PR calls the checkpoint lifecycle.
    #[cfg_attr(not(feature = "gui-smoke"), allow(dead_code))]
    fn checkpoint_and_release(
        &self,
        done: impl FnOnce(Result<live::Checkpoint>) + 'static,
    ) -> Result<()> {
        self.end_hold();
        let page = self
            .branches
            .live
            .borrow_mut()
            .take()
            .ok_or_else(|| anyhow::anyhow!("No live page."))?;
        self.releases.set(self.releases.get() + 1);
        let weak = self.me.clone();
        let finish = move |result| {
            if let Some(pages) = weak.upgrade() {
                pages.releases.set(pages.releases.get() - 1);
            }
            done(result);
        };
        let pending = page.clone();
        page.capture_checkpoint_scroll(move || finish(Self::release_page(pending)));
        Ok(())
    }

    fn release_page(page: Rc<LivePage>) -> Result<live::Checkpoint> {
        let saved = page.checkpoint();
        drop(page);
        saved
    }

    fn discard_view_continuation(&self, navigation: &crate::browser::Navigation) {
        discard_continuation(&mut self.continuation.borrow_mut(), navigation);
    }

    #[cfg(feature = "gui-smoke")]
    pub fn release_selected_page(&self) {
        let weak = self.me.clone();
        let _ = self.checkpoint_and_release(move |saved| {
            if let Some(pages) = weak.upgrade() {
                *pages.checkpoint.borrow_mut() = saved.ok();
            }
        });
    }
    #[cfg(feature = "gui-smoke")]
    pub fn mount_selected_page(self: &Rc<Self>, container: &gtk::Fixed) -> Result<()> {
        let page = LivePage::new(container, Rc::downgrade(self), &self.context)?;
        let old = self.branches.live.borrow_mut().replace(Rc::new(page));
        if let Some(old) = old {
            let pending = old.clone();
            old.capture_checkpoint_scroll(move || {
                let _ = Self::release_page(pending);
            });
        }
        self.checkpoint.borrow_mut().take();
        Ok(())
    }
    // The per-branch PR calls the checkpoint lifecycle.
    #[cfg_attr(not(feature = "gui-smoke"), allow(dead_code))]
    fn revive_at(
        &self,
        container: &gtk::Fixed,
        saved: Option<&live::Checkpoint>,
        visit: VisitId,
    ) -> Result<live::Revival> {
        anyhow::ensure!(!self.busy(), "Page release still pending.");
        anyhow::ensure!(self.branches.live.borrow().is_none(), "Page still live.");
        let (page, cold) = match saved {
            Some(saved) => {
                LivePage::revive(container, self.me.clone(), &self.context, saved, visit)?
            }
            None => (
                LivePage::new(container, self.me.clone(), &self.context)?,
                live::Revival::Cold,
            ),
        };
        page.show();

        let page = Rc::new(page);
        *self.branches.live.borrow_mut() = Some(page.clone());
        #[cfg(feature = "gui-smoke")]
        {
            let observer = self.before_revival.borrow().clone();
            if let Some(observer) = observer {
                observer();
            }
        }
        page.restore_revived(visit)?;
        page.show();
        Ok(cold)
    }

    #[cfg(feature = "gui-smoke")]
    pub fn revive_selected_page(&self, container: &gtk::Fixed, visit: VisitId) -> Result<bool> {
        let saved = self.checkpoint.borrow_mut().take();
        self.revive_at(container, saved.as_ref(), visit)
            .map(|outcome| matches!(outcome, live::Revival::Cold))
    }

    #[cfg(feature = "gui-smoke")]
    pub fn has_pending_continuation(&self) -> bool {
        self.continuation.borrow().is_some()
    }

    #[cfg(feature = "gui-smoke")]
    pub fn before_revival_traversal(&self, observer: impl Fn() + 'static) {
        *self.before_revival.borrow_mut() = Some(Rc::new(observer));
    }

    #[cfg(feature = "gui-smoke")]
    pub fn forget_history_visit(&self, visit: VisitId) {
        self.page().forget_history_visit(visit);
    }

    #[cfg(feature = "gui-smoke")]
    pub fn revival_refusals(&self) -> usize {
        self.page().revival_refusals()
    }

    #[cfg(feature = "gui-smoke")]
    pub fn selected_history_visits(&self) -> Vec<VisitId> {
        self.page().history_visits()
    }

    #[cfg(feature = "gui-smoke")]
    pub fn checkpoint_size(&self) -> Option<usize> {
        self.checkpoint.borrow().as_ref().map(|c| c.bytes.len())
    }

    #[cfg(feature = "gui-smoke")]
    pub fn corrupt_checkpoint(&self, kind: &str) {
        let mut checkpoint = self.checkpoint.borrow_mut();
        let saved = checkpoint.as_mut().expect("checkpoint");
        match kind {
            "length" => {
                saved.entries.pop();
            }
            "position" => saved.current = usize::MAX,
            "url" => saved.entries[0].stored_url = Url::parse("https://invalid.example/").unwrap(),
            _ => panic!("unknown corruption"),
        }
    }
    #[cfg(feature = "gui-smoke")]
    pub fn selected_page(&self) -> SelectedPage<'_> {
        SelectedPage {
            pages: self,
            native: engine::webkit::webkit_view_for_tests(&*self.page().native).clone(),
        }
    }
}

#[cfg(feature = "gui-smoke")]
pub struct SelectedPage<'a> {
    pages: &'a Pages,
    pub native: engine::webkit::NativeView,
}
#[cfg(feature = "gui-smoke")]
impl SelectedPage<'_> {
    pub fn navigate(&self, url: Url, target: NavigationTarget) -> Result<()> {
        self.pages.go(Go::Address { url, target })
    }
    pub fn restore(&self, visit: VisitId) -> Result<()> {
        self.pages.go(Go::Visit(visit))
    }
    pub fn back(&self) -> Result<()> {
        self.pages.go(Go::Parent)
    }
    pub fn focus(&self) {
        self.pages.focus();
    }
    pub fn open_citation(&self, visit: VisitId) -> Result<()> {
        self.pages.go(Go::Citation(visit))
    }
    pub fn reload(&self) -> Result<()> {
        self.pages.reload()
    }
    pub fn capture_enabled(&self) -> Result<bool> {
        self.pages.read(|b| b.capture_enabled())
    }
    pub fn remember_selection(&self) -> Result<()> {
        self.pages.remember_selection()
    }
}

fn discard_continuation(
    pending: &mut Option<PendingContinuation>,
    navigation: &crate::browser::Navigation,
) {
    if pending
        .as_ref()
        .is_some_and(|c| c.state.ticket().belongs_to(navigation))
    {
        pending.take();
    }
}

/// The feedback after a delete: the tree's title for one whole tree, otherwise the page
/// and how many pages went with it.
fn deleted_text(
    forest: &ForestProjection,
    record: &crate::browser::Deleted,
    head: Option<VisitId>,
) -> String {
    match (record.trees(), head.and_then(|h| forest.visit(h))) {
        ([tree], _) => format!(
            "Deleted ‘{}’",
            forest
                .tree(*tree)
                .map(|t| t.title.as_str())
                .unwrap_or_default()
        ),
        ([], Some(page)) => match record.pages() {
            1 => format!("Deleted ‘{}’", page.label()),
            2 => format!("Deleted ‘{}’ and 1 page under it", page.label()),
            n => format!("Deleted ‘{}’ and {} pages under it", page.label(), n - 1),
        },
        (trees, _) => format!("Deleted {} trees", trees.len()),
    }
}

#[cfg(test)]
mod continuation_tests {
    use super::*;
    use crate::browser::Navigation;

    #[test]
    fn checkpoint_discards_only_the_owning_views_continuation() {
        let mut source = Navigation::default();
        let mut target = Navigation::default();
        let url = Url::parse("https://example.org/").unwrap();
        let source_ticket = source.native_request(url.clone());
        let target_ticket = target.native_request(url.clone());
        let directory = tempfile::tempdir().unwrap();
        let mut browser = Browser::open(&directory.path().join("forest.sqlite3")).unwrap();
        let visit = browser.add_roots(&[url]).unwrap()[0];
        for ticket in [source_ticket, target_ticket] {
            for state in [
                ContinuationState::Waiting(ticket),
                ContinuationState::Committed { ticket, visit },
                ContinuationState::Ready { ticket, visit },
            ] {
                let mut pending = Some(PendingContinuation {
                    state,
                    action: Continuation::BranchPalette,
                });
                discard_continuation(&mut pending, &source);
                assert_eq!(pending.is_none(), ticket == source_ticket);
            }
        }
    }

    #[test]
    fn waiting_continuation_requires_its_own_attempt() {
        let mut navigation = Navigation::default();
        let url = Url::parse("https://example.org/").unwrap();
        let first = navigation.native_request(url.clone());
        let state = ContinuationState::Waiting(first);
        assert!(!state.invalidated_by(Some(first)));
        let replacement = navigation.native_request(url);
        assert!(state.invalidated_by(Some(replacement)));
        navigation.failed(replacement);
        assert!(state.invalidated_by(navigation.pending_ticket()));
    }

    #[test]
    fn cancellation_and_blank_invalidate_waiting_continuation() {
        let mut navigation = Navigation::default();
        let ticket = navigation.native_request(Url::parse("https://example.org/").unwrap());
        let state = ContinuationState::Waiting(ticket);
        navigation.clear();
        assert!(state.invalidated_by(navigation.pending_ticket()));
    }

    #[test]
    fn committed_and_ready_transitions() {
        let mut navigation = Navigation::default();
        let url = Url::parse("https://example.org/").unwrap();
        let ticket = navigation.native_request(url.clone());
        let replacement = navigation.native_request(url.clone());
        let directory = tempfile::tempdir().unwrap();
        let mut browser = Browser::open(&directory.path().join("forest.sqlite3")).unwrap();
        let visit = browser.add_roots(&[url]).unwrap()[0];
        let mut state = ContinuationState::Waiting(ticket);
        assert!(state.finished().is_none());
        assert!(!state.committed(replacement, visit, false));
        assert!(state.committed(ticket, visit, false));
        assert!(!state.invalidated_by(None));
        assert!(!state.invalidated_by(Some(ticket)));
        assert!(state.invalidated_by(Some(replacement)));
        assert!(!state.committed(ticket, visit, false));
        assert_eq!(state.finished(), Some(ticket));
        assert!(matches!(state, ContinuationState::Ready { visit: v, .. } if v == visit));
        assert!(!state.invalidated_by(Some(replacement)));
        assert!(!state.invalidated_by(None));
        assert!(state.finished().is_none());
        assert!(!state.committed(replacement, visit, false));
        let mut same_document = ContinuationState::Waiting(ticket);
        assert!(same_document.committed(ticket, visit, true));
        assert!(matches!(same_document, ContinuationState::Ready { .. }));
    }
    #[test]
    fn every_state_handles_failure_and_explicit_discard() {
        let mut navigation = Navigation::default();
        let url = Url::parse("https://example.org/").unwrap();
        let ticket = navigation.native_request(url.clone());
        let other = navigation.native_request(url.clone());
        let directory = tempfile::tempdir().unwrap();
        let mut browser = Browser::open(&directory.path().join("forest.sqlite3")).unwrap();
        let visit = browser.add_roots(&[url]).unwrap()[0];
        for state in [
            ContinuationState::Waiting(ticket),
            ContinuationState::Committed { ticket, visit },
            ContinuationState::Ready { ticket, visit },
        ] {
            for _cause in ["cancel", "blank", "settle"] {
                assert!(state.transition(ContinuationEvent::Discard).is_none());
            }
            let ready = matches!(state, ContinuationState::Ready { .. });
            assert_eq!(state.transition(ContinuationEvent::Failed).is_some(), ready);
            assert_eq!(
                state
                    .transition(ContinuationEvent::Pending(Some(other)))
                    .is_some(),
                ready
            );
            assert!(state
                .transition(ContinuationEvent::Pending(Some(ticket)))
                .is_some());
            assert_eq!(
                state.transition(ContinuationEvent::Pending(None)).is_some(),
                !matches!(state, ContinuationState::Waiting(_))
            );
            assert_eq!(
                state
                    .transition(ContinuationEvent::Commit {
                        ticket: other,
                        visit,
                        same_document: false
                    })
                    .is_some(),
                ready
            );
        }
    }
}

fn restore_bookmark_undo(
    slot: &RefCell<
        Option<(
            crate::browser::BookmarkUndoId,
            crate::browser::RemovedBookmarks,
        )>,
    >,
    id: crate::browser::BookmarkUndoId,
    restore: impl FnOnce(&crate::browser::RemovedBookmarks) -> Result<crate::browser::Restored>,
) -> Result<crate::browser::BookmarkOutcome> {
    let restored = {
        let guard = slot.borrow();
        let Some((stored, removed)) = guard.as_ref() else {
            return Ok(crate::browser::BookmarkOutcome::NoOp);
        };
        if *stored != id {
            return Ok(crate::browser::BookmarkOutcome::NoOp);
        }
        restore(removed)?
    };
    *slot.borrow_mut() = None;
    if restored.restored == 0 {
        Ok(crate::browser::BookmarkOutcome::NoOp)
    } else {
        Ok(crate::browser::BookmarkOutcome::Restored(restored))
    }
}

#[cfg(test)]
mod bookmark_undo_tests {
    use super::*;
    use crate::browser::{
        AddBookmarkResult, BookmarkDraft, BookmarkOutcome, BookmarkSelection, BookmarkUndoId,
        Restored,
    };

    #[test]
    fn failed_restore_retains_undo_slot_for_retry() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut browser = Browser::open(&dir.path().join("forest.sqlite3"))?;
        let AddBookmarkResult::Added(bm) = browser.add_bookmark(
            BookmarkDraft::from_input("https://retry.test/", "Retry", Some("Docs")).unwrap(),
        )?
        else {
            panic!("expected Added");
        };
        let removed = browser
            .remove_bookmarks(&BookmarkSelection::One(bm.id))?
            .unwrap();
        let undo_id = BookmarkUndoId::new(1);
        let slot = RefCell::new(Some((undo_id, removed)));

        let err = restore_bookmark_undo(&slot, undo_id, |_| anyhow::bail!("injected db failure"));
        assert!(err.is_err());
        assert!(
            slot.borrow().is_some(),
            "failed restore must keep undo slot"
        );

        let outcome = restore_bookmark_undo(&slot, undo_id, |r| browser.restore_bookmarks(r))?;
        assert_eq!(
            outcome,
            BookmarkOutcome::Restored(Restored {
                restored: 1,
                skipped: 0
            })
        );
        assert!(slot.borrow().is_none(), "successful restore consumes slot");
        assert_eq!(browser.bookmarks()?, vec![bm]);
        Ok(())
    }
}

#[cfg(test)]
mod settle_undo_tests {
    use super::*;
    use crate::browser::{Navigation, Visibility};

    #[test]
    fn branch_undo_returns_only_when_the_put_away_moved_the_current_page() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut browser = Browser::open(&dir.path().join("forest.sqlite3"))?;
        let mut navigation = Navigation::default();
        let mut open = |browser: &mut Browser, path, target| -> Result<VisitId> {
            let url = Url::parse(&format!("https://example.org/{path}"))?;
            browser.navigate(&mut navigation, url.clone(), target)?;
            let ticket = navigation.pending_ticket().unwrap();
            navigation.started(ticket);
            assert!(browser.commit_load(&mut navigation, ticket, url, Visibility::Selected)?);
            Ok(browser.snapshot()?.current.unwrap())
        };
        let root = open(&mut browser, "root", NavigationTarget::Root)?;
        let head = open(&mut browser, "head", NavigationTarget::ChildOf(root))?;
        let child = open(&mut browser, "child", NavigationTarget::ChildOf(head))?;

        let undo = |action: PutAway, previous| {
            let RestoreSettled::Branches { batch, return_to } =
                RestoreSettled::branches(action.batch, action.landing, Some(previous))
            else {
                unreachable!();
            };
            (batch, return_to)
        };

        let put_away = browser.put_away_branches(&[head])?.unwrap();
        let (batch, moved) = undo(put_away, child);
        browser.undo_put_away(&batch)?;

        let sibling = open(&mut browser, "sibling", NavigationTarget::ChildOf(root))?;
        let put_away = browser.put_away_branches(&[head])?.unwrap();
        let (batch, stayed) = undo(put_away, sibling);
        browser.undo_put_away(&batch)?;

        let tidy = browser
            .tidy_current_tree(
                TidyScope {
                    tree: TreeId(root),
                    here: sibling,
                },
                &Default::default(),
            )?
            .unwrap();
        let (_, tidied) = undo(tidy, sibling);
        assert_eq!([moved, stayed, tidied], [Some(child), None, None]);

        Ok(())
    }

    #[test]
    fn queued_heading_reads_last_go_entry() {
        let mut commands = std::collections::VecDeque::new();
        assert_eq!(queued_heading_of(&commands), None);

        let first: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
        let second = Url::parse("https://example.test/next").unwrap();
        commands.push_back(Command::Go(Box::new(QueuedGo {
            go: Go::Visit(first),
            continuation: None,
            reparent: false,
            heading: Some(PendingTarget::Visit(first)),
        })));
        commands.push_back(Command::Reload(None));
        assert_eq!(
            queued_heading_of(&commands),
            Some(Some(PendingTarget::Visit(first)))
        );

        commands.push_back(Command::Go(Box::new(QueuedGo {
            go: Go::Address {
                url: second.clone(),
                target: NavigationTarget::Root,
            },
            continuation: None,
            reparent: false,
            heading: Some(PendingTarget::NewTree(second.clone())),
        })));
        assert_eq!(
            queued_heading_of(&commands),
            Some(Some(PendingTarget::NewTree(second)))
        );

        commands.push_back(Command::Go(Box::new(QueuedGo {
            go: Go::Parent,
            continuation: None,
            reparent: false,
            heading: None,
        })));
        assert_eq!(queued_heading_of(&commands), Some(None));
    }
}

fn queued_heading_of(
    commands: &std::collections::VecDeque<Command>,
) -> Option<Option<PendingTarget>> {
    commands.iter().rev().find_map(|command| match command {
        Command::Go(queued) => Some(queued.heading.clone()),
        _ => None,
    })
}
