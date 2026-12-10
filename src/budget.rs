//! Which live pages Canopy keeps: never-seen pages first, then least recently shown.
//!
//! The policy is [`next_to_drop`], a pure function tests call without a display. [`measure`] and
//! [`Budget::of_machine`] read `/proc`; nothing here touches GTK or WebKit.
//!
//! What is counted is Canopy's whole process tree: this process, the chrome's and every page's
//! web process, the network processes and the sandbox helpers, PSS plus SwapPss. WebKit does not
//! say which web process serves which view, and it swaps processes on cross-site navigation, so
//! per-page attribution is not available. Swap is counted because a hidden page's memory moves to
//! swap after a minute or two without being freed (`page-cost-report.md`, item 4).

use anyhow::Result;

use crate::browser::{Standing, ViewId};

/// How much memory Canopy may use before it drops live pages, in bytes: one eighth of the
/// machine's memory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Budget(u64);

impl Budget {
    /// One eighth of `MemTotal` from `/proc/meminfo`.
    pub fn of_machine() -> Result<Self> {
        static CONFIGURED: std::sync::OnceLock<std::result::Result<Budget, String>> =
            std::sync::OnceLock::new();
        CONFIGURED
            .get_or_init(|| Self::read_configured().map_err(|e| e.to_string()))
            .clone()
            .map_err(anyhow::Error::msg)
    }

    fn read_configured() -> Result<Self> {
        if let Ok(value) = std::env::var("CANOPY_MEMORY_BUDGET_MB") {
            if let Some(bytes) = value
                .parse::<u64>()
                .ok()
                .and_then(|n| n.checked_mul(1 << 20))
            {
                return Ok(Self(bytes));
            }
            eprintln!("Invalid CANOPY_MEMORY_BUDGET_MB={value:?}; using the default budget");
        }
        let info = std::fs::read_to_string("/proc/meminfo")?;
        let total = info
            .lines()
            .find_map(|line| line.strip_prefix("MemTotal:"))
            .ok_or_else(|| anyhow::anyhow!("Missing MemTotal"))?;
        Ok(Self::of_total(
            total
                .split_whitespace()
                .next()
                .unwrap_or("")
                .parse::<u64>()?
                * 1024,
        ))
    }

    /// One eighth of `total` bytes.
    pub fn of_total(total: u64) -> Self {
        Self(total / 8)
    }

    pub fn bytes(self) -> u64 {
        self.0
    }
}

/// A live page the policy may drop.
///
/// The caller lists hidden seen pages that have committed, and never-seen pages including
/// unfinished loads. The page on screen and the switch candidate are never in the list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Droppable {
    pub page: ViewId,
    /// Last shown on the window clock, or queued on the shared queue clock when never seen.
    /// Higher is more recent; the two clocks are compared only within their own tier.
    pub last_shown: u64,
    pub never_seen: bool,
    /// WebKit reports the page playing audio. Read from the webview at each decision, never
    /// cached, so the exemption ends when the sound does. Never-seen pages ignore this flag.
    pub audible: bool,
    /// Session standing: Archived views drop before Active, and Pinned views drop last.
    pub standing: Standing,
}

const fn standing_rank(standing: Standing) -> u8 {
    match standing {
        Standing::Archived | Standing::Waiting => 0,
        Standing::Active => 1,
        Standing::Pinned => 2,
    }
}

/// The page to drop now, or `None` when `used` fits the budget or every candidate plays audio.
///
/// One page at a time: a dropped page's memory returns only once its web process exits, about a
/// second later, so the caller measures again before dropping another.
pub fn next_to_drop(used: u64, budget: Budget, pages: &[Droppable]) -> Option<ViewId> {
    if used <= budget.bytes() {
        return None;
    }
    pages
        .iter()
        .filter(|page| page.never_seen || !page.audible)
        .min_by_key(|page| {
            (
                !page.never_seen,
                standing_rank(page.standing),
                page.last_shown,
            )
        })
        .map(|page| page.page)
}

/// PSS plus SwapPss of this process and all its descendants, in bytes, from each process's
/// `/proc/<pid>/smaps_rollup`. A process that exits while being read is skipped.
pub fn measure() -> Result<u64> {
    let mut pending = vec![std::process::id()];
    let mut seen = std::collections::HashSet::new();
    let mut used = 0;
    while let Some(pid) = pending.pop() {
        if !seen.insert(pid) {
            continue;
        }
        let read = || -> Result<(u64, Vec<u32>)> {
            let tasks = std::fs::read_dir(format!("/proc/{pid}/task"))?;
            let mut children = Vec::new();
            for task in tasks {
                let task = task?;
                match std::fs::read_to_string(task.path().join("children")) {
                    Ok(text) => {
                        for child in text.split_whitespace() {
                            children.push(child.parse()?);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
            }
            let rollup = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))?;
            let mut total = 0;
            let mut fields = 0;
            for line in rollup.lines() {
                if line.starts_with("Pss:") || line.starts_with("SwapPss:") {
                    total += line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .parse::<u64>()?
                        * 1024;
                    fields += 1;
                }
            }
            anyhow::ensure!(fields == 2, "Incomplete smaps_rollup for {pid}");
            Ok((total, children))
        };
        match read() {
            Ok((bytes, children)) => {
                used += bytes;
                pending.extend(children);
            }
            Err(error)
                if error.downcast_ref::<std::io::Error>().is_some_and(|e| {
                    e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(3)
                }) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(used)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    fn page(last_shown: u64, audible: bool) -> Droppable {
        page_with(last_shown, audible, Standing::Active)
    }

    fn page_with(last_shown: u64, audible: bool, standing: Standing) -> Droppable {
        Droppable {
            page: crate::browser::Navigation::default().view_id(),
            last_shown,
            never_seen: false,
            audible,
            standing,
        }
    }

    #[test]
    fn nothing_is_dropped_within_the_budget() {
        let budget = Budget::of_total(32 * 1024 * MIB);
        assert_eq!(budget.bytes(), 4 * 1024 * MIB);
        let pages = [page(1, false), page(2, false)];
        assert_eq!(next_to_drop(budget.bytes(), budget, &pages), None);
        assert_eq!(next_to_drop(budget.bytes() - 1, budget, &pages), None);
        assert_eq!(next_to_drop(u64::MAX, budget, &[]), None);
        let ties = [page(1, false), page(1, false)];
        assert_eq!(next_to_drop(u64::MAX, budget, &ties), Some(ties[0].page));
    }

    #[test]
    fn over_the_budget_the_least_recently_shown_page_goes_first() {
        let budget = Budget::of_total(8 * 1024 * MIB);
        let pages = [page(7, false), page(3, false), page(5, false)];
        assert_eq!(
            next_to_drop(budget.bytes() + 1, budget, &pages),
            Some(pages[1].page)
        );
    }

    #[test]
    fn never_seen_pages_go_first_even_if_webkit_reports_audio() {
        let mut old = page(4, true);
        old.never_seen = true;
        let mut new = page(5, false);
        new.never_seen = true;
        let seen = page(1, false);
        assert_eq!(
            next_to_drop(u64::MAX, Budget::of_total(8), &[seen, new, old]),
            Some(old.page)
        );
    }

    #[test]
    fn a_page_playing_audio_is_never_dropped() {
        let budget = Budget::of_total(8 * 1024 * MIB);
        let pages = [page(1, true), page(4, false)];
        assert_eq!(
            next_to_drop(budget.bytes() * 2, budget, &pages),
            Some(pages[1].page)
        );
        assert_eq!(next_to_drop(budget.bytes() * 2, budget, &pages[..1]), None);
    }

    #[test]
    fn archived_views_drop_before_active_and_pinned_drops_last() {
        let budget = Budget::of_total(8 * 1024 * MIB);
        let pinned_old = page_with(1, false, Standing::Pinned);
        let active_mid = page_with(5, false, Standing::Active);
        let archived_new = page_with(9, false, Standing::Archived);
        assert_eq!(
            next_to_drop(
                budget.bytes() + 1,
                budget,
                &[pinned_old, active_mid, archived_new]
            ),
            Some(archived_new.page)
        );
        assert_eq!(
            next_to_drop(budget.bytes() + 1, budget, &[pinned_old, active_mid]),
            Some(active_mid.page)
        );
        assert_eq!(
            next_to_drop(budget.bytes() + 1, budget, &[pinned_old]),
            Some(pinned_old.page)
        );
        let pinned_audible = page_with(1, true, Standing::Pinned);
        assert_eq!(
            next_to_drop(budget.bytes() + 1, budget, &[pinned_audible]),
            None
        );
    }
}

/// Time until another memory sample may start. Callers collapse requests into one timer.
pub fn sample_delay(
    last: Option<std::time::Instant>,
    now: std::time::Instant,
) -> Option<std::time::Duration> {
    last.and_then(|last| std::time::Duration::from_secs(2).checked_sub(now.duration_since(last)))
        .filter(|delay| !delay.is_zero())
}

#[cfg(test)]
#[test]
fn samples_start_at_most_once_every_two_seconds() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    assert_eq!(sample_delay(None, now), None);
    assert_eq!(
        sample_delay(Some(now), now + Duration::from_millis(100)),
        Some(Duration::from_millis(1900))
    );
    assert_eq!(sample_delay(Some(now), now + Duration::from_secs(2)), None);
    assert_eq!(sample_delay(Some(now), now + Duration::from_secs(5)), None);
}
