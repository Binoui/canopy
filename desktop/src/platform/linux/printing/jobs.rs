use async_channel::{Receiver, Sender};
use gpui::WindowId;
use std::{
    collections::BTreeMap,
    fs::File,
    time::{Duration, Instant},
};

const ACTIVATION: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Owner {
    pub generation: u64,
    pub window: WindowId,
    pub document: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Job {
    pub owner: Owner,
    pub id: u32,
}

#[derive(PartialEq)]
enum Phase {
    Choosing,
    Rendering { ranged: bool },
    Filtering,
    Submitting,
}

struct Print {
    job: Job,
    phase: Phase,
    file: Sender<File>,
}

#[derive(Default)]
pub(crate) struct Prints {
    gesture: Option<(Owner, Instant)>,
    jobs: BTreeMap<u32, Print>,
}

impl Prints {
    pub(super) fn watching(&mut self) -> bool {
        self.gesture.take_if(|(_, at)| at.elapsed() >= ACTIVATION);
        self.gesture.is_some() || !self.jobs.is_empty()
    }

    pub(super) fn contains(&self, job: Job) -> bool {
        self.jobs.get(&job.id).is_some_and(|print| print.job == job)
    }

    pub(in crate::app) fn busy(&self) -> bool {
        self.jobs
            .values()
            .any(|print| print.phase != Phase::Submitting)
    }

    pub(super) fn activate(&mut self, owner: Owner) -> bool {
        if self.busy() {
            return false;
        }
        self.gesture = Some((owner, Instant::now()));
        true
    }

    pub(super) fn transfer(&mut self, from: Owner, to: Owner) {
        self.gesture = self.gesture.take().and_then(|(owner, at)| {
            (owner == from && from.generation == to.generation && from.window == to.window)
                .then_some((to, at))
        });
    }

    pub(super) fn open(&mut self, job: Job) -> Option<Receiver<File>> {
        let (_, at) = self.gesture.take_if(|(owner, _)| *owner == job.owner)?;
        if at.elapsed() >= ACTIVATION || self.jobs.len() >= 4 || self.jobs.contains_key(&job.id) {
            return None;
        }
        let (file, files) = async_channel::bounded(1);
        self.jobs.insert(
            job.id,
            Print {
                job,
                phase: Phase::Choosing,
                file,
            },
        );
        Some(files)
    }

    pub(super) fn approve(&mut self, job: Job, ranged: bool) -> bool {
        let Some(print) = self
            .jobs
            .get_mut(&job.id)
            .filter(|p| p.job == job && p.phase == Phase::Choosing)
        else {
            return false;
        };
        print.phase = Phase::Rendering { ranged };
        true
    }

    pub(super) fn deliver(&mut self, job: Job, file: anyhow::Result<File>) -> anyhow::Result<()> {
        if let Some(print) = self.jobs.get_mut(&job.id).filter(|p| p.job == job)
            && let Phase::Rendering { ranged } = print.phase
        {
            print.file.try_send(file?)?;
            print.phase = if ranged {
                Phase::Filtering
            } else {
                Phase::Submitting
            };
        }
        Ok(())
    }

    pub(super) fn filtered(&mut self, job: Job) -> bool {
        let Some(print) = self
            .jobs
            .get_mut(&job.id)
            .filter(|p| p.job == job && p.phase == Phase::Filtering)
        else {
            return false;
        };
        print.phase = Phase::Submitting;
        true
    }

    pub(super) fn abort(&mut self, generation: u64, document: u32, id: u32) -> bool {
        if self.jobs.get(&id).is_some_and(|p| {
            p.job.owner.document == document
                && p.job.owner.generation == generation
                && p.phase != Phase::Submitting
        }) {
            self.jobs.remove(&id);
            return true;
        }
        false
    }

    pub(super) fn end(&mut self, job: Job) -> Option<bool> {
        let print = self.jobs.get(&job.id).filter(|p| p.job == job)?;
        let submitted = print.phase == Phase::Submitting;
        self.jobs.remove(&job.id);
        Some(submitted)
    }

    pub(super) fn invalidate(&mut self, mut stale: impl FnMut(Owner) -> bool) -> Vec<Job> {
        self.gesture.take_if(|(owner, _)| stale(*owner));
        let mut removed = Vec::new();
        self.jobs.retain(|_, print| {
            if print.phase != Phase::Submitting && stale(print.job.owner) {
                removed.push(print.job);
                return false;
            }
            true
        });
        removed
    }

    pub(crate) fn blur(&mut self, window: WindowId) {
        self.gesture.take_if(|(owner, _)| owner.window == window);
    }

    pub(crate) fn clear(&mut self) {
        self.gesture = None;
        self.jobs.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(document: u32, id: u32) -> Job {
        Job {
            owner: Owner {
                generation: 1,
                window: WindowId::from(1),
                document,
            },
            id,
        }
    }

    #[test]
    fn only_a_recent_gesture_in_the_same_window_can_open_one_dialog() {
        let mut prints = Prints::default();
        let first = job(5, 1);
        assert!(!prints.watching());
        assert!(prints.open(first).is_none());
        prints.gesture = Some((first.owner, Instant::now() - Duration::from_secs(6)));
        assert!(!prints.watching());
        assert!(prints.open(first).is_none());
        prints.activate(first.owner);
        assert!(prints.watching());
        for owner in [
            Owner {
                document: 2,
                ..first.owner
            },
            Owner {
                window: WindowId::from(2),
                ..first.owner
            },
            Owner {
                generation: 2,
                ..first.owner
            },
        ] {
            assert!(prints.open(Job { owner, ..first }).is_none());
        }
        let files = prints.open(first).unwrap();
        assert!(prints.busy());
        assert!(prints.contains(first));
        assert!(!prints.contains(job(6, first.id)));
        assert!(!prints.activate(first.owner));
        assert!(prints.open(job(5, 2)).is_none());
        assert_eq!(prints.end(first), Some(false));
        assert!(!prints.watching());
        assert!(!prints.busy());
        assert!(files.is_closed());
        assert!(prints.open(job(5, 2)).is_none());
    }

    #[test]
    fn only_the_original_popup_can_inherit_the_click() {
        let mut prints = Prints::default();
        let opener = job(5, 1).owner;
        let receipt = job(7, 2);
        prints.activate(opener);
        prints.transfer(job(6, 1).owner, receipt.owner);
        assert!(prints.open(receipt).is_none());
        prints.activate(opener);
        prints.transfer(opener, receipt.owner);
        assert!(prints.open(receipt).is_some());
        assert!(prints.approve(receipt, false));
        assert!(!prints.approve(receipt, false));
        prints.invalidate(|_| true);
        assert!(!prints.approve(receipt, false));
    }

    #[test]
    fn old_or_duplicate_replies_cannot_end_a_submitted_job() -> anyhow::Result<()> {
        let mut prints = Prints::default();
        for id in 1..=4 {
            let current = job(5, id);
            prints.activate(current.owner);
            let files = prints.open(current).unwrap();
            assert!(!prints.abort(2, 5, id));
            assert!(!prints.abort(1, 6, id));
            assert!(prints.approve(current, false));
            prints.deliver(current, Ok(tempfile::tempfile()?))?;
            files.try_recv()?;
            assert!(!prints.busy());
            assert!(!prints.abort(1, 5, id));
        }
        let next = job(5, 5);
        prints.activate(next.owner);
        assert!(prints.open(next).is_none());
        assert_eq!(prints.end(job(5, 1)), Some(true));
        prints.activate(next.owner);
        assert!(prints.open(next).is_some());
        Ok(())
    }

    #[test]
    fn only_a_live_range_job_can_submit_once_after_filtering() -> anyhow::Result<()> {
        let mut prints = Prints::default();
        for id in [1, 2] {
            let current = job(5, id);
            assert!(prints.activate(current.owner));
            let files = prints.open(current).unwrap();
            assert!(prints.approve(current, true));
            assert!(!prints.filtered(current));
            prints.deliver(current, Ok(tempfile::tempfile()?))?;
            files.try_recv()?;
            assert!(!prints.filtered(job(6, id)));
            if id == 1 {
                assert_eq!(prints.invalidate(|_| true), [current]);
                assert!(files.is_closed());
            } else {
                assert!(prints.filtered(current));
                assert!(prints.invalidate(|_| true).is_empty());
            }
            assert!(!prints.filtered(current));
        }
        Ok(())
    }

    #[test]
    fn cancelling_and_retrying_never_reuses_an_approval_or_a_file() -> anyhow::Result<()> {
        let mut prints = Prints::default();
        let first = job(5, 1);
        prints.activate(first.owner);
        let files = prints.open(first).unwrap();
        assert!(prints.approve(first, false));
        assert_eq!(prints.invalidate(|owner| owner == first.owner), vec![first]);
        assert!(files.is_closed());
        let next = job(6, 2);
        prints.activate(next.owner);
        let retry = prints.open(next).unwrap();
        assert!(!prints.approve(first, false));
        assert!(prints.approve(next, false));
        prints.deliver(first, Err(anyhow::anyhow!("stale file")))?;
        assert!(retry.is_empty());
        prints.deliver(next, Ok(tempfile::tempfile()?))?;
        retry.try_recv()?;
        prints.deliver(next, Ok(tempfile::tempfile()?))?;
        assert!(prints.invalidate(|_| true).is_empty());
        assert!(retry.is_empty() && !retry.is_closed());
        prints.activate(first.owner);
        assert!(prints.open(first).is_some());
        prints.clear();
        assert!(retry.is_closed());
        Ok(())
    }
}
