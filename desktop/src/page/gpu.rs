mod display;
mod gbm;
mod vulkan;

use super::Delivery;
pub(super) use display::Display;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use rustix::net::{self, SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
use std::io::{self, IoSlice, Read};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use vulkan::Importer;

pub(super) struct Channel {
    socket: OwnedFd,
    mode: Mode,
}

enum Mode {
    Starting,
    Active(Importer),
    Readback,
}

impl Channel {
    pub fn new(socket: OwnedFd) -> Self {
        Self {
            socket,
            mode: Mode::Starting,
        }
    }

    fn fallback(&mut self, reason: impl std::fmt::Display) {
        eprintln!("Canopy: using CEF readback ({reason})");
        self.mode = Mode::Readback;
    }

    pub fn frame(
        &mut self,
        width: u32,
        height: u32,
        reply: &mut (impl Read + AsFd),
    ) -> io::Result<Delivery> {
        let starting = matches!(self.mode, Mode::Starting);
        let renderer = gpui_renderer_wgpu::frame_device();
        match (&self.mode, renderer) {
            (Mode::Starting, Some((device, queue))) => match Importer::new(device, queue) {
                Ok(importer) => self.mode = Mode::Active(importer),
                Err(error) => self.fallback(error),
            },
            (Mode::Active(_), None) => self.fallback("renderer unavailable"),
            (Mode::Active(importer), Some((device, _)))
                if !Arc::ptr_eq(&device, &importer.device) =>
            {
                self.fallback("renderer changed");
            }
            _ => {}
        }
        let Mode::Active(importer) = &self.mode else {
            exchange(&self.socket, None, reply)?;
            return Ok(Delivery::Readback);
        };
        let target = match importer.allocate(width, height) {
            Ok(target) => target,
            Err(error) => {
                exchange(&self.socket, None, reply)?;
                self.fallback(error);
                return Ok(Delivery::Readback);
            }
        };
        if !exchange(&self.socket, Some(&target.plane), reply)? {
            drop(target);
            self.fallback("CEF could not draw into a shared image");
            return Ok(Delivery::Readback);
        }
        let texture = match importer.acquire(target) {
            Ok(texture) => texture,
            Err(error) => {
                self.fallback(error);
                return Ok(Delivery::Dropped);
            }
        };
        let token = Arc::new(RenderImage::new([Frame::new(RgbaImage::new(1, 1))]));
        gpui_renderer_wgpu::register_frame(&token, &importer.device, texture);
        if starting {
            eprintln!("Canopy: presenting GPU frames");
        }
        Ok(Delivery::Texture(token))
    }
}

fn exchange(
    socket: &OwnedFd,
    plane: Option<&gbm::Plane>,
    stream: &mut (impl Read + AsFd),
) -> io::Result<bool> {
    let mut packet = [0; 16];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    let rights;
    if let Some(plane) = plane {
        packet[..4].copy_from_slice(&plane.stride.to_le_bytes());
        packet[4..8].copy_from_slice(&plane.offset.to_le_bytes());
        packet[8..].copy_from_slice(&plane.modifier.to_le_bytes());
        rights = [plane.fd.as_fd()];
        assert!(control.push(SendAncillaryMessage::ScmRights(&rights)));
    }
    let sent = net::sendmsg(
        socket,
        &[IoSlice::new(&packet)],
        &mut control,
        SendFlags::NOSIGNAL | SendFlags::DONTWAIT,
    );
    let offered = matches!(sent, Ok(16));
    if !offered {
        let _ = net::shutdown(socket, net::Shutdown::Both);
    }
    // CEF replies on the page stream so a lost descriptor socket still permits readback.
    use rustix::event::{PollFd, PollFlags, poll};
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let timeout = remaining.try_into().unwrap();
        match poll(&mut [PollFd::new(stream, PollFlags::IN)], Some(&timeout)) {
            Ok(0) => return Err(io::ErrorKind::TimedOut.into()),
            Ok(_) => break,
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        }
    }
    let mut reply = [0];
    stream.read_exact(&mut reply)?;
    match reply[0] {
        0 => Ok(false),
        1 if offered && plane.is_some() => Ok(true),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid CEF texture reply",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::net::{AddressFamily, RecvFlags, SocketFlags, SocketType};

    fn replies(bytes: &[u8]) -> std::os::unix::net::UnixStream {
        use std::{io::Write, os::unix::net::UnixStream};
        let (reader, mut writer) = UnixStream::pair().unwrap();
        writer.write_all(bytes).unwrap();
        reader
    }

    fn pair() -> (OwnedFd, OwnedFd) {
        net::socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC,
            None,
        )
        .unwrap()
    }

    #[test]
    fn software_offer_cannot_be_acknowledged_as_a_texture() {
        for reply in [1, 2] {
            let (host, peer) = pair();
            assert_eq!(
                exchange(&host, None, &mut replies(&[reply]))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidData
            );
            let mut offer = [1; 16];
            assert_eq!(
                net::recv(&peer, &mut offer, RecvFlags::TRUNC).unwrap().1,
                16
            );
            assert_eq!(offer, [0; 16]);
        }
    }

    #[test]
    fn disconnected_socket_keeps_the_pixel_stream_aligned() {
        let (host, peer) = pair();
        drop(peer);
        let mut reply = replies(&[0, 3, 4, 5, 255]);
        assert!(!exchange(&host, None, &mut reply).unwrap());
        let mut pixels = [0; 4];
        reply.read_exact(&mut pixels).unwrap();
        assert_eq!(pixels, [3, 4, 5, 255]);
        assert!(exchange(&host, None, &mut reply).is_err());
    }

    #[test]
    #[ignore = "requires desktop/cef/build, Weston and a Vulkan GPU"]
    fn reuses_retired_planes_and_survives_socket_loss() -> anyhow::Result<()> {
        use crate::page::Record;
        use gpui::block_on;
        use gpui_renderer_wgpu::wgpu;
        use std::{
            fs,
            os::unix::fs::MetadataExt,
            process::{Command, Stdio},
        };

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = block_on(instance.request_adapter(&Default::default()))?;
        let (device, queue) = block_on(adapter.request_device(&Default::default()))?;
        let device = Arc::new(device);
        let queue = Arc::new(queue);
        let _atlas = gpui_renderer_wgpu::WgpuAtlas::new(
            device.clone(),
            queue.clone(),
            wgpu::TextureFormat::Bgra8Unorm,
        );
        let importer = Importer::new(device, queue)?;
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("fixture.html"),
            r#"<body style="background:#123456">
            <script>let n = 0; setInterval(() => document.body.textContent = ++n, 30)</script>"#,
        )?;
        let mut command = Command::new("cef/helper");
        command
            .env("PROBE_DIR", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let (_display, socket) = Display::connect(&mut command).expect("GPU connection");
        let mut child = command.spawn()?;
        let mut output = child.stdout.take().unwrap();
        let mut planes = std::collections::HashSet::new();
        let mut held = None;
        let result = (|| -> anyhow::Result<()> {
            for i in 0..24 {
                let frame = Record::read_with(&mut output, |w, h, reply| {
                    let target = importer.allocate(w, h).map_err(io::Error::other)?;
                    let inode = fs::File::from(target.plane.fd.try_clone()?)
                        .metadata()?
                        .ino();
                    let copied = exchange(&socket, Some(&target.plane), reply)?;
                    if !copied {
                        return Ok(Delivery::Readback);
                    }
                    if held
                        .as_ref()
                        .is_some_and(|(reserved, _)| inode == *reserved)
                    {
                        return Err(io::Error::other("reused a live image"));
                    }
                    planes.insert(inode);
                    let texture = importer.acquire(target).map_err(io::Error::other)?;
                    if held.is_none() {
                        held = Some((inode, texture));
                    }
                    Ok(Delivery::Dropped)
                })?;
                anyhow::ensure!(
                    matches!(frame, Record::Dropped),
                    "no GPU image at frame {i}"
                );
            }
            eprintln!(
                "{} distinct DMA-BUFs over 24 paints with one image held",
                planes.len()
            );
            anyhow::ensure!(
                planes.len() < 12,
                "allocated {} planes for 24 frames",
                planes.len()
            );
            net::shutdown(&socket, net::Shutdown::Both)?;
            let mut channel = Channel::new(socket);
            channel.mode = Mode::Active(importer);
            for _ in 0..2 {
                let Record::Frame(update) =
                    Record::read_with(&mut output, |w, h, reply| channel.frame(w, h, reply))?
                else {
                    anyhow::bail!("missing readback after disconnect");
                };
                anyhow::ensure!(matches!(channel.mode, Mode::Readback));
                let bytes = update.image.as_bytes(0).unwrap();
                anyhow::ensure!(
                    bytes.ends_with(&[0x56, 0x34, 0x12, 255]),
                    "wrong readback color"
                );
            }
            Ok(())
        })();
        drop(child.stdin.take());
        io::copy(&mut output, &mut io::sink())?;
        let status = child.wait()?;
        result?;
        anyhow::ensure!(status.success());
        Ok(())
    }
}
