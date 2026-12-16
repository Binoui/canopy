use super::*;
use std::time::{Duration, Instant};

const HOLD: Duration = Duration::from_millis(150);
const PARKED: usize = 3;

pub(super) fn page_image(f: &Update, fit: ObjectFit) -> gpui::Canvas<()> {
    let image = f.image.clone();
    let size = gpui::size(f.size.0.into(), f.size.1.into());
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let fitted = fit.get_bounds(bounds, size);
            let _ = window.paint_image(bounds, fitted, Default::default(), image, 0, false);
        },
    )
    .size_full()
}

enum Paint {
    Early,
    Live,
    Held(Instant),
}

struct Surface {
    document: u32,
    frame: Update,
    paint: Paint,
}

#[derive(Default)]
pub(super) struct Surfaces(Vec<Surface>);

impl Surfaces {
    fn take(&mut self, doc: u32) -> Option<Surface> {
        let index = self.0.iter().position(|s| s.document == doc)?;
        Some(self.0.remove(index))
    }

    pub(super) fn clear(&mut self, cx: &mut App) {
        for surface in self.0.drain(..) {
            cx.drop_image(surface.frame.image, None);
        }
    }

    pub(super) fn release(&mut self, doc: u32, cx: &mut App) {
        if let Some(old) = self.take(doc) {
            cx.drop_image(old.frame.image, None);
        }
    }

    pub(super) fn live(&self, doc: u32) -> Option<&Update> {
        self.0
            .iter()
            .find(|s| s.document == doc && matches!(s.paint, Paint::Live))
            .map(|s| &s.frame)
    }

    pub(super) fn held(&self, doc: u32, now: Instant) -> Option<&Update> {
        let s = self.0.iter().find(|s| s.document == doc)?;
        match s.paint {
            Paint::Held(until) if now < until => Some(&s.frame),
            _ => None,
        }
    }

    fn paint(&mut self, frame: Update, known: bool) -> Option<Update> {
        let document = frame.document?;
        let old = self.take(document);
        self.0.insert(
            0,
            Surface {
                document,
                frame,
                paint: if known { Paint::Live } else { Paint::Early },
            },
        );
        old.map(|s| s.frame)
    }

    fn commit(
        &mut self,
        previous: u32,
        doc: u32,
        continuing: Option<&Url>,
        url: &Url,
        now: Instant,
    ) -> Option<Update> {
        let same_origin = continuing.is_some_and(|from| from.origin() == url.origin());
        if let Some(mut ready) = self.take(doc) {
            if matches!(ready.paint, Paint::Held(_)) {
                if !same_origin || previous != doc {
                    return Some(ready.frame);
                }
            } else {
                ready.paint = Paint::Live;
            }
            self.0.insert(0, ready);
        }
        if previous == doc || previous == 0 {
            return None;
        }
        let old = self.take(previous)?;
        if same_origin && matches!(old.paint, Paint::Live) && self.live(doc).is_none() {
            self.0.insert(
                0,
                Surface {
                    document: doc,
                    frame: old.frame,
                    paint: Paint::Held(now + HOLD),
                },
            );
            None
        } else {
            Some(old.frame)
        }
    }

    fn prune(
        &mut self,
        visible: [Option<u32>; 3],
        open: impl Fn(u32) -> bool,
        now: Instant,
        mut retire: impl FnMut(Update),
    ) {
        let mut parked = 0;
        for old in self.0.extract_if(.., |s| {
            let shown = visible.contains(&Some(s.document));
            match s.paint {
                Paint::Held(until) => return !shown || !open(s.document) || now >= until,
                Paint::Live if !open(s.document) => return true,
                Paint::Live if shown => return false,
                _ => {}
            }
            parked += 1;
            parked > PARKED
        }) {
            retire(old.frame);
        }
    }
}

impl Shell {
    pub(super) fn prune_surfaces(&mut self, cx: &mut Context<Self>) {
        let visible = [self.document, self.panes.other.doc, self.reference_doc()];
        self.surfaces.prune(
            visible,
            |doc| self.live_pages.iter().any(|p| p.document == doc),
            Instant::now(),
            |frame| cx.drop_image(frame.image, None),
        );
        if let Some(doc) = self.pressed
            && (!self.viewing(doc) || self.surfaces.live(doc).is_none())
        {
            self.pressed = None;
            self.panes.link = None;
        }
    }

    pub(super) fn paint(&mut self, frame: Update, cx: &mut Context<Self>) {
        let old = if frame.popup {
            self.popup_frame.replace(frame)
        } else if let Some(doc) = frame.document {
            let known = self.viewing(doc) || self.live_pages.iter().any(|p| p.document == doc);
            let old = self.surfaces.paint(frame, known);
            if old.is_none() {
                self.prune_surfaces(cx);
            }
            old
        } else {
            return;
        };
        if let Some(old) = old {
            cx.drop_image(old.image, None);
        }
        cx.notify();
    }

    pub(super) fn commit_surface(
        &mut self,
        previous: u32,
        doc: u32,
        continuing: Option<&Url>,
        url: &Url,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        if let Some(old) = self.surfaces.commit(previous, doc, continuing, url, now) {
            cx.drop_image(old.image, None);
        }
        if self.surfaces.live(doc).is_none() {
            let generation = self.page.generation;
            cx.spawn(async move |this, cx| {
                async_io::Timer::at(now + HOLD).await;
                let _ = this.update(cx, |shell, cx| {
                    if shell.page.generation == generation
                        && shell.viewing(doc)
                        && shell.surfaces.live(doc).is_none()
                    {
                        shell.panes.viewports.remove(&doc);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canopy_desktop::page::Source;
    use gpui::RenderImage;
    use image::{Frame, RgbaImage};
    use std::sync::Arc;

    fn frame(doc: u32) -> Update {
        Update {
            image: Arc::new(RenderImage::new([Frame::new(RgbaImage::new(1, 1))])),
            size: (1, 1),
            source: Source::CefPaint,
            origin: None,
            document: Some(doc),
            popup: false,
            read_us: 0,
            started_us: 0,
        }
    }

    fn page() -> Url {
        Url::parse("https://garden.test/one").unwrap()
    }

    #[test]
    fn only_a_continuing_same_origin_pane_can_hold_a_frame() {
        let now = Instant::now();
        for (previous, from, to) in [
            (0, None, page()),
            (1, None, page()),
            (1, Some(page()), Url::parse("http://garden.test/").unwrap()),
            (
                1,
                Some(page()),
                Url::parse("https://garden.test:8443/").unwrap(),
            ),
            (1, Some(page()), Url::parse("https://other.test/").unwrap()),
        ] {
            let mut s = Surfaces::default();
            s.paint(frame(1), true);
            s.commit(previous, 2, from.as_ref(), &to, now);
            assert!(s.held(2, now).is_none());
            assert!(s.live(2).is_none());
            assert_eq!(s.live(1).is_some(), previous == 0);
        }
    }

    #[test]
    fn predecessor_is_passive_and_expires_at_150_ms_without_a_paint() {
        let mut s = Surfaces::default();
        let now = Instant::now();
        let first = frame(1);
        let image = first.image.clone();
        s.paint(first, true);
        let next = page().join("two").unwrap();
        s.commit(1, 2, Some(&page()), &next, now);
        assert!(s.live(1).is_none() && s.live(2).is_none());
        let held = s.held(2, now + Duration::from_millis(149)).unwrap();
        assert_eq!(held.document, Some(1));
        assert!(Arc::ptr_eq(&held.image, &image));
        let deadline = now + Duration::from_millis(150);
        assert!(s.held(2, deadline).is_none());
        let mut retired = vec![];
        s.prune(
            [Some(2), None, None],
            |_| true,
            deadline,
            |f| retired.push(f.image),
        );
        assert_eq!(retired.len(), 1);
        assert!(Arc::ptr_eq(&retired[0], &image));
        s.paint(frame(2), true);
        assert_eq!(s.live(2).unwrap().document, Some(2));
    }

    #[test]
    fn the_new_paint_wins_in_either_delivery_order() {
        for early in [false, true] {
            let mut s = Surfaces::default();
            let now = Instant::now();
            s.paint(frame(1), true);
            let retired = if early {
                s.paint(frame(2), false);
                assert!(s.live(2).is_none());
                s.commit(1, 2, Some(&page()), &page(), now)
            } else {
                s.commit(1, 2, Some(&page()), &page(), now);
                assert!(s.held(2, now).is_some());
                s.paint(frame(2), true)
            };
            assert_eq!(retired.unwrap().document, Some(1));
            assert!(s.held(2, now).is_none());
            assert_eq!(s.live(2).unwrap().document, Some(2));
        }
    }

    #[test]
    fn another_rotation_or_switch_cannot_reuse_a_hold() {
        let now = Instant::now();
        for switch in [false, true] {
            let mut s = Surfaces::default();
            s.paint(frame(1), true);
            s.commit(1, 2, Some(&page()), &page(), now);
            if switch {
                s.prune([Some(3), None, None], |_| true, now, |_| {});
                s.commit(2, 2, None, &page(), now);
            } else {
                s.commit(2, 3, Some(&page()), &page(), now);
            }
            assert!(s.held(2, now).is_none() && s.held(3, now).is_none());
            assert!(s.live(2).is_none() && s.live(3).is_none());
        }
    }

    #[test]
    fn split_focus_and_warm_switches_keep_the_right_images_and_evict_old_pages() {
        let mut s = Surfaces::default();
        let now = Instant::now();
        let mut retired = vec![];
        for doc in 1..=12 {
            s.paint(frame(doc), true);
            s.prune(
                [Some(doc), Some(1), Some(2)],
                |_| true,
                now,
                |f| retired.push(f.document.unwrap()),
            );
        }
        assert_eq!(retired, [3, 4, 5, 6, 7, 8]);
        s.commit(11, 11, None, &page(), now);
        s.prune(
            [Some(2), Some(11), Some(1)],
            |doc| doc != 12,
            now,
            |f| retired.push(f.document.unwrap()),
        );
        assert_eq!(retired.last(), Some(&12));
        assert!(s.live(12).is_none());
        for doc in [1, 2, 11] {
            assert_eq!(s.live(doc).unwrap().document, Some(doc));
        }
        s.commit(2, 13, Some(&page()), &page(), now);
        assert_eq!(s.held(13, now).unwrap().document, Some(2));
        assert!(s.live(13).is_none());
        assert_eq!(s.live(11).unwrap().document, Some(11));
    }
}
