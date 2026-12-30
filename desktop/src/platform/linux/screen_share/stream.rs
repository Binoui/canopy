use crate::app::platform::capture::owned_process;
use async_channel::{Receiver, Sender};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{MemfdFlags, memfd_create},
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
        fd::{AsFd, OwnedFd},
        unix::{fs::FileExt, net::UnixDatagram},
    },
    process::{Child, ChildStderr, ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_WIDTH: u32 = 1920;
const MAX_HEIGHT: u32 = 1080;
const UNPADDED_ROW_STEP: u32 = 8;
const DEFAULT_RATE: u32 = 15;
const MAX_RATE: u32 = 30;
const REPEAT: Duration = Duration::from_secs(1);
const LOST: &[u8] = b"got stream state unconnected";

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
}

impl Format {
    pub fn fit(limits: &str, source: Option<(i32, i32)>) -> io::Result<Self> {
        let limits: Limits = serde_json::from_str(limits)?;
        let (width, height) = source
            .and_then(|(w, h)| Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?)))
            .filter(|&(w, h)| w > 0 && h > 0)
            .unwrap_or((MAX_WIDTH, MAX_HEIGHT));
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
            frame_rate: limits.frame_rate.unwrap_or(DEFAULT_RATE).clamp(1, MAX_RATE),
        })
    }

    fn bytes(self) -> usize {
        self.width as usize * self.height as usize * 3 / 2
    }
}

pub(super) fn reader(remote: OwnedFd, node: u32, format: Format) -> Command {
    let Format {
        width,
        height,
        frame_rate,
    } = format;
    let mut command = Command::new("gst-launch-1.0");
    command
        .args(["-q", "pipewiresrc", "fd=0", "do-timestamp=true"])
        .arg(format!("path={node}"))
        .arg("stream-properties=props,node.dont-reconnect=true,node.dont-fallback=true")
        .args(["!", "queue", "leaky=downstream", "max-size-buffers=2"])
        .args(["!", "videorate", &format!("max-rate={frame_rate}")])
        .args(["!", "videoconvert", "!", "videoscale", "add-borders=true"])
        .args([
            "!",
            &format!(
                "video/x-raw,format=I420,width={width},height={height},pixel-aspect-ratio=1/1,colorimetry=bt709"
            ),
        ])
        .args(["!", "fdsink", "fd=1", "sync=false"])
        .env("PIPEWIRE_REMOTE", "/nonexistent")
        .env("GST_DEBUG", "pipewiresrc:5")
        .env("GST_DEBUG_NO_COLOR", "1")
        .env_remove("GST_DEBUG_FILE")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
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
        let buffer = File::from(memfd_create("canopy-screen", MemfdFlags::CLOEXEC)?);
        buffer.set_len(format.bytes() as u64)?;
        let (channel, peer) = socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )?;
        let mut child = owned_process(command.stderr(Stdio::piped()))?;
        let output = child.stdout.take().unwrap();
        let log = child.stderr.take().unwrap();
        let stream = Self { child, channel };
        hand_over(helper, id, format, &peer, &buffer)?;
        let channel = stream.channel.try_clone()?;
        let (ended, end) = async_channel::bounded(1);
        thread::Builder::new()
            .name("screen-share".into())
            .spawn(move || {
                let _ended: Sender<()> = ended;
                if let Err(error) = pump(output, log, &channel, &buffer, format.bytes()) {
                    eprintln!("Screen sharing stopped ({error})");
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
    mut log: ChildStderr,
    channel: &OwnedFd,
    buffer: &File,
    size: usize,
) -> io::Result<()> {
    let mut incoming = vec![0; size];
    let mut latest = vec![0; size];
    let mut line = Vec::new();
    let (mut filled, mut fresh, mut ready) = (0, false, true);
    let mut sent: Option<Instant> = None;
    let wait = Timespec::try_from(REPEAT).unwrap();
    loop {
        let [frames, messages, replies] = {
            let mut fds = [
                PollFd::new(&output, PollFlags::IN),
                PollFd::new(&log, PollFlags::IN),
                PollFd::new(channel, PollFlags::IN),
            ];
            match poll(&mut fds, Some(&wait)) {
                Err(rustix::io::Errno::INTR) => continue,
                result => result?,
            };
            fds.map(|fd| !fd.revents().is_empty())
        };
        if replies {
            let mut reply = [0; 1];
            match recv(channel, &mut reply, RecvFlags::DONTWAIT) {
                Ok((0, _)) | Err(rustix::io::Errno::CONNRESET) => return Ok(()),
                Ok(_) => ready = true,
                Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
        if messages {
            let mut chunk = [0; 4096];
            let read = log.read(&mut chunk)?;
            line.extend_from_slice(&chunk[..read]);
            if read == 0 || line.windows(LOST.len()).any(|text| text == LOST) {
                return Err(io::Error::other("the shared source closed"));
            }
            line.drain(..line.len().saturating_sub(LOST.len()));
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
            }
        }
        if ready && (fresh || sent.is_some_and(|at| at.elapsed() >= REPEAT)) {
            buffer.write_all_at(&latest, 0)?;
            match send(channel, &[1], SendFlags::DONTWAIT | SendFlags::NOSIGNAL) {
                Ok(_) => {}
                Err(rustix::io::Errno::PIPE | rustix::io::Errno::CONNRESET) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
            (ready, fresh, sent) = (false, false, Some(Instant::now()));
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
    };

    #[test]
    fn output_keeps_the_source_shape_within_the_limits() {
        for (limits, source, expected) in [
            ("{}", None, (1920, 1080, 15)),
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
                r#"{"height":360,"frameRate":0}"#,
                Some((1920, 1080)),
                (640, 360, 1),
            ),
            (
                r#"{"width":9000,"height":9000}"#,
                Some((800, 600)),
                (800, 600, 15),
            ),
            (r#"{"width":0}"#, Some((800, 600)), (16, 4, 15)),
        ] {
            let format = Format::fit(limits, source).unwrap();
            assert_eq!((format.width, format.height, format.frame_rate), expected);
        }
        for limits in ["", "4", r#"{"width":"800,x"}"#, r#"{"width":-1}"#] {
            assert!(Format::fit(limits, None).is_err(), "{limits}");
        }
    }

    #[test]
    fn the_reader_sees_only_the_given_remote_and_node() {
        let file = tempfile::tempfile().unwrap();
        let command = reader(file.into(), 42, SMALL);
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
        assert!(env.contains(&("PIPEWIRE_REMOTE".as_ref(), Some("/nonexistent".as_ref()))));
        for name in ["DBUS_SESSION_BUS_ADDRESS", "DISPLAY", "WAYLAND_DISPLAY"] {
            assert!(env.contains(&(name.as_ref(), None)));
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

        pub fn acknowledge(&self) {
            send(&self.channel, &[1], SendFlags::NOSIGNAL).unwrap();
        }
    }

    fn shell(script: &str) -> (Stream, Receiver<()>, Peer) {
        let (host, helper) = UnixDatagram::pair().unwrap();
        let script = format!("f() {{ head -c 96 /dev/zero | tr '\\0' \"$1\"; }}; {script}");
        let mut command = Command::new("sh");
        command.args(["-c", &script]).stdin(Stdio::null());
        let (stream, ended) = Stream::open(&mut command, SMALL, &host, 7).unwrap();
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
        assert_eq!(peer.frame(), b'a');
        assert_eq!(peer.signal(Duration::from_millis(400)), None);
        peer.acknowledge();
        assert_eq!(peer.frame(), b'h');
        assert_eq!(peer.signal(Duration::from_millis(200)), None);
        assert!(!ended.is_closed());
    }

    #[test]
    fn a_still_source_repeats_its_frame_until_it_changes() {
        let (_stream, _ended, peer) = shell("f a; sleep 1.5; f b; sleep 20");
        for expected in *b"aab" {
            assert_eq!(peer.frame(), expected);
            peer.acknowledge();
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
        assert!(ended.recv_blocking().is_err());
    }

    #[test]
    fn a_lost_source_a_dead_reader_and_a_gone_page_all_end_the_share() {
        for script in [
            "f a; printf 'x got stream state un' >&2; sleep .2; echo connected >&2; sleep 20",
            "f a; exit 1",
            "head -c 95 /dev/zero",
        ] {
            let (_stream, ended, peer) = shell(script);
            assert!(ended.recv_blocking().is_err());
            while peer.signal(Duration::from_secs(5)).unwrap() != 0 {}
        }
        let (_stream, ended, peer) = shell("f a; sleep 20");
        peer.frame();
        drop(peer);
        assert!(ended.recv_blocking().is_err());
    }
}
