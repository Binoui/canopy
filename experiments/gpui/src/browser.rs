mod address;
mod blocking;
mod chrome;
mod column;
mod filter;
mod logins;
mod palette;
mod replication;
mod tree;

use canopy::{
    address::{Destination, SearchEngineStore, destination_with},
    browser::{Bookmark, Capture, Landing, TreeId, Visit, VisitId},
    forest::{ForestProjection, TreeSummary, waiting::Waiting},
    instance::{self, Launch, Request},
    palette::{PaletteItem, PaletteScope},
};
use column::Column;
use palette::{Palette, Scope};

use address::Address;
use anyhow::{Context as _, Result, bail, ensure};
use canopy_gpui_probe::page::{Event, Page, Update};
use gpui::{
    App, Bounds, ClipboardItem, Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, QuitMode, ScrollEvent, Window,
    WindowBounds, WindowOptions, div, img, prelude::*, px, rgb,
};
use std::fs::OpenOptions;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use tree::{Act, Change, Draft, Tree};
use url::Url;

const RAIL: f32 = 264.;
const BAR: f32 = 42.;

fn main() -> Result<()> {
    let mut profile = None;
    #[cfg(debug_assertions)]
    let mut store = replication::Store::Keyring;
    #[cfg(not(debug_assertions))]
    let store = replication::Store::Keyring;
    let mut addresses = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("Usage: canopy-gpui [--data-dir DIR] [URL...]");
                return Ok(());
            }
            #[cfg(debug_assertions)]
            "--secret-store" if args.next().as_deref() == Some("file") => {
                store = replication::Store::File;
            }
            "--data-dir" if profile.is_none() => {
                profile = Some(PathBuf::from(
                    args.next().context("Missing data directory")?,
                ));
            }
            "session" if addresses.is_empty() => {
                bail!("The session CLI requires the GTK browser.")
            }
            _ if !arg.starts_with('-') => addresses.push(arg),
            _ => bail!("Unexpected argument {arg}"),
        }
    }
    let dir = match profile {
        Some(path) => path,
        None => std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .context("Set HOME or provide --data-dir")?
            .join("canopy-gpui"),
    };
    prepare_profile(&dir)?;
    let search_engine = SearchEngineStore::load(&dir);
    let mut request = Request::default();
    for input in addresses {
        let (Destination::Search(url) | Destination::Address(url)) =
            destination_with(&input, search_engine.get())?;
        request.urls.push(url);
    }
    let instance = match instance::launch(&dir, &request)? {
        Launch::Forwarded => return Ok(()),
        Launch::Primary(owner) => async_io::Async::new_nonblocking(owner)?,
    };
    // Older builds only take gpui.lock. Never open their database concurrently.
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("gpui.lock"))?;
    lock.try_lock()
        .context("Canopy GPUI already has this profile open")?;
    let web = web_storage(&dir)?;
    let tree = Tree::open(&dir.join("gpui.sqlite3"))?;
    let (replication, wakes) = replication::Session::start(&dir, &tree.browser, store)?;
    let theme = tree.browser.theme_mode()?;
    let provider = canopy::logins::provider::configured(&dir);
    let (blocking, blocker) = blocking::Blocking::open(&dir);
    let forest = tree.forest()?;
    let bookmarks = tree.browser.bookmarks()?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut command = Command::new(root.join("cef/helper"));
    command
        .current_dir(root)
        .env("PROBE_DIR", root.join("target/probe"))
        .env("CANOPY_WEB_DIR", web)
        .arg("--canopy");
    let disconnected = filter::attach(&mut command, blocker)?;
    let (page, frames) = Page::spawn(command).context("Start the CEF helper")?;
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            cx.text_system()
                .add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!(
                    "../../../assets/fonts/InterVariable.ttf"
                ))])
                .expect("load Canopy font");
            let open = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        gpui::size(px(1190.), px(780.)),
                        cx,
                    ))),
                    window_min_size: Some(gpui::size(px(740.), px(480.))),
                    app_id: Some("dev.binoui.canopy.gpui".into()),
                    ..Default::default()
                },
                move |window, cx| {
                    window.set_window_title("Canopy");
                    cx.new(move |cx: &mut Context<Shell>| {
                        cx.spawn_in(window, async move |this, cx| {
                            while let Ok(()) = instance.readable().await {
                                let result = this.update_in(cx, |app, window, cx| {
                                    instance.get_ref().answer(
                                        |request| {
                                            window.activate_window();
                                            app.open_urls(&request.urls, cx)
                                        },
                                        |_, reply| {
                                            reply.send(Err(anyhow::anyhow!(
                                                "The session CLI requires the GTK browser."
                                            )))
                                        },
                                    )
                                });
                                match result {
                                    Err(_) => break,
                                    Ok(Err(error)) => eprintln!("Canopy: {error:#}"),
                                    Ok(Ok(())) => {}
                                }
                            }
                        })
                        .detach();
                        cx.observe_window_activation(window, |app, window, _| {
                            app.replication.foreground(window.is_window_active());
                        })
                        .detach();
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
                        let events = page.events.clone();
                        cx.spawn_in(window, async move |this, cx| {
                            while let Ok(event) = events.recv().await {
                                if this
                                    .update_in(cx, |app, win, cx| {
                                        if let Err(e) = app.observe(event, win, cx) {
                                            app.failure(e.to_string());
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
                        cx.spawn_in(window, async move |this, cx| {
                            while let Ok(frame) = frames.recv().await {
                                if this
                                    .update_in(cx, |app, win, cx| {
                                        if let Some(old) = app.frame.replace(frame) {
                                            let _ = win.drop_image(old.image);
                                        }
                                        cx.notify();
                                    })
                                    .is_err()
                                {
                                    return;
                                }
                            }
                            let _ = this.update_in(cx, |app, _, cx| {
                                app.failure(
                                    "Chromium stopped. Reopen this window to restore the tree."
                                        .into(),
                                );
                                cx.notify();
                            });
                        })
                        .detach();
                        let focus = cx.focus_handle();
                        focus.focus(window, cx);
                        let mut app = Shell {
                            focus,
                            search_engine,
                            theme,
                            blocking,
                            provider,
                            dir,
                            appearance: window.appearance(),
                            replication,
                            logins: logins::LoginsUi::new(),
                            login_panel: None,
                            sync_status: canopy::sync::Status::default(),
                            sync_message: None,
                            tree,
                            page,
                            tabs: chrome::Tab::all(&forest),
                            forest,
                            bookmarks,
                            column: Column::default(),
                            whole: false,
                            collapsed: false,
                            tab_scroll: gpui::ScrollHandle::new(),
                            page_scroll: gpui::ScrollHandle::new(),
                            result_scroll: gpui::ScrollHandle::new(),
                            help: false,
                            hide_cards: false,
                            mode: Mode::Read,
                            frame: None,
                            requested: (0, 0),
                            next_request: 0,
                            loading: None,
                            document: None,
                            error: None,
                            pointer: None,
                            pressed: false,
                        };
                        app.apply_theme(cx);
                        let ui = match &app.provider {
                            canopy::logins::provider::ConfiguredProvider::Helper(name) => {
                                logins::LoginsUi::with_helper(name, cx)
                                    .unwrap_or_else(|_| logins::LoginsUi::new())
                            }
                            _ => logins::LoginsUi::new(),
                        };
                        app.apply_provider(ui);
                        app.start_blocking(disconnected, cx);
                        cx.observe_window_appearance(window, |app, window, cx| {
                            app.appearance = window.appearance();
                            if app.theme == canopy::browser::ThemeMode::System {
                                app.apply_theme(cx);
                            }
                        })
                        .detach();
                        app.replication.foreground(true);
                        app.rebuild();
                        if request.urls.is_empty() {
                            app.navigate(Act::Resume, cx);
                        } else if let Err(error) = app.open_urls(&request.urls, cx) {
                            app.failure(error.to_string());
                        }
                        if app.loading.is_none() && app.error.is_none() {
                            app.open(Scope::Search(PaletteScope::NewTree), false, cx);
                        }
                        app
                    })
                },
            );
            cx.spawn(async move |_cx| {
                open.await.expect("open Canopy window");
            })
            .detach();
        });
    #[cfg(target_os = "linux")]
    canopy_gpui_probe::wait_for_atlas();
    Ok(())
}

fn prepare_profile(dir: &Path) -> Result<()> {
    ensure!(
        !dir.as_os_str().is_empty(),
        "Use a nonempty profile directory"
    );
    let mut profile = std::fs::DirBuilder::new();
    #[cfg(unix)]
    profile.mode(0o700);
    profile.recursive(true).create(dir)?;
    Ok(())
}

fn web_storage(dir: &Path) -> Result<PathBuf> {
    let web = dir.canonicalize()?.join("web");
    match std::fs::DirBuilder::new().mode(0o700).create(&web) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = web.symlink_metadata()?;
            ensure!(
                meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
                "Canopy needs a private directory at {}",
                web.display()
            );
        }
        result => result?,
    }
    Ok(web)
}

enum Mode {
    Read,
    Tab(TreeId),
    Row(VisitId),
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
    fn overlay(&self) -> bool {
        matches!(
            self,
            Self::Find(_)
                | Self::Reader(_)
                | Self::Edit { .. }
                | Self::Sync(_)
                | Self::Settings(_)
                | Self::Vault(_)
        )
    }
}

struct Load {
    id: u32,
    url: Url,
}

struct Failure {
    message: String,
    address: Option<Url>,
}

struct Shell {
    focus: FocusHandle,
    dir: PathBuf,
    provider: canopy::logins::provider::ConfiguredProvider,
    blocking: blocking::Blocking,
    theme: canopy::browser::ThemeMode,
    appearance: gpui::WindowAppearance,
    search_engine: SearchEngineStore,
    tree: Tree,
    replication: replication::Session,
    logins: logins::LoginsUi,
    login_panel: Option<chrome::passwords::Panel>,
    sync_status: canopy::sync::Status,
    sync_message: Option<String>,
    forest: ForestProjection,
    tabs: Vec<chrome::Tab>,
    bookmarks: Vec<Bookmark>,
    column: Column,
    mode: Mode,
    whole: bool,
    collapsed: bool,
    help: bool,
    hide_cards: bool,
    tab_scroll: gpui::ScrollHandle,
    page_scroll: gpui::ScrollHandle,
    result_scroll: gpui::ScrollHandle,
    page: Page,
    frame: Option<Update>,
    requested: (u32, u32),
    next_request: u32,
    loading: Option<Load>,
    document: Option<u32>,
    error: Option<Failure>,
    pointer: Option<Point<Pixels>>,
    pressed: bool,
}

impl Shell {
    fn open_urls(&mut self, urls: &[Url], cx: &mut Context<Self>) -> Result<()> {
        if let Some(&last) = self.tree.browser.add_roots(urls)?.last() {
            self.refresh()?;
            match &mut self.mode {
                Mode::Sync(form) => {
                    form.update_tab_count(self.forest.tabs().len());
                    cx.notify();
                }
                Mode::Settings(_) | Mode::Vault(_) => cx.notify(),
                _ => self.navigate(Act::Select(last), cx),
            }
        }
        Ok(())
    }

    fn current(&self) -> Option<&Visit> {
        self.forest.visit(self.forest.current()?)
    }

    fn active(&self) -> Option<&TreeSummary> {
        self.forest
            .tree(self.forest.tree_of(self.forest.current()?)?)
            .filter(|t| t.place.is_tab())
    }

    fn rebuild(&mut self) {
        self.column = self
            .active()
            .map(|t| Column::new(&self.forest, t.id, self.whole))
            .unwrap_or_default();
        if let Some(i) = self
            .column
            .rows
            .iter()
            .position(|row| Some(row.id) == self.forest.current())
        {
            self.page_scroll.scroll_to_item(i);
        }
        if let Some(t) = self.active()
            && let Some(i) = self.forest.tabs().iter().position(|tab| tab.id == t.id)
        {
            self.tab_scroll.scroll_to_item(i);
        }
    }

    fn refresh(&mut self) -> Result<()> {
        self.replication.engine.poke();
        self.refresh_from_store()
    }

    fn refresh_from_store(&mut self) -> Result<()> {
        let was = self.active().map(|t| t.id);
        self.forest = self.tree.forest()?;
        self.tabs = chrome::Tab::all(&self.forest);
        if self.active().map(|t| t.id) != was {
            self.whole = false;
        }
        self.rebuild();
        self.update_results()
    }

    fn update_results(&mut self) -> Result<()> {
        if let Mode::Find(p) = &mut self.mode {
            p.refresh(
                &self.tree.browser,
                &self.forest,
                &self.bookmarks,
                self.search_engine.get(),
            )?;
            self.result_scroll.scroll_to_top_of_item(0);
        }
        Ok(())
    }

    fn toggle_whole(&mut self, cx: &mut Context<Self>) {
        self.whole = !self.whole;
        self.mode = Mode::Read;
        self.rebuild();
        cx.notify();
    }

    fn change(&mut self, action: Change, cx: &mut Context<Self>) {
        if let Err(e) = self.apply(action, cx) {
            self.failure(e.to_string());
        }
        cx.notify();
    }

    fn apply_refresh(&mut self) -> Result<()> {
        self.bookmarks = self.tree.browser.bookmarks()?;
        self.refresh()
    }

    fn apply(&mut self, action: Change, cx: &mut Context<Self>) -> Result<()> {
        let landing = self.tree.change(&self.forest, action)?;
        self.apply_refresh()?;
        match landing {
            Landing::Unchanged => {}
            Landing::Restore(page) => self.navigate(Act::Select(page), cx),
            Landing::Start => {
                self.cancel();
                self.reset_logins();
                self.document = None;
                self.error = None;
                self.page.send("blank".into());
                self.open(Scope::Search(PaletteScope::NewTree), false, cx);
            }
        }
        Ok(())
    }

    fn location(&self) -> &str {
        if let Some(error) = &self.error {
            return error.address.as_ref().map_or("", Url::as_str);
        }
        self.loading
            .as_ref()
            .map(|load| load.url.as_str())
            .or_else(|| self.tree.location().map(Url::as_str))
            .unwrap_or("")
    }

    fn failure(&mut self, message: String) {
        self.tree.failed();
        self.reset_logins();
        self.document = None;
        self.error = Some(Failure {
            address: self.loading.take().map(|load| load.url),
            message,
        });
    }

    fn cancel(&mut self) {
        if self.loading.take().is_some() {
            self.page.send("stop".into());
            self.tree.failed();
        }
    }

    fn navigate(&mut self, act: Act, cx: &mut Context<Self>) {
        self.cancel();
        self.login_panel = None;
        self.mode = Mode::Read;
        match self.tree.act(act) {
            Ok(Some(url)) => {
                self.reset_logins();
                self.next_request += 1;
                self.page.send(format!("load {} {url}", self.next_request));
                self.loading = Some(Load {
                    id: self.next_request,
                    url,
                });
                self.error = None;
            }
            Ok(None) => {}
            Err(error) => self.failure(error.to_string()),
        }
        cx.notify();
    }

    fn observe(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let expected = self.loading.as_ref().map_or(0, |load| load.id);
        match event {
            Event::Commit {
                request,
                document,
                url,
            } if expected == request && (request != 0 || self.document.is_some()) => {
                let url = canopy::address::web_url(&url)?;
                self.tree.commit(request != 0, url)?;
                self.reset_logins();
                self.document = Some(document);
                self.loading = None;
                self.error = None;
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
            Event::Location {
                document,
                url,
                added,
            } if Some(document) == self.document && self.loading.is_none() => {
                if !self
                    .tree
                    .same_document(canopy::address::web_url(&url)?, added)?
                {
                    return Ok(());
                }
            }
            Event::Failed { request, code }
                if request == expected && (request != 0 || self.document.is_some()) =>
            {
                self.failure(format!(
                    "Chromium couldn't load this page ({code}). Try another address."
                ));
                window.set_window_title("Page unavailable · Canopy");
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.refresh()?;
        if let Some(row) = self.current() {
            window.set_window_title(&format!("{} · Canopy", row.label()));
        }
        Ok(())
    }

    fn open(&mut self, scope: Scope, address: bool, cx: &mut Context<Self>) {
        let value = if address {
            self.location().to_owned()
        } else {
            String::new()
        };
        self.mode = Mode::Find(Box::new(Palette::new(scope, value)));
        if let Err(e) = self.update_results() {
            self.failure(e.to_string());
        }
        cx.notify();
    }

    fn search(&mut self, address: bool, cx: &mut Context<Self>) {
        let scope = self
            .forest
            .current()
            .map_or(PaletteScope::NewTree, PaletteScope::From);
        self.open(Scope::Search(scope), address, cx);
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
        if let Err(e) = self.apply_refresh() {
            self.failure(e.to_string());
        }
        self.dismiss(cx);
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if let Mode::Edit { source, .. } = self.mode {
            self.open(source, false, cx);
        } else if self.document.is_none() && self.loading.is_none() && self.error.is_none() {
            self.open(Scope::Search(PaletteScope::NewTree), false, cx);
        } else {
            self.mode = Mode::Read;
            self.rebuild();
            cx.notify();
        }
    }

    fn choose(&mut self, index: usize, alt: bool, cx: &mut Context<Self>) {
        let Mode::Find(p) = &self.mode else { return };
        let Some((_, item)) = p.items.get(index) else {
            return;
        };
        if let PaletteItem::Saved { capture, .. } = item {
            match self.tree.browser.capture(*capture) {
                Ok(c) => self.mode = Mode::Reader(Box::new(c)),
                Err(e) => self.failure(e.to_string()),
            }
            cx.notify();
        } else if let Some(act) = p.action(&self.forest, item, alt) {
            self.navigate(act, cx);
        }
    }

    fn google(&mut self, cx: &mut Context<Self>) {
        if let Mode::Find(p) = &self.mode
            && let Some(act) = p.google()
        {
            self.navigate(act, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let key = k.key.as_str();
        let ctrl = k.modifiers.control || k.modifiers.platform;
        let shift = k.modifiers.shift;
        let alt = k.modifiers.alt;
        cx.notify();
        if ctrl && !alt && key == "q" {
            return window.remove_window();
        }
        if matches!(self.mode, Mode::Vault(_)) {
            if ctrl && key == "w" {
                return self.dismiss(cx);
            }
            return self.vault_key(event, cx);
        }
        if matches!(self.mode, Mode::Settings(_)) {
            if key == "escape" || (ctrl && key == "w") {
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
                return self.open(Scope::Search(PaletteScope::NewTree), false, cx);
            }
            (true, false, "h") => return self.open(Scope::History, false, cx),
            (true, false, "e") if shift => {
                if let Some(id) = self.forest.current() {
                    self.collapsed = false;
                    self.mode = Mode::Row(id);
                    self.rebuild();
                }
                return;
            }
            (true, false, "e") => return self.open(Scope::Trees, false, cx),
            (true, false, "w") if self.mode.overlay() => return self.dismiss(cx),
            (true, false, "w") if shift => {
                if let Some(t) = self.active() {
                    self.change(Change::Close(t.id), cx);
                }
                return;
            }
            (true, false, "w") => return self.change(Change::CloseBranch, cx),
            (true, false, "d")
                if self.current().is_some() && !matches!(self.mode, Mode::Edit { .. }) =>
            {
                return self.change(Change::Bookmark, cx);
            }
            (true, false, "k") if shift => {
                if let Some(id) = self.forest.current() {
                    self.change(Change::PinPage(id), cx);
                }
                return;
            }
            (true, false, "tab") => {
                let next = if shift {
                    self.tree
                        .browser
                        .previous_tree()
                        .map(|t| t.and_then(|id| self.forest.tree(id)).map(|t| t.last_visit))
                } else {
                    self.tree
                        .browser
                        .recent_pages(&self.forest, 1)
                        .map(|recent| {
                            self.forest
                                .current()
                                .and_then(|id| {
                                    Waiting::of_at(&self.forest, id)
                                        .pages()
                                        .first()
                                        .map(|p| p.id)
                                })
                                .or_else(|| recent.first().copied())
                        })
                };
                match next {
                    Ok(Some(id)) => self.navigate(Act::Select(id), cx),
                    Err(e) => self.failure(e.to_string()),
                    _ => {}
                }
                return;
            }
            (true, false, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") => {
                if let Some(t) = self.forest.tabs().get((key.as_bytes()[0] - b'1') as usize) {
                    self.navigate(Act::Select(t.last_visit), cx);
                }
                return;
            }
            (false, false, "escape") if !matches!(self.mode, Mode::Read) => {
                return self.dismiss(cx);
            }
            (false, false, "escape") if self.loading.is_some() => {
                self.cancel();
                return self.dismiss(cx);
            }
            (_, false, "f6") => {
                if matches!(self.mode, Mode::Tab(_)) {
                    self.dismiss(cx);
                } else if let Some(t) = self.active() {
                    self.mode = Mode::Tab(t.id);
                    self.collapsed = false;
                }
                return;
            }
            _ => {}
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
                return;
            }
            if matches!(key, "up" | "down" | "tab") {
                edit.step(key == "up" || (key == "tab" && shift));
                self.result_scroll.scroll_to_item(edit.index);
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
            if before != address.text()
                && let Err(e) = self.update_results()
            {
                self.failure(e.to_string());
            }
            return;
        }
        if self.mode.overlay() {
            return;
        }
        match (ctrl, alt, key) {
            (true, false, "r") | (_, false, "f5") => return self.navigate(Act::Reload, cx),
            (false, true, "left") => return self.navigate(Act::Back, cx),
            (false, true, "right") => return self.navigate(Act::Forward, cx),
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
        if ctrl || alt {
            return;
        }
        match self.mode {
            Mode::Row(id) => {
                if key == "enter" {
                    return self.navigate(Act::Select(id), cx);
                }
                if matches!(key, "up" | "down")
                    && let Some(i) = self.column.rows.iter().position(|row| row.id == id)
                {
                    let i = step(i, key == "up", self.column.rows.len());
                    self.mode = Mode::Row(self.column.rows[i].id);
                    self.page_scroll.scroll_to_item(i);
                }
            }
            Mode::Tab(id) => {
                let tabs = self.forest.tabs();
                if let Some(i) = tabs.iter().position(|t| t.id == id) {
                    if key == "enter" {
                        return self.navigate(Act::Select(tabs[i].last_visit), cx);
                    }
                    if matches!(key, "left" | "right" | "up" | "down") {
                        let i = step(i, matches!(key, "left" | "up"), tabs.len());
                        self.mode = Mode::Tab(tabs[i].id);
                        self.tab_scroll.scroll_to_item(i);
                    }
                }
            }
            Mode::Read if self.document.is_some() && self.loading.is_none() => {
                if let Some(input) = canopy_gpui_probe::key_input(k) {
                    if key == "enter" {
                        self.tree.page_press();
                    }
                    self.page.send(input);
                }
            }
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
        if self.forest.current().is_none()
            && self.error.is_none()
            && window.window_title() != "Canopy"
        {
            window.set_window_title("Canopy");
        }
        let c = chrome::colors(cx);
        let size = window.viewport_size();
        let side = if self.collapsed || (self.mode.overlay() && self.forest.tabs().is_empty()) {
            0.
        } else {
            RAIL
        };
        let w = (f32::from(size.width) - side).max(1.);
        let h = (f32::from(size.height) - BAR).max(1.);
        let target = (w.min(3840.) as u32, h.min(2160.) as u32);
        if target != self.requested {
            self.requested = target;
            self.page.send(format!("resize {} {}", target.0, target.1));
        }
        let frame = self.frame.as_ref();
        let (fw, fh) = frame.map_or(target, |f| f.size);
        let local = move |p: Point<Pixels>| {
            (
                (f32::from(p.x) - side) * fw as f32 / w,
                (f32::from(p.y) - BAR) * fh as f32 / h,
            )
        };
        let mut surface = div()
            .absolute()
            .top(px(BAR))
            .left(px(side))
            .w(px(w))
            .h(px(h))
            .overflow_hidden()
            .bg(rgb(c.bg));
        if self.mode.overlay() {
            surface = surface.child(self.overlay(cx));
        } else if self.document.is_some() && self.loading.is_none() {
            surface = surface
                .children(
                    frame.map(|f| img(f.image.clone()).size_full().object_fit(ObjectFit::Fill)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.mode = Mode::Read;
                        this.login_panel = None;
                        this.pressed = true;
                        this.tree.page_press();
                        let (x, y) = local(event.position);
                        this.page.send(format!("down {x} {y}"));
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, _| {
                    if this.pointer != Some(event.position) {
                        this.pointer = Some(event.position);
                        let (x, y) = local(event.position);
                        this.page.send(format!("move {x} {y}"));
                    }
                }))
                .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, _| {
                    let (x, y) = local(event.position);
                    let delta = f32::from(event.delta.pixel_delta(px(40.)).y);
                    this.page.send(format!("scroll {x} {y} {delta}"));
                }));
        } else {
            let (headline, hint) = if let Some(error) = &self.error {
                ("Page unavailable", error.message.as_str())
            } else if self.loading.is_some() {
                ("Opening page…", "")
            } else if !self.forest.tabs().is_empty() {
                (
                    "Choose a saved page",
                    "Select a branch in the sidebar to reopen it.",
                )
            } else {
                ("Start your first tree", "Open Search to enter an address.")
            };
            surface = surface
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .px_6()
                .child(
                    div()
                        .text_2xl()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(headline),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(c.muted))
                        .child(hint.to_owned()),
                )
                .child(
                    div()
                        .id("focus")
                        .mt_3()
                        .px_4()
                        .py_2()
                        .rounded_lg()
                        .text_sm()
                        .bg(rgb(c.active))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(c.hover)))
                        .child("Enter address    Ctrl + L")
                        .on_click(cx.listener(|this, _, _, cx| this.search(false, cx))),
                );
        }
        div()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .font_family("Inter Variable")
            .text_size(px(12.5))
            .text_color(rgb(c.text))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, _, _| {
                    if this.pressed {
                        this.pressed = false;
                        let (x, y) = local(event.position);
                        this.page.send(format!("up {x} {y}"));
                    }
                }),
            )
            .when(side > 0., |s| {
                s.child(self.rail(f32::from(size.height), cx))
            })
            .child(self.toolbar(side, cx))
            .child(surface)
            .children(self.login_popup(cx))
    }
}
