use super::Helper;
use crate::app::Shell;
use anyhow::{Context as _, Result, ensure};
use canopy::{
    address::web_url,
    browser::{Browser, VisitId},
    download::{Staging, file_name},
};
use gpui::{AppContext, Context};
use std::{
    collections::{HashMap, hash_map::Entry},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};
use url::Url;

pub(crate) struct Transfers {
    incoming: tempfile::TempDir,
    active: HashMap<u32, Transfer>,
    record_visits: bool,
}

struct Transfer {
    visit: Option<VisitId>,
    source: Option<Url>,
    name: String,
}

impl Transfers {
    pub(crate) fn is_active(&self) -> bool {
        !self.active.is_empty()
    }

    pub(crate) fn attach(command: &mut Command, helper: &Helper) -> Result<Self> {
        let mut builder = tempfile::Builder::new();
        builder
            .prefix("canopy-incoming-")
            .permissions(fs::Permissions::from_mode(0o700));
        let incoming = match helper {
            Helper::Profile(_) => builder.tempdir()?,
            Helper::Private => builder.tempdir_in("/dev/shm")?,
        };
        command.env("CANOPY_INCOMING_DIR", incoming.path().canonicalize()?);
        Ok(Self {
            incoming,
            active: HashMap::new(),
            record_visits: matches!(helper, Helper::Profile(_)),
        })
    }

    fn start(
        &mut self,
        id: u32,
        visit: Option<VisitId>,
        name: &str,
        url: Option<&str>,
    ) -> Option<&str> {
        let Entry::Vacant(slot) = self.active.entry(id) else {
            return None;
        };
        let visit = visit.filter(|_| self.record_visits);
        let transfer = slot.insert(Transfer {
            visit,
            source: visit
                .and(url)
                .and_then(|s| web_url(s).ok())
                .filter(|url| url.username().is_empty() && url.password().is_none()),
            name: file_name(name),
        });
        Some(&transfer.name)
    }

    fn finish(&mut self, id: u32, complete: bool) -> Result<Option<(Transfer, File)>> {
        let Some(transfer) = self.active.remove(&id) else {
            return Ok(None);
        };
        let path = self.incoming.path().join(id.to_string());
        if !complete {
            let _ = fs::remove_file(&path);
            let _ = fs::remove_file(path.with_extension("crdownload"));
            anyhow::bail!("The transfer of {} was interrupted.", transfer.name);
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path);
        fs::remove_file(&path)?;
        let file = file?;
        let meta = file.metadata()?;
        ensure!(meta.is_file() && meta.nlink() == 0, "Invalid download file");
        Ok(Some((transfer, file)))
    }
}

fn publish(file: File, directory: &Path, name: &str) -> Result<(PathBuf, u64)> {
    let size = file.metadata()?.len();
    let staging = Staging::new(directory)?;
    let mut output = File::create_new(staging.file())?;
    let copied = io::copy(&mut file.take(size + 1), &mut output)?;
    ensure!(copied == size, "The download changed while saving");
    Ok((staging.publish(name)?, copied))
}

impl Transfer {
    fn record(self, browser: &mut Browser, saved: Result<(PathBuf, u64)>) -> String {
        let (path, size) = match saved {
            Ok(saved) => saved,
            Err(error) => return format!("Could not save {}. {error}", self.name),
        };
        if let Some(visit) = self.visit
            && let Err(error) = browser.record_download(visit, &path, size, self.source.as_ref())
        {
            return format!(
                "Saved {}. Could not record download. {error}",
                path.display()
            );
        }
        format!(
            "Saved {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )
    }
}

impl Shell {
    pub(crate) fn download_started(&mut self, id: u32, name: String, url: Option<String>) {
        let visit = self.document.and(self.forest.current());
        if let Some(run) = self.page.run()
            && let Some(name) = run.transfers.start(id, visit, &name, url.as_deref())
        {
            let message = format!("Downloading {name}");
            self.notice(message);
        }
    }

    pub(crate) fn download_finished(&mut self, id: u32, complete: bool, cx: &mut Context<Self>) {
        let Some(run) = self.page.run() else { return };
        let (transfer, file) = match run.transfers.finish(id, complete) {
            Ok(Some(transfer)) => transfer,
            Ok(None) => return,
            Err(error) => return self.notice(format!("Download failed. {error}")),
        };
        let name = transfer.name.clone();
        let save = cx.background_spawn(async move {
            let directory = dirs::download_dir()
                .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
                .context("No Downloads folder is configured")?;
            publish(file, &directory, &name)
        });
        cx.spawn(async move |this, cx| {
            let saved = save.await;
            let _ = this.update(cx, |shell, cx| {
                let message = transfer.record(&mut shell.tree.browser, saved);
                shell.notice(message);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tree::{Act, Tree};
    use canopy::browser::NavigationTarget;
    use std::os::unix::fs::symlink;

    fn transfers() -> Result<Transfers> {
        Transfers::attach(
            &mut Command::new("cef/helper"),
            &Helper::Profile(PathBuf::new()),
        )
    }

    fn open(tree: &mut Tree, url: &str) -> Result<VisitId> {
        let url = tree
            .act(Act::Go(url.parse()?, NavigationTarget::Root))?
            .unwrap();
        tree.commit(true, url)?;
        Ok(tree.forest()?.current().unwrap())
    }

    #[test]
    fn concurrent_downloads_keep_their_starting_visits_and_never_overwrite_files() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let mut transfers = transfers()?;
        let directory = tempfile::tempdir()?;
        let folder = directory.path();
        fs::write(folder.join("report.txt"), b"original")?;

        let first = open(&mut tree, "https://a.test/")?;
        let source = "https://a.test/file";
        transfers.start(7, Some(first), "../../report.txt", Some(source));
        let second = open(&mut tree, "https://b.test/")?;
        assert!(
            transfers
                .start(7, Some(second), "retry.txt", None)
                .is_none()
        );
        transfers.start(9, Some(second), "report.txt", None);
        for (id, bytes) in [(9, "second"), (7, "first")] {
            assert!(transfers.is_active());
            fs::write(transfers.incoming.path().join(id.to_string()), bytes)?;
            let (transfer, file) = transfers.finish(id, true)?.unwrap();
            let saved = publish(file, folder, &transfer.name);
            transfer.record(&mut tree.browser, saved);
            assert!(transfers.finish(id, true)?.is_none());
        }
        assert!(!transfers.is_active());

        let rows = tree.browser.downloads()?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].visit, second);
        assert_eq!(rows[0].source, None);
        assert_eq!(rows[0].path, folder.join("report (1).txt"));
        assert_eq!(fs::read(&rows[0].path)?, b"second");
        assert_eq!(rows[1].visit, first);
        assert_eq!(rows[1].source, Some(source.parse()?));
        assert_eq!(rows[1].size, 5);
        assert_eq!(rows[1].path, folder.join("report (2).txt"));
        assert_eq!(fs::read(&rows[1].path)?, b"first");
        assert_eq!(fs::read(folder.join("report.txt"))?, b"original");
        assert_eq!(fs::read_dir(transfers.incoming.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn an_attachment_without_a_page_saves_without_creating_a_visit() -> Result<()> {
        let mut tree = Tree::open(Path::new(":memory:"))?;
        let source = "https://a.test/file";
        tree.act(Act::Go(source.parse()?, NavigationTarget::Root))?;
        tree.failed();
        let mut transfers = transfers()?;
        transfers.start(1, tree.forest()?.current(), "file", Some(source));
        fs::write(transfers.incoming.path().join("1"), b"contents")?;
        let folder = tempfile::tempdir()?;
        let (transfer, file) = transfers.finish(1, true)?.unwrap();
        let saved = publish(file, folder.path(), &transfer.name);
        transfer.record(&mut tree.browser, saved);
        assert_eq!(fs::read(folder.path().join("file"))?, b"contents");
        assert!(tree.forest()?.tabs().is_empty());
        assert!(tree.browser.downloads()?.is_empty());
        Ok(())
    }

    #[test]
    fn private_download_keeps_the_file_without_its_source_or_history() -> Result<()> {
        let mut tree = Tree::new(Browser::in_memory()?);
        let visit = open(&mut tree, "https://private.test/")?;
        let mut transfers = Transfers::attach(&mut Command::new("cef/helper"), &Helper::Private)?;
        let incoming = transfers.incoming.path().to_owned();
        transfers.start(1, Some(visit), "file", Some("https://private.test/source"));
        fs::write(incoming.join("1"), b"keep")?;
        let (transfer, file) = transfers.finish(1, true)?.unwrap();
        assert!(transfer.source.is_none());
        let folder = tempfile::tempdir()?;
        transfer.record(&mut tree.browser, publish(file, folder.path(), "file"));
        drop(transfers);
        assert!(!incoming.exists());
        assert_eq!(fs::read(folder.path().join("file"))?, b"keep");
        assert!(tree.browser.downloads()?.is_empty());
        Ok(())
    }

    #[test]
    fn rejects_links_and_special_files_and_discards_partial_transfers() -> Result<()> {
        let mut transfers = transfers()?;
        let incoming = transfers.incoming.path().to_owned();
        assert_eq!(incoming.metadata()?.mode() & 0o077, 0);
        let outside = tempfile::NamedTempFile::new_in(incoming.parent().unwrap())?;
        fs::write(outside.path(), b"private")?;
        symlink(outside.path(), incoming.join("1"))?;
        fs::hard_link(outside.path(), incoming.join("2"))?;
        let _socket = std::os::unix::net::UnixListener::bind(incoming.join("3"))?;
        for id in 1..=3 {
            transfers.start(id, None, "file", None);
            assert!(transfers.finish(id, true).is_err());
        }
        assert_eq!(fs::read(outside.path())?, b"private");
        transfers.start(4, None, "partial", None);
        fs::write(incoming.join("4.crdownload"), b"partial")?;
        assert!(transfers.finish(4, false).is_err());
        assert_eq!(fs::read_dir(&incoming)?.count(), 0);
        fs::write(incoming.join("abandoned"), b"leftover")?;
        drop(transfers);
        assert!(!incoming.exists());
        Ok(())
    }
}
