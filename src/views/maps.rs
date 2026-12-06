use crate::map::{self, FlowMap, Islands, Room};

use super::{Error, Views};

impl Views {
    /// Captures the shown tree and cached projection for layout outside the driver lock.
    pub fn flow(&mut self, room: Room) -> Result<impl FnOnce() -> Option<FlowMap> + use<>, Error> {
        let forest = self.forest()?;
        let here = self.shown_page().map(|(_, page)| page);
        Ok(move || {
            let tree = forest.tree_of(here?)?;
            Some(map::flow(&forest, tree, here, room))
        })
    }

    /// Captures the open trees for layout outside the driver lock.
    pub fn islands(&mut self, room: Room) -> Result<impl FnOnce() -> Islands + use<>, Error> {
        let forest = self.forest()?;
        let here = self.shown_page().map(|(_, page)| page);
        Ok(move || map::islands(&forest, here, room))
    }
}
