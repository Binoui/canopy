use super::*;
use crate::app::column::Hide;
use crate::app::devtools::InspectAt;
use canopy::{address::web_url, browser::NavigationTarget, layout::Entry};
use canopy_desktop::page::MenuTarget;

mod share;

/// How far a menu stays from the right and bottom edges of its window.
const EDGE: f32 = GUTTER + 2.;
const DOWNLOAD_HEIGHT: f32 = 48.;

pub(crate) struct Menu {
    position: (f32, f32),
    items: Vec<(String, Action)>,
    dividers: Vec<usize>,
    selected: usize,
    scroll: gpui::ScrollHandle,
    share: Option<share::Share>,
}

#[derive(Clone, Copy, PartialEq)]
struct DownloadKey {
    generation: u64,
    id: u32,
}

enum Action {
    Copy(String),
    CopySelection,
    Bookmark(Url),
    Pin(PinEdit),
    SavedAddress(Url),
    GroupPins(TreeId, TreeId),
    Cancel,
    Preview(PinKey),
    SessionOptions(TreeId, Point<Pixels>),
    Share(Url),
    Email(Url),
    PlaceLink(VisitId, Url, panes::Placement),
    Paste,
    Open(Url, NavigationTarget),
    Queue(Url),
    Float(Act),
    Third(Act),
    Download(Url),
    Downloads(VisitId),
    CancelDownload(DownloadKey, String),
    File(PathBuf),
    Folder(PathBuf),
    Select(VisitId),
    Rename(SidebarItem),
    Hide(VisitId, Hide),
    Restore(VisitId),
    Place(VisitId, panes::Placement),
    NewPage(Scope),
    Create(Scope, native::Create),
    NewSession(TreeId),
    RenameGroup(TreeId),
    Ungroup(TreeId),
    KeepSession(canopy::browser::SessionId, bool),
    MoveTree(TreeId, Option<TreeId>),
    MoveBranch(VisitId, TreeId),
    TreeOptions(TreeId, Point<Pixels>),
    BranchOptions(VisitId, Point<Pixels>),
    Change(Change),
    Back,
    Forward,
    Reload,
    Inspect(devtools::InspectTarget, InspectAt),
    Find,
    Zoom(i32),
    MutePage(VisitId),
    MuteTree(TreeId),
    PrivateWindow,
    Settings,
    Sync,
    Pane(panes::PaneAction),
}

impl Menu {
    fn new(x: f32, y: f32) -> Self {
        Self {
            position: (x, y),
            items: Vec::new(),
            dividers: Vec::new(),
            selected: 0,
            scroll: gpui::ScrollHandle::new(),
            share: None,
        }
    }

    fn add(&mut self, title: impl Into<String>, action: Action) {
        self.items.push((title.into(), action));
    }

    fn is_downloads(&self) -> bool {
        matches!(
            self.items.first(),
            Some((_, Action::CancelDownload(..) | Action::File(_)))
        )
    }

    fn active_downloads(&self) -> usize {
        self.items
            .iter()
            .take_while(|(_, action)| matches!(action, Action::CancelDownload(..)))
            .count()
    }

    fn set_active_downloads(&mut self, page: &mut recovery::Connection) {
        let generation = page.generation;
        let active = self.active_downloads();
        let previous = self.items.len();
        let selected = match self.items.get(self.selected) {
            Some((_, Action::CancelDownload(key, _))) => Some(*key),
            _ => None,
        };
        let rows = page
            .run()
            .into_iter()
            .flat_map(|run| run.transfers.rows())
            .map(|(id, name, progress)| {
                (
                    name.to_owned(),
                    Action::CancelDownload(DownloadKey { generation, id }, progress),
                )
            });
        self.items.splice(..active, rows);
        let next = match selected {
            None if previous == 0 => 0,
            Some(key) => self.items.iter().position(|(_, action)| {
                matches!(action, Action::CancelDownload(other, _) if key == *other)
            }).unwrap_or(self.selected),
            None => self.selected - active + self.active_downloads(),
        };
        self.selected = next.min(self.items.len().saturating_sub(1));
    }

    fn divider(&mut self) {
        if !self.items.is_empty() {
            self.dividers.push(self.items.len());
        }
    }
}

impl Shell {
    fn muted(&self) -> bool {
        self.forest
            .current()
            .is_some_and(|id| self.mute.is_visit_muted(id, self.forest.tree_of(id)))
    }

    pub(crate) fn apply_mute(&mut self) {
        let previous = std::mem::take(&mut self.tree.audible);
        for live in &self.live_pages {
            let visit = live.committed.visit;
            let muted = self.unseen(live.document).is_some()
                || self.mute.is_visit_muted(visit, self.forest.tree_of(visit));
            if live.playing && !muted {
                self.tree.audible.insert(visit);
            }
            self.page
                .send(format!("mute {} {}", live.document, u8::from(muted)));
        }
        if previous != self.tree.audible {
            self.rebuild();
        }
    }

    pub(super) fn toggle_mute(&mut self, tree: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.forest.current() {
            if tree {
                if let Some(t) = self.forest.tree_of(id) {
                    self.toggle_tree(t, cx);
                }
            } else {
                self.toggle_page(id, cx);
            }
        }
    }

    fn toggle_page(&mut self, id: VisitId, cx: &mut Context<Self>) {
        let tree = self.forest.tree_of(id);
        self.mute
            .set_visit_muted(id, tree, !self.mute.is_visit_muted(id, tree));
        self.apply_mute();
        cx.notify();
    }

    fn toggle_tree(&mut self, id: TreeId, cx: &mut Context<Self>) {
        self.mute
            .set_tree_muted(id, &self.forest, !self.mute.is_tree_muted(id));
        self.apply_mute();
        cx.notify();
    }

    fn page_items(&self, menu: &mut Menu, id: VisitId) {
        let scope = Scope::Search(PaletteScope::From(id));
        menu.add("Add note", Action::Create(scope, native::Create::Note));
        if !self.is_private() {
            menu.add("Add image…", Action::Create(scope, native::Create::Image));
        }
        if self.is_native(id) {
            return;
        }
        let tree = self.forest.tree_of(id);
        menu.add(
            if self.mute.is_visit_muted(id, tree) {
                "Unmute page"
            } else {
                "Mute page"
            },
            Action::MutePage(id),
        );
        if let Some(tree) = tree {
            menu.add(
                if self.mute.is_tree_muted(tree) {
                    "Unmute tree"
                } else {
                    "Mute tree"
                },
                Action::MuteTree(tree),
            );
        }
        if !self.is_private() {
            menu.add("Downloads", Action::Downloads(id));
        }
    }

    fn site_pin_item(&self, menu: &mut Menu, page: &Visit) {
        if !self.is_private() && self.loading.is_none() {
            let (title, edit) = self.pins.toggle(Pin::Site(Site::new(
                page.url.clone(),
                page.label().into(),
                Some(page.id),
            )));
            menu.add(title, Action::Pin(edit));
        }
    }

    pub(super) fn bookmark_menu(
        &mut self,
        home: &Url,
        title: &str,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let mut menu = Menu::new(at.x.into(), at.y.into());
        let anchor = self
            .focused_page()
            .filter(|page| page.url == *home)
            .map(|p| p.id);
        let (label, edit) =
            self.pins
                .toggle(Pin::Site(Site::new(home.clone(), title.into(), anchor)));
        menu.add(label, Action::Pin(edit));
        self.menu = Some(menu);
        cx.notify();
    }

    pub(super) fn pin_menu(&mut self, key: &PinKey, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.pins.index(key).is_none() {
            return;
        }
        self.hide_pin_preview();
        let mut menu = Menu::new(at.x.into(), at.y.into());
        match key {
            Pin::Site(home) => menu.add("Open saved address", Action::SavedAddress(home.clone())),
            Pin::Scope(scope) => {
                if scope
                    .title(&self.forest, &self.organization.layout)
                    .is_some()
                {
                    menu.add("Preview", Action::Preview(key.clone()));
                }
                match *scope {
                    PinScope::Tree(id)
                        if self.forest.tree(id).is_some_and(|t| t.place.is_tab()) =>
                    {
                        menu.add("Tree options…", Action::TreeOptions(id, at));
                        if self.organization.layout.group(id).is_some() {
                            menu.add("Session options…", Action::SessionOptions(id, at));
                        }
                    }
                    PinScope::Session(id) => {
                        if let Some(group) = self.organization.layout.session(id)
                            && let Some(&member) = group.trees.iter().find(|&&tree| {
                                self.forest.tree(tree).is_some_and(|t| t.place.is_tab())
                            })
                        {
                            menu.add("Session options…", Action::SessionOptions(member, at));
                        }
                    }
                    _ => {}
                }
            }
        }
        for (step, label) in [(-1, "Move left"), (1, "Move right")] {
            if let Some(edit) = self.pins.movement(key, step) {
                menu.add(label, Action::Pin(edit));
            }
        }
        menu.divider();
        menu.add("Unpin", Action::Pin(PinEdit::Remove(key.clone())));
        self.menu = Some(menu);
        cx.notify();
    }

    pub(in crate::app) fn offer_pin_group(
        &mut self,
        source: TreeId,
        target: TreeId,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let mut menu = Menu::new(at.x.into(), at.y.into());
        if self
            .pins
            .can_group(&self.forest, &self.organization.layout, source, target)
        {
            menu.add(
                "Group both in a pinned session",
                Action::GroupPins(source, target),
            );
        }
        let scope = PinScope::Tree(source);
        if !self.pins.contains(scope) {
            menu.add(
                "Pin separately",
                Action::Pin(PinEdit::Add(Pin::Scope(scope))),
            );
        }
        if menu.items.is_empty() {
            return;
        }
        menu.selected = menu.items.len();
        menu.add("Cancel", Action::Cancel);
        self.menu = Some(menu);
        cx.notify();
    }

    /// Where a menu hangs from the last button in the bar.
    pub(super) fn menu_corner(&self) -> (f32, f32) {
        (f32::from(self.main_page_bounds.right()) - 250., BAR - 4.)
    }

    pub(super) fn toolbar_menu(&mut self, cx: &mut Context<Self>) {
        let (x, y) = self.menu_corner();
        self.show_toolbar_menu(Menu::new(x, y), cx);
    }

    pub(crate) fn pane_menu(
        &mut self,
        rect: Bounds<Pixels>,
        actions: &[panes::PaneAction],
        cx: &mut Context<Self>,
    ) {
        let mut menu = Menu::new(
            f32::from(rect.right()) - 250.,
            f32::from(rect.top()) + BAR - 4.,
        );
        for &action in actions {
            menu.add(action.label().1, Action::Pane(action));
        }
        menu.divider();
        if let Some(page) = self.focused_page() {
            self.page_items(&mut menu, page.id);
            menu.divider();
        }
        self.show_toolbar_menu(menu, cx);
    }

    fn show_toolbar_menu(&mut self, mut menu: Menu, cx: &mut Context<Self>) {
        if let Some(page) = self.focused_page() {
            let pinned = self.forest.standing(page.id) == Some(Standing::Pinned);
            let saved = self.bookmarks.iter().any(|b| b.url == page.url);
            menu.add(
                if pinned { "Unpin page" } else { "Pin page" },
                Action::Change(Change::PinPage(page.id)),
            );
            if !self.is_private() && !self.is_native(page.id) {
                menu.add(
                    if saved {
                        "Remove bookmark"
                    } else {
                        "Bookmark page"
                    },
                    Action::Change(Change::Bookmark(page.id)),
                );
                self.site_pin_item(&mut menu, page);
            }
            if let Some(target) = self.inspect_target() {
                menu.add(
                    "Developer tools    F12",
                    Action::Inspect(target, InspectAt::Page),
                );
            }
            menu.divider();
        }
        if self.is_private() {
            menu.add(
                "New private tree",
                Action::NewPage(Scope::Search(PaletteScope::NewTree)),
            );
        } else {
            menu.add("Settings", Action::Settings);
            menu.add("Sync", Action::Sync);
            menu.add("Private window    Ctrl+Shift+N", Action::PrivateWindow);
        }
        self.menu = Some(menu);
        cx.notify();
    }

    pub(super) fn rail_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.pending_page = None;
        let mut menu = Menu::new(at.x.into(), at.y.into());
        menu.add(
            "New tree",
            Action::NewPage(Scope::Search(PaletteScope::NewTree)),
        );
        if let Some(tree) = self.active() {
            menu.add("New branch", Action::NewPage(Scope::Branch(tree.id)));
        }
        menu.divider();
        menu.add("New session", Action::NewPage(Scope::NewSession));
        if !self.is_private() {
            menu.add("Private window    Ctrl+Shift+N", Action::PrivateWindow);
        }
        self.menu = Some(menu);
        cx.notify();
    }

    pub(super) fn group_menu(&mut self, member: TreeId, at: Point<Pixels>, cx: &mut Context<Self>) {
        let mut menu = Menu::new(at.x.into(), at.y.into());
        menu.add("New branch", Action::NewPage(Scope::Branch(member)));
        menu.add(
            "New tree in session",
            Action::NewPage(Scope::InSession(member)),
        );
        menu.divider();
        menu.add("Rename session", Action::RenameGroup(member));
        menu.add("Ungroup", Action::Ungroup(member));
        if !self.is_private()
            && let Some(group) = self.organization.layout.group(member)
        {
            let (label, edit) = self.pins.toggle(Pin::Scope(PinScope::Session(group.id)));
            menu.add(label, Action::Pin(edit));
        }
        if let Some(group) = self.organization.layout.group(member)
            && let Ok(pins) = self.tree.browser.offline_sessions()
        {
            let keep = !pins.contains(&group.id);
            menu.add(
                if keep {
                    "Keep session images offline"
                } else {
                    "Stop keeping session images offline"
                },
                Action::KeepSession(group.id, keep),
            );
        }
        self.menu = Some(menu);
        cx.notify();
    }

    fn membership_actions(&self, menu: &mut Menu, tree: TreeId) {
        menu.divider();
        menu.add("New branch", Action::NewPage(Scope::Branch(tree)));
        if self.organization.layout.group(tree).is_some() {
            menu.add("Remove from session", Action::MoveTree(tree, None));
        } else {
            menu.add("New session with this tree", Action::NewSession(tree));
        }
        for entry in self.organization.layout.rows(&self.forest) {
            if let Entry::Group(g) = entry
                && !g.trees.contains(&tree)
            {
                menu.add(
                    format!("Move tree to {}", g.title),
                    Action::MoveTree(tree, Some(g.trees[0])),
                );
            }
        }
    }

    pub(in crate::app) fn tree_menu(
        &mut self,
        id: TreeId,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.mode.overlay() || self.loading.is_some() {
            return;
        }
        if self.forest.tree(id).is_none() {
            return;
        }
        let mut menu = Menu::new(at.x.into(), at.y.into());
        menu.add("Rename tree", Action::Rename(SidebarItem::Tree(id)));
        self.membership_actions(&mut menu, id);
        menu.divider();
        if !self.is_private() {
            let (label, edit) = self.pins.toggle(Pin::Scope(PinScope::Tree(id)));
            menu.add(label, Action::Pin(edit));
        }
        menu.add(
            if self.mute.is_tree_muted(id) {
                "Unmute tree"
            } else {
                "Mute tree"
            },
            Action::MuteTree(id),
        );
        menu.divider();
        menu.add("Close tree", Action::Change(Change::Close(id)));
        self.menu = Some(menu);
        cx.notify();
    }

    pub(in crate::app) fn hidden_menu(&mut self, cx: &mut Context<Self>) {
        let Some(tree) = self.active() else { return };
        let mut menu = Menu::new(8., self.sidebar_scroll.bounds().bottom().into());
        for (id, how) in self.organization.hidden(&self.forest, tree.id) {
            let kind = match how {
                Hide::Page => "page",
                Hide::Branch => "branch",
            };
            menu.add(
                format!("Restore {kind} · {}", self.page_label(id)),
                Action::Restore(id),
            );
        }
        if menu.items.is_empty() {
            self.notice("No hidden pages in this tree.".into());
        } else {
            self.menu = Some(menu);
        }
        cx.notify();
    }

    pub(crate) fn sidebar_menu(
        &mut self,
        id: VisitId,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.mode.overlay() || self.loading.is_some() {
            return;
        }
        let Some(v) = self.forest.visit(id) else {
            return;
        };
        self.pending_page = None;
        let mut menu = Menu::new(position.x.into(), position.y.into());
        menu.add("Rename", Action::Rename(SidebarItem::Page(id)));
        menu.add("Hide page", Action::Hide(id, Hide::Page));
        menu.divider();
        menu.add("Open", Action::Select(id));
        if self.panes.enabled && self.forest.tree_of(id) == self.active().map(|t| t.id) {
            menu.add("Open on left", Action::Place(id, panes::Placement::Left));
            menu.add("Open on right", Action::Place(id, panes::Placement::Right));
            if self.forest.current() != Some(id) {
                menu.add("Float in Canopy", Action::Float(Act::Select(id)));
                if self.can_add_third() && self.other_visit() != Some(id) {
                    menu.add("Add third pane", Action::Third(Act::Select(id)));
                }
            }
        }
        if let Some(tree) = self.forest.tree_of(id) {
            self.membership_actions(&mut menu, tree);
            menu.add("Tree options…", Action::TreeOptions(tree, position));
            if id != tree.root() && self.organization.tabs(tree).len() > 1 {
                menu.add("Detach tab", Action::Change(Change::MoveTab(id)));
                if self.forest.tabs().iter().any(|t| {
                    self.organization
                        .branch_to_move(&self.forest, id, Some(t.id))
                        .is_some()
                }) {
                    menu.add(
                        "Move branch into tree…",
                        Action::BranchOptions(id, position),
                    );
                }
            }
        }
        menu.divider();
        if !self.is_native(id) {
            menu.add("Copy address", Action::Copy(v.url.to_string()));
        }
        menu.add(
            if self.forest.standing(id) == Some(Standing::Pinned) {
                "Unpin page"
            } else {
                "Pin page"
            },
            Action::Change(Change::PinPage(id)),
        );
        if !self.is_native(id) {
            self.site_pin_item(&mut menu, v);
        }
        menu.divider();
        self.page_items(&mut menu, id);
        self.menu = Some(menu);
        cx.notify();
    }

    pub(super) fn playing_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let mut hidden = self.live_pages.iter().rev().filter(|p| {
            Some(p.document) != self.document && self.tree.audible.contains(&p.committed.visit)
        });
        let visit = hidden.next()?.committed.visit;
        let n = 1 + hidden.count();
        let voice = colors(cx).voice;
        Some(
            button("playing", cx, move |s, cx| {
                s.navigate(Act::Select(visit), cx)
            })
            .h(px(26.))
            .px_2()
            .gap_1()
            .child(icon("speaker", 16., voice))
            .text_color(rgb(voice))
            .child(if n == 1 {
                "Playing".into()
            } else {
                format!("Playing {n}")
            }),
        )
    }

    pub(super) fn sound_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let muted = self.muted();
        (self.document.is_some()
            && (muted
                || self
                    .forest
                    .current()
                    .is_some_and(|v| self.tree.audible.contains(&v))))
        .then(|| {
            button("sound", cx, |s, cx| s.toggle_mute(false, cx))
                .h(px(26.))
                .px_2()
                .text_color(rgb(colors(cx).ink))
                .child(if muted { "Unmute" } else { "Mute" })
        })
    }

    pub(crate) fn show_menu(&mut self, x: f32, y: f32, target: MenuTarget, at: InspectAt) {
        let MenuTarget {
            link,
            image,
            selection,
            editable,
        } = target;
        let Some(id) = self.focused_page().map(|page| page.id) else {
            return;
        };
        let reference = self.page_input() != self.document;
        let mut inspect = self.inspect_target();
        let mut add_inspect = |menu: &mut Menu| {
            if let Some(target) = inspect.take() {
                let label = match at {
                    InspectAt::Page => "Developer tools    F12",
                    InspectAt::Element { .. } => "Inspect element",
                };
                menu.add(label, Action::Inspect(target, at));
            }
        };
        self.mode = Mode::Read;
        self.login_panel = None;
        self.focus_page();
        let mut menu = Menu::new(x + self.panes.offset.0, y + self.panes.offset.1);
        if selection {
            menu.add("Copy", Action::CopySelection);
        }
        if editable {
            menu.add("Paste", Action::Paste);
        }
        if let Ok(url) = web_url(&link) {
            menu.divider();
            menu.add(
                "Open link in a new tab",
                Action::Open(url.clone(), NavigationTarget::ChildOf(id)),
            );
            menu.add(
                "Open link in a standalone tab",
                Action::Open(url.clone(), NavigationTarget::Root),
            );
            if self.panes.enabled {
                let place = |target| Action::PlaceLink(id, url.clone(), target);
                menu.add("Open beside", place(self.beside_target()));
                menu.add("Float in Canopy", place(panes::Placement::Float));
                menu.add("Open link in a new window", place(panes::Placement::Window));
                if self.can_add_third() {
                    menu.add(
                        "Add third pane",
                        Action::Third(Act::Go(url.clone(), NavigationTarget::ChildOf(id))),
                    );
                }
            }
            menu.divider();
            menu.add("Read later", Action::Queue(url.clone()));
            add_inspect(&mut menu);
            if !self.is_private() {
                menu.add("Bookmark link", Action::Bookmark(url.clone()));
                menu.divider();
                menu.add("Share link…", Action::Share(url.clone()));
            }
            menu.add("Copy link address", Action::Copy(link));
            if !reference {
                menu.add("Download linked file", Action::Download(url));
            }
        }
        if let Ok(url) = web_url(&image) {
            menu.divider();
            menu.add(
                "Open image in a standalone tab",
                Action::Open(url.clone(), NavigationTarget::Root),
            );
            add_inspect(&mut menu);
            menu.add("Copy image address", Action::Copy(image));
            if !reference {
                menu.add("Save image", Action::Download(url));
            }
        }
        if menu.items.is_empty() && !reference {
            menu.add("Back", Action::Back);
            menu.add("Forward", Action::Forward);
            menu.add("Reload", Action::Reload);
            menu.add("Copy address", Action::Copy(self.location().to_owned()));
            if let Some(page) = self.forest.visit(id) {
                self.site_pin_item(&mut menu, page);
            }
            add_inspect(&mut menu);
            menu.add("Find in page", Action::Find);
            menu.add("Make page larger", Action::Zoom(1));
            menu.add("Make page smaller", Action::Zoom(-1));
            menu.add("Reset page size", Action::Zoom(0));
            self.page_items(&mut menu, id);
        }
        add_inspect(&mut menu);
        if !menu.items.is_empty() {
            self.menu = Some(menu);
        }
    }

    pub(crate) fn open_downloads(&mut self, cx: &mut Context<Self>) {
        self.show_downloads(self.forest.current(), self.menu_corner(), cx);
    }

    pub(crate) fn refresh_downloads(&mut self) {
        if let Some(menu) = self.menu.as_mut().filter(|m| m.is_downloads()) {
            menu.set_active_downloads(&mut self.page);
            if menu.items.is_empty() {
                self.menu = None;
            }
        }
    }

    fn cancel_download(&mut self, key: DownloadKey, cx: &mut Context<Self>) {
        if self.page.generation == key.generation {
            self.menu = None;
            cx.notify();
            self.page.send(format!("cancel-download {}", key.id));
        }
    }

    fn show_downloads(&mut self, id: Option<VisitId>, (x, y): (f32, f32), cx: &mut Context<Self>) {
        if self.is_private() && !self.page.downloading() {
            self.notice("Private downloads stay on this device without a history entry.".into());
            return cx.notify();
        }
        let mut menu = Menu::new(x, y);
        menu.set_active_downloads(&mut self.page);
        match self.tree.browser.downloads() {
            Ok(files) => {
                for file in files.into_iter().rev().filter(|d| Some(d.visit) == id) {
                    let when =
                        canopy::days::Civil::at(file.saved_at, &canopy::days::Transitions::UTC);
                    let status = if file.path.is_file() {
                        format!("{} bytes", file.size)
                    } else {
                        "Moved or deleted".into()
                    };
                    menu.add(file.name(), Action::File(file.path.clone()));
                    menu.add(
                        format!("{} · {} {} UTC", status, when.date(), when.clock()),
                        Action::Folder(file.path),
                    );
                }
                if menu.items.is_empty() {
                    self.notice("No downloads from this page".into());
                }
            }
            Err(e) => self.notice(e.to_string()),
        }
        if !menu.items.is_empty() {
            self.menu = Some(menu);
        }
        cx.notify();
    }

    fn run_item(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(mut menu) = self.menu.take() else {
            return;
        };
        if index >= menu.items.len()
            || (self.loading.is_some()
                && !matches!(
                    menu.items[index].1,
                    Action::CancelDownload(..)
                        | Action::Pane(_)
                        | Action::Inspect(..)
                        | Action::PrivateWindow
                        | Action::Settings
                        | Action::Sync
                        | Action::Pin(_)
                        | Action::SavedAddress(_)
                ))
        {
            return;
        }
        match menu.items.swap_remove(index).1 {
            Action::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Action::PlaceLink(parent, url, target) => self.place_link(parent, url, target, cx),
            Action::Share(url) => self.menu = Some(Menu::share(url)),
            Action::Email(url) => self.email_link(url, cx),
            Action::Pin(edit) => self.edit_pin(edit, cx),
            Action::SavedAddress(home) => self.open_pin(&Pin::Site(home), true, cx),
            Action::Preview(key) => self.show_pin_preview(key, cx),
            Action::GroupPins(source, target) => self.group_pinned_trees(source, target, cx),
            Action::Cancel => {}
            Action::SessionOptions(member, at) => self.group_menu(member, at, cx),
            Action::Bookmark(url) => {
                if self.bookmarks.iter().any(|b| b.url == url) {
                    self.notice("Link already bookmarked.".into());
                } else {
                    match self
                        .tree
                        .save(&self.forest, Draft::Bookmark, url.as_str())
                        .and_then(|_| self.apply_refresh(cx))
                    {
                        Ok(()) => self.notice("Link bookmarked.".into()),
                        Err(e) => self.notice(e.to_string()),
                    }
                }
            }
            Action::CopySelection => self.edit_page("c", false, cx),
            Action::Paste => self.edit_page("v", false, cx),
            Action::Open(url, NavigationTarget::ChildOf(parent)) => {
                self.page_command(Act::NewChild(url, parent), cx);
            }
            Action::Open(url, target) => self.navigate(Act::Go(url, target), cx),
            Action::Download(url) => self.page.send(format!("download {url}")),
            Action::Float(act) => self.float_page(act, cx),
            Action::Third(act) => self.add_pane(act, cx),
            Action::Queue(url) => {
                let result = if self.page_input() != self.document
                    && let Some(r) = &self.panes.reference
                {
                    r.page.view.queue(&mut self.tree.browser, url, "")
                } else {
                    self.tree.queue(url)
                };
                if let Err(e) = result.and_then(|visit| self.queued(visit, false, cx)) {
                    self.notice(e.to_string());
                }
            }
            Action::Downloads(id) => self.show_downloads(Some(id), menu.position, cx),
            Action::CancelDownload(key, _) => self.cancel_download(key, cx),
            Action::Pane(action) => action.run(self, cx),
            Action::PrivateWindow => self.open_private(cx),
            Action::Settings => self.open_settings(cx),
            Action::Sync => self.open_sync(cx),
            Action::Select(id) => self.select_page(id, false, cx),
            Action::Rename(item) => self.rename_sidebar(item, cx),
            Action::Hide(id, how) => self.hide_item(id, how, cx),
            Action::Restore(id) => {
                if let Some(tree) = self.forest.tree_of(id) {
                    self.organize(None, cx, |o| o.restore(tree, id));
                }
            }
            Action::Place(id, side) => self.place(id, side, cx),
            Action::Create(scope, action) => self.create_native(scope, action, cx),
            Action::NewPage(scope) => self.open(scope, false, cx),
            Action::NewSession(id) => self.group_tree(id, cx),
            Action::KeepSession(session, keep) => {
                match self.tree.browser.keep_session_images(session, keep) {
                    Ok(()) => self.replication.poke(),
                    Err(error) => self.notice(error.to_string()),
                }
            }
            Action::RenameGroup(id) => self.rename_group(id, cx),
            Action::Ungroup(id) => {
                self.organize(Some("Session ungrouped"), cx, |o| o.layout.ungroup(id))
            }
            Action::MoveTree(id, to) => self.move_tree(id, to, cx),
            Action::MoveBranch(page, to) => self.move_branch(page, Some(to), None, cx),
            Action::TreeOptions(id, at) => self.tree_menu(id, at, cx),
            Action::BranchOptions(head, at) => {
                let mut menu = Menu::new(at.x.into(), at.y.into());
                for tree in self.forest.tabs() {
                    if self
                        .organization
                        .branch_to_move(&self.forest, head, Some(tree.id))
                        .is_some()
                    {
                        menu.add(tree.title.clone(), Action::MoveBranch(head, tree.id));
                    }
                }
                self.menu = Some(menu);
            }
            Action::Change(action) => self.change(action, cx),
            Action::File(path) if path.is_file() => cx.open_with_system(&path),
            Action::File(_) => self.notice("This file was moved or deleted".into()),
            Action::Folder(path) => {
                if let Some(dir) = path.parent().filter(|dir| dir.is_dir()) {
                    cx.open_with_system(dir);
                } else {
                    self.notice("This folder was moved or deleted".into());
                }
            }
            Action::Back => self.navigate(Act::Back, cx),
            Action::Forward => self.navigate(Act::Forward, cx),
            Action::Reload => self.navigate(Act::Reload, cx),
            Action::Inspect(target, at) => self.open_inspector(target, at, cx),
            Action::Find => self.open_find(cx),
            Action::Zoom(step) => self.zoom(step, cx),
            Action::MutePage(id) => self.toggle_page(id, cx),
            Action::MuteTree(id) => self.toggle_tree(id, cx),
        }
        cx.notify();
    }

    pub(crate) fn menu_key(&mut self, key: &str, modified: bool, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.menu.as_mut() else {
            return false;
        };
        let selected = m.selected;
        match key {
            "up" | "down" => m.selected = step(selected, key == "up", m.items.len()),
            "tab" if m.share.is_some() => m.selected = (selected + 1) % m.items.len(),
            _ if !modified && m.share.is_none() && key.len() == 1 => {
                if let Some(i) = (1..=m.items.len())
                    .map(|step| (selected + step) % m.items.len())
                    .find(|&i| m.items[i].0.to_lowercase().starts_with(key))
                {
                    m.selected = i;
                }
            }
            "home" => m.selected = 0,
            "end" => m.selected = m.items.len() - 1,
            "enter" | "space" => {
                self.run_item(selected, cx);
                return true;
            }
            _ if m.share.is_some() && key != "escape" => return true,
            _ => {
                self.menu = None;
                return key == "escape";
            }
        }
        m.scroll
            .scroll_to_item(m.selected + usize::from(m.share.is_some()));
        true
    }

    pub(crate) fn context_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let menu = self.menu.as_ref()?;
        let detached = self.detached_focused()
            || (self.has_window_reference() && self.focused_reference().is_some());
        if self.is_detached(window) != detached {
            return None;
        }
        let size = window.viewport_size();
        let c = colors(cx);
        let grouping = match menu.items.first() {
            Some((_, Action::GroupPins(source, target))) => self
                .forest
                .tree(*source)
                .zip(self.forest.tree(*target))
                .map(|(a, b)| format!("{} + {}", a.title, b.title)),
            _ => None,
        };
        let width: f32 = if menu.share.is_some() {
            288.
        } else if menu.is_downloads() || grouping.is_some() {
            360.
        } else {
            248.
        };
        let width = width.min(f32::from(size.width));
        let height = (menu.active_downloads() as f32 * (DOWNLOAD_HEIGHT - 30.)
            + menu.items.len() as f32 * 30.
            + menu.dividers.len() as f32 * 9.
            + 14.
            + if grouping.is_some() { 30. } else { 0. })
        .min(f32::from(size.height));
        let (x, y) = menu.position;
        let x = x.min(f32::from(size.width) - width - EDGE).max(0.);
        let y = y.min(f32::from(size.height) - height - EDGE).max(0.);
        let list = c
            .panel(if menu.share.is_some() { 14. } else { 10. })
            .flex()
            .flex_col()
            .id("page-menu")
            .when(menu.share.is_none(), |s| {
                s.absolute().left(px(x)).top(px(y))
            })
            .w(px(width))
            .max_h(size.height)
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .p(px(6.))
            .text_size(px(13.))
            .occlude()
            .when_some(menu.share.as_ref(), |s, share| s.child(share.header(cx)))
            .when_some(grouping, |s, names| {
                s.child(
                    row()
                        .h(px(30.))
                        .flex_shrink_0()
                        .px(px(9.))
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child(label(names)),
                )
            })
            .children(menu.items.iter().enumerate().map(|(i, (title, action))| {
                if let Action::CancelDownload(key, progress) = action {
                    let key = *key;
                    return row()
                        .w_full()
                        .h(px(DOWNLOAD_HEIGHT))
                        .flex_shrink_0()
                        .px(px(9.))
                        .gap_2()
                        .child(
                            stack().flex_1().child(label(title.clone())).child(
                                label(progress.clone())
                                    .text_size(px(11.))
                                    .text_color(rgb(c.muted)),
                            ),
                        )
                        .child(
                            button(("cancel-download", key.id as usize), cx, move |s, cx| {
                                s.cancel_download(key, cx)
                            })
                            .px_2()
                            .h(px(28.))
                            .when(menu.selected == i, |b| {
                                b.bg(rgb(c.active)).text_color(rgb(c.ink))
                            })
                            .child("Cancel"),
                        )
                        .into_any_element();
                }
                button(("page-action", i), cx, move |s, cx| s.run_item(i, cx))
                    .w_full()
                    .h(px(30.))
                    .flex_shrink_0()
                    .px(px(9.))
                    .rounded(px(6.))
                    .when(menu.dividers.contains(&i), |b| {
                        b.relative().mt(px(9.)).child(
                            div()
                                .absolute()
                                .top(px(-5.))
                                .left_0()
                                .right_0()
                                .h(px(1.))
                                .bg(rgb(c.border)),
                        )
                    })
                    .when(menu.selected == i, |b| {
                        b.bg(rgb(c.active)).text_color(rgb(c.ink))
                    })
                    .when(matches!(action, Action::Folder(_)), |s| {
                        s.child("Open folder ·")
                            .text_size(px(11.))
                            .text_color(rgb(c.muted))
                    })
                    .child(label(title.clone()))
                    .into_any_element()
            }));
        Some(
            div()
                .absolute()
                .inset_0()
                .when(menu.share.is_some(), |s| {
                    s.flex().items_center().justify_center().bg(c.veil())
                })
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, _, cx| {
                        s.menu = None;
                        cx.notify();
                    }),
                )
                .child(list.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())),
        )
    }
}
