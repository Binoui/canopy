use super::*;
use canopy_desktop::page::Favicon;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

const FILE: &str = "bookmark-icons.json";

#[derive(Serialize, Deserialize)]
struct Icon {
    bitmap: Favicon,
    #[serde(skip)]
    image: Option<Arc<gpui::RenderImage>>,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct BookmarkIcons(HashMap<String, Icon>);

impl BookmarkIcons {
    pub fn load(dir: &Path, bookmarks: &[Bookmark]) -> Self {
        let mut icons = local::load::<Self>(dir, FILE).unwrap_or_default();
        icons.retain(dir, bookmarks);
        for icon in icons.0.values_mut() {
            icon.image = icon.bitmap.image();
        }
        icons
    }

    pub fn get(&self, url: &Url) -> Option<Arc<gpui::RenderImage>> {
        if self.0.is_empty() {
            return None;
        }
        self.0
            .get(&url.origin().ascii_serialization())?
            .image
            .clone()
    }

    pub fn retain(&mut self, dir: &Path, bookmarks: &[Bookmark]) {
        if self.0.is_empty() {
            return;
        }
        let origins: HashSet<_> = bookmarks
            .iter()
            .map(|b| b.url.origin().ascii_serialization())
            .collect();
        let before = self.0.len();
        self.0.retain(|key, _| origins.contains(key));
        if self.0.len() != before {
            self.save(dir)
        }
    }

    pub fn insert(&mut self, dir: &Path, url: &Url, bitmap: Favicon) {
        if let Some(image) = bitmap.image() {
            self.0.insert(
                url.origin().ascii_serialization(),
                Icon {
                    bitmap,
                    image: Some(image),
                },
            );
            self.save(dir)
        }
    }

    fn save(&self, dir: &Path) {
        if let Err(e) = local::save(dir, FILE, false, (!self.0.is_empty()).then_some(self)) {
            eprintln!("Could not cache bookmark icons: {e}");
        }
    }
}

impl Shell {
    pub(super) fn missing_bookmark_icon(&self, document: u32) -> Option<&Url> {
        let url = &self
            .live_pages
            .iter()
            .find(|p| p.document == document)?
            .committed
            .page_url;
        (self.bookmark_icons.get(url).is_none() && self.bookmarks.iter().any(|b| b.url == *url))
            .then_some(url)
    }

    pub(super) fn refresh_bookmarks(&mut self) -> Result<()> {
        let bookmarks = self.tree.browser.bookmarks()?;
        if self.bookmarks != bookmarks {
            self.bookmarks = bookmarks;
            self.shortcuts.retain(&self.dir, &self.bookmarks);
            self.bookmark_icons.retain(&self.dir, &self.bookmarks);
            for live in &self.live_pages {
                if self.missing_bookmark_icon(live.document).is_some() {
                    self.page.send(format!("favicon {}", live.document));
                }
            }
        }
        Ok(())
    }
}
