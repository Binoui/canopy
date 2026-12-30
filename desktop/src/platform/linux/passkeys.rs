use super::screen_share::Owner;
use crate::app::Shell;
use anyhow::ensure;
use async_channel::{Receiver, Sender, bounded};
use canopy_desktop::page::PasskeyOperation;
use futures_lite::{AsyncReadExt, AsyncWriteExt, future};
use gpui::{App, Context};
use serde_json::{Value, json};
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use url::Url;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Job {
    pub owner: Owner,
    pub id: u32,
    pub operation: PasskeyOperation,
    pub rp: String,
}

pub(crate) enum Phase {
    Asking { input: String, focus: Option<bool> },
    Confirming(String),
    Verifying { _stop: Sender<()> },
}

pub(crate) struct Request {
    pub job: Job,
    pub phase: Phase,
    deadline: Instant,
    _expiry: gpui::Task<()>,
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
        || host.len() > 253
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
    current: impl FnOnce() -> bool,
) -> Result<String, &'static str> {
    const UNAVAILABLE: &str = "Passkey provider unavailable. Use a password.";
    const FAILED: &str = "Security key failed. Try again or use a password.";
    if stopped.is_closed() {
        return Err(FAILED);
    }
    let mut child = async_process::Command::new("/usr/bin/python3")
        .args(["-I", "-B", "-c", include_str!("passkeys.py")])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| UNAVAILABLE)?;
    let mut writer = child.stdin.take().unwrap();
    let mut reader = child.stdout.take().unwrap();
    let exchange = async move {
        let mut line = [0; 6];
        let start = async {
            writer.write_all(input.as_bytes()).await?;
            reader.read_exact(&mut line).await?;
            ensure!(&line == b"ready\n" && current());
            writer.write_all(b"ok\n").await?;
            reader.read_exact(&mut line).await?;
            ensure!(&line == b"touch\n");
            Ok::<_, anyhow::Error>(())
        };
        future::or(start, async {
            async_io::Timer::after(Duration::from_secs(5)).await;
            anyhow::bail!("Passkey startup timed out")
        })
        .await?;
        let mut result = String::new();
        reader.take(65537).read_to_string(&mut result).await?;
        ensure!(result.len() <= 65536 && !result.is_empty());
        let value: Value = serde_json::from_str(&result)?;
        ensure!(value["type"] == "public-key" && value["response"].is_object());
        Ok::<_, anyhow::Error>(value.to_string())
    };
    let stopped = async {
        let _ = stopped.recv().await;
        anyhow::bail!("Passkey cancelled")
    };
    let result = future::or(stopped, exchange).await;
    let status = future::or(child.status(), async {
        async_io::Timer::after(Duration::from_secs(3)).await;
        Err(std::io::ErrorKind::TimedOut.into())
    })
    .await
    .map_err(|_| FAILED)?;
    match status.code() {
        Some(0) => result.map_err(|_| FAILED),
        Some(1) => Err(UNAVAILABLE),
        Some(2) => Err("Unsupported passkey request. Use a password."),
        Some(3) => Err("Passkeys unavailable. Connect one security key or use a password."),
        Some(4) => Err("This key needs built-in verification and passkey storage."),
        _ => Err(FAILED),
    }
}

impl Shell {
    fn eligible_passkey(&self, job: &Job, cx: &App) -> bool {
        self.site_prompt_window(&job.owner)
            .is_some_and(|window| Some(window) == cx.active_window())
            && self.menu.is_none()
            && self.login_panel.is_none()
            && self.widget.is_none()
            && !self.has_suggestions()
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
        self.prints.blur(job.owner.window);
        let deadline = Instant::now() + Duration::from_secs(120);
        let expiry = cx.spawn({
            let job = job.clone();
            async move |this, cx| {
                async_io::Timer::at(deadline).await;
                let _ = this.update(cx, |shell, cx| {
                    if shell.passkey.as_ref().is_some_and(|r| r.job == job) {
                        shell.cancel_passkey();
                        cx.notify();
                    }
                });
            }
        });
        self.passkey = Some(Request {
            job,
            phase: Phase::Asking { input, focus: None },
            deadline,
            _expiry: expiry,
        });
        cx.notify();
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
        if !allow || !self.eligible_passkey(job, cx) {
            self.cancel_passkey();
        } else if let Some(request) = &mut self.passkey
            && let Phase::Asking { input, .. } = &mut request.phase
            && Instant::now() < request.deadline
        {
            request.phase = Phase::Confirming(std::mem::take(input));
            self.reply_passkey(job.owner.document, job.id, "approve");
        }
        cx.notify();
    }

    pub(in crate::app) fn passkey_approved(
        &mut self,
        document: u32,
        id: u32,
        cx: &mut Context<Self>,
    ) {
        self.check_passkey(cx);
        let Some(request) = &mut self.passkey else {
            return;
        };
        let Phase::Confirming(input) = &mut request.phase else {
            return;
        };
        let job = request.job.clone();
        if job.owner.document != document || job.id != id {
            return;
        }
        let input = std::mem::take(input);
        let (stop, stopped) = bounded(1);
        request.phase = Phase::Verifying { _stop: stop };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = ceremony(input, stopped, || {
                this.update(cx, |shell, cx| {
                    shell.check_passkey(cx);
                    shell.passkey.as_ref().is_some_and(|r| r.job == job)
                })
                .unwrap_or(false)
            })
            .await;
            let _ = this.update(cx, |shell, cx| {
                shell.check_passkey(cx);
                if shell.passkey.take_if(|r| r.job == job).is_none() {
                    return;
                }
                match result {
                    Ok(response) => shell.reply_passkey(document, id, &response),
                    Err(message) => {
                        shell.reply_passkey(document, id, "cancel");
                        shell.passkey_notice(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::app) fn check_passkey(&mut self, cx: &App) {
        if self
            .passkey
            .as_ref()
            .is_some_and(|r| Instant::now() >= r.deadline || !self.eligible_passkey(&r.job, cx))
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
