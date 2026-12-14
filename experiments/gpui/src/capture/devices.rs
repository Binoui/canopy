use super::*;
use serde_json::{Value, json};
use std::hash::{BuildHasher, RandomState};
use std::time::{Duration, Instant};

#[derive(Debug, Hash, PartialEq)]
pub(super) enum Input {
    Camera(u32),
    Pulse(String),
    PipeWire(u64),
    DefaultMic,
}

#[derive(Debug)]
pub(super) struct Device {
    pub input: Input,
    label: String,
}

impl Device {
    fn new(input: Input, label: &str) -> Self {
        let label = label.trim();
        let label = if label.is_empty() || label.contains("/dev/") {
            match input {
                Input::Camera(_) => "Camera",
                _ => "Microphone",
            }
        } else {
            label
        };
        Self {
            input,
            label: label.chars().take(128).collect(),
        }
    }

    fn kind(&self) -> PermissionKind {
        match self.input {
            Input::Camera(_) => PermissionKind::Camera,
            _ => PermissionKind::Microphone,
        }
    }
}

#[derive(Default)]
pub(super) struct Devices {
    salt: RandomState,
    entries: Vec<Device>,
    refreshed: Option<Instant>,
}

impl Devices {
    pub fn stale(&self) -> bool {
        self.refreshed
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
    }

    pub fn replace(&mut self, entries: Vec<Device>) {
        self.entries = entries;
        self.refreshed = Some(Instant::now());
    }

    fn id(&self, site: &WebOrigin, device: &Device) -> String {
        format!("{:016x}", self.salt.hash_one((site, &device.input)))
    }

    pub fn list(&self, site: &WebOrigin, allowed: impl Fn(PermissionKind) -> bool) -> Value {
        Value::Array(self.entries.iter().map(|device| {
            let kind = device.kind();
            json!({
                "kind": if kind == PermissionKind::Camera { "videoinput" } else { "audioinput" },
                "deviceId": self.id(site, device),
                "label": if allowed(kind) { &device.label } else { "" },
                "groupId": "",
            })
        }).collect())
    }

    pub fn resolve(&self, site: &WebOrigin, kind: PermissionKind, id: &str) -> io::Result<&Input> {
        self.entries
            .iter()
            .find(|device| device.kind() == kind && self.id(site, device) == id)
            .map(|device| &device.input)
            .ok_or_else(|| io::Error::other("The selected input is unavailable."))
    }
}

fn cameras(database: &str) -> Vec<Device> {
    let mut nodes = std::collections::BTreeMap::new();
    for device in database.split("\n\n") {
        let field = |key| device.lines().find_map(|line| line.strip_prefix(key));
        if !field("E: ID_V4L_CAPABILITIES=")
            .is_some_and(|caps| caps.split(':').any(|cap| cap == "capture"))
        {
            continue;
        }
        if let Some(node) = field("E: DEVNAME=/dev/video").and_then(|n| n.parse::<u32>().ok()) {
            let name = field("E: ID_V4L_PRODUCT=")
                .or_else(|| field("E: ID_MODEL="))
                .unwrap_or("");
            nodes.insert(node, Device::new(Input::Camera(node), name));
        }
    }
    nodes.into_values().collect()
}

fn pulse_sources(sources: &[Value], default: &str) -> Vec<Device> {
    let mut devices: Vec<_> = sources
        .iter()
        .filter_map(|source| {
            let name = source["name"].as_str()?;
            if name.is_empty()
                || name.len() > 255
                || name.ends_with(".monitor")
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                || source["properties"]["device.class"] == "monitor"
                || !(source["monitor_of_sink"].is_null()
                    || source["monitor_of_sink"] == "n/a"
                    || source["monitor_of_sink"] == u32::MAX)
            {
                return None;
            }
            Some(Device::new(
                Input::Pulse(name.into()),
                source["description"].as_str().unwrap_or(""),
            ))
        })
        .collect();
    devices.sort_by_key(|device| !matches!(&device.input, Input::Pulse(name) if name == default));
    devices
}

fn pipewire_sources(nodes: &[Value]) -> Vec<Device> {
    let default = nodes
        .iter()
        .filter_map(|node| node["metadata"].as_array())
        .flatten()
        .find(|entry| entry["key"] == "default.audio.source")
        .and_then(|entry| entry["value"]["name"].as_str());
    let mut devices = Vec::new();
    for node in nodes {
        let props = &node["info"]["props"];
        if node["type"] != "PipeWire:Interface:Node" || props["media.class"] != "Audio/Source" {
            continue;
        }
        let Some(serial) = props["object.serial"].as_u64() else {
            continue;
        };
        let device = Device::new(
            Input::PipeWire(serial),
            props["node.description"].as_str().unwrap_or(""),
        );
        if default.is_some() && props["node.name"].as_str() == default {
            devices.insert(0, device);
        } else {
            devices.push(device);
        }
    }
    devices
}

#[cfg(not(test))]
pub(super) fn discover() -> Vec<Device> {
    let read = |program: &str, args: &[&str]| {
        let output = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let mut devices = match read(
        "udevadm",
        &["info", "--export-db", "--subsystem-match=video4linux"],
    ) {
        Some(database) => cameras(&database),
        None => vec![Device::new(Input::Camera(0), "")],
    };
    let list =
        |program, args: &[&str]| serde_json::from_str::<Vec<Value>>(&read(program, args)?).ok();
    let microphones = if let Some(sources) = list("pactl", &["-f", "json", "list", "sources"]) {
        let default = read("pactl", &["get-default-source"]).unwrap_or_default();
        pulse_sources(&sources, default.trim())
    } else if let Some(nodes) = list("pw-dump", &[]) {
        pipewire_sources(&nodes)
    } else {
        vec![Device::new(Input::DefaultMic, "Default microphone")]
    };
    devices.extend(microphones);
    devices
}

#[cfg(test)]
pub(super) fn discover() -> Vec<Device> {
    vec![
        Device::new(Input::Camera(2), "Red camera"),
        Device::new(Input::Camera(12), "Blue camera"),
        Device::new(Input::DefaultMic, "Low tone"),
        Device::new(Input::Pulse("high".into()), "High tone"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_capture_nodes_and_microphones_are_selectable() {
        let db = "E: DEVNAME=/dev/video0\nE: ID_V4L_CAPABILITIES=:metadata:\n\n\
                  E: DEVNAME=/dev/video12\nE: ID_V4L_CAPABILITIES=:capture:\n\n\
                  E: DEVNAME=/dev/video2\nE: ID_V4L_CAPABILITIES=:capture::tuner:\n\n\
                  E: DEVNAME=/dev/video0/../other\nE: ID_V4L_CAPABILITIES=:capture:";
        let cameras = cameras(db);
        assert_eq!(cameras.len(), 2);
        assert_eq!(cameras[0].input, Input::Camera(2));
        assert_eq!(cameras[1].input, Input::Camera(12));

        let sources = pulse_sources(
            &[
                json!({"name":"output.monitor"}),
                json!({"name":"loop", "monitor_of_sink":"output"}),
                json!({"name":"usb_sound", "monitor_of_sink":"n/a"}),
                json!({"name":"another", "description":"Second mic"}),
                json!({"name":"--device=/tmp/file"}),
            ],
            "another",
        );
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].label, "Second mic");
        let nodes = pipewire_sources(&[
            json!({"type":"PipeWire:Interface:Node", "info":{"props":{"media.class":"Audio/Sink","object.serial":5}}}),
            json!({"type":"PipeWire:Interface:Node", "info":{"props":{"media.class":"Audio/Source","object.serial":7}}}),
            json!({"type":"PipeWire:Interface:Node", "info":{"props":{"media.class":"Audio/Source","object.serial":9,"node.name":"preferred"}}}),
            json!({"metadata":[{"key":"default.audio.source","value":{"name":"preferred"}}]}),
        ]);
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].input, Input::PipeWire(9));
    }

    #[test]
    fn ids_are_stable_across_refreshes_but_bound_to_origin_and_kind() {
        let mut devices = Devices::default();
        devices.replace(discover());
        let a = WebOrigin::parse("https://call.example").unwrap();
        let b = WebOrigin::parse("https://call.example:8443").unwrap();
        let before = devices.list(&a, |_| false);
        let id = before[1]["deviceId"].as_str().unwrap();
        assert_eq!(before[1]["label"], "");
        devices.replace(discover());
        let allowed = devices.list(&a, |kind| kind == PermissionKind::Camera);
        assert_eq!(allowed[1]["deviceId"], id);
        assert_eq!(allowed[1]["label"], "Blue camera");
        assert_eq!(allowed[3]["label"], "");
        assert_ne!(devices.list(&b, |_| true)[1]["deviceId"], id);
        assert_eq!(
            devices.resolve(&a, PermissionKind::Camera, id).unwrap(),
            &Input::Camera(12)
        );
        assert!(devices.resolve(&b, PermissionKind::Camera, id).is_err());
        assert!(devices.resolve(&a, PermissionKind::Microphone, id).is_err());
        for raw in ["/dev/video12", "--input=other", "12"] {
            assert!(devices.resolve(&a, PermissionKind::Camera, raw).is_err());
        }
    }
}
