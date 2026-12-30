use async_channel::{Receiver, Sender};
use canopy::address::WebOrigin;
use gpui::WindowId;
use std::time::{Duration, Instant};

const ACTIVATION: Duration = Duration::from_secs(5);

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Owner {
    pub generation: u64,
    pub window: WindowId,
    pub document: u32,
    pub origin: WebOrigin,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Job {
    pub owner: Owner,
    pub id: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Surface {
    Screen,
    Window,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Answer {
    Decline,
    Choose,
}

struct Gesture {
    owner: Owner,
    at: Instant,
}

enum Phase<S> {
    Asking {
        focus: Option<Answer>,
    },
    Choosing {
        stop: Sender<()>,
    },
    Sharing {
        surface: Surface,
        _stop: Sender<()>,
        _stream: S,
    },
}

struct Share<S> {
    job: Job,
    limits: String,
    phase: Phase<S>,
}

pub(crate) struct Shares<S> {
    gesture: Option<Gesture>,
    current: Option<Share<S>>,
}

impl<S> Default for Shares<S> {
    fn default() -> Self {
        Self {
            gesture: None,
            current: None,
        }
    }
}

impl<S> Shares<S> {
    pub fn activate(&mut self, owner: Owner) {
        self.gesture = Some(Gesture {
            owner,
            at: Instant::now(),
        });
    }

    pub fn blur(&mut self, window: WindowId) {
        self.gesture
            .take_if(|gesture| gesture.owner.window == window);
    }

    pub fn consume_activation(&mut self, owner: &Owner) -> bool {
        self.gesture
            .take_if(|gesture| &gesture.owner == owner)
            .is_some_and(|gesture| gesture.at.elapsed() < ACTIVATION && self.current.is_none())
    }

    pub fn ask(&mut self, job: Job, limits: String) -> bool {
        if !self.consume_activation(&job.owner) {
            return false;
        }
        self.current = Some(Share {
            job,
            limits,
            phase: Phase::Asking { focus: None },
        });
        true
    }

    pub fn asking(&self) -> Option<(&Job, Option<Answer>)> {
        let share = self.current.as_ref()?;
        match share.phase {
            Phase::Asking { focus } => Some((&share.job, focus)),
            _ => None,
        }
    }

    pub fn focus(&mut self, answer: Answer) {
        if let Some(Share {
            phase: Phase::Asking { focus },
            ..
        }) = &mut self.current
        {
            *focus = Some(answer);
        }
    }

    pub fn choose(&mut self, job: &Job) -> Option<(Job, Receiver<()>)> {
        let share = self
            .current
            .as_mut()
            .filter(|share| &share.job == job && matches!(share.phase, Phase::Asking { .. }))?;
        let (stop, stopped) = async_channel::bounded(1);
        share.phase = Phase::Choosing { stop };
        Some((share.job.clone(), stopped))
    }

    pub fn start<E>(
        &mut self,
        job: &Job,
        surface: Surface,
        open: impl FnOnce(&str) -> Result<S, E>,
    ) -> Option<Result<(), E>> {
        let share = self.current.as_mut().filter(|share| &share.job == job)?;
        let Phase::Choosing { stop } = &share.phase else {
            return None;
        };
        let stop = stop.clone();
        Some(open(&share.limits).map(|stream| {
            share.phase = Phase::Sharing {
                surface,
                _stop: stop,
                _stream: stream,
            };
        }))
    }

    pub fn pending(&self) -> Option<&Job> {
        self.current
            .as_ref()
            .filter(|share| !matches!(share.phase, Phase::Sharing { .. }))
            .map(|share| &share.job)
    }

    pub fn choosing(&self) -> Option<&Job> {
        self.current
            .as_ref()
            .filter(|share| matches!(share.phase, Phase::Choosing { .. }))
            .map(|share| &share.job)
    }

    pub fn sharing(&self) -> Option<(&Job, Surface)> {
        let share = self.current.as_ref()?;
        match share.phase {
            Phase::Sharing { surface, .. } => Some((&share.job, surface)),
            _ => None,
        }
    }

    pub fn end(&mut self, matches: impl FnOnce(&Job) -> bool) -> Option<Job> {
        self.current
            .take_if(|share| matches(&share.job))
            .map(|share| share.job)
    }

    pub fn clear(&mut self) {
        self.gesture = None;
        self.current = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};

    struct Stream(Rc<Cell<u32>>);

    impl Drop for Stream {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    fn job(document: u32, id: u32) -> Job {
        Job {
            owner: Owner {
                generation: 1,
                window: window(1),
                document,
                origin: WebOrigin::parse("https://meet.example").unwrap(),
            },
            id,
        }
    }

    fn window(id: u64) -> WindowId {
        WindowId::from(id)
    }

    fn ask(shares: &mut Shares<Stream>, job: &Job) -> bool {
        shares.activate(job.owner.clone());
        shares.ask(job.clone(), "{}".into())
    }

    fn open(shares: &mut Shares<Stream>, job: &Job, closed: &Rc<Cell<u32>>) -> bool {
        let stream = Stream(closed.clone());
        let result = shares.start(job, Surface::Window, |_| Ok::<_, ()>(stream));
        matches!(result, Some(Ok(())))
    }

    #[test]
    fn each_request_needs_its_own_recent_gesture_in_the_same_page_and_window() {
        let mut shares = Shares::<Stream>::default();
        let first = job(5, 1);
        assert!(!shares.ask(first.clone(), String::new()));
        for (generation, document, id) in [(2, 5, 1), (1, 6, 1), (1, 5, 2)] {
            shares.clear();
            shares.activate(Owner {
                generation,
                document,
                window: window(id),
                ..first.owner.clone()
            });
            assert!(!shares.ask(first.clone(), String::new()));
        }
        shares.activate(first.owner.clone());
        shares.blur(window(2));
        shares.blur(window(1));
        assert!(!shares.ask(first.clone(), String::new()));
        shares.activate(first.owner.clone());
        shares.gesture.as_mut().unwrap().at = Instant::now() - ACTIVATION;
        assert!(!shares.ask(first.clone(), String::new()));
        assert!(ask(&mut shares, &first));
        shares.end(|_| true);
        assert!(!shares.ask(job(5, 2), String::new()));
    }

    #[test]
    fn consent_cannot_move_to_another_window_or_site() {
        let mut shares = Shares::<Stream>::default();
        let first = job(5, 1);
        for owner in [
            Owner {
                window: window(2),
                ..first.owner.clone()
            },
            Owner {
                origin: WebOrigin::parse("https://other.example").unwrap(),
                ..first.owner.clone()
            },
        ] {
            shares.clear();
            shares.activate(owner.clone());
            assert!(!shares.ask(first.clone(), "{}".into()));
            assert!(ask(&mut shares, &first));
            assert!(
                shares
                    .choose(&Job {
                        owner,
                        id: first.id
                    })
                    .is_none()
            );
        }
    }

    #[test]
    fn a_second_request_cannot_replace_or_join_the_current_one() {
        let closed = Rc::new(Cell::new(0));
        let mut shares = Shares::default();
        let first = job(5, 1);
        let other = job(6, 2);
        assert!(ask(&mut shares, &first));
        assert!(!ask(&mut shares, &other));
        assert!(shares.choose(&other).is_none());
        let (chosen, stopped) = shares.choose(&first).unwrap();
        assert_eq!(chosen, first);
        assert!(shares.choose(&first).is_none());
        assert!(!ask(&mut shares, &other));
        assert!(!stopped.is_closed());
        assert!(!open(&mut shares, &other, &closed));
        assert!(open(&mut shares, &first, &closed));
        assert!(!open(&mut shares, &first, &closed));
        assert!(!ask(&mut shares, &other));
        assert_eq!(shares.sharing(), Some((&first, Surface::Window)));
        assert_eq!(closed.get(), 2);
    }

    #[test]
    fn a_late_choice_cannot_start_a_cancelled_or_newer_request() {
        let closed = Rc::new(Cell::new(0));
        let mut shares = Shares::default();
        let first = job(5, 1);
        assert!(ask(&mut shares, &first));
        assert!(!open(&mut shares, &first, &closed));
        let (_, stopped) = shares.choose(&first).unwrap();
        assert_eq!(
            shares.end(|job| job.owner.document == 5),
            Some(first.clone())
        );
        assert!(stopped.is_closed());
        assert!(!open(&mut shares, &first, &closed));
        let retry = job(5, 2);
        assert!(ask(&mut shares, &retry));
        let (_, stopped) = shares.choose(&retry).unwrap();
        for stale in [
            first,
            Job {
                owner: Owner {
                    window: window(2),
                    ..retry.owner.clone()
                },
                ..retry.clone()
            },
            Job {
                owner: Owner {
                    generation: 2,
                    ..retry.owner.clone()
                },
                ..retry.clone()
            },
            Job {
                owner: Owner {
                    origin: WebOrigin::parse("https://other.example").unwrap(),
                    ..retry.owner.clone()
                },
                ..retry.clone()
            },
        ] {
            assert!(!open(&mut shares, &stale, &closed));
            assert_eq!(shares.end(|job| *job == stale), None);
        }
        assert!(!stopped.is_closed());
        closed.set(0);
        assert!(open(&mut shares, &retry, &closed));
        assert_eq!(closed.get(), 0);
    }

    #[test]
    fn ending_a_share_releases_the_portal_and_the_stream_once() {
        let closed = Rc::new(Cell::new(0));
        let mut shares = Shares::default();
        for id in 1..=2 {
            let current = job(5, id);
            closed.set(0);
            assert!(ask(&mut shares, &current));
            assert_eq!(shares.pending(), Some(&current));
            let (_, stopped) = shares.choose(&current).unwrap();
            assert_eq!(shares.pending(), Some(&current));
            assert!(open(&mut shares, &current, &closed));
            assert_eq!(shares.pending(), None);
            assert_eq!(shares.end(|job| job.owner.document == 6), None);
            assert!(!stopped.is_closed());
            if id == 1 {
                assert_eq!(shares.end(|job| job.id == id), Some(current.clone()));
            } else {
                shares.clear();
            }
            assert!(stopped.is_closed());
            assert_eq!(closed.get(), 1);
            assert_eq!(shares.sharing(), None);
            assert_eq!(shares.end(|_| true), None);
        }
    }

    #[test]
    fn a_reader_that_cannot_start_leaves_the_request_to_be_ended() {
        let mut shares = Shares::<Stream>::default();
        let first = job(5, 1);
        assert!(ask(&mut shares, &first));
        let (_, stopped) = shares.choose(&first).unwrap();
        let failed = shares.start(&first, Surface::Screen, |limits| Err(limits.to_owned()));
        assert_eq!(failed, Some(Err("{}".into())));
        assert_eq!(shares.sharing(), None);
        assert!(!stopped.is_closed());
        assert_eq!(shares.end(|_| true), Some(first));
        assert!(stopped.is_closed());
        assert!(ask(&mut shares, &job(5, 2)));
    }

    #[test]
    fn the_panel_starts_without_a_focused_answer() {
        let mut shares = Shares::<Stream>::default();
        shares.focus(Answer::Choose);
        let first = job(5, 1);
        assert!(ask(&mut shares, &first));
        assert_eq!(shares.asking(), Some((&first, None)));
        shares.focus(Answer::Choose);
        assert_eq!(shares.asking(), Some((&first, Some(Answer::Choose))));
        shares.choose(&first).unwrap();
        assert_eq!(shares.asking(), None);
        assert_eq!(shares.choosing(), Some(&first));
        shares.blur(window(1));
        assert_eq!(shares.choosing(), Some(&first));
    }
}
