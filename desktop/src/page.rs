#[cfg(target_os = "linux")]
mod gpu;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Page {
    child: Child,
    #[cfg(target_os = "linux")]
    _display: Option<gpu::Display>,
    pub events: async_channel::Receiver<Event>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    WpeShm,
    WpeDmaBuf,
    CefPaint,
    CefTexture,
    Servo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameKind {
    Page,
    Popup,
    DevTools,
    Widget {
        id: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
}

pub struct Update {
    pub image: Arc<RenderImage>,
    pub size: (u32, u32),
    pub source: Source,
    pub origin: Option<String>,
    pub document: Option<u32>,
    pub kind: FrameKind,
    pub read_us: u32,
    pub started_us: u64,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Favicon {
    width: u32,
    height: u32,
    bgra: String,
}

impl Favicon {
    pub fn image(&self) -> Option<Arc<RenderImage>> {
        if !(1..=64).contains(&self.width) || !(1..=64).contains(&self.height) {
            return None;
        }
        let mut pixels = RgbaImage::new(self.width, self.height);
        if BASE64_STANDARD.decode_slice(&self.bgra, &mut pixels).ok()? != pixels.len() {
            return None;
        }
        Some(Arc::new(RenderImage::new([Frame::new(pixels)])))
    }
}

#[derive(Debug, Default, serde::Deserialize, PartialEq)]
pub struct MenuTarget {
    pub link: String,
    pub image: String,
    pub selection: bool,
    pub editable: bool,
}

#[derive(Debug, serde::Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum DesktopRequest {
    Notify {
        title: String,
        body: String,
        tag: String,
    },
    Close,
    Locate {
        precise: bool,
    },
    Clear,
}

#[derive(Debug, serde::Deserialize, PartialEq)]
pub struct FormEntry {
    pub key: String,
    pub value: String,
}

#[derive(Debug, serde::Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum FormAction {
    Password {
        ticket: String,
        rect: [f32; 4],
    },
    Query {
        ticket: String,
        key: String,
        prefix: String,
        rect: [f32; 4],
        parts: Vec<String>,
    },
    Hide,
    Remember {
        entries: Vec<FormEntry>,
    },
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Deserialize)]
pub struct EntryId(pub u32);

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct HistorySnapshot {
    pub entries: Vec<EntryId>,
    pub index: usize,
    #[serde(default)]
    pub get: bool,
    pub post: bool,
    pub traversal: bool,
    pub submission: bool,
    #[serde(default)]
    pub named_target_reuse: bool,
}

impl HistorySnapshot {
    pub fn current(&self) -> Option<EntryId> {
        self.entries.get(self.index).copied()
    }
}

#[derive(Debug, serde::Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt { default: String },
    Leave { action: Leaving },
}

#[derive(Clone, Copy, Debug, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Leaving {
    Leave,
    Reload,
    Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkDestination {
    #[default]
    Later,
    Child,
    Window,
}

#[derive(Debug, serde::Deserialize, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum DownloadState {
    Progress {
        #[serde(deserialize_with = "decimal")]
        received: u64,
        #[serde(deserialize_with = "decimal")]
        total: u64,
    },
    Complete {
        #[serde(deserialize_with = "decimal")]
        received: u64,
    },
    Canceled,
    Interrupted,
}

// CEF dictionary integers are signed 32-bit. Keep counts and unsigned IDs exact.
fn decimal<'de, D, T>(input: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let value: String = serde::Deserialize::deserialize(input)?;
    value.parse().map_err(serde::de::Error::custom)
}

#[derive(Clone, Copy, Debug, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum AuthOwner {
    Request(u32),
    Document(u32),
}

#[derive(Debug, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum DragOutcome {
    Dropped,
    Unconfirmed,
    Rejected,
    Cancelled,
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PasskeyOperation {
    Create,
    Get,
}

#[derive(Debug, serde::Deserialize, PartialEq)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum Event {
    Loaded {
        document: u32,
    },
    PageText {
        document: u32,
        request: u32,
        capture: serde_json::Value,
    },
    Text {
        document: u32,
        request: u32,
        text: String,
    },
    Cleared {
        request: u32,
        success: bool,
    },
    Cookies {
        request: u32,
        success: bool,
    },
    Fullscreen {
        document: u32,
        fullscreen: bool,
    },
    Desktop {
        document: u32,
        origin: String,
        id: u32,
        #[serde(flatten)]
        request: DesktopRequest,
    },
    DesktopEnd {
        document: u32,
    },
    CaptureDevices {
        document: u32,
        origin: String,
        id: u32,
    },
    Permission {
        document: u32,
        id: u64,
        origin: String,
        kind: String,
        capture: Option<String>,
    },
    PermissionEnd {
        id: u64,
        answered: bool,
    },
    CaptureEnd {
        id: u64,
        kind: canopy::permissions::PermissionKind,
        failed: bool,
    },
    PlayerClosed {
        document: u32,
    },
    Audio {
        document: u32,
        playing: bool,
    },
    Cursor {
        document: u32,
        hand: bool,
    },
    Auth {
        id: u32,
        #[serde(flatten)]
        owner: AuthOwner,
        host: String,
        port: u16,
        proxy: bool,
    },
    AuthEnd {
        id: u32,
    },
    PreloadAuth {
        request: u32,
    },
    Dialog {
        document: u32,
        id: u32,
        origin: String,
        message: String,
        #[serde(flatten)]
        kind: DialogKind,
    },
    Closable {
        request: u32,
    },
    DialogEnd {
        document: u32,
        id: u32,
    },
    WidgetEnd {
        document: u32,
        id: u32,
    },
    ChooseFiles {
        document: u32,
        id: u32,
        multiple: bool,
    },
    Print {
        document: u32,
        id: u32,
        selection: bool,
    },
    PrintFile {
        document: u32,
        id: u32,
    },
    PrintEnd {
        document: u32,
        id: u32,
        failed: bool,
    },
    Passkey {
        document: u32,
        id: u32,
        origin: String,
        operation: PasskeyOperation,
        options: String,
    },
    PasskeyApproved {
        document: u32,
        id: u32,
    },
    PasskeyEnd {
        document: u32,
        id: u32,
    },
    Share {
        document: u32,
        origin: String,
        id: u32,
        limits: String,
    },
    ShareEnd {
        document: u32,
        id: u32,
        failed: bool,
    },
    Download {
        #[serde(deserialize_with = "decimal")]
        id: u32,
        name: String,
        url: Option<String>,
    },
    DownloadUpdate {
        #[serde(deserialize_with = "decimal")]
        id: u32,
        #[serde(flatten)]
        state: DownloadState,
    },
    Form {
        document: u32,
        origin: String,
        #[serde(flatten)]
        action: FormAction,
    },
    Fields {
        document: u32,
        origin: String,
        username: bool,
        password: bool,
        asks: bool,
    },
    Sent {
        document: u32,
        origin: String,
        username: String,
        #[serde(deserialize_with = "secret")]
        password: canopy::secret::Secret,
    },
    Filled {
        document: u32,
        origin: String,
        success: bool,
    },
    Editor {
        document: u32,
        x: Option<i32>,
        y: Option<i32>,
        height: Option<i32>,
    },
    Composition {
        document: u32,
        bounds: Vec<[i32; 4]>,
    },
    Clipboard {
        document: u32,
        request: u32,
        revision: u32,
        text: String,
    },
    PageCopy {
        document: u32,
        origin: String,
        text: String,
    },
    DevTools {
        request: u32,
        target: u32,
        frontend: u32,
    },
    Popup {
        document: u32,
        print_source: Option<u32>,
        url: String,
        width: u32,
        height: u32,
    },
    DragStart {
        document: u32,
        id: u32,
        url: Option<String>,
    },
    DragReady {
        document: u32,
        id: u32,
    },
    DragEnd {
        document: u32,
        id: u32,
        outcome: DragOutcome,
        #[serde(default)]
        files: bool,
    },
    FormTab {
        document: u32,
        request: u32,
        url: String,
    },
    Queue {
        document: u32,
        url: String,
        #[serde(default)]
        destination: LinkDestination,
        #[serde(default)]
        text: String,
    },
    Picture {
        document: u32,
        jpeg: String,
    },
    Selected {
        request: u32,
        document: u32,
        url: String,
    },
    Scroll {
        document: u32,
        y: i64,
    },
    Menu {
        document: u32,
        x: i32,
        y: i32,
        #[serde(flatten)]
        target: MenuTarget,
    },
    Matches {
        document: u32,
        active: u32,
        count: u32,
    },
    Commit {
        request: u32,
        previous: u32,
        document: u32,
        url: String,
        #[serde(flatten)]
        history: HistorySnapshot,
    },
    Favicon {
        document: u32,
        #[serde(flatten)]
        icon: Favicon,
    },
    Title {
        document: u32,
        title: String,
    },
    Awake {
        document: u32,
        token: u32,
    },
    Crashed {
        document: u32,
        request: u32,
    },
    Released {
        document: u32,
    },
    Closed {
        document: u32,
    },
    Browsing {
        document: u32,
    },
    BlockedPost {
        document: u32,
        entry: EntryId,
    },
    Failed {
        request: u32,
        document: u32,
        code: i32,
    },
}

fn secret<'de, D: serde::Deserializer<'de>>(input: D) -> Result<canopy::secret::Secret, D::Error> {
    serde::Deserialize::deserialize(input).map(canopy::secret::Secret::new)
}

enum Delivery {
    Texture(Arc<RenderImage>),
    Readback,
    Dropped,
}

pub const MAX_FRAME_WIDTH: u32 = 7680;
pub const MAX_FRAME_HEIGHT: u32 = 4320;
const MAX_FRAME_BYTES: u32 = MAX_FRAME_WIDTH * MAX_FRAME_HEIGHT * 4;

enum Record {
    Dropped,
    Frame(Update),
    Navigation(Event),
}

fn word(stream: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    stream.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

impl Record {
    #[cfg(test)]
    fn read(stream: &mut impl Read) -> io::Result<Self> {
        Self::read_with(stream, |_, _, _| Err(io::ErrorKind::InvalidData.into()))
    }

    fn read_with<R: Read>(
        stream: &mut R,
        texture: impl FnOnce(u32, u32, &mut R) -> io::Result<Delivery>,
    ) -> io::Result<Self> {
        let w = word(stream)?;
        let h = word(stream)?;
        if w == u32::MAX {
            const MAX_EVENT_BYTES: u32 = 2 * 1024 * 1024;
            const _: () = assert!(canopy::agent::TEXT_LIMIT * 6 + 1024 <= MAX_EVENT_BYTES as usize);
            if h > MAX_EVENT_BYTES {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "oversize event"));
            }
            let mut json = vec![0; h as usize];
            stream.read_exact(&mut json)?;
            let event = serde_json::from_slice(&json);
            json.fill(0);
            return event
                .map(Self::Navigation)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid page event"));
        }
        let kind = word(stream)?;
        let accelerated = matches!(kind, 0x102 | 0x106..=0x108);
        let kind = if accelerated { kind & !0x100 } else { kind };
        let read_us = word(stream)?;
        let source = match kind {
            0 => Source::WpeShm,
            1 => Source::WpeDmaBuf,
            2 | 5 => Source::CefPaint,
            6..=9 if read_us != 0 => Source::CefPaint,
            3 | 4 => Source::Servo,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unknown frame source",
                ));
            }
        };
        if !(1..=MAX_FRAME_WIDTH).contains(&w)
            || !(1..=MAX_FRAME_HEIGHT).contains(&h)
            || (kind == 9 && w * h > 3840 * 2160)
            || w.checked_mul(h)
                .and_then(|pixels| pixels.checked_mul(4))
                .is_none_or(|bytes| bytes > MAX_FRAME_BYTES)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid frame header",
            ));
        }
        let mut stamp = [0; 8];
        stream.read_exact(&mut stamp)?;
        // Keep the origin with the frame when the queue drops older images.
        let origin = if matches!(kind, 4 | 5) {
            let mut size = [0; 2];
            stream.read_exact(&mut size)?;
            let mut bytes = vec![0; u16::from_le_bytes(size) as usize];
            stream.read_exact(&mut bytes)?;
            Some(
                String::from_utf8(bytes)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?,
            )
        } else {
            None
        };
        let frame_kind = match kind {
            6 => FrameKind::Popup,
            9 => FrameKind::DevTools,
            8 => {
                let id = word(stream)?;
                let x = word(stream)? as i32;
                let y = word(stream)? as i32;
                let width = word(stream)?;
                let height = word(stream)?;
                if id == 0 || width == 0 || height == 0 {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid widget"));
                }
                FrameKind::Widget {
                    id,
                    x,
                    y,
                    width,
                    height,
                }
            }
            _ => FrameKind::Page,
        };
        let delivery = if accelerated {
            texture(w, h, stream)?
        } else {
            Delivery::Readback
        };
        let (image, source) = match delivery {
            Delivery::Dropped => return Ok(Self::Dropped),
            Delivery::Texture(image) => (image, Source::CefTexture),
            Delivery::Readback => {
                let mut bgra = RgbaImage::new(w, h);
                stream.read_exact(&mut bgra)?;
                (Arc::new(RenderImage::new([Frame::new(bgra)])), source)
            }
        };
        Ok(Self::Frame(Update {
            image,
            size: (w, h),
            source,
            origin,
            document: matches!(kind, 6..=9).then_some(read_us),
            kind: frame_kind,
            read_us: if matches!(kind, 6..=9) { 0 } else { read_us },
            started_us: u64::from_le_bytes(stamp),
        }))
    }
}

#[derive(Default)]
struct PendingFrames(VecDeque<Update>);

const FRAME_SLOTS: usize = 6;

impl PendingFrames {
    fn push(&mut self, frame: Update) -> bool {
        if let Some(slot) = self.0.iter_mut().find(|f| {
            (f.document == frame.document || frame.kind == FrameKind::DevTools)
                && std::mem::discriminant(&f.kind) == std::mem::discriminant(&frame.kind)
        }) {
            *slot = frame;
            return false;
        }
        self.0.push_back(frame);
        if self.0.len() > FRAME_SLOTS {
            self.0.pop_front();
            return false;
        }
        true
    }
}

pub struct Frames {
    ready: async_channel::Receiver<()>,
    pending: Arc<Mutex<PendingFrames>>,
}

impl Frames {
    fn take(&self) -> Update {
        self.pending.lock().unwrap().0.pop_front().unwrap()
    }

    pub async fn recv(&self) -> Result<Update, async_channel::RecvError> {
        self.ready.recv().await?;
        Ok(self.take())
    }

    pub fn try_recv(&self) -> Result<Update, async_channel::TryRecvError> {
        self.ready.try_recv()?;
        Ok(self.take())
    }
}

impl Page {
    pub fn spawn(command: Command) -> io::Result<(Self, Frames)> {
        Self::start(command, false)
    }

    pub fn spawn_cef(command: Command) -> io::Result<(Self, Frames)> {
        Self::start(command, true)
    }

    fn start(mut command: Command, accelerated: bool) -> io::Result<(Self, Frames)> {
        command.env_remove("CANOPY_GPU_DISPLAY");
        #[cfg(target_os = "linux")]
        let (display, socket) = if accelerated {
            gpu::Display::connect(&mut command).unzip()
        } else {
            (None, None)
        };
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut output = child.stdout.take().unwrap();
        let (tx, ready) = async_channel::bounded(FRAME_SLOTS);
        let pending = Arc::new(Mutex::new(PendingFrames::default()));
        let rx = Frames {
            ready,
            pending: pending.clone(),
        };
        let (notices, events) = async_channel::bounded(256);
        std::thread::spawn(move || {
            #[cfg(target_os = "linux")]
            let mut channel = socket.map(gpu::Channel::new);
            loop {
                match Record::read_with(&mut output, |width, height, reply| {
                    #[cfg(target_os = "linux")]
                    if let Some(channel) = &mut channel {
                        return channel.frame(width, height, reply);
                    }
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "unexpected CEF texture",
                    ))
                }) {
                    Ok(Record::Dropped) => continue,
                    Ok(Record::Navigation(event)) => {
                        let _ = notices.send_blocking(event);
                    }
                    Ok(Record::Frame(frame)) => {
                        if !tx.is_closed() && pending.lock().unwrap().push(frame) {
                            let _ = tx.try_send(());
                        }
                    }
                    Err(error) => {
                        if error.kind() != io::ErrorKind::UnexpectedEof {
                            eprintln!("Page stream closed ({error})");
                        }
                        break;
                    }
                }
            }
        });
        Ok((
            Self {
                child,
                #[cfg(target_os = "linux")]
                _display: display,
                events,
            },
            rx,
        ))
    }

    pub fn send(&mut self, command: String) {
        let Some(stdin) = self.child.stdin.as_mut() else {
            return;
        };
        if let Err(error) = writeln!(stdin, "{command}") {
            eprintln!("Page input failed ({error})");
        }
    }

    /// Closes the helper's stdin so Chromium starts shutting down without blocking the caller.
    pub fn begin_close(&mut self) {
        self.events.close();
        drop(self.child.stdin.take());
    }

    #[cfg(target_os = "linux")]
    pub fn import_cookies(
        &mut self,
        request: u32,
        cookies: &[canopy::cookies::Cookie],
        flush: bool,
    ) -> io::Result<()> {
        let stdin = self.child.stdin.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut line = zeroize::Zeroizing::new(
            format!("cookies {request} {} [", u8::from(flush)).into_bytes(),
        );
        for (i, cookie) in cookies.iter().enumerate() {
            if i != 0 {
                line.push(b',');
            }
            cookie.write_json(&mut *line)?;
        }
        line.extend_from_slice(b"]\n");
        stdin.write_all(&line)
    }

    pub fn authenticate(&mut self, id: u32, credentials: Option<(&str, &str)>) -> io::Result<()> {
        let stdin = self.child.stdin.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut line = zeroize::Zeroizing::new(format!("auth {id} ").into_bytes());
        match credentials {
            Some(pair) => serde_json::to_writer(&mut *line, &pair)?,
            None => line.extend_from_slice(b"cancel"),
        }
        line.push(b'\n');
        stdin.write_all(&line)
    }

    pub fn fill(
        &mut self,
        document: u32,
        origin: &canopy::address::WebOrigin,
        username: &str,
        password: Option<&canopy::secret::Secret>,
        ticket: Option<&str>,
    ) -> io::Result<()> {
        let Some(stdin) = self.child.stdin.as_mut() else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        #[derive(serde::Serialize)]
        struct Fill<'a> {
            document: u32,
            origin: &'a str,
            username: &'a str,
            password: Option<&'a str>,
            ticket: Option<&'a str>,
        }
        let mut line = zeroize::Zeroizing::new(b"fill ".to_vec());
        serde_json::to_writer(
            &mut *line,
            &Fill {
                document,
                origin: origin.as_str(),
                username,
                password: password.map(|p| p.expose()),
                ticket,
            },
        )?;
        line.push(b'\n');
        stdin.write_all(&line)
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        // EOF asks the helper to close the page and finish shutdown.
        self.begin_close();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() {
                        eprintln!("Page helper exited with {status}");
                    }
                    return;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
        eprintln!("Page helper did not shut down cleanly");
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspector_reports_both_the_page_and_its_frontend() {
        let json = r#"{"event":"devtools","request":3,"target":7,"frontend":9}"#;
        assert_eq!(
            serde_json::from_str::<Event>(json).unwrap(),
            Event::DevTools {
                request: 3,
                target: 7,
                frontend: 9
            }
        );
        assert!(
            serde_json::from_str::<Event>(r#"{"event":"devtools","request":3,"frontend":9}"#)
                .is_err()
        );
    }

    #[test]
    fn auth_identifies_a_pending_navigation_or_visible_document() {
        for (field, owner) in [
            ("request", AuthOwner::Request(7)),
            ("document", AuthOwner::Document(7)),
        ] {
            let json = format!(
                r#"{{"event":"auth","id":9,"{field}":7,"host":"::1","port":8080,"proxy":true}}"#
            );
            assert_eq!(
                serde_json::from_str::<Event>(&json).unwrap(),
                Event::Auth {
                    id: 9,
                    owner,
                    host: "::1".into(),
                    port: 8080,
                    proxy: true,
                }
            );
        }
    }

    #[test]
    fn print_files_identify_the_document_and_job() {
        let json = r#"{"event":"printfile","document":7,"id":3}"#;
        assert_eq!(
            serde_json::from_str::<Event>(json).unwrap(),
            Event::PrintFile { document: 7, id: 3 }
        );
        assert!(serde_json::from_str::<Event>(r#"{"event":"printfile","id":3}"#).is_err());
    }

    #[test]
    fn download_progress_keeps_exact_counts_above_the_json_double_precision_limit() {
        let json = r#"{"event":"downloadupdate","id":"4294967295","state":"progress",
            "received":"9007199254740993","total":"9007199254740995"}"#;
        assert_eq!(
            serde_json::from_str::<Event>(json).unwrap(),
            Event::DownloadUpdate {
                id: u32::MAX,
                state: DownloadState::Progress {
                    received: 9_007_199_254_740_993,
                    total: 9_007_199_254_740_995,
                },
            }
        );
    }

    #[test]
    fn fullscreen_events_identify_the_requesting_document() {
        for fullscreen in [true, false] {
            let json =
                format!(r#"{{"event":"fullscreen","document":7,"fullscreen":{fullscreen}}}"#);
            assert_eq!(
                serde_json::from_str::<Event>(&json).unwrap(),
                Event::Fullscreen {
                    document: 7,
                    fullscreen
                }
            );
        }
    }

    #[test]
    fn shared_images_keep_their_document_and_readback_consumes_exactly_one_frame() {
        let header = |kind, document| {
            [1u32, 1, kind, document, 42, 0]
                .map(u32::to_le_bytes)
                .concat()
        };
        let data = [
            header(0x107, 9),
            header(0x106, 8),
            vec![3, 4, 5, 255],
            header(7, 10),
            vec![7, 8, 9, 255],
        ]
        .concat();
        let mut stream = data.as_slice();
        let image = Arc::new(RenderImage::new([Frame::new(RgbaImage::new(1, 1))]));
        let Record::Frame(shared) = Record::read_with(&mut stream, |w, h, _| {
            assert_eq!((w, h), (1, 1));
            Ok(Delivery::Texture(image.clone()))
        })
        .unwrap() else {
            panic!("missing GPU frame")
        };
        assert_eq!(shared.document, Some(9));
        assert_eq!(shared.started_us, 42);
        assert_eq!(shared.source, Source::CefTexture);
        assert!(Arc::ptr_eq(&image, &shared.image));
        let Record::Frame(fallback) =
            Record::read_with(&mut stream, |_, _, _| Ok(Delivery::Readback)).unwrap()
        else {
            panic!("missing readback")
        };
        assert_eq!(fallback.kind, FrameKind::Popup);
        assert_eq!(fallback.document, Some(8));
        assert_eq!(fallback.source, Source::CefPaint);
        assert_eq!(fallback.image.as_bytes(0).unwrap(), &[3, 4, 5, 255]);
        let Record::Frame(next) = Record::read(&mut stream).unwrap() else {
            panic!("missing next frame")
        };
        assert_eq!(next.document, Some(10));
        assert!(stream.is_empty());
    }

    #[test]
    fn rejects_bad_sizes_and_unknown_sources() {
        for header in [
            [0u32, 1, 1, 0],
            [1, 4321, 1, 0],
            [7681, 1, 2, 0],
            [u32::MAX - 1, u32::MAX, 0x107, 1],
            [1, 1, 6, 0],
            [1, 1, 7, 0],
            [1, 1, 9, 0],
            [3840, 2161, 9, 1],
            [1, 1, 10, 1],
            [1, 1, 0x109, 1],
            [1, 1, 8, 0],
            [1, 1, 0x107, 0],
            [1, 1, 0x106, 0],
            [1, 1, 0x105, 1],
            [1, 1, 0x107, 1],
        ] {
            let mut frame = header.map(u32::to_le_bytes).concat();
            frame.extend([0; 12]);
            assert!(
                matches!(Record::read(&mut frame.as_slice()), Err(e) if e.kind() == io::ErrorKind::InvalidData)
            );
        }
    }

    #[test]
    fn widget_bounds_travel_with_pixels_and_textures() {
        for kind in [8, 0x108] {
            let bytes = [
                1u32,
                1,
                kind,
                42,
                0,
                0,
                3,
                (-5i32) as u32,
                20,
                200,
                80,
                0xff998877,
            ]
            .map(u32::to_le_bytes)
            .concat();
            let mut stream = bytes.as_slice();
            let Record::Frame(frame) =
                Record::read_with(&mut stream, |_, _, _| Ok(Delivery::Readback)).unwrap()
            else {
                panic!("expected widget")
            };
            assert_eq!(frame.document, Some(42));
            assert_eq!(
                frame.kind,
                FrameKind::Widget {
                    id: 3,
                    x: -5,
                    y: 20,
                    width: 200,
                    height: 80
                }
            );
            assert_eq!(frame.image.as_bytes(0).unwrap(), &[0x77, 0x88, 0x99, 0xff]);
            assert!(stream.is_empty());
        }
    }

    #[test]
    fn three_pages_popup_widget_and_devtools_keep_their_latest_frames() {
        let mut frames = PendingFrames::default();
        for (kind, doc, stamp) in [
            (7, 1, 1),
            (7, 2, 2),
            (7, 3, 3),
            (6, 4, 4),
            (8, 4, 5),
            (9, 5, 6),
            (7, 1, 7),
            (9, 6, 8),
        ] {
            let mut words = vec![1u32, 1, kind, doc, stamp, 0];
            if kind == 8 {
                words.extend([1, 0, 0, 1, 1]);
            }
            words.push(0);
            let bytes: Vec<_> = words.into_iter().flat_map(u32::to_le_bytes).collect();
            let Record::Frame(frame) = Record::read(&mut bytes.as_slice()).unwrap() else {
                unreachable!()
            };
            frames.push(frame);
        }
        assert_eq!(
            frames
                .0
                .iter()
                .map(|f| (f.document, f.started_us))
                .collect::<Vec<_>>(),
            [
                (Some(1), 7),
                (Some(2), 2),
                (Some(3), 3),
                (Some(4), 4),
                (Some(4), 5),
                (Some(6), 8)
            ]
        );
    }

    #[test]
    fn keeps_pixels_with_their_own_document() {
        for (kind, expected) in [
            (6, FrameKind::Popup),
            (7, FrameKind::Page),
            (9, FrameKind::DevTools),
        ] {
            let bytes = [1u32, 1, kind, 42, 0, 0, 0xff998877]
                .map(u32::to_le_bytes)
                .concat();
            let Record::Frame(frame) = Record::read(&mut bytes.as_slice()).unwrap() else {
                panic!("expected a {expected:?} frame")
            };
            assert_eq!(frame.kind, expected);
            assert_eq!(frame.document, Some(42));
            assert_eq!(frame.read_us, 0);
        }
    }

    #[test]
    fn keeps_live_origins_with_the_correct_frame() {
        let mut stream = Vec::new();
        let frames = [
            (4, Source::Servo, "https://example.org", 1),
            (5, Source::CefPaint, "https://example.com", 2),
        ];
        for (kind, _, url, blue) in frames {
            stream.extend([1u32, 1, kind, 1, 0, 0].map(u32::to_le_bytes).concat());
            stream.extend((url.len() as u16).to_le_bytes());
            stream.extend(url.as_bytes());
            stream.extend([blue, 2, 3, 255]);
        }
        let mut stream = stream.as_slice();
        for (_, source, url, blue) in frames {
            let Record::Frame(frame) = Record::read(&mut stream).unwrap() else {
                panic!("expected image")
            };
            assert_eq!(frame.source, source);
            assert_eq!(frame.origin.as_deref(), Some(url));
            assert_eq!(frame.image.as_bytes(0).unwrap(), &[blue, 2, 3, 255]);
        }
        assert!(stream.is_empty());
    }

    #[test]
    fn favicon_keeps_its_document_and_requires_a_complete_bounded_bitmap() {
        let json = br#"{"event":"favicon","document":7,"width":1,"height":1,"bgra":"AQID/w=="}"#;
        let Event::Favicon { document, mut icon } = serde_json::from_slice(json).unwrap() else {
            panic!("expected favicon")
        };
        assert_eq!(document, 7);
        assert_eq!(icon.image().unwrap().as_bytes(0).unwrap(), &[1, 2, 3, 255]);
        icon.bgra = "AQIDBAU=".into();
        assert!(icon.image().is_none());
        icon.width = 65;
        icon.bgra = BASE64_STANDARD.encode([0; 65 * 4]);
        assert!(icon.image().is_none());
    }

    #[test]
    fn navigation_is_framed_separately_from_pixels() {
        let json = br#"{"event":"title","document":2,"title":"A\nB"}"#;
        let mut bytes = [u32::MAX, json.len() as u32].map(u32::to_le_bytes).concat();
        bytes.extend(json);
        bytes.extend(
            [1u32, 1, 2, 0, 0, 0, 0xff998877]
                .map(u32::to_le_bytes)
                .concat(),
        );
        let mut stream = bytes.as_slice();
        let Record::Navigation(event) = Record::read(&mut stream).unwrap() else {
            panic!("expected title")
        };
        assert_eq!(
            event,
            Event::Title {
                document: 2,
                title: "A\nB".into()
            }
        );
        assert!(matches!(Record::read(&mut stream), Ok(Record::Frame(_))));
        assert!(stream.is_empty());
    }

    #[test]
    fn a_commit_carries_the_native_cursor_and_both_document_ids() {
        let json = br#"{"event":"commit","request":18,"previous":7,"document":9,"url":"https://example.test/","entries":[2,6,8],"index":1,"post":true,"submission":false,"traversal":true}"#;
        let mut bytes = [u32::MAX, json.len() as u32].map(u32::to_le_bytes).concat();
        bytes.extend(json);
        let Record::Navigation(Event::Commit {
            request,
            previous,
            document,
            history,
            ..
        }) = Record::read(&mut bytes.as_slice()).unwrap()
        else {
            panic!("expected commit")
        };
        assert_eq!((request, previous, document), (18, 7, 9));
        assert_eq!(history.current(), Some(EntryId(6)));
        assert!(history.post && history.traversal && !history.submission);
    }

    #[test]
    fn rejects_truncated_cef_pixels() {
        let mut frame = [1u32, 1, 2, 0, 0, 0].map(u32::to_le_bytes).concat();
        frame.extend([0; 3]);
        assert!(
            matches!(Record::read(&mut frame.as_slice()), Err(e) if e.kind() == io::ErrorKind::UnexpectedEof)
        );
    }

    #[test]
    fn decodes_consecutive_frames_without_swapping_channels() {
        let sources = [
            Source::WpeShm,
            Source::WpeDmaBuf,
            Source::CefPaint,
            Source::Servo,
        ];
        let mut bytes = vec![];
        for kind in 0..sources.len() as u32 {
            bytes.extend(
                [1u32, 1, kind, 45, 15, 0, 0xffbb7711]
                    .map(u32::to_le_bytes)
                    .concat(),
            );
        }
        let mut stream = bytes.as_slice();
        for source in sources {
            let Record::Frame(frame) = Record::read(&mut stream).unwrap() else {
                panic!("expected image")
            };
            assert_eq!(frame.source, source);
            assert_eq!(frame.started_us, 15);
            assert_eq!(frame.image.as_bytes(0).unwrap(), &[0x11, 0x77, 0xbb, 0xff]);
            assert_eq!(frame.read_us, 45);
        }
        assert!(stream.is_empty());
    }
}
