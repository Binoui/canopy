use std::{collections::VecDeque, rc::Rc};

use gio::prelude::CancellableExt;
use gtk::cairo;
use serde_json::json;

use super::Inner;
use crate::{browser::VisitId, pages::SnapshotSource, pixels::Pixels};

const RAW_BUDGET: u64 = 36 * 1024 * 1024;

#[derive(Default)]
pub(super) struct MapPictures {
    request: u64,
    cancel: gio::Cancellable,
    waiting: VecDeque<Picture>,
    // Cancelled captures still own their pixels until the worker returns.
    captures: usize,
    bytes: u64,
}

struct Picture {
    id: VisitId,
    source: Option<SnapshotSource>,
    edge: i32,
}

impl Drop for MapPictures {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Inner {
    pub(super) fn request_map_pictures(self: &Rc<Self>, request: u64, visits: Vec<VisitId>) {
        let pages = self.pages.upgrade();
        let mut waiting: VecDeque<Picture> = VecDeque::new();
        for id in visits.into_iter().take(8) {
            if waiting.iter().any(|picture| picture.id == id) {
                continue;
            }
            let source = pages
                .as_ref()
                .filter(|_| self.map_draws(id))
                .and_then(|pages| pages.snapshot_source(id));
            waiting.push_back(Picture {
                id,
                source,
                edge: if waiting.len() < 2 { 1440 } else { 460 },
            });
        }
        let old = {
            let mut pictures = self.map_pictures.borrow_mut();
            pictures.request = request;
            pictures.waiting = waiting;
            std::mem::take(&mut pictures.cancel)
        };
        old.cancel();
        self.fill_map_pictures();
    }

    fn map_draws(&self, id: VisitId) -> bool {
        self.frame
            .borrow()
            .as_ref()
            .is_some_and(|f| f.forest.is_drawn(id))
    }

    fn fill_map_pictures(self: &Rc<Self>) {
        loop {
            let mut pictures = self.map_pictures.borrow_mut();
            if pictures.captures >= 2 {
                return;
            }
            let Some(picture) = pictures.waiting.pop_front() else {
                return;
            };
            let request = pictures.request;
            let allocation = picture
                .source
                .as_ref()
                .and_then(SnapshotSource::allocation)
                .filter(|(bytes, _)| (1..=RAW_BUDGET).contains(bytes));
            let (Some(source), Some((bytes, _))) = (&picture.source, allocation) else {
                drop(pictures);
                self.paint_map_picture(request, picture.id, None);
                continue;
            };
            if pictures.bytes + bytes > RAW_BUDGET {
                pictures.waiting.push_front(picture);
                return;
            }
            pictures.captures += 1;
            pictures.bytes += bytes;
            let cancel = pictures.cancel.clone();
            drop(pictures);

            let weak = self.me.clone();
            let identity = source.clone();
            let (id, edge) = (picture.id, picture.edge);
            source.snapshot(&cancel.clone(), move |surface| {
                let worker = surface
                    .filter(|_| !cancel.is_cancelled())
                    .and_then(|surface| copy_pixels(surface, bytes))
                    .map(|pixels| gio::spawn_blocking(move || encode(pixels, edge)));
                glib::MainContext::default().spawn_local(async move {
                    let data = match worker {
                        Some(worker) => worker.await.ok().flatten(),
                        None => None,
                    };
                    let Some(inner) = weak.upgrade() else { return };
                    {
                        let mut pictures = inner.map_pictures.borrow_mut();
                        pictures.captures -= 1;
                        pictures.bytes -= bytes;
                    }
                    if !cancel.is_cancelled() {
                        inner.paint_map_picture(
                            request,
                            id,
                            data.filter(|_| identity.retained() && inner.map_draws(id)),
                        );
                    }
                    inner.fill_map_pictures();
                });
            });
        }
    }

    fn paint_map_picture(&self, request: u64, id: VisitId, data: Option<String>) {
        self.call(
            "mapPicture",
            &[json!(request), json!(id.to_string()), json!(data)],
        );
    }
}

fn copy_pixels(surface: cairo::Surface, reserved: u64) -> Option<Pixels> {
    // The widget can resize between the allocation check and WebKit's reply.
    let image = cairo::ImageSurface::try_from(surface).ok()?;
    let bytes = u64::try_from(image.stride()).ok()? * u64::try_from(image.height()).ok()?;
    if bytes > reserved {
        return None;
    }
    Pixels::copy(image.as_ref().clone())
}

fn encode(pixels: Pixels, edge: i32) -> Option<String> {
    let rgb = pixels.rgb();
    let longest = rgb.width().max(rgb.height());
    let jpeg = if longest <= edge {
        crate::pixels::save_jpeg(&rgb, "88")?
    } else {
        let scale = |n: i32| {
            (f64::from(n) * f64::from(edge) / f64::from(longest))
                .round()
                .max(1.) as i32
        };
        crate::pixels::jpeg(&rgb, scale(rgb.width()), scale(rgb.height()), "88")?
    };
    Some(format!(
        "data:image/jpeg;base64,{}",
        glib::base64_encode(&jpeg)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gdk_pixbuf::{prelude::PixbufLoaderExt, PixbufLoader};

    #[test]
    fn previews_fit_the_long_edge_without_cropping_or_upscaling() {
        for (width, height, edge, expected) in [
            (1600, 900, 1440, (1440, 810)),
            (600, 1200, 460, (230, 460)),
            (320, 200, 460, (320, 200)),
        ] {
            let image = cairo::ImageSurface::create(cairo::Format::Rgb24, width, height).unwrap();
            let surface = image.as_ref();
            let bytes = (width * height * 4) as u64;
            assert!(copy_pixels(surface.clone(), bytes - 1).is_none());
            let pixels = copy_pixels(surface.clone(), bytes).unwrap();
            let data = encode(pixels, edge).unwrap();
            let jpeg = glib::base64_decode(data.strip_prefix("data:image/jpeg;base64,").unwrap());
            let loader = PixbufLoader::with_type("jpeg").unwrap();
            loader.write(&jpeg).unwrap();
            loader.close().unwrap();
            let preview = loader.pixbuf().unwrap();
            assert_eq!((preview.width(), preview.height()), expected);
        }
    }
}
