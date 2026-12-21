use super::*;
use crate::app::column::DropAt;
use gpui::{PathBuilder, canvas, point};

const STEM_X: f32 = 11.5;

#[derive(Clone, Copy, Default)]
pub(super) struct Routes {
    hover: Option<PageRow>,
    keyboard: Option<PageRow>,
    selected: Option<PageRow>,
    editing: Option<TreeId>,
}

impl Shell {
    pub(super) fn routes(
        &self,
        rows: &[RailRow],
        focus: Option<VisitId>,
        window: &Window,
        cx: &App,
    ) -> Routes {
        let page = |row: &RailRow| match row {
            RailRow::Page(page) => Some(*page),
            _ => None,
        };
        let hover = if window.is_window_hovered()
            && !window.last_input_was_keyboard()
            && !window.last_input_was_touch()
            && !cx.has_active_drag()
            && self.menu.is_none()
            && self.popup.is_none()
            && self.form_question().is_none()
        {
            self.sidebar_hit(window.mouse_position())
                .and_then(|(i, _)| rows.get(i).and_then(page))
        } else {
            None
        };
        let pages = || rows.iter().filter_map(page);
        Routes {
            hover,
            keyboard: match self.mode {
                Mode::Row { id, .. } => pages().find(|p| p.id == id),
                Mode::Tab(tree) => pages().find(|p| p.tree == tree && p.index == 0),
                _ => None,
            },
            selected: focus.and_then(|id| pages().find(|p| p.id == id && p.index > 0)),
            editing: match self.mode {
                Mode::Rename(SidebarItem::Tree(tree), _) => Some(tree),
                Mode::Rename(SidebarItem::Page(id), _) => self.forest.tree_of(id),
                _ => None,
            },
        }
    }
}

impl Routes {
    pub(super) fn hovered(self, id: VisitId) -> bool {
        self.hover.is_some_and(|p| p.id == id)
    }
}

#[derive(Debug, PartialEq)]
enum Elbow {
    Muted,
    Lit,
    Leaf,
}

#[derive(Debug, PartialEq)]
pub(super) struct Guide {
    stem: Option<bool>,
    elbow: Option<Elbow>,
}

impl PageRow {
    pub(super) fn indent(self) -> f32 {
        if self.grouped { 18. } else { 0. }
    }

    pub(super) fn guide(self, routes: Routes) -> Option<Guide> {
        if self.folded || self.count == 1 || routes.editing == Some(self.tree) {
            return None;
        }
        let route = [routes.hover, routes.keyboard, routes.selected]
            .into_iter()
            .flatten()
            .find(|p| p.tree == self.tree)
            .map(|p| p.index);
        Some(Guide {
            stem: (self.index + 1 < self.count)
                .then(|| route.is_some_and(|i| i == 0 || self.index < i)),
            elbow: (self.index > 0).then_some(match route {
                Some(0) => Elbow::Lit,
                Some(i) if i == self.index => Elbow::Leaf,
                _ => Elbow::Muted,
            }),
        })
    }
}

impl Guide {
    pub(super) fn draw(self, indent: f32, keyboard: bool, c: theme::Colors) -> Div {
        let border = if keyboard { 1. } else { 0. };
        let mut guide = div()
            .absolute()
            .left(px(indent - border))
            .top(px(-border))
            .w(px(34.))
            .h(px(ROW_HEIGHT));
        if let Some(lit) = self.stem {
            let start = match self.elbow {
                None => 24.,
                Some(Elbow::Leaf) => 8.,
                _ => 0.,
            };
            guide = guide.child(div().absolute().size_full().with_spring(
                "stem",
                spring(lit),
                move |d, t| {
                    d.child(stroke(t, c, move |path, origin| {
                        path.move_to(origin + point(px(STEM_X), px(start)));
                        path.line_to(origin + point(px(STEM_X), px(ROW_HEIGHT)));
                    }))
                },
            ));
        }
        if let Some(elbow) = self.elbow {
            let leaf = elbow == Elbow::Leaf;
            let extend = self.stem.is_none() || leaf;
            guide = guide.child(div().size_full().with_spring(
                "elbow",
                spring(elbow != Elbow::Muted).from(false.into()),
                move |d, t| {
                    d.child(stroke(t, c, move |path, origin| {
                        let at = |x, y| origin + point(px(x), px(y));
                        if extend {
                            path.move_to(at(STEM_X, 0.));
                            path.line_to(at(STEM_X, 8.));
                        } else {
                            path.move_to(at(STEM_X, 8.));
                        }
                        path.curve_to(at(20., 16.), at(STEM_X, 16.));
                        path.line_to(at(23., 16.));
                    }))
                    .child(leaf_tip(leaf, c.green))
                },
            ));
        }
        guide
    }
}

fn stroke(
    phase: AnimationPhase,
    c: theme::Colors,
    draw: impl FnOnce(&mut PathBuilder, Point<Pixels>) + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            if !window.content_mask().bounds.intersects(&bounds) {
                return;
            }
            let mut path = PathBuilder::stroke(px(phase.interpolate(1.2, 1.8)));
            draw(&mut path, bounds.origin);
            if let Ok(path) = path.build() {
                let accent = rgb(c.green);
                let muted = rgb(c.muted).blend(accent.alpha(0.25)).alpha(0.42);
                window.paint_path(path, phase.interpolate(muted, accent));
            }
        },
    )
    .size_full()
}

fn leaf_tip(lit: bool, color: u32) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .with_spring("leaf", spring(lit).from(false.into()), move |d, t| {
            d.when(t.0 > 0., |d| d.child(leaf(21., 16., color, t.0)))
        })
}

fn leaf(x: f32, y: f32, color: u32, open: f32) -> impl IntoElement {
    drawing(
        r#"<path fill="currentColor" stroke="none" d="M0 5Q2 -1 9 0Q7 6 0 5"/>"#,
        9.,
        6.,
    )
    .absolute()
    .left(px(x - 4.5 * (1. - open)))
    .top(px(y - 3. - 2. * open))
    .text_color(rgb(color))
    .with_transformation(
        Transformation::scale(gpui::size(open, open))
            .with_rotation(radians(0.5 * (1. - open)))
            .with_alpha(open),
    )
}

impl RailRow {
    pub(in crate::app) fn branch_slot(rows: &[Self], index: usize) -> Option<PageRow> {
        let [Self::Page(last), Self::AddBranch(tree)] = rows.get(index.checked_sub(1)?..=index)?
        else {
            return None;
        };
        (last.tree == *tree).then_some(*last)
    }
}

#[derive(Debug, PartialEq)]
struct Landing {
    index: usize,
    at: DropAt,
    inline: bool,
}

impl Landing {
    fn find(rows: &[RailRow], tree: TreeId, beside: Option<(VisitId, DropAt)>) -> Option<Self> {
        let (index, at) = match beside {
            Some((row, at)) => (
                rows.iter()
                    .position(|r| matches!(r, RailRow::Page(p) if p.id == row && p.tree == tree))?,
                at,
            ),
            None => (
                rows.iter()
                    .rposition(|r| matches!(r, RailRow::Page(p) if p.tree == tree))?,
                DropAt::After,
            ),
        };
        Some(Self {
            index,
            at,
            inline: at == DropAt::After && RailRow::branch_slot(rows, index + 1).is_some(),
        })
    }
}

impl Shell {
    pub(in crate::app) fn branch_preview(
        &self,
        rows: &[RailRow],
        visit: &Visit,
        destination: Option<(TreeId, Bounds<Pixels>)>,
        beside: Option<(VisitId, DropAt)>,
        cx: &App,
    ) -> Option<Div> {
        let (i, source) = rows.iter().enumerate().find_map(|(i, r)| match r {
            RailRow::Page(page) if page.id == visit.id && page.index > 0 => Some((i, *page)),
            _ => None,
        })?;
        let scroll = &self.sidebar_scroll;
        let list = scroll.bounds();
        let c = colors(cx);
        let mut layer = div()
            .relative()
            .w(list.size.width)
            .h(list.size.height)
            .overflow_hidden();
        if let Some(from) = self.sidebar_bounds(i).filter(|b| b.intersects(&list)) {
            let selected = self.focused_page().is_some_and(|p| p.id == visit.id);
            layer = layer.child(cut_branch(source, from.top() - list.top(), selected, c));
        }

        let mut slot = None;
        if let Some((tree, hovered)) = destination {
            let landing = Landing::find(rows, tree, beside)?;
            let RailRow::Page(target) = rows[landing.index] else {
                return None;
            };
            let bounds = self.sidebar_bounds(landing.index)?;
            let edge = match landing.at {
                DropAt::Before => bounds.top(),
                DropAt::After => bounds.bottom(),
            };
            if landing.inline && edge >= list.top() && edge + px(ROW_HEIGHT) <= list.bottom() {
                slot = Some(landing.index + 1);
            } else if (list.top()..=list.bottom()).contains(&edge)
                && (beside.is_some() || !target.folded)
            {
                layer = layer.child(insertion(edge - list.top(), target.indent(), c));
            } else {
                layer = layer.child(
                    div()
                        .absolute()
                        .top(hovered.top() - list.top())
                        .h(hovered.size.height)
                        .w_full()
                        .rounded(px(8.))
                        .bg(rgb(c.green).alpha(0.13))
                        .border_1()
                        .border_color(rgb(c.green).alpha(0.6)),
                );
            }
        }

        // A quick return to a visible slot reverses the same spring.
        let mut title = None;
        for index in scroll.top_item()..=scroll.bottom_item() {
            let Some(page) = RailRow::branch_slot(rows, index) else {
                continue;
            };
            let Some(bounds) = self.sidebar_bounds(index) else {
                continue;
            };
            let name =
                title.get_or_insert_with(|| gpui::SharedString::from(self.page_label(visit.id)));
            let incoming = row()
                .h(px(27.))
                .gap(px(6.))
                .px(px(7.))
                .rounded(px(8.))
                .bg(fade(rgb(c.active), rgb(c.active).alpha(0.35)))
                .text_color(rgb(c.ink))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .child(self.site_icon(&visit.url, 16., cx))
                .child(label(name.clone()).flex_1());
            layer = layer.child(inline_branch(
                index,
                bounds.top() - list.top(),
                page,
                slot == Some(index),
                incoming,
                c,
            ));
        }
        Some(div().child(gpui::anchored().position(list.origin).child(layer)))
    }
}

pub(super) fn fade(left: gpui::Rgba, right: gpui::Rgba) -> gpui::Background {
    gpui::linear_gradient(
        90.,
        gpui::linear_color_stop(left, 0.),
        gpui::linear_color_stop(right, 1.),
    )
}

fn inline_branch(
    index: usize,
    top: Pixels,
    page: PageRow,
    active: bool,
    incoming: Div,
    c: theme::Colors,
) -> impl IntoElement {
    let stem = page.indent() + STEM_X;
    let length = if page.index > 0 {
        24.
    } else if page.folded {
        8.
    } else {
        16.
    };
    let growth = SpringAnimation::new(SpringConfig::new(361., 38., 1.))
        .to(AnimationPhase::from(active))
        .from(false.into());
    div()
        .absolute()
        .top(top)
        .w_full()
        .h(px(ROW_HEIGHT))
        .rounded_b(px(8.))
        .with_spring(("branch-slot", index), growth, move |slot, t| {
            if t.0 == 0. {
                return slot;
            }
            let cover = t.interpolate_between_clamped(0.12..=0.41, 0., 1.);
            let reach = t.interpolate_between_clamped(0.0..=0.65, 0., 1.);
            let open = t.interpolate_between_clamped(0.59..=0.94, 0., 1.);
            let reveal = t.interpolate_between_clamped(0.41..=1., 0., 1.);
            let branch = div()
                .absolute()
                .top(px(-length))
                .w_full()
                .h(px(length + ROW_HEIGHT))
                .opacity(t.interpolate_between_clamped(0.0..=0.27, 0., 1.))
                .child(stroke(AnimationPhase(1.), c, move |path, origin| {
                    let at = |x, y| origin + point(px(stem + x), px(y));
                    let bend = length + 8.;
                    let end = (bend + 12.) * reach;
                    path.move_to(at(0., 0.));
                    path.line_to(at(0., end.min(bend)));
                    if end > bend {
                        let p = (end - bend) / 12.;
                        path.curve_to(
                            at(11. * p * p, bend + 8. * p * (2. - p)),
                            at(0., bend + 8. * p),
                        );
                    }
                }))
                .child(leaf(stem + 10., length + 16., c.green, open))
                .when(page.count == 1, |branch| {
                    branch.child(
                        div()
                            .absolute()
                            .left(px(stem - 2.5))
                            .top(px(-2.5))
                            .size(px(5.))
                            .rounded_full()
                            .bg(rgb(c.green)),
                    )
                });
            slot.bg(rgb(c.tile).alpha(cover)).child(branch).child(
                incoming
                    .absolute()
                    .top(px(2.5))
                    .right(px(6.))
                    .left(px(page.indent() + 26. + 10. * reveal))
                    .opacity(reveal),
            )
        })
}

fn insertion(top: Pixels, indent: f32, c: theme::Colors) -> impl IntoElement {
    let green = rgb(c.green);
    let glide = SpringAnimation::new(SpringConfig::new(2304., 96., 1.))
        .to(top)
        .with_epsilon(0.1);
    div()
        .absolute()
        .top(top - px(1.))
        .left(px(indent + STEM_X))
        .right(px(5.))
        .h(px(2.))
        .with_spring("edge", glide, move |d, y| {
            // Only the leaf travels. Keep the line on the exact edge that a release will use.
            let offset = f32::from(y - top);
            let near = (1. - offset.abs() / ROW_HEIGHT).max(0.);
            d.child(leaf(0., 1. + offset, c.green, near)).child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(fade(green, green.alpha(0.12)))
                    .with_spring("extend", spring(true).from(false.into()), move |line, t| {
                        let reach = t.0 * near.powi(3);
                        line.w(gpui::relative(0.08 + 0.92 * reach))
                            .opacity(0.5 + 0.5 * reach)
                    }),
            )
        })
}

fn cut_branch(page: PageRow, top: Pixels, selected: bool, c: theme::Colors) -> impl IntoElement {
    let base = rgb(if page.grouped { c.tile } else { c.chrome });
    let dim = base.alpha(0.52);
    let cover = if selected {
        rgb(c.active).blend(dim)
    } else {
        base
    };
    let x = page.indent() + STEM_X;
    div()
        .absolute()
        .top(top)
        .w_full()
        .h(px(ROW_HEIGHT))
        .with_spring("snip", spring(true).from(false.into()), move |d, t| {
            d.opacity(t.interpolate_between_clamped(0.0..=0.65, 0., 1.))
                .child(div().absolute().inset_0().bg(dim))
                .child(div().absolute().left(px(x + 1.)).top(px(7.)).w(px(21.)).h(px(18.)).bg(cover))
                .child(drawing(r#"<path d="M1 3Q1 11 9 11H10M12 8L10 14" stroke-width="1.6"/>"#, 16., 18.)
                    .text_color(rgb(c.green)).absolute().left(px(x - 1.)).top(px(5.)))
                .child(drawing(r#"<path d="M1 6Q0 1 7 0Q7 6 1 6M4 8Q7 6 11 10Q6 12 4 8" fill="currentColor" stroke="none"/>"#, 12., 12.)
                    .text_color(rgb(c.green)).absolute()
                    .left(px(x + t.interpolate(9., 14.))).top(px(t.interpolate(11., 3.)))
                    .with_transformation(Transformation::rotate(radians(t.interpolate(-0.7, 0.)))))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(index: usize) -> PageRow {
        PageRow {
            tree: "00000000000000000000000000".parse().unwrap(),
            id: format!("{index:026}").parse().unwrap(),
            index,
            count: 4,
            folded: false,
            grouped: true,
        }
    }

    #[test]
    fn a_session_previews_an_append_below_its_last_tab() {
        let tree = page(0).tree;
        let rows = [
            RailRow::Page(page(0)),
            RailRow::Page(page(1)),
            RailRow::AddBranch(tree),
        ];
        let slot = Landing {
            index: 1,
            at: DropAt::After,
            inline: true,
        };
        assert_eq!(Landing::find(&rows, tree, None), Some(slot));
        assert_eq!(RailRow::branch_slot(&rows, 2).unwrap().id, page(1).id);
        let insert = |index, at| Landing::find(&rows, tree, Some((page(index).id, at))).unwrap();
        assert!(insert(1, DropAt::After).inline);
        assert!(!insert(0, DropAt::After).inline);
        assert!(!insert(1, DropAt::Before).inline);
    }

    #[test]
    fn the_new_branch_button_cannot_connect_two_independent_trees() {
        let other = PageRow {
            tree: "01ARZ3NDEKTSV4RRFFQ69G5FAW".parse().unwrap(),
            ..page(0)
        };
        let tree = page(0).tree;
        let rows = [
            RailRow::Page(page(0)),
            RailRow::Page(other),
            RailRow::AddBranch(tree),
        ];
        assert!(RailRow::branch_slot(&rows, 2).is_none());
        assert!(!Landing::find(&rows, tree, None).unwrap().inline);
        assert!(!Landing::find(&rows, other.tree, None).unwrap().inline);
    }

    #[test]
    fn hovering_a_child_lights_the_path_only_as_far_as_its_leaf() {
        let routes = Routes {
            hover: Some(page(2)),
            keyboard: Some(page(1)),
            selected: Some(page(3)),
            ..Routes::default()
        };
        let marks = |index| {
            let guide = page(index).guide(routes).unwrap();
            (guide.stem, guide.elbow)
        };
        assert_eq!(marks(0), (Some(true), None));
        assert_eq!(marks(1), (Some(true), Some(Elbow::Muted)));
        assert_eq!(marks(2), (Some(false), Some(Elbow::Leaf)));
        assert_eq!(marks(3), (None, Some(Elbow::Muted)));
    }

    #[test]
    fn hovering_a_head_lights_its_tree_and_preserves_a_neighboring_selection() {
        let neighbor = PageRow {
            tree: "01ARZ3NDEKTSV4RRFFQ69G5FAW".parse().unwrap(),
            ..page(1)
        };
        let routes = Routes {
            hover: Some(page(0)),
            selected: Some(neighbor),
            ..Routes::default()
        };
        for index in 1..4 {
            assert_eq!(page(index).guide(routes).unwrap().elbow, Some(Elbow::Lit));
        }
        assert_eq!(neighbor.guide(routes).unwrap().elbow, Some(Elbow::Leaf));
    }

    #[test]
    fn folded_single_page_and_edited_trees_have_no_stem() {
        let routes = Routes::default();
        let folded = PageRow {
            folded: true,
            ..page(0)
        };
        let single = PageRow {
            count: 1,
            ..page(0)
        };
        assert!(folded.guide(routes).is_none());
        assert!(single.guide(routes).is_none());
        let editing = Routes {
            editing: Some(page(1).tree),
            ..routes
        };
        assert!(page(0).guide(editing).is_none());
        assert!(page(2).guide(editing).is_none());
    }
}
