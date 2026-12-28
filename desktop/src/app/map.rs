use crate::app::{PinScope, Shell, chrome, panes::Placement, surfaces::page_peek};
use canopy::{
    browser::{TabKind, VisitId},
    map::{FlowCard, FlowMap, Room, flow_trees},
};
use gpui::{
    App, Bounds, Context, Div, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, PathBuilder, PinchEvent, Pixels, Point, ScrollEvent,
    Stateful, Window, canvas, div, point, prelude::*, px, rgb,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// The strip at the bottom that the dock covers. Pages start above it.
pub(super) const DOCK: f32 = 58.;

const ACROSS: f32 = 2.;
const DOWN: f32 = 1.6;
const OPEN_DURATION: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(super) struct Map {
    pub(super) detached: bool,
    scope: Option<PinScope>,
    pub(super) origin: Option<VisitId>,
    pub(super) adding: bool,
    hovered: Option<VisitId>,
    finding: bool,
    query: super::Address,
    selected: Option<VisitId>,
    framing: Framing,
    pan: Option<Point<Pixels>>,
}

#[derive(Clone, Copy, Default)]
enum Framing {
    Opening(Instant),
    #[default]
    Pages,
    Fit,
    Manual(Camera),
}

#[derive(Clone, Copy)]
struct Opening {
    size: Point<f32>,
    progress: f32,
}

#[derive(Clone, Copy)]
struct Viewport {
    size: Point<f32>,
    pages: Camera,
    fit: Camera,
}

struct Choice {
    visit: VisitId,
    center: Point<f32>,
    size: Point<f32>,
}

impl Map {
    fn group<'a>(
        &self,
        layout: &'a canopy::layout::Layout,
        tree: canopy::browser::TreeId,
    ) -> Option<&'a canopy::layout::Group> {
        if self.adding {
            return None;
        }
        match self.scope {
            Some(PinScope::Tree(_)) => None,
            Some(PinScope::Session(id)) => layout.session(id).filter(|g| g.trees.contains(&tree)),
            None => layout.group(tree),
        }
    }

    fn find(&self, count: usize, cx: &mut Context<Shell>) -> Option<Div> {
        let searching = !self.query.text().is_empty();
        let typing = searching || self.finding;
        if !typing && !self.adding {
            return None;
        }
        let c = chrome::colors(cx);
        let field = c
            .field()
            .id("map-find")
            .occlude()
            .w(px(320.))
            .h(px(36.))
            .min_w_0()
            .pl(px(12.))
            .pr(px(6.))
            .gap(px(9.))
            .shadow(c.near())
            .cursor_text()
            .child(chrome::icon("search", 15., c.muted))
            .child(chrome::editor(&self.query, "Find a page", cx))
            .when(searching, |s| {
                s.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child(match count {
                            0 => "No matches".to_owned(),
                            n => n.to_string(),
                        }),
                )
            })
            .when(typing, |s| {
                s.child(
                    chrome::tool("close-find", "close", "Clear search    Esc", cx, |s, cx| {
                        if let Some(map) = &mut s.map {
                            map.stop_finding();
                        }
                        cx.notify();
                    })
                    .size(px(24.)),
                )
            })
            .on_click(cx.listener(|s, _, _, cx| {
                s.blur_reference();
                s.mode = super::Mode::Read;
                cx.notify();
            }));
        Some(
            div()
                .absolute()
                .top(px(14.))
                .left_0()
                .right_0()
                .px(px(14.))
                .flex()
                .justify_center()
                .child(field),
        )
    }

    fn stop_finding(&mut self) {
        self.finding = false;
        self.query = Default::default();
        self.selected = self.origin;
        self.hovered = None;
    }

    fn advance(
        &mut self,
        view: &mut Viewport,
        choices: &[Choice],
        now: Instant,
        reduced: bool,
    ) -> Option<Opening> {
        let Framing::Opening(start) = self.framing else {
            return None;
        };
        let elapsed = now.duration_since(start);
        if !reduced
            && !self.adding
            && self.query.text().is_empty()
            && elapsed < OPEN_DURATION
            && let Some(here) = choices.iter().find(|c| Some(c.visit) == self.origin)
        {
            let t = elapsed.div_duration_f32(OPEN_DURATION);
            let remaining = (1. - t).powi(3) * (1. + 3. * t);
            let progress = 1. - remaining;
            let scale = (view.size.x / here.size.x)
                .min(view.size.y / here.size.y)
                .clamp(1., 2.);
            view.pages.scale = 1. + (scale - 1.) * remaining;
            view.pages.center =
                here.center + (view.pages.center - here.center) * (progress / view.pages.scale);
            return Some(Opening {
                size: here.size + (view.size - here.size) * remaining,
                progress,
            });
        }
        self.framing = Framing::Pages;
        None
    }

    fn camera(&self, viewport: Viewport) -> Camera {
        match self.framing {
            Framing::Opening(_) | Framing::Pages => viewport.pages,
            Framing::Fit => viewport.fit,
            Framing::Manual(camera) => camera,
        }
    }

    fn zoom(&mut self, viewport: Viewport, factor: f32, anchor: Point<f32>) {
        if factor != 1. {
            self.framing = Framing::Manual(self.camera(viewport).zoom(factor, anchor));
        }
    }

    fn reveal(&mut self, choice: &Choice, viewport: Viewport) {
        if matches!(self.framing, Framing::Fit) {
            return;
        }
        let camera = self.camera(viewport);
        let revealed = camera.reveal(choice, viewport.size);
        if revealed.center != camera.center {
            self.framing = Framing::Manual(revealed);
        }
    }

    fn start_selection(&mut self, choices: &[Choice], viewport: Viewport) {
        if choices.iter().any(|c| Some(c.visit) == self.selected) {
            return;
        }
        let camera = self.camera(viewport);
        let room = viewport.size / camera.scale;
        let visible = |choice: &Choice| {
            let offset = choice.center - camera.center;
            offset.x.abs() * 2. < room.x + choice.size.x
                && offset.y.abs() * 2. < room.y + choice.size.y
        };
        let best = choices.iter().min_by_key(|choice| {
            let offset = choice.center - camera.center;
            let clipped = camera.reveal(choice, viewport.size).center != camera.center;
            (clipped, !visible(choice), offset.x.hypot(offset.y) as u32)
        });
        self.selected = best.map(|c| c.visit);
        if let Some(choice) = best
            && !visible(choice)
        {
            self.reveal(choice, viewport);
        }
    }

    fn step(&mut self, choices: &[Choice], reverse: bool, viewport: Viewport) {
        if matches!(self.framing, Framing::Opening(_)) {
            self.framing = Framing::Pages;
        }
        let Some(index) = choices.iter().position(|c| Some(c.visit) == self.selected) else {
            return;
        };
        let next = if reverse {
            (index + choices.len() - 1) % choices.len()
        } else {
            (index + 1) % choices.len()
        };
        let choice = &choices[next];
        self.selected = Some(choice.visit);
        self.reveal(choice, viewport);
    }
}

#[derive(Clone, Copy)]
struct Camera {
    center: Point<f32>,
    scale: f32,
}

impl Camera {
    fn pages(layout: &FlowMap, viewport: Point<f32>) -> Self {
        let size = desktop_extent(layout);
        let here = layout
            .cards
            .iter()
            .find(|card| card.here)
            .map_or(size / 2., desktop_center);
        let clamp_into_view = |position: f32, length: f32, room: f32| {
            let margin = room.min(length) / 2.;
            position.clamp(margin, length - margin)
        };
        Self {
            center: point(
                clamp_into_view(here.x, size.x, viewport.x),
                clamp_into_view(here.y, size.y, viewport.y),
            ),
            scale: 1.,
        }
    }

    fn zoom(self, factor: f32, anchor: Point<f32>) -> Self {
        let scale = (self.scale * factor).clamp(self.scale.min(0.1), 2.);
        Self {
            center: self.center + anchor / self.scale - anchor / scale,
            scale,
        }
    }

    fn reveal(mut self, choice: &Choice, viewport: Point<f32>) -> Self {
        let room = (viewport / self.scale - choice.size) / 2.;
        let constrain = |current: f32, target: f32, margin: f32| {
            let margin = margin.max(0.);
            current.clamp(target - margin, target + margin)
        };
        self.center.x = constrain(self.center.x, choice.center.x, room.x);
        self.center.y = constrain(self.center.y, choice.center.y, room.y);
        self
    }
}

fn desktop_extent(layout: &FlowMap) -> Point<f32> {
    point(layout.height as f32 * ACROSS, layout.width as f32 * DOWN)
}

fn desktop_center(card: &FlowCard) -> Point<f32> {
    let r = card.rect;
    point(
        (r.origin.y + r.height / 2.) as f32 * ACROSS,
        (r.origin.x + r.width / 2.) as f32 * DOWN,
    )
}

fn desktop_size(card: &FlowCard) -> Point<f32> {
    point(
        card.rect.height as f32 * ACROSS,
        card.rect.width as f32 * DOWN,
    )
}

const FORK_WIDTH: f32 = 138.;
const CAPTION: f32 = 12.;
/// Cards narrower than this have no room for more than a name.
const NARROW: f32 = 118.;
/// What a narrow card's border and padding take from its name.
const CARD_EDGES: f32 = 12.;
/// How much wider medium text is than regular text.
const STRONG: f32 = 1.04;

struct Caption {
    rect: Bounds<f32>,
    from: Point<f32>,
    to: Point<f32>,
}

/// How wide each letter of `text` is, close enough to choose a box before it is laid out.
fn advances(text: &str, size: f32, cx: &App) -> impl Iterator<Item = f32> {
    let system = cx.text_system();
    let font = system.resolve_font(&gpui::font(super::FONT));
    text.chars().map(move |letter| {
        system
            .advance(font, px(size), letter)
            .map_or(size, |advance| f32::from(advance.width))
    })
}

/// The size of a name on a card with no room for its site.
fn card_text(scale: f32) -> f32 {
    (16. * scale).clamp(10., 12.)
}

/// A name on the two lines of a narrow card, and whether they show all of it.
fn card_lines<'a>(name: &'a str, width: f32, scale: f32, cx: &App) -> (&'a str, &'a str, bool) {
    split_name(name, |text| {
        let mut room = (width - CARD_EDGES) / STRONG;
        advances(text, card_text(scale), cx).all(|advance| {
            room -= advance;
            room >= 0.
        })
    })
}

fn split_name(name: &str, fits: impl Fn(&str) -> bool) -> (&str, &str, bool) {
    if fits(name) {
        return (name, "", true);
    }
    // One shortened line reads better than a break in front of a word that is cut.
    if !name.split_whitespace().take(2).all(&fits) {
        return (name, "", false);
    }
    let breaks = name
        .match_indices(char::is_whitespace)
        .map(|(at, _)| at)
        .take_while(|&at| fits(&name[..at]));
    let (first, rest) = name.split_at(breaks.last().unwrap_or(name.len()));
    let rest = rest.trim_start();
    (first, rest, fits(rest))
}

// Work in screen coordinates so a title stays legible at any zoom.
fn place_caption(
    card: Bounds<f32>,
    viewport: Point<f32>,
    occupied: &[Bounds<f32>],
    width: f32,
    fork: bool,
) -> Option<Caption> {
    let width = width.min(viewport.x - 8.);
    let height = 28.;
    if width < 48. || viewport.y < height + 8. {
        return None;
    }
    let center = card.center();
    let x = (center.x - width / 2.).clamp(4., viewport.x - width - 4.);
    let y = (center.y - height / 2.).clamp(4., viewport.y - height - 4.);
    for gap in [22., 58., 94.] {
        let below = point(x, card.bottom() + gap);
        let above = point(x, card.top() - gap - height);
        let [first, second] = if fork { [below, above] } else { [above, below] };
        for origin in [
            first,
            second,
            point(card.left() - gap - width, y),
            point(card.right() + gap, y),
        ] {
            let rect = Bounds::new(origin, gpui::size(width, height));
            if rect.left() < 4.
                || rect.right() > viewport.x - 4.
                || rect.top() < 4.
                || rect.bottom() > viewport.y - 4.
                || occupied
                    .iter()
                    .any(|other| other.intersects(&rect.dilate(4.)))
            {
                continue;
            }
            let to = point(
                center.x.clamp(rect.left(), rect.right()),
                center.y.clamp(rect.top(), rect.bottom()),
            );
            let from = point(
                to.x.clamp(card.left(), card.right()),
                to.y.clamp(card.top(), card.bottom()),
            );
            let line = Bounds::from_corners(from.min(&to), from.max(&to));
            if !fork || !occupied.iter().any(|r| *r != card && r.intersects(&line)) {
                return Some(Caption { rect, from, to });
            }
        }
    }
    None
}

struct DragPage {
    title: String,
    offset: Point<Pixels>,
}

impl Render for DragPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = chrome::colors(cx);
        div().pl(self.offset.x).pt(self.offset.y).child(
            div()
                .ml_2()
                .mt_2()
                .rounded(px(8.))
                .py(px(6.))
                .px(px(10.))
                .max_w(px(210.))
                .truncate()
                .shadow(c.near())
                .bg(rgb(c.active))
                .text_color(rgb(c.ink))
                .child(self.title.clone()),
        )
    }
}

impl Shell {
    pub(super) fn map_in(&self, detached: bool) -> bool {
        self.map
            .as_ref()
            .is_some_and(|map| map.detached == detached)
    }

    pub(super) fn toggle_map(&mut self, detached: bool, cx: &mut Context<Self>) {
        self.toggle_map_scope(detached, None, cx);
    }

    pub(super) fn toggle_map_scope(
        &mut self,
        detached: bool,
        scope: Option<PinScope>,
        cx: &mut Context<Self>,
    ) {
        self.exit_fullscreen(true, cx);
        let current = self.map.as_ref().filter(|map| map.detached == detached);
        if current.is_some_and(|map| scope.is_none() || scope == map.scope) {
            return self.close_map(cx);
        }
        if self.active().is_none() {
            return;
        }
        let origin = current
            .and_then(|m| m.origin)
            .or_else(|| self.focused_page().map(|page| page.id));
        self.blur_reference();
        self.panes.menu = None;
        self.mode = super::Mode::Read;
        self.map = Some(Map {
            detached,
            scope,
            origin,
            selected: origin,
            framing: if scope.is_some() {
                Framing::Fit
            } else {
                Framing::Opening(Instant::now())
            },
            ..Default::default()
        });
        cx.notify();
    }

    pub(super) fn find_in_map(&mut self, cx: &mut Context<Self>) {
        self.blur_reference();
        self.mode = super::Mode::Read;
        if let Some(map) = &mut self.map {
            map.finding = true;
            map.query.key("select-all", false);
        }
        cx.notify();
    }

    pub(super) fn close_map(&mut self, cx: &mut Context<Self>) {
        if let Some(map) = self.map.take()
            && map.origin.is_some()
            && map.origin == self.reference_visit()
        {
            self.focus_float(cx);
        }
        self.mode = super::Mode::Read;
        cx.notify();
    }

    pub(super) fn map_view(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) -> Div {
        let c = chrome::colors(cx);
        let width = f32::from(bounds.size.width);
        let height = f32::from(bounds.size.height);
        let root = div().relative().size_full().overflow_hidden();
        let map = self.map.as_ref().unwrap();
        let origin = map.origin;
        let Some(tree) = origin
            .and_then(|id| self.forest.tree_of(id))
            .and_then(|id| self.forest.tree(id))
            .or_else(|| self.active())
        else {
            return root
                .flex()
                .items_center()
                .justify_center()
                .child("No open pages");
        };
        let viewport = point(width, (height - DOCK).max(1.));
        let group = map.group(&self.organization.layout, tree.id);
        let trees = group.map_or(std::slice::from_ref(&tree.id), |g| g.trees.as_slice());
        let layout = flow_trees(
            &self.forest,
            tree.id,
            trees,
            origin,
            Room {
                width: (viewport.y / DOWN) as f64,
                height: (viewport.x / ACROSS) as f64,
            },
        );
        let settled = Viewport {
            size: viewport,
            pages: Camera::pages(&layout, viewport),
            fit: Camera {
                center: desktop_extent(&layout) / 2.,
                scale: (layout.scale as f32).min(1.),
            },
        };
        let adding = map.adding;
        let detached = map.detached;
        let query = map.query.text().to_lowercase();
        let choices: Vec<_> = layout
            .cards
            .iter()
            .filter(|card| {
                !adding || (self.can_add_third() && self.pane_label(card.visit).is_none())
            })
            .filter(|card| {
                query.is_empty()
                    || card.label.to_lowercase().contains(&query)
                    || self
                        .organization
                        .label(card.visit)
                        .is_some_and(|name| name.to_lowercase().contains(&query))
                    || self.forest.visit(card.visit).is_some_and(|v| {
                        v.url.as_str().to_lowercase().contains(&query)
                            || v.source
                                .as_ref()
                                .is_some_and(|s| s.link_text.to_lowercase().contains(&query))
                    })
            })
            .map(|card| Choice {
                visit: card.visit,
                center: desktop_center(card),
                size: desktop_size(card),
            })
            .collect();
        let map = self.map.as_mut().unwrap();
        let mut view = settled;
        let opening = map.advance(&mut view, &choices, Instant::now(), cx.reduce_motion());
        map.start_selection(&choices, view);
        let camera = map.camera(view);
        let selected = map.selected;
        let hovered = map.hovered;
        let searching = !query.is_empty();
        let find = map.find(choices.len(), cx);
        let crowded = width < 620. && find.is_some();
        let zoom = (width >= 420. && !crowded).then(|| map_zoom(map.framing, camera, width, cx));
        let middle = bounds.origin.map(f32::from) + viewport / 2.;
        let zoom_at = move |this: &mut Shell,
                            position: Point<Pixels>,
                            factor: f32,
                            cx: &mut Context<Shell>| {
            if let Some(map) = &mut this.map {
                map.zoom(view, factor, position.map(f32::from) - middle);
                cx.notify();
            }
        };
        let end_pan =
            |this: &mut Shell, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Shell>| {
                if let Some(map) = &mut this.map {
                    map.pan = None;
                }
            };
        let plane = div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .cursor_move()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.blur_reference();
                    if let Some(map) = &mut this.map {
                        map.pan = Some(event.position);
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if let Some(map) = &mut this.map
                    && let Some(previous) = map.pan
                {
                    map.pan = event.dragging().then_some(event.position);
                    if event.dragging() && event.position != previous {
                        let mut camera = map.camera(view);
                        camera.center -= (event.position - previous).map(f32::from) / camera.scale;
                        map.framing = Framing::Manual(camera);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(end_pan))
            .on_mouse_up_out(MouseButton::Left, cx.listener(end_pan))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                let steps = match event.delta {
                    gpui::ScrollDelta::Lines(lines) => lines.y.clamp(-1., 1.),
                    gpui::ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 40.,
                };
                zoom_at(this, event.position, 1.2_f32.powf(steps), cx);
            }))
            .on_pinch(cx.listener(move |this, event: &PinchEvent, _, cx| {
                zoom_at(this, event.position, 1. + event.delta, cx);
            }));

        let mut exits = HashMap::new();
        let mut edges = Vec::new();
        let mut cards = Vec::new();
        let mut front = None;
        let mut children = HashMap::new();
        if camera.scale < 0.5 {
            for edge in &layout.edges {
                *children.entry(edge.from).or_insert(0_usize) += 1;
            }
        }
        let mut occupied = Vec::new();
        let mut labels = Vec::new();
        let preview = hovered.or(selected);
        for card in layout.cards {
            let entry = opening.filter(|_| card.here);
            let mut at = viewport / 2. + (desktop_center(&card) - camera.center) * camera.scale;
            let mut size = desktop_size(&card) * camera.scale;
            if let Some(entry) = entry {
                // The page fills the card until it moves, so it starts behind the dock too.
                let dock = DOCK * (1. - entry.progress);
                size = point(entry.size.x, entry.size.y + dock);
                at.y += dock / 2.;
            }
            let corner = at - size / 2.;
            exits.insert(card.visit, point(at.x + size.x / 2., at.y));
            if let Some(parent) = card.parent {
                edges.push((exits[&parent], point(corner.x, at.y), card.on_path));
            }
            if corner.x > viewport.x
                || corner.y > height
                || corner.x + size.x < 0.
                || corner.y + size.y < 0.
            {
                continue;
            }

            let bounds = Bounds::new(corner, gpui::size(size.x, size.y));
            if camera.scale < 0.75 {
                occupied.push(bounds);
                let degree = children.get(&card.visit).copied().unwrap_or_default();
                let name = self.organization.label(card.visit);
                let name = name.unwrap_or(&card.label);
                // A card that shows its own name needs no label as well.
                let named = if size.x >= NARROW {
                    Some(card.visit) != hovered
                } else {
                    camera.scale >= 0.2 && card_lines(name, size.x, camera.scale, cx).2
                };
                if !named && (degree > 1 || Some(card.visit) == preview) {
                    labels.push((degree, card.visit, bounds, name.to_owned()));
                }
            }
            if let Some(entry) = entry {
                let tile = self.map_card(card, bounds, 1., entry.progress, cx);
                front = Some(tile.block_mouse_except_scroll());
            } else {
                cards.push(self.map_card(card, bounds, camera.scale, 1., cx));
            }
        }

        // Place the main forks first so moving the pointer cannot move their targets.
        labels.sort_by_key(|(degree, ..)| std::cmp::Reverse(*degree));
        // Bound collision checks even when thousands of forks fit on screen.
        let limit = 2 * (viewport.x / FORK_WIDTH).ceil() as usize;
        let mut captions = Vec::new();
        for (index, (degree, id, card, title)) in labels.into_iter().enumerate() {
            let active = Some(id) == preview;
            if index >= limit && !active {
                continue;
            }
            let fork = degree > 1 && index < limit;
            let widest = if fork { FORK_WIDTH } else { 212. };
            let text: f32 = advances(&title, CAPTION, cx).sum();
            let width = (text.ceil() + 22.).clamp(48., widest);
            // There is always room for the name of the page under the pointer.
            let place = place_caption(card, viewport, &occupied, width, fork)
                .or_else(|| place_caption(card, viewport, &[], width, false).filter(|_| active));
            let Some(Caption { rect, from, to }) = place else {
                continue;
            };
            occupied.push(rect);
            occupied.push(Bounds::from_corners(from.min(&to), from.max(&to)));
            let color = if active { c.ink } else { c.text };
            let selectable = (fork || Some(id) == selected)
                && (!adding || (self.can_add_third() && self.pane_label(id).is_none()));
            captions.push(
                div()
                    .id(format!("map-caption-{id}"))
                    .absolute()
                    .left(px(rect.left()))
                    .top(px(rect.top()))
                    .w(px(rect.size.width))
                    .h(px(rect.size.height))
                    .bg(rgb(if active { c.active } else { c.tile }))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(if active { c.green } else { c.border }))
                    .text_color(rgb(color))
                    .text_center()
                    .line_height(px(rect.size.height - 2.))
                    .text_size(px(CAPTION))
                    .px_1()
                    .child(div().truncate().child(title))
                    .when(selectable, |s| {
                        s.cursor_pointer()
                            .hover(|s| s.bg(rgb(c.hover)).border_color(rgb(c.muted)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.select_page(id, detached, cx)),
                            )
                    }),
            );
            edges.push((from, to, false));
        }

        let plane = plane
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        if opening.is_some() {
                            window.request_animation_frame();
                        }
                        let absolute = |p: Point<f32>| bounds.origin + p.map(px);
                        let thin = camera.scale.clamp(0.7, 1.);
                        for (from, to, on_path) in edges {
                            let x = (from.x + to.x) / 2.;
                            let stroke = if on_path { 2.4 } else { 1.4 };
                            let mut path = PathBuilder::stroke(px(stroke * thin));
                            path.move_to(absolute(from));
                            path.cubic_bezier_to(
                                absolute(to),
                                absolute(point(x, from.y)),
                                absolute(point(x, to.y)),
                            );
                            if let Ok(path) = path.build() {
                                let color = if on_path {
                                    rgb(c.green)
                                } else {
                                    rgb(c.faint).alpha(0.55)
                                };
                                window.paint_path(path, color);
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(cards)
            .children(front)
            .children(captions);

        root.track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if this.panes.menu.is_some()
                    || this.menu.is_some()
                    || this.focused_reference().is_some()
                    || matches!(this.mode, super::Mode::Row { .. } | super::Mode::Pin(_))
                    || (this.pin_preview.is_some() && event.keystroke.key == "escape")
                    || (event.keystroke.modifiers.shift && event.keystroke.key == "f6")
                {
                    return;
                }
                let Some(map) = &mut this.map else { return };
                let key = event.keystroke.key.as_str();
                let mods = event.keystroke.modifiers;
                let choosing = !mods.control && !mods.platform && !mods.alt;
                let typing = searching || map.finding;
                match key {
                    "left" | "up" | "right" | "down" | "tab" if choosing => {
                        let reverse = matches!(key, "left" | "up") || (key == "tab" && mods.shift);
                        map.hovered = None;
                        map.step(&choices, reverse, settled);
                    }
                    "enter" if choosing => {
                        if let Some(id) = map.selected {
                            this.select_page(id, detached, cx);
                        }
                    }
                    "+" | "=" if !typing => map.zoom(view, 1.25, Point::default()),
                    "-" if !typing => map.zoom(view, 0.8, Point::default()),
                    "0" if !typing => map.framing = Framing::Fit,
                    "escape" if cx.stop_active_drag(window) => {}
                    "escape" if typing => map.stop_finding(),
                    "escape" => this.close_map(cx),
                    "f" if mods.control => {
                        map.finding = true;
                        map.query.key("select-all", false);
                    }
                    _ if choosing || (mods.control && matches!(key, "a" | "x" | "v" | "c")) => {
                        chrome::edit(&mut map.query, None, event, cx);
                        map.hovered = None;
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(plane)
            .children(find)
            .children(zoom)
            .children(self.map_dock(selected, cx))
    }

    /// The bar above the map, in either window.
    pub(super) fn map_bar(&self, start: Div, cx: &mut Context<Self>) -> Div {
        let c = chrome::colors(cx);
        let map = self.map.as_ref();
        let adding = map.is_some_and(|m| m.adding);
        let mut title = div()
            .flex()
            .items_center()
            .min_w_0()
            .px(px(10.))
            .gap(px(8.));
        let name = |text: String| {
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight(550.))
                .child(text)
        };
        if adding {
            title = title.child(name("Choose a page for the third pane".into()));
        } else if let Some(tree) = map
            .and_then(|m| m.origin)
            .and_then(|id| self.forest.tree_of(id))
            .and_then(|id| self.forest.tree(id))
            .or_else(|| self.active())
        {
            let group = map.and_then(|m| m.group(&self.organization.layout, tree.id));
            let pages = group.map_or(tree.page_count, |group| {
                let trees = group.trees.iter().filter_map(|&id| self.forest.tree(id));
                trees.map(|tree| tree.page_count).sum()
            });
            if group.is_none()
                && let Some(page) = self.forest.visit(tree.id.root())
            {
                title = title.child(self.visit_icon(page, 16., cx));
            }
            title = title
                .child(name(group.map_or(&tree.title, |g| &g.title).clone()))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .text_color(rgb(c.muted))
                        .child(chrome::count(pages)),
                );
        }
        let start = start.child(chrome::tool(
            "leave",
            "back",
            "Back to page    Esc",
            cx,
            Self::close_map,
        ));
        let end = div().pr(px(8.)).child(chrome::tool(
            "map-search",
            "search",
            "Find a page    Ctrl+F",
            cx,
            Self::find_in_map,
        ));
        chrome::header_bar(start, title, end)
    }

    /// What to do with the selected page.
    fn map_dock(&self, selected: Option<VisitId>, cx: &mut Context<Self>) -> Option<Div> {
        let c = chrome::colors(cx);
        let map = self.map.as_ref()?;
        let (adding, detached) = (map.adding, map.detached);
        if selected.is_none() && !adding {
            return None;
        }
        let item = |id: String| {
            div()
                .id(id)
                .flex()
                .items_center()
                .h(px(28.))
                .px(px(10.))
                .gap(px(7.))
                .rounded(px(7.))
        };
        let live = |item: Stateful<Div>| item.cursor_pointer().hover(|s| s.bg(rgb(c.border)));
        let mut dock = pill(c);
        if let Some(id) = selected {
            dock = dock.child(
                live(item("map-open".into()))
                    .text_color(rgb(c.text))
                    .font_weight(FontWeight(550.))
                    .child(if adding { "Add" } else { "Open" })
                    .on_click(cx.listener(move |s, _, _, cx| s.select_page(id, detached, cx))),
            );
        }
        if adding {
            dock = dock.child(
                live(item("map-address".into()))
                    .child(chrome::icon("search", 14., c.muted))
                    .child("Enter address")
                    .on_click(cx.listener(|s, _, _, cx| s.search(false, cx))),
            );
        } else if self.panes.enabled {
            let current = self.active().map(|t| t.id);
            let movable = selected.filter(|&id| self.forest.tree_of(id) == current);
            for (label, icon, target) in [
                ("Left", "focus-left", Placement::Left),
                ("Right", "focus-right", Placement::Right),
                ("Float", "float", Placement::Float),
            ] {
                dock = dock.child(
                    item(format!("map-drop-{label}"))
                        .when(movable.is_none(), |s| s.text_color(rgb(c.faint)))
                        .drag_over::<VisitId>(|s, _, _, cx| {
                            let c = chrome::colors(cx);
                            s.bg(rgb(c.active)).text_color(rgb(c.ink))
                        })
                        .child(chrome::icon(icon, 15., c.muted))
                        .child(label)
                        .when_some(movable, |s, id| {
                            live(s).on_click(
                                cx.listener(move |this, _, _, cx| this.place(id, target, cx)),
                            )
                        })
                        .on_drop(cx.listener(move |this, id: &VisitId, _, cx| {
                            this.map = None;
                            this.place(*id, target, cx);
                            cx.notify();
                        })),
                );
            }
        }
        Some(
            div()
                .absolute()
                .bottom(px(14.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(dock),
        )
    }

    fn map_card(
        &self,
        card: FlowCard,
        bounds: Bounds<f32>,
        scale: f32,
        progress: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = chrome::colors(cx);
        let id = card.visit;
        let visit = self.forest.visit(id).unwrap();
        let waiting = self.forest.is_waiting(id);
        let name = self
            .organization
            .label(id)
            .or_else(|| {
                visit
                    .source
                    .as_ref()
                    .filter(|s| waiting && !s.link_text.trim().is_empty())
                    .map(|s| s.link_text.as_str())
            })
            .map_or(card.label, str::to_owned);
        let pane = self.pane_label(id);
        let map = self.map.as_ref().unwrap();
        let detached = map.detached;
        let occupied = map.adding && pane.is_some();
        let selectable = !map.adding || (pane.is_none() && self.can_add_third());
        let selected = map.selected == Some(id);
        let status = if occupied {
            Some(("Already open", None))
        } else if waiting {
            Some(("Waiting", Some(c.waiting)))
        } else {
            None
        };
        let site = match card.kind {
            TabKind::Image => "Image".to_owned(),
            TabKind::Note => "Note".to_owned(),
            TabKind::Web => {
                visit.url[url::Position::BeforeHost..url::Position::AfterPort].to_owned()
            }
        };
        let quiet = if selected {
            rgb(c.active).blend(rgb(c.ink).alpha(0.76))
        } else {
            rgb(c.muted)
        };

        let tile = div()
            .id(format!("map-page-{id}"))
            .absolute()
            .left(px(bounds.origin.x))
            .top(px(bounds.origin.y))
            .w(px(bounds.size.width))
            .h(px(bounds.size.height))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px((10. * scale).max(if scale < 0.2 { 3. } else { 8. })))
            .bg(rgb(if selected { c.active } else { c.bg }))
            .text_color(if selected { rgb(c.ink) } else { c.soft() })
            .border_color(rgb(if selected {
                c.green
            } else if pane.is_some() || card.here {
                c.faint
            } else {
                c.border
            }))
            .border(px(if selected { 1.5 } else { 1. }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .cursor_default()
            .on_hover(cx.listener(move |s, over: &bool, _, cx| {
                if let Some(m) = &mut s.map {
                    if *over {
                        m.hovered = Some(id);
                    } else if m.hovered == Some(id) {
                        m.hovered = None;
                    }
                    cx.notify();
                }
            }))
            .when(selectable, |tile| {
                tile.cursor_pointer()
                    .when(!selected, |t| t.hover(|s| s.bg(rgb(c.hover))))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_page(id, detached, cx)))
            })
            .when(
                self.panes.enabled
                    && !map.adding
                    && self.forest.tree_of(id) == self.active().map(|t| t.id),
                |tile| {
                    tile.on_drag(id, {
                        let name = name.clone();
                        move |_, offset, _, cx| {
                            cx.new(|_| DragPage {
                                title: name.clone(),
                                offset,
                            })
                        }
                    })
                },
            );
        if scale < 0.2 {
            if bounds.size.height >= 20. {
                return tile
                    .items_center()
                    .justify_center()
                    .border_color(rgb(if card.on_path || selected {
                        c.green
                    } else {
                        c.faint
                    }))
                    .child(self.visit_icon(visit, 16., cx));
            }
            return tile
                .bg(rgb(c.faint))
                .when(card.on_path, |s| s.bg(rgb(c.green).alpha(0.52)))
                .when(selected, |s| s.bg(rgb(c.green)))
                .when(!selected && card.here, |s| s.bg(rgb(c.ink)));
        }
        if scale < 0.75 {
            let size = card_text(scale);
            let title = div()
                .text_size(px(size))
                .line_height(px((22. * scale).clamp(13., 16.)))
                .font_weight(FontWeight(550.));
            if bounds.size.width < NARROW {
                let (first, rest, _) = card_lines(&name, bounds.size.width, scale, cx);
                let line = |text: &str| div().truncate().child(text.to_owned());
                return tile
                    .justify_center()
                    .px(px(5.))
                    .child(
                        title
                            .child(line(first))
                            .when(!rest.is_empty(), |title| title.child(line(rest))),
                    )
                    .children(status.and_then(|(_, dot)| dot).map(|dot| {
                        div()
                            .absolute()
                            .top(px(3.))
                            .right(px(3.))
                            .size(px(5.))
                            .rounded_full()
                            .bg(rgb(dot))
                    }));
            }
            let (line, color) = match status {
                Some((status, dot)) => (status.to_owned(), dot.map_or(quiet, rgb)),
                None => (site, quiet),
            };
            return tile
                .flex_row()
                .items_center()
                .px(px(11.))
                .gap(px(9.))
                .child(self.visit_icon(visit, 16., cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(title.truncate().child(name))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .text_color(color)
                                .child(line),
                        ),
                )
                .children(pane.and_then(|place| {
                    chrome::pane_mark(place, 13., if card.here { c.green } else { c.faint })
                }));
        }

        let frame = self
            .doc_for(id)
            .filter(|doc| self.viewing(*doc))
            .and_then(|doc| self.frame_for(doc));
        let tip = if self.is_native(id) {
            name.clone()
        } else {
            format!("{name}\n{}", visit.url)
        };
        let title = div()
            .opacity(progress)
            .font_weight(FontWeight(550.))
            .child(name);
        let round = (10. * scale).max(8.) - 1.5;
        let inset = px(12. * scale);
        let top = div().flex_1().min_h_0().flex().flex_col().overflow_hidden();
        let picture = frame
            .map(|f| page_peek(f, round).into_any_element())
            .or_else(|| {
                self.visit_thumbnail(visit).map(|path| {
                    gpui::img(path)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded_t(px(round))
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                })
            });
        let top = match picture {
            Some(picture) => top
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .bg(rgb(c.bg))
                        .child(picture),
                )
                .child(
                    title
                        .flex_shrink_0()
                        .truncate()
                        .mx(inset)
                        .mt(px(6. * scale))
                        .text_size(px(13. * scale)),
                ),
            None => top
                .px(inset)
                .pt(inset)
                .justify_between()
                .child(self.visit_icon(visit, 32. * scale, cx))
                .child(
                    title
                        .text_size(px(16. * scale))
                        .line_height(px(20. * scale))
                        .text_ellipsis()
                        .line_clamp(3),
                ),
        };
        tile.text_size(px(12. * scale))
            .line_height(px(18. * scale))
            .child(top)
            .child(
                div()
                    .flex()
                    .items_center()
                    .opacity(progress)
                    .gap(px(6. * scale))
                    .mx(inset)
                    .mt(px(3. * scale))
                    .mb(px(10. * scale))
                    .text_color(quiet)
                    .child(
                        div()
                            .id(format!("map-address-{id}"))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(site)
                            .tooltip(move |_, cx| cx.new(|_| chrome::Tip(tip.clone())).into()),
                    )
                    .when_some(status, |row, (status, dot)| {
                        row.children(dot.map(|dot| {
                            div()
                                .size(px(6. * scale))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(rgb(dot))
                        }))
                        .child(div().flex_shrink_0().child(status))
                    })
                    .children(pane.and_then(|place| {
                        chrome::pane_mark(
                            place,
                            14. * scale,
                            if card.here { c.green } else { c.faint },
                        )
                    })),
            )
    }
}

/// The raised strip that the map's controls sit on.
fn pill(c: chrome::Colors) -> Div {
    div()
        .occlude()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(4.))
        .rounded(px(11.))
        .bg(rgb(c.tile))
        .border_1()
        .border_color(rgb(c.border))
        .shadow(c.near())
        .text_size(px(12.))
        .text_color(c.soft())
}

fn map_zoom(framing: Framing, camera: Camera, width: f32, cx: &mut Context<Shell>) -> Div {
    let c = chrome::colors(cx);
    let (label, tip, other) = if matches!(framing, Framing::Fit) {
        ("Pages", "Read the pages", Framing::Pages)
    } else {
        ("Fit", "Show the whole tree    0", Framing::Fit)
    };
    let mut zoom = pill(c).absolute().right(px(14.)).map(|p| {
        if width < 620. {
            p.top(px(14.))
        } else {
            p.bottom(px(14.))
        }
    });
    for (label, tip, framing) in [
        (
            "−",
            "Zoom out    -",
            Framing::Manual(camera.zoom(0.8, Point::default())),
        ),
        (
            "+",
            "Zoom in    +",
            Framing::Manual(camera.zoom(1.25, Point::default())),
        ),
        (label, tip, other),
    ] {
        zoom = zoom.child(
            div()
                .id(format!("map-zoom-{label}"))
                .flex()
                .items_center()
                .justify_center()
                .h(px(28.))
                .min_w(px(28.))
                .px(px(if label.len() > 3 || label == "Fit" {
                    10.
                } else {
                    0.
                }))
                .rounded(px(7.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(c.border)))
                .child(label)
                .tooltip(move |_, cx| cx.new(|_| chrome::Tip(tip.into())).into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(map) = &mut this.map {
                        map.framing = framing;
                        cx.notify();
                    }
                })),
        );
    }
    zoom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_pin_limits_the_map_to_one_member_while_session_and_default_include_its_sibling()
    -> anyhow::Result<()> {
        use canopy::{
            browser::{Browser, ForestScope},
            layout::Layout,
        };

        let mut browser = Browser::in_memory()?;
        browser.add_roots(&["https://a.test/".parse()?, "https://b.test/".parse()?])?;
        let forest = browser.forest(ForestScope::All)?;
        let a = forest.tabs()[0].id;
        let b = forest.tabs()[1].id;
        let mut layout = Layout::default();
        layout.reconcile(&forest);
        layout.create(&[a, b], "Work".into());
        let session = PinScope::Session(layout.group(a).unwrap().id);
        let cards = |scope| {
            let map = Map {
                scope,
                ..Default::default()
            };
            let trees = map
                .group(&layout, a)
                .map_or(std::slice::from_ref(&a), |g| g.trees.as_slice());
            flow_trees(
                &forest,
                a,
                trees,
                Some(a.root()),
                Room {
                    width: 900.,
                    height: 600.,
                },
            )
            .cards
            .into_iter()
            .map(|card| card.visit)
            .collect::<Vec<_>>()
        };
        assert_eq!(cards(Some(PinScope::Tree(a))), [a.root()]);
        assert_eq!(cards(Some(session)), [a.root(), b.root()]);
        assert_eq!(cards(None), [a.root(), b.root()]);
        Ok(())
    }

    fn choice(id: u8, x: f32, y: f32) -> Choice {
        Choice {
            visit: format!("{id:026}").parse().unwrap(),
            center: point(x, y),
            size: point(240., 148.),
        }
    }

    #[test]
    fn narrow_cards_break_a_name_between_words_and_know_when_it_is_cut() {
        let split = |name| split_name(name, |text| text.chars().count() <= 8);
        assert_eq!(split("Framing"), ("Framing", "", true));
        assert_eq!(split("Async in depth"), ("Async in", "depth", true));
        assert_eq!(
            split("Rainy75 sound test"),
            ("Rainy75", "sound test", false)
        );
        assert_eq!(split("Théière\u{3000}à thé"), ("Théière", "à thé", true));
        for cut in ["MechanicalKeyboards", "My MechanicalKeyboards"] {
            assert_eq!(split(cut), (cut, "", false));
        }
    }

    #[test]
    fn fork_titles_fit_around_the_trail_without_hiding_pages_or_one_another() {
        for width in [476., 1016.] {
            let viewport = point(width, 330.);
            let step = width / 34.;
            let mut occupied: Vec<_> = (0..34)
                .map(|i| Bounds::new(point(i as f32 * step, 156.), gpui::size(step * 0.65, 12.)))
                .collect();
            for index in (4..30).step_by(5) {
                let card = occupied[index];
                let label = place_caption(card, viewport, &occupied, FORK_WIDTH, true).unwrap();
                assert!(label.rect.left() >= 0. && label.rect.right() <= width);
                assert!(label.rect.top() >= 0. && label.rect.bottom() <= viewport.y);
                assert!(occupied.iter().all(|other| !other.intersects(&label.rect)));
                occupied.push(label.rect);
                occupied.push(Bounds::from_corners(
                    label.from.min(&label.to),
                    label.from.max(&label.to),
                ));
            }
        }
    }

    #[test]
    fn crowded_forks_use_side_space_or_skip_a_title_instead_of_covering_a_page() {
        let card = Bounds::new(point(190., 46.), gpui::size(20., 12.));
        let viewport = point(400., 100.);
        let label = place_caption(card, viewport, &[card], FORK_WIDTH, true).unwrap();
        assert!(label.rect.right() < card.left());
        let covered = Bounds::new(point(0., 0.), gpui::size(viewport.x, viewport.y));
        assert!(place_caption(card, viewport, &[covered], FORK_WIDTH, true).is_none());
    }

    fn viewport(width: f32, height: f32) -> Viewport {
        Viewport {
            size: point(width, height),
            pages: Camera {
                center: point(600., 300.),
                scale: 1.,
            },
            fit: Camera {
                center: point(1200., 600.),
                scale: (width / 2400.).min(height / 1200.),
            },
        }
    }

    fn opening_map(here: &Choice, start: Instant) -> Map {
        Map {
            origin: Some(here.visit),
            selected: Some(here.visit),
            framing: Framing::Opening(start),
            ..Default::default()
        }
    }

    #[test]
    fn opening_shrinks_the_page_on_a_straight_path_to_its_pages_position() {
        let start = Instant::now();
        let choices = [choice(1, 120., 74.)];
        let here = &choices[0];
        let mut map = opening_map(here, start);
        let settled = viewport(1200., 600.);
        let target = here.center - settled.pages.center;
        let mut previous = -1.;
        for ms in [0, 40, 100, 150, 225] {
            let mut view = settled;
            let now = start + Duration::from_millis(ms);
            let entry = map.advance(&mut view, &choices, now, false).unwrap();
            let camera = map.camera(view);
            let offset = (here.center - camera.center) * camera.scale;
            let progress = offset.x / target.x;
            assert!((1.0..=2.0).contains(&camera.scale));
            assert!(progress > previous && progress < 1.);
            assert!((offset.y - target.y * progress).abs() < 0.01);
            let expected = settled.size + (here.size - settled.size) * progress;
            assert!((entry.size.x - expected.x).abs() < 0.01);
            assert!((entry.size.y - expected.y).abs() < 0.01);
            if ms == 0 {
                assert_eq!(offset, Point::default());
                assert_eq!(camera.scale, 2.);
            }
            previous = progress;
        }
        let mut view = settled;
        assert!(
            map.advance(&mut view, &choices, start + OPEN_DURATION, false)
                .is_none()
        );
        assert_eq!(map.camera(view).center, settled.pages.center);
        assert_eq!(map.camera(view).scale, 1.);
        assert!(matches!(map.framing, Framing::Pages));
    }

    #[test]
    fn opening_skips_motion_for_reduced_motion_adding_missing_origin_and_search() {
        let start = Instant::now();
        let choices = [choice(1, 120., 74.)];
        let open = || opening_map(&choices[0], start);
        let mut adding = open();
        adding.adding = true;
        let mut missing = open();
        missing.origin = None;
        let mut searching = open();
        searching.query.insert("docs");
        for (mut map, reduced) in [
            (open(), true),
            (adding, false),
            (missing, false),
            (searching, false),
        ] {
            let mut view = viewport(1200., 600.);
            assert!(map.advance(&mut view, &choices, start, reduced).is_none());
            assert_eq!(map.camera(view).center, point(600., 300.));
            assert_eq!(map.camera(view).scale, 1.);
        }
    }

    #[test]
    fn wheel_takes_over_the_drawn_camera_and_tab_settles_on_a_visible_page() {
        let start = Instant::now();
        let choices = [choice(1, 120., 74.), choice(2, 840., 300.)];
        let settled = viewport(1200., 600.);
        let mut view = settled;
        let mut map = opening_map(&choices[0], start);
        let now = start + Duration::from_millis(75);
        assert!(map.advance(&mut view, &choices, now, false).is_some());
        let before = map.camera(view);
        map.zoom(view, 0.8, Point::default());
        let mut next = settled;
        assert!(
            map.advance(&mut next, &choices, start + OPEN_DURATION, false)
                .is_none()
        );
        assert_eq!(map.camera(next).center, before.center);
        assert_eq!(map.camera(next).scale, before.scale * 0.8);

        let mut map = opening_map(&choices[0], start);
        map.step(&choices, false, settled);
        assert!(map.advance(&mut next, &choices, now, false).is_none());
        assert_eq!(map.selected, Some(choices[1].visit));
        assert_eq!(map.camera(next).center, settled.pages.center);
        assert_eq!(map.camera(next).scale, 1.);
    }

    #[test]
    fn fit_keeps_all_pages_visible_through_find_stepping_and_resize_until_manual_zoom() {
        let mut map = Map {
            framing: Framing::Fit,
            ..Default::default()
        };
        let choices = [choice(1, 120., 74.), choice(2, 2280., 1126.)];
        let wide = viewport(1200., 800.);
        let narrow = viewport(476., 200.);
        map.start_selection(&choices[..1], wide);
        map.step(&choices, false, wide);
        assert!(map.camera(narrow).scale < map.camera(wide).scale);

        for viewport in [wide, narrow] {
            map.start_selection(&choices, viewport);
            let camera = map.camera(viewport);
            for choice in &choices {
                let offset = (choice.center - camera.center) * camera.scale;
                let half = choice.size * (camera.scale / 2.);
                assert!(offset.x.abs() + half.x <= viewport.size.x / 2. + 0.01);
                assert!(offset.y.abs() + half.y <= viewport.size.y / 2. + 0.01);
            }
            assert_eq!(map.selected, Some(choices[1].visit));
        }

        let before = map.camera(narrow);
        map.zoom(narrow, 1.25, point(50., 20.));
        let zoomed = map.camera(narrow);
        assert_eq!(zoomed.scale, before.scale * 1.25);
        assert_ne!(zoomed.center, before.center);
        map.start_selection(&choices, wide);
        assert_eq!(map.camera(wide).center, zoomed.center);
        assert_eq!(map.camera(wide).scale, zoomed.scale);
    }

    #[test]
    fn adding_starts_on_a_visible_page_and_preserves_a_manual_pan() {
        let mut map = Map {
            adding: true,
            ..Default::default()
        };
        let viewport = viewport(800., 500.);
        let pages = viewport.pages;
        let choices = [choice(1, 120., 300.), choice(2, 840., 300.)];
        map.start_selection(&choices, viewport);
        assert_eq!(map.selected, Some(choices[1].visit));
        assert_eq!(map.camera(viewport).center, pages.center);

        let panned = Camera {
            center: point(120., 300.),
            ..pages
        };
        map.framing = Framing::Manual(panned);
        map.start_selection(&choices, viewport);
        assert_eq!(map.selected, Some(choices[1].visit));
        assert_eq!(map.camera(viewport).center, panned.center);

        map.start_selection(&choices[..1], viewport);
        assert_eq!(map.selected, Some(choices[0].visit));
        map.start_selection(&[], viewport);
        assert_eq!(map.selected, None);

        map.framing = Framing::Pages;
        map.start_selection(&choices[..1], viewport);
        assert_eq!(map.camera(viewport).center, pages.center);
        map.step(&choices[..1], false, viewport);
        assert_eq!(map.camera(viewport).center, point(400., 300.));
    }

    #[test]
    fn stepping_wraps_in_both_directions_and_reveals_the_whole_page_at_zoom() {
        let mut map = Map {
            adding: true,
            framing: Framing::Manual(Camera {
                center: point(0., 0.),
                scale: 2.,
            }),
            ..Default::default()
        };
        let viewport = viewport(800., 500.);
        let choices = [
            choice(1, 500., 300.),
            choice(2, 1000., 300.),
            choice(3, 500., 900.),
        ];
        map.start_selection(&choices, viewport);
        for (reverse, index) in [(true, 2), (false, 0), (false, 1), (true, 0)] {
            map.step(&choices, reverse, viewport);
            assert_eq!(map.selected, Some(choices[index].visit));
            let view = map.camera(viewport);
            assert_eq!(view.scale, 2.);
            let offset = (choices[index].center - view.center) * view.scale;
            assert!(offset.x.abs() + 240. <= viewport.size.x / 2.);
            assert!(offset.y.abs() + 148. <= viewport.size.y / 2.);
        }
    }

    #[test]
    fn wheel_zoom_keeps_the_page_point_under_the_pointer_even_at_the_limit() {
        let start = Camera {
            center: point(600., 320.),
            scale: 0.5,
        };
        let pointer = point(-110., 50.);
        let page = point(380., 420.);
        for factor in [0.8, 1.25, 16.] {
            let view = start.zoom(factor, pointer);
            let projected = (page - view.center) * view.scale;
            assert!((projected.x - pointer.x).abs() < 0.01);
            assert!((projected.y - pointer.y).abs() < 0.01);
        }
    }
}
