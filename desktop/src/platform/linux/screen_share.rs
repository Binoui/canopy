mod portal;
mod state;
mod stream;

use super::parent;
use crate::app::{Mode, Shell};
use canopy_desktop::page::AuthOwner;
use gpui::{AnyWindowHandle, Context, Window};
use portal::{Begin, Choice, End};
use state::Job;
pub(crate) use state::{Answer, Owner, Surface};
use std::{io, os::unix::net::UnixDatagram, process::Command};
use stream::{Format, Stream};

pub(crate) type Shares = state::Shares<Stream>;

const HELPER_FD: libc::c_int = 8;
const DENIED: &str = "NotAllowedError";
const FAILED: &str = "NotReadableError";
const STREAM_ENDED: &str = "Screen sharing stopped because the video stream ended.";

pub(in crate::app) fn attach(command: &mut Command) -> io::Result<UnixDatagram> {
    super::inherit_socket(command, HELPER_FD)
}

impl Shell {
    pub(super) fn site_prompt_window(&self, owner: &Owner) -> Option<AnyWindowHandle> {
        if self.is_private()
            || self.auth.is_some()
            || self.popup.is_some()
            || self.loading.is_some()
            || self.error.is_some()
            || !matches!(self.mode, Mode::Read)
            || self.page.generation != owner.generation
            || self.document != Some(owner.document)
            || self.page_input() != Some(owner.document)
            || self.focused_dialog().is_some()
            || self.find_focused()
            || self.permissions.prompting()
            || self.prints.busy()
            || self
                .desktop_origin(owner.document, owner.origin.as_str())
                .is_none()
        {
            return None;
        }
        self.auth_window(AuthOwner::Document(owner.document))
            .filter(|window| window.window_id() == owner.window)
    }

    pub(in crate::app) fn activate_site_prompt(&mut self, document: u32, window: &Window) {
        let handle = window.window_handle();
        if window.is_window_active()
            && self.shares.pending().is_none()
            && self.passkey.is_none()
            && let Some(origin) = self.tree.location().and_then(Self::trusted_site)
        {
            let owner = Owner {
                generation: self.page.generation,
                document,
                window: handle.window_id(),
                origin,
            };
            if self.site_prompt_window(&owner).is_some() {
                self.shares.activate(owner);
            }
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
        let Some(window) = cx.active_window() else {
            return self.reply_share(document, id, DENIED);
        };
        let accepted = self.passkey.is_none()
            && self.desktop_origin(document, origin).is_some_and(|origin| {
                let owner = Owner {
                    generation: self.page.generation,
                    document,
                    window: window.window_id(),
                    origin,
                };
                self.site_prompt_window(&owner).is_some()
                    && self.shares.ask(Job { owner, id }, limits)
            });
        if !accepted {
            return self.reply_share(document, id, DENIED);
        }
        self.exit_fullscreen(true, cx);
        self.menu = None;
        cx.notify();
    }

    pub(in crate::app) fn share_answer(
        &mut self,
        job: &Job,
        answer: Answer,
        cx: &mut Context<Self>,
    ) {
        if self
            .shares
            .asking()
            .is_none_or(|(current, _)| current != job)
        {
            return;
        }
        let window = self
            .site_prompt_window(&job.owner)
            .filter(|window| answer == Answer::Choose && Some(*window) == cx.active_window());
        let Some(window) = window else {
            return self.cancel_share();
        };
        let Some((job, stopped)) = self.shares.choose(job) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let identifier = parent::identify(window, cx).await;
            if stopped.is_closed() {
                return;
            }
            let focused = window
                .update(cx, |_, win, _| win.is_window_active())
                .unwrap_or(false);
            let current = this
                .update(cx, |shell, _| {
                    shell.shares.choosing() == Some(&job)
                        && shell.site_prompt_window(&job.owner) == Some(window)
                })
                .unwrap_or(false);
            let end = match &identifier {
                _ if !focused || !current => End::Stopped,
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
        if self.shares.choosing() != Some(job) || self.site_prompt_window(&job.owner).is_none() {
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
        let pending = self.shares.pending() == Some(job);
        if self.shares.end(|current| current == job).is_none() {
            return;
        }
        let (error, notice) = match end {
            End::Stopped | End::Cancelled => (DENIED, None),
            End::Refused => (DENIED, Some("Nothing was shared.".into())),
            End::Interrupted if pending => (
                FAILED,
                Some("The desktop closed the screen sharing request.".into()),
            ),
            End::Interrupted => (FAILED, Some(STREAM_ENDED.into())),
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

    pub(in crate::app) fn stop_share(&mut self, job: &Job, cx: &mut Context<Self>) {
        self.end_share(|current| current == job);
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
            self.notice(STREAM_ENDED.into());
        }
    }

    pub(in crate::app) fn check_share(&mut self) {
        if self
            .shares
            .pending()
            .is_some_and(|job| self.site_prompt_window(&job.owner).is_none())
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

    fn sample_frame(peer: &Peer) -> (&'static str, [usize; 4]) {
        let [_, width, height] = [0, 4, 8]
            .map(|at| u32::from_ne_bytes(peer.header[at..at + 4].try_into().unwrap()) as usize);
        let luma = width * height;
        let mut frame = vec![0; luma * 3 / 2];
        peer.buffer.read_exact_at(&mut frame, 0).unwrap();
        let (y, chroma) = frame.split_at(luma);
        let (u, v) = chroma.split_at(luma / 4);
        let row = y.chunks_exact(width).nth(height / 2).unwrap();
        let column = y[width / 2..].iter().step_by(width);
        let black = |&&value: &&u8| value.abs_diff(16) <= 2;
        let padding = [
            row.iter().take_while(black).count(),
            column.clone().take_while(black).count(),
            row.iter().rev().take_while(black).count(),
            column.rev().take_while(black).count(),
        ];
        let middle = width / 2 * (height / 4) + width / 4;
        let colour = if u.iter().any(|&value| value > 200) {
            "blue"
        } else {
            pixel_colour([row[width / 2], u[middle], v[middle]])
        };
        (colour, padding)
    }

    fn pixel_colour(pixel: [u8; 3]) -> &'static str {
        for (name, expected) in [
            ("red", [63, 102, 240]),
            ("green", [173, 42, 26]),
            ("blue", [32, 240, 118]),
        ] {
            if pixel
                .into_iter()
                .zip(expected)
                .all(|(value, target)| value.abs_diff(target) <= 8)
            {
                return name;
            }
        }
        "other"
    }

    #[test]
    fn only_the_expected_i420_colours_match() {
        assert_eq!(pixel_colour([62, 102, 239]), "red");
        assert_eq!(pixel_colour([172, 41, 26]), "green");
        assert_eq!(pixel_colour([32, 240, 118]), "blue");
        for pixel in [
            [0; 3],
            [16, 128, 128],
            [128; 3],
            [0, 41, 26],
            [235, 102, 239],
            [172, 90, 90],
        ] {
            assert_eq!(pixel_colour(pixel), "other", "{pixel:?}");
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
                    let observer = std::thread::spawn(move || {
                        let mut seen = BTreeSet::new();
                        let mut padding = BTreeSet::new();
                        for count in 1.. {
                            if peer.signal(Duration::from_secs(12)) != Some(1) {
                                break;
                            }
                            let (sample, edges) = sample_frame(&peer);
                            seen.insert(sample);
                            padding.insert(edges);
                            if !matches!(sample, "red" | "green") {
                                stop.close();
                                break;
                            }
                            if peer.acknowledge().is_err() {
                                break;
                            }
                            if count == 20 {
                                println!("colours {seen:?}");
                                println!("padding {}", serde_json::to_string(&padding).unwrap());
                            }
                            if count == 36 {
                                println!("still {seen:?}");
                            }
                            if count == limit {
                                stop.close();
                                break;
                            }
                        }
                        seen
                    });
                    open = Some((stream, observer));
                    Begin::Sharing(ended)
                }
                Err(error) => Begin::Failed(error.to_string()),
            }
        };
        let end = futures_lite::future::block_on(portal::share("", stopped, begin));
        println!("end {end:?}");
        if let Some((stream, observer)) = open {
            drop(stream);
            assert_eq!(observer.join().unwrap(), BTreeSet::from(["green", "red"]));
        }
    }
}
