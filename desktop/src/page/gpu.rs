mod display;
mod gbm;
mod vulkan;

pub(super) use display::Display;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use rustix::net::{self, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
use std::io::{self, IoSlice};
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

    pub fn frame(&mut self, width: u32, height: u32) -> io::Result<Option<Arc<RenderImage>>> {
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
            exchange(&self.socket, None)?;
            return Ok(None);
        };
        let target = match importer.allocate(width, height) {
            Ok(target) => target,
            Err(error) => {
                exchange(&self.socket, None)?;
                self.fallback(error);
                return Ok(None);
            }
        };
        if !exchange(&self.socket, Some(&target.plane))? {
            drop(target);
            self.fallback("CEF could not draw into a shared image");
            return Ok(None);
        }
        let texture = target.acquire().map_err(io::Error::other)?;
        let token = Arc::new(RenderImage::new([Frame::new(RgbaImage::new(1, 1))]));
        gpui_renderer_wgpu::register_frame(&token, &importer.device, texture);
        if starting {
            eprintln!("Canopy: presenting GPU frames");
        }
        Ok(Some(token))
    }
}

fn exchange(socket: &OwnedFd, plane: Option<&gbm::Plane>) -> io::Result<bool> {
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
        SendFlags::NOSIGNAL,
    )?;
    if sent != packet.len() {
        return Err(io::ErrorKind::WriteZero.into());
    }
    let mut reply = [0; 1];
    let (_, count) = net::recv(socket, &mut reply, RecvFlags::TRUNC)?;
    match (count, reply[0]) {
        (1, 0) => Ok(false),
        (1, 1) if plane.is_some() => Ok(true),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid CEF texture reply",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::net::{AddressFamily, SocketFlags, SocketType};

    #[test]
    fn software_offer_cannot_be_acknowledged_as_a_texture() {
        for reply in [&[1][..], &[0, 1], &[2]] {
            let (host, peer) = net::socketpair(
                AddressFamily::UNIX,
                SocketType::SEQPACKET,
                SocketFlags::CLOEXEC,
                None,
            )
            .unwrap();
            net::send(&peer, reply, SendFlags::NOSIGNAL).unwrap();
            assert_eq!(
                exchange(&host, None).unwrap_err().kind(),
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
}
