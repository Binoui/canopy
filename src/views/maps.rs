use std::collections::HashSet;

use crate::{
    browser::VisitId,
    map::{self, FlowMap, Room},
};

use super::{Error, Views};

/// The map of a session. `tabs` holds the pages open as tabs: the other cards were visited.
pub struct SessionMap {
    /// What the session is called. A tree on its own has none.
    pub session: Option<String>,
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
        let here = self.shown_place();
        let tree = here.and_then(|page| forest.tree_of(page));
        let session = tree.and_then(|tree| self.pane.session(tree));
        let trees = session.map_or(tree.into_iter().collect(), |session| session.trees.clone());
        let session = session.map(|session| session.title.clone());
        let mut names = self.pane.names().clone();
        for tree in trees.iter().filter_map(|&tree| forest.tree(tree)) {
            if tree.custom_name {
                let first = names.entry(self.first_tab(tree.id));
                first.or_insert_with(|| tree.title.clone());
            }
        }
        Ok(move || {
            let mut map = map::flow_trees(&forest, tree?, &trees, here, room);
            for card in &mut map.cards {
                if let Some(name) = names.remove(&card.visit) {
                    card.label = name;
                }
            }
            Some(SessionMap { session, map, tabs })
        })
    }
}
