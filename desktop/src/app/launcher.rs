use super::local;
use anyhow::{Result, ensure};
use canopy::{
    browser::{Arrival, Bookmark},
    suggest::{DAY, SuggestionKey},
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    path::Path,
};
use url::Url;

pub(super) const SLOTS: usize = 6;
const FILE: &str = "launcher.json";

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preferences {
    pins: [Option<Url>; SLOTS],
    alphabetical: bool,
    #[serde(skip)]
    preserve_original: bool,
}

fn valid(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
}

impl Preferences {
    pub(super) fn load(dir: &Path) -> Self {
        let mut seen = HashSet::new();
        if let Ok(value) = local::load::<Self>(dir, FILE)
            && value
                .pins
                .iter()
                .flatten()
                .all(|url| valid(url) && seen.insert(url))
        {
            return value;
        }
        Self {
            preserve_original: true,
            ..Self::default()
        }
    }

    pub(super) fn alphabetical(&self) -> bool {
        self.alphabetical
    }

    fn slot(&self, url: &Url) -> Option<usize> {
        self.pins.iter().position(|pin| pin.as_ref() == Some(url))
    }

    pub(super) fn pinned(&self, url: &Url) -> bool {
        self.slot(url).is_some()
    }

    pub(super) fn retain(&mut self, dir: &Path, bookmarks: &[Bookmark]) {
        let mut next = self.clone();
        for pin in &mut next.pins {
            if pin
                .as_ref()
                .is_some_and(|url| !bookmarks.iter().any(|b| b.url == *url))
            {
                *pin = None;
            }
        }
        if next.pins != self.pins
            && let Err(e) = self.save(dir, next)
        {
            eprintln!("Could not remove deleted bookmark shortcuts: {e}");
        }
    }

    pub(super) fn toggle_order(&mut self, dir: &Path) -> Result<()> {
        let mut next = self.clone();
        next.alphabetical = !next.alphabetical;
        self.save(dir, next)
    }

    pub(super) fn place(&mut self, dir: &Path, url: &Url, slot: Option<usize>) -> Result<()> {
        ensure!(valid(url), "Choose a web address without credentials.");
        ensure!(slot.is_none_or(|i| i < SLOTS), "Invalid shortcut position.");
        let mut next = self.clone();
        match (self.slot(url), slot) {
            (Some(from), Some(to)) if from != to => next.pins.swap(from, to),
            (None, Some(to)) => next.pins[to] = Some(url.clone()),
            (Some(from), None) => next.pins[from] = None,
            _ => return Ok(()),
        }
        self.save(dir, next)
    }

    fn save(&mut self, dir: &Path, mut next: Self) -> Result<()> {
        let customized = next.alphabetical || next.pins.iter().any(Option::is_some);
        local::save(
            dir,
            FILE,
            self.preserve_original,
            customized.then_some(&next),
        )?;
        next.preserve_original = false;
        *self = next;
        Ok(())
    }
}

pub(super) struct Layout {
    pub(super) shortcuts: [Option<usize>; SLOTS],
    pub(super) remaining: Vec<usize>,
    pub(super) suggestions: Vec<Recommendation>,
}

#[derive(Clone)]
pub(super) struct Recommendation {
    pub(super) url: Url,
    pub(super) title: String,
    pub(super) reason: String,
}

struct Activity<'a> {
    days: u32,
    latest: &'a Arrival,
}

impl Activity<'_> {
    fn rank(&self) -> (u32, i64) {
        (self.days.count_ones(), self.latest.at.div_euclid(DAY))
    }

    fn recommendation(self) -> Recommendation {
        let week = (self.days & 0b111_1111).count_ones();
        Recommendation {
            url: self.latest.url.clone(),
            title: if self.latest.title.trim().is_empty() {
                canopy::naming::site_key(&self.latest.url).to_owned()
            } else {
                self.latest.title.clone()
            },
            reason: if week >= 2 {
                format!("{week} days in the past week")
            } else {
                format!("{} days in the past month", self.days.count_ones())
            },
        }
    }
}

pub(super) fn layout(
    bookmarks: &[Bookmark],
    arrivals: &[Arrival],
    declined: &HashSet<SuggestionKey>,
    preferences: &Preferences,
    now: i64,
) -> Layout {
    let mut activity = HashMap::new();
    for arrival in arrivals {
        let age = now.div_euclid(DAY) - arrival.at.div_euclid(DAY);
        if arrival.at > now || age >= 30 || !valid(&arrival.url) {
            continue;
        }
        let page = activity.entry(&arrival.url).or_insert(Activity {
            days: 0,
            latest: arrival,
        });
        page.days |= 1 << age;
        if arrival.at >= page.latest.at {
            page.latest = arrival;
        }
    }

    let mut shortcuts = preferences.pins.each_ref().map(|pin| {
        let url = pin.as_ref()?;
        bookmarks.iter().position(|b| &b.url == url)
    });
    let mut auto: Vec<_> = (0..bookmarks.len())
        .filter(|&i| !shortcuts.contains(&Some(i)) && valid(&bookmarks[i].url))
        .collect();
    auto.sort_by_cached_key(|&i| {
        let b = &bookmarks[i];
        Reverse((activity.get(&b.url).map(Activity::rank), b.added_at))
    });
    let mut auto = auto.into_iter();
    for slot in &mut shortcuts {
        if slot.is_none() {
            *slot = auto.next();
        }
    }
    let mut remaining: Vec<_> = (0..bookmarks.len())
        .filter(|i| !shortcuts.contains(&Some(*i)))
        .collect();
    if preferences.alphabetical() {
        remaining.sort_by_cached_key(|&i| bookmarks[i].label().to_lowercase());
    } else {
        remaining.sort_by_key(|&i| Reverse(bookmarks[i].added_at));
    }

    for bookmark in bookmarks {
        activity.remove(&bookmark.url);
    }
    for key in declined {
        if let SuggestionKey::Page(url) = key {
            activity.remove(url);
        }
    }
    let mut candidates: Vec<_> = activity
        .into_values()
        .filter(|page| page.days.count_ones() >= 2)
        .collect();
    candidates.sort_by_key(|page| (Reverse(page.rank()), &page.latest.url));
    let suggestions = candidates
        .into_iter()
        .take(3)
        .map(Activity::recommendation)
        .collect();
    Layout {
        shortcuts,
        remaining,
        suggestions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canopy::browser::{ArrivalKind, BookmarkId, TreeId};
    use std::fs;

    const NOW: i64 = 40 * DAY + 100;

    fn url(name: &str) -> Url {
        format!("https://{name}.test/").parse().unwrap()
    }

    fn bookmarks(names: &[&str]) -> Vec<Bookmark> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| Bookmark {
                id: BookmarkId::from_raw(i as i64),
                url: url(name),
                title: name.to_string(),
                folder: None,
                added_at: Some(i as i64),
            })
            .collect()
    }

    fn arrival(name: &str, days_ago: i64) -> Arrival {
        let tree: TreeId = "00000000000000000000000001".parse().unwrap();
        Arrival {
            visit: tree.root(),
            tree,
            url: url(name),
            title: name.into(),
            from: None,
            parent: None,
            kind: ArrivalKind::Return,
            at: NOW - days_ago * DAY,
        }
    }

    #[test]
    fn pins_swap_replace_and_release_across_restarts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path();
        let saved = bookmarks(&["a", "b", "c"]);
        let mut prefs = Preferences::load(dir);
        prefs.place(dir, &url("a"), Some(5))?;
        prefs.place(dir, &url("b"), Some(2))?;
        prefs.place(dir, &url("a"), Some(2))?;
        let mut prefs = Preferences::load(dir);
        let page = layout(&saved, &[], &HashSet::new(), &prefs, NOW);
        assert_eq!(
            page.shortcuts,
            [Some(2), None, Some(0), None, None, Some(1)]
        );
        assert!(page.remaining.is_empty());
        prefs.place(dir, &url("c"), Some(5))?;
        assert!(!prefs.pinned(&url("b")));
        prefs.place(dir, &url("a"), None)?;
        let mut prefs = Preferences::load(dir);
        assert!(!prefs.pinned(&url("a")));
        assert!(prefs.pinned(&url("c")));
        let page = layout(&saved[..2], &[], &HashSet::new(), &prefs, NOW);
        assert_eq!(page.shortcuts, [Some(1), Some(0), None, None, None, None]);
        prefs.retain(dir, &saved[..2]);
        assert!(!Preferences::load(dir).pinned(&url("c")));
        Ok(())
    }

    #[test]
    fn invalid_files_survive_edits_and_failed_writes_leave_preferences_unchanged() -> Result<()> {
        for data in [
            "[",
            r#"{"pins":["https://me:pass@a.test",null,null,null,null,null],"alphabetical":true}"#,
            r#"{"pins":["https://a.test","https://a.test/",null,null,null,null],"alphabetical":true}"#,
        ] {
            let dir = tempfile::tempdir()?;
            let dir = dir.path();
            let path = dir.join(FILE);
            fs::write(&path, data)?;
            let mut prefs = Preferences::load(dir);
            assert!(!prefs.alphabetical());
            assert!(prefs.place(dir, &url("me:pass@a"), Some(0)).is_err());
            assert!(prefs.place(dir, &url("a"), Some(SLOTS)).is_err());
            assert!(prefs.toggle_order(&path).is_err());
            assert!(!prefs.alphabetical());
            assert_eq!(fs::read_to_string(&path)?, data);
            prefs.toggle_order(dir)?;
            prefs.place(dir, &url("b"), Some(0))?;
            let backups: Vec<_> = fs::read_dir(dir)?
                .map(|entry| entry.unwrap().path())
                .filter(|file| file != &path)
                .collect();
            assert_eq!(backups.len(), 1);
            assert_eq!(fs::read_to_string(&backups[0])?, data);
            assert!(Preferences::load(dir).pinned(&url("b")));
        }
        Ok(())
    }

    #[test]
    fn shortcuts_rank_distinct_days_then_recency_then_newest() -> Result<()> {
        let saved = bookmarks(&["a", "b", "c", "d", "Z", "e", "f", "g", "h"]);
        let events = [
            arrival("c", 0),
            arrival("c", 0),
            arrival("c", 0),
            arrival("b", 3),
            arrival("b", 1),
            arrival("a", 2),
        ];
        let dir = tempfile::tempdir()?;
        let mut prefs = Preferences::default();
        prefs.place(dir.path(), &url("d"), Some(1))?;
        let page = layout(&saved, &events, &HashSet::new(), &prefs, NOW);
        assert_eq!(
            page.shortcuts,
            [Some(1), Some(3), Some(2), Some(0), Some(8), Some(7)]
        );
        assert_eq!(page.remaining, [6, 5, 4]);
        assert!(page.suggestions.is_empty());
        prefs.toggle_order(dir.path())?;
        let prefs = Preferences::load(dir.path());
        assert!(prefs.alphabetical());
        let sorted = layout(&saved, &events, &HashSet::new(), &prefs, NOW);
        assert_eq!(sorted.shortcuts, page.shortcuts);
        assert_eq!(sorted.remaining, [5, 6, 4]);
        Ok(())
    }

    #[test]
    fn recommendations_count_distinct_dates_for_eligible_urls() {
        let mut earlier_today = arrival("once", 0);
        earlier_today.at -= 100;
        let mut events = vec![
            arrival("week", 0),
            arrival("week", 6),
            arrival("week", 6),
            arrival("month", 7),
            arrival("month", 29),
            arrival("old", 0),
            arrival("old", 30),
            arrival("future", 0),
            arrival("future", -1),
            arrival("once", 0),
            earlier_today,
        ];
        events[0].title = "Latest title".into();
        for name in ["saved", "declined", "me:pass@private"] {
            events.extend([arrival(name, 0), arrival(name, 1)]);
        }
        let declined = HashSet::from([SuggestionKey::Page(url("declined"))]);
        let page = layout(
            &bookmarks(&["saved"]),
            &events,
            &declined,
            &Preferences::default(),
            NOW,
        );
        let [week, month] = page.suggestions.as_slice() else {
            panic!("expected two suggestions")
        };
        assert_eq!(week.url, url("week"));
        assert_eq!(week.title, "Latest title");
        assert_eq!(week.reason, "2 days in the past week");
        assert_eq!(month.url, url("month"));
        assert_eq!(month.reason, "2 days in the past month");
    }

    #[test]
    fn suggestions_stop_at_three_with_stable_ties() {
        let mut events = vec![arrival("d", 5)];
        for name in ["c", "b", "a", "d"] {
            events.extend([arrival(name, 0), arrival(name, 1)]);
        }
        let page = layout(&[], &events, &HashSet::new(), &Preferences::default(), NOW);
        let urls: Vec<_> = page.suggestions.into_iter().map(|s| s.url).collect();
        assert_eq!(urls, [url("d"), url("a"), url("b")]);
    }
}
