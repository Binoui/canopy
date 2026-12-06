use crate::{
    browser::TreeId,
    forest::resting_visit,
    map::{self, FlowMap, Islands, Room},
};

use super::{Error, Views};

impl Views {
    /// Captures the shown tree and cached projection for layout outside the driver lock.
    pub fn flow(&mut self, room: Room) -> Result<impl FnOnce() -> Option<FlowMap> + use<>, Error> {
        self.flow_projection(room, None)
    }

    /// Captures a tree picked in Islands even if its resting page has not loaded.
    pub fn flow_for(
        &mut self,
        room: Room,
        tree: TreeId,
    ) -> Result<impl FnOnce() -> Option<FlowMap> + use<>, Error> {
        self.flow_projection(room, Some(tree))
    }

    fn flow_projection(
        &mut self,
        room: Room,
        selected: Option<TreeId>,
    ) -> Result<impl FnOnce() -> Option<FlowMap> + use<>, Error> {
        let forest = self.forest()?;
        let showing = self.shown_page().map(|(_, page)| page);
        Ok(move || {
            let (tree, here) = if let Some(tree) = selected {
                let summary = forest.tree(tree).filter(|tree| tree.place.is_tab())?;
                (tree, resting_visit(&forest, summary, showing).id)
            } else {
                let here = showing?;
                (forest.tree_of(here)?, here)
            };
            Some(map::flow(&forest, tree, Some(here), room))
        })
    }

    /// Captures the open trees for layout outside the driver lock.
    pub fn islands(&mut self, room: Room) -> Result<impl FnOnce() -> Islands + use<>, Error> {
        let forest = self.forest()?;
        let here = self.shown_page().map(|(_, page)| page);
        Ok(move || map::islands(&forest, here, room))
    }
}
