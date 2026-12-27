//! Pages waiting in the current tree, kept beside the toolbar. The window drops from its button
//! for a moment when a link joins, then folds back so it covers nothing while reading.

use super::sessions::spring;
use super::*;
use gpui::{Animation, AnimationExt, ClickEvent, Task, canvas, point, size};
use std::{cell::Cell, rc::Rc, time::Duration};

const FILE: &str = "waiting-window-pinned";
const WIDTH: f32 = 292.;
const HEAD: f32 = 32.;
const ROW: f32 = 46.;
const ROWS: usize = 6;
const PAD: f32 = 5.;
const GAP: f32 = 6.;
const PREVIEW: gpui::Size<f32> = gpui::Size {
    width: 336.,
    height: 216.,
};
const ACTIONS: f32 = 54.;
const RADIUS: f32 = 11.;

const ARRIVED: Duration = Duration::from_millis(4000);
const ASKED: Duration = Duration::from_millis(6000);
const LEFT: Duration = Duration::from_millis(600);
const POINT: Duration = Duration::from_millis(120);
const PEEK: Duration = Duration::from_millis(220);
const FLIGHT: Duration = Duration::from_millis(260);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Button,
    Window,
    Preview,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    Open,
    Fold,
}

#[derive(Default)]
struct State {
    open: bool,
    pinned: bool,
    over: [bool; 3],
    row: Option<VisitId>,
    peek: Option<VisitId>,
    peeking: bool,
}

impl State {
    fn over(&self) -> bool {
        self.over.contains(&true)
    }

    /// What should happen after the pointer enters or leaves, and when. `None` cancels the timer.
    fn point(&mut self, part: Part, over: bool) -> Option<(Duration, Then)> {
        self.over[part as usize] = over;
        match (self.over(), self.open) {
            (true, true) => None,
            // A pointer on its way elsewhere should not open anything.
            (true, false) => (part == Part::Button).then_some((POINT, Then::Open)),
            (false, _) => Some((LEFT, Then::Fold)),
        }
    }

    fn run(&mut self, then: Then) {
        match then {
            Then::Open => self.open = true,
            Then::Fold if self.over() => {}
            Then::Fold => self.fold(),
        }
    }

    fn fold(&mut self) {
        self.open = self.pinned;
        self.over = [false; 3];
        self.row = None;
        self.peeking = false;
    }
}

struct Flight {
    visit: VisitId,
    from: Point<Pixels>,
}

#[derive(Clone, Copy)]
struct Seen {
    frame: u64,
    bounds: Bounds<Pixels>,
}

#[derive(Default)]
pub(crate) struct WaitingWindow {
    state: State,
    timer: Option<Task<()>>,
    peek_timer: Option<Task<()>>,
    peeks: usize,
    arrivals: usize,
    flight: Option<Flight>,
    frame: u64,
    button: Rc<Cell<Option<Seen>>>,
    /// Where the window would be with one more page.
    next_bounds: Option<Bounds<Pixels>>,
    scroll: gpui::ScrollHandle,
}

impl WaitingWindow {
    pub(crate) fn load(dir: &Path) -> Self {
        let pinned = dir.join(FILE).exists();
        Self {
            state: State {
                open: pinned,
                pinned,
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

/// Hangs the window from its button, over the pages rather than the sidebar.
fn window_bounds(
    button: Bounds<Pixels>,
    view: gpui::Size<Pixels>,
    pages_left: Pixels,
    pages: usize,
    drop: f32,
) -> Bounds<Pixels> {
    let width = px(WIDTH).min(view.width - px(24.));
    let left = (button.right() + px(8.) - width)
        .max(pages_left + px(8.))
        .min(view.width - px(12.) - width)
        .max(px(12.));
    let height = HEAD + ROW * pages.clamp(1, ROWS) as f32 + 2. * PAD;
    Bounds::new(
        point(left, px(BAR + GAP + drop)),
        size(width, px(height).min(view.height - px(BAR + drop + 18.))),
    )
}

/// The preview goes to the left, or to the right where it would cover the sidebar.
fn preview_left(window: Bounds<Pixels>, view: Pixels, pages_left: Pixels) -> Option<Pixels> {
    let left = window.left() - px(PREVIEW.width + 8.);
    let right = window.right() + px(8.);
    if left >= pages_left {
        Some(left)
    } else if right + px(PREVIEW.width + 8.) <= view {
        Some(right)
    } else {
        (left >= px(8.)).then_some(left)
    }
}

/// Builds its content only while a spring shows some of it.
#[derive(IntoElement)]
struct Contents(gpui::Entity<Shell>, Part);

impl RenderOnce for Contents {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let content = self.0.update(cx, |s, cx| match self.1 {
            Part::Preview => s.waiting_preview(cx).map(IntoElement::into_any_element),
            _ => Some(s.waiting_list(cx).into_any_element()),
        });
        div().size_full().children(content)
    }
}

impl Shell {
    /// Unopened pages of the tree being read, newest first.
    fn waiting_pages(&self) -> Vec<VisitId> {
        let Some(tree) = self.active().map(|t| t.id) else {
            return Vec::new();
        };
        let mut pages: Vec<_> = self
            .organization
            .visible_tabs(tree)
            .filter(|id| self.forest.is_waiting(*id))
            .filter_map(|id| self.forest.visit(id))
            .map(|v| (v.created_at, v.id))
            .collect();
        pages.reverse();
        pages.sort_by_key(|(created, _)| std::cmp::Reverse(*created));
        pages.into_iter().map(|(_, id)| id).collect()
    }

    /// Shows a link that has just joined the tree, and starts loading it when `load` is set.
    pub(in crate::app) fn queued(
        &mut self,
        visit: Option<VisitId>,
        load: bool,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.refresh()?;
        let Some(visit) = visit else {
            return Ok(());
        };
        if load {
            self.load_later(visit, cx);
        }
        if !self.waiting_pages().contains(&visit) {
            return Ok(());
        }
        let from = self.pointer.filter(|_| !self.detached_focused());
        let waiting = &mut self.waiting;
        waiting.arrivals += 1;
        waiting.flight = from.map(|from| Flight { visit, from });
        waiting.scroll.scroll_to_item(0);
        // Dropping over the link would hide the next one to open. The button still shows it.
        let covers = |at: Point<Pixels>| {
            (waiting.next_bounds).is_some_and(|b| b.dilate(px(24.)).contains(&at))
                && !waiting.state.open
        };
        if !from.is_some_and(covers) {
            self.waiting.state.open = true;
            self.waiting_after(Some((ARRIVED, Then::Fold)), cx);
        }
        cx.notify();
        Ok(())
    }

    fn waiting_after(&mut self, next: Option<(Duration, Then)>, cx: &mut Context<Self>) {
        self.waiting.timer = next.map(|(delay, then)| {
            cx.spawn(async move |this, cx| {
                async_io::Timer::after(delay).await;
                let _ = this.update(cx, |s, cx| {
                    s.waiting.state.run(then);
                    s.waiting.flight = None;
                    cx.notify();
                });
            })
        });
    }

    fn waiting_hover(&mut self, part: Part, over: bool, cx: &mut Context<Self>) {
        let next = self.waiting.state.point(part, over);
        self.waiting_after(next, cx);
    }

    fn waiting_row_hover(&mut self, visit: VisitId, over: bool, cx: &mut Context<Self>) {
        let state = &mut self.waiting.state;
        if over {
            state.row = Some(visit);
            if state.peeking {
                state.peek = Some(visit);
            } else {
                self.waiting.peek_timer = Some(cx.spawn(async move |this, cx| {
                    async_io::Timer::after(PEEK).await;
                    let _ = this.update(cx, |s, cx| {
                        let state = &mut s.waiting.state;
                        if state.row == Some(visit) && !state.peeking {
                            state.peek = Some(visit);
                            state.peeking = true;
                            s.waiting.peeks += 1;
                            cx.notify();
                        }
                    });
                }));
            }
        } else if state.row == Some(visit) {
            state.row = None;
        }
        cx.notify();
    }

    fn open_waiting(&mut self, visit: VisitId, cx: &mut Context<Self>) {
        self.waiting.timer = None;
        self.waiting.state.fold();
        self.select_page(visit, false, cx);
    }

    fn pin_waiting(&mut self, cx: &mut Context<Self>) {
        let pinned = !self.waiting.state.pinned;
        let file = self.dir.join(FILE);
        let saved = if pinned {
            std::fs::write(file, "")
        } else {
            std::fs::remove_file(file)
        };
        if let Err(error) = saved {
            self.notice(format!("Could not save this choice. {error}"));
        }
        self.waiting.state.pinned = pinned;
        cx.notify();
    }

    pub(in crate::app) fn waiting_button(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        const ICON: f32 = 16.;
        const STEP: f32 = 11.;
        let c = colors(cx);
        let pages = self.waiting_pages();
        let icons = pages.len().min(if compact { 1 } else { 3 });
        let stack = ICON + 4. + STEP * icons.saturating_sub(1) as f32;
        let count = pages.len().to_string();
        let width = if pages.is_empty() {
            0.
        } else {
            stack + 22. + 7.5 * count.len() as f32
        };
        // The newest page is in front, so it is drawn last.
        let sites = (pages.iter().take(icons).enumerate().rev())
            .filter_map(|(i, id)| Some((i, self.forest.visit(*id)?)))
            .map(|(i, visit)| {
                row()
                    .absolute()
                    .left(px(STEP * i as f32))
                    .size(px(ICON + 4.))
                    .justify_center()
                    .rounded(px(6.))
                    .bg(rgb(c.tile))
                    .child(self.visit_icon(visit, ICON, cx))
            })
            .collect::<Vec<_>>();
        let (seen, frame) = (self.waiting.button.clone(), self.waiting.frame);
        let place = canvas(
            move |bounds, window, _| {
                let old = seen.replace(Some(Seen { frame, bounds }));
                if old.is_none_or(|old| old.bounds != bounds || old.frame + 1 < frame) {
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let arrivals = self.waiting.arrivals;
        let glow = div().absolute().inset_0().rounded(px(8.));
        let glow = if arrivals == 0 {
            glow.into_any_element()
        } else {
            glow.with_animation(
                ("waiting-glow", arrivals),
                Animation::new(Duration::from_millis(700)),
                move |d, t| d.bg(rgb(c.green).alpha(0.35 * (1. - t))),
            )
            .into_any_element()
        };
        let open = self.waiting.state.open;
        let pill = row()
            .id("waiting-pages")
            .relative()
            .w(px(width))
            .h(px(28.))
            .px(px(6.))
            .gap(px(6.))
            .flex_shrink_0()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(c.border))
            .bg(rgb(if open { c.hover } else { c.tile }))
            .hover(|s| s.bg(rgb(c.hover)))
            .cursor_pointer()
            .on_hover(cx.listener(|s, over: &bool, _, cx| s.waiting_hover(Part::Button, *over, cx)))
            .on_click(cx.listener(|s, _, _, cx| {
                cx.stop_propagation();
                s.waiting.state.open = true;
                s.waiting_after(Some((ASKED, Then::Fold)), cx);
                cx.notify();
            }))
            .child(glow)
            .child(
                div()
                    .relative()
                    .w(px(stack))
                    .h(px(ICON + 4.))
                    .flex_shrink_0()
                    .children(sites),
            )
            .child(count);
        div()
            .relative()
            .h(px(28.))
            .flex_shrink_0()
            .overflow_hidden()
            .child(place)
            .with_spring("waiting-button", spring(width), move |d, w| {
                let shown = if width > 0. {
                    (w.0 / width).min(1.)
                } else {
                    0.
                };
                d.when(w.0 > 0.5, |d| {
                    d.w(px(w.0)).mx(px(4. * shown)).opacity(shown).child(pill)
                })
            })
    }

    pub(in crate::app) fn waiting_window(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let frame = self.waiting.frame;
        self.waiting.frame += 1;
        self.prune_pictures(cx);
        // Overlays, the map and fullscreen draw no button, so they have no window either.
        let button = self.waiting.button.get().filter(|b| b.frame + 1 == frame)?;
        let pages = self.waiting_pages();
        if pages.is_empty() {
            self.waiting.state.fold();
        }
        let view = window.viewport_size();
        let drop = if self.panel_at_top() { 52. } else { 0. };
        let pages_left = self.page_bounds(window).left();
        let place = |pages| window_bounds(button.bounds, view, pages_left, pages, drop);
        let bounds = place(pages.len());
        self.waiting.next_bounds = Some(place(pages.len() + 1));
        let shown = self.waiting.state.open && !pages.is_empty() && !cx.has_active_drag();
        let c = colors(cx);
        let card = move |bounds: Bounds<Pixels>| {
            div()
                .absolute()
                .left(bounds.left())
                .w(bounds.size.width)
                .h(bounds.size.height)
                .overflow_hidden()
                .rounded(px(RADIUS))
                .bg(rgb(c.chrome))
                .border_1()
                .border_color(rgb(c.border))
                .shadow_lg()
        };
        let shell = cx.entity();
        let top = bounds.top();
        let list = card(bounds)
            .id("waiting-window")
            .on_hover(cx.listener(|s, over: &bool, _, cx| s.waiting_hover(Part::Window, *over, cx)))
            .when(shown, |d| d.occlude());
        let list =
            div()
                .absolute()
                .inset_0()
                .with_spring("waiting-window", spring(shown), move |d, t| {
                    d.when(t.0 > 0., |d| {
                        d.child(
                            list.top(top - px((1. - t.0) * 10.))
                                .opacity(t.0.min(1.))
                                .child(Contents(shell, Part::Window)),
                        )
                    })
                });
        let mut root = div().absolute().inset_0().child(list);

        let peek = self.waiting.state.peek;
        let index = peek.and_then(|peek| pages.iter().position(|id| *id == peek));
        if let Some(index) = index
            && let Some(left) = preview_left(bounds, view.width, pages_left)
        {
            let row = HEAD + PAD + ROW * (index as f32 + 0.5);
            let y = top + px(row - PREVIEW.height / 2.) + self.waiting.scroll.offset().y;
            let y = y.min(view.height - px(PREVIEW.height + 12.)).max(top);
            let shell = cx.entity();
            let area = Bounds::new(point(left, y), size(px(PREVIEW.width), px(PREVIEW.height)));
            let peeking = shown && self.waiting.state.peeking;
            let preview = card(area)
                .id("waiting-preview")
                .on_hover(
                    cx.listener(|s, over: &bool, _, cx| s.waiting_hover(Part::Preview, *over, cx)),
                )
                .when(peeking, |d| d.occlude())
                .with_spring(
                    ("waiting-preview-row", self.waiting.peeks),
                    spring(f32::from(y)),
                    |d, y| d.top(px(y.0)),
                );
            root = root.child(div().absolute().inset_0().with_spring(
                "waiting-preview",
                spring(peeking),
                move |d, t| {
                    d.when(t.0 > 0., |d| {
                        d.left(px((1. - t.0) * 8.))
                            .opacity(t.0.min(1.))
                            .child(preview.map_element(|p| p.child(Contents(shell, Part::Preview))))
                    })
                },
            ));
        }
        Some(root.children(self.waiting_flight(button.bounds.center(), cx)))
    }

    /// The link travels to the button, so it is clear where the page went.
    fn waiting_flight(&self, to: Point<Pixels>, cx: &App) -> Option<gpui::AnyElement> {
        let flight = self.waiting.flight.as_ref()?;
        if cx.reduce_motion() {
            return None;
        }
        let visit = self.forest.visit(flight.visit)?;
        let c = colors(cx);
        let from = flight.from;
        Some(
            row()
                .absolute()
                .h(px(28.))
                .px(px(6.))
                .gap(px(6.))
                .overflow_hidden()
                .rounded(px(8.))
                .bg(rgb(c.tile))
                .border_1()
                .border_color(rgb(c.border))
                .shadow_md()
                .child(self.visit_icon(visit, 16., cx))
                .child(label(self.page_label(flight.visit)))
                .with_animation(
                    ("waiting-flight", self.waiting.arrivals),
                    Animation::new(FLIGHT),
                    move |chip, t| {
                        let eased = 1. - (1. - t).powi(3);
                        let width = 190. + (30. - 190.) * eased;
                        let x = f32::from(from.x) + f32::from(to.x - from.x) * eased;
                        let y = f32::from(from.y) + f32::from(to.y - from.y) * eased;
                        chip.left(px(x - width / 2.))
                            .top(px(y - 14.))
                            .w(px(width))
                            .opacity(((1. - t) * 4.).min(1.))
                    },
                )
                .into_any_element(),
        )
    }

    fn waiting_list(&self, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let pages = self.waiting_pages();
        let pinned = self.waiting.state.pinned;
        let tip = if pinned {
            "Let this window fold away"
        } else {
            "Keep this window open"
        };
        let pin = button("pin-waiting", cx, Self::pin_waiting)
            .size(px(24.))
            .justify_center()
            .when(pinned, |b| b.bg(rgb(c.active)))
            .child(icon("pinned", 14., if pinned { c.ink } else { c.muted }))
            .tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into());
        stack()
            .size_full()
            .p(px(PAD))
            .child(
                row()
                    .h(px(HEAD))
                    .flex_shrink_0()
                    .pl(px(8.))
                    .pr(px(3.))
                    .child(
                        c.muted()
                            .flex_1()
                            .child(format!("{} waiting", count(pages.len()))),
                    )
                    .child(pin),
            )
            .child(
                div()
                    .id("waiting-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.waiting.scroll)
                    .children(
                        pages
                            .into_iter()
                            .filter_map(|id| self.waiting_row(id, cx))
                            .collect::<Vec<_>>(),
                    ),
            )
    }

    fn waiting_row(&self, id: VisitId, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let c = colors(cx);
        let visit = self.forest.visit(id)?;
        let hovered = self.waiting.state.row == Some(id);
        let peeked = self.waiting.state.peeking && self.waiting.state.peek == Some(id);
        let site = site_key(&visit.url).to_owned();
        let beside = self.panes.enabled.then(|| {
            button(format!("waiting-beside-{id}"), cx, move |s, cx| {
                s.waiting.timer = None;
                s.waiting.state.fold();
                s.place(id, s.beside_target(), cx);
            })
            .size(px(25.))
            .justify_center()
            .child(icon("focus-right", 15., c.muted))
            .tooltip(|_, cx| cx.new(|_| Tip("Open beside this page".into())).into())
        });
        let close = button(format!("waiting-close-{id}"), cx, move |s, cx| {
            s.close_item(SidebarItem::Page(id), cx);
        })
        .size(px(25.))
        .justify_center()
        .child(icon("close", 15., c.muted))
        .tooltip(|_, cx| cx.new(|_| Tip("Close page".into())).into());
        let row = row()
            .id(format!("waiting-{id}"))
            .relative()
            .h(px(ROW))
            .w_full()
            .flex_shrink_0()
            .px(px(8.))
            .gap(px(9.))
            .rounded(px(7.))
            .when(hovered || peeked, |r| r.bg(rgb(c.hover)))
            .hover(|s| s.bg(rgb(c.hover)))
            .on_hover(cx.listener(move |s, over: &bool, _, cx| s.waiting_row_hover(id, *over, cx)))
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                s.open_waiting(id, cx);
            }))
            .on_aux_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                if e.is_middle_click() {
                    cx.stop_propagation();
                    s.close_item(SidebarItem::Page(id), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    s.sidebar_menu(id, e.position, cx);
                }),
            )
            .child(self.visit_icon(visit, 20., cx))
            .child(
                stack()
                    .flex_1()
                    .when(hovered, |d| d.pr(px(ACTIONS)))
                    .child(label(self.page_label(id)).line_height(px(17.)))
                    .child(
                        label(if self.background.loading(id) {
                            format!("{site} · Loading…")
                        } else {
                            site
                        })
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .text_color(rgb(c.muted)),
                    ),
            )
            // The targets stay in place for a click that arrives with the pointer.
            .child(
                super::row()
                    .absolute()
                    .right(px(4.))
                    .gap(px(1.))
                    .opacity(if hovered { 1. } else { 0. })
                    .children(beside)
                    .child(close),
            );
        Some(self.draggable_row(row, id, cx).cursor_pointer())
    }

    fn waiting_preview(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let c = colors(cx);
        let id = self.waiting.state.peek?;
        let visit = self.forest.visit(id)?;
        let body = div()
            .id("waiting-picture")
            .size_full()
            .cursor_pointer()
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                s.open_waiting(id, cx);
            }));
        if let Some(picture) = self.background.picture(id) {
            return Some(
                body.child(
                    img(picture)
                        .rounded(px(RADIUS - 1.))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                ),
            );
        }
        let state = if self.background.loading(id) {
            "Loading…"
        } else if self.doc_for(id).is_some() {
            "Ready to open"
        } else {
            "Loads when you open it"
        };
        let mut address = visit.url.to_string();
        if let Some((_, rest)) = address.split_once("://") {
            address = rest.trim_end_matches('/').to_owned();
        }
        Some(
            body.flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .px(px(22.))
                .rounded(px(RADIUS - 1.))
                .bg(rgb(c.bg))
                .child(self.visit_icon(visit, 30., cx))
                .child(
                    div()
                        .mt(px(4.))
                        .text_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_clamp(2)
                        .child(self.page_label(id)),
                )
                .child(
                    c.muted()
                        .max_w_full()
                        .truncate()
                        .text_size(px(11.5))
                        .child(address),
                )
                .child(c.muted().text_size(px(11.5)).child(state)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dropped() -> State {
        State {
            open: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_dropped_window_folds_unless_the_pointer_is_on_it() {
        let mut state = dropped();
        state.run(Then::Fold);
        assert!(!state.open);

        let mut state = dropped();
        assert_eq!(state.point(Part::Window, true), None);
        state.run(Then::Fold);
        assert!(state.open);
        assert_eq!(state.point(Part::Window, false), Some((LEFT, Then::Fold)));
        state.run(Then::Fold);
        assert!(!state.open);
    }

    #[test]
    fn moving_between_the_button_window_and_preview_keeps_it_open() {
        let mut state = dropped();
        state.point(Part::Window, true);
        assert_eq!(state.point(Part::Preview, true), None);
        assert_eq!(state.point(Part::Window, false), None);
        assert_eq!(state.point(Part::Button, true), None);
        assert_eq!(state.point(Part::Preview, false), None);
        assert!(state.open);
    }

    #[test]
    fn only_resting_on_the_button_opens_it() {
        let mut state = State::default();
        assert_eq!(state.point(Part::Button, true), Some((POINT, Then::Open)));
        assert_eq!(state.point(Part::Button, false), Some((LEFT, Then::Fold)));
        state.run(Then::Fold);
        assert!(!state.open);
        assert_eq!(state.point(Part::Window, true), None);
        assert!(!state.open);
    }

    #[test]
    fn a_pinned_window_survives_folding_and_still_ends_its_preview() {
        let mut state = State {
            pinned: true,
            peeking: true,
            ..dropped()
        };
        state.run(Then::Fold);
        assert!(state.open);
        assert!(!state.peeking);
        state.pinned = false;
        state.run(Then::Fold);
        assert!(!state.open);
    }

    #[test]
    fn the_window_stays_over_the_pages_and_shows_at_most_six_rows() {
        let button = |x: f32| Bounds::new(point(px(x), px(7.)), size(px(60.), px(28.)));
        let view = size(px(1280.), px(800.));
        let place = |x, pages| window_bounds(button(x), view, px(264.), pages, 0.);
        assert_eq!(place(1100., 1).right(), px(1168.));
        assert_eq!(place(1100., 1).top(), px(BAR + GAP));
        assert_eq!(place(1250., 1).right(), px(1268.));
        assert_eq!(place(400., 1).left(), px(272.));
        assert_eq!(place(1100., 40).size, place(1100., ROWS).size);
        let small = window_bounds(button(10.), size(px(200.), px(180.)), px(0.), 40, 52.);
        assert!(small.left() >= px(12.) && small.right() <= px(188.));
        assert!(small.bottom() <= px(180.));
    }

    #[test]
    fn the_preview_moves_to_the_side_with_room() {
        let window = |x: f32| Bounds::new(point(px(x), px(48.)), size(px(WIDTH), px(200.)));
        let left = |x: f32| px(x - PREVIEW.width - 8.);
        let place = |x, view| preview_left(window(x), px(view), px(264.));
        assert_eq!(place(876., 1280.), Some(left(876.)));
        assert_eq!(place(272., 1280.), Some(window(272.).right() + px(8.)));
        assert_eq!(place(400., 900.), Some(left(400.)));
        assert_eq!(place(272., 700.), None);
    }
}
