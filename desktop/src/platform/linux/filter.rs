use canopy::blocking::RequestBlocker;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    process::Command,
    thread,
};

const HELPER_FD: libc::c_int = 3;
const MAX_QUERY: u64 = 64 * 1024;

pub(crate) fn attach(
    command: &mut Command,
    blocker: RequestBlocker,
) -> io::Result<async_channel::Receiver<()>> {
    let (parent, helper) = UnixStream::pair()?;
    let (done, disconnected) = async_channel::bounded(1);
    thread::Builder::new()
        .name("request-filter".into())
        .spawn(move || {
            let _ = serve(parent, blocker);
            let _ = done.try_send(());
        })?;

    // SAFETY: Only async-signal-safe calls run after fork. dup2(fd, fd)
    // leaves close-on-exec set, so that case needs fcntl.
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
    Ok(disconnected)
}

fn serve(socket: UnixStream, blocker: RequestBlocker) -> io::Result<()> {
    let mut reader = BufReader::new(socket);
    let mut query = String::new();
    loop {
        query.clear();
        reader.by_ref().take(MAX_QUERY).read_line(&mut query)?;
        let Some(line) = query.strip_suffix('\n') else {
            return Ok(());
        };
        let fields: Vec<_> = line.splitn(5, '\t').collect();
        let [top, url, method, dest] = fields.as_slice() else {
            return Ok(());
        };
        let block = blocker.blocks_subresource(top, url, method, Some(dest), None);
        reader.get_mut().write_all(&[u8::from(block)])?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canopy::blocking::{LISTS_FOLDER, Manifest, MobileBlocking, Record, Source, engine};
    use std::time::{Duration, SystemTime};

    #[test]
    fn helper_uses_the_live_blocker_with_exact_origins_and_destinations() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path().join(LISTS_FOLDER);
        let source = Source::new("https://lists.test/ads.txt".parse()?);
        let id = source.next_identifier();
        let record = Record::new(id.clone(), SystemTime::now());
        Manifest([(source.id.clone(), record)].into()).save(&folder)?;
        let rules = engine::compile(&["[Adblock Plus 2.0]\n||ads.test^$script".into()]);
        engine::save_cache(&folder, &engine::cache_key(&[&id]), &rules)?;
        let (mut prefs, blocker, refresher) =
            MobileBlocking::open_with_sources(dir.path(), vec![source]).into_parts();

        let mut command = Command::new("sh");
        command.args([
            "-c",
            r#"printf '%s\thttps://ads.test/x\tGET\t%s\n' \
                    https://news.test:8443 script \
                    https://news.test script \
                    https://news.test image >&3
               timeout 5 head -c 3 <&3"#,
        ]);
        attach(&mut command, blocker)?;
        assert!(refresher.load_cached());
        prefs.set_site(
            canopy::address::WebOrigin::of(&"https://news.test:8443".parse()?).unwrap(),
            false,
        )?;
        let output = command.output()?;
        assert!(output.status.success());
        assert_eq!(output.stdout, [0, 1, 0]);
        Ok(())
    }

    #[test]
    fn closes_on_unterminated_oversized_input() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut helper, parent) = UnixStream::pair()?;
        helper.set_read_timeout(Some(Duration::from_secs(5)))?;
        let blocker = MobileBlocking::open_with_sources(dir.path(), vec![]).blocker;
        let server = thread::spawn(move || serve(parent, blocker));
        helper.write_all(&vec![b'x'; MAX_QUERY as usize])?;
        assert_eq!(helper.read(&mut [0])?, 0);
        server.join().unwrap()
    }
}
