#[cfg(any(test, feature = "gui-smoke"))]
use std::cell::{Cell, RefCell};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    rc::Rc,
};

use anyhow::Result;
use glib::ToVariant;

use super::engine::{Engine, PermissionRequest, WebNotification};
use crate::{
    address::WebOrigin,
    browser::ViewId,
    permissions::{
        display_origin, PermissionDecision, PermissionKind, PermissionPrompt,
        PermissionRequestKind, PermissionStore, SitePermissions,
    },
};

struct PendingPermission {
    id: u64,
    view: ViewId,
    origin: WebOrigin,
    request: PermissionRequest,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum PromptChange {
    Unchanged,
    Show(Option<PermissionPrompt>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationPayload {
    pub origin: WebOrigin,
    pub summary: String,
    pub body: String,
    pub tag: Option<String>,
}

pub(super) struct Manager {
    store: PermissionStore,
    engine: Rc<dyn Engine>,
    next_id: u64,
    pending: VecDeque<PendingPermission>,
    session_grants: HashSet<(ViewId, WebOrigin, PermissionKind)>,
    #[cfg(any(test, feature = "gui-smoke"))]
    notifications_delivered: Cell<usize>,
    #[cfg(any(test, feature = "gui-smoke"))]
    notifications_blocked: Cell<usize>,
    #[cfg(any(test, feature = "gui-smoke"))]
    last_notification: RefCell<Option<NotificationPayload>>,
}

impl Manager {
    pub(super) fn new(data_dir: &Path, engine: Rc<dyn Engine>) -> Self {
        let store = PermissionStore::load(data_dir);
        let manager = Self {
            store,
            engine,
            next_id: 0,
            pending: VecDeque::new(),
            session_grants: HashSet::new(),
            #[cfg(any(test, feature = "gui-smoke"))]
            notifications_delivered: Cell::new(0),
            #[cfg(any(test, feature = "gui-smoke"))]
            notifications_blocked: Cell::new(0),
            #[cfg(any(test, feature = "gui-smoke"))]
            last_notification: RefCell::new(None),
        };
        manager.sync_notifications();
        manager
    }

    pub(super) fn entries(&self) -> Vec<SitePermissions> {
        self.store.list()
    }

    pub(super) fn current_prompt(&self) -> Option<PermissionPrompt> {
        self.pending.front().map(|item| PermissionPrompt {
            id: item.id,
            origin: item.origin.clone(),
            kind: item.request.kind(),
        })
    }

    pub(super) fn handle_request(
        &mut self,
        view: ViewId,
        origin: WebOrigin,
        request: PermissionRequest,
    ) -> PromptChange {
        let kind = request.kind();
        if kind == PermissionRequestKind::Unknown {
            request.refuse();
            return PromptChange::Unchanged;
        }
        if let Some(decision) = self.decide_now(view, &origin, kind) {
            apply_decision(&request, decision);
            return PromptChange::Unchanged;
        }
        let was_empty = self.pending.is_empty();
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.pending.push_back(PendingPermission {
            id: self.next_id,
            view,
            origin,
            request,
        });
        if was_empty {
            PromptChange::Show(self.current_prompt())
        } else {
            PromptChange::Unchanged
        }
    }

    pub(super) fn answer(
        &mut self,
        id: u64,
        decision: PermissionDecision,
        remember: bool,
    ) -> Result<(bool, PromptChange)> {
        let Some(front) = self.pending.front() else {
            return Ok((false, PromptChange::Unchanged));
        };
        if front.id != id {
            return Ok((false, PromptChange::Unchanged));
        }
        let origin = front.origin.clone();
        let kinds = front.request.kind().kinds();
        let mut store_changed = false;
        if remember {
            self.store.set_many(origin.clone(), kinds, decision)?;
            store_changed = true;
            if kinds.contains(&PermissionKind::Notifications) {
                self.sync_notifications();
            }
            if decision == PermissionDecision::Deny {
                self.session_grants.retain(|(_, granted_origin, kind)| {
                    !(granted_origin == &origin && kinds.contains(kind))
                });
            }
        }
        let pending = self.pending.pop_front().expect("checked front");
        if !remember && decision == PermissionDecision::Allow {
            for &kind in kinds {
                self.session_grants
                    .insert((pending.view, pending.origin.clone(), kind));
            }
        }
        apply_decision(&pending.request, decision);
        self.drain_decided();
        Ok((store_changed, PromptChange::Show(self.current_prompt())))
    }

    pub(super) fn revoke(&mut self, origin: &WebOrigin, kind: PermissionKind) -> Result<bool> {
        let changed = self.store.revoke(origin, kind)?;
        self.session_grants
            .retain(|(_, granted_origin, granted_kind)| {
                !(granted_origin == origin && *granted_kind == kind)
            });
        if changed && kind == PermissionKind::Notifications {
            self.sync_notifications();
        }
        Ok(changed)
    }

    pub(super) fn revoke_origin(&mut self, origin: &WebOrigin) -> Result<bool> {
        let changed = self.store.revoke_origin(origin)?;
        self.session_grants
            .retain(|(_, granted_origin, _)| granted_origin != origin);
        if changed {
            self.sync_notifications();
        }
        Ok(changed)
    }

    pub(super) fn clear_pending(&mut self) -> PromptChange {
        if self.pending.is_empty() {
            return PromptChange::Unchanged;
        }
        self.pending.clear();
        PromptChange::Show(None)
    }

    pub(super) fn clear_pending_for_view(&mut self, view: ViewId) -> PromptChange {
        let before = self.pending.front().map(|item| item.id);
        self.pending.retain(|item| item.view != view);
        let after = self.pending.front().map(|item| item.id);
        if before != after {
            PromptChange::Show(self.current_prompt())
        } else {
            PromptChange::Unchanged
        }
    }

    pub(super) fn clear_view(&mut self, view: ViewId) -> PromptChange {
        self.session_grants
            .retain(|(granted_view, _, _)| *granted_view != view);
        self.clear_pending_for_view(view)
    }

    pub(super) fn is_notification_allowed(&self, view: ViewId, origin: &WebOrigin) -> bool {
        self.store.is_allowed(origin, PermissionKind::Notifications)
            || self
                .session_grants
                .contains(&(view, origin.clone(), PermissionKind::Notifications))
    }

    pub(super) fn handle_notification(
        &self,
        view: ViewId,
        notification: WebNotification,
        fallback_uri: Option<&str>,
    ) {
        let origin = notification
            .origin_uri
            .as_deref()
            .or(fallback_uri)
            .and_then(WebOrigin::parse);
        let Some(origin) = origin.filter(|origin| self.is_notification_allowed(view, origin))
        else {
            #[cfg(any(test, feature = "gui-smoke"))]
            self.notifications_blocked
                .set(self.notifications_blocked.get() + 1);
            notification.close();
            return;
        };
        let payload = format_notification(
            &origin,
            &notification.title,
            &notification.body,
            notification.tag.as_deref(),
        );
        #[cfg(any(test, feature = "gui-smoke"))]
        {
            self.notifications_delivered
                .set(self.notifications_delivered.get() + 1);
            *self.last_notification.borrow_mut() = Some(payload.clone());
        }
        deliver_desktop_notification(payload, notification);
    }

    #[cfg(feature = "gui-smoke")]
    pub(super) fn notification_counts(&self) -> (usize, usize) {
        (
            self.notifications_delivered.get(),
            self.notifications_blocked.get(),
        )
    }

    #[cfg(feature = "gui-smoke")]
    pub(super) fn last_notification(&self) -> Option<NotificationPayload> {
        self.last_notification.borrow().clone()
    }

    fn decide_now(
        &self,
        view: ViewId,
        origin: &WebOrigin,
        request: PermissionRequestKind,
    ) -> Option<PermissionDecision> {
        if let Some(decision) = self.store.decide_request(origin, request) {
            return Some(decision);
        }
        let kinds = request.kinds();
        if kinds.is_empty() {
            return Some(PermissionDecision::Deny);
        }
        let all_allowed = kinds.iter().all(|&kind| {
            self.store.is_allowed(origin, kind)
                || self.session_grants.contains(&(view, origin.clone(), kind))
        });
        all_allowed.then_some(PermissionDecision::Allow)
    }

    fn drain_decided(&mut self) {
        while let Some(front) = self.pending.front() {
            let Some(decision) = self.decide_now(front.view, &front.origin, front.request.kind())
            else {
                break;
            };
            let item = self.pending.pop_front().expect("checked front");
            apply_decision(&item.request, decision);
        }
    }

    fn sync_notifications(&self) {
        let (allowed, denied) = self.store.notification_origins();
        self.engine.set_notification_permissions(&allowed, &denied);
    }
}

fn apply_decision(request: &PermissionRequest, decision: PermissionDecision) {
    match decision {
        PermissionDecision::Allow => request.allow(),
        PermissionDecision::Deny => request.refuse(),
    }
}

fn format_notification(
    origin: &WebOrigin,
    title: &str,
    body: &str,
    tag: Option<&str>,
) -> NotificationPayload {
    let host = display_origin(origin);
    let summary = if title.trim().is_empty() {
        host.to_owned()
    } else {
        title.trim().to_owned()
    };
    let body = if body.trim().is_empty() {
        host.to_owned()
    } else {
        body.trim().to_owned()
    };
    NotificationPayload {
        origin: origin.clone(),
        summary,
        body,
        tag: tag
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned),
    }
}

/// Sends a notification over `org.freedesktop.Notifications` without blocking the GTK main loop.
/// Headless sessions without a notification daemon close the web notification silently.
fn deliver_desktop_notification(payload: NotificationPayload, notification: WebNotification) {
    gio::bus_get(
        gio::BusType::Session,
        None::<&gio::Cancellable>,
        move |bus| {
            let Ok(connection) = bus else {
                notification.close();
                return;
            };
            let mut hints: HashMap<&str, glib::Variant> = HashMap::new();
            hints.insert("desktop-entry", "canopy".to_variant());
            if let Some(tag) = payload.tag.as_deref() {
                hints.insert("x-canopy-tag", tag.to_variant());
            }
            let actions: Vec<&str> = Vec::new();
            let params = (
                "Canopy",
                0u32,
                "canopy",
                payload.summary.as_str(),
                payload.body.as_str(),
                actions,
                hints,
                -1i32,
            )
                .to_variant();
            connection.call(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                "Notify",
                Some(&params),
                None,
                gio::DBusCallFlags::NONE,
                1000,
                None::<&gio::Cancellable>,
                move |result| {
                    if result.is_err() {
                        notification.close();
                    }
                },
            );
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        chrome::Favicons,
        pages::engine::{
            CookieApplyError, DownloadPage, DownloadSink, EngineView, Fetched, LocalFuture,
            NotificationHandle, PermissionAnswer, RuleStore, ViewConfig,
        },
    };
    use std::rc::Weak;
    use url::Url;

    struct FakeEngine {
        synced: RefCell<Vec<(Vec<WebOrigin>, Vec<WebOrigin>)>>,
    }

    impl FakeEngine {
        fn new() -> Rc<Self> {
            Rc::new(Self {
                synced: RefCell::default(),
            })
        }
    }

    impl Engine for FakeEngine {
        fn create_view(&self, _: ViewConfig) -> Result<Rc<dyn EngineView>> {
            unreachable!()
        }
        fn favicons(&self) -> Rc<Favicons> {
            unreachable!()
        }
        fn sandbox_enabled(&self) -> bool {
            true
        }
        fn apply_cookie_batches(
            &self,
            _: Vec<crate::cookies::Batch>,
            _: Box<dyn FnOnce(std::result::Result<usize, CookieApplyError>)>,
        ) {
            unreachable!()
        }
        fn fetch(
            &self,
            _: &Url,
            _: Option<&gio::Cancellable>,
            _: Box<dyn FnOnce(Result<Fetched>)>,
        ) {
            unreachable!()
        }
        fn fetch_without_cookies(&self, _: &Url, _: usize) -> LocalFuture<Result<Fetched>> {
            unreachable!()
        }
        fn report_downloads(&self, _: Weak<dyn DownloadSink>) {}
        fn attribute_downloads(&self, _: &gtk::Widget, _: DownloadPage) {}
        fn refuse_downloads(&self, _: &gtk::Widget) {}
        fn open_rule_store(&self, _: &Path) -> Rc<dyn RuleStore> {
            unreachable!()
        }
        fn set_notification_permissions(&self, allowed: &[WebOrigin], denied: &[WebOrigin]) {
            self.synced
                .borrow_mut()
                .push((allowed.to_vec(), denied.to_vec()));
        }
    }

    struct AnswerLog(Rc<RefCell<Vec<&'static str>>>);

    impl PermissionAnswer for AnswerLog {
        fn allow(&self) {
            self.0.borrow_mut().push("allow");
        }
        fn refuse(&self) {
            self.0.borrow_mut().push("refuse");
        }
    }

    struct ClosedFlag(Rc<Cell<bool>>);

    impl NotificationHandle for ClosedFlag {
        fn close(&self) {
            self.0.set(true);
        }
    }

    fn origin(raw: &str) -> WebOrigin {
        WebOrigin::parse(raw).unwrap()
    }

    fn fake_request(
        kind: PermissionRequestKind,
        uri: &str,
    ) -> (PermissionRequest, Rc<RefCell<Vec<&'static str>>>) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let req = PermissionRequest::new(kind, Some(uri.into()), Box::new(AnswerLog(log.clone())));
        (req, log)
    }

    #[test]
    fn queued_requests_resolve_and_remember_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let engine = FakeEngine::new();
        let mut manager = Manager::new(dir.path(), engine.clone());
        let view = crate::browser::Navigation::default().view_id();
        let site = origin("https://meet.example.com");

        let (req1, log1) =
            fake_request(PermissionRequestKind::Camera, "https://meet.example.com/1");
        let (req2, log2) =
            fake_request(PermissionRequestKind::Camera, "https://meet.example.com/1");

        let PromptChange::Show(Some(prompt)) = manager.handle_request(view, site.clone(), req1)
        else {
            panic!("first prompt shown");
        };
        assert_eq!(prompt.kind, PermissionRequestKind::Camera);
        assert_eq!(
            manager.handle_request(view, site.clone(), req2),
            PromptChange::Unchanged
        );

        let (changed, next_prompt) = manager
            .answer(prompt.id, PermissionDecision::Allow, true)
            .unwrap();
        assert!(changed);
        assert_eq!(next_prompt, PromptChange::Show(None));
        assert_eq!(*log1.borrow(), vec!["allow"]);
        assert_eq!(*log2.borrow(), vec!["allow"]);

        let mut reloaded = Manager::new(dir.path(), engine);
        let (req3, log3) =
            fake_request(PermissionRequestKind::Camera, "https://meet.example.com/2");
        assert_eq!(
            reloaded.handle_request(view, site, req3),
            PromptChange::Unchanged
        );
        assert_eq!(*log3.borrow(), vec!["allow"]);
    }

    #[test]
    fn allow_once_grants_notifications_until_view_navigation_or_revoke() {
        let dir = tempfile::tempdir().unwrap();
        let engine = FakeEngine::new();
        let mut manager = Manager::new(dir.path(), engine);
        let view = crate::browser::Navigation::default().view_id();
        let site = origin("https://chat.example.com");

        assert!(!manager.is_notification_allowed(view, &site));
        let closed = Rc::new(Cell::new(false));
        manager.handle_notification(
            view,
            WebNotification::new(
                Some("https://chat.example.com/room".into()),
                "Blocked".into(),
                "".into(),
                None,
                Box::new(ClosedFlag(closed.clone())),
            ),
            None,
        );
        assert!(closed.get());
        assert_eq!(manager.notifications_blocked.get(), 1);
        assert_eq!(manager.notifications_delivered.get(), 0);

        let (req, log) = fake_request(
            PermissionRequestKind::Notifications,
            "https://chat.example.com/room",
        );
        let PromptChange::Show(Some(prompt)) = manager.handle_request(view, site.clone(), req)
        else {
            panic!("notification prompt shown");
        };
        let (changed, _) = manager
            .answer(prompt.id, PermissionDecision::Allow, false)
            .unwrap();
        assert!(!changed);
        assert_eq!(*log.borrow(), vec!["allow"]);
        assert!(manager.is_notification_allowed(view, &site));
        assert!(manager.entries().is_empty());

        manager.clear_view(view);
        assert!(!manager.is_notification_allowed(view, &site));
    }

    #[test]
    fn clearing_pending_refuses_every_unanswered_request() {
        let dir = tempfile::tempdir().unwrap();
        let engine = FakeEngine::new();
        let mut manager = Manager::new(dir.path(), engine);
        let view = crate::browser::Navigation::default().view_id();
        let site = origin("https://maps.example.com");

        let (req, log) = fake_request(
            PermissionRequestKind::Geolocation,
            "https://maps.example.com",
        );
        assert!(matches!(
            manager.handle_request(view, site, req),
            PromptChange::Show(Some(_))
        ));
        assert_eq!(manager.clear_pending(), PromptChange::Show(None));
        assert_eq!(*log.borrow(), vec!["refuse"]);
    }

    #[test]
    fn persisting_and_revoking_notifications_syncs_engine() {
        let dir = tempfile::tempdir().unwrap();
        let engine = FakeEngine::new();
        let mut manager = Manager::new(dir.path(), engine.clone());
        let view = crate::browser::Navigation::default().view_id();
        let site = origin("https://mail.example.com");

        let (req, _) = fake_request(
            PermissionRequestKind::Notifications,
            "https://mail.example.com",
        );
        let PromptChange::Show(Some(prompt)) = manager.handle_request(view, site.clone(), req)
        else {
            panic!("notification prompt shown");
        };
        manager
            .answer(prompt.id, PermissionDecision::Allow, true)
            .unwrap();
        assert_eq!(
            engine.synced.borrow().last().unwrap(),
            &(vec![site.clone()], vec![])
        );

        manager
            .revoke(&site, PermissionKind::Notifications)
            .unwrap();
        assert_eq!(engine.synced.borrow().last().unwrap(), &(vec![], vec![]));
    }
}
