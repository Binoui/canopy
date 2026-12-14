use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const HELPER_FD: libc::c_int = 4;
const PACKET: usize = size_of::<u32>() + 480 * 2 * size_of::<f32>();

fn connect(command: &mut Command) -> io::Result<File> {
    let mut fds = [-1; 2];
    // SAFETY: socketpair initializes both descriptors on success. Each File takes ownership once.
    let [parent, helper] = unsafe {
        if libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        ) == -1
        {
            return Err(io::Error::last_os_error());
        }
        fds.map(|fd| File::from_raw_fd(fd))
    };
    // SAFETY: Both calls are async-signal-safe. dup2(fd, fd) would leave CLOEXEC set.
    unsafe {
        command.pre_exec(move || {
            let fd = helper.as_raw_fd();
            let result = if fd == HELPER_FD {
                libc::fcntl(fd, libc::F_SETFD, 0)
            } else {
                libc::dup2(fd, HELPER_FD)
            };
            if result == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(parent)
}

pub(super) fn attach(command: &mut Command) -> io::Result<async_channel::Receiver<String>> {
    let socket = connect(command)?;
    let (errors, receiver) = async_channel::bounded(1);
    thread::Builder::new()
        .name("page-audio".into())
        .spawn(move || {
            if let Err(error) = play(socket, &errors) {
                let _ = errors.try_send(format!("Page audio unavailable. {error}"));
            }
        })?;
    Ok(receiver)
}

fn ready(socket: &File, timeout_ms: i32) -> io::Result<bool> {
    let mut fd = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: fd stays valid for the duration of poll.
    loop {
        let n = unsafe { libc::poll(&mut fd, 1, timeout_ms) };
        if n >= 0 {
            return Ok(n != 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Output {
    Pulse,
    PipeWire,
}

struct Player {
    child: Child,
    output: Output,
    last: Instant,
}

impl Player {
    fn start(output: Output) -> io::Result<Self> {
        let mut command = match output {
            Output::Pulse => Command::new("pacat"),
            Output::PipeWire => Command::new("pw-cat"),
        };
        command.args(["--playback", "--raw", "--rate=48000", "--channels=2"]);
        match output {
            Output::Pulse => command.args([
                "--format=float32le",
                "--latency-msec=40",
                "--client-name=Canopy",
            ]),
            Output::PipeWire => command.args(["--format=f32", "--latency=40ms", "-"]),
        };
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let player = Self {
            child,
            output,
            last: Instant::now(),
        };
        let fd = player.child.stdin.as_ref().unwrap().as_raw_fd();
        // SAFETY: this is our end of a new pipe.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(player)
    }

    fn send(&mut self, samples: &[u8]) -> io::Result<()> {
        // A 10 ms stereo packet fits in PIPE_BUF, so the write succeeds or drops a whole packet.
        const { assert!(PACKET <= libc::PIPE_BUF) };
        self.last = Instant::now();
        match self.child.stdin.as_mut().unwrap().write_all(samples) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(()),
            Err(e) if self.output == Output::Pulse && e.kind() == io::ErrorKind::BrokenPipe => {
                *self = Self::start(Output::PipeWire)?;
                self.child.stdin.as_mut().unwrap().write_all(samples)
            }
            result => result,
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn play(mut socket: File, errors: &async_channel::Sender<String>) -> io::Result<()> {
    let mut retry = HashMap::<u32, Instant>::new();
    let mut packet = [0; PACKET];
    let mut players = HashMap::<u32, Player>::new();
    loop {
        if !players.is_empty() {
            let readable = ready(&socket, 1000)?;
            players.retain(|_, player| player.last.elapsed() < Duration::from_secs(1));
            if !readable {
                continue;
            }
        }
        let size = socket.read(&mut packet)?;
        if size == 0 {
            return Ok(());
        }
        let Some((id, samples)) = packet[..size].split_first_chunk::<4>() else {
            continue;
        };
        let document = u32::from_le_bytes(*id);
        if document == 0 || samples.len() % 8 != 0 {
            continue;
        }
        if samples.is_empty() {
            retry.remove(&document);
            players.remove(&document);
            continue;
        }
        if retry
            .get(&document)
            .is_some_and(|until| *until > Instant::now())
        {
            continue;
        }
        let result = match players.entry(document) {
            std::collections::hash_map::Entry::Vacant(slot) => Player::start(Output::Pulse)
                .or_else(|e| match e.kind() {
                    io::ErrorKind::NotFound => Player::start(Output::PipeWire),
                    _ => Err(e),
                })
                .and_then(|player| slot.insert(player).send(samples)),
            std::collections::hash_map::Entry::Occupied(slot) => slot.into_mut().send(samples),
        };
        if let Err(error) = result {
            players.remove(&document);
            retry.insert(document, Instant::now() + Duration::from_secs(2));
            let message = if error.kind() == io::ErrorKind::NotFound {
                "Check that pacat or pw-cat is installed for page audio.".to_owned()
            } else {
                format!("Page audio unavailable. {error}")
            };
            let _ = errors.try_send(message);
        } else {
            retry.remove(&document);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canopy_gpui_probe::page::{Event, Page};
    use std::time::{Duration, Instant};

    #[test]
    #[ignore = "requires cef/build and bubblewrap"]
    fn helper_plays_mutes_and_resumes_a_tone() -> anyhow::Result<()> {
        let profile = tempfile::tempdir()?;
        let url = crate::test_page::serve(
            br#"<link rel="icon" href="data:,">
                <script>
                let audio;
                window.onclick = () => {
                    if (audio) return audio.close();
                    audio = new AudioContext();
                    const tone = audio.createOscillator();
                    tone.connect(audio.destination);
                    tone.start();
                };
                document.title = 'ready';
                </script>"#,
        )?;
        let mut command = Command::new("cef/helper");
        command
            .arg("--canopy")
            .env("CANOPY_WEB_DIR", profile.path())
            .env("PROBE_DIR", std::env::current_dir()?.join("target/cef"));
        let blocker =
            canopy::blocking::MobileBlocking::open_with_sources(profile.path(), vec![]).blocker;
        crate::filter::attach(&mut command, blocker)?;
        let mut socket = connect(&mut command)?;
        let (mut page, _frames) = Page::spawn(command)?;
        let events = page.events.clone();
        let wait_for = |name: &str, matches: fn(Event) -> bool| {
            let start = Instant::now();
            while !events.try_recv().is_ok_and(matches) {
                assert!(
                    start.elapsed() < Duration::from_secs(8),
                    "missing {name} event"
                );
                thread::sleep(Duration::from_millis(10));
            }
        };
        let tone = |socket: &mut File| -> io::Result<()> {
            let mut packet = [0; PACKET];
            for _ in 0..100 {
                assert!(ready(socket, 2000)?, "missing PCM");
                assert_eq!(socket.read(&mut packet)?, PACKET);
                assert_eq!(&packet[..4], &1u32.to_le_bytes());
                if packet[4..].as_chunks::<8>().0.iter().any(|frame| {
                    let left = f32::from_le_bytes(frame[..4].try_into().unwrap());
                    left.abs() > 0.1 && frame[..4] == frame[4..]
                }) {
                    return Ok(());
                }
            }
            panic!("silent PCM")
        };

        page.send(format!("load 1 {url}"));
        wait_for(
            "title",
            |event| matches!(event, Event::Title {title,..} if title == "ready"),
        );
        page.send("click 30 30".into());
        wait_for("playing", |event| {
            event
                == Event::Audio {
                    document: 1,
                    playing: true,
                }
        });
        tone(&mut socket)?;
        page.send("mute 1".into());
        let start = Instant::now();
        while ready(&socket, 200)? {
            assert_ne!(socket.read(&mut [0; PACKET])?, 0);
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "mute still sent PCM"
            );
        }
        page.send("mute 0".into());
        tone(&mut socket)?;
        page.send("click 30 30".into());
        wait_for("stopped", |event| {
            event
                == Event::Audio {
                    document: 1,
                    playing: false,
                }
        });
        Ok(())
    }
}
