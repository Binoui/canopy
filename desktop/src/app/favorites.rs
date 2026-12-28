use super::*;
use canopy::{
    address::{WebOrigin, web_url},
    browser::{Browser, Move, NavigationTarget, SessionId, VisitState},
    layout::{Entry, Layout},
    naming::site_key,
};
use canopy_desktop::page::Favicon;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[cfg(test)]
mod tests;

const FILE: &str = "favorites.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Site {
    pub home: Url,
    pub title: String,
    anchor: Option<VisitId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<Favicon>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) enum PinScope {
    Tree(TreeId),
    Session(SessionId),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Pin<T = Site> {
    Site(T),
    Scope(PinScope),
}

pub(super) type PinKey = Pin<Url>;

#[derive(Default)]
pub(super) struct Pins {
    items: Vec<Pin>,
    preserve_original: bool,
}

pub(super) enum PinEdit {
    Add(Pin),
    Remove(PinKey),
    Move(PinKey, PinKey),
    Bind(Url, VisitId),
}

impl Load {
    pub(super) fn favorite_binding(&self, forest: &ForestProjection) -> Option<PinEdit> {
        if !self.bind_favorite {
            return None;
        }
        Some(PinEdit::Bind(self.url.clone(), forest.current()?))
    }
}

impl Site {
    pub fn new(home: Url, title: String, anchor: Option<VisitId>) -> Self {
        Self {
            home,
            title,
            anchor,
            icon: None,
        }
    }

    fn valid(&self) -> bool {
        web_url(self.home.as_str()).is_ok()
            && self.home.username().is_empty()
            && self.home.password().is_none()
    }

    fn linked(&self, forest: &ForestProjection) -> Option<TreeId> {
        let id = forest.tree_of(self.anchor?)?;
        forest.tree(id)?.place.is_tab().then_some(id)
    }

    fn matches(&self, page: &Visit) -> bool {
        site_key(&page.url) == site_key(&self.home)
    }

    fn destination(
        &self,
        home: bool,
        browser: &Browser,
        forest: &ForestProjection,
        loading: Option<&Load>,
    ) -> Result<Option<Act>> {
        if loading.is_some_and(|load| load.bind_favorite && load.url == self.home) {
            return Ok(None);
        }
        let Some(tree) = self.linked(forest) else {
            return Ok(Some(Act::Go(self.home.clone(), NavigationTarget::Root)));
        };
        let pages: Vec<_> = viewed_pages(forest, tree)
            .filter(|page| self.matches(page))
            .collect();
        if !home && let Some(id) = browser.last_shown_among(pages.iter().map(|p| p.id))? {
            return Ok(Some(Act::Select(id)));
        }
        if let Some(page) = pages.into_iter().find(|p| p.url == self.home) {
            return Ok(Some(Act::Select(page.id)));
        }
        Ok(Some(Act::Go(
            self.home.clone(),
            NavigationTarget::Branch(tree),
        )))
    }
}

fn viewed_pages(forest: &ForestProjection, tree: TreeId) -> impl Iterator<Item = &Visit> {
    forest
        .session_pages(tree)
        .map(|(page, _)| page)
        .filter(|page| page.state == VisitState::Opened && page.dismissed_at.is_none())
}

fn resume_page(
    tree: &TreeSummary,
    forest: &ForestProjection,
    main_visit: impl FnOnce(&TreeSummary) -> VisitId,
) -> VisitId {
    if tree.place.is_tab() {
        let main = main_visit(tree);
        if forest.tree_of(main) == Some(tree.id)
            && forest
                .visit(main)
                .is_some_and(|p| p.state == VisitState::Opened && p.dismissed_at.is_none())
        {
            return main;
        }
    }
    tree.last_visit
}

impl PinScope {
    pub fn title<'a>(self, forest: &'a ForestProjection, layout: &'a Layout) -> Option<&'a str> {
        match self {
            Self::Tree(id) => Some(&forest.tree(id)?.title),
            Self::Session(id) => Some(&layout.session(id)?.title),
        }
    }

    pub fn contains(self, tree: TreeId, layout: &Layout) -> bool {
        match self {
            Self::Tree(id) => tree == id,
            Self::Session(id) => layout.group(tree).is_some_and(|g| g.id == id),
        }
    }

    fn destination(
        self,
        browser: &Browser,
        forest: &ForestProjection,
        layout: &Layout,
        main_visit: impl FnOnce(&TreeSummary) -> VisitId,
    ) -> Result<Option<VisitId>> {
        let tree = match self {
            Self::Tree(id) => forest.tree(id),
            Self::Session(id) => {
                let Some(group) = layout.session(id) else {
                    return Ok(None);
                };
                let members = group.trees.iter().filter_map(|&id| forest.tree(id));
                let local = members
                    .clone()
                    .filter(|t| t.place.open_elsewhere().is_none());
                browser
                    .last_shown_among(local.map(|t| t.last_visit))?
                    .and_then(|id| forest.tree_of(id))
                    .and_then(|id| forest.tree(id))
                    .or_else(|| {
                        members
                            .max_by_key(|t| (t.place.open_elsewhere().is_none(), t.last_event_at))
                    })
            }
        };
        Ok(tree.map(|t| resume_page(t, forest, main_visit)))
    }

    pub fn preview_pages(
        self,
        forest: &ForestProjection,
        layout: &Layout,
        main_visit: impl Fn(&TreeSummary) -> VisitId,
    ) -> Vec<VisitId> {
        match self {
            Self::Tree(id) => forest
                .tree(id)
                .into_iter()
                .flat_map(|t| viewed_pages(forest, t.id))
                .map(|page| page.id)
                .collect(),
            Self::Session(id) => layout
                .session(id)
                .into_iter()
                .flat_map(|group| &group.trees)
                .filter_map(|&id| forest.tree(id))
                .map(|tree| resume_page(tree, forest, &main_visit))
                .collect(),
        }
    }
}

impl Pin {
    pub fn key(&self) -> PinKey {
        match self {
            Self::Site(site) => Pin::Site(site.home.clone()),
            Self::Scope(scope) => Pin::Scope(*scope),
        }
    }

    pub fn active(
        &self,
        focus: Option<&Visit>,
        forest: &ForestProjection,
        layout: &Layout,
    ) -> bool {
        let Some(page) = focus else { return false };
        let Some(tree) = forest.tree_of(page.id) else {
            return false;
        };
        if !forest.tree(tree).is_some_and(|t| t.place.is_tab()) {
            return false;
        }
        match self {
            Self::Site(site) => site.linked(forest) == Some(tree) && site.matches(page),
            Self::Scope(scope) => scope.contains(tree, layout),
        }
    }
}

impl Pins {
    pub fn load(dir: &Path) -> Self {
        let mut seen = HashSet::new();
        match local::load::<Vec<Pin>>(dir, FILE) {
            Ok(items)
                if items.iter().all(|pin| {
                    !matches!(pin, Pin::Site(site) if !site.valid()) && seen.insert(pin.key())
                }) =>
            {
                Self {
                    items,
                    preserve_original: false,
                }
            }
            _ => Self {
                preserve_original: true,
                ..Self::default()
            },
        }
    }

    pub fn migrate_trees(
        &mut self,
        dir: &Path,
        tree: &mut Tree,
        forest: &mut ForestProjection,
    ) -> Result<()> {
        let legacy: Vec<_> = forest
            .tabs()
            .iter()
            .filter(|t| t.place.pinned())
            .map(|t| t.id)
            .collect();
        if legacy.is_empty() {
            return Ok(());
        }
        ensure!(
            !self.preserve_original,
            "The saved pins could not be read. Editing pins will keep a recovery copy and retry the import."
        );
        let mut items = self.items.clone();
        items.extend(
            legacy
                .iter()
                .copied()
                .map(PinScope::Tree)
                .filter(|&scope| !self.contains(scope))
                .map(Pin::Scope),
        );
        self.save(dir, items)?;
        for id in legacy.into_iter().rev() {
            tree.browser.place_tree(id, Move::Pin(false))?;
        }
        *forest = tree.forest()?;
        Ok(())
    }

    pub(super) fn seed_icons(&self, icons: &mut SiteIcons) {
        for item in &self.items {
            if let Pin::Site(site) = item
                && let Some(icon) = &site.icon
                && let Some(origin) = WebOrigin::of(&site.home)
                && let Some(image) = icon.image()
            {
                icons.seed(origin, image);
            }
        }
    }

    pub fn items(&self) -> &[Pin] {
        &self.items
    }

    pub fn index(&self, key: &PinKey) -> Option<usize> {
        self.items.iter().position(|pin| match (pin, key) {
            (Pin::Site(site), Pin::Site(url)) => site.home == *url,
            (Pin::Scope(scope), Pin::Scope(id)) => scope == id,
            _ => false,
        })
    }

    pub fn contains(&self, scope: PinScope) -> bool {
        self.index(&Pin::Scope(scope)).is_some()
    }

    pub fn entries(
        &self,
        forest: &ForestProjection,
        layout: &Layout,
        active: Option<TreeId>,
        reveal: Option<TreeId>,
    ) -> Vec<Entry> {
        let mut selected = Vec::new();
        let mut ordinary = Vec::new();
        for entry in layout.rows(forest) {
            match entry {
                Entry::Tree(id) if self.contains(PinScope::Tree(id)) => {
                    if Some(id) == active || Some(id) == reveal {
                        selected.push(Entry::Tree(id));
                    }
                }
                Entry::Group(group) if self.contains(PinScope::Session(group.id)) => {
                    if reveal.is_some_and(|id| group.trees.contains(&id)) {
                        selected.push(Entry::Group(group));
                    } else if active.is_some_and(|id| group.trees.contains(&id)) {
                        selected.extend(group.trees.into_iter().map(Entry::Tree));
                    }
                }
                Entry::Group(mut group) => {
                    let pinned = |id| self.contains(PinScope::Tree(id));
                    group
                        .trees
                        .retain(|&id| Some(id) == active || Some(id) == reveal || !pinned(id));
                    if active.is_some_and(|id| group.trees.contains(&id) && pinned(id)) {
                        selected.push(Entry::Group(group));
                    } else if !group.trees.is_empty() {
                        ordinary.push(Entry::Group(group));
                    }
                }
                entry => ordinary.push(entry),
            }
        }
        selected.extend(ordinary);
        selected
    }

    pub fn toggle(&self, pin: Pin) -> (&'static str, PinEdit) {
        let key = pin.key();
        let pinned = self.index(&key).is_some();
        let label = match (&pin, pinned) {
            (Pin::Site(_), true) => "Unpin site",
            (Pin::Site(_), false) => "Pin site",
            (Pin::Scope(PinScope::Tree(_)), true) => "Unpin tree",
            (Pin::Scope(PinScope::Tree(_)), false) => "Pin tree",
            (Pin::Scope(PinScope::Session(_)), true) => "Unpin session",
            (Pin::Scope(PinScope::Session(_)), false) => "Pin session",
        };
        (
            label,
            if pinned {
                PinEdit::Remove(key)
            } else {
                PinEdit::Add(pin)
            },
        )
    }

    pub fn movement(&self, key: &PinKey, step: isize) -> Option<PinEdit> {
        let target = self.index(key)?.checked_add_signed(step)?;
        Some(PinEdit::Move(key.clone(), self.items.get(target)?.key()))
    }

    pub fn can_group(
        &self,
        forest: &ForestProjection,
        layout: &Layout,
        source: TreeId,
        target: TreeId,
    ) -> bool {
        if source == target || !self.contains(PinScope::Tree(target)) {
            return false;
        }
        let rows = layout.rows(forest);
        rows.contains(&Entry::Tree(source)) && rows.contains(&Entry::Tree(target))
    }

    pub fn group(
        &self,
        forest: &ForestProjection,
        layout: &mut Layout,
        source: TreeId,
        target: TreeId,
    ) -> Option<Vec<Pin>> {
        if !self.can_group(forest, layout, source, target) {
            return None;
        }
        let index = self.index(&Pin::Scope(PinScope::Tree(target)))?;
        layout.create(&[target, source], layout.new_title());
        let group = layout
            .group(target)
            .filter(|group| group.trees.contains(&source))?;
        let mut items = self.items.clone();
        items[index] = Pin::Scope(PinScope::Session(group.id));
        Some(items)
    }

    pub fn after_layout(&self, previous: &Layout, next: &Layout) -> Option<Vec<Pin>> {
        let removed = |pin: &Pin| matches!(pin, Pin::Scope(PinScope::Session(id)) if previous.session(*id).is_some() && next.session(*id).is_none());
        if !self.items.iter().any(removed) {
            return None;
        }
        Some(
            self.items
                .iter()
                .filter(|pin| !removed(pin))
                .cloned()
                .collect(),
        )
    }

    pub fn save(&mut self, dir: &Path, items: Vec<Pin>) -> Result<()> {
        local::save(
            dir,
            FILE,
            self.preserve_original,
            (!items.is_empty()).then_some(&items),
        )?;
        self.items = items;
        self.preserve_original = false;
        Ok(())
    }

    pub fn edit(&mut self, dir: &Path, edit: PinEdit) -> Result<Option<usize>> {
        let mut items = self.items.clone();
        let reveal = match edit {
            PinEdit::Add(pin) => {
                ensure!(
                    !matches!(&pin, Pin::Site(site) if !site.valid()),
                    "Choose a web address without credentials."
                );
                if let Some(i) = self.index(&pin.key()) {
                    return Ok(Some(i));
                }
                items.push(pin);
                Some(items.len() - 1)
            }
            PinEdit::Remove(key) => {
                let Some(i) = self.index(&key) else {
                    return Ok(None);
                };
                items.remove(i);
                None
            }
            PinEdit::Move(source, target) => {
                let (Some(i), Some(j)) = (self.index(&source), self.index(&target)) else {
                    return Ok(None);
                };
                let pin = items.remove(i);
                items.insert(j, pin);
                Some(j)
            }
            PinEdit::Bind(home, visit) => {
                let Some(i) = self.index(&Pin::Site(home)) else {
                    return Ok(None);
                };
                if let Pin::Site(site) = &mut items[i] {
                    site.anchor = Some(visit);
                }
                None
            }
        };
        self.save(dir, items)?;
        Ok(reveal)
    }
}

impl Shell {
    pub(super) fn edit_pin(&mut self, edit: PinEdit, cx: &mut Context<Self>) {
        let Some(dir) = &self.dir else { return };
        if let PinEdit::Add(Pin::Scope(scope)) = &edit
            && scope
                .title(&self.forest, &self.organization.layout)
                .is_none()
        {
            self.notice("This pin is no longer available.".into());
            cx.notify();
            return;
        }
        let structural = !matches!(edit, PinEdit::Bind(..));
        match self.pins.edit(dir, edit) {
            Ok(index) => {
                if structural {
                    if self.forest.tabs().iter().any(|tree| tree.place.pinned())
                        && let Err(error) =
                            self.pins
                                .migrate_trees(dir, &mut self.tree, &mut self.forest)
                    {
                        self.notice(format!("Could not import tree pins. {error}"));
                    }
                    self.clear_organization_notice();
                    self.hide_pin_preview();
                    if let Mode::Pin(key) = &self.mode
                        && self.pins.index(key).is_none()
                    {
                        self.mode = Mode::Read;
                    }
                    self.rebuild();
                }
                if let Some(index) = index {
                    self.reveal_pin(index);
                }
            }
            Err(e) => self.notice(format!("Could not save pins. {e}")),
        }
        cx.notify();
    }

    pub(super) fn pin_active(&self, pin: &Pin) -> bool {
        let focus = self
            .map
            .as_ref()
            .filter(|map| !map.detached)
            .and_then(|map| map.origin)
            .and_then(|id| self.forest.visit(id))
            .or_else(|| self.focused_page());
        pin.active(focus, &self.forest, &self.organization.layout)
    }

    pub(super) fn open_pin(&mut self, key: &PinKey, saved_address: bool, cx: &mut Context<Self>) {
        self.hide_pin_preview();
        let Some(index) = self.pins.index(key) else {
            return;
        };
        let pin = &self.pins.items[index];
        let active = self.pin_active(pin);
        let destination = match pin {
            Pin::Site(site) => site.destination(
                saved_address || active,
                &self.tree.browser,
                &self.forest,
                self.loading.as_ref(),
            ),
            Pin::Scope(scope) if active => return self.toggle_map_scope(false, Some(*scope), cx),
            Pin::Scope(scope) => scope
                .destination(
                    &self.tree.browser,
                    &self.forest,
                    &self.organization.layout,
                    |t| self.main_visit(t),
                )
                .and_then(|id| {
                    Ok(Some(Act::Select(
                        id.context("This pin is no longer available.")?,
                    )))
                }),
        };
        match destination {
            Ok(Some(Act::Select(id))) => self.jump_to_pin_page(id, cx),
            Ok(Some(Act::Go(url, target))) => {
                self.navigate(Act::Go(url.clone(), target), cx);
                if let Some(load) = &mut self.loading
                    && load.url == url
                {
                    load.bind_favorite = true;
                }
            }
            Ok(_) => {}
            Err(e) => self.notice(e.to_string()),
        }
        cx.notify();
    }

    pub(super) fn jump_to_pin_page(&mut self, id: VisitId, cx: &mut Context<Self>) {
        self.hide_pin_preview();
        if self.forest.visit(id).is_none()
            || self.tree.view.restoring(&self.tree.browser) == Some(id)
        {
            return;
        }
        if self
            .forest
            .tree_of(id)
            .and_then(|tree| self.forest.tree(tree))
            .is_some_and(|t| t.place.open_elsewhere().is_some())
        {
            self.notice(
                "This tree is open on another device. Use Find tabs to continue here.".into(),
            );
            cx.notify();
            return;
        }
        if self.focused_page().is_some_and(|p| p.id == id)
            && self.has_page()
            && self.loading.is_none()
        {
            if self.map_in(false) {
                self.close_map(cx);
            } else {
                self.dismiss(cx);
            }
        } else {
            self.navigate(Act::Select(id), cx);
        }
    }
}
