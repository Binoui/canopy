use std::collections::HashMap;

use crate::{
    browser::{Visit, VisitId, VisitState},
    forest::{ForestProjection, TreeSummary},
};
use serde_json::{json, Value};

use super::view::short_host;

pub(super) struct Rest {
    pub line: RestLine,
    pub icon: VisitId,
    pub other_site: Option<VisitId>,
}

pub(super) enum RestLine {
    Page(String),
    Site(String),
}

pub(crate) fn resting_visit<'a>(
    forest: &'a ForestProjection,
    tree: &TreeSummary,
    reading: Option<VisitId>,
) -> &'a Visit {
    let id = reading
        .filter(|&id| forest.tree_of(id) == Some(tree.id))
        .unwrap_or(tree.last_visit);
    forest.visit(id).unwrap()
}

pub(super) fn rest(forest: &ForestProjection, tree: &TreeSummary) -> Rest {
    let visit = resting_visit(forest, tree, forest.current());
    let id = visit.id;
    let root = forest.visit(tree.id.root()).unwrap();
    let host = short_host(&visit.url);
    let icon = site_icon(forest, root, visit);
    let line = match distinct_page(visit, tree) {
        Some(name) if id != root.id => RestLine::Page(name),
        _ => RestLine::Site(host.to_owned()),
    };
    Rest {
        line,
        icon: icon.id,
        other_site: (host != short_host(&icon.url)).then_some(id),
    }
}

fn site_icon<'a>(forest: &'a ForestProjection, root: &'a Visit, rest: &'a Visit) -> &'a Visit {
    let rest_host = short_host(&rest.url);
    let recency = |page: &Visit| (page.opened_at.unwrap_or(page.created_at), page.created_at);
    let mut sites = HashMap::new();
    let mut stack = vec![root.id];
    while let Some(id) = stack.pop() {
        stack.extend(forest.children(id).iter().copied());
        let page = forest.visit(id).unwrap();
        if page.state != VisitState::Opened || crate::naming::search_query(&page.url).is_some() {
            continue;
        }
        let (count, newest) = sites.entry(short_host(&page.url)).or_insert((0, page));
        *count += 1;
        if recency(page) > recency(newest) {
            *newest = page;
        }
    }
    match sites
        .into_iter()
        .max_by_key(|&(host, (count, newest))| (count, host == rest_host, recency(newest), host))
    {
        Some((host, _)) if host == rest_host => rest,
        Some((_, (_, newest))) => newest,
        None => root,
    }
}

fn distinct_page(visit: &Visit, tree: &TreeSummary) -> Option<String> {
    let name = crate::naming::page_name(&visit.title, &visit.url);
    let name = super::graph::distinct_name(&name, &tree.title);
    (!name.is_empty() && name != tree.title).then_some(name)
}

#[derive(Clone, Copy)]
enum Mode {
    Title,
    Icon,
    Hidden,
}

fn fit(count: usize, active: Option<usize>, natural: f64, room: f64) -> (Vec<(Mode, f64)>, bool) {
    if count == 0 {
        return (Vec::new(), false);
    }
    let icons = count - usize::from(active.is_some());
    // The tree being read is never narrower than the trees around it. It takes 200 px
    // first and grows toward its full name only into room no other title needs.
    let natural = natural.clamp(200., 280.);
    let base = 200_f64;
    let overflow = icons > 0
        && (if active.is_some() { base } else { 0. })
            + icons as f64 * 34.
            + (count - 1) as f64 * 2.
            > room;
    let room = (room - if overflow { 32. } else { 0. }).max(0.);
    let mut active_width = base.min(room);
    let mut result = vec![(Mode::Title, 70.); count];
    if let Some(i) = active {
        result[i].1 = active_width;
    }
    let used = |items: &[(Mode, f64)]| {
        let shown = items
            .iter()
            .filter(|(m, _)| !matches!(m, Mode::Hidden))
            .count();
        items.iter().map(|(_, w)| w).sum::<f64>() + shown.saturating_sub(1) as f64 * 2.
    };
    let mut farthest: Vec<_> = (0..count).filter(|i| Some(*i) != active).collect();
    farthest.sort_by_key(|i| std::cmp::Reverse((i.abs_diff(active.unwrap_or(0)), *i)));
    for &i in &farthest {
        if used(&result) <= room {
            break;
        }
        result[i] = (Mode::Icon, 34.);
    }
    for &i in &farthest {
        if used(&result) <= room {
            break;
        }
        result[i] = (Mode::Hidden, 0.);
    }
    if let Some(i) = active {
        active_width += (natural - active_width).min(room - used(&result)).max(0.);
        result[i].1 = active_width;
    }
    let titles = result
        .iter()
        .enumerate()
        .filter(|(i, (m, _))| Some(*i) != active && matches!(m, Mode::Title))
        .count();
    if titles > 0 {
        let extra =
            ((room - used(&result)) / titles as f64).clamp(0., active_width.max(base) - 70.);
        for (i, (mode, width)) in result.iter_mut().enumerate() {
            if Some(i) != active && matches!(mode, Mode::Title) {
                *width += extra;
            }
        }
    }
    (result, overflow)
}

/// Pinned trees lead the row. They keep their names while every tab has room for a full
/// one and fold to their icons first when room runs short; the tree being read keeps its
/// name either way.
fn fit_pinned(
    count: usize,
    pins: usize,
    active: Option<usize>,
    natural: f64,
    room: f64,
) -> (Vec<(Mode, f64)>, bool) {
    if pins == 0 {
        return fit(count, active, natural, room);
    }
    let named = fit(count, active, natural, room);
    if !named.1
        && named
            .0
            .iter()
            .all(|&(mode, width)| matches!(mode, Mode::Title) && width >= 160.)
    {
        return named;
    }
    let icons = (0..pins).filter(|&i| Some(i) != active).count();
    let reserve = icons as f64 * 36.;
    let rest: Vec<usize> = (0..count)
        .filter(|&i| i >= pins || Some(i) == active)
        .collect();
    let need_current = if active.is_some() { 34. } else { 0. };
    // The overflow button needs room only when unpinned trees may not all fit.
    let need_overflow = if rest.len() > usize::from(active.is_some()) {
        32.
    } else {
        -2.
    };
    if room >= reserve + need_current + need_overflow {
        let (fitted, overflow) = fit(
            rest.len(),
            active.and_then(|a| rest.iter().position(|&i| i == a)),
            natural,
            (room - reserve).max(0.),
        );
        let mut items = vec![(Mode::Icon, 34.); count];
        for (&i, item) in rest.iter().zip(fitted) {
            items[i] = item;
        }
        return (items, overflow);
    }
    let mut items = vec![(Mode::Hidden, 0.); count];
    let capacity = (((room - 32.).max(0.) + 2.) / 36.).floor() as usize;
    let mut selected = active.into_iter().chain(0..count).collect::<Vec<_>>();
    selected.dedup();
    let mut shown = 0;
    for i in selected {
        if !matches!(items[i].0, Mode::Hidden) {
            continue;
        }
        if shown >= capacity.max(usize::from(active.is_some())) {
            break;
        }
        items[i] = (Mode::Icon, 34.);
        shown += 1;
    }
    (items, true)
}

pub(super) fn layout(forest: &ForestProjection, room: f64, start: bool) -> Value {
    let current = forest
        .current()
        .filter(|_| !start)
        .and_then(|id| forest.tree_of(id));
    let active = forest.tabs().iter().position(|t| Some(t.id) == current);
    let (items, overflow) = fit_pinned(
        forest.tabs().len(),
        forest.tabs().partition_point(|t| t.place.pinned()),
        active,
        active
            .map(|i| {
                let tree = &forest.tabs()[i];
                // Size from the page name as before, even when the tab now shows a host.
                let sub = forest
                    .current()
                    .and_then(|id| forest.visit(id))
                    .and_then(|visit| distinct_page(visit, tree))
                    .map_or(0., |s| super::view::text_width(&s, 11., 0.53));
                let title = super::view::text_width(&tree.title, 12.5, 0.56).max(sub) + 64.;
                // The pin mark after a pinned tree's name.
                title + if tree.place.pinned() { 17. } else { 0. }
            })
            .unwrap_or(110.),
        room,
    );
    json!({
        "overflow": overflow,
        "items": forest.tabs().iter().zip(items).map(|(tree, (mode, width))| {
            json!({"id": tree.id.root().to_string(), "mode": match mode { Mode::Title => "title", Mode::Icon => "icon", Mode::Hidden => "hidden" }, "width": width, "short": width < 160.})
        }).collect::<Vec<_>>()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Snapshot, Spot, TreeId, TreeState};

    #[test]
    fn resting_tab_names_the_page_or_site() {
        let ids: Vec<VisitId> = (0..4)
            .map(|_| ulid::Ulid::new().to_string().parse().unwrap())
            .collect();
        let visits: Vec<_> = [
            ("https://www.example.org/", "Guide home"),
            ("https://example.org/setup", "Guide · Setup"),
            ("https://example.net/tuning", "Guide · Tuning"),
            ("https://example.net/", "Guide"),
        ]
        .into_iter()
        .zip(&ids)
        .map(|((url, title), &id)| Visit {
            id,
            parent: (id != ids[0]).then_some(ids[0]),
            url: url::Url::parse(url).unwrap(),
            title: title.into(),
            created_at: 0,
            opened_at: Some(0),
            state: VisitState::Opened,
            dismissed_at: None,
            branch_settled_at: None,
            later_at: None,
            source: None,
        })
        .collect();
        let root = TreeId(ids[0]);
        for (index, expected_line, is_page) in [
            (0, "example.org", false),
            (1, "Setup", true),
            (2, "Tuning", true),
            (3, "example.net", false),
        ] {
            let last_visit = ids[index];
            let forest = ForestProjection::from_snapshot(
                Snapshot {
                    visits: visits.clone(),
                    current: None,
                },
                vec![TreeState {
                    root,
                    last_visit,
                    name: Some("Guide".into()),
                    spot: Spot::Tab {
                        pinned: false,
                        position: 0,
                    },
                    last_event_at: None,
                }],
            )
            .unwrap();
            let rest = rest(&forest, &forest.tabs()[0]);
            let (line, page) = match rest.line {
                RestLine::Page(line) => (line, true),
                RestLine::Site(line) => (line, false),
            };
            assert_eq!((line.as_str(), page), (expected_line, is_page));
            assert_eq!(rest.other_site, None);
        }
    }

    #[test]
    fn pinned_icons_stay_first_and_current_survives_pin_overflow() {
        for room in [1000., 600., 300., 150., 60.] {
            let (tabs, overflow) = fit_pinned(20, 4, Some(10), 200., room);
            assert!(!matches!(tabs[10].0, Mode::Hidden));
            if room >= 4. * 36. + 34. + 32. {
                for t in &tabs[..4] {
                    assert!(matches!(t.0, Mode::Icon));
                    assert_eq!(t.1, 34.);
                }
            }
            if room < 20. * 36. {
                assert!(overflow);
            }
        }
        // The pinned tree being read keeps its name while the other pins fold.
        let (tabs, _) = fit_pinned(8, 4, Some(2), 200., 800.);
        assert!(matches!(tabs[2].0, Mode::Title));
        for i in [0, 1, 3] {
            assert!(matches!(tabs[i].0, Mode::Icon));
        }
    }

    #[test]
    fn pins_keep_their_names_while_there_is_room() {
        // Two trees, one pinned, in a wide window: both named.
        let (tabs, overflow) = fit_pinned(2, 1, Some(1), 240., 1200.);
        assert!(!overflow);
        assert!(tabs
            .iter()
            .all(|t| matches!(t.0, Mode::Title) && t.1 >= 160.));
        // Short of room, the pin folds to its icon before any other tree loses its name.
        let (tabs, _) = fit_pinned(6, 1, Some(5), 240., 900.);
        assert!(matches!(tabs[0].0, Mode::Icon));
        assert!(tabs[1..].iter().all(|t| matches!(t.0, Mode::Title)));
        // Only pins, no room for names: icons.
        let (tabs, overflow) = fit_pinned(3, 3, None, 200., 300.);
        assert!(!overflow);
        assert!(tabs.iter().all(|t| matches!(t.0, Mode::Icon)));
        let (tabs, overflow) = fit_pinned(3, 3, None, 200., 106.);
        assert!(!overflow);
        assert!(tabs.iter().all(|t| matches!(t.0, Mode::Icon)));
    }
    #[test]
    fn active_title_gets_room_before_other_trees() {
        for room in [900., 600., 300., 240., 120., 40.] {
            let (tabs, overflow) = fit(16, Some(8), 185., room);
            // 185 px of name still gets the 200 px floor.
            assert_eq!(
                tabs[8].1,
                200_f64.min((room - if overflow { 32. } else { 0. }).max(0.))
            );
            let shown: Vec<_> = tabs
                .iter()
                .filter(|(m, _)| !matches!(m, Mode::Hidden))
                .collect();
            assert!(
                shown.iter().map(|(_, w)| w).sum::<f64>()
                    + (shown.len() - 1) as f64 * 2.
                    + if overflow { 32. } else { 0. }
                    <= room + 0.01
            );
        }
    }

    #[test]
    fn active_tab_is_never_narrower_than_the_others() {
        for natural in [80., 150., 240., 400.] {
            let (tabs, _) = fit(3, Some(1), natural, 1400.);
            assert!(tabs[1].1 >= 200. && tabs[1].1 <= 280.);
            assert!(tabs.iter().all(|(_, w)| *w <= tabs[1].1));
        }
    }

    #[test]
    fn titles_use_spare_room_and_collapse_from_the_far_end() {
        let (tabs, overflow) = fit(4, Some(0), 200., 560.);
        assert!(!overflow);
        assert!(tabs.iter().all(|(m, _)| matches!(m, Mode::Title)));
        assert_eq!(tabs[0].1, 200.);
        let (tabs, overflow) = fit(4, Some(0), 200., 400.);
        assert!(!overflow);
        assert!(matches!(tabs[1].0, Mode::Title));
        assert!(matches!(tabs[2].0, Mode::Title));
        assert!(matches!(tabs[3].0, Mode::Icon));
    }
}
