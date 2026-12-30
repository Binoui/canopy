use super::screen_share::Owner;
use crate::app::Shell;
use anyhow::{Result, ensure};
use async_channel::{Receiver, Sender, bounded};
use canopy_desktop::page::PasskeyOperation;
use futures_lite::{AsyncReadExt, AsyncWriteExt, future};
use gpui::{App, Context};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use url::Url;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Job {
    pub owner: Owner,
    pub id: u32,
    pub operation: PasskeyOperation,
    pub rp: String,
}

pub(crate) enum Phase {
    Checking,
    Asking {
        approve: Sender<()>,
        focus: Option<bool>,
    },
    Verifying,
}

pub(crate) struct Request {
    pub job: Job,
    pub phase: Phase,
    _stop: Sender<()>,
}

fn relying_party(origin: &str, requested: Option<&Value>) -> Option<String> {
    let url = Url::parse(origin).ok()?;
    let host = url.domain()?;
    let rp = match requested {
        Some(value) => value.as_str()?,
        None => host,
    };
    if matches!(url.scheme(), "http" | "https") && host == "localhost" && rp == host {
        return Some(host.to_owned());
    }
    if url.scheme() != "https"
        || !host
            .strip_suffix(rp)
            .is_some_and(|part| part.is_empty() || part.ends_with('.'))
        || rp.ends_with('.')
        || psl::domain_str(rp).is_none()
        || !rp.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return None;
    }
    Some(rp.to_owned())
}

async fn ceremony(
    input: String,
    stopped: Receiver<()>,
    ready: impl FnOnce(Sender<()>),
) -> Result<String> {
    let mut child = async_process::Command::new("/usr/bin/python3")
        .args(["-I", "-B", "-c", include_str!("passkeys.py")])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut writer = child.stdin.take().unwrap();
    let mut reader = child.stdout.take().unwrap();
    let exchange = async move {
        let mut line = [0; 6];
        let start = async {
            writer.write_all(input.as_bytes()).await?;
            reader.read_exact(&mut line).await
        };
        future::or(start, async {
            async_io::Timer::after(Duration::from_secs(5)).await;
            Err(std::io::ErrorKind::TimedOut.into())
        })
        .await?;
        ensure!(&line == b"ready\n");
        let (approve, answer) = bounded(1);
        ready(approve);
        future::or(
            async { answer.recv().await.map_err(anyhow::Error::from) },
            async {
                reader.read_exact(&mut [0]).await?;
                anyhow::bail!("Unexpected provider output")
            },
        )
        .await?;
        writer.write_all(b"ok\n").await?;
        let mut result = String::new();
        reader.take(65537).read_to_string(&mut result).await?;
        ensure!(result.len() <= 65536 && !result.is_empty());
        let value: Value = serde_json::from_str(&result)?;
        ensure!(value["type"] == "public-key" && value["response"].is_object());
        Ok(value.to_string())
    };
    let stopped = async {
        let _ = stopped.recv().await;
        anyhow::bail!("Passkey cancelled")
    };
    let result = future::or(stopped, exchange).await;
    // Closing stdin lets Fido2Client cancel the CTAP request before the kill deadline.
    let status = future::or(child.status(), async {
        async_io::Timer::after(Duration::from_secs(3)).await;
        Err(std::io::ErrorKind::TimedOut.into())
    })
    .await?;
    ensure!(status.success());
    result
}

impl Shell {
    fn eligible_passkey(&self, job: &Job, cx: &App) -> bool {
        self.site_prompt_window(&job.owner)
            .is_some_and(|window| Some(window) == cx.active_window())
            && self.menu.is_none()
            && self.login_panel.is_none()
            && self.widget.is_none()
            && self.shares.pending().is_none()
    }

    fn reply_passkey(&mut self, document: u32, id: u32, reply: &str) {
        self.page
            .send(format!("passkey-reply {document} {id} {reply}"));
    }

    pub(in crate::app) fn request_passkey(
        &mut self,
        document: u32,
        id: u32,
        origin: &str,
        operation: PasskeyOperation,
        options: &str,
        cx: &mut Context<Self>,
    ) {
        let (Some(window), Some(site), Ok(options)) = (
            cx.active_window(),
            self.desktop_origin(document, origin),
            serde_json::from_str::<Value>(options),
        ) else {
            return self.reply_passkey(document, id, "cancel");
        };
        let owner = Owner {
            generation: self.page.generation,
            document,
            window: window.window_id(),
            origin: site,
        };
        if self.passkey.is_some() || !self.shares.consume_activation(&owner) {
            return self.reply_passkey(document, id, "cancel");
        }
        let requested = match operation {
            PasskeyOperation::Create => options["rp"].get("id"),
            PasskeyOperation::Get => options.get("rpId"),
        };
        let Some(rp) = relying_party(origin, requested) else {
            return self.reply_passkey(document, id, "security");
        };
        let payload =
            json!({"operation": operation, "origin": origin, "rp": rp, "options": options});
        let input = format!("{payload}\n");
        let job = Job {
            owner,
            id,
            operation,
            rp,
        };
        if !self.eligible_passkey(&job, cx) || input.len() > 131072 {
            return self.reply_passkey(document, id, "cancel");
        }
        self.exit_fullscreen(true, cx);
        let (stop, stopped) = bounded(1);
        self.passkey = Some(Request {
            job: job.clone(),
            phase: Phase::Checking,
            _stop: stop,
        });
        cx.spawn(async move |this, cx| {
            let result = ceremony(input, stopped, |approve| {
                let _ = this.update(cx, |shell, cx| {
                    if shell.eligible_passkey(&job, cx)
                        && let Some(request) = shell.passkey.as_mut().filter(|r| r.job == job)
                    {
                        request.phase = Phase::Asking { approve, focus: None };
                        cx.notify();
                    }
                });
            })
            .await;
            let _ = this.update(cx, |shell, cx| {
                let Some(request) = shell.passkey.take_if(|r| r.job == job) else {
                    return;
                };
                if job.owner.generation != shell.page.generation {
                    return;
                }
                let mut reply = "cancel";
                if shell.eligible_passkey(&job, cx) {
                    match (&request.phase, &result) {
                        (Phase::Verifying, Ok(response)) => reply = response,
                        (Phase::Checking, _) => shell.notice(
                            "Passkeys unavailable. Connect one fingerprint security key or use a password.".into(),
                        ),
                        _ => shell.notice(
                            "Security key failed. Try again or use a password.".into(),
                        ),
                    }
                }
                shell.reply_passkey(document, id, reply);
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::app) fn answer_passkey(
        &mut self,
        job: &Job,
        allow: bool,
        cx: &mut Context<Self>,
    ) {
        if self.passkey.as_ref().is_none_or(|r| &r.job != job) {
            return;
        }
        if allow
            && self.eligible_passkey(job, cx)
            && let Some(request) = &mut self.passkey
            && let Phase::Asking { approve, .. } = &request.phase
            && approve.try_send(()).is_ok()
        {
            request.phase = Phase::Verifying;
        } else {
            self.cancel_passkey();
        }
        cx.notify();
    }

    pub(in crate::app) fn check_passkey(&mut self, cx: &App) {
        if self
            .passkey
            .as_ref()
            .is_some_and(|r| !self.eligible_passkey(&r.job, cx))
        {
            self.cancel_passkey();
        }
    }

    pub(in crate::app) fn cancel_passkey(&mut self) {
        if let Some(request) = self.passkey.take()
            && request.job.owner.generation == self.page.generation
        {
            self.reply_passkey(request.job.owner.document, request.job.id, "cancel");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rp_is_a_registrable_suffix_of_the_committed_host() {
        let origin = "https://login.example.co.uk:8443";
        assert_eq!(
            relying_party(origin, None).as_deref(),
            Some("login.example.co.uk")
        );
        assert_eq!(
            relying_party(origin, Some(&json!("example.co.uk"))).as_deref(),
            Some("example.co.uk")
        );
        for rp in [
            "co.uk",
            "ample.co.uk",
            "",
            "example.co.uk:8443",
            "other.test",
            "login.example.co.uk.",
        ] {
            assert_eq!(relying_party(origin, Some(&json!(rp))), None);
        }
        assert_eq!(
            relying_party("https://user.github.io", Some(&json!("github.io"))),
            None
        );
        assert_eq!(relying_party("http://example.com", None), None);
        assert_eq!(relying_party("https://127.0.0.1", None), None);
        assert_eq!(
            relying_party("http://localhost:9000", None).as_deref(),
            Some("localhost")
        );
    }
}
