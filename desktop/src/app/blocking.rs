use super::*;
use canopy::blocking::{
    BlockingPrefs, BlocklistRefresher, MobileBlocking, RefreshOutcome, RequestBlocker, lists,
};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

pub(super) struct Blocking {
    pub prefs: BlockingPrefs,
    refresher: Option<Arc<BlocklistRefresher>>,
    detail: Option<String>,
    pub disconnected: bool,
    running: bool,
}

impl Blocking {
    pub fn open(dir: &Path) -> (Self, RequestBlocker) {
        let sources = if std::env::var_os(lists::VARIABLE).is_some() {
            lists::configured()
        } else {
            lists::default_sources()
        };
        let empty = sources.is_empty();
        let (prefs, blocker, refresher) =
            MobileBlocking::open_with_sources(dir, sources).into_parts();
        let cached = refresher.load_cached();
        let detail = if empty {
            Some("No filter lists configured".into())
        } else {
            (!cached).then(|| "Preparing lists…".into())
        };
        (
            Self {
                prefs,
                refresher: (!empty).then(|| Arc::new(refresher)),
                detail,
                disconnected: false,
                running: false,
            },
            blocker,
        )
    }

    pub fn detail(&self) -> Option<&str> {
        if self.disconnected {
            Some("Filtering stopped. Restart Canopy to try again.")
        } else {
            self.detail.as_deref()
        }
    }
}

impl Shell {
    pub(super) fn start_blocking(&mut self, cx: &mut Context<Self>) {
        self.refresh_lists(cx);
        cx.spawn(async move |this, cx| {
            loop {
                async_io::Timer::after(Duration::from_secs(24 * 60 * 60)).await;
                if this.update(cx, |app, cx| app.refresh_lists(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn refresh_lists(&mut self, cx: &mut Context<Self>) {
        if self.blocking.running || !self.blocking.prefs.status().on {
            return;
        }
        let Some(refresher) = self.blocking.refresher.clone() else {
            return;
        };
        self.blocking.running = true;
        let refresh =
            cx.background_spawn(async move { refresher.refresh_if_due(SystemTime::now()) });
        cx.spawn(async move |this, cx| {
            let result = refresh.await;
            let _ = this.update(cx, |app, cx| {
                app.blocking.running = false;
                match result {
                    RefreshOutcome::Failed { message, .. } => app.blocking.detail = Some(message),
                    RefreshOutcome::Updated { .. } | RefreshOutcome::NotDue => {
                        app.blocking.detail = None
                    }
                    RefreshOutcome::Disabled => app.refresh_lists(cx),
                    RefreshOutcome::AlreadyRunning => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
}
