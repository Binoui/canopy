use super::*;
use crate::app::{
    column::DropAt,
    panes::{DropHit, SidebarDrop},
};
use gpui::{PathBuilder, canvas, point};

const STEM_X: f32 = 11.5;
pub(super) const INDENT: f32 = 10.;

#[derive(Clone, Copy, Default)]
pub(super) struct Routes {
    pub(super) touch: bool,
    lifted: Option<PageRow>,
    row: Option<usize>,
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
        cue: Cue,
        window: &Window,
        cx: &App,
    ) -> Routes {
        let page = |row: &RailRow| match row {
            RailRow::Page(page) => Some(*page),
            _ => None,
        };
        let touch = window.last_input_was_touch();
        let row = if window.is_window_hovered()
            && !window.last_input_was_keyboard()
            && !touch
            && !cx.has_active_drag()
            && self.menu.is_none()
            && self.popup.is_none()
            && self.form_question().is_none()
        {
            self.sidebar_hit(window.mouse_position()).map(|(i, _)| i)
        } else {
            None
        };
        let hover = row.and_then(|i| rows.get(i).and_then(page));
        let pages = || rows.iter().filter_map(page);
        Routes {
            touch,
            row,
            lifted: match cue {
                Cue::Lift { tab, .. } => Some(tab),
                _ => None,
            },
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

    pub(super) fn over(self, row: usize) -> bool {
        self.row == Some(row)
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
        if self.grouped { INDENT } else { 0. }
    }

    pub(super) fn guide(self, routes: Routes) -> Option<Guide> {
        if self.folded || self.count == 1 || routes.editing == Some(self.tree) {
            return None;
        }
        let route = [
            routes.lifted,
            routes.hover,
            routes.keyboard,
            routes.selected,
        ]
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
    pub(super) fn draw(self, indent: f32, c: theme::Colors) -> Div {
        let mut guide = div()
            .absolute()
            .left(px(indent))
            .top_0()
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

#[derive(Debug, PartialEq)]
struct Landing {
    index: usize,
    at: DropAt,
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
        Some(Self { index, at })
    }
}

const PART: [f32; 3] = [7., 4., 2.];

#[derive(Clone, Copy, Default)]
pub(super) enum Cue {
    #[default]
    None,
    Unchanged,
    Outline(Bounds<Pixels>),
    Gap {
        split: usize,
        edge: Pixels,
        indent: f32,
        bridge: bool,
    },
    Lift {
        from: usize,
        to: usize,
        tab: PageRow,
    },
}

impl Cue {
    fn resolve(
        rows: &[RailRow],
        source: usize,
        hit: &DropHit,
        list: Bounds<Pixels>,
        bounds: impl Fn(usize) -> Option<Bounds<Pixels>>,
    ) -> Option<Self> {
        let RailRow::Page(page) = rows[source] else {
            return None;
        };
        let (tree, beside) = match hit.action {
            SidebarDrop::Place { at, .. } => {
                let (split, edge) = hit.edge(at);
                if !(list.top()..=list.bottom()).contains(&edge) {
                    return None;
                }
                let same_list = rows[source.min(hit.index)..=source.max(hit.index)]
                    .iter()
                    .all(|row| matches!(row, RailRow::Page(p) if p.grouped == page.grouped));
                if same_list {
                    if page.count == 1 || page.folded {
                        return Self::lift(rows, source, split);
                    }
                    let first = source - page.index;
                    if (first..=first + page.count).contains(&split) {
                        return Some(Self::Unchanged);
                    }
                }
                return Some(Self::Gap {
                    split,
                    edge,
                    indent: 0.,
                    bridge: false,
                });
            }
            SidebarDrop::Join(_) => return None,
            SidebarDrop::Row { row, at } => (page.tree, Some((row, at))),
            SidebarDrop::Transfer { tree, beside } => (tree, beside),
        };
        let landing = Landing::find(rows, tree, beside)?;
        let RailRow::Page(target) = rows[landing.index] else {
            return None;
        };
        let anchor = bounds(landing.index)?;
        let (split, edge) = match landing.at {
            DropAt::Before => (landing.index, anchor.top()),
            DropAt::After => (landing.index + 1, anchor.bottom()),
        };
        if !(list.top()..=list.bottom()).contains(&edge) || (beside.is_none() && target.folded) {
            return Some(Self::Outline(hit.bounds));
        }
        if tree == page.tree {
            return Self::lift(rows, source, split);
        }
        Some(Self::Gap {
            split,
            edge,
            indent: target.indent(),
            bridge: match landing.at {
                DropAt::Before => target.index > 0,
                DropAt::After => !target.folded && target.index + 1 < target.count,
            },
        })
    }

    fn lift(rows: &[RailRow], from: usize, split: usize) -> Option<Self> {
        let to = split - usize::from(from < split);
        if from == to {
            return Some(Self::Unchanged);
        }
        let RailRow::Page(mut tab) = rows[from] else {
            return None;
        };
        if let RailRow::Page(target) = rows[to]
            && tab.tree == target.tree
        {
            tab.index = target.index;
        }
        Some(Self::Lift { from, to, tab })
    }

    fn position(self, index: usize) -> usize {
        match self {
            Self::Lift { from, to, .. } if index == from => to,
            Self::Lift { from, to, .. } if from < index && index <= to => index - 1,
            Self::Lift { from, to, .. } if to <= index && index < from => index + 1,
            _ => index,
        }
    }

    pub(super) fn project_page(self, index: usize, mut page: PageRow) -> PageRow {
        if let Self::Lift { tab, .. } = self
            && tab.tree == page.tree
        {
            if tab.id == page.id {
                return tab;
            }
            page.index = self.position(index) - (index - page.index);
        }
        page
    }

    fn offset(self, index: usize) -> Pixels {
        match self {
            Self::Gap { split, .. } => {
                let distance = if index < split {
                    split - index - 1
                } else {
                    index - split
                };
                let shift = PART.get(distance).copied().unwrap_or_default();
                px(if index < split { -shift } else { shift })
            }
            _ => px(ROW_HEIGHT * (self.position(index) as f32 - index as f32)),
        }
    }

    fn shift(self, index: usize) -> SpringAnimation<Pixels> {
        SpringAnimation::new(SpringConfig::new(900., 60., 1.))
            .to(self.offset(index))
            .from(Pixels::ZERO)
            .with_epsilon(0.1)
    }

    pub(super) fn slot(self, index: usize, row: Stateful<Div>, page: Option<PageRow>) -> Div {
        let key = match page {
            Some(page) => gpui::ElementId::named_usize(page.id.to_string(), index),
            None => ("rail-row", index).into(),
        };
        let lifted = matches!(self, Self::Lift { from, .. } if from == index);
        stack().child(row.with_spring(key, self.shift(index), move |row, y| {
            row.relative().top(y).when(lifted, |r| r.invisible())
        }))
    }
}

impl Shell {
    fn cue(&self, rows: &[RailRow], visit: VisitId, hit: Option<&DropHit>) -> Cue {
        let Some(hit) = hit else { return Cue::None };
        let Some(source) = rows
            .iter()
            .position(|r| matches!(r, RailRow::Page(p) if p.id == visit))
        else {
            return Cue::None;
        };
        Cue::resolve(rows, source, hit, self.sidebar_scroll.bounds(), |i| {
            self.sidebar_bounds(i)
        })
        .unwrap_or_default()
    }

    pub(super) fn rail_feedback(
        &self,
        rows: &[RailRow],
        window: &Window,
        cx: &App,
    ) -> (Cue, Option<VisitId>) {
        let Some((visit, branch, hit)) = self.sidebar_drag(rows, window, cx) else {
            return (Cue::None, None);
        };
        let cue = self.cue(rows, visit, hit.as_ref());
        (cue, branch.then_some(visit))
    }

    pub(in crate::app) fn branch_preview(
        &self,
        rows: &[RailRow],
        visit: &Visit,
        branch: bool,
        hit: Option<&DropHit>,
        cx: &App,
    ) -> Option<Div> {
        let cue = self.cue(rows, visit.id, hit);
        if !branch && !matches!(cue, Cue::Lift { .. }) {
            return matches!(cue, Cue::Unchanged).then(div);
        }
        let scroll = &self.sidebar_scroll;
        let list = scroll.bounds();
        let c = colors(cx);
        let mut layer = div()
            .relative()
            .w(list.size.width)
            .h(list.size.height)
            .overflow_hidden();
        match cue {
            Cue::Lift {
                from, tab: target, ..
            } => {
                let start = self.sidebar_bounds(from)?.top() - list.top();
                let guide = target.guide(Routes {
                    selected: Some(target),
                    ..Routes::default()
                });
                let (name, start_x) = if target.index == 0 {
                    let tree = self.forest.tree(target.tree).unwrap();
                    (self.tab_title(tree, visit.id), HEAD)
                } else {
                    (self.page_label(visit.id), CHILD)
                };
                let tab = row()
                    .absolute()
                    .h(px(28.))
                    .top(px(2.))
                    .left(px(target.indent() + start_x - 7.))
                    .right(px(4.))
                    .px(px(6.))
                    .gap(px(8.))
                    .rounded(px(8.))
                    .bg(rgb(c.here))
                    .border_1()
                    .border_color(rgb(c.green).alpha(0.52))
                    .shadow_sm()
                    .text_color(rgb(c.ink))
                    .text_size(px(13.))
                    .font_weight(FontWeight(550.))
                    .child(self.site_icon(&visit.url, 16., cx))
                    .child(label(name).flex_1());
                layer = layer.child(
                    div()
                        .absolute()
                        .w_full()
                        .h(px(ROW_HEIGHT))
                        .children(guide.map(|g| g.draw(target.indent(), c)))
                        .when(target.index == 0, |d| {
                            d.child(leaf(target.indent() + 5., 16., c.green, 1.))
                        })
                        .child(tab)
                        .with_spring("lift", cue.shift(from), move |d, y| d.top(start + y)),
                );
            }
            Cue::Gap {
                edge,
                indent,
                bridge,
                ..
            } => {
                layer = layer.child(insertion(edge - list.top(), indent, bridge, c));
            }
            Cue::Outline(hovered) => {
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
            Cue::Unchanged | Cue::None => {}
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

fn insertion(top: Pixels, indent: f32, bridge: bool, c: theme::Colors) -> impl IntoElement {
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
        .when(bridge, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(-0.6))
                    .top(px(1. - PART[0]))
                    .w(px(1.2))
                    .h(px(2. * PART[0]))
                    .bg(rgb(c.muted).blend(green.alpha(0.25)).alpha(0.42)),
            )
        })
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

pub(super) fn cut_branch(page: PageRow, selected: bool, c: theme::Colors) -> impl IntoElement {
    let base = rgb(c.chrome);
    let dim = base.alpha(0.52);
    let cover = if selected {
        rgb(c.here).blend(dim)
    } else {
        base
    };
    let x = page.indent() + STEM_X;
    div()
        .absolute()
        .top_0()
        .left_0()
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

    fn slot(index: usize) -> Bounds<Pixels> {
        Bounds::new(
            point(px(8.), px(40. + ROW_HEIGHT * index as f32)),
            gpui::size(px(240.), px(ROW_HEIGHT)),
        )
    }

    #[test]
    fn lifted_tab_and_neighbors_land_in_the_order_that_release_saves() -> Result<()> {
        use canopy::browser::NavigationTarget;
        let mut browser = Tree::open(Path::new(":memory:"))?;
        let url = Url::parse("https://example.test/")?;
        browser.act(Act::Go(url.clone(), NavigationTarget::Root))?;
        browser.commit(true, url.clone())?;
        for name in ["one", "two", "three"] {
            browser.queue(url.join(name)?)?;
        }
        let forest = browser.forest()?;
        let tree = forest.tabs()[0].id;
        let mut original = Organization::default();
        original.reconcile(&forest);
        let tabs = original.tabs(tree);
        assert_eq!(tabs.len(), 4);
        let rows: Vec<_> = tabs
            .iter()
            .enumerate()
            .map(|(index, &id)| {
                RailRow::Page(PageRow {
                    tree,
                    id,
                    ..page(index)
                })
            })
            .collect();
        let list = slot(0).union(&slot(tabs.len() - 1));
        for (from, &visit) in tabs.iter().enumerate() {
            for (index, &row) in tabs.iter().enumerate().filter(|(_, id)| **id != visit) {
                for at in [DropAt::Before, DropAt::After] {
                    let hit = DropHit {
                        action: SidebarDrop::Row { row, at },
                        index,
                        bounds: slot(index),
                    };
                    let cue = Cue::resolve(&rows, from, &hit, list, |i| Some(slot(i)))
                        .unwrap_or_default();
                    let mut saved = original.clone();
                    assert!(saved.move_row(&forest, visit, row, at));
                    for (to, id) in saved.tabs(tree).iter().enumerate() {
                        let old = tabs.iter().position(|v| v == id).unwrap();
                        assert_eq!(slot(old).top() + cue.offset(old), slot(to).top());
                        let RailRow::Page(page) = rows[old] else {
                            unreachable!()
                        };
                        assert_eq!(cue.project_page(old, page).index, to);
                    }
                    assert_eq!(matches!(cue, Cue::Lift { .. }), tabs != saved.tabs(tree));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn a_branch_append_opens_around_the_last_visible_edge() {
        let other = PageRow {
            tree: "01ARZ3NDEKTSV4RRFFQ69G5FAW".parse().unwrap(),
            ..page(0)
        };
        let rows = [RailRow::Page(page(1)), RailRow::Page(other)];
        let hit = DropHit {
            action: SidebarDrop::Transfer {
                tree: other.tree,
                beside: None,
            },
            index: 1,
            bounds: slot(1),
        };
        let gap = Cue::resolve(&rows, 0, &hit, slot(0).union(&slot(1)), |i| Some(slot(i))).unwrap();
        assert!(matches!(gap, Cue::Gap { edge, .. } if edge == slot(1).bottom()));
        assert!(gap.offset(1) < Pixels::ZERO);
        assert!(gap.offset(2) > Pixels::ZERO);
    }

    #[test]
    fn a_single_tree_trades_places_with_its_neighbors_but_join_keeps_rows_still() {
        use canopy::layout::Anchor;
        let rows: Vec<_> = (0..10)
            .map(|i| {
                RailRow::Page(PageRow {
                    tree: format!("{i:026}").parse().unwrap(),
                    index: 0,
                    count: 1,
                    grouped: false,
                    ..page(i)
                })
            })
            .collect();
        let tree = rows[4].tree();
        let hit = |action| DropHit {
            action,
            index: 4,
            bounds: slot(4),
        };
        let cue = |action| {
            Cue::resolve(&rows, 0, &hit(action), slot(0).union(&slot(9)), |_| None)
                .unwrap_or_default()
        };
        let lift = cue(SidebarDrop::Place {
            anchor: Anchor::Tree(tree),
            at: DropAt::After,
        });
        assert_eq!(lift.offset(4), px(-ROW_HEIGHT));
        assert_eq!(lift.offset(5), Pixels::ZERO);
        assert_eq!(lift.offset(0), px(ROW_HEIGHT * 4.));
        assert_eq!(lift.offset(9), Pixels::ZERO);
        let join = cue(SidebarDrop::Join(tree));
        assert_eq!(join.offset(4), Pixels::ZERO);
        assert_eq!(join.offset(5), Pixels::ZERO);
    }

    #[test]
    fn an_expanded_tree_opens_a_local_gap_only_when_it_would_move() {
        use canopy::layout::Anchor;
        let mut rows: Vec<_> = (0..4).map(|i| RailRow::Page(page(i))).collect();
        rows.extend((4..9).map(|i| {
            RailRow::Page(PageRow {
                tree: format!("{i:026}").parse().unwrap(),
                index: 0,
                count: 1,
                ..page(i)
            })
        }));
        let place = |at| {
            let hit = DropHit {
                action: SidebarDrop::Place {
                    anchor: Anchor::Tree(rows[4].tree()),
                    at,
                },
                index: 4,
                bounds: slot(4),
            };
            Cue::resolve(&rows, 0, &hit, slot(0).union(&slot(8)), |_| None).unwrap()
        };
        assert!(matches!(place(DropAt::Before), Cue::Unchanged));
        let gap = place(DropAt::After);
        let offsets: Vec<_> = (0..rows.len()).map(|i| f32::from(gap.offset(i))).collect();
        assert_eq!(offsets, [0., 0., -2., -4., -7., 7., 4., 2., 0.]);
    }

    #[test]
    fn a_page_dropped_on_a_tree_lands_below_its_last_tab() {
        let other = PageRow {
            tree: "01ARZ3NDEKTSV4RRFFQ69G5FAW".parse().unwrap(),
            ..page(0)
        };
        let tree = page(0).tree;
        let rows = [
            RailRow::Page(page(0)),
            RailRow::Page(page(1)),
            RailRow::Page(other),
        ];
        let at = |index, at| Some(Landing { index, at });
        assert_eq!(Landing::find(&rows, tree, None), at(1, DropAt::After));
        assert_eq!(Landing::find(&rows, other.tree, None), at(2, DropAt::After));
        let beside = Some((page(0).id, DropAt::Before));
        assert_eq!(Landing::find(&rows, tree, beside), at(0, DropAt::Before));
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
