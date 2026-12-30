use super::*;
use async_channel::Sender;
use canopy_desktop::page::DesktopRequest;
use serde_json::{Value, json};
use std::collections::BTreeSet;

use platform::{location, notifications};

pub(super) struct Services {
    site: WebOrigin,
    shown: BTreeSet<u32>,
    once: BTreeSet<PermissionKind>,
    notifications: Option<Sender<notifications::Command>>,
    location: Option<(u32, Sender<()>)>,
}

impl Permissions {
    fn services(&mut self, document: u32, site: &WebOrigin) -> &mut Services {
        self.desktop.entry(document).or_insert_with(|| Services {
            shown: BTreeSet::new(),
            site: site.clone(),
            once: BTreeSet::new(),
            notifications: None,
            location: None,
        })
    }

    pub(super) fn allow_once(&mut self, document: u32, prompt: &PermissionPrompt) {
        self.services(document, &prompt.origin)
            .once
            .extend(prompt.kind.kinds());
    }

    pub(super) fn allowed_once(&self, document: u32, prompt: &PermissionPrompt) -> bool {
        let kinds = prompt.kind.kinds();
        !kinds.is_empty()
            && kinds
                .iter()
                .all(|&kind| self.allowed(document, &prompt.origin, kind))
    }

    fn temporary(&self, document: u32, site: &WebOrigin, kind: PermissionKind) -> bool {
        self.desktop
            .get(&document)
            .is_some_and(|s| &s.site == site && s.once.contains(&kind))
    }

    pub(super) fn revoke_service(
        &mut self,
        site: &WebOrigin,
        kind: PermissionKind,
    ) -> Vec<(u32, u32)> {
        let mut stopped = Vec::new();
        for (&document, session) in &mut self.desktop {
            if &session.site != site {
                continue;
            }
            session.once.remove(&kind);
            match kind {
                PermissionKind::Notifications => session.notifications = None,
                PermissionKind::Geolocation => {
                    if let Some((id, _)) = session.location.take() {
                        stopped.push((document, id));
                    }
                }
                _ => {}
            }
        }
        stopped
    }

    pub(crate) fn shutdown(&mut self) {
        self.desktop.clear();
        self.pending = None;
    }

    pub(crate) fn end_document(&mut self, document: u32) {
        self.desktop.remove(&document);
        self.pending.take_if(|request| request.document == document);
    }

    pub(crate) fn allowed(&self, document: u32, site: &WebOrigin, kind: PermissionKind) -> bool {
        self.store.is_allowed(site, kind) || self.temporary(document, site, kind)
    }
}

impl Shell {
    pub(crate) fn set_document(&mut self, document: Option<u32>, cx: &mut Context<Self>) {
        if document.is_none()
            && let Some(old) = self.document
        {
            self.end_document(old, cx);
            self.page.send(format!("discard {old}"));
        }
        self.document = document;
    }

    pub(crate) fn end_document(&mut self, document: u32, cx: &mut Context<Self>) {
        if self.fullscreen_document() == Some(document) {
            self.exit_fullscreen(true, cx);
        }
        self.text_reads.cancel(Some(document));
        self.capture.end_document(document);
        self.end_document_share(document);
        self.permissions.end_document(document);
        self.live_pages.retain(|p| p.document != document);
    }

    pub(crate) fn in_use(&self, document: u32) -> bool {
        self.dialogs.contains_key(&document)
            || self.capture.in_use(document)
            || self
                .shares
                .sharing()
                .is_some_and(|(job, _)| job.owner.document == document)
            || self
                .permissions
                .desktop
                .get(&document)
                .is_some_and(|s| s.location.is_some())
    }

    pub(crate) fn location_label(&self) -> Option<String> {
        let mut watches = self
            .permissions
            .desktop
            .values()
            .filter(|s| s.location.is_some());
        let first = watches.next()?;
        let count = 1 + watches.count();
        Some(if count == 1 {
            format!("Stop location · {}", first.site.as_str())
        } else {
            format!("Stop location on {count} pages")
        })
    }

    pub(crate) fn stop_location(&mut self, cx: &mut Context<Self>) {
        for (&document, session) in &mut self.permissions.desktop {
            if let Some((id, _)) = session.location.take() {
                self.page.send(format!(
                    "desktop {document} {} {id} \"denied\"",
                    session.site.as_str()
                ));
            }
        }
        cx.notify();
    }

    pub(crate) fn keep_live(&self, document: u32) -> bool {
        self.in_use(document)
            || self
                .live_pages
                .iter()
                .find(|p| p.document == document)
                .is_some_and(|p| p.playing || self.notifications_enabled(p))
    }

    pub(crate) fn notifications_enabled(&self, page: &crate::app::tree::LivePage) -> bool {
        page.site.as_ref().is_some_and(|site| {
            self.permissions
                .allowed(page.document, site, PermissionKind::Notifications)
        })
    }

    pub(crate) fn desktop_origin(&self, document: u32, origin: &str) -> Option<WebOrigin> {
        let page = self.live_pages.iter().find(|p| p.document == document)?;
        let site = page.site.as_ref()?;
        if self.document == Some(document)
            && (self.error.is_some()
                || self.tree.location().and_then(Self::trusted_site).as_ref() != Some(site))
        {
            return None;
        }
        (site.as_str() == origin).then(|| site.clone())
    }

    pub(crate) fn trusted_site(url: &Url) -> Option<WebOrigin> {
        let local = match url.host()? {
            url::Host::Ipv4(ip) => ip.is_loopback(),
            url::Host::Ipv6(ip) => ip.is_loopback(),
            url::Host::Domain(host) => host == "localhost" || host.ends_with(".localhost"),
        };
        let site = WebOrigin::of(url)?;
        (url.scheme() == "https" || local).then_some(site)
    }

    pub(super) fn desktop_reply(&mut self, document: u32, site: &WebOrigin, id: u32, value: Value) {
        self.page
            .send(format!("desktop {document} {} {id} {value}", site.as_str()));
    }

    pub(crate) fn activate_notification(&mut self, document: u32, id: u32) {
        if let Some(session) = self.permissions.desktop.get(&document)
            && session.shown.contains(&id)
            && let Some(site) = self.desktop_origin(document, session.site.as_str())
            && self
                .permissions
                .allowed(document, &site, PermissionKind::Notifications)
        {
            self.desktop_reply(document, &site, id, json!("click"));
        }
    }

    pub(crate) fn desktop_request(
        &mut self,
        document: u32,
        origin: &str,
        id: u32,
        request: DesktopRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(site) = self.desktop_origin(document, origin) else {
            return;
        };
        let kind = match request {
            DesktopRequest::Notify { .. } | DesktopRequest::Close => PermissionKind::Notifications,
            DesktopRequest::Locate { .. } | DesktopRequest::Clear => PermissionKind::Geolocation,
        };
        if !self.permissions.allowed(document, &site, kind)
            || (matches!(request, DesktopRequest::Locate { .. })
                && (self.document != Some(document) || self.loading.is_some()))
        {
            return self.desktop_reply(document, &site, id, json!("denied"));
        }
        let generation = self.page.generation;
        let session = self.permissions.services(document, &site);
        match request {
            DesktopRequest::Locate { precise } => {
                let (tx, rx) = async_channel::bounded(1);
                session.location = Some((id, tx));
                cx.spawn(async move |this, cx| {
                    let mut deliver = |value| {
                        let _ = this.update(cx, |shell, _| {
                            let active = shell
                                .permissions
                                .desktop
                                .get(&document)
                                .and_then(|s| s.location.as_ref())
                                .is_some_and(|(active, _)| *active == id);
                            if shell.page.generation == generation
                                && active
                                && shell.desktop_origin(document, site.as_str()).is_some()
                                && shell.permissions.allowed(document, &site, kind)
                            {
                                shell.desktop_reply(document, &site, id, value);
                            }
                        });
                    };
                    if location::serve(precise, rx, &mut deliver).await.is_err() {
                        deliver(json!("unavailable"));
                    }
                })
                .detach();
            }
            DesktopRequest::Clear => {
                session.location.take_if(|(active, _)| *active == id);
            }
            DesktopRequest::Notify { title, body, tag } => {
                let queue = &mut session.notifications;
                if queue.as_ref().is_none_or(Sender::is_closed) {
                    let (tx, rx) = async_channel::bounded(32);
                    *queue = Some(tx);
                    let (events, replies) = async_channel::unbounded();
                    let stop = rx.clone();
                    let origin = site.clone();
                    cx.background_spawn(async move {
                        notifications::serve(&origin, rx, |id, event| {
                            let _ = events.try_send((id, event));
                        })
                        .await;
                    })
                    .detach();
                    let finished = replies.clone();
                    let quit = App::on_app_quit(cx, move |_| {
                        stop.close();
                        let finished = finished.clone();
                        async move { while finished.recv().await.is_ok() {} }
                    });
                    let site = site.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        let _quit = quit;
                        while let Ok((id, event)) = replies.recv().await {
                            let _ = this.update_in(cx, |shell, window, cx| {
                                if shell.page.generation != generation {
                                    return;
                                }
                                let Some(session) = shell.permissions.desktop.get_mut(&document)
                                else {
                                    return;
                                };
                                if !session.shown.contains(&id) || session.site != site {
                                    return;
                                }
                                if matches!(event, "error" | "close") {
                                    session.shown.remove(&id);
                                } else if !shell.permissions.allowed(document, &site, kind) {
                                    return;
                                }
                                if event == "click" {
                                    let Some(owner) = shell.live_pages.iter().find(|p| {
                                        p.document == document && p.site.as_ref() == Some(&site)
                                    }) else {
                                        return;
                                    };
                                    window.activate_window();
                                    if shell.document != Some(document) || shell.loading.is_some() {
                                        shell.navigate(Act::Select(owner.committed.visit), cx);
                                        if let Some(load) = &mut shell.loading
                                            && matches!(load.target, Target::Select { document: requested, .. } if requested == document)
                                        {
                                            load.notification = Some(id);
                                        }
                                        return;
                                    }
                                }
                                shell.desktop_reply(document, &site, id, json!(event));
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                }
                let command = notifications::Command::Show {
                    id,
                    title,
                    body,
                    tag,
                };
                if queue.as_ref().unwrap().try_send(command).is_ok() {
                    session.shown.insert(id);
                } else {
                    self.desktop_reply(document, &site, id, json!("error"));
                }
            }
            DesktopRequest::Close => {
                if let Some(queue) = &session.notifications {
                    let _ = queue.try_send(notifications::Command::Close(id));
                }
            }
        }
    }
}
