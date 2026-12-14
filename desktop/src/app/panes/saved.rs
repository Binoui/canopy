use super::*;
use canopy::browser::VisitState;
use std::fs;
use std::io::{ErrorKind, Write};

const FILE: &str = "page-splits.json";

pub(super) fn load(dir: &Path) -> HashMap<TreeId, Pair> {
    fs::read(dir.join(FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

impl Panes {
    pub(super) fn save_splits(&self, dir: &Path) -> anyhow::Result<()> {
        let path = dir.join(FILE);
        if self.enabled && !self.pairs.is_empty() {
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            file.write_all(&serde_json::to_vec(&self.pairs)?)?;
            file.persist(path)?;
        } else if let Err(error) = fs::remove_file(path)
            && error.kind() != ErrorKind::NotFound
        {
            return Err(error.into());
        }
        Ok(())
    }
}

impl Pair {
    pub(super) fn valid(self, tree: TreeId, forest: &ForestProjection) -> bool {
        self.slots[0] != self.slots[1]
            && forest.tree(tree).is_some_and(|t| t.place.is_tab())
            && self.slots.into_iter().flatten().all(|id| {
                forest.tree_of(id) == Some(tree)
                    && !forest.is_settled(id)
                    && forest
                        .visit(id)
                        .is_some_and(|v| v.state == VisitState::Opened)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canopy::browser::NavigationTarget;

    #[test]
    fn reload_keeps_sides_and_divider_and_docks_the_window() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        fs::write(dir.join("experimental-page-windows"), "on")?;
        let mut panes = Panes::load(dir);
        let tree: TreeId = "00000000000000000000000001".parse()?;
        let left = "00000000000000000000000002".parse()?;
        let pair = Pair {
            slots: [Some(left), Some(tree.root())],
            split: Split::try_from(0.35).unwrap(),
            detached: true,
        };
        panes.pairs.insert(tree, Pair::new(tree.root()));
        panes.save_splits(dir)?;
        panes.pairs.insert(tree, pair);
        panes.save_splits(dir)?;
        let loaded = Panes::load(dir);
        assert_eq!(loaded.pairs[&tree].slots, pair.slots);
        assert_eq!(loaded.pairs[&tree].split, pair.split);
        assert!(!loaded.pairs[&tree].detached);
        Ok(())
    }

    #[test]
    fn disabled_and_empty_splits_remove_saved_state() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        let tree: TreeId = "00000000000000000000000001".parse()?;
        let mut panes = Panes {
            enabled: true,
            ..Default::default()
        };
        panes.pairs.insert(tree, Pair::new(tree.root()));
        panes.save_splits(dir)?;
        assert!(dir.join(FILE).exists());
        assert!(Panes::load(dir).pairs.is_empty());
        panes.enabled = false;
        panes.save_splits(dir)?;
        assert!(!dir.join(FILE).exists());

        panes.enabled = true;
        panes.save_splits(dir)?;
        panes.pairs.clear();
        panes.save_splits(dir)?;
        assert!(!dir.join(FILE).exists());
        panes.save_splits(dir)
    }

    #[test]
    fn corrupt_state_and_invalid_fractions_are_ignored() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        fs::write(dir.join("experimental-page-windows"), "on")?;
        fs::write(dir.join(FILE), "{")?;
        assert!(Panes::load(dir).pairs.is_empty());
        for value in ["-0.1", "0", "1", "1.1", "1e100", "null"] {
            assert!(serde_json::from_str::<Split>(value).is_err());
        }
        Ok(())
    }

    #[test]
    fn only_distinct_opened_pages_in_the_open_tree_are_valid() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let url = Url::parse("https://example.test/")?;
        tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
        tree.commit(true, url.clone())?;
        let tab = tree.forest()?.tabs()[0].id;
        tree.queue(url.join("queued")?)?;
        let queued = tree.forest()?.children(tab.root())[0];
        tree.commit(false, url.join("child")?)?;
        let forest = tree.forest()?;
        let child = forest.current().unwrap();
        let single = Pair::new(tab.root());
        let pair = single.place(child, Placement::Right);
        assert!(single.valid(tab, &forest));
        assert!(pair.valid(tab, &forest));
        assert!(!Pair::new(queued).valid(tab, &forest));
        for slots in [[None, None], [Some(child); 2]] {
            assert!(!Pair { slots, ..pair }.valid(tab, &forest));
        }
        tree.change(&forest, Change::CloseBranch)?;
        assert!(!pair.valid(tab, &tree.forest()?));
        let other = url.join("other")?;
        tree.act(Act::Go(other.clone(), NavigationTarget::Root))?;
        tree.commit(true, other)?;
        let forest = tree.forest()?;
        let foreign = forest.current().unwrap();
        assert!(!single.place(foreign, Placement::Right).valid(tab, &forest));
        tree.change(&forest, Change::Close(tab))?;
        assert!(!single.valid(tab, &tree.forest()?));
        Ok(())
    }
}
