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
    drawing(
        r#"<path fill="currentColor" stroke="none" d="M0 5Q2 -1 9 0Q7 6 0 5"/>"#,
        9.,
        6.,
    )
    .absolute()
    .left(px(21.))
    .top(px(11.))
    .text_color(rgb(color))
    .with_spring("leaf", spring(lit).from(false.into()), |leaf, t| {
        leaf.opacity(t.0)
    })
}

impl RailRow {
    pub(in crate::app) fn branch_slot(rows: &[Self], index: usize) -> Option<VisitId> {
        let [Self::Page(last), Self::AddBranch(tree)] = rows.get(index.checked_sub(1)?..=index)?
        else {
            return None;
        };
        (last.tree == *tree).then_some(last.id)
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
        tree: TreeId,
        beside: Option<(VisitId, DropAt)>,
        hovered: Bounds<Pixels>,
        cx: &App,
    ) -> Option<Div> {
        let (i, source) = rows.iter().enumerate().find_map(|(i, r)| match r {
            RailRow::Page(page) if page.id == visit.id && page.index > 0 => Some((i, *page)),
            _ => None,
        })?;
        let landing = Landing::find(rows, tree, beside)?;
        let RailRow::Page(target) = rows[landing.index] else {
            return None;
        };
        let bounds = self.sidebar_bounds(landing.index)?;
        let list = self.sidebar_scroll.bounds();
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

        let incoming = row()
            .h(px(27.))
            .gap(px(6.))
            .px(px(7.))
            .rounded(px(7.))
            .bg(rgb(c.active))
            .text_color(rgb(c.ink))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .child(self.site_icon(&visit.url, 16., cx))
            .child(label(self.page_label(visit.id)).flex_1());

        let mut preview = div();
        if landing.inline
            && bounds.bottom() >= list.top()
            && bounds.bottom() + px(ROW_HEIGHT) <= list.bottom()
        {
            layer = layer.child(inline_branch(
                landing.index,
                bounds.bottom() - list.top(),
                target,
                incoming,
                c,
            ));
        } else {
            let edge = match landing.at {
                DropAt::Before => bounds.top(),
                DropAt::After => bounds.bottom(),
            };
            let y = if beside.is_some() && (list.top()..=list.bottom()).contains(&edge) {
                layer = layer.child(
                    div()
                        .absolute()
                        .top(edge - list.top() - px(1.))
                        .left(px(target.indent() + STEM_X))
                        .right_0()
                        .h(px(2.))
                        .rounded_full()
                        .bg(rgb(c.green)),
                );
                edge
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
                hovered.center().y
            };
            let tip = branch_tip(landing.index, incoming, c);
            preview = preview.child(
                gpui::anchored()
                    .position(point(list.right() - px(3.), y - px(16.)))
                    .snap_to_window_with_margin(px(6.))
                    .child(tip),
            );
        }
        Some(preview.child(gpui::anchored().position(list.origin).child(layer)))
    }
}

fn inline_branch(
    index: usize,
    top: Pixels,
    page: PageRow,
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
    let twig = Guide {
        stem: None,
        elbow: Some(Elbow::Leaf),
    };
    let branch = div()
        .absolute()
        .top(px(-length))
        .w_full()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .left(px(stem - 0.9))
                .w(px(1.8))
                .h(px(length))
                .bg(rgb(c.green)),
        )
        .child(twig.draw(page.indent(), false, c).top(px(length)))
        .with_spring("grow", spring(true).from(false.into()), move |d, t| {
            d.h(px((length + ROW_HEIGHT) * t.0))
        });
    div()
        .id(("branch-slot", index))
        .absolute()
        .top(top)
        .w_full()
        .h(px(ROW_HEIGHT))
        .bg(rgb(c.tile))
        .rounded_b(px(8.))
        .when(page.count == 1, |slot| {
            slot.child(
                div()
                    .absolute()
                    .left(px(stem - 2.5))
                    .top(px(-length - 2.5))
                    .size(px(5.))
                    .rounded_full()
                    .bg(rgb(c.green)),
            )
        })
        .child(branch)
        .child(incoming.absolute().top(px(2.5)).right(px(6.)).with_spring(
            "incoming",
            spring(true).from(false.into()),
            move |tab, t| {
                let reveal = t.interpolate_between_clamped(0.35..=1., 0., 1.);
                tab.left(px(page.indent() + 27. + 9. * reveal))
                    .opacity(reveal)
            },
        ))
}

fn branch_tip(index: usize, incoming: Div, c: theme::Colors) -> impl IntoElement {
    row()
        .child(drawing(r#"<path d="M1 6C14 6 6 18 21 18" stroke-width="2"/><path d="M13 16Q13 10 21 9Q21 15 13 16" stroke="none" fill="currentColor"/>"#, 24., 24.)
            .text_color(rgb(c.green)))
        .child(incoming.w(px(184.)).h(px(32.)).shadow_md()
            .border_1().border_color(rgb(c.green).alpha(0.6)))
        .with_spring(("incoming", index), spring(true).from(false.into()), |tab, t| {
            tab.relative().top(px(t.interpolate(4., 7.))).opacity(t.0)
        })
}

fn cut_branch(page: PageRow, top: Pixels, selected: bool, c: theme::Colors) -> impl IntoElement {
    let base = rgb(if page.grouped { c.tile } else { c.chrome });
    let dim = base.alpha(0.6);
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
        .child(div().absolute().inset_0().bg(dim))
        .child(div().absolute().left(px(x + 1.)).top(px(7.)).w(px(21.)).h(px(18.)).bg(cover))
        .child(drawing(r#"<path d="M1 3Q1 11 9 11H10M12 8L10 14" stroke-width="1.6"/>"#, 16., 18.)
            .text_color(rgb(c.green)).absolute().left(px(x - 1.)).top(px(5.)))
        .child(drawing(r#"<path d="M1 6Q0 1 7 0Q7 6 1 6M4 8Q7 6 11 10Q6 12 4 8" fill="currentColor" stroke="none"/>"#, 12., 12.)
            .text_color(rgb(c.green)).absolute()
            .with_spring("snip", spring(true).from(false.into()), move |leaves, t| {
                leaves.left(px(x + t.interpolate(10., 14.))).top(px(t.interpolate(11., 3.))).opacity(t.0)
            }))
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
        assert_eq!(RailRow::branch_slot(&rows, 2), Some(page(1).id));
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
