use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use super::{ClientError, Handles, PullerSession};
use crate::browser::{
    assets::{Action, Completion, Transfer},
    Browser,
};
use crate::sync::{client::AssetRequest, Waker};

enum Command {
    Run {
        session: Arc<PullerSession>,
        generation: u64,
        job: Transfer,
    },
    Retry(Instant),
}

pub(super) struct Images {
    send: mpsc::Sender<Command>,
    results: mpsc::Receiver<(u64, Transfer, Completion)>,
    busy: bool,
    retry: Option<i64>,
}

impl Images {
    pub(super) fn spawn(wake: Waker) -> Self {
        let (send, input) = mpsc::channel();
        let (output, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("canopy-sync-images".into())
            .spawn(move || {
                let mut deadline: Option<Instant> = None;
                loop {
                    let command = if let Some(at) = deadline.take() {
                        match input.recv_timeout(at.saturating_duration_since(Instant::now())) {
                            Ok(command) => command,
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                wake();
                                continue;
                            }
                        }
                    } else if let Ok(command) = input.recv() {
                        command
                    } else {
                        return;
                    };
                    match command {
                        Command::Retry(at) => deadline = Some(at),
                        Command::Run {
                            session,
                            generation,
                            job,
                        } => {
                            let outcome =
                                transfer(&session, &job).unwrap_or_else(Completion::Failed);
                            if output.send((generation, job, outcome)).is_err() {
                                return;
                            }
                            wake();
                        }
                    }
                }
            })
            .expect("spawn canopy-sync-images");
        Self {
            send,
            results,
            busy: false,
            retry: None,
        }
    }
}

impl Handles {
    pub(in crate::sync) fn pump_images(
        &mut self,
        browser: &mut Browser,
        ready: bool,
        cleanup: bool,
    ) -> anyhow::Result<bool> {
        let (session, generation) = {
            let state = self
                .puller_shared
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            (state.session.clone(), state.generation)
        };
        let images = &mut self.images;
        let mut changed = false;
        if let Ok((started, job, outcome)) = images.results.try_recv() {
            images.busy = false;
            if ready && started == generation {
                changed = browser.finish_image_transfer(job, outcome, cleanup)?;
            }
        }
        let Some(session) = session.filter(|_| ready && !images.busy) else {
            return Ok(changed);
        };
        if let Some(job) =
            browser.next_image_transfer(&session.bound_to, session.key_epoch, cleanup)?
        {
            images.retry = None;
            images.busy = images
                .send
                .send(Command::Run {
                    session,
                    generation,
                    job,
                })
                .is_ok();
        } else {
            let retry = browser.image_retry_at()?;
            if retry != images.retry {
                images.retry = retry;
                if let Some(at) = retry {
                    let delay = Duration::from_millis(
                        at.saturating_sub(super::now_ms()).clamp(1, 300000) as u64,
                    );
                    let _ = images.send.send(Command::Retry(Instant::now() + delay));
                }
            }
        }
        Ok(changed)
    }
}

fn transfer(session: &PullerSession, job: &Transfer) -> Result<Completion, &'static str> {
    let (hash, part) = job.identity();
    let asset = session.asset_keys.asset(hash, part);
    let send = |request| {
        session.client.asset(
            session.token.expose(),
            session.key_epoch,
            &asset.id,
            request,
        )
    };
    match &job.action {
        Action::Upload(path) => {
            let bytes = job.read(path).map_err(|_| "Cannot read this image")?;
            let sealed = asset
                .seal(&bytes)
                .map_err(|_| "Cannot encrypt this image")?;
            send(AssetRequest::Put(&sealed)).map_err(|error| match error {
                ClientError::InsufficientStorage(_) => "Image storage is full",
                _ => "Waiting to upload image",
            })?;
            Ok(Completion::Uploaded)
        }
        Action::Download => {
            let body = send(AssetRequest::Get {
                max_bytes: job.limit(),
            })
            .map_err(|error| match error {
                ClientError::Rejected { status: 404, .. } => "Image not uploaded yet",
                _ => "Waiting to download image",
            })?;
            let bytes = asset.open(&body).map_err(|_| "Cannot verify this image")?;
            drop(body);
            job.stage(&bytes).map_err(|_| "Cannot save this image")
        }
        Action::Delete => match send(AssetRequest::Delete) {
            Ok(_) | Err(ClientError::Rejected { status: 404, .. }) => Ok(Completion::Deleted),
            Err(_) => Err("Waiting to remove image"),
        },
    }
}
