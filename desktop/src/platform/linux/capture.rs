mod devices;
mod settings;

use canopy::{
    address::WebOrigin,
    permissions::{PermissionKind, PermissionPrompt},
};
use devices::Devices;
use gpui::AppContext;
use settings::Settings;
use std::{
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::{net::UnixDatagram, process::CommandExt},
    },
    process::{Child, Command, Stdio},
    thread,
};
use url::Url;

const HELPER_FD: libc::c_int = 5;
const MAX_VIDEO_BYTES: usize = 1280 * 720 * 3 / 2;

pub(crate) struct Capture {
    socket: UnixDatagram,
    hd: bool,
    devices: Devices,
    grant: Option<Grant>,
    active: Vec<Source>,
}

struct Grant {
    document: u32,
    prompt: PermissionPrompt,
    settings: Option<String>,
}

struct Source {
    document: u32,
    id: u64,
    origin: WebOrigin,
    kind: PermissionKind,
    child: Child,
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Capture {
    pub fn attach(command: &mut Command) -> io::Result<Self> {
        let (socket, helper) = UnixDatagram::pair()?;
        socket.set_nonblocking(true)?;
        let mut size = (MAX_VIDEO_BYTES * 3) as libc::c_int;
        let mut len = size_of_val(&size) as libc::socklen_t;
        // SAFETY: size and len live through both socket calls. pre_exec owns helper.
        unsafe {
            if libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_SNDBUF,
                std::ptr::from_ref(&size).cast(),
                len,
            ) < 0
                || libc::getsockopt(
                    socket.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_SNDBUF,
                    std::ptr::from_mut(&mut size).cast(),
                    &mut len,
                ) < 0
            {
                return Err(io::Error::last_os_error());
            }
            command.pre_exec(move || {
                let fd = helper.as_raw_fd();
                let result = if fd == HELPER_FD {
                    libc::fcntl(fd, libc::F_SETFD, 0)
                } else {
                    libc::dup2(fd, HELPER_FD)
                };
                if result < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok(Self {
            socket,
            // Linux caps SO_SNDBUF at the host limit. Each frame must fit in one datagram.
            hd: size as usize > MAX_VIDEO_BYTES + 1024,
            devices: Devices::default(),
            grant: None,
            active: Vec::new(),
        })
    }

    fn device_reply(
        &self,
        document: u32,
        site: &WebOrigin,
        id: u32,
        allowed: impl Fn(PermissionKind) -> bool,
    ) -> String {
        let inputs = self.devices.list(site, allowed);
        let data = serde_json::json!({"hd": self.hd, "inputs": inputs});
        format!("capture-devices {document} {} {id} {data}", site.as_str())
    }

    pub fn grant(&mut self, document: u32, prompt: &PermissionPrompt, settings: Option<String>) {
        if prompt
            .kind
            .kinds()
            .iter()
            .any(|k| matches!(k, PermissionKind::Camera | PermissionKind::Microphone))
        {
            self.grant = Some(Grant {
                document,
                prompt: prompt.clone(),
                settings,
            });
        }
    }

    pub fn finish(
        &mut self,
        id: u64,
        answered: bool,
        document: Option<u32>,
        location: Option<&Url>,
    ) -> io::Result<()> {
        let Some(Grant {
            document: approved,
            prompt,
            settings,
        }) = self.grant.take_if(|g| g.prompt.id == id)
        else {
            return Ok(());
        };
        if !answered {
            return Ok(());
        }
        if Some(approved) != document
            || location.and_then(WebOrigin::of).as_ref() != Some(&prompt.origin)
        {
            return Err(io::Error::other("The page changed before capture started."));
        }
        let json = settings.ok_or_else(|| io::Error::other("Missing capture settings."))?;
        let settings = Settings::parse(&json, prompt.kind.kinds(), self.hd)?;
        let mut sources = Vec::new();
        for &kind in prompt.kind.kinds() {
            if self.active.iter().any(|source| source.kind == kind) {
                return Err(io::Error::other("Device already in use."));
            }
            sources.push(Source::start(self, approved, &prompt, kind, &settings)?);
        }
        self.active.extend(sources);
        Ok(())
    }

    pub fn ended(&mut self, id: u64, kind: PermissionKind) -> bool {
        let before = self.active.len();
        self.active.retain(|s| s.id != id || s.kind != kind);
        before != self.active.len()
    }

    pub fn revoke(&mut self, site: &WebOrigin, kind: PermissionKind) {
        self.grant
            .take_if(|g| &g.prompt.origin == site && g.prompt.kind.kinds().contains(&kind));
        self.active.retain(|s| &s.origin != site || s.kind != kind);
    }

    pub fn in_use(&self, document: u32) -> bool {
        self.active.iter().any(|s| s.document == document)
    }

    pub fn end_document(&mut self, document: u32) {
        self.grant.take_if(|g| g.document == document);
        self.active.retain(|s| s.document != document);
    }

    pub fn stop(&mut self) {
        self.grant = None;
        self.active.clear();
    }

    pub fn label(&self, current: Option<u32>) -> Option<String> {
        let first = self.active.first()?;
        let label = match self.active.as_slice() {
            [_] if first.kind == PermissionKind::Camera => "Stop camera",
            [_] => "Stop mic",
            _ => "Stop camera + mic",
        };
        Some(
            if self.active.iter().any(|s| s.document != first.document) {
                format!("{label} on 2 pages")
            } else if current != Some(first.document) {
                format!("{label} · {}", first.origin.as_str())
            } else {
                label.to_owned()
            },
        )
    }
}

impl crate::app::Shell {
    pub(crate) fn capture_devices(
        &mut self,
        document: u32,
        origin: String,
        id: u32,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(site) = self.desktop_origin(document, &origin) else {
            return;
        };
        let reply = move |shell: &mut Self| {
            if shell.desktop_origin(document, &origin).is_none() {
                return;
            }
            if shell.document != Some(document) && !shell.capture.in_use(document) {
                return;
            }
            shell
                .page
                .send(shell.capture.device_reply(document, &site, id, |kind| {
                    shell.permissions.allowed(document, &site, kind)
                }));
        };
        if self.is_private() || self.document != Some(document) || !self.capture.devices.stale() {
            return reply(self);
        }
        let generation = self.page.generation;
        let discovery = cx.background_spawn(async { devices::discover() });
        cx.spawn(async move |this, cx| {
            let entries = discovery.await;
            let _ = this.update(cx, |shell, _| {
                if shell.page.generation != generation {
                    return;
                }
                shell.capture.devices.replace(entries);
                reply(shell);
            });
        })
        .detach();
    }
}

impl Source {
    fn start(
        capture: &Capture,
        document: u32,
        prompt: &PermissionPrompt,
        kind: PermissionKind,
        settings: &Settings,
    ) -> io::Result<Self> {
        let socket = capture.socket.try_clone()?;
        let (tag, bytes, child) = settings.open(&capture.devices, &prompt.origin, kind)?;
        let mut source = Self {
            document,
            id: prompt.id,
            origin: prompt.origin.clone(),
            kind,
            child,
        };
        let mut output = source.child.stdout.take().unwrap();
        let mut packet = vec![0u8; 5 + bytes];
        packet[..4].copy_from_slice(&(prompt.id as u32).to_le_bytes());
        packet[4] = tag;
        thread::Builder::new()
            .name(kind.as_str().into())
            .spawn(move || {
                while output.read_exact(&mut packet[5..]).is_ok() {
                    if let Err(e) = socket.send(&packet)
                        && e.kind() != io::ErrorKind::WouldBlock
                    {
                        break;
                    }
                }
                let _ = socket.send(&packet[..5]);
            })?;
        Ok(source)
    }
}

fn device_process(command: &mut Command) -> io::Result<Child> {
    owned_process(command.stdin(Stdio::null()))
}

pub(super) fn owned_process(command: &mut Command) -> io::Result<Child> {
    let parent = std::process::id();
    // SAFETY: prctl and getppid take no pointers and run before exec, including on host failure.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() as u32 != parent {
                return Err(io::Error::from_raw_os_error(libc::ECANCELED));
            }
            Ok(())
        });
    }
    command.stdout(Stdio::piped()).spawn().map_err(|error| {
        let program = command.get_program().to_string_lossy();
        io::Error::new(error.kind(), format!("Could not run {program}. {error}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use canopy::permissions::PermissionRequestKind as Kind;
    use canopy_desktop::page::{Event, Page};
    use std::time::{Duration, Instant};

    fn prompt(id: u64, site: &str, kind: Kind) -> PermissionPrompt {
        PermissionPrompt {
            id,
            origin: WebOrigin::parse(site).unwrap(),
            kind,
        }
    }

    #[test]
    fn stale_or_cancelled_grants_cannot_open_a_device() -> io::Result<()> {
        let mut command = Command::new("true");
        let mut capture = Capture::attach(&mut command)?;
        let site = "https://meet.example:8443";
        let url = Url::parse(site).unwrap();
        let other = Url::parse("https://meet.example").unwrap();
        let request = prompt(1, site, Kind::CameraAndMicrophone);
        capture.grant(4, &request, None);
        capture.finish(1, false, Some(4), Some(&url))?;
        capture.finish(1, true, Some(4), Some(&url))?;
        assert!(capture.label(None).is_none());
        for (doc, current) in [(None, &url), (Some(5), &url), (Some(4), &other)] {
            capture.grant(4, &request, None);
            assert!(capture.finish(1, true, doc, Some(current)).is_err());
            assert!(capture.label(None).is_none());
        }
        capture.grant(4, &request, None);
        capture.revoke(&request.origin, PermissionKind::Microphone);
        capture.finish(1, true, Some(4), Some(&url))?;
        assert!(capture.label(None).is_none());
        Ok(())
    }

    struct Helper {
        page: Page,
        capture: Capture,
        url: Url,
        _profile: tempfile::TempDir,
        _frames: canopy_desktop::page::Frames,
    }

    impl Helper {
        fn new(site: &str) -> anyhow::Result<Self> {
            let profile = tempfile::tempdir()?;
            let url = Url::parse(site)?;
            let mut command = Command::new("cef/helper");
            command
                .arg("--canopy")
                .env("CANOPY_WEB_DIR", profile.path());
            let blocker =
                canopy::blocking::MobileBlocking::open_with_sources(profile.path(), vec![]).blocker;
            crate::app::platform::filter::attach(&mut command, blocker)?;
            let mut capture = Capture::attach(&mut command)?;
            capture.devices.replace(devices::discover());
            let (page, _frames) = Page::spawn(command)?;
            Ok(Self {
                page,
                capture,
                url,
                _profile: profile,
                _frames,
            })
        }

        fn wait_for(&mut self, name: &str, matches: impl Fn(&Event) -> bool) -> Event {
            let start = Instant::now();
            let mut observed = vec![];
            loop {
                while let Ok(event) = self.page.events.try_recv() {
                    if let Event::CaptureDevices {
                        document,
                        origin,
                        id,
                    } = event
                    {
                        let site = WebOrigin::of(&self.url).unwrap();
                        assert_eq!(site.as_str(), origin);
                        self.page
                            .send(self.capture.device_reply(document, &site, id, |kind| {
                                self.capture
                                    .active
                                    .iter()
                                    .any(|s| s.kind == kind && s.origin == site)
                            }));
                        continue;
                    }
                    if matches(&event) {
                        return event;
                    }
                    observed.push(event);
                }
                assert!(
                    start.elapsed() < Duration::from_secs(8),
                    "missing {name}, saw {observed:?}"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }

        fn request(&mut self, expected: Kind) -> (u64, u32, Option<String>) {
            let Event::Permission {
                id,
                document,
                origin,
                kind,
                capture,
            } = self.wait_for("prompt", |e| matches!(e, Event::Permission { .. }))
            else {
                unreachable!()
            };
            assert_eq!(WebOrigin::of(&self.url).unwrap().as_str(), origin);
            assert_eq!(kind, expected.as_str());
            (id, document, capture)
        }

        fn allow(&mut self, kind: Kind) -> io::Result<()> {
            let (id, document, capture) = self.request(kind.clone());
            let request = prompt(id, self.url.as_str(), kind);
            self.capture.grant(document, &request, capture);
            self.page.send(format!(
                "permission {id} {document} {} once allow",
                request.origin.as_str()
            ));
            let e = self.wait_for("answer", |e| matches!(e, Event::PermissionEnd { .. }));
            assert_eq!(e, Event::PermissionEnd { id, answered: true });
            self.capture
                .finish(id, true, Some(document), Some(&self.url))
        }

        fn allow_default(&mut self, kind: Kind) -> io::Result<()> {
            let x = match kind {
                Kind::Camera => 60,
                Kind::Microphone => 90,
                _ => 30,
            };
            self.page.send(format!("click {x} 30"));
            self.allow(kind)?;
            self.wait_for(
                "sampled tracks",
                |e| matches!(e, Event::Title {title,..} if title == "red and audible" || title == "one track"),
            );
            Ok(())
        }

        fn next_end(&mut self, failure: bool) -> PermissionKind {
            let Event::CaptureEnd { id, kind, failed } =
                self.wait_for("capture end", |e| matches!(e, Event::CaptureEnd { .. }))
            else {
                unreachable!()
            };
            assert_eq!(failure, failed);
            assert!(self.capture.ended(id, kind));
            kind
        }
    }

    #[test]
    #[ignore = "requires cef/build, bubblewrap and ffmpeg with lavfi"]
    fn real_page_falls_back_to_a_supported_size_and_default_input() -> anyhow::Result<()> {
        for hd in [false, true] {
            let site = crate::app::test_page::serve(
                br#"<link rel="icon" href="data:,">
<script>
navigator.mediaDevices.getUserMedia({video: {
    deviceId: {ideal: 'unknown'}, width: {ideal: 1920}, height: {ideal: 1080}
}}).then(async stream => {
    const [track] = stream.getTracks();
    const reader = new MediaStreamTrackProcessor({track}).readable.getReader();
    const {value} = await reader.read();
    document.title = track.label + ' ' + value.displayWidth + 'x' + value.displayHeight;
    value.close();
    track.stop();
}).catch(e => document.title = e.toString());
</script>"#,
            )?;
            let mut host = Helper::new(&site)?;
            host.capture.hd &= hd;
            host.page.send(format!("load 1 {site}"));
            host.allow(Kind::Camera)?;
            let expected = if host.capture.hd {
                "Red camera 1280x720"
            } else {
                "Red camera 640x360"
            };
            host.wait_for(
                expected,
                |e| matches!(e, Event::Title {title,..} if title == expected),
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires cef/build, bubblewrap and ffmpeg with lavfi"]
    fn real_page_selects_devices_and_formats() -> anyhow::Result<()> {
        let site = crate::app::test_page::serve(include_bytes!("capture/devices.html"))?;
        let mut host = Helper::new(&site)?;
        host.page.send(format!("load 1 {site}"));
        host.allow(Kind::Camera)?;
        host.allow(Kind::Microphone)?;
        host.wait_for(
            "selected inputs",
            |e| matches!(e, Event::Title {title,..} if title == "blue and high"),
        );
        host.page.send("click 30 30".into());
        assert_ne!(host.next_end(false), host.next_end(false));
        assert!(host.capture.label(None).is_none());
        Ok(())
    }

    #[test]
    #[ignore = "requires cef/build, bubblewrap and ffmpeg with lavfi"]
    fn real_page_reads_simulated_camera_and_mic() -> anyhow::Result<()> {
        let site = crate::app::test_page::serve(
            br#"<link rel="icon" href="data:,">
<script>
let stream;
async function sample(track) {
    const reader = new MediaStreamTrackProcessor({track}).readable.getReader();
    const {value} = await reader.read();
    try {
        if (track.kind === 'video') {
            const c = new OffscreenCanvas(1, 1).getContext('2d');
            c.drawImage(value, 320, 180, 1, 1, 0, 0, 1, 1);
            const [r, g, b] = c.getImageData(0, 0, 1, 1).data;
            if (r < 220 || g > 20 || b > 20) throw Error('bad pixel ' + [r, g, b]);
        } else {
            const pcm = new Float32Array(value.numberOfFrames);
            value.copyTo(pcm, {planeIndex: 0, format: 'f32-planar'});
            if (Math.max(...pcm) < 0.1 || Math.min(...pcm) > -0.1) throw Error('silent mic');
            const warmup = performance.now() + 600;
            while (performance.now() < warmup) (await reader.read()).value.close();
            const start = performance.now();
            let samples = 0;
            while (performance.now() - start < 1000) {
                const {value: packet} = await reader.read();
                samples += packet.numberOfFrames;
                packet.close();
            }
            const rate = samples * 1000 / (performance.now() - start);
            if (rate < 45000 || rate > 51000) throw Error('mic samples per second ' + rate);
        }
    } finally { value.close(); reader.releaseLock(); }
}
window.onclick = async event => {
    try {
        if (stream?.active) {
            stream.getAudioTracks()[0].stop();
            return;
        }
        document.title = 'requesting';
        const video = event.clientX !== 90, audio = event.clientX !== 60;
        stream = await navigator.mediaDevices.getUserMedia({video, audio});
        if (stream.getVideoTracks().length !== +video || stream.getAudioTracks().length !== +audio)
            throw Error('unexpected tracks');
        await Promise.all(stream.getTracks().map(sample));
        for (const track of stream.getTracks())
            track.onended = () => document.title = track.kind + ' ended';
        document.title = video && audio ? 'red and audible' : 'one track';
    } catch (e) { document.title = e.name + ' ' + e.message; }
};
document.title = 'ready';
</script>"#,
        )?;
        let mut host = Helper::new(&site)?;
        host.page.send("logins on".into());
        host.page.send(format!("load 1 {site}"));
        host.wait_for(
            "ready",
            |e| matches!(e, Event::Title {title,..} if title == "ready"),
        );
        host.page.send("click 60 30".into());
        let (id, document, _) = host.request(Kind::Camera);
        host.page.send(format!(
            "permission {id} {document} https://other.example allow"
        ));
        host.page.send(format!("permission {id} cancel"));
        assert_eq!(
            host.wait_for("cancel", |e| matches!(e, Event::PermissionEnd { .. })),
            Event::PermissionEnd {
                id,
                answered: false
            }
        );
        host.wait_for(
            "cancelled",
            |e| matches!(e, Event::Title {title,..} if title.starts_with("NotAllowedError")),
        );
        host.page.send("click 30 30".into());
        let (id, document, _) = host.request(Kind::CameraAndMicrophone);
        host.page
            .send(format!("permission {id} {document} {site} deny"));
        host.wait_for(
            "denied",
            |e| matches!(e, Event::Title {title,..} if title.starts_with("NotAllowedError")),
        );
        assert!(host.capture.label(None).is_none());
        host.allow_default(Kind::CameraAndMicrophone)?;
        host.page.send("click 30 30".into());
        assert_eq!(host.next_end(false), PermissionKind::Microphone);
        assert!(
            host.capture
                .label(None)
                .unwrap()
                .starts_with("Stop camera · ")
        );
        host.page.send(format!("revoke camera {site}"));
        assert_eq!(host.next_end(false), PermissionKind::Camera);
        host.wait_for(
            "ended",
            |e| matches!(e, Event::Title {title,..} if title == "video ended"),
        );
        assert!(host.capture.label(None).is_none());
        for kind in [Kind::Camera, Kind::Microphone] {
            let expected = kind.kinds()[0];
            host.allow_default(kind)?;
            assert_eq!(host.capture.active.len(), 1);
            host.capture.active[0].child.kill()?;
            assert_eq!(host.next_end(true), expected);
            host.wait_for(
                "device lost",
                |e| matches!(e, Event::Title {title,..} if title.ends_with(" ended")),
            );
        }
        host.allow_default(Kind::CameraAndMicrophone)?;
        host.page.send("blank".into());
        assert_ne!(host.next_end(false), host.next_end(false));
        assert!(host.capture.label(None).is_none());
        Ok(())
    }
}
