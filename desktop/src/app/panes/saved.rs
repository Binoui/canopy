use super::*;
use canopy::browser::VisitState;
use std::fs;
use std::io::{ErrorKind, Write};

const FILE: &str = "page-splits.json";

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedPair {
    #[serde(flatten)]
    pair: Pair,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "load_third"
    )]
    third: Option<ThirdPane>,
}

fn load_third<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<ThirdPane>, D::Error> {
    let value = serde::Deserialize::deserialize(input)?;
    Ok(serde_json::from_value(value).ok())
}

impl Panes {
    pub fn load(dir: &Path) -> Self {
        let enabled = fs::read_to_string(dir.join("experimental-page-windows"))
            .map_or(true, |s| s.trim() != "off");
        if !enabled {
            return Self::default();
        }
        let saved: HashMap<TreeId, SavedPair> = fs::read(dir.join(FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut thirds = saved
            .iter()
            .filter_map(|(&tree, entry)| Some((tree, entry.third?)));
        let pending_third = thirds.next().filter(|_| thirds.next().is_none());
        Self {
            enabled,
            pairs: saved
                .into_iter()
                .map(|(tree, entry)| (tree, entry.pair))
                .collect(),
            pending_third,
            ..Default::default()
        }
    }

    pub(super) fn save_splits(&self, dir: &Path) -> anyhow::Result<()> {
        let path = dir.join(FILE);
        if self.enabled && !self.pairs.is_empty() {
            let saved: HashMap<_, _> = self
                .pairs
                .iter()
                .map(|(&tree, &pair)| {
                    let third = self.capture(tree).and_then(|layout| layout.third);
                    (tree, SavedPair { pair, third })
                })
                .collect();
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            file.write_all(&serde_json::to_vec(&saved)?)?;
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
    fn page_windows_default_on_and_respect_an_existing_preference() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        assert!(Panes::load(dir).enabled);
        fs::write(dir.join("experimental-page-windows"), "off")?;
        assert!(!Panes::load(dir).enabled);
        fs::write(dir.join("experimental-page-windows"), "on")?;
        assert!(Panes::load(dir).enabled);
        Ok(())
    }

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
    fn legacy_incomplete_pair_round_trips_without_a_third_field() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        let tree: TreeId = "00000000000000000000000001".parse()?;
        let pairs = HashMap::from([(tree, Pair::new(tree.root()))]);
        fs::write(dir.join(FILE), serde_json::to_vec(&pairs)?)?;
        let panes = Panes::load(dir);
        assert_eq!(panes.pairs, pairs);
        panes.save_splits(dir)?;
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(dir.join(FILE))?)?;
        assert_eq!(saved, serde_json::to_value(pairs)?);
        Ok(())
    }

    #[test]
    fn third_waits_across_restarts_for_its_pair_and_keeps_focus() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let url = Url::parse("https://example.test/")?;
        tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
        tree.commit(true, url.clone())?;
        let id = tree.forest()?.tabs()[0].id;
        tree.commit(false, url.join("right")?)?;
        let right = tree.current().unwrap().visit;
        tree.commit(false, url.join("third")?)?;
        let visit = tree.current().unwrap().visit;
        let pair = Pair::new(id.root()).place(right, Placement::Right);
        tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
        tree.commit(true, url.clone())?;
        let away = tree.forest()?;
        tree.act(Act::Select(right))?;
        tree.commit(true, url.join("right")?)?;
        let home = tree.forest()?;

        for focused in [false, true] {
            let third = Some(ThirdPane { visit, focused });
            let mut panes = Panes::load(dir);
            panes.restore(id, ClosedPanes { pair, third });
            panes.save_splits(dir)?;
            let legacy: HashMap<TreeId, Pair> = serde_json::from_slice(&fs::read(dir.join(FILE))?)?;
            assert_eq!(legacy[&id], pair);

            let mut panes = Panes::load(dir);
            panes.prune(&away);
            assert_eq!(panes.take_third(&away), None);
            panes.save_splits(dir)?;
            let mut panes = Panes::load(dir);
            panes.prune(&home);
            assert_eq!(panes.take_third(&home), third);
            assert_eq!(panes.take_third(&home), None);
        }
        Ok(())
    }

    #[test]
    fn invalid_thirds_leave_the_pair_intact() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let url = Url::parse("https://example.test/")?;
        tree.act(Act::Go(url.clone(), NavigationTarget::Root))?;
        tree.commit(true, url.clone())?;
        let id = tree.forest()?.tabs()[0].id;
        tree.commit(false, url.join("right")?)?;
        let forest = tree.forest()?;
        let pair = Pair::new(id.root()).place(forest.current().unwrap(), Placement::Right);
        for visit in [
            id.root().to_string(),
            "00000000000000000000000001".into(),
            "bad".into(),
        ] {
            let mut entry = serde_json::to_value(pair)?;
            entry["third"] = serde_json::json!({ "visit": visit, "focused": true });
            fs::write(
                dir.join(FILE),
                serde_json::to_vec(&HashMap::from([(id, entry)]))?,
            )?;
            let mut panes = Panes::load(dir);
            panes.prune(&forest);
            assert_eq!(panes.take_third(&forest), None);
            assert_eq!(panes.pairs[&id], pair);
        }
        Ok(())
    }

    #[test]
    fn multiple_saved_thirds_keep_all_pairs_without_choosing_an_owner() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let dir = profile.path();
        let mut entries = HashMap::new();
        for n in [1, 2] {
            let id: TreeId = format!("{n:026}").parse()?;
            let right = format!("{:026}", n + 2).parse()?;
            let visit = format!("{:026}", n + 4).parse()?;
            entries.insert(
                id,
                SavedPair {
                    pair: Pair::new(id.root()).place(right, Placement::Right),
                    third: Some(ThirdPane {
                        visit,
                        focused: true,
                    }),
                },
            );
        }
        fs::write(dir.join(FILE), serde_json::to_vec(&entries)?)?;
        let panes = Panes::load(dir);
        for (tree, entry) in entries {
            assert_eq!(panes.pairs[&tree], entry.pair);
            assert_eq!(panes.capture(tree).unwrap().third, None);
        }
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
        assert_eq!(Panes::load(dir).pairs, panes.pairs);
        fs::write(dir.join("experimental-page-windows"), "off")?;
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
