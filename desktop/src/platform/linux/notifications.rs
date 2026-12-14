use async_channel::Receiver;
use canopy::address::WebOrigin;
use futures_lite::{StreamExt, future};
use std::{collections::HashMap, time::Duration};
use zbus::{Proxy, connection::Builder, zvariant::Value};

pub(crate) enum Command {
    Show {
        id: u32,
        title: String,
        body: String,
        tag: String,
    },
    Close(u32),
}

const SERVICE: &str = "org.freedesktop.Notifications";

fn payload(site: &WebOrigin, title: &str, body: &str, markup: bool) -> (String, String) {
    let title = title.trim();
    let mut summary = site.as_str().to_owned();
    if !title.is_empty() {
        summary.push_str(" · ");
        summary.push_str(title);
    }
    if !markup {
        return (summary, body.trim().to_owned());
    }
    let body = body
        .trim()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    (summary, body)
}

async fn connect() -> zbus::Result<Proxy<'static>> {
    let bus = Builder::session()?
        .method_timeout(Duration::from_secs(1))
        .build()
        .await?;
    Proxy::new_owned(bus, SERVICE, "/org/freedesktop/Notifications", SERVICE).await
}

fn reject_pending(rx: &Receiver<Command>, mut reply: impl FnMut(u32, &'static str)) {
    rx.close();
    while let Ok(command) = rx.try_recv() {
        if let Command::Show { id, .. } = command {
            reply(id, "error");
        }
    }
}

pub(crate) async fn serve(
    site: &WebOrigin,
    rx: Receiver<Command>,
    mut reply: impl FnMut(u32, &'static str),
) {
    let connection = async {
        let proxy = connect().await?;
        let capabilities = proxy
            .call::<_, _, Vec<String>>("GetCapabilities", &())
            .await;
        let signals = proxy.receive_all_signals().await?;
        let owners = proxy.receive_owner_changed().await?;
        zbus::Result::Ok((proxy, signals, owners, capabilities))
    }
    .await;
    let Ok((proxy, mut signals, mut owners, capabilities)) = connection else {
        return reject_pending(&rx, reply);
    };
    let supports = |name| {
        capabilities
            .as_ref()
            .is_ok_and(|list| list.iter().any(|entry| entry == name))
    };
    let markup = capabilities.is_err() || supports("body-markup");
    let actions = if supports("actions") {
        vec!["default", "Open"]
    } else {
        Vec::new()
    };
    let mut shown = HashMap::<u32, (u32, String)>::new();
    while !rx.is_closed() {
        let signals_or_command = future::or(async { rx.recv().await.ok() }, async {
            while let Some(signal) = signals.next().await {
                let header = signal.header();
                match header.member().map(|name| name.as_str()) {
                    Some("NotificationClosed") => {
                        if let Ok((native, _)) = signal.body().deserialize::<(u32, u32)>()
                            && let Some((id, _)) = shown.remove(&native)
                        {
                            reply(id, "close");
                        }
                    }
                    Some("ActionInvoked") if !actions.is_empty() => {
                        if let Ok((native, action)) = signal.body().deserialize::<(u32, String)>()
                            && action == "default"
                            && let Some(&(id, _)) = shown.get(&native)
                        {
                            reply(id, "click");
                        }
                    }
                    _ => {}
                }
            }
            None
        });
        let next = future::or(
            async {
                owners.next().await;
                None
            },
            signals_or_command,
        )
        .await;
        if rx.is_closed() {
            break;
        }
        match next {
            Some(Command::Show {
                id,
                title,
                body,
                tag,
            }) => {
                let tag = tag.trim();
                let mut hints = HashMap::from([("desktop-entry", Value::from("canopy"))]);
                let mut replace = 0;
                if !tag.is_empty() {
                    hints.insert("x-canopy-tag", Value::from(tag));
                    replace = shown
                        .iter()
                        .find(|(_, (_, old))| old == tag)
                        .map_or(0, |(&native, _)| native);
                }
                if shown.len() >= 32 && replace == 0 {
                    reply(id, "error");
                    continue;
                }
                let (summary, body) = payload(site, &title, &body, markup);
                let params = (
                    "Canopy", replace, "canopy", summary, body, &actions, hints, -1i32,
                );
                let result = proxy.call::<_, _, u32>("Notify", &params).await;
                if let Ok(native) = result
                    && native != 0
                {
                    if let Some((old, _)) = shown.remove(&replace) {
                        reply(old, "close");
                    }
                    shown.insert(native, (id, tag.to_owned()));
                    if !rx.is_closed() {
                        reply(id, "show");
                    }
                } else {
                    reply(id, "error");
                }
            }
            Some(Command::Close(id)) => {
                if let Some((&native, _)) = shown.iter().find(|(_, (page, _))| *page == id) {
                    shown.remove(&native);
                    let _ = proxy.call_noreply("CloseNotification", &(native,)).await;
                    reply(id, "close");
                }
            }
            None => {
                for (_, (id, _)) in shown.drain() {
                    reply(id, "close");
                }
                break;
            }
        }
    }
    reject_pending(&rx, &mut reply);
    for (native, (id, _)) in shown {
        let _ = proxy.call_noreply("CloseNotification", &(native,)).await;
        reply(id, "close");
    }
}
