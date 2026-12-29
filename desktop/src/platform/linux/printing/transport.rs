use anyhow::{Context as _, Result, ensure};
use rustix::{
    fs::{OFlags, fcntl_getfl},
    net::{self, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags},
};
use std::{
    fs::File,
    io::{self, IoSliceMut},
    mem::MaybeUninit,
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileExt, MetadataExt},
            net::UnixDatagram,
            process::CommandExt,
        },
    },
    process::Command,
};

const HELPER_FD: libc::c_int = 7;

pub(in crate::app) fn attach(command: &mut Command) -> io::Result<UnixDatagram> {
    let (socket, helper) = UnixDatagram::pair()?;
    unsafe {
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
    Ok(socket)
}

pub(super) fn receive(socket: &UnixDatagram, document: u32, id: u32) -> Result<File> {
    let mut packet = [0; 8];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let message = net::recvmsg(
        socket,
        &mut [IoSliceMut::new(&mut packet)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC | RecvFlags::DONTWAIT,
    )?;
    ensure!(
        !message
            .flags
            .intersects(ReturnFlags::TRUNC | ReturnFlags::CTRUNC)
    );
    ensure!(
        message.bytes == packet.len()
            && packet[..4] == document.to_ne_bytes()
            && packet[4..] == id.to_ne_bytes()
    );
    let Some(RecvAncillaryMessage::ScmRights(mut rights)) = control.drain().next() else {
        anyhow::bail!("Missing print document");
    };
    let file = File::from(rights.next().context("Missing PDF")?);
    ensure!(rights.next().is_none());
    checked(file)
}

pub(super) fn checked(file: File) -> Result<File> {
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.nlink() == 0 && (5..=512 << 20).contains(&meta.len()));
    ensure!(fcntl_getfl(&file)? & OFlags::ACCMODE == OFlags::RDONLY);
    let mut header = [0; 5];
    file.read_exact_at(&mut header, 0)?;
    ensure!(&header == b"%PDF-");
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
    use std::{
        io::{IoSlice, Write},
        os::fd::AsFd,
    };

    #[test]
    fn only_a_matching_unlinked_read_only_pdf_can_be_submitted_once() -> Result<()> {
        let (host, peer) = UnixDatagram::pair()?;
        let send = |file: &File| -> Result<()> {
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
            let mut control = SendAncillaryBuffer::new(&mut space);
            let fds = [file.as_fd()];
            assert!(control.push(SendAncillaryMessage::ScmRights(&fds)));
            net::sendmsg(
                &peer,
                &[IoSlice::new(
                    &[1u32.to_ne_bytes(), 2u32.to_ne_bytes()].concat(),
                )],
                &mut control,
                SendFlags::empty(),
            )?;
            Ok(())
        };
        let mut source = tempfile::NamedTempFile::new()?;
        let reader = File::open(source.path())?;
        source.write_all(b"%PDF-1.7")?;
        send(&reader)?;
        assert!(receive(&host, 1, 2).is_err());
        let writer = source.into_file();
        send(&writer)?;
        assert!(receive(&host, 1, 2).is_err());
        send(&reader)?;
        assert!(receive(&host, 1, 3).is_err());
        send(&reader)?;
        assert!(receive(&host, 2, 2).is_err());
        send(&reader)?;
        let file = receive(&host, 1, 2)?;
        assert_eq!(io::read_to_string(file)?, "%PDF-1.7");
        assert!(receive(&host, 1, 2).is_err());
        writer.set_len((512 << 20) + 1)?;
        send(&reader)?;
        assert!(receive(&host, 1, 2).is_err());
        writer.set_len(5)?;
        writer.write_all_at(b"other", 0)?;
        send(&reader)?;
        assert!(receive(&host, 1, 2).is_err());
        Ok(())
    }

    #[test]
    fn oversized_packets_and_extra_descriptors_are_rejected() -> Result<()> {
        let (host, peer) = UnixDatagram::pair()?;
        let mut source = tempfile::NamedTempFile::new()?;
        source.write_all(b"%PDF-")?;
        let file = File::open(source.path())?;
        drop(source);
        for (size, count) in [(9, 1), (8, 2), (8, 3)] {
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(3))];
            let mut control = SendAncillaryBuffer::new(&mut space);
            let fds = [file.as_fd(); 3];
            assert!(control.push(SendAncillaryMessage::ScmRights(&fds[..count])));
            net::sendmsg(
                &peer,
                &[IoSlice::new(&[0; 9][..size])],
                &mut control,
                SendFlags::empty(),
            )?;
            assert!(receive(&host, 0, 0).is_err());
        }
        Ok(())
    }
}
