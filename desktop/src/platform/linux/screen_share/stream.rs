use crate::app::platform::capture::owned_process;
use async_channel::Receiver;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create},
    net::{
        AddressFamily, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, Shutdown,
        SocketFlags, SocketType, recv, send, sendmsg, shutdown, socketpair,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, IoSlice, Read},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::{fs::FileExt, net::UnixDatagram},
    },
    process::{Child, ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_WIDTH: u32 = 1920;
const MAX_HEIGHT: u32 = 1080;
const UNPADDED_ROW_STEP: u32 = 8;
const DEFAULT_RATE: u32 = 15;
const MAX_RATE: u32 = 30;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Limits {
    width: Option<u32>,
    height: Option<u32>,
    frame_rate: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Format {
    pub width: u32,
    pub height: u32,
    pub frame_rate: u32,
    #[serde(skip)]
    add_borders: bool,
}

impl Format {
    pub fn fit(limits: &str, source: Option<(i32, i32)>) -> io::Result<Self> {
        let limits: Limits = serde_json::from_str(limits)?;
        if limits
            .width
            .is_some_and(|width| width < 2 * UNPADDED_ROW_STEP)
            || limits.height.is_some_and(|height| height < 4)
            || limits.frame_rate == Some(0)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsupported screen sharing limits",
            ));
        }
        let source = source
            .and_then(|(w, h)| Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?)))
            .filter(|&(w, h)| w > 0 && h > 0);
        let (width, height) = source.unwrap_or((MAX_WIDTH, MAX_HEIGHT));
        let bound = |limit: Option<u32>, max| f64::from(limit.unwrap_or(max).min(max));
        let scale = (bound(limits.width, MAX_WIDTH) / f64::from(width))
            .min(bound(limits.height, MAX_HEIGHT) / f64::from(height))
            .min(1.);
        let edge = |side: u32, step: u32| {
            ((f64::from(side) * scale + 1e-6) as u32 / step * step).max(step * 2)
        };
        Ok(Self {
            width: edge(width, UNPADDED_ROW_STEP),
            height: edge(height, 2),
            frame_rate: limits.frame_rate.unwrap_or(DEFAULT_RATE).min(MAX_RATE),
            add_borders: source.is_none(),
        })
    }

    fn bytes(self) -> usize {
        self.width as usize * self.height as usize * 3 / 2
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Target {
    Node(u32),
    Serial(u64),
}

pub(super) fn reader(remote: OwnedFd, target: Target, format: Format) -> Command {
    let Format {
        width,
        height,
        frame_rate,
        add_borders,
    } = format;
    let mut command = Command::new("gst-launch-1.0");
    command
        .args(["-q", "pipewiresrc", "fd=0", "do-timestamp=true", "keepalive-time=1000"])
        .arg(match target {
            Target::Node(node) => format!("path={node}"),
            Target::Serial(serial) => format!("target-object={serial}"),
        })
        .arg("stream-properties=props,node.dont-reconnect=true,node.dont-fallback=true")
        .args(["!", "video/x-raw,pixel-aspect-ratio=1/1"])
        .args(["!", "queue", "leaky=downstream", "max-size-buffers=2"])
        .args(["!", "videorate", "drop-only=true", &format!("max-rate={frame_rate}")])
        .args(["!", "videoconvert", "!", "videoscale"])
        .arg(format!("add-borders={add_borders}"))
        .args([
            "!",
            &format!(
                "video/x-raw,format=I420,width={width},height={height},pixel-aspect-ratio=1/1,colorimetry=bt709"
            ),
        ])
        .args(["!", "fdsink", "fd=1", "sync=false"])
        .env("PIPEWIRE_REMOTE", "/nonexistent")
        .env("PIPEWIRE_RUNTIME_DIR", "/nonexistent")
        .env_remove("GST_DEBUG")
        .env_remove("GST_DEBUG_FILE")
        .env("XDG_RUNTIME_DIR", "/nonexistent")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/canopy-bus")
        .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent/canopy-bus")
        .env_remove("DBUS_STARTER_ADDRESS")
        .env_remove("DISPLAY")
        .env_remove("XAUTHORITY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .stdin(remote);
    command
}

pub(crate) struct Stream {
    child: Child,
    channel: OwnedFd,
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = shutdown(&self.channel, Shutdown::Both);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Stream {
    pub(super) fn open(
        command: &mut Command,
        format: Format,
        helper: &UnixDatagram,
        id: u32,
    ) -> io::Result<(Self, Receiver<()>)> {
        Self::open_with_timeout(command, format, helper, id, TIMEOUT)
    }

    fn open_with_timeout(
        command: &mut Command,
        format: Format,
        helper: &UnixDatagram,
        id: u32,
        timeout: Duration,
    ) -> io::Result<(Self, Receiver<()>)> {
        let buffer = File::from(memfd_create(
            "canopy-screen",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )?);
        buffer.set_len(format.bytes() as u64)?;
        fcntl_add_seals(
            &buffer,
            SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL,
        )?;
        let pixels = File::open(format!("/proc/self/fd/{}", buffer.as_raw_fd()))?;
        let (channel, peer) = socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )?;
        let mut child = owned_process(command.stderr(Stdio::null()))?;
        let output = child.stdout.take().unwrap();
        let stream = Self { child, channel };
        hand_over(helper, id, format, &peer, &pixels)?;
        let channel = stream.channel.try_clone()?;
        let (ended, end) = async_channel::bounded(1);
        thread::Builder::new()
            .name("screen-share".into())
            .spawn(move || {
                match pump(output, &channel, &buffer, format.bytes(), timeout) {
                    Ok(()) => {
                        let _ = ended.try_send(());
                    }
                    Err(error) => eprintln!("Screen sharing stopped ({error})"),
                }
                let _ = shutdown(&channel, Shutdown::Both);
            })?;
        Ok((stream, end))
    }
}

fn hand_over(
    helper: &UnixDatagram,
    id: u32,
    format: Format,
    channel: &OwnedFd,
    buffer: &File,
) -> io::Result<()> {
    let packet = [id, format.width, format.height].map(u32::to_ne_bytes);
    let descriptors = [channel.as_fd(), buffer.as_fd()];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    assert!(control.push(SendAncillaryMessage::ScmRights(&descriptors)));
    sendmsg(
        helper,
        &[IoSlice::new(packet.as_flattened())],
        &mut control,
        SendFlags::DONTWAIT | SendFlags::NOSIGNAL,
    )?;
    Ok(())
}

fn pump(
    mut output: ChildStdout,
    channel: &OwnedFd,
    buffer: &File,
    size: usize,
    timeout: Duration,
) -> io::Result<()> {
    let mut incoming = vec![0; size];
    let mut latest = vec![0; size];
    let (mut filled, mut fresh) = (0, false);
    let mut source = Instant::now() + timeout;
    let mut held = None;
    loop {
        let deadline = source.min(held.unwrap_or(source));
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "screen sharing stalled",
            ));
        };
        let wait = Timespec::try_from(left).unwrap();
        let [frames, replies] = {
            let mut fds = [
                PollFd::new(&output, PollFlags::IN),
                PollFd::new(channel, PollFlags::IN),
            ];
            match poll(&mut fds, Some(&wait)) {
                Err(rustix::io::Errno::INTR) => continue,
                result => result?,
            };
            fds.map(|fd| !fd.revents().is_empty())
        };
        if Instant::now() >= deadline {
            continue;
        }
        if replies {
            let mut reply = [0; 1];
            match recv(channel, &mut reply, RecvFlags::DONTWAIT | RecvFlags::TRUNC) {
                Ok((0, _)) | Err(rustix::io::Errno::CONNRESET) => return Ok(()),
                Ok((1, 1)) if reply == [1] && held.is_some() => held = None,
                Ok(_) => return Err(io::Error::other("invalid frame acknowledgement")),
                Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
        if frames {
            let read = output.read(&mut incoming[filled..])?;
            if read == 0 {
                return Err(io::Error::other("the reader closed"));
            }
            filled += read;
            if filled == size {
                std::mem::swap(&mut incoming, &mut latest);
                (filled, fresh) = (0, true);
                source = Instant::now() + timeout;
            }
        }
        if held.is_none() && fresh {
            buffer.write_all_at(&latest, 0)?;
            match send(channel, &[1], SendFlags::DONTWAIT | SendFlags::NOSIGNAL) {
                Ok(_) => {}
                Err(rustix::io::Errno::PIPE | rustix::io::Errno::CONNRESET) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
            held = Some(Instant::now() + timeout);
            fresh = false;
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, recvmsg};
    use std::io::IoSliceMut;

    const SMALL: Format = Format {
        width: 16,
        height: 4,
        frame_rate: 15,
        add_borders: false,
    };

    #[test]
    fn output_keeps_the_source_shape_within_the_limits() {
        for (limits, source, expected) in [
            ("{}", None, (1920, 1080, 15)),
            (r#"{"width":640}"#, Some((800, 400)), (640, 320, 15)),
            ("{}", Some((3840, 2160)), (1920, 1080, 15)),
            ("{}", Some((1001, 701)), (1000, 700, 15)),
            ("{}", Some((1080, 1920)), (600, 1080, 15)),
            ("{}", Some((-5, 0)), (1920, 1080, 15)),
            ("{}", Some((1, 1)), (16, 4, 15)),
            (
                r#"{"width":960,"frameRate":60}"#,
                Some((1920, 1080)),
                (960, 540, 30),
            ),
            (
                r#"{"height":360,"frameRate":1}"#,
                Some((1920, 1080)),
                (640, 360, 1),
            ),
            (
                r#"{"width":9000,"height":9000}"#,
                Some((800, 600)),
                (800, 600, 15),
            ),
        ] {
            let format = Format::fit(limits, source).unwrap();
            assert_eq!((format.width, format.height, format.frame_rate), expected);
        }
        for limits in [
            "",
            "4",
            r#"{"width":"800,x"}"#,
            r#"{"width":-1}"#,
            r#"{"width":15}"#,
            r#"{"height":3}"#,
            r#"{"frameRate":0}"#,
        ] {
            assert!(Format::fit(limits, None).is_err(), "{limits}");
        }
    }

    #[test]
    fn only_missing_source_dimensions_need_padding_by_the_reader() {
        for (size, borders) in [
            (Some((800, 400)), false),
            (None, true),
            (Some((0, 0)), true),
        ] {
            let format = Format::fit(r#"{"width":640}"#, size).unwrap();
            let remote = tempfile::tempfile().unwrap();
            let command = reader(remote.into(), Target::Node(42), format);
            let option = format!("add-borders={borders}");
            assert!(
                command.get_args().any(|arg| arg == option.as_str()),
                "{size:?}"
            );
        }
    }

    #[test]
    fn the_reader_sees_only_the_given_remote_and_node() {
        let file = tempfile::tempfile().unwrap();
        let command = reader(file.into(), Target::Node(42), SMALL);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        assert!(args.contains(&"fd=0") && args.contains(&"path=42"));
        assert!(
            args.iter()
                .any(|arg| arg.contains("node.dont-reconnect=true"))
        );
        let env: Vec<_> = command.get_envs().collect();
        for name in ["PIPEWIRE_REMOTE", "PIPEWIRE_RUNTIME_DIR", "XDG_RUNTIME_DIR"] {
            assert!(
                env.contains(&(name.as_ref(), Some("/nonexistent".as_ref()))),
                "{name}"
            );
        }
        for name in ["DBUS_SESSION_BUS_ADDRESS", "DBUS_SYSTEM_BUS_ADDRESS"] {
            assert!(
                env.contains(&(
                    name.as_ref(),
                    Some("unix:path=/nonexistent/canopy-bus".as_ref())
                )),
                "{name}"
            );
        }
        for name in [
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "WAYLAND_SOCKET",
            "XAUTHORITY",
            "DBUS_STARTER_ADDRESS",
        ] {
            assert!(env.contains(&(name.as_ref(), None)), "{name}");
        }
    }

    pub struct Peer {
        channel: OwnedFd,
        pub buffer: File,
        pub header: [u8; 12],
    }

    impl Peer {
        pub fn accept(socket: &UnixDatagram) -> Self {
            let mut header = [0; 12];
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
            let mut control = RecvAncillaryBuffer::new(&mut space);
            recvmsg(
                socket,
                &mut [IoSliceMut::new(&mut header)],
                &mut control,
                RecvFlags::CMSG_CLOEXEC,
            )
            .unwrap();
            let Some(RecvAncillaryMessage::ScmRights(mut rights)) = control.drain().next() else {
                panic!("missing descriptors");
            };
            Self {
                channel: rights.next().unwrap(),
                buffer: rights.next().unwrap().into(),
                header,
            }
        }

        pub fn signal(&self, patience: Duration) -> Option<usize> {
            let mut fds = [PollFd::new(&self.channel, PollFlags::IN)];
            let wait = Timespec::try_from(patience).unwrap();
            if poll(&mut fds, Some(&wait)).unwrap() == 0 {
                return None;
            }
            Some(
                recv(&self.channel, &mut [0; 8], RecvFlags::DONTWAIT)
                    .unwrap()
                    .0,
            )
        }

        fn frame(&self) -> u8 {
            assert_eq!(self.signal(Duration::from_secs(5)), Some(1));
            let mut pixels = vec![0; SMALL.bytes()];
            self.buffer.read_exact_at(&mut pixels, 0).unwrap();
            assert!(pixels.iter().all(|&pixel| pixel == pixels[0]), "torn frame");
            pixels[0]
        }

        pub fn acknowledge(&self) -> rustix::io::Result<usize> {
            send(&self.channel, &[1], SendFlags::NOSIGNAL)
        }
    }

    fn shell(script: &str) -> (Stream, Receiver<()>, Peer) {
        let (host, helper) = UnixDatagram::pair().unwrap();
        let script = format!("f() {{ head -c 96 /dev/zero | tr '\\0' \"$1\"; }}; {script}");
        let mut command = Command::new("sh");
        command.args(["-c", &script]).stdin(Stdio::null());
        let (stream, ended) =
            Stream::open_with_timeout(&mut command, SMALL, &host, 7, Duration::from_secs(2))
                .unwrap();
        let peer = Peer::accept(&helper);
        assert_eq!(
            peer.header,
            *[7u32, 16, 4].map(u32::to_ne_bytes).as_flattened()
        );
        (stream, ended, peer)
    }

    #[test]
    fn a_slow_page_gets_whole_recent_frames_one_at_a_time() {
        let (_stream, ended, peer) =
            shell("for n in a b c d e f g h; do f $n; sleep .02; done; sleep 20");
        assert!(peer.buffer.write_all_at(b"x", 0).is_err());
        assert_eq!(peer.frame(), b'a');
        assert_eq!(peer.signal(Duration::from_millis(400)), None);
        peer.acknowledge().unwrap();
        assert_eq!(peer.frame(), b'h');
        assert_eq!(peer.signal(Duration::from_millis(200)), None);
        assert!(!ended.is_closed());
    }

    #[test]
    fn missing_frames_and_unacknowledged_frames_expire_and_allow_retry() {
        for (script, acknowledge) in [
            ("exec sleep 20", None),
            ("f a; exec sleep 20", Some(true)),
            ("while true; do f a; sleep .2; done", Some(false)),
        ] {
            let (stream, ended, peer) = shell(script);
            if let Some(acknowledge) = acknowledge {
                assert_eq!(peer.frame(), b'a');
                if acknowledge {
                    peer.acknowledge().unwrap();
                }
            }
            assert_eq!(peer.signal(Duration::from_secs(4)), Some(0), "{script}");
            assert!(ended.recv_blocking().is_err());
            drop(stream);
            let (_stream, _, retry) = shell("f b; exec sleep 20");
            assert_eq!(retry.frame(), b'b');
        }
    }

    #[test]
    fn stopping_ends_the_reader_and_tells_the_page() {
        let (stream, ended, peer) = shell("f a; sleep 20");
        peer.frame();
        let process = format!("/proc/{}", stream.child.id());
        assert!(std::path::Path::new(&process).exists());
        drop(stream);
        assert!(!std::path::Path::new(&process).exists());
        assert_eq!(peer.signal(Duration::from_secs(5)), Some(0));
        assert_eq!(ended.recv_blocking(), Ok(()));
    }

    #[test]
    fn a_lost_source_a_dead_reader_and_a_gone_page_all_end_the_share() {
        for script in ["f a; exit 1", "head -c 95 /dev/zero"] {
            let (_stream, ended, peer) = shell(script);
            assert!(ended.recv_blocking().is_err());
            while peer.signal(Duration::from_secs(5)).unwrap() != 0 {}
        }
        let (_stream, ended, peer) = shell("f a; sleep 20");
        peer.frame();
        drop(peer);
        assert_eq!(ended.recv_blocking(), Ok(()));
    }
}
