mod portal;
mod state;
mod stream;

use super::parent;
use crate::app::{Mode, Shell};
use canopy::address::WebOrigin;
use canopy_desktop::page::AuthOwner;
use gpui::{AnyWindowHandle, Context, Window};
use portal::{Begin, Choice, End};
pub(crate) use state::{Answer, Surface};
use state::{Job, Owner};
use std::{io, os::unix::net::UnixDatagram, process::Command};
use stream::{Format, Stream};

pub(crate) type Shares = state::Shares<Stream>;

const HELPER_FD: libc::c_int = 8;
const DENIED: &str = "NotAllowedError";
const FAILED: &str = "NotReadableError";

pub(in crate::app) fn attach(command: &mut Command) -> io::Result<UnixDatagram> {
    super::inherit_socket(command, HELPER_FD)
}

impl Shell {
    fn share_window(&self, owner: &Owner) -> Option<AnyWindowHandle> {
        if self.is_private()
            || self.auth.is_some()
            || self.popup.is_some()
            || self.loading.is_some()
            || self.error.is_some()
            || !matches!(self.mode, Mode::Read)
            || self.page.generation != owner.generation
            || self.document != Some(owner.document)
            || self.tree.location().and_then(Self::trusted_site).as_ref() != Some(&owner.origin)
        {
            return None;
        }
        self.auth_window(AuthOwner::Document(owner.document))
    }

    pub(in crate::app) fn activate_share(&mut self, document: u32, window: &Window) {
        let handle = window.window_handle();
        if window.is_window_active()
            && self.auth_window(AuthOwner::Document(document)) == Some(handle)
        {
            self.shares
                .activate(self.page.generation, document, handle.window_id());
        }
    }

    fn reply_share(&mut self, document: u32, id: u32, reply: &str) {
        self.page
            .send(format!("share-reply {document} {id} {reply}"));
    }

    pub(in crate::app) fn share_requested(
        &mut self,
        document: u32,
        origin: &str,
        id: u32,
        limits: String,
        cx: &mut Context<Self>,
    ) {
        let job = WebOrigin::parse(origin)
            .filter(|site| site.as_str() == origin)
            .map(|origin| Job {
                owner: Owner {
                    generation: self.page.generation,
                    document,
                    origin,
                },
                id,
            });
        let accepted = !self.permissions.prompting()
            && job.is_some_and(|job| {
                self.share_window(&job.owner)
                    .is_some_and(|window| self.shares.ask(job, window.window_id(), limits))
            });
        if !accepted {
            return self.reply_share(document, id, DENIED);
        }
        self.exit_fullscreen(true, cx);
        self.menu = None;
        cx.notify();
    }

    pub(in crate::app) fn share_answer(&mut self, id: u32, answer: Answer, cx: &mut Context<Self>) {
        let Some((job, _)) = self.shares.asking().filter(|(job, _)| job.id == id) else {
            return;
        };
        let window = self
            .share_window(&job.owner)
            .filter(|_| answer == Answer::Choose);
        let Some(window) = window else {
            return self.cancel_share();
        };
        let Some((job, stopped)) = self.shares.choose(id) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let identifier = parent::identify(window, cx).await;
            let end = match &identifier {
                Some(parent) => {
                    let begin = |choice| {
                        this.update(cx, |shell, cx| shell.share_started(&job, choice, cx))
                            .unwrap_or(Begin::Stale)
                    };
                    portal::share(&parent.name, stopped, begin).await
                }
                None => End::Unavailable("Could not attach the picker to this window".into()),
            };
            let _ = this.update(cx, |shell, cx| shell.share_finished(&job, end, cx));
        })
        .detach();
    }

    fn share_started(&mut self, job: &Job, choice: Choice, cx: &mut Context<Self>) -> Begin {
        if self.shares.pending() != Some(job) || self.share_window(&job.owner).is_none() {
            return Begin::Stale;
        }
        let Some(run) = self.page.run() else {
            return Begin::Stale;
        };
        let helper = &run.share_socket;
        let mut started = None;
        let opened = self.shares.start(job, choice.source.surface, |limits| {
            let format = Format::fit(limits, choice.source.size)?;
            let mut reader = stream::reader(choice.remote, choice.source.target, format);
            let (stream, ended) = Stream::open(&mut reader, format, helper, job.id)?;
            started = Some((format, ended));
            Ok::<_, io::Error>(stream)
        });
        match (opened, started) {
            (Some(Ok(())), Some((format, ended))) => {
                let details = serde_json::json!({
                    "format": format,
                    "surface": match choice.source.surface {
                        Surface::Screen => "monitor",
                        Surface::Window => "window",
                    },
                });
                self.reply_share(job.owner.document, job.id, &format!("start {details}"));
                cx.notify();
                Begin::Sharing(ended)
            }
            (Some(Err(error)), _) => Begin::Failed(error.to_string()),
            _ => Begin::Stale,
        }
    }

    fn share_finished(&mut self, job: &Job, end: End, cx: &mut Context<Self>) {
        if self.shares.end(|current| current == job).is_none() {
            return;
        }
        let (error, notice) = match end {
            End::Stopped | End::Cancelled => (DENIED, None),
            End::Refused => (DENIED, Some("Nothing was shared.".into())),
            End::SourceClosed => (
                FAILED,
                Some("Screen sharing ended because its source is no longer available.".into()),
            ),
            End::Unavailable(reason) => (FAILED, Some(format!("Could not share. {reason}."))),
        };
        self.reply_share(job.owner.document, job.id, error);
        if let Some(notice) = notice {
            self.notice(notice);
        }
        cx.notify();
    }

    pub(in crate::app) fn cancel_share(&mut self) {
        if let Some(job) = self.shares.pending().cloned() {
            self.end_share(|current| *current == job);
        }
    }

    pub(in crate::app) fn stop_share(&mut self, cx: &mut Context<Self>) {
        self.end_share(|_| true);
        cx.notify();
    }

    pub(in crate::app) fn end_document_share(&mut self, document: u32) {
        self.end_share(|job| job.owner.document == document);
    }

    fn end_share(&mut self, matches: impl FnOnce(&Job) -> bool) {
        if let Some(job) = self.shares.end(matches)
            && job.owner.generation == self.page.generation
        {
            self.reply_share(job.owner.document, job.id, DENIED);
        }
    }

    pub(in crate::app) fn share_ended(&mut self, document: u32, id: u32, failed: bool) {
        let generation = self.page.generation;
        let ended = self.shares.end(|job| {
            job.id == id && job.owner.document == document && job.owner.generation == generation
        });
        if ended.is_some() && failed {
            self.notice("Screen sharing stopped because no picture arrived.".into());
        }
    }

    pub(in crate::app) fn check_share(&mut self) {
        if self
            .shares
            .pending()
            .is_some_and(|job| self.share_window(&job.owner).is_none())
        {
            self.cancel_share();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeSet, os::unix::fs::FileExt, time::Duration};
    use stream::tests::Peer;

    fn colour(peer: &Peer) -> &'static str {
        let [_, width, height] = [0, 4, 8]
            .map(|at| u32::from_ne_bytes(peer.header[at..at + 4].try_into().unwrap()) as u64);
        let sample = |at| {
            let mut pixel = [0];
            peer.buffer.read_exact_at(&mut pixel, at).unwrap();
            pixel[0]
        };
        let luma = width * height;
        let middle = width / 2 * (height / 4) + width / 4;
        match (sample(luma + middle), sample(luma * 5 / 4 + middle)) {
            (0..110, 200..) => "red",
            (0..110, 0..110) => "green",
            (200.., _) => "blue",
            _ => "other",
        }
    }

    #[test]
    #[ignore = "run by desktop/check-screen-share --reader with private services"]
    fn share_through_the_private_portal() {
        let limit = std::env::var("CANOPY_SHARE_FRAMES")
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let (host, helper) = UnixDatagram::pair().unwrap();
        let (stop, stopped) = async_channel::bounded(1);
        let mut open = None;
        if limit == 0 {
            let stop = stop.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(1));
                stop.close();
            });
        }
        let begin = |choice: Choice| {
            let format = Format::fit(r#"{"width":640}"#, choice.source.size).unwrap();
            let mut reader = stream::reader(choice.remote, choice.source.target, format);
            match Stream::open(&mut reader, format, &helper, 1) {
                Ok((stream, ended)) => {
                    let peer = Peer::accept(&host);
                    println!(
                        "format {}x{} {:?}",
                        format.width, format.height, choice.source.surface
                    );
                    let stop = stop.clone();
                    std::thread::spawn(move || {
                        let mut seen = BTreeSet::new();
                        for count in 1.. {
                            if peer.signal(Duration::from_secs(12)) != Some(1) {
                                break;
                            }
                            seen.insert(colour(&peer));
                            peer.acknowledge();
                            if count == 20 {
                                println!("colours {seen:?}");
                            }
                            if count == 36 {
                                println!("still {seen:?}");
                            }
                            if count == limit {
                                stop.close();
                            }
                        }
                    });
                    open = Some(stream);
                    Begin::Sharing(ended)
                }
                Err(error) => Begin::Failed(error.to_string()),
            }
        };
        let end = futures_lite::future::block_on(portal::share("", stopped, begin));
        println!("end {end:?}");
    }
}
