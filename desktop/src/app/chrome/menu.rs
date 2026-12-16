use super::*;
use crate::app::column::Hide;
use canopy::{address::web_url, browser::NavigationTarget};
use canopy_desktop::page::MenuTarget;

mod share;

pub(crate) struct Menu {
    position: (f32, f32),
    items: Vec<(String, Action)>,
    dividers: Vec<usize>,
    selected: usize,
    scroll: gpui::ScrollHandle,
    share: Option<share::Share>,
}

enum Action {
    Copy(String),
    Bookmark(Url),
    Favorite(FavoriteEdit),
    OpenFavorite(Url),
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
    File(PathBuf),
    Folder(PathBuf),
    Select(VisitId),
    Rename(SidebarItem),
    Hide(VisitId, Hide),
    Restore(VisitId),
    Place(VisitId, panes::Placement),
    Outline,
    Branch(VisitId),
    NewBranch(TreeId),
    Change(Change),
    Back,
    Forward,
    Reload,
    Find,
    Zoom(i32),
    MutePage(VisitId),
    MuteTree(TreeId),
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
            let muted = self.mute.is_visit_muted(visit, self.forest.tree_of(visit));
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
                    "Unmute session"
                } else {
                    "Mute session"
                },
                Action::MuteTree(tree),
            );
        }
        menu.add("Downloads", Action::Downloads(id));
    }

    fn favorite_item(&self, menu: &mut Menu, page: &Visit) {
        if self.loading.is_none() {
            let (title, edit) = self.favorites.toggle(page);
            menu.add(title, Action::Favorite(edit));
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
        let (label, edit) = self.favorites.for_address(home, title, anchor);
        menu.add(label, Action::Favorite(edit));
        self.menu = Some(menu);
        cx.notify();
    }

    pub(super) fn favorite_menu(&mut self, home: &Url, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(i) = self.favorites.index(home) else {
            return;
        };
        let mut menu = Menu::new(at.x.into(), at.y.into());
        menu.add("Open saved address", Action::OpenFavorite(home.clone()));
        if i > 0 {
            menu.add(
                "Move left",
                Action::Favorite(FavoriteEdit::Move(home.clone(), -1)),
            );
        }
        if i + 1 < self.favorites.items().len() {
            menu.add(
                "Move right",
                Action::Favorite(FavoriteEdit::Move(home.clone(), 1)),
            );
        }
        menu.divider();
        menu.add(
            "Remove from favorites",
            Action::Favorite(FavoriteEdit::Remove(home.clone())),
        );
        self.menu = Some(menu);
        cx.notify();
    }

    pub(super) fn toolbar_menu(&mut self, cx: &mut Context<Self>) {
        let menu = Menu::new(
            self.requested.0 as f32 + if self.collapsed { 0. } else { RAIL } - 250.,
            BAR,
        );
        self.show_toolbar_menu(menu, cx);
    }

    pub(crate) fn pane_menu(
        &mut self,
        rect: Bounds<Pixels>,
        actions: &[panes::PaneAction],
        cx: &mut Context<Self>,
    ) {
        let mut menu = Menu::new(f32::from(rect.right()) - 250., f32::from(rect.top()) + BAR);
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
            menu.add(
                if saved {
                    "Remove bookmark"
                } else {
                    "Bookmark page"
                },
                Action::Change(Change::Bookmark(page.id)),
            );
            self.favorite_item(&mut menu, page);
            menu.divider();
        }
        menu.add("Settings", Action::Settings);
        menu.add("Sync", Action::Sync);
        self.menu = Some(menu);
        cx.notify();
    }

    pub(in crate::app) fn session_menu(
        &mut self,
        id: TreeId,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.mode.overlay() || self.loading.is_some() {
            return;
        }
        let Some(tree) = self.forest.tree(id) else {
            return;
        };
        let mut menu = Menu::new(at.x.into(), at.y.into());
        menu.add("Rename session", Action::Rename(SidebarItem::Session(id)));
        if self.active().is_some_and(|t| t.id == id) {
            let full = self.outlines.get(&id).is_none_or(|o| o.full);
            menu.add(
                if full {
                    "Compact outline".to_owned()
                } else {
                    format!("Full outline · {} more", self.column.hidden)
                },
                Action::Outline,
            );
            menu.add("New branch", Action::NewBranch(id));
        }
        menu.divider();
        menu.add(
            if tree.place.pinned() {
                "Unpin session"
            } else {
                "Pin session"
            },
            Action::Change(Change::PinTree(id)),
        );
        menu.add(
            if self.mute.is_tree_muted(id) {
                "Unmute session"
            } else {
                "Mute session"
            },
            Action::MuteTree(id),
        );
        menu.divider();
        menu.add("Close session", Action::Change(Change::Close(id)));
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
            self.notice("No hidden pages in this session.".into());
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
        if let Some(line) = self
            .column
            .rows
            .iter()
            .find(|r| r.id == id && r.has_children)
        {
            menu.add(
                format!("Hide branch ({})", count(line.descendants + 1)),
                Action::Hide(id, Hide::Branch),
            );
        }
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
        menu.add(
            "Open in a new session",
            Action::Open(v.url.clone(), NavigationTarget::Root),
        );
        menu.add("New branch here", Action::Branch(id));
        menu.divider();
        menu.add("Copy address", Action::Copy(v.url.to_string()));
        menu.add(
            if self.forest.standing(id) == Some(Standing::Pinned) {
                "Unpin page"
            } else {
                "Pin page"
            },
            Action::Change(Change::PinPage(id)),
        );
        self.favorite_item(&mut menu, v);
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

    pub(crate) fn show_menu(&mut self, x: f32, y: f32, target: MenuTarget) {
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
        self.mode = Mode::Read;
        self.login_panel = None;
        self.focus_page();
        let mut menu = Menu::new(x + self.panes.offset.0, y + self.panes.offset.1);
        if !selection.is_empty() {
            menu.add("Copy", Action::Copy(selection));
        }
        if editable {
            menu.add("Paste", Action::Paste);
        }
        if let Ok(url) = web_url(&link) {
            menu.divider();
            menu.add(
                "Open link in a new branch",
                Action::Open(url.clone(), NavigationTarget::ChildOf(id)),
            );
            menu.add(
                "Open link in a new session",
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
            menu.add("Bookmark link", Action::Bookmark(url.clone()));
            menu.divider();
            menu.add("Share link…", Action::Share(url.clone()));
            menu.add("Copy link address", Action::Copy(link));
            if !reference {
                menu.add("Download linked file", Action::Download(url));
            }
        }
        if let Ok(url) = web_url(&image) {
            menu.divider();
            menu.add(
                "Open image in a new session",
                Action::Open(url.clone(), NavigationTarget::Root),
            );
            menu.add("Copy image address", Action::Copy(image));
            if !reference {
                menu.add("Save image", Action::Download(url));
            }
        }
        if menu.items.is_empty() && reference {
            return;
        }
        if menu.items.is_empty() {
            menu.add("Back", Action::Back);
            menu.add("Forward", Action::Forward);
            menu.add("Reload", Action::Reload);
            menu.add("Copy address", Action::Copy(self.location().to_owned()));
            if let Some(page) = self.forest.visit(id) {
                self.favorite_item(&mut menu, page);
            }
            menu.add("Find in page", Action::Find);
            menu.add("Make page larger", Action::Zoom(1));
            menu.add("Make page smaller", Action::Zoom(-1));
            menu.add("Reset page size", Action::Zoom(0));
            self.page_items(&mut menu, id);
        }
        self.menu = Some(menu);
    }

    pub(super) fn show_downloads(&mut self, id: VisitId, cx: &mut Context<Self>) {
        let mut menu = Menu::new(330., BAR);
        match self.tree.browser.downloads() {
            Ok(files) => {
                for file in files.into_iter().rev().filter(|d| d.visit == id) {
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
                } else {
                    self.menu = Some(menu);
                }
            }
            Err(e) => self.notice(e.to_string()),
        }
        cx.notify();
    }

    pub(crate) fn edit_page(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) {
        let Some(document) = self
            .popup
            .as_ref()
            .map(|p| p.document)
            .or_else(|| self.page_input())
        else {
            return;
        };
        let operation = match key {
            "a" => "select".into(),
            "z" if !shift => "undo".into(),
            "z" | "y" => "redo".into(),
            "v" => {
                let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else {
                    return;
                };
                format!("paste {}", serde_json::Value::String(text))
            }
            _ => return,
        };
        let input = format!("edit {document} {operation}");
        if self.popup.is_some() {
            self.popup_input(&input);
        } else if self.reference_input() == Some(document) {
            self.page.send(format!("refinput {document} {input}"));
        } else {
            self.page.send(input);
        }
    }

    fn run_item(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(mut menu) = self.menu.take() else {
            return;
        };
        if index >= menu.items.len()
            || (self.loading.is_some()
                && !matches!(
                    menu.items[index].1,
                    Action::Pane(_)
                        | Action::Settings
                        | Action::Sync
                        | Action::Favorite(_)
                        | Action::OpenFavorite(_)
                ))
        {
            return;
        }
        match menu.items.swap_remove(index).1 {
            Action::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Action::PlaceLink(parent, url, target) => self.place_link(parent, url, target, cx),
            Action::Share(url) => self.menu = Some(Menu::share(url)),
            Action::Email(url) => self.email_link(url, cx),
            Action::Favorite(edit) => self.edit_favorite(edit, cx),
            Action::OpenFavorite(home) => self.open_favorite(&home, FavoriteIntent::Home, cx),
            Action::Bookmark(url) => {
                if self.bookmarks.iter().any(|b| b.url == url) {
                    self.notice("Link already bookmarked.".into());
                } else {
                    match self
                        .tree
                        .save(&self.forest, Draft::Bookmark, url.as_str())
                        .and_then(|_| self.apply_refresh())
                    {
                        Ok(()) => self.notice("Link bookmarked.".into()),
                        Err(e) => self.notice(e.to_string()),
                    }
                }
            }
            Action::Paste => self.edit_page("v", false, cx),
            Action::Open(url, target @ NavigationTarget::ChildOf(_)) => {
                self.page_command(Act::Go(url, target), cx)
            }
            Action::Open(url, target) => self.navigate(Act::Go(url, target), cx),
            Action::Download(url) => self.page.send(format!("download {url}")),
            Action::Float(act) => self.float_page(act, cx),
            Action::Third(act) => self.add_pane(act, cx),
            Action::Queue(url) => {
                let result = if self.page_input() != self.document
                    && let Some(r) = &self.panes.reference
                {
                    r.page.view.queue(&mut self.tree.browser, url)
                } else {
                    self.tree.queue(url)
                };
                if let Err(e) = result.and_then(|_| self.refresh()) {
                    self.notice(e.to_string());
                }
            }
            Action::Downloads(id) => self.show_downloads(id, cx),
            Action::Pane(action) => action.run(self, cx),
            Action::Settings => self.open_settings(cx),
            Action::Sync => self.open_sync(cx),
            Action::Select(id) => self.select_page(id, false, cx),
            Action::Rename(item) => self.rename_sidebar(item, cx),
            Action::Hide(id, how) => self.hide_item(id, how, cx),
            Action::Restore(id) => self.organize(None, cx, |o| o.restore(id)),
            Action::Outline => self.toggle_whole(cx),
            Action::Place(id, side) => self.place(id, side, cx),
            Action::NewBranch(id) => self.open(Scope::Branch(id), false, cx),
            Action::Branch(id) => self.open(Scope::Search(PaletteScope::From(id)), false, cx),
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
            || (self.has_window_reference() && self.reference_input().is_some());
        if self.is_detached(window) != detached {
            return None;
        }
        let size = window.viewport_size();
        let c = colors(cx);
        let width: f32 = if menu.share.is_some() {
            288.
        } else if matches!(menu.items[0].1, Action::File(_)) {
            360.
        } else {
            248.
        };
        let width = width.min(f32::from(size.width));
        let height = (menu.items.len() as f32 * 30. + menu.dividers.len() as f32 * 9. + 14.)
            .min(f32::from(size.height));
        let x = menu.position.0.min(f32::from(size.width) - width).max(0.);
        let y = menu.position.1.min(f32::from(size.height) - height).max(0.);
        let list = stack()
            .id("page-menu")
            .when(menu.share.is_none(), |s| {
                s.absolute().left(px(x)).top(px(y))
            })
            .w(px(width))
            .max_h(size.height)
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .bg(rgb(c.chrome))
            .shadow_lg()
            .rounded_lg()
            .p(px(6.))
            .border_1()
            .border_color(rgb(c.border))
            .occlude()
            .when_some(menu.share.as_ref(), |s, share| s.child(share.header(cx)))
            .children(menu.items.iter().enumerate().map(|(i, (title, action))| {
                button(("page-action", i), cx, move |s, cx| s.run_item(i, cx))
                    .w_full()
                    .h(px(30.))
                    .flex_shrink_0()
                    .px_2()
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
            }));
        Some(
            div()
                .absolute()
                .inset_0()
                .when(menu.share.is_some(), |s| {
                    s.flex()
                        .items_center()
                        .justify_center()
                        .bg(gpui::rgba(0x00000040))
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
