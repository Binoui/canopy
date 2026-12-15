use crate::app::{Act, Shell, chrome, panes::Placement};
use canopy::{
    browser::VisitId,
    map::{FlowCard, FlowMap, Room, flow},
};
use gpui::{
    Bounds, Context, Div, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, PathBuilder, PinchEvent, Pixels, Point, ScrollEvent, Stateful, Window,
    canvas, div, img, point, prelude::*, px, rgb,
};
use std::collections::HashMap;

pub(super) const HEADER: f32 = 44.;
pub(super) const FOOTER: f32 = 64.;

const ACROSS: f32 = 2.;
const DOWN: f32 = 1.6;

#[derive(Default)]
pub(super) struct Map {
    pub(super) adding: bool,
    selected: Option<VisitId>,
    camera: Option<Camera>,
    pan: Option<Point<Pixels>>,
}

struct Choice {
    visit: VisitId,
    center: Point<f32>,
    size: Point<f32>,
}

impl Map {
    fn start_selection(&mut self, choices: &[Choice], pages: Camera, viewport: Point<f32>) {
        if choices.iter().any(|c| Some(c.visit) == self.selected) {
            return;
        }
        let camera = self.camera.unwrap_or(pages);
        let room = viewport / camera.scale;
        let visible = |choice: &Choice| {
            let offset = choice.center - camera.center;
            offset.x.abs() * 2. < room.x + choice.size.x
                && offset.y.abs() * 2. < room.y + choice.size.y
        };
        let best = choices.iter().min_by_key(|choice| {
            let offset = choice.center - camera.center;
            let clipped = camera.reveal(choice, viewport).center != camera.center;
            (clipped, !visible(choice), offset.x.hypot(offset.y) as u32)
        });
        self.selected = best.map(|c| c.visit);
        if let Some(choice) = best {
            self.camera = Some(if visible(choice) {
                camera
            } else {
                camera.reveal(choice, viewport)
            });
        }
    }

    fn step(&mut self, choices: &[Choice], reverse: bool, viewport: Point<f32>) {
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
        self.camera = self.camera.map(|view| view.reveal(choice, viewport));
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
                .rounded_md()
                .py_1()
                .px_2()
                .max_w(px(210.))
                .truncate()
                .bg(rgb(c.active))
                .text_color(rgb(c.ink))
                .child(self.title.clone()),
        )
    }
}

impl Shell {
    pub(super) fn map_view(&mut self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let c = chrome::colors(cx);
        let root = div().size_full().flex().flex_col().bg(rgb(c.chrome));
        let Some(tree) = self.active().or_else(|| self.forest.tabs().first()) else {
            return root.items_center().justify_center().child("No open pages");
        };
        let viewport = point(width, (height - HEADER - FOOTER).max(1.));
        let layout = flow(
            &self.forest,
            tree.id,
            self.forest.current(),
            Room {
                width: (viewport.y / DOWN) as f64,
                height: (viewport.x / ACROSS) as f64,
            },
        );
        let pages = Camera::pages(&layout, viewport);
        let fit = Camera {
            center: desktop_extent(&layout) / 2.,
            scale: (layout.scale as f32).min(1.),
        };
        let adding = self.map.as_ref().is_some_and(|m| m.adding);
        let title = if adding {
            "Choose a page for the third pane".into()
        } else {
            tree.title.clone()
        };
        let mut choices = Vec::new();
        if adding && self.can_add_third() {
            choices.extend(
                layout
                    .cards
                    .iter()
                    .filter(|card| self.pane_label(card.visit).is_none())
                    .map(|card| Choice {
                        visit: card.visit,
                        center: desktop_center(card),
                        size: desktop_size(card),
                    }),
            );
        }
        let map = self.map.as_mut().unwrap();
        if adding {
            map.start_selection(&choices, pages, viewport);
        }
        let camera = map.camera.unwrap_or(pages);
        let has_selection = map.selected.is_some();
        let header = map_header(title, layout.cards.len(), width, camera, fit, pages, cx);
        let zoom_at = move |this: &mut Shell,
                            position: Point<Pixels>,
                            factor: f32,
                            window: &Window,
                            cx: &mut Context<Shell>| {
            if let Some(map) = &mut this.map {
                let size = window.viewport_size();
                let middle =
                    point(f32::from(size.width), f32::from(size.height) - FOOTER) - viewport / 2.;
                map.camera = Some(
                    map.camera
                        .unwrap_or(pages)
                        .zoom(factor, position.map(f32::from) - middle),
                );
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
            .relative()
            .w_full()
            .h(px(viewport.y))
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
                    if event.dragging() {
                        let view = map.camera.get_or_insert(pages);
                        view.center -= (event.position - previous).map(f32::from) / view.scale;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(end_pan))
            .on_mouse_up_out(MouseButton::Left, cx.listener(end_pan))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                let steps = match event.delta {
                    gpui::ScrollDelta::Lines(lines) => lines.y.clamp(-1., 1.),
                    gpui::ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 40.,
                };
                zoom_at(this, event.position, 1.2_f32.powf(steps), window, cx);
            }))
            .on_pinch(cx.listener(move |this, event: &PinchEvent, window, cx| {
                zoom_at(this, event.position, 1. + event.delta, window, cx);
            }));

        let mut centers = HashMap::new();
        let mut edges = Vec::new();
        let mut cards = Vec::new();
        for card in layout.cards {
            let at = viewport / 2. + (desktop_center(&card) - camera.center) * camera.scale;
            let size = desktop_size(&card) * camera.scale;
            let corner = at - size / 2.;
            centers.insert(card.visit, at);
            if let Some(parent) = card.parent {
                let mut from = centers[&parent];
                from.x += size.x / 2.;
                edges.push((from, point(corner.x, at.y), card.on_path));
            }
            if corner.x > viewport.x
                || corner.y > viewport.y
                || corner.x + size.x < 0.
                || corner.y + size.y < 0.
            {
                continue;
            }

            let bounds = Bounds::new(corner, gpui::size(size.x, size.y));
            cards.push(self.map_card(card, bounds, camera.scale, cx));
        }

        let plane = plane
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let absolute = |p: Point<f32>| bounds.origin + p.map(px);
                        for (from, to, on_path) in edges {
                            let x = (from.x + to.x) / 2.;
                            let mut path = PathBuilder::stroke(px(if on_path { 2. } else { 1. }));
                            path.move_to(absolute(from));
                            path.cubic_bezier_to(
                                absolute(to),
                                absolute(point(x, from.y)),
                                absolute(point(x, to.y)),
                            );
                            if let Ok(path) = path.build() {
                                window
                                    .paint_path(path, rgb(if on_path { c.green } else { c.faint }));
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(cards);

        root.track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if this.panes.menu.is_some() || this.reference_input().is_some() {
                    return;
                }
                let Some(map) = &mut this.map else { return };
                let key = event.keystroke.key.as_str();
                let mods = event.keystroke.modifiers;
                let choosing = map.adding && !mods.control && !mods.platform && !mods.alt;
                let current = map.camera.unwrap_or(pages);
                match key {
                    "left" | "up" | "right" | "down" | "tab" if choosing => {
                        let reverse = matches!(key, "left" | "up") || (key == "tab" && mods.shift);
                        map.step(&choices, reverse, viewport);
                    }
                    "enter" if choosing => {
                        if let Some(id) = map.selected {
                            this.activate_map_card(id, cx);
                        }
                    }
                    "+" | "=" => map.camera = Some(current.zoom(1.25, Point::default())),
                    "-" => map.camera = Some(current.zoom(0.8, Point::default())),
                    "0" => map.camera = Some(fit),
                    "escape" if cx.stop_active_drag(window) => {}
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(header)
            .child(plane)
            .child(if adding {
                div()
                    .flex()
                    .flex_shrink_0()
                    .h(px(FOOTER))
                    .border_t_1()
                    .border_color(rgb(c.border))
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .when(width > 600. && has_selection, |bar| {
                        bar.child(
                            div()
                                .text_color(rgb(c.muted))
                                .child("Arrows or Tab to choose, Enter to add"),
                        )
                    })
                    .child(
                        div()
                            .id("new-third")
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(c.active))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(c.hover)))
                            .child("Enter address    Ctrl + L")
                            .on_click(cx.listener(|s, _, _, cx| s.search(false, cx))),
                    )
                    .child(
                        div()
                            .id("cancel-third")
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(c.hover)))
                            .child("Cancel")
                            .on_click(cx.listener(|s, _, _, cx| s.toggle_map(cx))),
                    )
            } else {
                map_targets(width, cx)
            })
    }

    fn activate_map_card(&mut self, id: VisitId, cx: &mut Context<Self>) {
        let Some(map) = &self.map else { return };
        if map.adding {
            if self.can_add_third() && self.pane_label(id).is_none() {
                self.add_pane(Act::Select(id), cx);
            }
        } else {
            self.map = None;
            self.navigate(Act::Select(id), cx);
        }
    }

    fn map_card(
        &self,
        card: FlowCard,
        bounds: Bounds<f32>,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = chrome::colors(cx);
        let id = card.visit;
        let visit = self.forest.visit(id).unwrap();
        let waiting = self.forest.is_waiting(id);
        let title = visit
            .source
            .as_ref()
            .filter(|s| waiting && !s.link_text.trim().is_empty())
            .map_or(card.label, |s| s.link_text.clone());
        let pane = self.pane_label(id);
        let map = self.map.as_ref().unwrap();
        let occupied = map.adding && pane.is_some();
        let selectable = !map.adding || (pane.is_none() && self.can_add_third());
        let selected = map.selected == Some(id);
        let status = if occupied {
            "Already open"
        } else if waiting {
            "Waiting"
        } else if card.here
            || pane.is_some()
            || self
                .live_pages
                .iter()
                .any(|page| page.committed.visit == id)
        {
            "Open"
        } else {
            "Visited"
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
            .rounded(px(9. * scale))
            .bg(rgb(if selected { c.active } else { c.tile }))
            .border_color(rgb(if selected || (card.here && !map.adding) {
                c.green
            } else if pane.is_some() {
                c.ink
            } else {
                c.border
            }))
            .border(px(if selected || card.here { 2. } else { 1. }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .cursor_default()
            .when(selectable, |tile| {
                tile.cursor_pointer()
                    .hover(|s| s.border_color(rgb(c.green)).bg(rgb(c.hover)))
                    .on_click(cx.listener(move |this, _, _, cx| this.activate_map_card(id, cx)))
            })
            .when(!map.adding, |tile| {
                tile.on_drag(id, {
                    let title = title.clone();
                    move |_, offset, _, cx| {
                        cx.new(|_| DragPage {
                            title: title.clone(),
                            offset,
                        })
                    }
                })
            });
        if scale < 0.2 {
            return tile.when(waiting, |s| s.bg(rgb(c.active)));
        }
        if scale < 0.75 {
            let label = match pane {
                Some(side) if occupied => format!("{side} · {status}"),
                _ => pane.unwrap_or(status).to_owned(),
            };
            return tile
                .justify_center()
                .px_1()
                .text_size(px(10.))
                .line_height(px(13.))
                .child(div().truncate().child(title))
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(if waiting || pane.is_some() {
                            c.ink
                        } else {
                            c.muted
                        }))
                        .child(label),
                );
        }

        let frame = self
            .doc_for(id)
            .filter(|doc| self.viewing(*doc))
            .and_then(|doc| self.frame_for(doc));
        let preview = div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(rgb(if waiting || card.here {
                c.active
            } else {
                c.chrome
            }));
        let preview = match frame {
            Some(f) => preview.child(
                img(f.image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            ),
            None => preview
                .text_size(px(15. * scale))
                .text_color(rgb(c.ink))
                .child(div().truncate().child(card.icon_site)),
        };
        tile.child(preview).child(
            div()
                .px(px(10. * scale))
                .py(px(6. * scale))
                .text_size(px(12. * scale))
                .line_height(px(18. * scale))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(c.muted))
                        .child(visit.url.to_string()),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_color(rgb(if waiting { c.ink } else { c.muted }))
                        .child(status)
                        .children(pane.map(|label| {
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(c.ink))
                                .child(label)
                        })),
                ),
        )
    }
}

fn map_targets(width: f32, cx: &mut Context<Shell>) -> Div {
    let c = chrome::colors(cx);
    let mut footer = div()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px_3()
        .h(px(FOOTER))
        .flex_shrink_0()
        .border_t_1()
        .border_color(rgb(c.border))
        .when(width > 600., |s| {
            s.child(
                div()
                    .text_color(rgb(c.muted))
                    .mr_2()
                    .child("Drag a page to"),
            )
        });
    for (label, target) in [
        ("Left", Placement::Left),
        ("Right", Placement::Right),
        ("Float", Placement::Float),
    ] {
        footer = footer.child(
            div()
                .id(format!("map-drop-{label}"))
                .flex_1()
                .max_w(px(160.))
                .py_2()
                .text_center()
                .rounded_md()
                .border_1()
                .border_color(rgb(c.border))
                .bg(rgb(c.tile))
                .drag_over::<VisitId>(|s, _, _, cx| {
                    let c = chrome::colors(cx);
                    s.bg(rgb(c.active))
                        .border_color(rgb(c.green))
                        .text_color(rgb(c.ink))
                })
                .child(label)
                .on_drop(cx.listener(move |this, id: &VisitId, _, cx| {
                    this.map = None;
                    this.place(*id, target, cx);
                    cx.notify();
                })),
        );
    }

    footer
}

fn map_header(
    title: String,
    count: usize,
    width: f32,
    camera: Camera,
    fit: Camera,
    pages: Camera,
    cx: &mut Context<Shell>,
) -> Div {
    let c = chrome::colors(cx);
    let mut header = div()
        .flex()
        .items_center()
        .gap_1()
        .px_3()
        .h(px(HEADER))
        .flex_shrink_0()
        .border_b_1()
        .border_color(rgb(c.border))
        .child(
            div()
                .truncate()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .when(width > 440., |s| {
            s.child(div().mr_3().text_color(rgb(c.muted)).child(format!(
                "{} page{}",
                count,
                if count == 1 { "" } else { "s" }
            )))
        });
    for (label, view) in [
        ("−", camera.zoom(0.8, Point::default())),
        ("+", camera.zoom(1.25, Point::default())),
        ("Fit", fit),
        ("Pages", pages),
    ] {
        header = header.child(
            div()
                .id(format!("map-zoom-{label}"))
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(c.hover)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(map) = &mut this.map {
                        map.camera = Some(view);
                        cx.notify();
                    }
                })),
        );
    }

    header
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(id: u8, x: f32, y: f32) -> Choice {
        Choice {
            visit: format!("{id:026}").parse().unwrap(),
            center: point(x, y),
            size: point(240., 148.),
        }
    }

    #[test]
    fn adding_starts_on_a_visible_page_and_preserves_a_manual_pan() {
        let mut map = Map {
            adding: true,
            ..Default::default()
        };
        let viewport = point(800., 500.);
        let pages = Camera {
            center: point(600., 300.),
            scale: 1.,
        };
        let choices = [choice(1, 120., 300.), choice(2, 840., 300.)];
        map.start_selection(&choices, pages, viewport);
        assert_eq!(map.selected, Some(choices[1].visit));
        assert_eq!(map.camera.unwrap().center, pages.center);

        let panned = Camera {
            center: point(120., 300.),
            ..pages
        };
        map.camera = Some(panned);
        map.start_selection(&choices, pages, viewport);
        assert_eq!(map.selected, Some(choices[1].visit));
        assert_eq!(map.camera.unwrap().center, panned.center);

        map.start_selection(&choices[..1], pages, viewport);
        assert_eq!(map.selected, Some(choices[0].visit));
        map.start_selection(&[], pages, viewport);
        assert_eq!(map.selected, None);

        map.camera = None;
        map.start_selection(&choices[..1], pages, viewport);
        assert_eq!(map.camera.unwrap().center, pages.center);
        map.step(&choices[..1], false, viewport);
        assert_eq!(map.camera.unwrap().center, point(400., 300.));
    }

    #[test]
    fn stepping_wraps_in_both_directions_and_reveals_the_whole_page_at_zoom() {
        let mut map = Map {
            adding: true,
            ..Default::default()
        };
        let viewport = point(800., 500.);
        let pages = Camera {
            center: point(0., 0.),
            scale: 2.,
        };
        let choices = [
            choice(1, 500., 300.),
            choice(2, 1000., 300.),
            choice(3, 500., 900.),
        ];
        map.start_selection(&choices, pages, viewport);
        for (reverse, index) in [(true, 2), (false, 0), (false, 1), (true, 0)] {
            map.step(&choices, reverse, viewport);
            assert_eq!(map.selected, Some(choices[index].visit));
            let view = map.camera.unwrap();
            assert_eq!(view.scale, 2.);
            let offset = (choices[index].center - view.center) * view.scale;
            assert!(offset.x.abs() + 240. <= viewport.x / 2.);
            assert!(offset.y.abs() + 148. <= viewport.y / 2.);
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
