use std::collections::HashSet;

use crate::{
    browser::VisitId,
    map::{self, FlowMap, Room},
};

use super::{Error, Views};

/// The map of a session. `tabs` holds the pages open as tabs: the other cards were visited.
pub struct SessionMap {
    pub map: FlowMap,
    pub tabs: HashSet<VisitId>,
}

impl Views {
    /// Captures the tree on screen, or its whole session, for layout outside the driver
    /// lock. Closed pages and trees keep their cards.
    pub fn flow(
        &mut self,
        room: Room,
    ) -> Result<impl FnOnce() -> Option<SessionMap> + use<>, Error> {
        let open = self.arranged()?;
        let tabs = open.tabs().iter().flat_map(|tree| self.tabs.rows(tree.id));
        let tabs = tabs.copied().collect();
        let forest = self.all_forest()?;
        let here = self.shown_page().map(|(_, page)| page);
        let tree = here.and_then(|page| forest.tree_of(page));
        let session = tree.and_then(|tree| self.pane.session(tree));
        let trees = session.map(|session| session.trees.clone());
        Ok(move || {
            let tree = tree?;
            let trees = trees.unwrap_or_else(|| vec![tree]);
            let map = map::flow_trees(&forest, tree, &trees, here, room);
            Some(SessionMap { map, tabs })
        })
    }
}
