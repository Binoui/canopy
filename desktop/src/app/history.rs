use canopy::{
    browser::{
        Document, Step, VisitId,
        policy::{BackEntry, BackFrom, BackTarget, back_target, same_open_tree},
    },
    forest::ForestProjection,
};
use canopy_desktop::page::{EntryId, HistorySnapshot};
use std::collections::HashMap;
use url::Url;

use crate::app::tree::{LivePage, Target};

pub struct Entry {
    pub visit: VisitId,
    pub url: Url,
    pub post: bool,
}

#[derive(Default)]
pub struct History {
    pub confirmed_get: bool,
    ids: Vec<EntryId>,
    cursor: usize,
    bindings: HashMap<EntryId, Entry>,
}

impl History {
    pub fn bind(&mut self, snapshot: HistorySnapshot, page: &Document) {
        self.confirmed_get = snapshot.get && !snapshot.post && !snapshot.submission;
        self.bindings.retain(|id, _| snapshot.entries.contains(id));
        if let Some(id) = snapshot.current() {
            self.bindings.insert(
                id,
                Entry {
                    visit: page.visit,
                    url: page.page_url.clone(),
                    post: snapshot.post,
                },
            );
        }
        self.cursor = snapshot.current().map_or(0, |_| snapshot.index);
        self.ids = snapshot.entries;
    }

    pub fn restrict_to_tree(&mut self, forest: &ForestProjection, shown: VisitId) -> bool {
        if self.bindings.values().all(|entry| {
            same_open_tree(forest, shown, entry.visit) && !forest.is_settled(entry.visit)
        }) {
            return false;
        }
        let current = self.current();
        self.bindings.retain(|id, _| Some(*id) == current);
        self.ids.retain(|id| Some(*id) == current);
        self.cursor = 0;
        true
    }

    pub fn entry(&self, id: EntryId) -> Option<&Entry> {
        self.bindings.get(&id)
    }

    pub fn current(&self) -> Option<EntryId> {
        self.ids.get(self.cursor).copied()
    }

    fn earlier(&self) -> impl Iterator<Item = (usize, EntryId, &Entry)> {
        self.ids[..self.cursor]
            .iter()
            .rev()
            .enumerate()
            .filter_map(|(i, &id)| Some((i + 1, id, self.entry(id)?)))
    }

    fn later(&self) -> impl Iterator<Item = (EntryId, &Entry)> {
        self.ids
            .iter()
            .skip(self.cursor + 1)
            .filter_map(|&id| Some((id, self.entry(id)?)))
    }

    pub fn back(
        &self,
        forest: &ForestProjection,
        shown: &Document,
        at_tab_start: bool,
    ) -> Option<(VisitId, Option<EntryId>)> {
        if at_tab_start {
            return self
                .earlier()
                .find(|(_, _, e)| e.visit == shown.visit && e.url != shown.page_url)
                .map(|(_, entry, e)| (e.visit, Some(entry)));
        }
        let earlier = self
            .earlier()
            .filter(|(_, _, e)| !forest.is_settled(e.visit))
            .map(|(steps, _, entry)| BackEntry {
                steps,
                visit: entry.visit,
                changes_uri: entry.url != shown.page_url,
            })
            .collect::<Vec<_>>();
        match back_target(
            forest,
            BackFrom::Shown {
                visit: shown.visit,
                earlier: &earlier,
            },
        ) {
            BackTarget::Engine(entry) | BackTarget::InPage(entry) => {
                Some((entry.visit, Some(self.ids[self.cursor - entry.steps])))
            }
            BackTarget::Parent(visit) => Some((visit, None)),
            BackTarget::Boundary => None,
        }
    }

    pub fn forward(&self, forest: &ForestProjection, shown: VisitId) -> Option<(VisitId, EntryId)> {
        self.later()
            .find(|(_, entry)| {
                same_open_tree(forest, shown, entry.visit) && !forest.is_settled(entry.visit)
            })
            .map(|(id, entry)| (entry.visit, id))
    }

    fn nearest(&self, visit: VisitId) -> Option<EntryId> {
        self.ids
            .iter()
            .enumerate()
            .filter(|(index, id)| {
                *index != self.cursor && self.entry(**id).is_some_and(|e| e.visit == visit)
            })
            .min_by_key(|(index, _)| index.abs_diff(self.cursor))
            .map(|(_, &id)| id)
    }

    pub fn step(&self, id: EntryId, back: Step) -> Step {
        if self.earlier().any(|(_, earlier, _)| earlier == id) {
            back
        } else {
            Step::Advance
        }
    }
}

impl LivePage {
    pub fn traversal(&self, visit: VisitId, wanted: Option<EntryId>, step: Step) -> Option<Target> {
        let history = &self.history;
        let entry = wanted.or_else(|| history.nearest(visit))?;
        let bound = history.entry(entry)?;
        (bound.visit == visit && history.current() != Some(entry)).then_some(Target::Traverse {
            document: self.document,
            entry,
            step,
            post: bound.post,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tree::{Act, Tree};
    use anyhow::Result;
    use canopy::browser::{NavigationTarget, Sound};
    use std::path::Path;

    const A: &str = "https://example.test/a";
    const B: &str = "https://example.test/b";
    const C: &str = "https://example.test/c";

    fn snapshot(ids: &[u32], index: usize) -> HistorySnapshot {
        HistorySnapshot {
            entries: ids.iter().copied().map(EntryId).collect(),
            index,
            get: true,
            post: false,
            traversal: false,
            submission: false,
            named_target_reuse: false,
        }
    }

    fn start(tree: &mut Tree, document: u32) -> Result<LivePage> {
        let url = tree
            .act(Act::Go(A.parse()?, NavigationTarget::Root))?
            .unwrap();
        tree.commit(true, url)?;
        let committed = tree.current().unwrap().clone();
        let mut history = History::default();
        history.bind(snapshot(&[5], 0), &committed);
        Ok(LivePage {
            history,
            document,
            committed,
            site: None,
            playing: false,
            hand: false,
            idle: Default::default(),
            text: Default::default(),
        })
    }

    fn arrive(
        tree: &mut Tree,
        page: &mut LivePage,
        document: u32,
        target: Option<Target>,
        url: &str,
        change: HistorySnapshot,
    ) -> Result<VisitId> {
        tree.arrive(Some(page), document, target, url.parse()?, &change)?;
        page.document = document;
        page.committed = tree.current().unwrap().clone();
        page.history.bind(change, &page.committed);
        Ok(page.committed.visit)
    }

    #[test]
    fn back_prefers_the_native_visit_and_forward_restores_the_exact_entry() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut page = start(&mut tree, 1)?;
        let a = page.committed.visit;
        let b = arrive(&mut tree, &mut page, 2, None, B, snapshot(&[5, 6], 1))?;
        let again = arrive(&mut tree, &mut page, 3, None, A, snapshot(&[5, 6, 7], 2))?;
        assert_eq!(again, a);
        let (_, back) = tree
            .request(Act::Back, std::slice::from_ref(&page))?
            .unwrap();
        assert_eq!(
            back,
            Target::Traverse {
                document: 3,
                entry: EntryId(6),
                step: Step::Back {
                    left: Sound::Silent
                },
                post: false
            }
        );
        assert_eq!(
            arrive(
                &mut tree,
                &mut page,
                4,
                Some(back),
                B,
                snapshot(&[5, 6, 7], 1)
            )?,
            b
        );
        let (_, forward) = tree
            .request(Act::Forward, std::slice::from_ref(&page))?
            .unwrap();
        assert_eq!(
            forward,
            Target::Traverse {
                document: 4,
                entry: EntryId(7),
                step: Step::Advance,
                post: false
            }
        );
        assert_eq!(
            arrive(
                &mut tree,
                &mut page,
                5,
                Some(forward),
                C,
                snapshot(&[5, 6, 7], 2)
            )?,
            a
        );
        assert_eq!(tree.location().unwrap().as_str(), C);
        assert_eq!(tree.browser.visit(a)?.url.as_str(), A);
        assert_eq!(tree.browser.arrivals(&tree.forest()?, 0)?.len(), 5);
        Ok(())
    }

    #[test]
    fn a_visit_pick_uses_the_closest_entry_on_either_side_of_the_cursor() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut page = start(&mut tree, 1)?;
        let first = page.committed.visit;
        arrive(&mut tree, &mut page, 2, None, B, snapshot(&[5, 6], 1))?;
        arrive(&mut tree, &mut page, 3, None, C, snapshot(&[5, 6, 7], 2))?;
        arrive(&mut tree, &mut page, 4, None, A, snapshot(&[5, 6, 7, 8], 3))?;
        arrive(&mut tree, &mut page, 5, None, C, snapshot(&[5, 6, 7, 8], 2))?;
        assert!(matches!(
            tree.request(Act::Select(first), &[page])?.unwrap().1,
            Target::Traverse {
                entry: EntryId(8),
                ..
            }
        ));
        Ok(())
    }

    #[test]
    fn forward_follows_the_most_recent_child_across_browsers() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut page = start(&mut tree, 1)?;
        let root = page.committed.visit;
        arrive(&mut tree, &mut page, 2, None, B, snapshot(&[5, 6], 1))?;
        arrive(&mut tree, &mut page, 3, None, A, snapshot(&[5, 6], 0))?;
        let child = tree
            .act(Act::Go(C.parse()?, NavigationTarget::ChildOf(root)))?
            .unwrap();
        tree.commit(true, child)?;
        let (_, target) = tree
            .request(Act::Back, std::slice::from_ref(&page))?
            .unwrap();
        let Target::Select { step, .. } = target else {
            panic!("expected the resident root")
        };
        tree.select(&page.committed, step, A.parse()?)?;
        let (url, target) = tree.request(Act::Forward, &[page])?.unwrap();
        assert_eq!(url.as_str(), C);
        assert_eq!(target, Target::Load { scroll: 0 });
        Ok(())
    }

    #[test]
    fn script_routes_replace_push_and_trim_without_duplicate_visits() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut page = start(&mut tree, 1)?;
        let first = page.committed.visit;
        tree.page_press();
        assert_eq!(
            arrive(&mut tree, &mut page, 1, None, A, snapshot(&[5], 0))?,
            first
        );
        let route = arrive(&mut tree, &mut page, 1, None, B, snapshot(&[5, 6], 1))?;
        assert_ne!(route, first);
        assert_eq!(
            arrive(&mut tree, &mut page, 1, None, B, snapshot(&[5, 6, 7], 2))?,
            route
        );
        assert_eq!(
            arrive(&mut tree, &mut page, 1, None, C, snapshot(&[5, 6, 7], 2))?,
            route
        );
        assert_eq!(tree.browser.visit(route)?.url.as_str(), B);
        assert_eq!(
            arrive(&mut tree, &mut page, 1, None, B, snapshot(&[5, 6, 7], 1))?,
            route
        );
        assert_eq!(
            arrive(&mut tree, &mut page, 1, None, A, snapshot(&[5, 6, 7], 0))?,
            first
        );
        assert_eq!(tree.browser.arrivals(&tree.forest()?, 0)?.len(), 3);
        tree.page_press();
        arrive(&mut tree, &mut page, 1, None, C, snapshot(&[5, 8], 1))?;
        assert_eq!(
            tree.request(Act::Select(route), &[page])?.unwrap().1,
            Target::Load { scroll: 0 }
        );
        Ok(())
    }

    #[test]
    fn a_parked_browser_keeps_its_history_until_released() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut page = start(&mut tree, 1)?;
        let first = page.committed.visit;
        tree.record_scroll(810);
        arrive(&mut tree, &mut page, 2, None, B, snapshot(&[5, 6], 1))?;
        let other = start(&mut tree, 3)?;
        let live = [page, other];
        let (_, target) = tree.request(Act::Select(first), &live)?.unwrap();
        assert_eq!(
            target,
            Target::Traverse {
                document: 2,
                entry: EntryId(5),
                step: Step::Switch,
                post: false
            }
        );
        assert_eq!(tree.missing_document()?, Target::Load { scroll: 810 });
        tree.failed();
        assert!(
            tree.arrive(
                Some(&live[0]),
                4,
                Some(target),
                A.parse()?,
                &snapshot(&[5, 6], 0)
            )
            .is_err()
        );
        assert_eq!(tree.forest()?.current(), Some(live[1].committed.visit));
        assert_eq!(
            tree.request(Act::Select(first), &live[1..])?.unwrap().1,
            Target::Load { scroll: 810 }
        );
        Ok(())
    }

    #[test]
    fn form_submission_on_the_same_address_needs_consent_only_for_a_native_return() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut page = start(&mut tree, 1)?;
        let form = page.committed.visit;
        let mut post = snapshot(&[5, 6], 1);
        post.submission = true;
        post.post = true;
        let result = arrive(&mut tree, &mut page, 2, None, A, post)?;
        assert_ne!(form, result);
        let other = arrive(&mut tree, &mut page, 3, None, C, snapshot(&[5, 6, 7], 2))?;
        let (_, target) = tree
            .request(Act::Back, std::slice::from_ref(&page))?
            .unwrap();
        assert!(matches!(
            target,
            Target::Traverse {
                post: true,
                entry: EntryId(6),
                ..
            }
        ));
        tree.failed();
        let mut returning = snapshot(&[5, 6, 7], 1);
        returning.post = true;
        returning.traversal = true;
        assert!(
            tree.arrive(Some(&page), 4, None, A.parse()?, &returning)
                .is_err()
        );
        assert_eq!(tree.forest()?.current(), Some(other));
        assert_eq!(tree.browser.arrivals(&tree.forest()?, 0)?.len(), 3);
        let (_, accepted) = tree
            .request(Act::FormReturn(EntryId(6)), std::slice::from_ref(&page))?
            .unwrap();
        assert_eq!(accepted, target);
        assert_eq!(
            arrive(&mut tree, &mut page, 5, Some(accepted), A, returning)?,
            result
        );
        assert_eq!(
            tree.request(Act::Reload, std::slice::from_ref(&page))?
                .unwrap()
                .1,
            Target::Reload {
                document: page.document,
                scroll: 0,
                bypass_cache: false,
            }
        );
        Ok(())
    }

    #[test]
    fn a_post_redirected_to_get_keeps_its_visit_without_a_resubmission_question() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut page = start(&mut tree, 1)?;
        let form = page.committed.visit;
        let mut redirect = snapshot(&[5, 6], 1);
        redirect.submission = true;
        let result = arrive(&mut tree, &mut page, 2, None, A, redirect)?;
        assert_ne!(form, result);
        arrive(&mut tree, &mut page, 3, None, C, snapshot(&[5, 6, 7], 2))?;
        assert!(matches!(
            tree.request(Act::Back, &[page])?.unwrap().1,
            Target::Traverse {
                entry: EntryId(6),
                post: false,
                ..
            }
        ));
        Ok(())
    }

    #[test]
    fn only_a_current_explicit_confirmation_can_issue_a_post_traversal() -> Result<()> {
        let target = Target::Traverse {
            document: 15,
            entry: EntryId(6),
            step: Step::Advance,
            post: true,
        };
        let mut load = crate::app::Load::new(72, A.parse()?, target);
        assert!(load.command().is_none());
        assert!(load.confirm(71).is_none());
        assert!(load.command().is_none());
        assert_eq!(load.confirm(72).as_deref(), Some("traverse 72 15 6 1"));
        assert!(load.confirm(72).is_none());
        Ok(())
    }

    #[test]
    fn a_script_cannot_reopen_a_closed_branch_or_switch_trees() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut page = start(&mut tree, 1)?;
        let first = page.committed.visit;
        let child = arrive(&mut tree, &mut page, 2, None, B, snapshot(&[5, 6], 1))?;
        let mut returning = snapshot(&[5, 6], 0);
        returning.traversal = true;
        arrive(&mut tree, &mut page, 3, None, A, returning)?;
        tree.browser.put_away_branches(&[child])?;
        let mut stale = snapshot(&[5, 6], 1);
        stale.traversal = true;
        assert!(
            tree.arrive(Some(&page), 4, None, B.parse()?, &stale)
                .is_err()
        );
        assert_eq!(tree.forest()?.current(), Some(first));
        assert!(page.history.restrict_to_tree(&tree.forest()?, first));
        assert_eq!(page.history.current(), Some(EntryId(5)));
        assert!(!page.history.restrict_to_tree(&tree.forest()?, first));
        let other = start(&mut tree, 5)?;
        page.history.bind(snapshot(&[5, 7], 1), &other.committed);
        page.history.bind(snapshot(&[5, 7], 0), &page.committed);
        let mut cross = snapshot(&[5, 7], 1);
        cross.traversal = true;
        assert!(
            tree.arrive(Some(&page), 6, None, A.parse()?, &cross)
                .is_err()
        );
        assert_eq!(tree.browser.arrivals(&tree.forest()?, 0)?.len(), 4);
        Ok(())
    }
}
