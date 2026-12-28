use crate::app::Shell;
use anyhow::{Context as _, Result, ensure};
use gpui::{AppContext, Context, PathPromptOptions};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

pub(crate) struct Uploads {
    root: TempDir,
    shared: PathBuf,
}

impl Uploads {
    pub(crate) fn attach(command: &mut Command) -> Result<Self> {
        let cache = dirs::cache_dir().unwrap_or_else(std::env::temp_dir);
        fs::create_dir_all(&cache)?;
        let root = tempfile::Builder::new()
            .prefix("canopy-uploads-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(cache)?;
        let shared = root.path().join("shared");
        fs::create_dir(&shared)?;
        command.env("CANOPY_UPLOAD_DIR", shared.canonicalize()?);
        Ok(Self { root, shared })
    }

    pub(crate) fn end_document(&self, document: u32) {
        let _ = fs::remove_dir_all(self.shared.join(document.to_string()));
    }

    fn publish(&self, document: u32, id: u32, selection: Selection) -> Result<String> {
        let folder = self.shared.join(document.to_string());
        fs::create_dir_all(&folder)?;
        let paths = selection
            .names
            .iter()
            .enumerate()
            .map(|(index, name)| format!("/tmp/probe/uploads/{document}/{id}/{index}/{name}"))
            .collect::<Vec<_>>();
        let reply = serde_json::to_string(&paths)?;
        fs::rename(selection.staging.path(), folder.join(id.to_string()))?;
        Ok(reply)
    }
}

struct Selection {
    staging: TempDir,
    names: Vec<String>,
}

impl Selection {
    fn prepare(root: &Path, paths: Vec<PathBuf>) -> Result<Self> {
        let staging = tempfile::tempdir_in(root)?;
        let mut names = Vec::new();
        for (index, path) in paths.into_iter().enumerate() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .context("Invalid file name")?;
            let source = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
                .open(&path)?;
            let meta = source.metadata()?;
            ensure!(meta.is_file(), "Select a regular file");
            let dir = staging.path().join(index.to_string());
            fs::create_dir(&dir)?;
            let mut output = File::create_new(dir.join(name))?;
            if rustix::fs::ioctl_ficlone(&output, &source).is_err() {
                let copied = io::copy(&mut source.take(meta.len() + 1), &mut output)?;
                ensure!(copied == meta.len(), "The file changed while copying");
            }
            output.set_modified(meta.modified()?)?;
            names.push(name.to_owned());
        }
        Ok(Self { staging, names })
    }
}

impl Shell {
    pub(crate) fn choose_files(
        &mut self,
        document: u32,
        id: u32,
        multiple: bool,
        cx: &mut Context<Self>,
    ) {
        let reply = format!("files {document} {id} ");
        if self.page_input() != Some(document) || self.popup.is_some() {
            return self.page.send(format!("{reply}[]"));
        }
        let generation = self.page.generation;
        let Some(run) = self.page.run() else { return };
        let Some(uploads) = &run.uploads else {
            return self.page.send(format!("{reply}[]"));
        };
        let root = uploads.root.path().to_owned();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| {
            let selection: Result<Option<Selection>> = async {
                let Some(paths) = picker.await?? else {
                    return Ok(None);
                };
                ensure!(multiple || paths.len() <= 1, "Select a single file");
                let current = this.read_with(cx, |shell, _| {
                    shell.page.generation == generation
                        && shell.page_input() == Some(document)
                        && shell.popup.is_none()
                })?;
                if !current || paths.is_empty() {
                    return Ok(None);
                }
                cx.background_spawn(async move { Selection::prepare(&root, paths) })
                    .await
                    .map(Some)
            }
            .await;
            let _ = this.update(cx, |shell, cx| {
                if shell.page.generation != generation {
                    return;
                }
                let current = shell.page_input() == Some(document) && shell.popup.is_none();
                let Some(uploads) = shell.page.run().and_then(|run| run.uploads.as_ref()) else {
                    return;
                };
                let result = selection.and_then(|choice| match choice {
                    Some(files) if current => uploads.publish(document, id, files),
                    _ => Ok("[]".into()),
                });
                let paths = result.unwrap_or_else(|error| {
                    shell.notice(format!("Could not open files. {error}"));
                    cx.notify();
                    "[]".into()
                });
                shell.page.send(format!("{reply}{paths}"));
            });
        })
        .detach();
    }
}
