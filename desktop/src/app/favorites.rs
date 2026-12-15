use super::*;
use canopy::{address::web_url, browser::NavigationTarget};
use canopy_desktop::page::Favicon;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;

#[cfg(test)]
mod tests;

const FILE: &str = "favorites.json";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Favorite {
    pub home: Url,
    pub title: String,
    anchor: Option<VisitId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<Favicon>,
    #[serde(skip)]
    pub image: Option<Arc<gpui::RenderImage>>,
}

#[derive(Default)]
pub(super) struct Favorites {
    items: Vec<Favorite>,
    preserve_original: bool,
}

#[derive(Clone)]
pub(super) enum FavoriteEdit {
    Add(Favorite),
    Remove(Url),
    Move(Url, isize),
    Bind(Url, VisitId),
    Icon(Url, Favicon),
}

#[derive(PartialEq)]
pub(super) enum FavoriteIntent {
    Resume,
    Home,
}

impl Load {
    pub(super) fn favorite_binding(&self, forest: &ForestProjection) -> Option<FavoriteEdit> {
        if !self.bind_favorite {
            return None;
        }
        Some(FavoriteEdit::Bind(self.url.clone(), forest.current()?))
    }
}

impl Favorite {
    pub fn session<'a>(&self, forest: &'a ForestProjection) -> Option<&'a TreeSummary> {
        let tree = forest.tree(forest.tree_of(self.anchor?)?)?;
        tree.place.is_tab().then_some(tree)
    }

    fn destination(
        &self,
        intent: FavoriteIntent,
        forest: &ForestProjection,
        loading: Option<&Load>,
        main_visit: impl FnOnce(&TreeSummary) -> VisitId,
    ) -> Option<Act> {
        if loading.is_some_and(|load| load.bind_favorite && load.url == self.home) {
            return None;
        }
        if intent == FavoriteIntent::Resume
            && let Some(tree) = self.session(forest)
        {
            return Some(Act::Select(main_visit(tree)));
        }
        Some(Act::Go(self.home.clone(), NavigationTarget::Root))
    }
}

impl Favorites {
    pub fn load(dir: &Path) -> Self {
        let mut seen = HashSet::new();
        match local::load::<Vec<Favorite>>(dir, FILE) {
            Ok(mut items)
                if items
                    .iter()
                    .all(|f| Self::valid(&f.home) && seen.insert(f.home.clone())) =>
            {
                for item in &mut items {
                    item.image = item.icon.as_ref().and_then(Favicon::image);
                }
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

    fn valid(url: &Url) -> bool {
        web_url(url.as_str()).is_ok() && url.username().is_empty() && url.password().is_none()
    }

    pub fn items(&self) -> &[Favorite] {
        &self.items
    }

    pub fn index(&self, home: &Url) -> Option<usize> {
        self.items.iter().position(|f| &f.home == home)
    }

    pub fn toggle(&self, page: &Visit) -> (&'static str, FavoriteEdit) {
        self.for_address(&page.url, page.label(), Some(page.id))
    }

    pub fn for_address(
        &self,
        home: &Url,
        title: &str,
        anchor: Option<VisitId>,
    ) -> (&'static str, FavoriteEdit) {
        if self.index(home).is_some() {
            ("Remove from favorites", FavoriteEdit::Remove(home.clone()))
        } else {
            (
                "Add to favorites",
                FavoriteEdit::Add(Favorite {
                    home: home.clone(),
                    title: title.to_owned(),
                    anchor,
                    icon: None,
                    image: None,
                }),
            )
        }
    }

    fn edit(&mut self, dir: &Path, edit: FavoriteEdit) -> Result<Option<usize>> {
        let mut items = self.items.clone();
        let reveal = match edit {
            FavoriteEdit::Add(favorite) => {
                ensure!(
                    Self::valid(&favorite.home),
                    "Choose a web address without credentials."
                );
                if self.index(&favorite.home).is_some() {
                    return Ok(None);
                }
                items.push(favorite);
                Some(items.len() - 1)
            }
            FavoriteEdit::Remove(home) => {
                items.retain(|f| f.home != home);
                None
            }
            FavoriteEdit::Move(home, step) => {
                let Some(i) = self.index(&home) else {
                    return Ok(None);
                };
                let Some(j) = i.checked_add_signed(step).filter(|&j| j < items.len()) else {
                    return Ok(None);
                };
                items.swap(i, j);
                Some(j)
            }
            FavoriteEdit::Icon(home, icon) => {
                let Some(i) = self.index(&home) else {
                    return Ok(None);
                };
                let Some(image) = icon.image() else {
                    return Ok(None);
                };
                items[i].icon = Some(icon);
                items[i].image = Some(image);
                None
            }
            FavoriteEdit::Bind(home, visit) => {
                let Some(i) = self.index(&home) else {
                    return Ok(None);
                };
                items[i].anchor = Some(visit);
                None
            }
        };
        local::save(
            dir,
            FILE,
            self.preserve_original,
            (!items.is_empty()).then_some(&items),
        )?;
        self.items = items;
        self.preserve_original = false;
        Ok(reveal)
    }
}

impl Shell {
    fn missing_icon(&self, document: u32) -> Option<&Favorite> {
        let page = self.live_pages.iter().find(|p| p.document == document)?;
        self.favorites.items.iter().find(|f| {
            f.image.is_none()
                && f.anchor == Some(page.committed.visit)
                && f.home.origin() == page.committed.page_url.origin()
        })
    }

    pub(super) fn request_icon(&mut self, document: u32) {
        if self.missing_icon(document).is_some() || self.missing_bookmark_icon(document).is_some() {
            self.page.send(format!("favicon {document}"));
        }
    }

    pub(super) fn receive_icon(&mut self, document: u32, icon: Favicon, cx: &mut Context<Self>) {
        if let Some(url) = self.missing_bookmark_icon(document).cloned() {
            self.bookmark_icons.insert(&self.dir, &url, icon.clone());
            cx.notify();
        }
        if let Some(favorite) = self.missing_icon(document) {
            self.edit_favorite(FavoriteEdit::Icon(favorite.home.clone(), icon), cx);
        }
    }

    pub(super) fn edit_favorite(&mut self, edit: FavoriteEdit, cx: &mut Context<Self>) {
        let removed = match &edit {
            FavoriteEdit::Remove(home) => self
                .favorites
                .index(home)
                .and_then(|i| self.favorites.items[i].image.clone()),
            _ => None,
        };
        let added = match &edit {
            FavoriteEdit::Add(item) => item.anchor.and_then(|id| self.doc_for(id)),
            _ => None,
        };
        match self.favorites.edit(&self.dir, edit) {
            Ok(Some(i)) => self.favorites_scroll.scroll_to_item(i),
            Ok(None) => {}
            Err(e) => return self.notice(format!("Could not save favorites. {e}")),
        }
        if let Some(image) = removed {
            cx.drop_image(image, None);
        }
        if let Some(doc) = added {
            self.request_icon(doc);
        }
        cx.notify();
    }

    pub(super) fn open_favorite(
        &mut self,
        home: &Url,
        intent: FavoriteIntent,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.favorites.index(home) else {
            return;
        };
        let Some(act) =
            self.favorites.items[i].destination(intent, &self.forest, self.loading.as_ref(), |t| {
                self.main_visit(t)
            })
        else {
            return;
        };
        if let Act::Select(id) = act {
            if self.tree.view.restoring(&self.tree.browser) != Some(id) {
                self.navigate(act, cx);
            }
            return;
        }
        self.navigate(act, cx);
        if let Some(load) = &mut self.loading
            && load.url == *home
        {
            load.bind_favorite = true;
        }
    }
}
