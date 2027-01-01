mod address;
mod background;
mod blocking;
mod chrome;
mod cli;
mod closing;
mod column;
mod devtools;
mod favorites;
mod file_drag;
mod forms;
mod history;
mod imports;
mod keyboard;
mod launcher;
mod local;
mod logins;
mod map;
mod page_text;
mod palette;
mod panes;
#[cfg(target_os = "linux")]
#[path = "../platform/linux/mod.rs"]
mod platform;
mod profiles;
mod recovery;
mod replication;
mod session;
mod site_icons;
mod surfaces;
#[cfg(test)]
mod test_page;
mod tree;

use canopy::{
    address::{Destination, SearchEngineStore, destination_with},
    browser::{Bookmark, Capture, Landing, TabKind, TreeId, Visibility, Visit, VisitId, tab_kind},
    forest::{ForestProjection, TreeSummary},
    palette::{PaletteItem, PaletteScope},
};
use chrome::SidebarItem;
use column::{Column, Organization, TabUpdate};
use favorites::{Pin, PinEdit, PinKey, PinScope, Pins, Site};
use palette::{HistoryAction, Palette, Presentation, Scope};

use address::Address;
use anyhow::{Context as _, Result, bail, ensure};
use canopy_desktop::page::{EntryId, Event, LinkDestination, Page, Update};
use canopy_desktop::profile::Profile;
use gpui::{
    App, Bounds, ClipboardItem, Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, NavigationDirection, ObjectFit, Pixels, Point, QuitMode,
    ScrollEvent, Window, WindowBounds, WindowOptions, div, img, prelude::*, px, rgb,
};
use platform::{capture, downloads};
use site_icons::SiteIcons;
use std::path::{Path, PathBuf};
use surfaces::page_image;
use tree::{Act, Change, Draft, HistoryTarget, LivePage, Target, Tree};
use url::Url;

const APP_ID: &str = "dev.binoui.canopy.gpui";
const BAR: f32 = 44.;
/// How much of the shell shows beside and below a page.
const GUTTER: f32 = 8.;
/// The corner radius of a page.
const CARD: f32 = 10.;
const FONT: &str = "Inter Variable";

fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            gpui::size(px(1190.), px(780.)),
            cx,
        ))),
        window_min_size: Some(gpui::size(px(740.), px(480.))),
        app_id: Some(APP_ID.into()),
        ..Default::default()
    }
}

pub(super) fn run() -> Result<()> {
    let Some(cli::Launch {
        profile,
        profiles,
        store,
        addresses,
    }) = cli::launch(std::env::args_os().skip(1))?
    else {
        return Ok(());
    };
    let dir = profile.directory().to_owned();
    let active = profiles.active().directory(&dir);
    let search_engine = SearchEngineStore::load(&active);
    let mut urls = Vec::new();
    for input in addresses {
        let (Destination::Search(url) | Destination::Address(url)) =
            destination_with(&input, search_engine.get())?;
        urls.push(url);
    }
    let Some(instance) = platform::launch(&dir, &urls)? else {
        return Ok(());
    };
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            cx.text_system()
                .add_fonts(
                    // The text system loads a variable font at its default weight only.
                    [
                        include_bytes!("../../../assets/fonts/InterVariable.ttf").as_slice(),
                        include_bytes!("../../../assets/fonts/Inter-Medium.ttf"),
                        include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf"),
                    ]
                    .map(std::borrow::Cow::Borrowed)
                    .into(),
                )
                .expect("load Canopy font");
            let open = cx.open_window(window_options(cx), move |window, cx| {
                window.set_window_title("Canopy");
                window
                    .observe_window_display(|window, _| window.refresh())
                    .detach();
                cx.new(move |cx| {
                    profiles::Host::new(profile, profiles, store, instance, urls, window, cx)
                })
            });
            cx.spawn(async move |_cx| {
                open.await.expect("open Canopy window");
            })
            .detach();
        });
    #[cfg(target_os = "linux")]
    canopy_desktop::wait_for_atlas();
    Ok(())
}

enum Workspace {
    Regular {
        profile: Profile,
        instance: Option<(platform::Listener, platform::InstanceGuard)>,
        root_lock: std::rc::Rc<platform::RootInstance>,
    },
    Private(canopy::blocking::RequestBlocker),
}

impl Shell {
    pub(crate) fn is_private(&self) -> bool {
        self.dir.is_none()
    }

    fn open_profile(
        workspace: Workspace,
        store: platform::Store,
        window: &mut Window,
        cx: &mut Context<profiles::Host>,
    ) -> Result<gpui::Entity<Self>> {
        let private = matches!(workspace, Workspace::Private(_));
        let defaults;
        let (dir, helper, mut tree) = match &workspace {
            Workspace::Regular { profile, .. } => (
                profile.directory().to_owned(),
                platform::Helper::prepare(profile.directory())?,
                Tree::open(&profile.database())?,
            ),
            Workspace::Private(_) => {
                defaults = tempfile::tempdir_in("/dev/shm")?;
                (
                    defaults.path().to_owned(),
                    platform::Helper::Private,
                    Tree::new(canopy::browser::Browser::in_memory()?),
                )
            }
        };
        let search_engine = if private {
            SearchEngineStore::in_memory()
        } else {
            SearchEngineStore::load(&dir)
        };
        let (replication, wakes) = if private {
            (replication::Session::default(), None)
        } else {
            let (session, wakes) = replication::Session::start(&dir, &tree.browser, store)?;
            (session, Some(wakes))
        };
        let theme = tree.browser.theme_mode()?;
        let remember_pages = !private && tree.browser.capture_enabled()?;
        let provider = if private {
            canopy::logins::provider::ConfiguredProvider::Off
        } else {
            canopy::logins::provider::configured(&dir)
        };
        let (blocking, blocker) = blocking::Blocking::open(&dir);
        let mut forest = tree.forest()?;
        let mut pins = if private {
            Pins::default()
        } else {
            Pins::load(&dir)
        };
        let pin_error = if private {
            None
        } else {
            pins.migrate_trees(&dir, &mut tree, &mut forest).err()
        };
        let organization = Organization::open(&dir, &mut tree.browser, &forest)?;
        let sessions = tree.browser.named_sessions()?;
        let bookmarks = tree.browser.bookmarks()?;
        let migration_notice = helper.import_webkit(&dir);
        let mut site_icons = SiteIcons::load(&dir);
        pins.seed_icons(&mut site_icons);
        let (instance, root_lock, blocker) = match workspace {
            Workspace::Regular {
                instance,
                root_lock,
                ..
            } => (instance, Some(root_lock), blocker),
            Workspace::Private(filter) => (None, None, filter),
        };
        let (page, capture, streams) = recovery::Connection::new(helper, blocker)?;
        let host = cx.weak_entity();
        Ok(cx.new(move |cx: &mut Context<Shell>| {
            cx.observe_window_bounds(window, Shell::fullscreen_bounds)
                .detach();
            cx.observe_window_activation(window, |app, window, cx| {
                app.window_activated(window, cx);
            })
            .detach();
            if let Some(wakes) = wakes {
                cx.spawn_in(window, async move |this, cx| {
                    while wakes.recv().await.is_ok() {
                        if this
                            .update_in(cx, |app, _, cx| {
                                if let Err(error) = app.pump_sync(cx) {
                                    app.sync_message = Some(error.to_string());
                                }
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Shell::watch_live_pages(cx);
            cx.on_release(|app, _| app.drop_background()).detach();
            cx.observe_self(Shell::save_page_text).detach();
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            let waiting = chrome::waiting::WaitingWindow::load(&dir);
            let mut app = Shell {
                main_window: window.window_handle(),
                host,
                profile_lock: instance.map(|(listener, guard)| {
                    (
                        listener.serve(window, cx, Shell::open_urls, Shell::answer),
                        guard,
                    )
                }),
                fullscreen: Default::default(),
                focus,
                keyboard: keyboard::Keyboard::default(),
                search_engine,
                agent_writes: canopy::agent::Switch::load(&dir),
                text_reads: Default::default(),
                remember_pages,
                clearing: Default::default(),
                theme,
                themes: chrome::Themes::load(&dir),
                blocking,
                provider,
                forms: forms::Forms::load(&dir),
                suggestions: None,
                permissions: chrome::permissions::Permissions::load(&dir),
                panes: if private {
                    panes::Panes::default()
                } else {
                    panes::Panes::load(&dir)
                },
                organization,
                pins,
                shortcuts: launcher::Preferences::load(&dir),
                site_icons,
                native: Default::default(),
                pin_scroll: gpui::ScrollHandle::new(),
                pin_preview: None,
                pin_timer: None,
                sidebar_width: panes::SidebarWidth::load(&dir),
                dir: (!private).then_some(dir),
                appearance: window.appearance(),
                replication,
                imports: imports::Imports::new(store),
                logins: logins::LoginsUi::new(),
                login_panel: None,
                sync_status: canopy::sync::Status::default(),
                sync_message: None,
                tree,
                capture,
                page,
                forest,
                bookmarks,
                column: Column::default(),
                collapsed: false,
                sidebar_scroll: gpui::ScrollHandle::new(),
                pending_page: None,
                result_scroll: gpui::ScrollHandle::new(),
                mode: Mode::Read,
                surfaces: surfaces::Surfaces::default(),
                popup_frame: None,
                widget: None,
                ended_widget: 0,
                dialogs: Default::default(),
                prints: Default::default(),
                shares: Default::default(),
                passkey: None,
                auth: None,
                prompt_keys: Default::default(),
                closing: Vec::new(),
                popup: None,
                inspector: None,
                inspector_keys: Default::default(),
                main_page_bounds: Bounds::default(),
                tools: chrome::reading::Tools::default(),
                menu: None,
                mute: canopy::browser::MutePolicy::default(),
                live_pages: Vec::new(),
                background: background::Background::new(),
                waiting,
                download_progress: Default::default(),
                next_request: 0,
                loading: None,
                document: None,
                error: None,
                history_delete_held: false,
                dialog_keys: Default::default(),
                pointer: None,
                web_drag: None,
                map: None,
                shutting_down: false,
                _root_lock: root_lock,
            };
            let size = app.page_bounds(window).size;
            app.page.send(format!(
                "resize {} {} 60 {}",
                f32::from(size.width) as u32,
                f32::from(size.height) as u32,
                window.scale_factor()
            ));
            app.apply_theme(cx);
            let ui = match &app.provider {
                canopy::logins::provider::ConfiguredProvider::Helper(name) => {
                    logins::LoginsUi::with_helper(name, cx)
                        .unwrap_or_else(|_| logins::LoginsUi::new())
                }
                _ => logins::LoginsUi::new(),
            };
            app.apply_provider(ui);
            app.watch_helper(streams, window, cx);
            if !private {
                app.start_blocking(cx);
            }
            cx.observe_window_appearance(window, |app, window, cx| {
                app.appearance = window.appearance();
                if app.theme == canopy::browser::ThemeMode::System {
                    app.apply_theme(cx);
                }
            })
            .detach();
            app.replication.foreground(true);
            app.prune_pairs(cx);
            app.sync_tabs(None, TabUpdate::Sessions(sessions));
            app.rebuild();
            if let Some(message) = migration_notice {
                app.notice(message);
            }
            if let Some(error) = pin_error {
                app.notice(format!("Could not import tree pins. {error}"));
            }
            app
        }))
    }

    fn resume_profile(&mut self, urls: &[Url], cx: &mut Context<Self>) {
        if urls.is_empty() {
            self.navigate(Act::Resume, cx);
        } else if let Err(error) = self.open_urls(urls, cx) {
            self.failure(error.to_string(), cx);
        }
        if !self.has_page() && self.loading.is_none() && self.error.is_none() {
            self.open(Scope::Search(PaletteScope::NewTree), false, cx);
        }
    }
}

enum Mode {
    Read,
    Tab(TreeId),
    Pin(PinKey),
    Rename(SidebarItem, Address),
    RenameSession(TreeId, Address),
    Row {
        id: VisitId,
        origin: VisitId,
    },
    Find(Box<Palette>),
    Reader(Box<Capture>),
    Sync(Box<chrome::account::Form>),
    Settings(Box<chrome::settings::Form>),
    Vault(Box<chrome::vault::Form>),
    Edit {
        source: Scope,
        draft: Draft,
        address: Address,
        error: Option<String>,
    },
}

impl Mode {
    fn launch_scope(&self) -> Option<Scope> {
        match self {
            Self::Find(p) if p.launching() => Some(p.scope),
            _ => None,
        }
    }

    fn pane_launcher(&self) -> Option<&Palette> {
        match self {
            Self::Find(p) if matches!(p.scope, Scope::Pane(_)) => Some(p),
            _ => None,
        }
    }

    fn overlay(&self) -> bool {
        matches!(
            self,
            Self::Find(_)
                | Self::Reader(_)
                | Self::Edit { .. }
                | Self::Sync(_)
                | Self::Settings(_)
                | Self::Vault(_)
        ) && self.pane_launcher().is_none()
    }

    /// Whether something takes the place of the pages. Quick open only covers them.
    fn screen(&self) -> bool {
        self.overlay() && !matches!(self, Self::Find(p) if p.quick())
    }

    fn launching(&self) -> bool {
        matches!(self, Self::Find(p) if p.launching())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Attempt {
    Confirm { proceed: bool },
    Issued,
}

#[derive(Clone, Copy)]
enum PaneRestore {
    Saved,
    AfterCrash { peer: Option<VisitId> },
}

#[derive(Clone, Copy)]
enum PaneTarget {
    Vacant,
    Place(panes::Placement),
}

enum SessionTarget {
    Create,
    Join(TreeId),
}

const FIRST_FORM_REQUEST: u32 = 1 << 30;

struct Load {
    attempt: Attempt,
    id: u32,
    target: Target,
    url: Url,
    bind_favorite: bool,
    notification: Option<u32>,
    placement: Option<PaneTarget>,
    replace_tab: Option<VisitId>,
    join_session: Option<SessionTarget>,
    then_form: Option<EntryId>,
    panes: PaneRestore,
}

impl Load {
    fn new(id: u32, url: Url, target: Target) -> Self {
        let attempt = if matches!(target, Target::Traverse { post: true, .. }) {
            Attempt::Confirm { proceed: false }
        } else {
            Attempt::Issued
        };
        Self {
            id,
            attempt,
            url,
            target,
            bind_favorite: false,
            notification: None,
            then_form: None,
            panes: PaneRestore::Saved,
            placement: None,
            replace_tab: None,
            join_session: None,
        }
    }

    fn confirm(&mut self, id: u32) -> Option<String> {
        if self.id != id || !matches!(self.attempt, Attempt::Confirm { .. }) {
            return None;
        }
        self.attempt = Attempt::Issued;
        self.command()
    }

    fn command(&self) -> Option<String> {
        if self.id >= FIRST_FORM_REQUEST
            || self.attempt != Attempt::Issued
            || !matches!(self.url.scheme(), "http" | "https")
        {
            return None;
        }
        let id = self.id;
        Some(match self.target {
            Target::Native(_) => return None,
            Target::Select { document, .. } => format!("select {id} {document}"),
            Target::Traverse {
                document,
                entry,
                post,
                ..
            } => {
                format!("traverse {id} {document} {} {}", entry.0, u8::from(post))
            }
            Target::Reload {
                document,
                scroll,
                bypass_cache,
            } => {
                let command = if bypass_cache {
                    "hard-reload"
                } else {
                    "reload"
                };
                format!("{command} {id} {document} {scroll} {}", self.url)
            }
            Target::Load { scroll } => format!("open {id} {scroll} {}", self.url),
            Target::Fragment => format!("load {id} {}", self.url),
        })
    }
}

struct Failure {
    message: String,
    address: Option<Url>,
}

struct Shell {
    fullscreen: panes::fullscreen::FullscreenState,
    main_window: gpui::AnyWindowHandle,
    focus: FocusHandle,
    keyboard: keyboard::Keyboard,
    dir: Option<PathBuf>,
    provider: canopy::logins::provider::ConfiguredProvider,
    blocking: blocking::Blocking,
    theme: canopy::browser::ThemeMode,
    themes: chrome::Themes,
    appearance: gpui::WindowAppearance,
    search_engine: SearchEngineStore,
    agent_writes: canopy::agent::Switch,
    text_reads: session::TextReads,
    remember_pages: bool,
    clearing: chrome::settings::data::Status,
    tree: Tree,
    replication: replication::Session,
    imports: imports::Imports,
    logins: logins::LoginsUi,
    login_panel: Option<chrome::passwords::Panel>,
    forms: forms::Forms,
    suggestions: Option<chrome::suggestions::Menu>,
    permissions: chrome::permissions::Permissions,
    sync_status: canopy::sync::Status,
    sync_message: Option<String>,
    forest: ForestProjection,
    organization: Organization,
    pins: Pins,
    pin_preview: Option<chrome::PinPreview>,
    pin_timer: Option<gpui::Task<()>>,
    pin_scroll: gpui::ScrollHandle,
    bookmarks: Vec<Bookmark>,
    column: Column,
    mode: Mode,
    collapsed: bool,
    sidebar_width: panes::SidebarWidth,
    shortcuts: launcher::Preferences,
    site_icons: SiteIcons,
    native: chrome::native::Native,
    sidebar_scroll: gpui::ScrollHandle,
    pending_page: Option<(VisitId, gpui::Task<()>)>,
    result_scroll: gpui::ScrollHandle,
    capture: capture::Capture,
    page: recovery::Connection,
    surfaces: surfaces::Surfaces,
    popup_frame: Option<Update>,
    widget: Option<Update>,
    ended_widget: u32,
    dialogs: std::collections::HashMap<u32, chrome::dialogs::Dialog>,
    prints: platform::printing::Prints,
    shares: platform::screen_share::Shares,
    passkey: Option<platform::passkeys::Request>,
    auth: Option<chrome::auth::SignIn>,
    prompt_keys: std::collections::HashSet<String>,
    closing: Vec<closing::Closing>,
    popup: Option<chrome::popup::Popup>,
    inspector: Option<chrome::devtools::Inspector>,
    inspector_keys: std::collections::HashSet<String>,
    main_page_bounds: Bounds<Pixels>,
    tools: chrome::reading::Tools,
    menu: Option<chrome::menu::Menu>,
    mute: canopy::browser::MutePolicy,
    live_pages: Vec<LivePage>,
    background: background::Background,
    waiting: chrome::waiting::WaitingWindow,
    download_progress: chrome::downloads::Popover,
    next_request: u32,
    loading: Option<Load>,
    document: Option<u32>,
    error: Option<Failure>,
    history_delete_held: bool,
    dialog_keys: std::collections::HashSet<String>,
    pointer: Option<Point<Pixels>>,
    web_drag: Option<panes::WebDrag>,
    panes: panes::Panes,
    map: Option<map::Map>,
    shutting_down: bool,
    host: gpui::WeakEntity<profiles::Host>,
    profile_lock: Option<(gpui::Task<()>, platform::InstanceGuard)>,
    // Last so the database, sync worker, CEF helper and profile lock drop first.
    _root_lock: Option<std::rc::Rc<platform::RootInstance>>,
}

impl Shell {
    fn open_urls(&mut self, urls: &[Url], cx: &mut Context<Self>) -> Result<()> {
        let Some((last, background)) = urls.split_last() else {
            return Ok(());
        };
        self.exit_fullscreen(true, cx);
        let defer = matches!(
            self.mode,
            Mode::Sync(_) | Mode::Settings(_) | Mode::Vault(_)
        );
        self.tree
            .browser
            .add_roots(if defer { urls } else { background })?;
        self.refresh()?;
        if defer {
            cx.notify();
        } else {
            self.navigate(
                Act::Go(last.clone(), canopy::browser::NavigationTarget::Root),
                cx,
            );
        }
        Ok(())
    }

    fn current(&self) -> Option<&Visit> {
        self.forest.visit(self.forest.current()?)
    }

    fn focused_page(&self) -> Option<&Visit> {
        let visit = self.focused_reference().or_else(|| self.forest.current())?;
        self.forest.visit(visit)
    }

    fn active(&self) -> Option<&TreeSummary> {
        self.forest
            .tree(self.forest.tree_of(self.forest.current()?)?)
            .filter(|t| t.place.is_tab())
    }

    fn rebuild_column(&mut self) {
        self.column = self
            .active()
            .map(|t| self.organization.column(t.id))
            .unwrap_or_default();
    }

    fn sync_tabs(&mut self, previous_tree: Option<TreeId>, update: TabUpdate) {
        let mut changed = self.organization.reconcile(&self.forest);
        let arrival = match update {
            TabUpdate::Sessions(sessions) => {
                changed |= self.organization.layout.apply_sessions(sessions);
                None
            }
            TabUpdate::Arrival { previous, id } => Some((previous, id)),
            TabUpdate::Refresh => None,
        };
        if let Mode::Find(p) = &mut self.mode
            && match p.scope {
                Scope::InSession(id) => self.organization.layout.group(id).is_none(),
                Scope::Branch(id) => !self.forest.tree(id).is_some_and(|t| t.place.is_tab()),
                _ => false,
            }
        {
            p.switch_destination(Scope::Search(PaletteScope::NewTree));
        }

        if let Some((previous, id)) = arrival
            && let Some(tree) = self.forest.tree_of(id)
        {
            changed |= self.organization.arrive(tree, previous, id);
            if self.forest.visit(id).is_some_and(|v| v.branch_start) && previous.is_none() {
                self.organization.reveal(tree);
                changed = true;
            }
            if tree.root() == id
                && let Some(target) = self.loading.as_mut().and_then(|l| l.join_session.take())
            {
                let mut layout = self.organization.layout.clone();
                match target {
                    SessionTarget::Create => layout.create(&[tree], layout.new_title()),
                    SessionTarget::Join(member) => {
                        layout.move_to(tree, Some(member));
                        layout.reveal(tree);
                    }
                }
                match self.update_sessions(&layout) {
                    Ok(()) => self.organization.layout = layout,
                    Err(error) => self.notice(format!("Could not add tree to session. {error}")),
                }
                changed = true;
            }
        }
        if let Some(tree) = self.active().map(|t| t.id)
            && previous_tree.is_some()
            && previous_tree != Some(tree)
            && self
                .organization
                .layout
                .group(tree)
                .is_some_and(|g| g.folded)
        {
            self.organization.layout.reveal(tree);
            changed = true;
        }
        for id in [
            self.forest.current(),
            self.other_visit(),
            self.reference_visit(),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(tree) = self.forest.tree_of(id)
                && self.forest.tree(tree).is_some_and(|t| t.place.is_tab())
                && !self.organization.closed.contains(&id)
                && self.forest.is_drawn(id)
            {
                changed |= self.organization.arrive(tree, None, id);
            }
        }
        if changed {
            self.save_sidebar();
        }
    }

    fn rebuild(&mut self) {
        self.rebuild_column();
        let Some(active) = self.active().map(|t| t.id) else {
            return;
        };
        let focus = self.focused_page().map(|page| page.id);
        if !self.organization.folded(active)
            && let Some(i) = self.column.rows.iter().position(|&id| Some(id) == focus)
        {
            self.scroll_to_page(active, i);
        } else {
            self.scroll_to_tree(active);
        }
    }

    fn refresh(&mut self) -> Result<()> {
        self.replication.poke();
        self.refresh_from_store(TabUpdate::Refresh)
    }

    fn reconcile_idle(&mut self, grace: std::time::Duration) -> bool {
        use tree::Idle;
        let now = std::time::Instant::now();
        let mut check_memory = false;
        for i in 0..self.live_pages.len() {
            let page = &self.live_pages[i];
            let doc = page.document;
            let silent = !page.playing || self.unseen(doc).is_some();
            let hidden = !self.viewing(doc) && silent && !self.in_use(doc);
            check_memory |= hidden;
            let idle = hidden && !self.notifications_enabled(page);
            let state = &mut self.live_pages[i].idle;
            match (&*state, idle) {
                (Idle::AfterAudio(stop), _) if now.duration_since(*stop).as_secs() < 30 => {}
                (Idle::AfterAudio(_) | Idle::Active, true) => *state = Idle::Since(now),
                (Idle::Since(start), true) if now.duration_since(*start) >= grace => {
                    self.next_request += 1;
                    self.page
                        .send(format!("freeze {doc} {}", self.next_request));
                    *state = Idle::FreezeRequested(self.next_request);
                }
                (Idle::FreezeRequested(_), false) => {
                    self.page.send(format!("thaw {doc}"));
                    *state = Idle::Active;
                }
                (Idle::Since(_) | Idle::AfterAudio(_), false) => *state = Idle::Active,
                _ => {}
            }
        }
        check_memory
    }

    fn watch_live_pages(cx: &mut Context<Self>) {
        use std::time::Duration;
        let grace = Duration::from_secs(
            std::env::var("CANOPY_FREEZE_AFTER_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(120),
        );
        cx.spawn(async move |this, cx| {
            loop {
                async_io::Timer::after(std::time::Duration::from_secs(2)).await;
                let updated = this.update(cx, |s, cx| {
                    if s.reconcile_idle(grace) | s.wants_memory() {
                        s.sample_memory(cx);
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn refresh_tab(&mut self, previous: Option<VisitId>, id: VisitId) -> Result<()> {
        self.replication.poke();
        self.refresh_from_store(TabUpdate::Arrival { previous, id })
    }

    fn refresh_from_store(&mut self, update: TabUpdate) -> Result<()> {
        let previous_tree = self.active().map(|t| t.id);
        self.forest = self.tree.forest()?;
        self.refresh_native();
        let closed = self.organization.closed.len();
        self.organization.closed.retain(|id| {
            self.forest
                .visit(*id)
                .is_some_and(|visit| visit.seat.is_none())
        });
        if self.organization.closed.len() != closed {
            self.save_sidebar();
        }
        self.sync_tabs(previous_tree, update);
        if let Mode::Sync(form) = &mut self.mode {
            form.update_tab_count(self.forest.tabs().len());
        }
        self.mute.clear_matching(|visit| {
            self.forest
                .tree_of(visit)
                .and_then(|id| self.forest.tree(id))
                .is_none_or(|t| !t.place.is_tab())
        });
        self.live_pages.retain_mut(|p| {
            let open =
                p.is_open(&self.forest) && !self.organization.closed.contains(&p.committed.visit);
            if open && p.history.restrict_to_tree(&self.forest, p.committed.visit) {
                self.page.send(format!("prune {}", p.document));
            }
            if !open {
                self.text_reads.cancel(Some(p.document));
                self.capture.end_document(p.document);
                self.permissions.end_document(p.document);
                self.shares.end(|job| job.owner.document == p.document);
                self.page.send(format!("discard {}", p.document));
                self.tree.audible.remove(&p.committed.visit);
                if self.document == Some(p.document) {
                    self.document = None;
                }
            }
            open
        });
        if let Some(Load {
            target: Target::Traverse {
                document, entry, ..
            },
            ..
        }) = &self.loading
            && !self
                .live_pages
                .iter()
                .any(|page| page.document == *document && page.history.entry(*entry).is_some())
        {
            self.cancel();
        }
        self.prune_background();
        self.rebuild();
        self.update_results()
    }

    fn update_results(&mut self) -> Result<()> {
        let peer = self.other_visit();
        let reference = self.reference_visit();
        let palette = match &mut self.mode {
            Mode::Find(p) => Some(p),
            _ => self.panes.inactive_launcher.as_mut(),
        };
        if let Some(p) = palette {
            p.refresh(
                &self.tree.browser,
                &self.forest,
                &self.bookmarks,
                self.search_engine.get(),
                &self.organization,
                &self.shortcuts,
            )?;
            match p.scope {
                Scope::Third(parent) => p.restrict_to_free_pages(&self.forest, parent, peer),
                Scope::Pane(parent) => p.restrict_to_free_pages(&self.forest, parent, reference),
                _ => {}
            }
            if let Some(scroll) = p.bookmark_scroll() {
                scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
            } else if p.scope == Scope::History || (p.quick() && p.index > 0) {
                self.result_scroll.scroll_to_item(p.index);
            } else {
                self.result_scroll.scroll_to_top_of_item(0);
            }
        }
        Ok(())
    }

    fn refresh_bookmarks(&mut self) -> Result<()> {
        let bookmarks = self.tree.browser.bookmarks()?;
        if self.bookmarks != bookmarks {
            self.bookmarks = bookmarks;
            if let Some(dir) = &self.dir {
                self.shortcuts.retain(dir, &self.bookmarks);
            }
        }
        Ok(())
    }

    fn apply_refresh(&mut self, cx: &mut Context<Self>) -> Result<()> {
        self.refresh_bookmarks()?;
        self.refresh()?;
        self.prune_pairs(cx);
        Ok(())
    }

    fn update_sessions(&mut self, next: &canopy::layout::Layout) -> Result<()> {
        if self
            .organization
            .layout
            .update_sessions(&mut self.tree.browser, next)?
        {
            self.replication.poke();
        }
        Ok(())
    }

    fn save_sidebar(&mut self) {
        self.clear_organization_notice();
        if let Some(dir) = &self.dir
            && let Err(e) = self.organization.save(dir)
        {
            self.notice(format!("Could not save sidebar changes. {e}"));
        }
    }

    fn apply(&mut self, action: Change, cx: &mut Context<Self>) -> Result<()> {
        let closed = self.organization.closed.len();
        let landing = self.tree.change_with_panes(
            &self.forest,
            action,
            &mut self.panes,
            &mut self.organization,
        )?;
        let restored = self.organization.closed.len() < closed;
        if self.organization.closed.len() != closed {
            self.save_sidebar();
            if self.reference_visit().is_some_and(|id| {
                self.organization.closed.contains(&id) || landing == Landing::Restore(id)
            }) {
                self.close_float(cx);
            }
        }
        self.apply_refresh(cx)?;
        self.land(landing, cx);
        if restored && landing == Landing::Unchanged {
            self.restore_panes_after_load(cx);
        }
        Ok(())
    }

    fn disclose_history(&mut self, id: TreeId, expand: bool, cx: &mut Context<Self>) {
        if let Mode::Find(p) = &mut self.mode {
            p.disclose(&self.forest, id, expand);
            self.result_scroll.scroll_to_item(p.index);
            cx.notify();
        }
    }

    fn history_action(&mut self, action: HistoryAction, cx: &mut Context<Self>) {
        let Mode::Find(p) = &mut self.mode else {
            return;
        };
        if p.scope != Scope::History {
            return;
        }
        cx.notify();
        let Ok(landing) = p.history_action(&mut self.tree, action) else {
            p.history_error = Some(match action {
                HistoryAction::Delete(HistoryTarget::Tree(_)) => "Could not delete tree.",
                HistoryAction::Delete(HistoryTarget::Page(..)) => "Could not delete page.",
                HistoryAction::Delete(HistoryTarget::Branch(..)) => "Could not delete branch.",
                HistoryAction::Undo(_) => "Could not undo deletion.",
            });
            return;
        };
        p.history_error = None;
        if self.apply_refresh(cx).is_err()
            && let Mode::Find(p) = &mut self.mode
        {
            p.history_error = Some("Could not refresh history.");
        }
        let history = std::mem::replace(&mut self.mode, Mode::Read);
        self.land(landing, cx);
        self.mode = history;
    }

    fn land(&mut self, landing: Landing, cx: &mut Context<Self>) {
        if self.loading.is_some() && !self.tree.pending() {
            self.cancel();
        }
        match landing {
            Landing::Unchanged => {}
            Landing::Restore(page) => self.navigate(Act::Select(page), cx),
            Landing::Start => {
                self.exit_fullscreen(true, cx);
                self.cancel();
                self.reset_logins();
                self.set_document(None, cx);
                self.error = None;
                self.end_reading();
                self.page.send("blank".into());
                self.open(Scope::Search(PaletteScope::NewTree), false, cx);
            }
        }
    }

    fn location(&self) -> &str {
        if let Some(error) = &self.error {
            return error.address.as_ref().map_or("", Url::as_str);
        }
        self.loading
            .as_ref()
            .filter(|load| load.attempt == Attempt::Issued)
            .map(|load| load.url.as_str())
            .or_else(|| {
                self.tree
                    .location()
                    .filter(|u| tab_kind(u) == TabKind::Web)
                    .map(Url::as_str)
            })
            .unwrap_or("")
    }

    fn failure(&mut self, message: String, cx: &mut Context<Self>) {
        self.exit_fullscreen(true, cx);
        self.cancel_permission();
        self.end_reading();
        self.tree.failed();
        self.reset_logins();
        if let Some(load) = &self.loading {
            self.page.send(format!("stop {}", load.id));
            self.document = None;
        } else {
            self.set_document(None, cx);
        }
        self.sync_peer();
        self.error = Some(Failure {
            address: self.loading.take().map(|load| load.url),
            message,
        });
    }

    fn cancel(&mut self) {
        self.cancel_permission();
        let form = self.pending_form();
        if let Some(load) = self.loading.take() {
            if load.attempt == Attempt::Issued {
                self.page.send(format!("stop {}", load.id));
                if matches!(load.target, Target::Load { .. }) {
                    self.configure_logins();
                }
            }
            self.tree.failed();
            if let Some(visit) = form {
                self.dismiss_form(visit);
            }
        }
    }

    fn select_page(&mut self, id: VisitId, detached: bool, cx: &mut Context<Self>) {
        if let Mode::Find(p) = &self.mode {
            let action = if p.scope == Scope::NewSession {
                let Some(visit) = self.forest.visit(id) else {
                    return;
                };
                if tab_kind(&visit.url) == TabKind::Web {
                    Act::Go(visit.url.clone(), p.scope.target())
                } else {
                    Act::Select(id)
                }
            } else {
                Act::Select(id)
            };
            return self.choose_in(p.scope, action, cx);
        }
        if !self.map_in(detached)
            && let Some(parent) = self.vacant_pane()
        {
            return self.choose_in(Scope::Pane(parent), Act::Select(id), cx);
        }
        let origin = if self.map_in(detached) {
            let map = self.map.as_ref().unwrap();
            if map.adding {
                let Some(parent) = map.origin else { return };
                return self.choose_in(Scope::Third(parent), Act::Select(id), cx);
            }
            let origin = map.origin;
            self.map = None;
            if self.reference_visit() == Some(id) {
                return self.show_reference(cx);
            }
            origin
        } else if let Mode::Row { origin, .. } = self.mode {
            Some(origin)
        } else if self.third_visible() {
            self.focused_reference()
        } else {
            None
        };
        if let Some(visit) = origin
            && self.reference_visit() == Some(visit)
        {
            return self.choose_in(Scope::Reference(visit), Act::Select(id), cx);
        }
        self.navigate(Act::Select(id), cx);
    }

    fn choose_in(&mut self, scope: Scope, act: Act, cx: &mut Context<Self>) {
        if let Scope::Pane(parent) | Scope::Third(parent) | Scope::Reference(parent) = scope {
            let eligible = match &act {
                Act::Go(_, canopy::browser::NavigationTarget::ChildOf(id)) => *id == parent,
                Act::Select(id) => {
                    self.forest.tree_of(*id) == self.forest.tree_of(parent)
                        && self.pane_label(*id).is_none()
                }
                _ => false,
            };
            if eligible {
                self.map = None;
                self.mode = Mode::Read;
                match scope {
                    Scope::Pane(_) if self.vacant_pane() == Some(parent) => {
                        self.panes.inactive_launcher = None;
                        return self.navigate_to(act, Some(PaneTarget::Vacant), None, cx);
                    }
                    Scope::Third(_)
                        if self.can_add_third() && self.forest.current() == Some(parent) =>
                    {
                        return self.add_pane(act, cx);
                    }
                    Scope::Reference(_) if self.reference_visit() == Some(parent) => {
                        self.focus_float(cx);
                        if self.focused_reference().is_some() {
                            return self.reference_navigation(act, cx);
                        }
                    }
                    _ => {}
                }
                return self.notice("This pane is no longer available.".into());
            }
            if matches!(scope, Scope::Pane(_) | Scope::Third(_)) {
                return self.notice("Choose a page in this tree that isn’t already open.".into());
            }
        }
        let session = match (&act, scope) {
            (Act::Go(_, canopy::browser::NavigationTarget::Root), Scope::InSession(member)) => {
                Some(SessionTarget::Join(member))
            }
            (Act::Go(_, canopy::browser::NavigationTarget::Root), Scope::NewSession) => {
                Some(SessionTarget::Create)
            }
            _ => None,
        };
        self.navigate_to(act, None, session, cx);
    }

    fn navigate(&mut self, act: Act, cx: &mut Context<Self>) {
        self.navigate_to(act, None, None, cx);
    }

    fn navigate_to(
        &mut self,
        act: Act,
        placement: Option<PaneTarget>,
        session: Option<SessionTarget>,
        cx: &mut Context<Self>,
    ) {
        self.hide_pin_preview();
        self.flush_notes();
        self.exit_fullscreen(true, cx);
        if self.map_in(self.detached_focused()) {
            self.map = None;
        }
        self.panes.menu = None;
        self.cancel_web_drag();
        if let Act::Select(visit) = &act
            && self.raise_reference(*visit, cx)
        {
            return;
        }
        self.leave_reference(&act);
        if let Act::Select(visit) = &act
            && self.panes.other.doc.is_some()
            && self.doc_for(*visit) == self.panes.other.doc
        {
            return self.focus_peer(cx);
        }
        self.cancel();
        self.login_panel = None;
        self.mode = Mode::Read;
        let replace_tab = self.forest.current().filter(|_| {
            placement.is_none()
                && act.replaces_tab()
                && self.vacant_pane().is_none()
                && self.tree.view.native().is_none()
        });
        match self.tree.view.request(
            &mut self.tree.browser,
            &self.tree.audible,
            &self.organization,
            act,
            &self.live_pages,
        ) {
            Ok(Some((
                _,
                Target::Traverse {
                    document,
                    entry,
                    post: true,
                    ..
                },
            ))) if self.document != Some(document)
                && let Some(page) = self.live_pages.iter().find(|p| p.document == document) =>
            {
                let visit = page.committed.visit;
                self.tree.failed();
                self.navigate(Act::Select(visit), cx);
                if let Some(load) = self.loading.as_mut()
                    && matches!(load.target, Target::Select { document: owner, .. } if owner == document)
                {
                    load.then_form = Some(entry);
                }
            }
            Ok(Some((url, target))) => {
                self.end_reading();
                self.reset_logins();
                let target = match target {
                    Target::Traverse { document, .. }
                        if Some(document) == self.reference_doc()
                            && self.document != Some(document) =>
                    {
                        match self.tree.missing_document() {
                            Ok(target) => target,
                            Err(error) => return self.failure(error.to_string(), cx),
                        }
                    }
                    Target::Reload {
                        document, scroll, ..
                    } if self.document != Some(document) => Target::Load { scroll },
                    Target::Fragment if self.document.is_none_or(|doc| self.keep_live(doc)) => {
                        Target::Load { scroll: 0 }
                    }
                    other => other,
                };
                if let Target::Select { document, .. } = target
                    && Some(document) == self.panes.other.doc
                {
                    self.tree.failed();
                    return self.focus_peer(cx);
                }
                self.loading = Some(
                    self.take_peer_restore()
                        .or_else(|| self.take_background_load())
                        .unwrap_or_else(|| self.start_load(url, target)),
                );
                if let Some(load) = &mut self.loading {
                    load.replace_tab = replace_tab;
                    load.placement = placement;
                    load.join_session = session;
                }
                self.error = None;
                if let Target::Native(id) = target {
                    if let Err(e) = self.show_native(id, replace_tab, placement, cx) {
                        self.loading = None;
                        self.failure(e.to_string(), cx);
                    }
                } else {
                    self.ensure_helper(cx);
                }
            }
            Ok(None) => {}
            Err(error) => self.failure(error.to_string(), cx),
        }
        cx.notify();
    }

    fn show_native(
        &mut self,
        id: VisitId,
        replace_tab: Option<VisitId>,
        placement: Option<PaneTarget>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let previous = self.tree.current().map(|d| d.visit);
        self.tree
            .view
            .select_native(&mut self.tree.browser, id, Visibility::Selected)?;
        self.blur_keyboard();
        self.cancel_permission();
        self.document = None;
        self.refresh_tab(replace_tab, id)?;
        self.loading = None;
        self.transfer_reference(previous);
        let peer = self.commit_pane(previous, placement);
        self.panes.viewports.clear();
        self.page
            .send(format!("native {}", peer.unwrap_or_default()));
        self.bind_peer(peer);
        self.restore_panes_after_load(cx);
        Ok(())
    }

    fn next_load_id(&mut self) -> u32 {
        self.next_request = self.next_request % (FIRST_FORM_REQUEST - 1) + 1;
        self.next_request
    }

    fn start_load(&mut self, url: Url, target: Target) -> Load {
        let load = Load::new(self.next_load_id(), url, target);
        if self.imports.ready
            && let Some(command) = load.command()
        {
            self.page.send(command);
        }
        load
    }

    fn form_question(&self) -> Option<(u32, bool)> {
        let load = self.loading.as_ref()?;
        match load.attempt {
            Attempt::Confirm { proceed } => Some((load.id, proceed)),
            Attempt::Issued => None,
        }
    }

    fn answer_form(&mut self, id: u32, proceed: bool) {
        if proceed {
            if let Some(command) = self.loading.as_mut().and_then(|load| load.confirm(id)) {
                self.page.send(command);
            }
        } else if self
            .form_question()
            .is_some_and(|(current, _)| current == id)
        {
            self.cancel();
        }
    }

    fn reopen(&mut self, document: u32, cx: &mut Context<Self>) -> Result<()> {
        self.end_document(document, cx);
        self.page.send(format!("discard {document}"));
        self.retry(self.tree.missing_document()?)
    }

    fn retry(&mut self, target: Target) -> Result<()> {
        let load = self.loading.take().context("No pending page to reopen.")?;
        let mut retry = self.start_load(load.url, target);
        retry.bind_favorite = load.bind_favorite;
        retry.placement = load.placement;
        retry.replace_tab = load.replace_tab;
        retry.join_session = load.join_session;
        self.loading = Some(retry);
        Ok(())
    }

    fn show(&mut self, document: u32, previous: Option<VisitId>, cx: &mut Context<Self>) {
        if self
            .fullscreen_document()
            .is_some_and(|doc| doc != document)
        {
            self.exit_fullscreen(true, cx);
        }
        self.reset_logins();
        self.end_reading();
        self.cancel_permission();
        self.transfer_reference(previous);
        let peer = self.commit_pane(previous, self.loading.as_ref().and_then(|l| l.placement));
        if self.document != Some(document) {
            self.panes.viewports.clear();
        }
        self.bind_peer(peer);
        self.set_document(Some(document), cx);
        if let Some(load) = self.loading.take() {
            self.page
                .send(format!("show {document} {}", peer.unwrap_or_default()));
            if let Some(edit) = load.favorite_binding(&self.forest) {
                self.edit_pin(edit, cx);
            }
            if let Some(id) = load.notification {
                self.activate_notification(document, id);
            }
        }
        self.apply_scale(document);
        self.error = None;
    }

    fn record_scroll(&mut self, document: u32, y: i64, cx: &mut Context<Self>) {
        if self
            .web_drag
            .as_ref()
            .is_some_and(|d| d.files_for(document))
        {
            self.cancel_web_drag();
        }
        if (self.document == Some(document) && self.tree.record_scroll(y))
            || (self.panes.other.doc == Some(document) && self.panes.other.view.record_scroll(y))
            || (self.document != Some(document)
                && self
                    .panes
                    .reference
                    .as_mut()
                    .is_some_and(|r| r.page.doc == Some(document) && r.page.view.record_scroll(y)))
        {
            cx.spawn(async move |this, cx| {
                async_io::Timer::after(std::time::Duration::from_millis(250)).await;
                let _ = this.update(cx, |shell, _| {
                    shell.tree.flush_scroll();
                    shell.panes.other.view.flush_scroll(&mut shell.tree.browser);
                    if let Some(r) = &mut shell.panes.reference {
                        r.page.view.flush_scroll(&mut shell.tree.browser);
                    }
                });
            })
            .detach();
        }
    }

    fn observe(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        if let Event::Fullscreen {
            document,
            fullscreen,
        } = event
        {
            self.fullscreen_changed(document, fullscreen, window, cx);
            return Ok(());
        }
        match event {
            Event::Print {
                document,
                id,
                selection,
            } => {
                self.print_started(document, id, selection, cx);
                return Ok(());
            }
            Event::PrintFile { document, id } => {
                self.print_ready(document, id);
                return Ok(());
            }
            Event::PrintEnd {
                document,
                id,
                failed,
            } => {
                self.print_ended(document, id, failed);
                return Ok(());
            }
            Event::Passkey {
                document,
                id,
                origin,
                operation,
                options,
            } => {
                self.request_passkey(document, id, &origin, operation, &options, cx);
                return Ok(());
            }
            Event::PasskeyApproved { document, id } => {
                self.passkey_approved(document, id, cx);
                return Ok(());
            }
            Event::PasskeyEnd { document, id } => {
                self.passkey
                    .take_if(|r| r.job.owner.document == document && r.job.id == id);
                cx.notify();
                return Ok(());
            }
            Event::Share {
                document,
                origin,
                id,
                limits,
            } => {
                self.share_requested(document, &origin, id, limits, cx);
                return Ok(());
            }
            Event::ShareEnd {
                document,
                id,
                failed,
            } => {
                self.share_ended(document, id, failed);
                return Ok(());
            }
            _ => {}
        }
        if let Event::Commit {
            previous: document, ..
        }
        | Event::Browsing { document }
        | Event::Released { document }
        | Event::Closed { document }
        | Event::DesktopEnd { document }
        | Event::Crashed { document, .. } = event
        {
            if self
                .web_drag
                .as_ref()
                .is_some_and(|d| d.document == document)
            {
                self.cancel_web_drag();
            }
            if self
                .passkey
                .as_ref()
                .is_some_and(|r| r.job.owner.document == document)
            {
                self.cancel_passkey();
            }
            self.print_document_closed(document);
            self.text_reads.cancel(Some(document));
        }
        if let Event::Failed { request, .. }
        | Event::PreloadAuth { request }
        | Event::Crashed { request, .. } = event
            && request >= FIRST_FORM_REQUEST
            && self.form_failed(request)
        {
            self.notice("The form did not open a page.".into());
            return Ok(());
        }
        if let Event::Crashed { document, request } = event {
            self.crashed(document, request, cx);
            return Ok(());
        }
        if let Event::Browsing { document } = event
            && let Some(page) = self.live_pages.iter_mut().find(|p| p.document == document)
        {
            page.history.confirmed_get = false;
        }
        if self.observe_background(&event, cx)? || self.observe_reference(&event, cx) {
            return Ok(());
        }
        match self.observe_peer(&event, cx) {
            Ok(true) => return Ok(()),
            Err(error) => {
                self.peer_failure(error.to_string());
                return Ok(());
            }
            Ok(false) => {}
        }
        let previous = self.forest.current();
        let mut shown = None;
        let panes = self
            .loading
            .as_ref()
            .map_or(PaneRestore::Saved, |l| l.panes);
        if self.form_question().is_some()
            && matches!(event,
                Event::Commit { request: 0, previous, .. } | Event::Browsing { document: previous }
                    if Some(previous) == self.document
            )
        {
            self.cancel();
        }
        let expected = self.loading.as_ref().map_or(0, |load| load.id);
        let target = self.loading.as_ref().map(|load| load.target);
        let mut arrival = None;
        let mut then_form = None;
        match event {
            Event::Loaded { document } => {
                if let Some(page) = self.live_pages.iter_mut().find(|p| p.document == document) {
                    page.text.loaded(std::time::Instant::now());
                }
                return Ok(());
            }
            Event::PageText {
                document,
                request,
                capture,
            } => {
                self.receive_page_text(document, request, capture);
                return Ok(());
            }
            Event::Cleared { request, success } => {
                self.cleared(request, success);
                return Ok(());
            }
            Event::Cookies { request, success } => {
                self.imports.acknowledge(request, success);
                return Ok(());
            }
            Event::Favicon { document, icon } => {
                self.receive_icon(document, icon, cx);
                return Ok(());
            }
            Event::CaptureEnd { id, kind, failed } => {
                if self.capture.ended(id, kind) && failed {
                    self.notice(format!(
                        "Could not read the {}. Check the device and its permissions.",
                        kind.as_str()
                    ));
                }
                return Ok(());
            }
            Event::Awake { document, token } => {
                if let Some(page) = self.live_pages.iter_mut().find(|p| p.document == document) {
                    page.idle.awake(token);
                }
                return Ok(());
            }
            Event::Released { document } | Event::Closed { document } => {
                let closed = match event {
                    Event::Closed { .. } if !self.shutting_down => self
                        .live_pages
                        .iter()
                        .find(|p| p.document == document)
                        .map(|p| p.committed.visit),
                    _ => None,
                };
                self.end_document(document, cx);
                self.surfaces.release(document, cx);
                if matches!(target, Some(Target::Traverse { document: owner, .. }) if owner == document)
                {
                    self.cancel();
                }
                self.apply_mute();
                if let Some(visit) = closed {
                    if self.document == Some(document) {
                        self.document = None;
                    }
                    self.change(Change::ClosePage(visit), cx);
                }
                return Ok(());
            }
            Event::ChooseFiles {
                document,
                id,
                multiple,
            } => {
                self.choose_files(document, id, multiple, cx);
                return Ok(());
            }
            Event::DesktopEnd { document } => {
                if let Some(uploads) = self.page.run().and_then(|run| run.uploads.as_ref()) {
                    uploads.end_document(document);
                }
                self.capture.end_document(document);
                self.end_document_share(document);
                self.permissions.end_document(document);
                return Ok(());
            }
            Event::PlayerClosed { document } => {
                if let Some(page) = self.live_pages.iter_mut().find(|p| p.document == document) {
                    page.playing = false;
                }
                self.apply_mute();
                return Ok(());
            }
            Event::Audio { document, playing } => {
                if let Some(page) = self.live_pages.iter_mut().find(|p| p.document == document) {
                    if matches!(page.idle, tree::Idle::FreezeRequested(_)) {
                        self.page.send(format!("thaw {document}"));
                    }
                    page.idle = if playing {
                        tree::Idle::Active
                    } else {
                        tree::Idle::AfterAudio(std::time::Instant::now())
                    };
                    page.playing = playing;
                    self.apply_mute();
                }
                return Ok(());
            }
            Event::Cursor { document, hand } => {
                if let Some(popup) = self.popup.as_mut().filter(|p| p.document == document) {
                    popup.hand = hand;
                } else if let Some(page) =
                    self.live_pages.iter_mut().find(|p| p.document == document)
                {
                    page.hand = hand;
                }
                return Ok(());
            }
            Event::Download { id, name, url } => {
                self.download_started(id, name, url);
                return Ok(());
            }
            Event::DownloadUpdate { id, state } => {
                self.download_updated(id, state, cx);
                return Ok(());
            }
            Event::BlockedPost { document, entry }
                if self.document == Some(document)
                    && (self.loading.is_none() || self.form_question().is_some()) =>
            {
                self.navigate(Act::FormReturn(entry), cx);
                return Ok(());
            }
            Event::Failed {
                request,
                code: -400,
                ..
            } if request == expected
                && let Some(Target::Traverse {
                    document,
                    post: true,
                    ..
                }) = target
                && self.document == Some(document)
                && let Target::Load { scroll } = self.tree.missing_document()? =>
            {
                return self.retry(Target::Reload {
                    document,
                    scroll,
                    bypass_cache: false,
                });
            }
            // Chromium aborts a navigation before handing an attachment to the download handler.
            Event::Failed {
                request, code: -3, ..
            } if request == expected && request != 0 => {
                self.tree.failed();
                self.loading = None;
                if !self.has_page() {
                    self.open(Scope::Search(PaletteScope::NewTree), false, cx);
                }
                return Ok(());
            }
            Event::Failed { request, .. }
                if request == expected
                    && let Some(
                        Target::Select { document, .. } | Target::Traverse { document, .. },
                    ) = target =>
            {
                return self.reopen(document, cx);
            }
            Event::Selected {
                request,
                document,
                url,
            } if request == expected
                && let Some(Target::Select {
                    document: wanted,
                    step,
                }) = target
                && document == wanted =>
            {
                let page = self
                    .live_pages
                    .iter()
                    .find(|p| p.document == document)
                    .context("The requested page has closed.")?;
                self.tree
                    .select(&page.committed, step, canopy::address::web_url(&url)?)?;
                then_form = self.loading.as_ref().and_then(|load| load.then_form);
                shown = Some(document);
                arrival = Some((document, None));
            }
            Event::Commit {
                request,
                previous,
                document,
                url,
                history,
            } => {
                let owner = self.live_pages.iter().find(|p| p.document == previous);
                let active = Some(previous) == self.document;
                if request == 0 && !active && previous == document {
                    if let Some(page) = self.live_pages.iter_mut().find(|p| p.document == document)
                    {
                        let url = canopy::address::web_url(&url)?;
                        let changed_visit = history
                            .current()
                            .and_then(|id| page.history.entry(id))
                            .map_or(history.traversal, |e| e.visit != page.committed.visit);
                        if changed_visit || page.committed.page_url.origin() != url.origin() {
                            self.end_document(document, cx);
                            self.page.send(format!("discard {document}"));
                        } else {
                            if page.committed.page_url != url {
                                Self::wake_text(page.text.route(std::time::Instant::now()), cx);
                            }
                            page.committed.page_url = url;
                            page.history.bind(history, &page.committed);
                        }
                    }
                    return Ok(());
                }
                let matches = match target {
                    Some(Target::Select { .. } | Target::Native(_)) => false,
                    Some(Target::Load { .. }) => previous == 0,
                    Some(Target::Reload { document, .. }) => previous == document && active,
                    Some(Target::Traverse { document, .. }) => {
                        document == previous && owner.is_some()
                    }
                    Some(Target::Fragment) | None => active && owner.is_some(),
                };
                if request != expected || !matches {
                    if previous != document {
                        self.page.send(format!("discard {document}"));
                        self.end_document(previous, cx);
                        if active {
                            self.document = None;
                            if self.loading.is_none() {
                                self.navigate(Act::Reload, cx);
                            }
                        }
                    }
                    if request == expected
                        && let Some(Target::Traverse { document, .. }) = target
                    {
                        self.reopen(document, cx)?;
                    }
                    return Ok(());
                }
                let url = canopy::address::web_url(&url)?;
                if let Err(error) = self.tree.arrive(owner, document, target, url, &history) {
                    self.page.send(format!("discard {document}"));
                    if let Some(Target::Traverse { document, .. }) = target {
                        return self.reopen(document, cx);
                    }
                    if history.traversal && target.is_none() {
                        self.end_document(previous, cx);
                        self.document = None;
                        self.navigate(Act::Reload, cx);
                        return Ok(());
                    }
                    return Err(error);
                }
                if previous != document || request != 0 {
                    shown = Some(document);
                }
                arrival = Some((previous, Some(history)));
            }
            Event::Desktop {
                document,
                origin,
                id,
                request,
            } => {
                self.desktop_request(document, &origin, id, request, window, cx);
                return Ok(());
            }
            Event::CaptureDevices {
                document,
                origin,
                id,
            } => {
                self.capture_devices(document, origin, id, cx);
                return Ok(());
            }
            Event::Permission {
                id,
                document,
                origin,
                kind,
                capture,
            } => {
                self.request_permission(id, document, &origin, &kind, capture, cx);
                return Ok(());
            }
            Event::PermissionEnd { id, answered } => {
                self.end_permission(id, answered);
                return Ok(());
            }
            Event::Editor {
                document,
                x,
                y,
                height,
            } => {
                self.panes.editor = match (x, y, height) {
                    (Some(x), Some(y), Some(h)) if h > 0 => Some((document, [x, y, 0, h])),
                    _ if self.panes.editor.is_some_and(|(doc, _)| doc == document) => None,
                    _ => self.panes.editor,
                };
                window.invalidate_character_coordinates();
                return Ok(());
            }
            Event::Composition { document, bounds } => {
                self.composition_bounds(document, bounds, window);
                return Ok(());
            }
            Event::PageCopy {
                document,
                origin,
                text,
            } => {
                self.copy_from_page(document, &origin, text, cx);
                return Ok(());
            }
            Event::Clipboard {
                document,
                request,
                revision,
                text,
            } => {
                self.copy_selection(document, request, revision, text, cx);
                return Ok(());
            }
            Event::Auth {
                id,
                owner,
                host,
                port,
                proxy,
            } => {
                self.auth = Some(chrome::auth::SignIn::new(id, owner, host, port, proxy));
                self.check_auth();
                if self.auth.is_some() {
                    self.exit_fullscreen(true, cx);
                }
                return Ok(());
            }
            Event::AuthEnd { id } => {
                self.auth.take_if(|form| form.id == id);
                return Ok(());
            }
            Event::PreloadAuth { request } if request == expected && request != 0 => {
                return self.retry(Target::Load { scroll: 0 });
            }
            Event::Dialog {
                document,
                id,
                origin,
                message,
                kind,
            } => {
                if self.fullscreen_document() == Some(document) {
                    self.exit_fullscreen(true, cx);
                }
                self.dialogs.insert(
                    document,
                    chrome::dialogs::Dialog::new(id, &origin, message, kind),
                );
                self.show_closing(document, cx);
                return Ok(());
            }
            Event::DialogEnd { document, id } => {
                if self.dialogs.get(&document).is_some_and(|d| d.id == id) {
                    self.dialogs.remove(&document);
                    self.keep_open(document);
                }
                return Ok(());
            }
            Event::Closable { request } => {
                self.close_allowed(request, cx);
                return Ok(());
            }
            Event::WidgetEnd { document, id } => {
                self.end_widget(document, id, cx);
                return Ok(());
            }
            Event::DevTools {
                request,
                target,
                frontend,
            } => {
                self.inspector_changed(request, target, frontend, cx);
                return Ok(());
            }
            Event::Popup {
                document,
                print_source,
                url,
                width,
                height,
            } => {
                self.popup_print_input(print_source, document);
                self.popup_changed(document, &url, width, height, window, cx);
                return Ok(());
            }
            Event::DragStart { document, id, url } => {
                self.start_web_drag(document, id, url);
                return Ok(());
            }
            Event::DragReady { document, id } => {
                self.confirm_web_drag(document, id, window, cx);
                return Ok(());
            }
            Event::DragEnd {
                document,
                id,
                outcome,
                files,
            } => {
                self.end_web_drag(document, id, outcome, files, window, cx);
                return Ok(());
            }
            Event::Queue {
                document,
                url,
                text,
                destination,
            } => {
                let Some(view) = Self::reading(
                    self.document.filter(|_| self.loading.is_none()),
                    &self.tree.view,
                    &self.panes,
                    document,
                ) else {
                    return Ok(());
                };
                let (Some(source), Ok(url)) = (view.current(), canopy::address::web_url(&url))
                else {
                    return Ok(());
                };
                let focused = self.popup.is_none() && self.page_input() == Some(document);
                match destination {
                    LinkDestination::Child if focused => {
                        self.page_command(Act::NewChild(url, source.visit), cx);
                    }
                    LinkDestination::Window
                        if focused && self.panes.enabled && self.panes.reference.is_none() =>
                    {
                        self.place_link(source.visit, url, panes::Placement::Window, cx);
                    }
                    _ => {
                        let visit = view.queue(&mut self.tree.browser, url, &text)?;
                        self.queued(visit, true, cx)?;
                    }
                }
                return Ok(());
            }
            Event::Menu {
                document,
                x,
                y,
                target,
            } if self.page_input() == Some(document)
                && self.inspector.is_none()
                && self.popup.is_none()
                && self.loading.is_none()
                && !self.mode.overlay() =>
            {
                self.show_menu(
                    x as f32,
                    y as f32,
                    target,
                    devtools::InspectAt::Element { x, y },
                );
                return Ok(());
            }
            Event::Matches {
                document,
                active,
                count,
            } if self.document == Some(document) => {
                self.found(active, count);
                return Ok(());
            }
            Event::Form {
                document,
                origin,
                action,
            } => {
                self.form_event(document, origin, action);
                return Ok(());
            }
            Event::Fields { .. } | Event::Sent { .. } | Event::Filled { .. } => {
                self.login_event(event, cx);
                return Ok(());
            }
            Event::Title { document, title }
                if Some(document) == self.document && self.loading.is_none() =>
            {
                if self.current().is_some_and(|row| row.title == title) {
                    return Ok(());
                }
                self.tree.title(&title)?;
            }
            Event::Failed {
                request,
                document,
                code,
            } if request == expected && (request != 0 || self.document == Some(document)) => {
                let message =
                    format!("Chromium couldn't load this page ({code}). Try another address.");
                if self.tree.view.native().is_some()
                    || self.panes.other.doc.is_some()
                    || self.selecting_other_page()
                    || (request != 0
                        && (self.loading.as_ref().is_some_and(|l| l.placement.is_some())
                            || self.document.is_some_and(|doc| self.keep_live(doc))))
                {
                    self.tree.failed();
                    self.loading = None;
                    self.notice(message);
                    return Ok(());
                }
                self.failure(message, cx);
                return Ok(());
            }
            _ => return Ok(()),
        }
        if arrival.is_some()
            && let Some(page) = self.tree.current()
        {
            let from = self
                .loading
                .as_ref()
                .map_or(previous, |load| load.replace_tab);
            self.refresh_tab(from, page.visit)?;
        } else {
            self.refresh()?;
        }
        let old = self.document;
        if let Some(document) = shown {
            self.show(document, previous, cx);
        } else if arrival.is_some() {
            self.commit_pane(previous, None);
        }
        if let Some((previous, snapshot)) = arrival {
            if let Some(doc) = self.document
                && let Some(page) = self.tree.current().cloned()
            {
                self.remember_document(doc, page, old, previous, snapshot.as_ref(), cx);
            }
            self.apply_mute();
        }
        if shown.is_some() {
            match panes {
                PaneRestore::Saved => self.restore_panes_after_load(cx),
                PaneRestore::AfterCrash { peer } if peer == self.other_visit() => {
                    self.restore_other_page();
                }
                PaneRestore::AfterCrash { .. } => {
                    self.peer_failure("Select this page to load it again.".into());
                }
            }
        }
        if let Some(entry) = then_form {
            self.navigate(Act::FormReturn(entry), cx);
        }
        if !self.is_private()
            && let Some(row) = self.current()
        {
            window.set_window_title(&format!("{} · Canopy", row.label()));
        }
        Ok(())
    }

    fn restore_panes_after_load(&mut self, cx: &mut Context<Self>) {
        self.restore_other_page();
        self.resume_third_focus(cx);
        if let Some(third) = self.panes.take_third(&self.forest) {
            self.add_pane(Act::Select(third.visit), cx);
            if !third.focused {
                self.blur_reference();
            }
        }
    }

    fn remember_document(
        &mut self,
        doc: u32,
        page: canopy::browser::Document,
        old: Option<u32>,
        previous: u32,
        snapshot: Option<&canopy_desktop::page::HistorySnapshot>,
        cx: &mut Context<Self>,
    ) {
        let owner = self
            .live_pages
            .iter()
            .position(|p| p.document == previous)
            .map(|index| self.live_pages.remove(index));
        let continuing = owner
            .as_ref()
            .filter(|p| Some(p.document) == old)
            .map(|p| &p.committed.page_url);
        self.commit_surface(previous, doc, continuing, &page.page_url, cx);
        let playing = previous == doc && owner.as_ref().is_some_and(|p| p.playing);
        let hand = previous == doc && owner.as_ref().is_some_and(|p| p.hand);
        let (mut history, mut text) = owner
            .map(|p| {
                let text = if previous == doc {
                    p.text
                } else {
                    Default::default()
                };
                (p.history, text)
            })
            .unwrap_or_default();
        if previous == doc && snapshot.is_some() {
            Self::wake_text(text.route(std::time::Instant::now()), cx);
        }
        if let Some(snapshot) = snapshot {
            history.bind(snapshot.clone(), &page);
            if history.restrict_to_tree(&self.forest, page.visit) {
                self.page.send(format!("prune {doc}"));
            }
        }
        if let Some(old) = self
            .live_pages
            .iter()
            .find(|p| p.committed.visit == page.visit && p.document != doc)
        {
            let old = old.document;
            self.end_document(old, cx);
            self.page.send(format!("discard {old}"));
        }
        if let Some(r) = &mut self.panes.reference
            && r.page.doc == Some(previous)
            && self.document == Some(doc)
        {
            r.page.doc = Some(doc);
            r.page.view = tree::View::from_document(page.clone());
        }
        let site = Self::trusted_site(&page.page_url);
        self.live_pages.push(LivePage {
            history,
            text,
            document: doc,
            site,
            committed: page,
            playing,
            hand,
            idle: Default::default(),
        });
        self.request_icon(doc);
        self.prune_surfaces(cx);
    }

    fn open(&mut self, scope: Scope, address: bool, cx: &mut Context<Self>) {
        if !address
            && let Mode::Find(p) = &mut self.mode
            && p.switch_destination(scope)
        {
            cx.notify();
        } else {
            self.open_palette(scope, address, Presentation::Page, cx);
        }
        if scope == Scope::NewSession {
            self.sidebar_scroll.scroll_to_item(self.rail_rows().len());
        } else if matches!(scope, Scope::Branch(_) | Scope::InSession(_))
            && let Some(index) = self
                .rail_rows()
                .iter()
                .position(|row| matches!(row, chrome::RailRow::Draft(_)))
        {
            self.sidebar_scroll.scroll_to_item(index);
        }
    }

    fn open_palette(
        &mut self,
        scope: Scope,
        address: bool,
        presentation: Presentation,
        cx: &mut Context<Self>,
    ) {
        self.exit_fullscreen(true, cx);
        self.map = None;
        self.panes.menu = None;
        if matches!(presentation, Presentation::Quick) {
            // An empty pane keeps its list of pages in view behind Quick open.
            self.blur_pane_launcher();
        } else {
            self.panes.inactive_launcher = None;
        }
        let value = if address && let Scope::Reference(visit) = scope {
            self.panes
                .reference
                .as_ref()
                .and_then(|r| r.page.view.location())
                .or_else(|| self.forest.visit(visit).map(|v| &v.url))
                .filter(|url| tab_kind(url) == TabKind::Web)
                .map(Url::to_string)
                .unwrap_or_default()
        } else if address {
            self.location().to_owned()
        } else {
            String::new()
        };
        if scope == Scope::History
            && let Mode::Find(p) = &mut self.mode
            && p.scope == scope
        {
            p.address = Address::selected(value);
            p.items.clear();
            p.index = 0;
        } else {
            let mut palette = Palette::new(scope, value);
            palette.presentation = presentation;
            self.mode = Mode::Find(Box::new(palette));
        }
        if let Err(e) = self.update_results() {
            self.failure(e.to_string(), cx);
        }
        cx.notify();
    }

    fn search(&mut self, address: bool, cx: &mut Context<Self>) {
        if let Mode::Find(p) = &mut self.mode
            && matches!(p.scope, Scope::Pane(_))
        {
            p.address.key("select-all", false);
            cx.notify();
            return;
        }
        let scope = self.search_scope();
        let presentation = if address {
            Presentation::Page
        } else {
            Presentation::Quick
        };
        self.open_palette(
            scope,
            address && !matches!(scope, Scope::Third(_)),
            presentation,
            cx,
        );
    }

    fn search_scope(&self) -> Scope {
        if let Some(map) = &self.map
            && (map.detached == self.detached_focused() || self.has_window_reference())
            && let Some(origin) = map.origin
        {
            if map.adding {
                return Scope::Third(origin);
            }
            if self.reference_visit() == Some(origin) {
                return Scope::Reference(origin);
            }
        }
        if let Mode::Find(p) = &self.mode
            && matches!(p.scope, Scope::Third(_) | Scope::Reference(_))
        {
            return p.scope;
        }
        self.focused_scope()
    }

    fn quick_address(&mut self, cx: &mut Context<Self>) {
        self.open_palette(self.focused_scope(), true, Presentation::Quick, cx);
    }

    fn focused_scope(&self) -> Scope {
        if let Some(visit) = self.focused_reference() {
            return Scope::Reference(visit);
        }
        Scope::Search(
            self.forest
                .current()
                .map_or(PaletteScope::NewTree, PaletteScope::From),
        )
    }

    fn present(&mut self, presentation: Presentation, cx: &mut Context<Self>) {
        if let Mode::Find(p) = &mut self.mode {
            p.presentation = presentation;
            p.address = Address::default();
            if let Err(e) = self.update_results() {
                self.notice(e.to_string());
            }
            cx.notify();
        }
    }

    fn edit(&mut self, draft: Draft, cx: &mut Context<Self>) {
        let Mode::Find(p) = &self.mode else { return };
        let text = match draft {
            Draft::Bookmark => self
                .current()
                .map(|v| v.url.to_string())
                .unwrap_or_default(),
            Draft::Note(id) => self
                .forest
                .tree(id)
                .and_then(|t| t.note.clone())
                .unwrap_or_default(),
        };
        self.mode = Mode::Edit {
            source: p.scope,
            draft,
            address: Address::selected(text),
            error: None,
        };
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Mode::Edit {
            draft,
            address,
            error,
            ..
        } = &mut self.mode
        else {
            return;
        };
        if let Err(e) = self.tree.save(&self.forest, *draft, address.text()) {
            *error = Some(e.to_string());
            cx.notify();
            return;
        }
        if let Err(e) = self.apply_refresh(cx) {
            self.failure(e.to_string(), cx);
        }
        self.dismiss(cx);
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.mode.pane_launcher().is_some() {
            return self.end_split(cx);
        }
        if let Some(visit) = match &self.mode {
            Mode::Find(p) => match p.scope {
                Scope::Reference(id) => Some(id),
                _ => None,
            },
            Mode::Row { origin, .. } => Some(*origin),
            _ => None,
        } && self.reference_visit() == Some(visit)
        {
            self.mode = Mode::Read;
            self.focus_float(cx);
            cx.notify();
        } else if let Mode::Edit { source, .. } = self.mode {
            self.open(source, false, cx);
        } else if !self.has_page() && self.loading.is_none() && self.error.is_none() {
            self.open(Scope::Search(PaletteScope::NewTree), false, cx);
        } else {
            self.mode = Mode::Read;
            self.focus_pane_launcher(cx);
            self.rebuild();
            cx.notify();
        }
    }

    fn choose(&mut self, index: usize, alt: bool, cx: &mut Context<Self>) {
        let Mode::Find(p) = &self.mode else { return };
        let Some((_, item)) = p.items.get(index) else {
            return;
        };
        if p.scope == Scope::Trees
            && !alt
            && let PaletteItem::Tree(id) = item
            && let Some(t) = self.forest.tree(*id)
            && t.place.open_elsewhere().is_some()
        {
            let visit = t.last_visit;
            if let Err(error) = self
                .tree
                .browser
                .place_tree(*id, canopy::browser::Move::Continue)
                .and_then(|_| self.refresh())
            {
                self.notice(error.to_string());
                cx.notify();
                return;
            }
            return self.navigate(Act::Select(visit), cx);
        }
        if let PaletteItem::Saved { capture, .. } = item {
            match self.tree.browser.capture(*capture) {
                Ok(c) => self.mode = Mode::Reader(Box::new(c)),
                Err(e) => self.failure(e.to_string(), cx),
            }
            cx.notify();
        } else if let Some(act) = p.action(&self.forest, item, alt) {
            if alt {
                self.navigate(act, cx);
            } else {
                self.choose_in(p.scope, act, cx);
            }
        }
    }

    fn google(&mut self, cx: &mut Context<Self>) {
        if let Mode::Find(p) = &self.mode
            && let Some(act) = p.google()
        {
            self.choose_in(p.scope, act, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.pending_page = None;
        let k = &event.keystroke;
        let key = k.key.as_str();
        let ctrl = k.modifiers.control || k.modifiers.platform;
        let shift = k.modifiers.shift;
        let alt = k.modifiers.alt;
        cx.notify();
        if self.inspector_key(event, window, cx) {
            return;
        }
        if !ctrl && !alt && self.passkey_key(event, window, cx) {
            self.prompt_keys.insert(key.to_owned());
            return;
        }
        if key == "escape" && self.shares.pending().is_some() {
            return self.cancel_share();
        }
        if key == "escape" && (self.cancel_web_drag() || self.cancel_resize()) {
            return;
        }
        // GPUI on X11 sends repeated key downs without setting is_held.
        if matches!(key, "enter" | "escape")
            && !self.dialog_keys.insert(key.to_owned())
            && (self.auth.is_some() || self.focused_dialog().is_some())
        {
            return;
        }
        if ctrl && !alt && key == "q" {
            if self.is_detached(window) {
                return self.dock(cx);
            }
            return window.remove_window();
        }
        if let Some(form) = &self.auth {
            if self.auth_window(form.owner) != Some(window.window_handle()) {
                return;
            }
            if ctrl && !alt && matches!(key, "w" | "l" | "r") {
                let close_opening = key == "w"
                    && !shift
                    && self.loading.as_ref().is_some_and(|load| {
                        matches!(load.target, Target::Load { .. })
                            && form.owner == canopy_desktop::page::AuthOwner::Request(load.id)
                    });
                self.answer_auth(form.id, false);
                if close_opening {
                    self.cancel();
                    return self.dismiss(cx);
                }
            } else {
                self.prompt_keys.insert(key.to_owned());
                if !event.is_held || !matches!(key, "enter" | "escape") {
                    self.auth_key(event, cx);
                }
                return;
            }
        }
        if ctrl && shift && !alt && key == "p" && !self.is_detached(window) {
            return self.show_profiles(window, cx);
        }
        if ctrl && shift && !alt && key == "n" {
            return self.open_private(cx);
        }
        if key == "p" && k.modifiers == gpui::Modifiers::control() && self.print_target().is_none()
        {
            return;
        }
        if key == "escape" && !ctrl && !alt && self.widget.is_some() {
            return self.page_key(event, window, cx);
        }
        if self.suggestion_key(event, cx) {
            return;
        }
        if self.fullscreen_in(window).is_some() {
            if self.menu_key(key, ctrl || alt, cx) {
                return;
            }
            if !ctrl && !alt && key == "escape" {
                return self.exit_fullscreen(true, cx);
            }
            return self.page_key(event, window, cx);
        }
        if key == "escape" && (self.panes.float_box.cancel() || cx.stop_active_drag(window)) {
            return;
        }
        if let Mode::Rename(_, input) | Mode::RenameSession(_, input) = &mut self.mode {
            match key {
                "escape" => self.mode = Mode::Read,
                "enter" => self.finish_rename(cx),
                _ => chrome::edit(input, None, event, cx),
            }
            return;
        }
        if key == "escape" && self.download_progress.open {
            return self.close_download_progress();
        }
        if self.panes.menu.is_some() {
            return self.placement_key(event, window, cx);
        }
        if self.menu_key(key, ctrl || alt, cx) {
            return;
        }
        if self.dialog_key(event, cx) {
            return;
        }
        if let Some((id, proceed)) = self.form_question() {
            match (ctrl, alt, key) {
                (_, _, "escape") => return self.answer_form(id, false),
                (false, false, "tab") => {
                    self.loading.as_mut().unwrap().attempt = Attempt::Confirm { proceed: !proceed };
                    return;
                }
                (false, false, "enter" | "space") if !event.is_held => {
                    return self.answer_form(id, proceed);
                }
                (true, _, _) | (false, true, "left" | "right") | (_, _, "f5") => self.cancel(),
                _ => return,
            }
        }
        if !ctrl
            && self.popup.is_none()
            && !self.is_detached(window)
            && self.pin_key(key, shift, alt, cx)
        {
            return;
        }
        if key == "f2" && !ctrl && !alt && self.popup.is_none() && self.map.is_none() {
            let item = match self.mode {
                Mode::Row { id, .. } => Some(SidebarItem::Page(id)),
                Mode::Tab(id) => Some(SidebarItem::Tree(id)),
                Mode::Read => self.focused_page().map(|v| SidebarItem::Page(v.id)),
                _ => None,
            };
            if let Some(item) = item {
                return self.rename_sidebar(item, cx);
            }
        }
        if self.popup.is_none() && !self.mode.overlay() {
            let detached = self.is_detached(window);
            if ctrl && !alt && !shift && key == "e" && self.active().is_some() {
                return self.toggle_map(detached, cx);
            }
            if self.map_in(detached) && key == "escape" {
                return self.close_map(cx);
            }
        }
        if self.panes.enabled && self.popup.is_none() && !self.mode.overlay() {
            let detached = self.is_detached(window);
            if key == "escape" && self.third_visible() && self.reference_visit().is_none() {
                return self.close_float(cx);
            }
            if ctrl
                && alt
                && key == "enter"
                && !event.is_held
                && !detached
                && !self.map_in(false)
                && matches!(self.mode, Mode::Read)
                && let Some(page) = self.focused_page()
            {
                return self.toggle_maximize(page.id, cx);
            }
            if ctrl && alt && matches!(key, "left" | "right") {
                return self.focus_side(usize::from(key == "right"), cx);
            }
            if ctrl && alt && key == "s" {
                if !event.is_held
                    && !detached
                    && !self.map_in(false)
                    && (matches!(self.mode, Mode::Read) || self.mode.pane_launcher().is_some())
                {
                    if shift {
                        self.end_split(cx);
                    } else {
                        self.begin_add(cx);
                    }
                }
                return;
            }
            if ctrl && alt && key == "f" {
                return self.toggle_float(cx);
            }
            if ctrl && alt && key == "m" && self.reference_visit().is_some() {
                return self.collapse_float(cx);
            }
            if ctrl && alt && key == "p" {
                return self.toggle_window(cx);
            }
            if self.focused_reference().is_some() {
                if ctrl && !alt && !shift && key == "w" {
                    return self.close_float(cx);
                }
                if self.reference_input().is_some()
                    && !ctrl
                    && !alt
                    && key != "f5"
                    && key != "menu"
                    && !(shift && key == "f10")
                    && !self.find_focused()
                {
                    if key == "escape" && self.third_visible() && self.restore_panes() {
                        return;
                    }
                    return self.page_key(event, window, cx);
                }
            }
            if self.map_in(detached)
                && !ctrl
                && self.reference_input().is_none()
                && !matches!(self.mode, Mode::Row { .. })
            {
                return;
            }
        }
        if self.popup.is_some() {
            if !alt && self.login_key(key, ctrl, shift, cx) {
                return;
            }
            if ctrl && key == "w" {
                self.popup_input("close");
            } else {
                self.page_key(event, window, cx);
            }
            return;
        }
        if !ctrl && !alt && (key == "menu" || (key == "f10" && shift)) {
            let page = match self.mode {
                Mode::Row { id, .. } => Some(id),
                Mode::Tab(id) => return self.tree_menu(id, gpui::point(px(12.), px(BAR)), cx),
                Mode::Read if self.page_input().is_some() => {
                    return self.show_menu(12., 12., Default::default(), devtools::InspectAt::Page);
                }
                _ => None,
            };
            if let Some(id) = page {
                return self.sidebar_menu(id, gpui::point(px(12.), px(BAR)), cx);
            }
        }
        if matches!(self.mode, Mode::Vault(_)) {
            if ctrl && key == "w" {
                return self.dismiss(cx);
            }
            return self.vault_key(event, cx);
        }
        if matches!(self.mode, Mode::Settings(_)) {
            if ctrl && key == "w" {
                return self.dismiss(cx);
            }
            return self.settings_key(event, cx);
        }
        if matches!(self.mode, Mode::Sync(_)) {
            if key == "escape" || (ctrl && key == "w") {
                return self.dismiss(cx);
            }
            return self.account_key(event, cx);
        }
        if matches!(self.mode, Mode::Read) && !ctrl && !alt && self.permission_key(event) {
            return;
        }
        if matches!(self.mode, Mode::Read) && !ctrl && !alt && self.share_key(event, cx) {
            return;
        }
        if ctrl && !alt && key == "j" && (self.page_input().is_some() || self.page.downloading()) {
            if shift && self.page.downloading() && !self.is_detached(window) {
                return self.toggle_download_progress(cx);
            }
            self.close_download_progress();
            return self.open_downloads(cx);
        }
        if self.page_input().is_some() && self.reading_key(event, cx) {
            return;
        }
        if matches!(self.mode, Mode::Read) && !alt && self.login_key(key, ctrl, shift, cx) {
            return;
        }
        match (ctrl, alt, key) {
            (true, false, "," | "comma") => return self.open_settings(cx),
            (true, false, "s") if shift => return self.open_sync(cx),
            (true, false, "l") if !shift => return self.search(true, cx),
            (true, false, "k") if !shift => return self.search(false, cx),
            (true, false, "t") if shift => return self.change(Change::Undo, cx),
            (true, false, "t") => {
                let scope = self
                    .active()
                    .map_or(Scope::Search(PaletteScope::NewTree), |t| {
                        Scope::Branch(t.id)
                    });
                return self.open(scope, false, cx);
            }
            (true, false, "n") if !shift => {
                return self.open(Scope::Search(PaletteScope::NewTree), false, cx);
            }
            (true, false, "h") => return self.open(Scope::History, false, cx),
            (true, false, "e") if shift => {
                if let Some(id) = self.focused_page().map(|page| page.id) {
                    self.collapsed = false;
                    let Some(row) = self
                        .column
                        .rows
                        .iter()
                        .find(|&&v| v == id)
                        .or(self.column.rows.first())
                    else {
                        return self.hidden_menu(cx);
                    };
                    let row = *row;
                    if let Some(t) = self.active() {
                        self.organization.reveal(t.id);
                        self.save_sidebar();
                    }
                    self.mode = Mode::Row {
                        id: row,
                        origin: id,
                    };
                    self.rebuild();
                }
                return;
            }
            (true, false, "e") => return self.open(Scope::Trees, false, cx),
            (true, false, "w") if self.mode.overlay() || self.mode.pane_launcher().is_some() => {
                return self.dismiss(cx);
            }
            (true, false, "w") if shift => {
                if let Some(t) = self.active() {
                    self.change(Change::Close(t.id), cx);
                }
                return;
            }
            (true, false, "w") if self.pending_form().is_some() => return self.cancel(),
            (true, false, "w") => {
                if let Some(id) = self.forest.current() {
                    self.change(Change::ClosePage(id), cx);
                }
                return;
            }
            (true, false, "d") if self.is_private() => return,
            (true, false, "d") if !matches!(self.mode, Mode::Edit { .. }) => {
                if let Some(page) = self
                    .focused_page()
                    .filter(|v| tab_kind(&v.url) == TabKind::Web)
                {
                    self.change(Change::Bookmark(page.id), cx);
                }
                return;
            }
            (true, false, "k") if shift => {
                if let Some(page) = self.focused_page() {
                    self.change(Change::PinPage(page.id), cx);
                }
                return;
            }
            (true, false, "tab") => {
                let next = if shift {
                    self.tree.browser.previous_tree().map(|t| {
                        t.and_then(|id| self.forest.tree(id))
                            .map(|t| self.main_visit(t))
                    })
                } else {
                    let tabs = Column {
                        rows: self
                            .ordered_trees()
                            .into_iter()
                            .flat_map(|tree| self.organization.visible_tabs(tree))
                            .collect(),
                    };
                    Ok(tabs.next(self.forest.current()))
                };
                match next {
                    Ok(Some(id)) => self.navigate(Act::Select(id), cx),
                    Err(e) => self.failure(e.to_string(), cx),
                    _ => {}
                }
                return;
            }
            (true, false, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") => {
                if let Some(t) = self
                    .ordered_trees()
                    .get((key.as_bytes()[0] - b'1') as usize)
                    .and_then(|id| self.forest.tree(*id))
                {
                    self.navigate(Act::Select(self.main_visit(t)), cx);
                }
                return;
            }
            (false, false, "escape") if matches!(&self.mode, Mode::Find(p) if matches!(p.presentation, Presentation::Arrange(_))) =>
            {
                return self.present(Presentation::Page, cx);
            }
            (false, false, "escape") if !matches!(self.mode, Mode::Read) => {
                return self.dismiss(cx);
            }
            (false, false, "escape") if self.loading.is_some() => {
                self.cancel();
                return self.dismiss(cx);
            }
            (false, false, "escape") if !self.is_detached(window) && self.restore_panes() => return,
            (_, false, "f6") => {
                if matches!(self.mode, Mode::Tab(_)) {
                    self.dismiss(cx);
                } else if let Some(t) = self.active() {
                    let id = t.id;
                    self.mode = Mode::Tab(id);
                    self.scroll_to_tree(id);
                    self.collapsed = false;
                }
                return;
            }
            _ => {}
        }
        if ctrl
            && !alt
            && key == "v"
            && let Mode::Find(p) = &self.mode
            && p.start()
            && !p.quick()
            && self.paste_image(p.scope, cx)
        {
            return;
        }
        if let Mode::Find(edit) = &mut self.mode {
            if key == "enter" {
                let index = edit.index;
                return if shift {
                    self.google(cx)
                } else {
                    self.choose(index, alt, cx)
                };
            }
            if alt {
                if edit.scope == Scope::History
                    && !ctrl
                    && !shift
                    && matches!(key, "left" | "right")
                    && let Some((_, item)) = edit.items.get(edit.index)
                {
                    let tree = match item {
                        PaletteItem::Tree(id) => Some(*id),
                        PaletteItem::Page(id) => self.forest.tree_of(*id),
                        _ => None,
                    };
                    if let Some(id) = tree {
                        self.disclose_history(id, key == "right", cx);
                    }
                }
                return;
            }
            if edit.scope == Scope::History && !ctrl && shift && key == "delete" {
                if !self.history_delete_held
                    && !event.is_held
                    && let Some((_, item)) = edit.items.get(edit.index)
                    && let Some(target) = HistoryTarget::for_item(&self.forest, item)
                {
                    self.history_delete_held = true;
                    self.history_action(HistoryAction::Delete(target), cx);
                }
                return;
            }
            if matches!(key, "up" | "down" | "tab") {
                edit.step(key == "up" || (key == "tab" && shift));
                if let Some(scroll) = edit.bookmark_scroll() {
                    scroll.scroll_to_item(edit.index, gpui::ScrollStrategy::Nearest);
                } else {
                    self.result_scroll.scroll_to_item(edit.index);
                }
                return;
            }
        }
        if matches!(self.mode, Mode::Edit { .. }) && key == "enter" {
            return self.save(cx);
        }
        let input = match &mut self.mode {
            Mode::Find(edit) => Some(&mut edit.address),
            Mode::Edit { address, .. } => Some(address),
            _ => None,
        };
        if let Some(address) = input {
            let before = address.text().to_owned();
            chrome::edit(address, None, event, cx);
            if before != address.text() {
                if let Mode::Find(p) = &mut self.mode {
                    p.items.clear();
                    p.index = 0;
                }
                if let Err(e) = self.update_results() {
                    self.failure(e.to_string(), cx);
                }
            }
            return;
        }
        if self.mode.overlay() {
            return;
        }
        match (ctrl, alt, key) {
            (true, false, "r") | (_, false, "f5") => {
                let hard = shift || (ctrl && key == "f5");
                return self.page_command(if hard { Act::HardReload } else { Act::Reload }, cx);
            }
            (false, true, "left") => return self.page_command(Act::Back, cx),
            (false, true, "right") => return self.page_command(Act::Forward, cx),
            (false, true, "up" | "down") => {
                if let Some(id) = self.forest.current() {
                    let siblings = self.forest.siblings(id);
                    if let Some(i) = siblings.iter().position(|v| *v == id)
                        && let Some(page) = siblings.get(step(i, key == "up", siblings.len()))
                    {
                        self.navigate(Act::Select(*page), cx);
                    }
                }
                return;
            }
            _ => {}
        }
        if (ctrl || alt) && !matches!(self.mode, Mode::Read) {
            return;
        }
        match self.mode {
            Mode::Row { id, origin } => {
                if key == "enter" {
                    return self.select_page(id, false, cx);
                }
                if matches!(key, "up" | "down")
                    && let Some(i) = self.column.rows.iter().position(|&v| v == id)
                {
                    let i = step(i, key == "up", self.column.rows.len());
                    self.mode = Mode::Row {
                        id: self.column.rows[i],
                        origin,
                    };
                    if let Some(t) = self.active() {
                        self.scroll_to_page(t.id, i);
                    }
                }
            }
            Mode::Tab(id) => {
                let tabs = self.ordered_trees();
                if let Some(i) = tabs.iter().position(|&t| t == id) {
                    if key == "enter" {
                        return self.navigate(
                            Act::Select(self.main_visit(self.forest.tree(id).unwrap())),
                            cx,
                        );
                    }
                    if matches!(key, "left" | "right" | "up" | "down") {
                        let i = step(i, matches!(key, "left" | "up"), tabs.len());
                        self.mode = Mode::Tab(tabs[i]);
                        self.scroll_to_tree(tabs[i]);
                    }
                }
            }
            Mode::Read if let Some(id) = self.focused_note() => self.note_key(id, event, cx),
            Mode::Read => self.page_key(event, window, cx),
            _ => {}
        }
    }
}

fn step(index: usize, back: bool, len: usize) -> usize {
    if back {
        index.saturating_sub(1)
    } else {
        (index + 1).min(len - 1)
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if (self.pin_timer.is_some() || self.pin_preview.is_some())
            && (self.pin_preview_blocked(cx)
                || (window.window_handle() == self.main_window && !window.is_window_active()))
        {
            self.hide_pin_preview();
        }
        self.sync_colors(cx);
        self.check_auth();
        self.check_inspector(cx);
        self.check_print();
        self.check_share();
        self.check_passkey(cx);
        self.check_web_drag();
        if let Some(view) = self.fullscreen_view(window, cx) {
            if window.window_handle() == self.main_window {
                self.close_download_progress();
            }
            return view;
        }
        if window.window_handle() != self.main_window {
            return self.detached_view(window, cx);
        }
        if !self.is_private() {
            if self.error.is_some() {
                if window.window_title() != "Page unavailable · Canopy" {
                    window.set_window_title("Page unavailable · Canopy");
                }
            } else if self.tree.view.native().is_some()
                && let Some(page) = self.current()
            {
                let title = format!("{} · Canopy", page.label());
                if window.window_title() != title {
                    window.set_window_title(&title);
                }
            } else if self.forest.current().is_none() && window.window_title() != "Canopy" {
                window.set_window_title("Canopy");
            }
        }
        let c = chrome::colors(cx);
        if !matches!(self.mode, Mode::Read) {
            self.blur_reference();
        }
        if self.mode.overlay() {
            self.map = None;
        }
        self.prune_pairs(cx);
        self.sync_pane_launcher(cx);
        self.sync_windows(cx);
        self.prune_surfaces(cx);
        let bounds = self.page_bounds(window);
        let w = f32::from(bounds.size.width);
        self.main_page_bounds = bounds;
        let local_headers = bounds.top() == Pixels::ZERO;
        let floating_only = self.reference_is_main();
        let content = div().size_full().overflow_hidden();
        let mut framed = true;
        let content = if self.map_in(false) {
            content.child(self.map_view(bounds, cx))
        } else if self.mode.screen() && !self.detached_focused() {
            content.child(self.overlay(cx))
        } else if self.pages_visible() && !floating_only {
            framed = false;
            self.page_area(bounds, window, cx)
        } else if let Some(load) = &self.loading
            && let Target::Select { document, .. } = load.target
            && let Some(frame) = self.frame_for(document)
            && self.live_pages.iter().any(|p| {
                p.document == document && p.committed.page_url.origin() == load.url.origin()
            })
        {
            content.child(page_image(frame, ObjectFit::Fill, CARD))
        } else {
            let (headline, hint) = if let Some(error) = &self.error {
                ("Page unavailable", error.message.as_str())
            } else if self.loading.is_some() {
                ("Opening page…", "")
            } else if floating_only {
                (
                    "Open another page",
                    "Choose a page in the sidebar or enter an address.",
                )
            } else if !self.forest.tabs().is_empty() {
                (
                    "Choose a saved page",
                    "Select a branch in the sidebar to reopen it.",
                )
            } else {
                ("Open your first tab", "Open Search to enter an address.")
            };
            content
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .px_6()
                .when(floating_only && w > 650., |s| s.pr(px(w * 0.48)))
                .when(self.loading.is_none() && self.error.is_none(), |s| {
                    s.child(chrome::canopy(168., cx))
                })
                .child(
                    div()
                        .text_size(px(20.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(headline),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(c.muted))
                        .child(hint.to_owned()),
                )
                .child(chrome::enter_address("focus", cx).mt_3())
        };
        // Each pane is a card of its own.
        let mut surface = if framed {
            panes::card(content, false, cx)
        } else {
            div().child(content)
        }
        .absolute()
        .left(bounds.left())
        .top(bounds.top())
        .w(bounds.size.width)
        .h(bounds.size.height);
        let mut float_bounds = if local_headers {
            panes::content_bounds(bounds)
        } else {
            bounds
        };
        if self.map_in(false) {
            float_bounds.size.height = (bounds.size.height - px(map::DOCK)).max(px(1.));
        }
        if let Some(overlay) = self.reference_overlay(float_bounds, window, cx) {
            surface = surface.child(
                div()
                    .absolute()
                    .left_0()
                    .top(float_bounds.top() - bounds.top())
                    .w(float_bounds.size.width)
                    .h(float_bounds.size.height)
                    .child(overlay),
            );
        }
        self.keyboard_root(window, cx)
            .bg(rgb(c.chrome))
            .relative()
            .size_full()
            .font_family(FONT)
            .text_size(px(12.5))
            .text_color(rgb(c.text))
            .on_key_down(cx.listener(Self::key))
            .when(self.inspector.is_none(), |root| {
                root.on_drop(cx.listener(Self::drop_images))
            })
            .child(self.resize_events(cx))
            .when(!local_headers, |root| {
                root.child(
                    self.toolbar(cx)
                        .absolute()
                        .left(bounds.left())
                        .top_0()
                        .w(bounds.size.width),
                )
            })
            .child(surface)
            .child(self.rail_panel(window, cx))
            .children(self.waiting_window(window, cx))
            .children(self.download_window(window, cx))
            .children(self.placement_menu(window, cx))
            .children(self.reading_panel(cx))
            .children(self.popup_view(window, cx))
            .when(!self.detached_focused(), |root| {
                root.children(self.site_prompt(cx).or_else(|| self.login_popup(cx)))
                    .children(self.form_dialog(cx))
                    .children(self.quick_open(cx))
            })
            .children(self.context_menu(window, cx))
            .children(self.inspector_view(window, cx))
            .children(self.auth_dialog(window, cx))
            .children(self.share_indicator(BAR + 6., cx))
    }
}
