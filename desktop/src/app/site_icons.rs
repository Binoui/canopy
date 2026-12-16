use super::*;
use canopy::address::WebOrigin;
use canopy_desktop::page::Favicon;
use std::{
    collections::{HashMap, VecDeque, hash_map::Entry},
    sync::Arc,
};

const CAPACITY: usize = 512;

#[derive(serde::Deserialize)]
struct LegacyIcon {
    bitmap: Favicon,
}

pub(super) struct SiteIcons {
    images: HashMap<WebOrigin, Arc<gpui::RenderImage>>,
    order: VecDeque<WebOrigin>,
}

impl SiteIcons {
    pub(super) fn load(dir: &Path) -> Self {
        let images = platform::icons::load(dir, CAPACITY);
        let mut icons = Self {
            order: images.keys().cloned().collect(),
            images,
        };
        if let Ok(saved) = local::load::<HashMap<String, LegacyIcon>>(dir, "bookmark-icons.json") {
            for (key, icon) in saved {
                if icons.images.len() == CAPACITY {
                    break;
                }
                if let Some(origin) = WebOrigin::parse(&key)
                    && let Some(image) = icon.bitmap.image()
                {
                    icons.seed(origin, image);
                }
            }
        }
        icons
    }

    pub(super) fn seed(&mut self, origin: WebOrigin, image: Arc<gpui::RenderImage>) {
        if self.images.len() < CAPACITY {
            self.insert(origin, image);
        }
    }

    fn insert(
        &mut self,
        origin: WebOrigin,
        image: Arc<gpui::RenderImage>,
    ) -> Option<Arc<gpui::RenderImage>> {
        if let Entry::Vacant(slot) = self.images.entry(origin) {
            self.order.push_back(slot.key().clone());
            slot.insert(image);
        }
        if self.images.len() > CAPACITY {
            return self.images.remove(&self.order.pop_front()?);
        }
        None
    }

    pub(super) fn get(&self, url: &Url) -> Option<Arc<gpui::RenderImage>> {
        self.images.get(&WebOrigin::of(url)?).cloned()
    }
}

impl Shell {
    fn missing_site_icon(&self, document: u32) -> Option<WebOrigin> {
        let page = self.live_pages.iter().find(|p| p.document == document)?;
        let origin = WebOrigin::of(&page.committed.page_url)?;
        (!self.site_icons.images.contains_key(&origin)).then_some(origin)
    }

    pub(super) fn request_icon(&mut self, document: u32) {
        if self.missing_site_icon(document).is_some() {
            self.page.send(format!("favicon {document}"));
        }
    }

    pub(super) fn receive_icon(&mut self, document: u32, icon: Favicon, cx: &mut Context<Self>) {
        let Some(origin) = self.missing_site_icon(document) else {
            return;
        };
        let Some(image) = icon.image() else {
            return;
        };
        if let Some(old) = self.site_icons.insert(origin, image) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn legacy_icons_are_shared_only_within_their_web_origin() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let bookmarks = dir.path().join("bookmark-icons.json");
        let saved =
            r#"{"https://example.test":{"bitmap":{"width":1,"height":1,"bgra":"AQID/w=="}}}"#;
        fs::write(&bookmarks, saved)?;
        fs::write(
            dir.path().join("favorites.json"),
            r#"[{"home":"https://other.test/home","title":"Other","icon":{"width":1,"height":1,"bgra":"BAUG/w=="}}]"#,
        )?;
        let mut icons = SiteIcons::load(dir.path());
        Favorites::load(dir.path()).seed_icons(&mut icons);
        let lookup = |url: &str| icons.get(&Url::parse(url).unwrap());
        assert_eq!(
            lookup("https://example.test:443/page")
                .unwrap()
                .as_bytes(0)
                .unwrap(),
            [1, 2, 3, 255]
        );
        assert_eq!(
            lookup("https://other.test/page")
                .unwrap()
                .as_bytes(0)
                .unwrap(),
            [4, 5, 6, 255]
        );
        assert!(lookup("http://example.test/page").is_none());
        assert!(lookup("https://example.test:444/page").is_none());
        assert_eq!(fs::read_to_string(bookmarks)?, saved);
        Ok(())
    }
}
