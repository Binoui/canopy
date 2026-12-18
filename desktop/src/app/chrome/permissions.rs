mod desktop;

use super::*;
use canopy::{
    address::WebOrigin,
    permissions::{
        PermissionDecision as Decision, PermissionKind, PermissionPrompt,
        PermissionRequestKind as Kind, PermissionStore,
    },
};

pub(crate) struct Permissions {
    pub(super) store: PermissionStore,
    pending: Option<Pending>,
    desktop: std::collections::BTreeMap<u32, desktop::Services>,
    pub(super) save_error: Option<String>,
}

struct Pending {
    document: u32,
    prompt: PermissionPrompt,
    capture: Option<String>,
    remember: bool,
    focus: Option<Action>,
    submitted: Option<Decision>,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Remember,
    Block,
    Allow,
}

impl Pending {
    fn new(id: u64, document: u32, origin: &str, name: &str) -> Option<Self> {
        let kind = match name {
            "camera-and-microphone" => Kind::CameraAndMicrophone,
            _ => match PermissionKind::parse(name)? {
                PermissionKind::Camera => Kind::Camera,
                PermissionKind::Microphone => Kind::Microphone,
                PermissionKind::Geolocation => Kind::Geolocation,
                PermissionKind::Notifications => Kind::Notifications,
                PermissionKind::Clipboard => Kind::Clipboard,
                PermissionKind::PointerLock => Kind::PointerLock,
                PermissionKind::MediaKeySystem => Kind::MediaKeySystem,
                PermissionKind::DeviceInfo => return None,
            },
        };
        let site = WebOrigin::parse(origin).filter(|site| site.as_str() == origin)?;
        Some(Self {
            document,
            prompt: PermissionPrompt {
                id,
                origin: site,
                kind,
            },
            capture: None,
            remember: true,
            focus: None,
            submitted: None,
        })
    }

    fn current(&self, document: Option<u32>, location: Option<&Url>) -> bool {
        Some(self.document) == document
            && location.and_then(WebOrigin::of).as_ref() == Some(&self.prompt.origin)
    }

    fn reply(&self, decision: Decision) -> String {
        format!(
            "permission {} {} {} {}{}",
            self.prompt.id,
            self.document,
            self.prompt.origin.as_str(),
            if self.remember { "" } else { "once " },
            decision.as_str()
        )
    }
}

impl Permissions {
    pub(crate) fn load(dir: &Path) -> Self {
        Self {
            store: PermissionStore::load(dir),
            pending: None,
            desktop: Default::default(),
            save_error: None,
        }
    }

    fn finish(&mut self, id: u64, answered: bool) -> Result<(), PermissionPrompt> {
        if let Some(request) = self.pending.take_if(|request| request.prompt.id == id)
            && answered
            && let Some(decision) = request.submitted
        {
            let prompt = request.prompt;
            if !request.remember {
                if decision == Decision::Allow {
                    self.allow_once(request.document, &prompt);
                }
                return Ok(());
            }
            if let Err(error) =
                self.store
                    .set_many(prompt.origin.clone(), prompt.kind.kinds(), decision)
            {
                self.save_error = Some(error.to_string());
                return Err(prompt);
            }
        }
        Ok(())
    }
}

impl Shell {
    pub(crate) fn request_permission(
        &mut self,
        id: u64,
        document: u32,
        origin: &str,
        kind: &str,
        capture: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = Pending::new(id, document, origin, kind).filter(|r| {
            self.popup.is_none()
                && self.permissions.pending.is_none()
                && self.loading.is_none()
                && self.error.is_none()
                && r.current(self.document, self.tree.location())
        }) else {
            return self.page.send(format!("permission {id} cancel"));
        };
        let mut request = request;
        request.capture = capture;
        let saved = self
            .permissions
            .store
            .decide_request(&request.prompt.origin, &request.prompt.kind);
        if let Some(decision) = saved.or_else(|| {
            self.permissions
                .allowed_once(document, &request.prompt)
                .then_some(Decision::Allow)
        }) {
            request.remember = saved.is_some();
            if decision == Decision::Allow {
                self.capture
                    .grant(document, &request.prompt, request.capture.take());
            }
            self.page.send(request.reply(decision));
        } else if matches!(self.mode, Mode::Read) {
            self.exit_fullscreen(true, cx);
            self.menu = None;
            self.permissions.pending = Some(request);
        } else {
            self.page.send(format!("permission {id} cancel"));
        }
    }

    pub(crate) fn cancel_permission(&mut self) {
        if let Some(request) = self.permissions.pending.take_if(|r| r.submitted.is_none()) {
            self.page
                .send(format!("permission {} cancel", request.prompt.id));
        }
    }

    pub(crate) fn end_permission(&mut self, id: u64, answered: bool) {
        if let Err(prompt) = self.permissions.finish(id, answered) {
            for &kind in prompt.kind.kinds() {
                self.clear_cached_permission(&prompt.origin, kind);
            }
        }
        let current = self
            .document
            .filter(|_| self.loading.is_none() && self.popup.is_none());
        if let Err(error) = self
            .capture
            .finish(id, answered, current, self.tree.location())
        {
            self.page.send(format!("capture-stop {id}"));
            self.notice(format!("Could not start capture. {error}"));
        }
    }

    pub(super) fn revoke_permission(
        &mut self,
        site: &WebOrigin,
        kind: PermissionKind,
    ) -> Result<()> {
        if self.permissions.store.revoke(site, kind)? {
            self.clear_cached_permission(site, kind);
        }
        Ok(())
    }

    fn clear_cached_permission(&mut self, site: &WebOrigin, kind: PermissionKind) {
        self.capture.revoke(site, kind);
        for (document, id) in self.permissions.revoke_service(site, kind) {
            self.desktop_reply(document, site, id, serde_json::json!("denied"));
        }

        self.page
            .send(format!("revoke {} {}", kind.as_str(), site.as_str()));
    }

    fn permission_action(&mut self, id: u64, action: Action) {
        let Some(request) = self
            .permissions
            .pending
            .as_mut()
            .filter(|r| r.prompt.id == id && r.submitted.is_none())
        else {
            return;
        };
        if self.loading.is_some()
            || !matches!(self.mode, Mode::Read)
            || !request.current(self.document, self.tree.location())
        {
            return self.cancel_permission();
        }
        let decision = match action {
            Action::Remember => {
                request.remember = !request.remember;
                return;
            }
            Action::Block => Decision::Deny,
            Action::Allow => Decision::Allow,
        };
        request.submitted = Some(decision);
        if decision == Decision::Allow {
            self.capture
                .grant(request.document, &request.prompt, request.capture.take());
        }
        self.page.send(request.reply(decision));
    }

    pub(crate) fn permission_key(&mut self, event: &KeyDownEvent) -> bool {
        let Some(request) = self
            .permissions
            .pending
            .as_mut()
            .filter(|r| r.submitted.is_none())
        else {
            return false;
        };
        let id = request.prompt.id;
        match event.keystroke.key.as_str() {
            "escape" => self.cancel_permission(),
            "tab" => {
                use Action::*;
                request.focus = Some(match (request.focus, event.keystroke.modifiers.shift) {
                    (Some(Remember), false) | (Some(Allow), true) => Block,
                    (Some(Block), false) | (Some(Remember) | None, true) => Allow,
                    _ => Remember,
                });
            }
            "enter" | "space" if !event.is_held => {
                if let Some(action) = request.focus {
                    self.permission_action(id, action);
                }
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn permission_popup(&self, cx: &mut Context<Self>) -> Option<Div> {
        let request = self.permissions.pending.as_ref()?;
        if !matches!(self.mode, Mode::Read)
            || request.submitted.is_some()
            || !request.current(self.document, self.tree.location())
        {
            return None;
        }
        let c = colors(cx);
        let id = request.prompt.id;
        let mut choice = |name: &'static str, action| {
            button(name, cx, move |s, cx| {
                s.permission_action(id, action);
                cx.notify();
            })
            .px_2()
            .h(px(32.))
            .bg(rgb(if action == Action::Allow {
                c.active
            } else {
                c.tile
            }))
            .border_1()
            .border_color(rgb(if request.focus == Some(action) {
                c.green
            } else {
                c.border
            }))
            .child(name)
        };
        Some(
            stack()
                .absolute()
                .top(px(BAR + 6.))
                .right(px(12.))
                .w(px(350.))
                .max_w_full()
                .bg(rgb(c.chrome))
                .rounded_lg()
                .border_1()
                .border_color(rgb(c.border))
                .shadow_lg()
                .p(px(14.))
                .gap_2()
                .occlude()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(request.prompt.origin.as_str().to_owned()),
                )
                .child(format!(
                    "Allow this site to {}?",
                    request.prompt.prompt_action()
                ))
                .child(row().child(choice(
                    if request.remember {
                        "✓ Remember for this site"
                    } else {
                        "Remember for this site"
                    },
                    Action::Remember,
                )))
                .child(
                    row()
                        .gap_2()
                        .justify_end()
                        .child(choice("Block", Action::Block))
                        .child(choice("Allow", Action::Allow)),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SITE: &str = "https://meet.example:8443";

    #[test]
    fn only_a_current_document_at_the_exact_origin_can_answer() {
        let request = Pending::new(1, 2, SITE, "notifications").unwrap();
        let page = Url::parse(&format!("{SITE}/room")).unwrap();
        assert!(request.current(Some(2), Some(&page)));
        assert!(!request.current(Some(3), Some(&page)));
        for url in [
            "https://meet.example",
            "http://meet.example:8443",
            "https://meet.example.evil:8443",
        ] {
            assert!(!request.current(Some(2), Some(&Url::parse(url).unwrap())));
        }
        assert!(Pending::new(1, 2, SITE, "desktop-capture").is_none());
        assert!(Pending::new(1, 2, "file:///tmp", "camera").is_none());
        assert!(Pending::new(1, 2, "https://good@evil.org", "camera").is_none());
    }

    #[test]
    fn stale_cancelled_and_temporary_answers_never_persist() {
        let dir = tempfile::tempdir().unwrap();
        let mut permissions = Permissions::load(dir.path());
        let mut request = Pending::new(2, 4, SITE, "notifications").unwrap();
        request.submitted = Some(Decision::Allow);
        permissions.pending = Some(request);
        permissions.finish(1, true).unwrap();
        assert!(permissions.store.list().is_empty());
        permissions.finish(2, false).unwrap();
        let mut request = Pending::new(3, 4, SITE, "geolocation").unwrap();
        request.remember = false;
        request.submitted = Some(Decision::Deny);
        permissions.pending = Some(request);
        permissions.finish(3, true).unwrap();
        assert!(PermissionStore::load(dir.path()).list().is_empty());
    }

    #[test]
    fn ending_one_document_preserves_its_neighbors_and_revocation_reaches_every_live_grant() {
        let dir = tempfile::tempdir().unwrap();
        let mut permissions = Permissions::load(dir.path());
        let request = Pending::new(1, 2, SITE, "geolocation").unwrap();
        let other = Pending::new(2, 5, "https://meet.example", "geolocation").unwrap();
        for document in 2..5 {
            permissions.allow_once(document, &request.prompt);
        }
        permissions.allow_once(5, &other.prompt);
        permissions.end_document(3);
        assert!(permissions.allowed_once(2, &request.prompt));
        assert!(!permissions.allowed_once(3, &request.prompt));
        assert!(permissions.allowed_once(4, &request.prompt));
        permissions.revoke_service(&request.prompt.origin, PermissionKind::Geolocation);
        assert!(!permissions.allowed_once(2, &request.prompt));
        assert!(!permissions.allowed_once(4, &request.prompt));
        assert!(permissions.allowed_once(5, &other.prompt));
        permissions.shutdown();
        assert!(!permissions.allowed_once(5, &other.prompt));
    }

    #[test]
    fn temporary_desktop_grants_match_the_acknowledged_origin_document_and_kind() {
        let dir = tempfile::tempdir().unwrap();
        let mut permissions = Permissions::load(dir.path());
        let mut request = Pending::new(1, 2, SITE, "notifications").unwrap();
        request.remember = false;
        request.submitted = Some(Decision::Allow);
        let mut prompt = request.prompt.clone();
        permissions.pending = Some(request);
        assert!(!permissions.allowed_once(2, &prompt));
        permissions.finish(1, true).unwrap();
        assert!(permissions.allowed_once(2, &prompt));
        assert!(!permissions.allowed_once(3, &prompt));
        let other = Pending::new(2, 2, "https://meet.example", "notifications").unwrap();
        assert!(!permissions.allowed_once(2, &other.prompt));
        assert!(
            permissions
                .revoke_service(&other.prompt.origin, PermissionKind::Notifications)
                .is_empty()
        );
        assert!(permissions.allowed_once(2, &prompt));
        prompt.kind = Kind::Geolocation;
        assert!(!permissions.allowed_once(2, &prompt));
        permissions.end_document(2);
        prompt.kind = Kind::Notifications;
        assert!(!permissions.allowed_once(2, &prompt));
        assert!(PermissionStore::load(dir.path()).list().is_empty());
    }

    #[test]
    fn a_failed_save_returns_the_exact_grant_to_clear_from_chromium() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("permissions.json")).unwrap();
        let mut permissions = Permissions::load(dir.path());
        let mut request = Pending::new(1, 2, SITE, "notifications").unwrap();
        request.submitted = Some(Decision::Allow);
        let prompt = request.prompt.clone();
        permissions.pending = Some(request);
        assert_eq!(permissions.finish(1, true), Err(prompt));
        assert!(permissions.save_error.is_some());
        assert!(permissions.store.list().is_empty());
    }

    #[test]
    fn revoking_one_device_requires_another_prompt_for_both() {
        let dir = tempfile::tempdir().unwrap();
        let mut permissions = Permissions::load(dir.path());
        let mut request = Pending::new(8, 4, SITE, "camera-and-microphone").unwrap();
        let site = request.prompt.origin.clone();
        request.submitted = Some(Decision::Allow);
        permissions.pending = Some(request);
        permissions.finish(7, false).unwrap();
        permissions.finish(8, true).unwrap();
        let mut store = PermissionStore::load(dir.path());
        assert_eq!(
            store.decide_request(&site, &Kind::CameraAndMicrophone),
            Some(Decision::Allow)
        );
        store.revoke(&site, PermissionKind::Microphone).unwrap();
        let store = PermissionStore::load(dir.path());
        assert_eq!(
            store.decide_request(&site, &Kind::CameraAndMicrophone),
            None
        );
        assert!(store.is_allowed(&site, PermissionKind::Camera));
    }
}
