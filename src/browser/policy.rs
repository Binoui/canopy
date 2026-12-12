//! Navigation rules shared by the desktop and phone.

use std::time::Duration;

use url::Url;

use crate::{
    address::{same_resource, web_url},
    forest::ForestProjection,
};

use super::{Browser, Landing, VisitId};

/// How long after a click or Enter a script route still counts as the person's step. Sites
/// like YouTube fetch the next page's data before they change the address.
pub const ROUTE_AFTER_PRESS: Duration = Duration::from_secs(4);

/// Recognizes a same-origin route to another resource within four seconds of a press.
/// The caller consumes the press on the first history entry, including fragment changes.
pub fn clicked_route(
    since_press: Duration,
    background: bool,
    page_url: &Url,
    entry_uri: &str,
) -> Option<Url> {
    if since_press > ROUTE_AFTER_PRESS || background {
        return None;
    }
    let url = web_url(entry_uri).ok()?;
    (url.origin() == page_url.origin() && !same_resource(&url, page_url)).then_some(url)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartupPage {
    Reload,
    Show(VisitId),
    Blank,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StartupChoice {
    pub page: StartupPage,
    /// The caller emits a change notification after running the settled-tree landing.
    pub notify_changed: bool,
}

impl StartupChoice {
    fn after_landing(landing: Landing) -> Self {
        Self {
            page: match landing {
                Landing::Restore(visit) => StartupPage::Show(visit),
                Landing::Start => StartupPage::Blank,
                Landing::Unchanged => StartupPage::Reload,
            },
            notify_changed: true,
        }
    }
}

/// Choose what to show on startup. A settled-tree landing can clear the stored selection.
pub fn startup_choice(browser: &mut Browser) -> anyhow::Result<StartupChoice> {
    let forest = super::forest_on(&browser.connection)?;
    if let Some(tree) = forest.current().and_then(|id| forest.tree_of(id)) {
        if forest.tree(tree).is_some_and(|tree| !tree.place.is_tab()) {
            return Ok(StartupChoice::after_landing(browser.resume_landing()?));
        }
    }
    let ancestor = settled_ancestor(&forest);
    Ok(StartupChoice {
        page: ancestor.map_or(StartupPage::Reload, StartupPage::Show),
        notify_changed: false,
    })
}

fn settled_ancestor(forest: &ForestProjection) -> Option<VisitId> {
    let current = forest.current().filter(|id| forest.is_settled(*id))?;
    forest
        .path(current)
        .into_iter()
        .rev()
        .find(|id| !forest.is_settled(*id))
}

/// An earlier engine entry whose visit is known.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackEntry {
    pub steps: usize,
    pub visit: VisitId,
    /// Whether this entry's URI differs from the view's current URI.
    pub changes_uri: bool,
}

pub enum BackFrom<'a> {
    Shown {
        visit: VisitId,
        earlier: &'a [BackEntry],
    },
    Pending(VisitId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackTarget {
    Engine(BackEntry),
    Parent(VisitId),
    InPage(BackEntry),
    Boundary,
}

/// A pending visit goes to its parent. For a shown visit, prefer another visit in the
/// open tree, then its parent, then an earlier URI for the same visit.
/// Pass earlier entries nearest first, with offsets in the engine's full history list.
pub fn back_target(forest: &ForestProjection, from: BackFrom<'_>) -> BackTarget {
    let (shown, earlier) = match from {
        BackFrom::Shown { visit, earlier } => (visit, Some(earlier)),
        BackFrom::Pending(visit) => (visit, None),
    };
    let parent = forest
        .visit(shown)
        .and_then(|visit| visit.navigation_parent());
    let Some(earlier) = earlier else {
        return parent.map_or(BackTarget::Boundary, BackTarget::Parent);
    };
    let in_tree = |visit| same_open_tree(forest, shown, visit);
    if let Some(entry) = earlier
        .iter()
        .find(|entry| entry.visit != shown && in_tree(entry.visit))
    {
        return BackTarget::Engine(*entry);
    }
    if let Some(parent) = parent.filter(|&parent| in_tree(parent)) {
        return BackTarget::Parent(parent);
    }
    earlier
        .iter()
        .find(|entry| entry.visit == shown && entry.changes_uri && in_tree(entry.visit))
        .copied()
        .map_or(BackTarget::Boundary, BackTarget::InPage)
}

pub(crate) fn same_open_tree(forest: &ForestProjection, shown: VisitId, other: VisitId) -> bool {
    forest
        .tree_of(shown)
        .and_then(|id| forest.tree(id))
        .is_some_and(|tree| tree.place.is_tab() && forest.tree_of(other) == Some(tree.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Url {
        Url::parse("https://m.youtube.com/").unwrap()
    }

    #[test]
    fn unchanged_landing_still_notifies() {
        assert_eq!(
            StartupChoice::after_landing(Landing::Unchanged),
            StartupChoice {
                page: StartupPage::Reload,
                notify_changed: true,
            }
        );
    }

    #[test]
    fn a_route_soon_after_a_press_is_a_step() {
        let route = clicked_route(
            ROUTE_AFTER_PRESS,
            false,
            &page(),
            "https://m.youtube.com/shorts/MGbjt4EfIQg",
        );
        assert_eq!(route.unwrap().path(), "/shorts/MGbjt4EfIQg");
    }

    #[test]
    fn late_background_fragment_and_foreign_routes_are_not_steps() {
        let late = ROUTE_AFTER_PRESS + Duration::from_millis(1);
        assert!(clicked_route(late, false, &page(), "https://m.youtube.com/a").is_none());
        let soon = Duration::from_millis(10);
        assert!(clicked_route(soon, true, &page(), "https://m.youtube.com/a").is_none());
        assert!(clicked_route(soon, false, &page(), "https://m.youtube.com/#top").is_none());
        assert!(clicked_route(soon, false, &page(), "https://example.org/a").is_none());
        assert!(clicked_route(soon, false, &page(), "about:blank").is_none());
    }
}
