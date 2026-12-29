use super::Helper;
use crate::app::Shell;
use anyhow::{Context as _, Result, ensure};
use canopy::{
    address::web_url,
    browser::{Browser, VisitId},
    download::{Staging, file_name},
};
use canopy_desktop::page::DownloadState;
use gpui::{AppContext, Context};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};
use url::Url;

pub(crate) struct Transfers {
    incoming: tempfile::TempDir,
    active: BTreeMap<u32, Transfer>,
    record_visits: bool,
}

struct Transfer {
    visit: Option<VisitId>,
    source: Option<Url>,
    name: String,
    received: u64,
    total: Option<u64>,
}

enum Finished {
    Save(Transfer, File),
    Canceled(String),
    Interrupted(String),
}

impl Transfers {
    pub(crate) fn is_active(&self) -> bool {
        !self.active.is_empty()
    }

    pub(crate) fn rows(&self) -> impl Iterator<Item = (u32, &str, String)> {
        self.active.iter().map(|(&id, transfer)| {
            let received = bytes(transfer.received);
            let progress = match transfer.total {
                Some(total) => format!("{received} of {}", bytes(total)),
                None => received,
            };
            (id, transfer.name.as_str(), progress)
        })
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
            active: BTreeMap::new(),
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
            received: 0,
            total: None,
        });
        Some(&transfer.name)
    }

    fn update(&mut self, id: u32, state: DownloadState) -> Result<Option<Finished>> {
        let Entry::Occupied(mut entry) = self.active.entry(id) else {
            return Ok(None);
        };
        if let DownloadState::Progress { received, total } = state {
            let transfer = entry.get_mut();
            transfer.received = received;
            transfer.total = (total > 0).then_some(total);
            return Ok(None);
        }
        let mut transfer = entry.remove();
        let path = self.incoming.path().join(id.to_string());
        let DownloadState::Complete { received } = state else {
            let _ = fs::remove_file(&path);
            let _ = fs::remove_file(path.with_extension("crdownload"));
            return Ok(Some(if state == DownloadState::Canceled {
                Finished::Canceled(transfer.name)
            } else {
                Finished::Interrupted(transfer.name)
            }));
        };
        transfer.received = received;
        let file = self.take(&id.to_string(), received)?;
        Ok(Some(Finished::Save(transfer, file)))
    }

    pub(super) fn take(&self, name: &str, size: u64) -> Result<File> {
        let path = self.incoming.path().join(name);
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path);
        fs::remove_file(&path)?;
        let file = file?;
        let meta = file.metadata()?;
        ensure!(meta.is_file() && meta.nlink() == 0, "Invalid file");
        ensure!(meta.len() == size, "Incomplete file");
        Ok(file)
    }
}

fn bytes(count: u64) -> String {
    for (unit, size) in [("GiB", 1 << 30), ("MiB", 1 << 20), ("KiB", 1 << 10)] {
        if count >= size {
            return format!("{:.1} {unit}", count as f64 / size as f64);
        }
    }
    format!("{count} B")
}

fn publish(file: File, directory: &Path, name: &str, size: u64) -> Result<(PathBuf, u64)> {
    let staging = Staging::new(directory)?;
    let mut output = File::create_new(staging.file())?;
    let copied = io::copy(&mut file.take(size.saturating_add(1)), &mut output)?;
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
            self.refresh_downloads();
        }
    }

    pub(crate) fn download_updated(
        &mut self,
        id: u32,
        state: DownloadState,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.page.run() else { return };
        let update = run.transfers.update(id, state);
        self.refresh_downloads();
        let (transfer, file) = match update {
            Ok(Some(Finished::Save(transfer, file))) => (transfer, file),
            Ok(Some(Finished::Canceled(name))) => return self.notice(format!("Canceled {name}")),
            Ok(Some(Finished::Interrupted(name))) => {
                return self.notice(format!("Download interrupted. {name}"));
            }
            Ok(None) => return,
            Err(error) => return self.notice(format!("Download failed. {error}")),
        };
        let name = transfer.name.clone();
        let size = transfer.received;
        let save = cx.background_spawn(async move {
            let directory = dirs::download_dir()
                .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
                .context("No Downloads folder is configured")?;
            publish(file, &directory, &name, size)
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

    fn completed(transfers: &mut Transfers, id: u32, received: u64) -> Result<(Transfer, File)> {
        let Some(Finished::Save(transfer, file)) =
            transfers.update(id, DownloadState::Complete { received })?
        else {
            anyhow::bail!("Expected a completed download")
        };
        Ok((transfer, file))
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
            let (transfer, file) = completed(&mut transfers, id, bytes.len() as u64)?;
            let saved = publish(file, folder, &transfer.name, transfer.received);
            transfer.record(&mut tree.browser, saved);
            assert!(
                transfers
                    .update(
                        id,
                        DownloadState::Complete {
                            received: bytes.len() as u64
                        }
                    )?
                    .is_none()
            );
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
    fn cancel_only_removes_the_selected_transfer_in_its_helper() -> Result<()> {
        let mut first = transfers()?;
        let mut second = transfers()?;
        for transfers in [&mut first, &mut second] {
            transfers.start(7, None, "file", None);
            transfers.update(
                7,
                DownloadState::Progress {
                    received: 5 << 30,
                    total: 0,
                },
            )?;
        }
        first.start(8, None, "file", None);
        first.update(
            8,
            DownloadState::Progress {
                received: 128 << 10,
                total: 256 << 10,
            },
        )?;
        assert_eq!(
            first.rows().collect::<Vec<_>>(),
            [
                (7, "file", "5.0 GiB".to_owned()),
                (8, "file", "128.0 KiB of 256.0 KiB".to_owned()),
            ]
        );
        fs::write(first.incoming.path().join("7.crdownload"), b"partial")?;
        fs::write(first.incoming.path().join("7"), b"partial")?;
        assert!(matches!(
            first.update(7, DownloadState::Canceled)?,
            Some(Finished::Canceled(_))
        ));
        assert_eq!(fs::read_dir(first.incoming.path())?.count(), 0);
        assert!(
            first
                .update(7, DownloadState::Complete { received: 7 })?
                .is_none()
        );
        assert_eq!(first.rows().next().unwrap().0, 8);
        assert_eq!(second.rows().next().unwrap().0, 7);
        Ok(())
    }

    #[test]
    fn a_short_staging_file_cannot_be_published() -> Result<()> {
        let mut transfers = transfers()?;
        transfers.start(1, None, "file", None);
        fs::write(transfers.incoming.path().join("1"), b"truncated")?;
        assert!(
            transfers
                .update(1, DownloadState::Complete { received: 10 })
                .is_err()
        );
        assert!(!transfers.is_active());
        assert_eq!(fs::read_dir(transfers.incoming.path())?.count(), 0);

        let directory = tempfile::tempdir()?;
        transfers.start(2, None, "file", None);
        let mut writer = File::create(transfers.incoming.path().join("2"))?;
        io::Write::write_all(&mut writer, b"complete")?;
        let (transfer, file) = completed(&mut transfers, 2, 8)?;
        writer.set_len(3)?;
        assert!(publish(file, directory.path(), &transfer.name, transfer.received).is_err());
        assert_eq!(fs::read_dir(directory.path())?.count(), 0);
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
        let (transfer, file) = completed(&mut transfers, 1, 8)?;
        let saved = publish(file, folder.path(), &transfer.name, transfer.received);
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
        let (transfer, file) = completed(&mut transfers, 1, 4)?;
        assert!(transfer.source.is_none());
        let folder = tempfile::tempdir()?;
        let saved = publish(file, folder.path(), &transfer.name, transfer.received);
        transfer.record(&mut tree.browser, saved);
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
            assert!(
                transfers
                    .update(id, DownloadState::Complete { received: 7 })
                    .is_err()
            );
        }
        assert_eq!(fs::read(outside.path())?, b"private");
        transfers.start(4, None, "partial", None);
        fs::write(incoming.join("4.crdownload"), b"partial")?;
        assert!(matches!(
            transfers.update(4, DownloadState::Interrupted)?,
            Some(Finished::Interrupted(_))
        ));
        assert_eq!(fs::read_dir(&incoming)?.count(), 0);
        fs::write(incoming.join("abandoned"), b"leftover")?;
        drop(transfers);
        assert!(!incoming.exists());
        Ok(())
    }
}
