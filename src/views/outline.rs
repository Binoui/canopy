//! Rows for a tree's outline, or matching pages across the open trees.

use super::{badge, Error, PageBadge, TreeId, Views, VisitId};
use crate::browser::Standing;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutlinePage {
    pub tree: TreeId,
    pub page: PageBadge,
    pub parent: Option<VisitId>,
    pub pinned: bool,
    pub waiting: bool,
    pub trail: bool,
}

impl Views {
    pub fn outline(
        &mut self,
        tree: Option<TreeId>,
        query: &str,
    ) -> Result<Vec<OutlinePage>, Error> {
        let query = query.trim().to_lowercase();
        let forest = self.forest()?;
        let mut rows = Vec::new();
        if tree.is_none() && query.is_empty() {
            return Ok(rows);
        }
        for summary in forest
            .tabs()
            .iter()
            .filter(|t| tree.is_none_or(|id| id == t.id))
        {
            let mut stack = vec![summary.id.root()];
            while let Some(id) = stack.pop() {
                if forest.is_settled(id) {
                    continue;
                }
                stack.extend(forest.children(id).iter().rev().copied());
                let Some(visit) = forest.visit(id).filter(|_| forest.is_drawn(id)) else {
                    continue;
                };
                if !query.is_empty()
                    && !visit.title.to_lowercase().contains(&query)
                    && !visit.url.as_str().to_lowercase().contains(&query)
                {
                    continue;
                }
                let standing = forest.standing(id);
                rows.push(OutlinePage {
                    tree: summary.id,
                    page: badge(visit),
                    parent: visit.navigation_parent(),
                    pinned: standing == Some(Standing::Pinned),
                    waiting: forest.is_waiting(id),
                    trail: standing == Some(Standing::Archived),
                });
            }
        }
        Ok(rows)
    }
}
