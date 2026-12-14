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
    camera: Option<Camera>,
    pan: Option<Point<Pixels>>,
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
        let camera = self
            .map
            .as_ref()
            .and_then(|map| map.camera)
            .unwrap_or(pages);
        let header = map_header(
            if self.map.as_ref().is_some_and(|m| m.adding) {
                "Choose a page for the third pane".into()
            } else {
                tree.title.clone()
            },
            layout.cards.len(),
            width,
            camera,
            fit,
            pages,
            cx,
        );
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
            let size = point(
                card.rect.height as f32 * ACROSS,
                card.rect.width as f32 * DOWN,
            ) * camera.scale;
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
                if this.reference_input().is_some() {
                    return;
                }
                let Some(map) = &mut this.map else { return };
                let current = map.camera.unwrap_or(pages);
                let view = match event.keystroke.key.as_str() {
                    "+" | "=" => current.zoom(1.25, Point::default()),
                    "-" => current.zoom(0.8, Point::default()),
                    "0" => fit,
                    "escape" if cx.stop_active_drag(window) => current,
                    _ => return,
                };
                map.camera = Some(view);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(header)
            .child(plane)
            .child(if self.map.as_ref().is_some_and(|m| m.adding) {
                div()
                    .flex()
                    .flex_shrink_0()
                    .h(px(FOOTER))
                    .border_t_1()
                    .border_color(rgb(c.border))
                    .items_center()
                    .justify_center()
                    .gap_3()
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
        let status = if waiting {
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
            .bg(rgb(c.tile))
            .border_color(rgb(if card.here {
                c.green
            } else if pane.is_some() {
                c.ink
            } else {
                c.border
            }))
            .border(px(if card.here { 2. } else { 1. }))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(c.green)).bg(rgb(c.hover)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.map.as_ref().is_some_and(|m| m.adding) && this.can_add_third() {
                    if this.pane_label(id).is_none() {
                        this.add_pane(Act::Select(id), cx);
                    }
                } else {
                    this.map = None;
                    this.navigate(Act::Select(id), cx);
                }
            }))
            .on_drag(id, {
                let title = title.clone();
                move |_, offset, _, cx| {
                    cx.new(|_| DragPage {
                        title: title.clone(),
                        offset,
                    })
                }
            });
        if scale < 0.2 {
            return tile.when(waiting, |s| s.bg(rgb(c.active)));
        }
        if scale < 0.75 {
            let label = pane.unwrap_or(status);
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
