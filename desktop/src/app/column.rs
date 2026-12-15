use canopy::{
    browser::{Standing, TreeId, VisitId},
    forest::ForestProjection,
};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Outline {
    pub full: bool,
    pub revealed: HashSet<VisitId>,
}

#[derive(Debug)]
pub struct Line {
    pub id: VisitId,
    pub depth: usize,
    pub skipped: Vec<VisitId>,
    pub path: bool,
    pub guides: u8,
}

#[derive(Default)]
pub struct Column {
    pub rows: Vec<Line>,
    pub hidden: usize,
}

impl Column {
    pub fn new(
        forest: &ForestProjection,
        tree: TreeId,
        whole: bool,
        keep_visible: &std::collections::HashSet<VisitId>,
    ) -> Self {
        struct Node {
            id: VisitId,
            parent: Option<usize>,
            keep: bool,
            forks: usize,
            path: bool,
            depth: usize,
        }
        let mut nodes = Vec::new();
        let mut stack = Vec::new();
        for (page, depth) in forest.session_pages(tree) {
            stack.truncate(depth);
            let parent = stack.last().copied().flatten();
            let current = Some(page.id) == forest.current();
            let visible = current || keep_visible.contains(&page.id);
            if !forest.is_drawn(page.id) && !visible {
                stack.push(parent);
                continue;
            }
            nodes.push(Node {
                id: page.id,
                parent,
                keep: whole
                    || visible
                    || forest.standing(page.id).is_some_and(Standing::in_session),
                forks: 0,
                path: current,
                depth: 0,
            });
            stack.push(Some(nodes.len() - 1));
        }
        for i in (0..nodes.len()).rev() {
            let (ancestors, rest) = nodes.split_at_mut(i);
            let node = &mut rest[0];
            node.keep |= node.forks > 1;
            if let Some(parent) = node.parent {
                ancestors[parent].forks += usize::from(node.keep || node.forks > 0);
                ancestors[parent].path |= node.path;
            }
        }
        let mut rows = Vec::new();
        for i in 0..nodes.len() {
            let (ancestors, rest) = nodes.split_at_mut(i);
            let node = &mut rest[0];
            if let Some(parent) = node.parent {
                let p = &ancestors[parent];
                node.depth = p.depth + usize::from(p.keep);
            }
            if node.keep {
                let mut skipped = Vec::new();
                let mut parent = node.parent;
                while let Some(p) = parent.map(|i| &ancestors[i]).filter(|p| !p.keep) {
                    skipped.push(p.id);
                    parent = p.parent;
                }
                rows.push(Line {
                    id: node.id,
                    depth: node.depth.min(3),
                    skipped,
                    path: node.path,
                    guides: 0,
                });
            }
        }
        let mut guides = 0;
        for row in rows.iter_mut().rev() {
            let level = 1 << row.depth;
            guides &= level - 1;
            row.guides = guides;
            guides |= level;
        }
        Self {
            hidden: nodes.len() - rows.len(),
            rows,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tree::{Act, Tree};
    use canopy::browser::{NavigationTarget, VisitState};
    use std::path::Path;
    use url::Url;

    #[test]
    fn opened_siblings_under_a_dismissed_link_stay_at_the_same_depth() -> anyhow::Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let root = Url::parse("https://example.test/")?;
        tree.act(Act::Go(root.clone(), NavigationTarget::Root))?;
        tree.commit(true, root.clone())?;
        let tab = tree.forest()?.tabs()[0].id;
        tree.commit(false, root.join("middle")?)?;
        let middle = tree.forest()?.current().unwrap();
        tree.commit(false, root.join("a")?)?;
        let a = tree.forest()?.current().unwrap();
        let back = tree.act(Act::Back)?.unwrap();
        tree.commit(true, back)?;
        tree.commit(false, root.join("b")?)?;
        let b = tree.forest()?.current().unwrap();

        let mut snapshot = tree.browser.snapshot()?;
        let link = snapshot.visits.iter_mut().find(|p| p.id == middle).unwrap();
        link.opened_at = None;
        link.dismissed_at = Some(link.created_at);
        link.state = VisitState::Queued;
        link.seat = None;
        let forest = ForestProjection::from_snapshot(snapshot, tree.browser.tree_states()?)?;
        assert!(!forest.is_drawn(middle));
        let full = Column::new(&forest, tab, true, &tree.audible);
        let rows: Vec<_> = full.rows.iter().map(|r| (r.id, r.depth, r.path)).collect();
        assert_eq!(rows, [(tab.root(), 0, true), (a, 1, false), (b, 1, true)]);
        Ok(())
    }
}
