use std::collections::{BTreeMap, HashMap};

use crate::{
    browser::{
        ledger::{Applied, SyncDeviceInfo},
        Browser, Place, VisitId,
    },
    forest::{ForestProjection, TreeSummary},
};

pub use crate::browser::ledger::DeviceKind;
pub use crate::browser::DeviceId;

use super::{badge, tree_badge, EngineEffect, Error, PageBadge, TreeBadge, Update, ViewKey, Views};

/// Trees currently open on one remote device.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ElsewhereGroup {
    pub device_id: DeviceId,
    pub device_name: String,
    pub device_kind: Option<DeviceKind>,
    pub last_seen_ms: Option<i64>,
    pub trees: Vec<ElsewhereTree>,
}

/// One tree open on another device, with its resting page and waiting pages for direct opening.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ElsewhereTree {
    pub tree: TreeBadge,
    pub resting: PageBadge,
    pub pages: usize,
    pub waiting: usize,
    pub saved: bool,
    pub waiting_pages: Vec<PageBadge>,
}

/// Result of pumping the sync driver on the store thread.
#[cfg(feature = "sync")]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SyncPump {
    pub update: Update,
    pub status: Option<crate::sync::Status>,
}

pub(super) fn device_map(browser: &Browser) -> Result<HashMap<DeviceId, SyncDeviceInfo>, Error> {
    Ok(browser
        .sync_devices()?
        .into_iter()
        .map(|device| (device.id, device))
        .collect())
}

pub(super) fn device_name(devices: &HashMap<DeviceId, SyncDeviceInfo>, id: DeviceId) -> String {
    devices
        .get(&id)
        .map(|info| info.name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or("another device")
        .to_owned()
}

pub(super) fn elsewhere_groups(
    forest: &ForestProjection,
    devices: &HashMap<DeviceId, SyncDeviceInfo>,
) -> Vec<ElsewhereGroup> {
    let mut by_device: BTreeMap<DeviceId, Vec<&TreeSummary>> = BTreeMap::new();
    for tree in forest.trees() {
        if let Some(device) = tree.place.open_elsewhere() {
            by_device.entry(device).or_default().push(tree);
        }
    }
    if by_device.is_empty() {
        return Vec::new();
    }
    let mut groups: Vec<ElsewhereGroup> = by_device
        .into_iter()
        .map(|(device_id, trees)| {
            let info = devices.get(&device_id);
            let device_name = info
                .map(|d| d.name.trim())
                .filter(|name| !name.is_empty())
                .unwrap_or("Another device")
                .to_owned();
            let device_kind = info.map(|d| d.kind);
            let last_seen_ms = info.and_then(|d| d.last_seen_ms);
            let trees = trees
                .into_iter()
                .map(|tree| {
                    let mut waiting_pages = Vec::new();
                    let mut stack = vec![tree.id.root()];
                    while let Some(id) = stack.pop() {
                        if forest.is_waiting(id) {
                            if let Some(visit) = forest.visit(id) {
                                waiting_pages.push(badge(visit));
                            }
                        }
                        stack.extend(forest.children(id).iter().rev());
                    }
                    let resting = forest
                        .visit(tree.last_visit)
                        .or_else(|| forest.visit(tree.id.root()))
                        .expect("a tree has a resting or root page");
                    ElsewhereTree {
                        tree: tree_badge(forest, tree, None),
                        resting: badge(resting),
                        pages: tree.page_count,
                        waiting: tree.dot_count,
                        saved: matches!(tree.place, Place::Shelf { .. }),
                        waiting_pages,
                    }
                })
                .collect();
            ElsewhereGroup {
                device_id,
                device_name,
                device_kind,
                last_seen_ms,
                trees,
            }
        })
        .collect();
    groups.sort_by(|a, b| {
        b.last_seen_ms
            .unwrap_or(0)
            .cmp(&a.last_seen_ms.unwrap_or(0))
            .then_with(|| a.device_name.cmp(&b.device_name))
            .then_with(|| a.device_id.cmp(&b.device_id))
    });
    groups
}

impl Views {
    /// Remote trees open on other synced devices, grouped by device.
    pub fn elsewhere(&mut self) -> Result<Vec<ElsewhereGroup>, Error> {
        let all = self.all_forest()?;
        let devices = device_map(&self.browser)?;
        Ok(elsewhere_groups(&all, &devices))
    }

    /// Reconciles live views, caches, and the published frame after sync applies remote changes.
    pub fn apply_sync(&mut self, applied: Applied) -> Result<Update, Error> {
        self.moved_places();
        self.suggested = None;
        let open = self.forest()?;
        let mut update = Update::default();

        if !applied.removed.is_empty() {
            let mut forgotten: Vec<VisitId> = applied.removed.iter().copied().collect();
            forgotten.sort_by_key(ToString::to_string);
            update.engine.push(EngineEffect::ForgetPages(forgotten));
        }

        let gone: Vec<ViewKey> = self
            .views
            .iter()
            .filter(|(&key, view)| {
                let holds_removed = view.page().is_some_and(|p| applied.removed.contains(&p))
                    || view
                        .navigation
                        .pending_anchor()
                        .is_some_and(|p| applied.removed.contains(&p));
                if holds_removed {
                    return true;
                }
                // Retire hidden views whose tree moved off this device, while keeping the
                // foreground view undisturbed when its page still exists.
                if self.shown != Some(key) {
                    return view.page().is_some_and(|p| !open.is_drawn(p))
                        || view
                            .navigation
                            .pending_anchor()
                            .is_some_and(|p| !open.is_drawn(p));
                }
                false
            })
            .map(|(&key, _)| key)
            .collect();

        let mut shown_gone = false;
        for key in &gone {
            self.views.remove(key);
            if self.shown == Some(*key) {
                self.shown = None;
                shown_gone = true;
            }
        }
        for key in gone {
            update.engine.push(EngineEffect::Retire(key));
        }

        for (&key, view) in &mut self.views {
            let keep_elsewhere_foreground = self.shown == Some(key)
                && view.page().is_some_and(|p| !open.is_drawn(p));
            view.slots.unbind(|v| {
                applied.removed.contains(&v) || (!keep_elsewhere_foreground && !open.is_drawn(v))
            });
        }

        self.offer.take_if(|offer| {
            !self.views.contains_key(&offer.from.view)
                || applied.removed.contains(&offer.from.page)
        });

        if shown_gone {
            if let Some(current) = open.current().filter(|&p| open.is_drawn(p)) {
                self.open(current, &mut update)?;
            } else {
                self.shown = None;
            }
        }

        let frame = self.frame_now()?;
        if self.frame.as_ref() != Some(&frame) {
            self.frame = Some(frame.clone());
            update.frame = Some(frame);
        }
        Ok(update)
    }

    #[cfg(feature = "sync")]
    pub fn with_sync(browser: Browser, start: crate::sync::Start) -> Self {
        let mut views = Self::new(browser);
        views.sync = Some(crate::sync::Sync::start(start));
        views
    }

    #[cfg(feature = "sync")]
    pub fn sync_request(&self, request: crate::sync::Request) {
        if let Some(sync) = &self.sync {
            sync.request(request);
        }
    }

    #[cfg(feature = "sync")]
    pub fn sync_status(&self) -> crate::sync::Status {
        self.sync
            .as_ref()
            .map_or_else(crate::sync::Status::default, crate::sync::Sync::status)
    }

    #[cfg(feature = "sync")]
    pub fn sync_pump(&mut self) -> Result<SyncPump, Error> {
        let Some(sync) = &self.sync else {
            return Ok(SyncPump::default());
        };
        let pump = sync.pump(&mut self.browser);
        let update = if let Some(applied) = pump.applied {
            if let Some(status) = &pump.status {
                self.sync_devices_snapshot = status
                    .account
                    .as_ref()
                    .map(|a| a.devices.clone())
                    .unwrap_or_default();
            }
            self.apply_sync(applied)?
        } else if let Some(status) = &pump.status {
            let devices = status
                .account
                .as_ref()
                .map(|a| a.devices.clone())
                .unwrap_or_default();
            if devices != self.sync_devices_snapshot {
                self.sync_devices_snapshot = devices;
                self.moved_places();
                let mut update = Update::default();
                let frame = self.frame_now()?;
                if self.frame.as_ref() != Some(&frame) {
                    self.frame = Some(frame.clone());
                    update.frame = Some(frame);
                }
                update
            } else {
                Update::default()
            }
        } else {
            Update::default()
        };
        Ok(SyncPump {
            update,
            status: pump.status,
        })
    }

    #[cfg(feature = "sync")]
    pub(super) fn poke_sync(&self) {
        if let Some(sync) = &self.sync {
            sync.poke();
        }
    }
}
