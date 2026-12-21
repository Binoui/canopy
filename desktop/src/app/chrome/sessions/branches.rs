use super::*;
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

impl RailRow {
    pub(in crate::app) fn wire_start(&self) -> Pixels {
        match self {
            Self::Page(page) if page.index > 0 => px(page.indent() + 27.),
            _ => self.stem_x() - px(6.),
        }
    }

    pub(in crate::app) fn stem_x(&self) -> Pixels {
        px(STEM_X
            + match self {
                Self::Page(page) => page.indent(),
                _ => 0.,
            })
    }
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
