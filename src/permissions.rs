//! Persistent per-origin site permissions and notification gating.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::address::WebOrigin;

const FILE_NAME: &str = "permissions.json";
const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionKind {
    Camera,
    Microphone,
    Geolocation,
    Notifications,
    Clipboard,
    DeviceInfo,
    PointerLock,
    MediaKeySystem,
}

impl PermissionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Microphone => "microphone",
            Self::Geolocation => "geolocation",
            Self::Notifications => "notifications",
            Self::Clipboard => "clipboard",
            Self::DeviceInfo => "device-info",
            Self::PointerLock => "pointer-lock",
            Self::MediaKeySystem => "media-key-system",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "camera" => Some(Self::Camera),
            "microphone" => Some(Self::Microphone),
            "geolocation" => Some(Self::Geolocation),
            "notifications" => Some(Self::Notifications),
            "clipboard" => Some(Self::Clipboard),
            "device-info" => Some(Self::DeviceInfo),
            "pointer-lock" => Some(Self::PointerLock),
            "media-key-system" => Some(Self::MediaKeySystem),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => "Camera",
            Self::Microphone => "Microphone",
            Self::Geolocation => "Location",
            Self::Notifications => "Notifications",
            Self::Clipboard => "Clipboard",
            Self::DeviceInfo => "Media devices",
            Self::PointerLock => "Pointer lock",
            Self::MediaKeySystem => "Protected media",
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum PermissionRequestKind {
    Camera,
    Microphone,
    CameraAndMicrophone,
    Geolocation,
    Notifications,
    Clipboard,
    DeviceInfo,
    PointerLock,
    MediaKeySystem,
    WebsiteDataAccess {
        requesting_domain: String,
        current_domain: Option<String>,
    },
    Unknown,
}

impl PermissionRequestKind {
    pub fn kinds(&self) -> &'static [PermissionKind] {
        match self {
            Self::Camera => &[PermissionKind::Camera],
            Self::Microphone => &[PermissionKind::Microphone],
            Self::CameraAndMicrophone => &[PermissionKind::Camera, PermissionKind::Microphone],
            Self::Geolocation => &[PermissionKind::Geolocation],
            Self::Notifications => &[PermissionKind::Notifications],
            Self::Clipboard => &[PermissionKind::Clipboard],
            Self::DeviceInfo => &[PermissionKind::DeviceInfo],
            Self::PointerLock => &[PermissionKind::PointerLock],
            Self::MediaKeySystem => &[PermissionKind::MediaKeySystem],
            Self::WebsiteDataAccess { .. } | Self::Unknown => &[],
        }
    }

    pub fn can_remember(&self) -> bool {
        !self.kinds().is_empty()
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Microphone => "microphone",
            Self::CameraAndMicrophone => "camera-and-microphone",
            Self::Geolocation => "geolocation",
            Self::Notifications => "notifications",
            Self::Clipboard => "clipboard",
            Self::DeviceInfo => "device-info",
            Self::PointerLock => "pointer-lock",
            Self::MediaKeySystem => "media-key-system",
            Self::WebsiteDataAccess { .. } => "website-data-access",
            Self::Unknown => "unknown",
        }
    }

    pub fn prompt_action(&self) -> &'static str {
        match self {
            Self::Camera => "use your camera",
            Self::Microphone => "use your microphone",
            Self::CameraAndMicrophone => "use your camera and microphone",
            Self::Geolocation => "know your location",
            Self::Notifications => "show notifications",
            Self::Clipboard => "access your clipboard",
            Self::DeviceInfo => "list your camera and microphone devices",
            Self::PointerLock => "lock your mouse pointer",
            Self::MediaKeySystem => "play protected media",
            Self::WebsiteDataAccess { .. } => "access its cookies",
            Self::Unknown => "use a site permission",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionDecision {
    Allow,
    Deny,
}

impl PermissionDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "allow" => Some(Self::Allow),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Allow => "Allowed",
            Self::Deny => "Blocked",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PermissionPrompt {
    pub id: u64,
    pub origin: WebOrigin,
    pub kind: PermissionRequestKind,
}

impl PermissionPrompt {
    pub fn prompt_subject(&self) -> &str {
        match &self.kind {
            PermissionRequestKind::WebsiteDataAccess {
                requesting_domain, ..
            } => requesting_domain.as_str(),
            _ => display_origin(&self.origin),
        }
    }

    pub fn prompt_action(&self) -> String {
        match &self.kind {
            PermissionRequestKind::WebsiteDataAccess { current_domain, .. } => {
                let host = current_domain
                    .as_deref()
                    .unwrap_or_else(|| display_origin(&self.origin));
                format!("access its cookies on {host}")
            }
            _ => self.kind.prompt_action().to_owned(),
        }
    }

    pub fn can_remember(&self) -> bool {
        self.kind.can_remember()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SitePermissionEntry {
    pub kind: PermissionKind,
    pub decision: PermissionDecision,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SitePermissions {
    pub origin: WebOrigin,
    pub permissions: Vec<SitePermissionEntry>,
}

/// Short origin label for prompts and settings. Keeps `http://` visible so insecure origins
/// stay distinct from HTTPS.
pub fn display_origin(origin: &WebOrigin) -> &str {
    origin
        .as_str()
        .strip_prefix("https://")
        .unwrap_or(origin.as_str())
}

#[derive(Serialize, Deserialize)]
struct StoredFile {
    version: u32,
    origins: BTreeMap<String, BTreeMap<String, String>>,
}

pub struct PermissionStore {
    path: PathBuf,
    entries: BTreeMap<WebOrigin, BTreeMap<PermissionKind, PermissionDecision>>,
}

impl PermissionStore {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(FILE_NAME);
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| parse_stored(&raw))
            .unwrap_or_default();
        Self { path, entries }
    }

    pub fn get(&self, origin: &WebOrigin, kind: PermissionKind) -> Option<PermissionDecision> {
        self.entries.get(origin)?.get(&kind).copied()
    }

    pub fn is_allowed(&self, origin: &WebOrigin, kind: PermissionKind) -> bool {
        self.get(origin, kind) == Some(PermissionDecision::Allow)
    }

    pub fn decide_request(
        &self,
        origin: &WebOrigin,
        request: &PermissionRequestKind,
    ) -> Option<PermissionDecision> {
        match request {
            PermissionRequestKind::Unknown => return Some(PermissionDecision::Deny),
            PermissionRequestKind::WebsiteDataAccess { .. } => return None,
            _ => {}
        }
        let kinds = request.kinds();
        let site = self.entries.get(origin)?;
        let mut all_allowed = true;
        for kind in kinds {
            match site.get(kind).copied() {
                Some(PermissionDecision::Deny) => return Some(PermissionDecision::Deny),
                Some(PermissionDecision::Allow) => {}
                None => all_allowed = false,
            }
        }
        all_allowed.then_some(PermissionDecision::Allow)
    }

    pub fn notification_origins(&self) -> (Vec<WebOrigin>, Vec<WebOrigin>) {
        let mut allowed = Vec::new();
        let mut denied = Vec::new();
        for (origin, kinds) in &self.entries {
            match kinds.get(&PermissionKind::Notifications).copied() {
                Some(PermissionDecision::Allow) => allowed.push(origin.clone()),
                Some(PermissionDecision::Deny) => denied.push(origin.clone()),
                None => {}
            }
        }
        (allowed, denied)
    }

    pub fn set(
        &mut self,
        origin: WebOrigin,
        kind: PermissionKind,
        decision: PermissionDecision,
    ) -> Result<()> {
        self.set_many(origin, &[kind], decision)
    }

    pub fn set_many(
        &mut self,
        origin: WebOrigin,
        kinds: &[PermissionKind],
        decision: PermissionDecision,
    ) -> Result<()> {
        if kinds.is_empty() {
            return Ok(());
        }
        let mut next = self.entries.clone();
        let site = next.entry(origin).or_default();
        for &kind in kinds {
            site.insert(kind, decision);
        }
        self.commit(next)
    }

    pub fn revoke(&mut self, origin: &WebOrigin, kind: PermissionKind) -> Result<bool> {
        let mut next = self.entries.clone();
        let Some(site) = next.get_mut(origin) else {
            return Ok(false);
        };
        if site.remove(&kind).is_none() {
            return Ok(false);
        }
        if site.is_empty() {
            next.remove(origin);
        }
        self.commit(next)?;
        Ok(true)
    }

    pub fn revoke_origin(&mut self, origin: &WebOrigin) -> Result<bool> {
        let mut next = self.entries.clone();
        if next.remove(origin).is_none() {
            return Ok(false);
        }
        self.commit(next)?;
        Ok(true)
    }

    pub fn list(&self) -> Vec<SitePermissions> {
        self.entries
            .iter()
            .filter(|(_, kinds)| !kinds.is_empty())
            .map(|(origin, kinds)| SitePermissions {
                origin: origin.clone(),
                permissions: kinds
                    .iter()
                    .map(|(&kind, &decision)| SitePermissionEntry { kind, decision })
                    .collect(),
            })
            .collect()
    }

    fn commit(
        &mut self,
        next: BTreeMap<WebOrigin, BTreeMap<PermissionKind, PermissionDecision>>,
    ) -> Result<()> {
        let origins = next
            .iter()
            .map(|(origin, kinds)| {
                let encoded = kinds
                    .iter()
                    .map(|(kind, decision)| {
                        (kind.as_str().to_owned(), decision.as_str().to_owned())
                    })
                    .collect();
                (origin.as_str().to_owned(), encoded)
            })
            .collect();
        let encoded = serde_json::to_vec_pretty(&StoredFile {
            version: FORMAT_VERSION,
            origins,
        })
        .context("Could not encode site permissions.")?;
        crate::atomic_file::write(&self.path, encoded)
            .context("Could not save site permissions.")?;
        self.entries = next;
        Ok(())
    }
}

fn parse_stored(
    raw: &str,
) -> Option<BTreeMap<WebOrigin, BTreeMap<PermissionKind, PermissionDecision>>> {
    let parsed: StoredFile = serde_json::from_str(raw).ok()?;
    if parsed.version != FORMAT_VERSION {
        return None;
    }
    let mut entries: BTreeMap<WebOrigin, BTreeMap<PermissionKind, PermissionDecision>> =
        BTreeMap::new();
    for (origin_raw, kinds_raw) in parsed.origins {
        let Some(origin) = WebOrigin::parse(&origin_raw) else {
            continue;
        };
        let mut kinds = BTreeMap::new();
        for (kind_raw, decision_raw) in kinds_raw {
            if let (Some(kind), Some(decision)) = (
                PermissionKind::parse(&kind_raw),
                PermissionDecision::parse(&decision_raw),
            ) {
                kinds.insert(kind, decision);
            }
        }
        if !kinds.is_empty() {
            entries.entry(origin).or_default().extend(kinds);
        }
    }
    Some(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(raw: &str) -> WebOrigin {
        WebOrigin::parse(raw).expect("valid web origin")
    }

    #[test]
    fn missing_and_corrupt_files_load_as_empty_store() {
        let dir = tempfile::tempdir().unwrap();
        assert!(PermissionStore::load(dir.path()).list().is_empty());

        for garbage in ["{not json", r#"{"version": 99, "origins": {}}"#, "[]"] {
            std::fs::write(dir.path().join(FILE_NAME), garbage).unwrap();
            assert!(PermissionStore::load(dir.path()).list().is_empty());
        }
    }

    #[test]
    fn store_persists_normalizes_and_revokes_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = PermissionStore::load(dir.path());
        let meet = origin("HTTPS://Meet.Example.COM:443/room");
        assert_eq!(meet.as_str(), "https://meet.example.com");

        store
            .set_many(
                meet.clone(),
                PermissionRequestKind::CameraAndMicrophone.kinds(),
                PermissionDecision::Allow,
            )
            .unwrap();
        store
            .set(
                meet.clone(),
                PermissionKind::Notifications,
                PermissionDecision::Deny,
            )
            .unwrap();
        let local = origin("http://127.0.0.1:8080/test");
        store
            .set(
                local.clone(),
                PermissionKind::Geolocation,
                PermissionDecision::Allow,
            )
            .unwrap();

        let reloaded = PermissionStore::load(dir.path());
        assert_eq!(
            reloaded.decide_request(&meet, &PermissionRequestKind::CameraAndMicrophone),
            Some(PermissionDecision::Allow)
        );
        assert_eq!(
            reloaded.decide_request(&meet, &PermissionRequestKind::Notifications),
            Some(PermissionDecision::Deny)
        );
        assert_eq!(
            reloaded.decide_request(&meet, &PermissionRequestKind::Geolocation),
            None
        );
        assert_eq!(
            reloaded.decide_request(&meet, &PermissionRequestKind::Unknown),
            Some(PermissionDecision::Deny)
        );
        assert_eq!(
            reloaded.decide_request(
                &meet,
                &PermissionRequestKind::WebsiteDataAccess {
                    requesting_domain: "embed.example".into(),
                    current_domain: Some("meet.example.com".into()),
                }
            ),
            None
        );
        assert_eq!(
            reloaded.notification_origins(),
            (vec![], vec![meet.clone()])
        );
        assert_eq!(reloaded.list().len(), 2);

        let mut store = reloaded;
        assert!(store.revoke(&meet, PermissionKind::Camera).unwrap());
        assert_eq!(
            store.decide_request(&meet, &PermissionRequestKind::CameraAndMicrophone),
            None
        );
        assert_eq!(
            store.decide_request(&meet, &PermissionRequestKind::Microphone),
            Some(PermissionDecision::Allow)
        );
        assert!(!store.revoke(&meet, PermissionKind::Camera).unwrap());

        assert!(store.revoke_origin(&meet).unwrap());
        assert!(!store.revoke_origin(&meet).unwrap());
        let final_store = PermissionStore::load(dir.path());
        assert_eq!(final_store.list().len(), 1);
        assert_eq!(final_store.list()[0].origin, local);
    }

    #[test]
    fn compound_camera_and_microphone_denies_if_either_is_denied() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = PermissionStore::load(dir.path());
        let site = origin("https://call.example.org");
        store
            .set(
                site.clone(),
                PermissionKind::Camera,
                PermissionDecision::Allow,
            )
            .unwrap();
        assert_eq!(
            store.decide_request(&site, &PermissionRequestKind::CameraAndMicrophone),
            None
        );
        store
            .set(
                site.clone(),
                PermissionKind::Microphone,
                PermissionDecision::Deny,
            )
            .unwrap();
        assert_eq!(
            store.decide_request(&site, &PermissionRequestKind::CameraAndMicrophone),
            Some(PermissionDecision::Deny)
        );
    }

    #[test]
    fn load_skips_invalid_origins_and_unknown_kinds_without_losing_valid_entries() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE_NAME),
            r#"{
                "version": 1,
                "origins": {
                    "file:///etc/passwd": { "camera": "allow" },
                    "about:blank": { "notifications": "allow" },
                    "HTTPS://Example.ORG:443/ignored": {
                        "geolocation": "allow",
                        "future-kind": "allow",
                        "camera": "maybe"
                    }
                }
            }"#,
        )
        .unwrap();
        let store = PermissionStore::load(dir.path());
        let listed = store.list();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].origin.as_str(), "https://example.org");
        assert_eq!(
            listed[0].permissions,
            vec![SitePermissionEntry {
                kind: PermissionKind::Geolocation,
                decision: PermissionDecision::Allow,
            }]
        );
    }

    #[test]
    fn failed_write_leaves_in_memory_store_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = PermissionStore::load(dir.path());
        std::fs::create_dir(dir.path().join("permissions.tmp")).unwrap();
        assert!(store
            .set(
                origin("https://example.org"),
                PermissionKind::Camera,
                PermissionDecision::Allow
            )
            .is_err());
        assert!(store.list().is_empty());
    }

    #[test]
    fn display_origin_hides_https_and_keeps_http() {
        assert_eq!(
            display_origin(&origin("https://meet.example.com/room")),
            "meet.example.com"
        );
        assert_eq!(
            display_origin(&origin("http://127.0.0.1:8080/page")),
            "http://127.0.0.1:8080"
        );
    }
}
