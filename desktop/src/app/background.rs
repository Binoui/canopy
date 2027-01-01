//! Loads waiting pages behind the one being read, so their names, icons and pictures are ready
//! and opening one is immediate.

use super::*;
use canopy::{
    address::web_url,
    browser::{Document, Navigation},
    budget::{self, Budget, Droppable},
};
use gpui::RenderImage;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

const LOADS: usize = 3;
/// What one more page may need before the next measurement shows its real size.
const RESERVE: u64 = 256 * 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(20);
const SAMPLE_AGE: Duration = Duration::from_secs(2);

struct Loading {
    visit: VisitId,
    load: Load,
    since: Instant,
}

#[derive(Default)]
struct Memory {
    budget: Option<Budget>,
    used: Option<(Instant, u64)>,
    starts: u64,
    sampling: bool,
}

impl Memory {
    fn admits(&self) -> bool {
        let (Some(budget), Some((_, used))) = (self.budget, self.used) else {
            return false;
        };
        used + (self.starts + 1) * RESERVE <= budget.bytes()
    }

    /// Pages that started before the sample began are part of `used`, unless they still load.
    fn measured(&mut self, used: u64, before: u64, loading: usize) {
        self.used = Some((Instant::now(), used));
        self.starts = (self.starts - before).max(loading as u64);
    }
}

#[derive(Default)]
pub(super) struct Background {
    /// Links asked for in this run, newest last. Pages left waiting by an earlier run stay unloaded.
    queue: Vec<VisitId>,
    loads: Vec<Loading>,
    memory: Memory,
    pictures: HashMap<VisitId, Arc<RenderImage>>,
}

impl Background {
    pub(super) fn new() -> Self {
        Self {
            memory: Memory {
                budget: Budget::of_machine().ok(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub(super) fn loading(&self, visit: VisitId) -> bool {
        self.loads.iter().any(|l| l.visit == visit)
    }

    pub(super) fn picture(&self, visit: VisitId) -> Option<Arc<RenderImage>> {
        self.pictures.get(&visit).cloned()
    }

    fn take_request(&mut self, request: u32) -> Option<VisitId> {
        let index = self.loads.iter().position(|l| l.load.id == request)?;
        Some(self.loads.remove(index).visit)
    }

    pub(super) fn crashed(&mut self, request: u32) {
        self.take_request(request);
    }
}

fn form_url(address: &str) -> Option<Url> {
    web_url(address)
        .ok()
        .filter(|url| url.username().is_empty() && url.password().is_none())
}

fn picture(jpeg: &str) -> Option<Arc<RenderImage>> {
    use base64::prelude::{BASE64_STANDARD, Engine as _};
    let bytes = BASE64_STANDARD.decode(jpeg).ok()?;
    let mut pixels = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
        .ok()?
        .into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

impl Shell {
    pub(super) fn load_later(&mut self, visit: VisitId, cx: &mut Context<Self>) {
        self.background.queue.push(visit);
        let fresh = (self.background.memory.used).is_some_and(|(at, _)| at.elapsed() < SAMPLE_AGE);
        if fresh {
            self.load_waiting();
        } else {
            self.sample_memory(cx);
        }
    }

    fn still_waiting(&self, visit: VisitId) -> bool {
        self.forest.is_waiting(visit)
            && !self.organization.closed.contains(&visit)
            && self
                .forest
                .tree_of(visit)
                .and_then(|id| self.forest.tree(id))
                .is_some_and(|tree| tree.place.is_tab())
    }

    fn load_waiting(&mut self) {
        if !self.imports.ready || self.page.run().is_none() {
            return;
        }
        while self.background.loads.len() < LOADS && self.background.memory.admits() {
            let Some(visit) = self.background.queue.pop() else {
                return;
            };
            if !self.still_waiting(visit) || self.doc_for(visit).is_some() {
                continue;
            }
            let Some(url) = self
                .forest
                .visit(visit)
                .map(|v| v.url.clone())
                .filter(|url| tab_kind(url) == TabKind::Web)
            else {
                continue;
            };
            let request = self.next_load_id();
            self.background.memory.starts += 1;
            self.page.send(format!("preload {request} {url}"));
            self.background.loads.push(Loading {
                visit,
                load: Load::new(request, url, Target::Load { scroll: 0 }),
                since: Instant::now(),
            });
        }
    }

    /// Hands a page that is still loading to the reader who has just asked for it.
    pub(super) fn take_background_load(&mut self) -> Option<Load> {
        let visit = self.tree.view.restoring(&self.tree.browser)?;
        let loads = &mut self.background.loads;
        let index = loads.iter().position(|l| l.visit == visit)?;
        let load = loads.remove(index).load;
        self.page.send(format!("claim {}", load.id));
        Some(load)
    }

    /// Stops work for pages that were opened, closed or never answered.
    pub(super) fn prune_background(&mut self) {
        let mut queue = std::mem::take(&mut self.background.queue);
        queue.retain(|visit| self.still_waiting(*visit));
        self.background.queue = queue;
        for loading in std::mem::take(&mut self.background.loads) {
            if self.still_waiting(loading.visit)
                && (loading.load.id >= FIRST_FORM_REQUEST || loading.since.elapsed() < PATIENCE)
            {
                self.background.loads.push(loading);
            } else {
                self.page.send(format!("stop {}", loading.load.id));
            }
        }
    }

    pub(super) fn prune_pictures(&mut self, cx: &mut App) {
        let mut pictures = std::mem::take(&mut self.background.pictures);
        for (_, old) in pictures.extract_if(|visit, _| !self.still_waiting(*visit)) {
            cx.drop_image(old, None);
        }
        self.background.pictures = pictures;
    }

    /// The waiting page this document holds, if nobody has opened it yet.
    pub(super) fn unseen(&self, document: u32) -> Option<VisitId> {
        let page = self.live_pages.iter().find(|p| p.document == document)?;
        let visit = page.committed.visit;
        (self.forest.is_waiting(visit) && !self.viewing(document)).then_some(visit)
    }

    /// A waiting page's own changes leave the selection, tabs and scroll positions alone.
    fn refresh_waiting(&mut self) -> Result<()> {
        self.replication.poke();
        self.forest = self.tree.forest()?;
        Ok(())
    }

    pub(super) fn drop_background(&mut self) {
        self.background.queue.clear();
        for loading in std::mem::take(&mut self.background.loads) {
            if loading.load.id >= FIRST_FORM_REQUEST {
                self.dismiss_form(loading.visit);
            }
        }
        if let Some(visit) = self.pending_form() {
            self.dismiss_form(visit);
        }
    }

    pub(super) fn form_in_flight(&self, visit: VisitId) -> bool {
        self.pending_form() == Some(visit)
            || self
                .background
                .loads
                .iter()
                .any(|l| l.visit == visit && l.load.id >= FIRST_FORM_REQUEST)
    }

    pub(super) fn pending_form(&self) -> Option<VisitId> {
        self.loading
            .as_ref()
            .filter(|l| l.id >= FIRST_FORM_REQUEST)?;
        self.tree.view.restoring(&self.tree.browser)
    }

    pub(super) fn dismiss_form(&mut self, visit: VisitId) {
        if self.still_waiting(visit)
            && let Err(error) = self
                .tree
                .browser
                .dismiss(visit)
                .and_then(|_| self.refresh())
        {
            self.notice(error.to_string());
        }
    }

    pub(super) fn form_failed(&mut self, request: u32) -> bool {
        if self.loading.as_ref().is_some_and(|l| l.id == request) {
            self.cancel();
        } else if let Some(visit) = self.background.take_request(request) {
            self.dismiss_form(visit);
            self.load_waiting();
        } else {
            return false;
        }
        true
    }

    fn accept_form_tab(
        &mut self,
        document: u32,
        request: u32,
        url: &str,
        cx: &mut Context<Self>,
    ) -> Result<bool> {
        let Some(view) = Self::reading(
            self.document.filter(|_| self.loading.is_none()),
            &self.tree.view,
            &self.panes,
            document,
        ) else {
            return Ok(false);
        };
        let Some(url) = form_url(url) else {
            return Ok(false);
        };
        let Some(visit) = view.queue(&mut self.tree.browser, url.clone(), "")? else {
            return Ok(false);
        };
        if let Err(error) = self.queued(Some(visit), false, cx) {
            self.tree.browser.dismiss(visit)?;
            return Err(error);
        }
        self.background.loads.push(Loading {
            visit,
            load: Load::new(request, url, Target::Load { scroll: 0 }),
            since: Instant::now(),
        });
        Ok(true)
    }

    fn replace_form_target(&mut self, visit: VisitId, url: &str) -> Result<Option<Document>> {
        let Some(url) = form_url(url) else {
            return Ok(None);
        };
        let mut navigation = Navigation::default();
        self.tree.browser.restore(&mut navigation, visit)?;
        let ticket = navigation
            .pending_ticket()
            .context("Missing named form target")?;
        navigation.started(ticket);
        self.tree
            .browser
            .commit_load(&mut navigation, ticket, url, Visibility::Hidden)?;
        Ok(navigation.current)
    }

    pub(super) fn observe_background(
        &mut self,
        event: &Event,
        cx: &mut Context<Self>,
    ) -> Result<bool> {
        match event {
            Event::FormTab {
                document,
                request,
                url,
            } => {
                if *request < FIRST_FORM_REQUEST
                    || self.loading.as_ref().is_some_and(|l| l.id == *request)
                    || self.background.loads.iter().any(|l| l.load.id == *request)
                {
                    return Ok(true);
                }
                let accepted = self.accept_form_tab(*document, *request, url, cx);
                if !matches!(accepted, Ok(true)) {
                    self.page.send(format!("stop {request}"));
                }
                accepted.map(|_| true)
            }
            Event::Commit {
                request,
                previous,
                document,
                url,
                history,
            } => {
                let reuse = *request == 0 && history.named_target_reuse && !self.viewing(*previous);
                let visit = if *request != 0 {
                    self.background.take_request(*request)
                } else if reuse {
                    self.live_pages
                        .iter()
                        .find(|p| p.document == *previous)
                        .map(|p| p.committed.visit)
                } else {
                    self.unseen(*previous)
                };
                let Some(visit) = visit else {
                    return Ok(false);
                };
                let arrived = if self.still_waiting(visit) {
                    web_url(url).and_then(|url| {
                        self.tree
                            .arrive_unseen(visit, *document, url, history)
                            .map(Some)
                    })
                } else if reuse && !self.forest.is_waiting(visit) {
                    self.replace_form_target(visit, url)
                } else {
                    Ok(None)
                };
                if let Ok(Some(page)) = arrived {
                    if *request != 0 {
                        self.page.send(format!("park {document}"));
                    }
                    self.refresh_waiting()?;
                    self.remember_document(*document, page, None, *previous, Some(history), cx);
                    self.apply_mute();
                    if let Some(Target::Select {
                        document: wanted,
                        step,
                    }) = self.loading.as_ref().map(|l| l.target)
                        && wanted == *previous
                        && *previous != *document
                    {
                        self.retry(Target::Select {
                            document: *document,
                            step,
                        })?;
                    }
                } else {
                    self.end_document(*previous, cx);
                    self.page.send(format!("discard {document}"));
                    if *request >= FIRST_FORM_REQUEST {
                        self.dismiss_form(visit);
                    }
                }
                self.load_waiting();
                Ok(true)
            }
            Event::Title { document, title } => {
                let Some(visit) = self.unseen(*document) else {
                    return Ok(false);
                };
                let stale = self.forest.visit(visit).is_some_and(|v| v.title != *title);
                if stale
                    && let Some(page) = self.live_pages.iter().find(|p| p.document == *document)
                {
                    tree::View::from_document(page.committed.clone())
                        .title(&mut self.tree.browser, title)?;
                    self.refresh_waiting()?;
                }
                Ok(true)
            }
            // The link stays waiting. Opening it reports the failure or saves the download.
            Event::Failed { request, .. } | Event::PreloadAuth { request }
                if self.background.loads.iter().any(|l| l.load.id == *request) =>
            {
                self.background.crashed(*request);
                self.load_waiting();
                Ok(true)
            }
            Event::Picture { document, jpeg } => {
                if let Some(visit) = self.unseen(*document) {
                    let jpeg = jpeg.clone();
                    cx.spawn(async move |this, cx| {
                        let image = cx.background_spawn(async move { picture(&jpeg) }).await;
                        let _ = this.update(cx, |s, cx| {
                            if let Some(image) = image
                                && s.still_waiting(visit)
                                && let Some(old) = s.background.pictures.insert(visit, image)
                            {
                                cx.drop_image(old, None);
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Whether the next regular check should measure memory for a page that is ready to load.
    pub(super) fn wants_memory(&mut self) -> bool {
        self.prune_background();
        !self.background.queue.is_empty()
    }

    pub(super) fn sample_memory(&mut self, cx: &mut Context<Self>) {
        let memory = &mut self.background.memory;
        if memory.budget.is_none() || std::mem::replace(&mut memory.sampling, true) {
            return;
        }
        let before = memory.starts;
        cx.spawn(async move |this, cx| {
            let used = cx.background_spawn(async { budget::measure() }).await;
            let _ = this.update(cx, |s, cx| {
                let loading = s.background.loads.len();
                s.background.memory.sampling = false;
                if let Ok(used) = used {
                    s.background.memory.measured(used, before, loading);
                    s.load_waiting();
                    s.relieve_memory(used, cx);
                }
            });
        })
        .detach();
    }

    fn can_evict(&self, page: &LivePage) -> bool {
        let waiting_post = self.forest.is_waiting(page.committed.visit)
            && page
                .history
                .current()
                .and_then(|id| page.history.entry(id))
                .is_some_and(|entry| entry.post);
        !self.viewing(page.document) && !self.in_use(page.document) && !waiting_post
    }

    fn relieve_memory(&mut self, used: u64, cx: &mut Context<Self>) {
        let Some(budget) = self.background.memory.budget else {
            return;
        };
        if used <= budget.bytes() || self.loading.is_some() {
            return;
        }
        let pages = self
            .live_pages
            .iter()
            .enumerate()
            .filter(|(_, page)| self.can_evict(page))
            .map(|(index, p)| Droppable {
                page: p.document,
                last_shown: index as u64,
                never_seen: self.forest.is_waiting(p.committed.visit),
                audible: p.playing,
                standing: self
                    .forest
                    .standing(p.committed.visit)
                    .unwrap_or(canopy::browser::Standing::Archived),
            })
            .collect::<Vec<_>>();
        if let Some(document) = budget::next_to_drop(used, budget, &pages) {
            self.end_document(document, cx);
            self.prune_surfaces(cx);
            self.page.send(format!("discard {document}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn memory(budget: u64, used: u64) -> Memory {
        Memory {
            budget: Some(Budget::of_total(budget * 8 * MIB)),
            used: Some((Instant::now(), used * MIB)),
            ..Default::default()
        }
    }

    #[test]
    fn waits_for_a_first_measurement() {
        let mut memory = memory(4096, 0);
        assert!(memory.admits());
        memory.used = None;
        assert!(!memory.admits());
    }

    #[test]
    fn every_start_reserves_room_until_it_is_measured() {
        let mut memory = memory(1024, 300);
        assert!(memory.admits());
        memory.starts = 1;
        assert!(memory.admits());
        memory.starts = 2;
        assert!(!memory.admits(), "300 + 3 × 256 MiB is over 1024 MiB");
        memory.measured(500 * MIB, 2, 0);
        assert!(memory.admits());
        assert_eq!(memory.starts, 0);
    }

    #[test]
    fn a_page_that_starts_during_the_sample_or_still_loads_keeps_its_room() {
        let mut memory = memory(2048, 300);
        memory.starts = 3;
        memory.measured(400 * MIB, 2, 0);
        assert_eq!(memory.starts, 1);
        memory.measured(400 * MIB, 1, 2);
        assert_eq!(memory.starts, 2);
    }

    #[test]
    fn pictures_reach_the_window_as_bgra() {
        use base64::prelude::{BASE64_STANDARD, Engine as _};
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(8, 8, image::Rgb([250, 10, 10]))
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let image = picture(&BASE64_STANDARD.encode(jpeg.into_inner())).unwrap();
        let pixel = &image.as_bytes(0).unwrap()[..4];
        assert!(
            pixel[0] < 40 && pixel[2] > 200 && pixel[3] == 255,
            "{pixel:?}"
        );
        assert!(picture("not a picture").is_none());
    }
}
