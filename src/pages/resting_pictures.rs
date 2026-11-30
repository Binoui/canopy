use std::{collections::HashMap, rc::Rc, time::Instant};

use crate::{
    browser::{Browser, TreeId, VisitId},
    pixels::{save_jpeg, Pixels},
};

use super::{snapshot::SnapshotIdentity, LivePage, PageEvent, Pages, SnapshotSource};

// One 4K viewport fits in the raw pixel budget, at either 1x or 2x.
const RAW_LIMIT: usize = 36 * 1024 * 1024;
// 128 full-size JPEGs fit in the per-window budget.
const JPEG_LIMIT: usize = 64 * 1024;
const READY_LIMIT: usize = 128 * JPEG_LIMIT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RestKey {
    pub tree: TreeId,
    pub visit: VisitId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RestImage {
    pub key: RestKey,
    pub revision: u64,
}

struct Ready {
    image: RestImage,
    bytes: Vec<u8>,
}

struct Capture {
    key: RestKey,
    valid: bool,
    view: &'static str,
    started: Instant,
    raw_bytes: u64,
    scale: i32,
}

struct Demand {
    ticket: u64,
    key: RestKey,
    tried: Option<SnapshotIdentity>,
}

#[derive(Default)]
pub(super) struct RestingPictures {
    ready: HashMap<TreeId, Ready>,
    ready_bytes: usize,
    revision: u64,
    capture: Option<Capture>,
    demand: Option<Demand>,
}

impl RestingPictures {
    fn reconcile(&mut self, rests: &HashMap<TreeId, VisitId>) {
        let current = |key: RestKey| rests.get(&key.tree) == Some(&key.visit);
        self.ready.retain(|_, ready| {
            let keep = current(ready.image.key);
            if !keep {
                self.ready_bytes -= ready.bytes.len();
            }
            keep
        });
        if let Some(capture) = &mut self.capture {
            // A rest that changes away and back cannot revive a capture.
            capture.valid &= current(capture.key);
        }
    }

    fn ready(&self, key: RestKey) -> Option<&Ready> {
        self.ready.get(&key.tree).filter(|r| r.image.key == key)
    }

    fn complete(
        &mut self,
        capture: &Capture,
        result: Result<Vec<u8>, &'static str>,
    ) -> &'static str {
        match result {
            Ok(bytes) if capture.valid => self.store(capture.key, bytes),
            Ok(_) => "stale",
            Err(error) => error,
        }
    }

    fn store(&mut self, key: RestKey, bytes: Vec<u8>) -> &'static str {
        let previous = self.ready.get(&key.tree);
        if previous.is_some_and(|r| r.image.key == key && r.bytes == bytes) {
            return "unchanged";
        }
        let replaced = previous.map_or(0, |r| r.bytes.len());
        let total = self.ready_bytes - replaced + bytes.len();
        if bytes.len() > JPEG_LIMIT || total > READY_LIMIT {
            return "ready-limit";
        }
        self.revision += 1;
        self.ready.insert(
            key.tree,
            Ready {
                image: RestImage {
                    key,
                    revision: self.revision,
                },
                bytes,
            },
        );
        self.ready_bytes = total;
        "stored"
    }
}

impl Pages {
    fn committed_rests(&self) -> HashMap<TreeId, VisitId> {
        self.read(Browser::open_tab_rests).unwrap_or_default()
    }

    pub(super) fn reconcile_resting_pictures(&self) {
        let mut pictures = self.resting_pictures.borrow_mut();
        if pictures.capture.is_some() || !pictures.ready.is_empty() {
            pictures.reconcile(&self.committed_rests());
        }
    }

    pub(super) fn capture_leaving_rest(&self, outgoing: &Rc<LivePage>, incoming: &LivePage) {
        if self.resting_pictures.borrow().capture.is_some() {
            return;
        }
        let (Some(visit), Some(next)) = (outgoing.current_visit(), incoming.current_visit()) else {
            return;
        };
        if visit == next {
            return;
        }
        // Selection has committed. In a same-tree switch only the incoming visit is its rest.
        let rests = self.committed_rests();
        self.resting_pictures.borrow_mut().reconcile(&rests);
        if let Some((tree, _)) = rests.into_iter().find(|&(_, rest)| rest == visit) {
            if let Some(source) = self.snapshot_source_for(outgoing) {
                self.capture_rest(RestKey { tree, visit }, source, "outgoing");
            }
        }
    }

    pub(crate) fn request_rest_picture(&self, wanted: Option<(u64, RestKey)>) {
        {
            let mut pictures = self.resting_pictures.borrow_mut();
            if pictures.demand.as_ref().map(|d| (d.ticket, d.key)) != wanted {
                pictures.demand = wanted.map(|(ticket, key)| Demand {
                    ticket,
                    key,
                    tried: None,
                });
            }
        }
        self.fill_rest_picture();
    }

    fn fill_rest_picture(&self) {
        let (key, tried) = {
            let pictures = self.resting_pictures.borrow();
            let Some(demand) = &pictures.demand else {
                return;
            };
            if pictures.capture.is_some() || pictures.ready(demand.key).is_some() {
                return;
            }
            (demand.key, demand.tried)
        };
        let Some(source) = self.snapshot_source(key.visit) else {
            return;
        };
        if Some(source.identity()) == tried
            || self.committed_rests().get(&key.tree) != Some(&key.visit)
        {
            return;
        }
        self.resting_pictures
            .borrow_mut()
            .demand
            .as_mut()
            .unwrap()
            .tried = Some(source.identity());
        self.capture_rest(key, source, "retained");
    }

    fn capture_rest(&self, key: RestKey, source: SnapshotSource, view: &'static str) {
        let started = Instant::now();
        let (raw_bytes, scale) = source.allocation().unwrap_or_default();
        self.resting_pictures.borrow_mut().capture = Some(Capture {
            key,
            valid: true,
            view,
            started,
            raw_bytes,
            scale,
        });
        if raw_bytes == 0 || raw_bytes > RAW_LIMIT as u64 {
            self.finish_rest_picture(Err("allocation"));
            return;
        }
        let weak = self.me.clone();
        source.snapshot(&gio::Cancellable::new(), move |surface| {
            let Some(pages) = weak.upgrade() else { return };
            let Some(surface) = surface else {
                pages.finish_rest_picture(Err("snapshot"));
                return;
            };
            let Some(pixels) = Pixels::copy_top(surface, RAW_LIMIT) else {
                pages.finish_rest_picture(Err("raw-pixels"));
                return;
            };
            let worker = gio::spawn_blocking(move || encode(pixels, scale));
            glib::MainContext::default().spawn_local(async move {
                let result = worker.await.unwrap_or(Err("worker"));
                if let Some(pages) = weak.upgrade() {
                    pages.finish_rest_picture(result);
                }
            });
        });
    }

    fn finish_rest_picture(&self, result: Result<Vec<u8>, &'static str>) {
        self.reconcile_resting_pictures();
        let mut pictures = self.resting_pictures.borrow_mut();
        let capture = pictures.capture.take().unwrap();
        let bytes = result.as_ref().map_or(0, Vec::len);
        let status = pictures.complete(&capture, result);
        glib::g_debug!(
            "canopy-tab-preview",
            "view={} tree={} visit={} raw_bytes={} scale={} result={} bytes={} ready_bytes={} ms={:.2}",
            capture.view, capture.key.tree.root(), capture.key.visit, capture.raw_bytes, capture.scale,
            status, bytes, pictures.ready_bytes, capture.started.elapsed().as_secs_f64() * 1_000.,
        );
        drop(pictures);
        if status == "stored" {
            self.receive(PageEvent::Changed);
        }
        self.fill_rest_picture();
    }

    pub(crate) fn rest_picture(&self, key: RestKey) -> Option<RestImage> {
        Some(self.resting_pictures.borrow().ready(key)?.image)
    }

    pub(crate) fn rest_picture_bytes(&self, image: RestImage) -> Option<Vec<u8>> {
        self.reconcile_resting_pictures();
        let pictures = self.resting_pictures.borrow();
        let ready = pictures.ready(image.key)?;
        (ready.image == image).then(|| ready.bytes.clone())
    }
}

fn encode(pixels: Pixels, scale: i32) -> Result<Vec<u8>, &'static str> {
    let rgb = pixels.rgb();
    let scaled = rgb
        .scale_simple(
            300 * scale,
            150 * scale,
            gtk::gdk_pixbuf::InterpType::Bilinear,
        )
        .ok_or("scale")?;
    if scaled.read_pixel_bytes().iter().all(|&pixel| pixel == 0) {
        return Err("black");
    }
    for quality in ["88", "75", "60", "45"] {
        let jpeg = save_jpeg(&scaled, quality).ok_or("jpeg")?;
        if jpeg.len() <= JPEG_LIMIT {
            return Ok(jpeg);
        }
    }
    Err("jpeg-limit")
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::{cairo, gdk_pixbuf::PixbufLoader, prelude::*};

    fn key() -> RestKey {
        let visit = ulid::Ulid::new().to_string().parse().unwrap();
        RestKey {
            tree: TreeId(visit),
            visit,
        }
    }

    #[test]
    fn published_revision_expires_on_changed_rest_and_removed_tab() {
        let mut pictures = RestingPictures::default();
        let key = key();
        pictures.store(key, vec![1]);
        let first = pictures.ready(key).unwrap().image;
        pictures.store(key, vec![1]);
        assert_eq!(pictures.ready(key).unwrap().image, first);
        pictures.store(key, vec![2]);
        assert_ne!(pictures.ready(key).unwrap().image, first);

        let next = key.tree.root();
        let different = ulid::Ulid::new().to_string().parse().unwrap();
        pictures.reconcile(&HashMap::from([(key.tree, different)]));
        assert!(pictures.ready(key).is_none());

        pictures.store(key, vec![3]);
        let restored = pictures.ready(key).unwrap().image;
        pictures.reconcile(&HashMap::new());
        assert!(pictures.ready(key).is_none());
        pictures.reconcile(&HashMap::from([(key.tree, next)]));
        assert!(pictures.ready(key).is_none());
        pictures.store(key, vec![3]);
        assert_ne!(pictures.ready(key).unwrap().image, restored);
    }

    #[test]
    fn capture_stays_busy_and_cannot_publish_if_the_rest_left_and_returned() {
        let mut pictures = RestingPictures::default();
        let key = key();
        pictures.capture = Some(Capture {
            key,
            valid: true,
            view: "outgoing",
            started: Instant::now(),
            raw_bytes: 100,
            scale: 1,
        });
        pictures.reconcile(&HashMap::new());
        pictures.reconcile(&HashMap::from([(key.tree, key.visit)]));
        let capture = pictures
            .capture
            .take()
            .expect("the job still owns its reservation");
        assert_eq!(pictures.complete(&capture, Ok(vec![1])), "stale");
        assert!(pictures.ready(key).is_none());
    }

    #[test]
    fn ready_bytes_are_capped_and_removing_a_tab_frees_space() {
        let mut pictures = RestingPictures::default();
        let mut rests = HashMap::new();
        for _ in 0..READY_LIMIT / JPEG_LIMIT {
            let key = key();
            rests.insert(key.tree, key.visit);
            assert_eq!(pictures.store(key, vec![0; JPEG_LIMIT]), "stored");
        }
        let extra = key();
        assert_eq!(pictures.store(extra, vec![0; 1]), "ready-limit");
        let removed = *rests.keys().next().unwrap();
        rests.remove(&removed);
        pictures.reconcile(&rests);
        assert_eq!(
            pictures.store(extra, vec![0; JPEG_LIMIT + 1]),
            "ready-limit"
        );
        assert_eq!(pictures.store(extra, vec![0; JPEG_LIMIT]), "stored");
        assert_eq!(pictures.ready_bytes, READY_LIMIT);
    }

    #[test]
    fn jpeg_keeps_the_top_of_the_viewport_and_flattens_alpha() {
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 400, 400).unwrap();
        {
            let cr = cairo::Context::new(&surface).unwrap();
            cr.set_source_rgba(1., 0., 0., 0.5);
            cr.rectangle(0., 0., 400., 200.);
            cr.fill().unwrap();
            cr.set_source_rgb(0., 0., 1.);
            cr.rectangle(0., 200., 400., 200.);
            cr.fill().unwrap();
        }
        assert!(Pixels::copy_top(surface.as_ref().clone(), 400 * 400 * 4 - 1).is_none());
        let pixels = Pixels::copy_top(surface.as_ref().clone(), RAW_LIMIT).unwrap();
        let jpeg = encode(pixels, 2).unwrap();
        assert!(jpeg.len() <= JPEG_LIMIT);
        let loader = PixbufLoader::with_type("jpeg").unwrap();
        loader.write(&jpeg).unwrap();
        loader.close().unwrap();
        let picture = loader.pixbuf().unwrap();
        assert_eq!((picture.width(), picture.height()), (600, 300));
        let bytes = picture.read_pixel_bytes();
        for y in [0, 150, 299] {
            let offset = (y * picture.rowstride()) as usize;
            let [r, g, b] = bytes[offset..offset + 3] else {
                unreachable!()
            };
            assert!(
                r > 245 && (120..=135).contains(&g) && (120..=135).contains(&b),
                "{r} {g} {b}"
            );
        }
    }

    #[test]
    fn blank_snapshot_does_not_encode_a_picture() {
        let transparent = cairo::ImageSurface::create(cairo::Format::ARgb32, 100, 100).unwrap();
        assert!(Pixels::copy_top(transparent.as_ref().clone(), RAW_LIMIT).is_none());
        let black = cairo::ImageSurface::create(cairo::Format::Rgb24, 100, 100).unwrap();
        let pixels = Pixels::copy_top(black.as_ref().clone(), RAW_LIMIT).unwrap();
        assert_eq!(encode(pixels, 1), Err("black"));
    }
}
