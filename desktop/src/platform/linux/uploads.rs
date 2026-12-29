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

    pub(crate) fn prepare_drop(
        &self,
        paths: Vec<PathBuf>,
    ) -> impl Future<Output = Result<Selection>> + use<> {
        let root = self.root.path().to_owned();
        async move { Selection::prepare(&root, paths) }
    }

    pub(crate) fn publish_drop(
        &self,
        document: u32,
        id: u32,
        selection: Selection,
    ) -> Result<(String, Vec<PathBuf>)> {
        let key = format!("drop-{id}");
        let folder = self.drop_folder(document, id);
        let copies = selection
            .names
            .iter()
            .enumerate()
            .map(|(index, name)| folder.join(index.to_string()).join(name))
            .collect();
        Ok((self.publish(document, key, selection)?, copies))
    }

    fn drop_folder(&self, document: u32, id: u32) -> PathBuf {
        self.shared
            .join(document.to_string())
            .join(format!("drop-{id}"))
    }

    pub(crate) fn discard_drop(&self, document: u32, id: u32) {
        let _ = fs::remove_dir_all(self.drop_folder(document, id));
    }

    pub(crate) fn withdraw_drop(
        &self,
        document: u32,
        id: u32,
        copies: Vec<PathBuf>,
    ) -> Result<impl Iterator<Item = PathBuf> + use<>> {
        let folder = self.drop_folder(document, id);
        let cache = self
            .root
            .path()
            .parent()
            .context("Missing upload directory")?;
        let snapshot = tempfile::Builder::new()
            .prefix("canopy-import-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(cache)?;
        let relative = copies
            .iter()
            .map(|copy| copy.strip_prefix(&folder).map(Path::to_owned))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        fs::rename(&folder, snapshot.path().join("files"))?;
        Ok(relative
            .into_iter()
            .map(move |file| snapshot.path().join("files").join(file)))
    }

    fn publish(
        &self,
        document: u32,
        id: impl std::fmt::Display,
        selection: Selection,
    ) -> Result<String> {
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

pub(crate) struct Selection {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_drop_keeps_duplicate_names_and_cannot_overwrite_a_picker_choice() -> Result<()> {
        let root = tempfile::tempdir()?;
        let shared = root.path().join("shared");
        let uploads = Uploads { root, shared };
        let name = "a\nquit.png";
        let a = uploads.root.path().join(name);
        let b = uploads.root.path().join("other").join(name);
        fs::create_dir(b.parent().unwrap())?;
        fs::write(&a, "one")?;
        fs::write(&b, "two")?;
        let picker = Selection::prepare(uploads.root.path(), vec![a.clone()])?;
        uploads.publish(5, 1, picker)?;
        let drop = Selection::prepare(uploads.root.path(), vec![a, b])?;
        let (json, copies) = uploads.publish_drop(5, 1, drop)?;
        assert_eq!(json.lines().count(), 1);
        assert_eq!(
            serde_json::from_str::<Vec<String>>(&json)?,
            [
                format!("/tmp/probe/uploads/5/drop-1/0/{name}"),
                format!("/tmp/probe/uploads/5/drop-1/1/{name}"),
            ]
        );
        assert_eq!(fs::read_to_string(&copies[0])?, "one");
        assert_eq!(fs::read_to_string(&copies[1])?, "two");
        assert!(uploads.shared.join("5/1/0").join(name).is_file());
        uploads.end_document(5);
        assert!(!copies[0].exists() && !copies[1].exists());
        Ok(())
    }

    #[test]
    fn refused_drop_is_private_until_import_finishes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let shared = root.path().join("shared");
        let uploads = Uploads { root, shared };
        let source = uploads.root.path().join("picture.png");
        fs::write(&source, "selected")?;
        let selection = Selection::prepare(uploads.root.path(), vec![source.clone()])?;
        let (_, copies) = uploads.publish_drop(7, 9, selection)?;
        fs::write(&source, "replaced")?;
        let mut import = uploads.withdraw_drop(7, 9, copies)?;
        assert!(!uploads.shared.join("7/drop-9").exists());
        uploads.end_document(7);
        drop(uploads);
        let path = import.next().unwrap();
        assert_eq!(path.file_name().unwrap(), "picture.png");
        assert_eq!(fs::read_to_string(&path)?, "selected");
        drop(import);
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn cancelling_one_drop_leaves_other_choices_alone() -> Result<()> {
        let root = tempfile::tempdir()?;
        let shared = root.path().join("shared");
        let uploads = Uploads { root, shared };
        let path = uploads.root.path().join("file");
        fs::write(&path, "selected")?;
        for id in [1, 2] {
            let selection = Selection::prepare(uploads.root.path(), vec![path.clone()])?;
            uploads.publish_drop(7, id, selection)?;
        }
        uploads.discard_drop(7, 2);
        assert!(!uploads.shared.join("7/drop-2").exists());
        assert_eq!(
            fs::read_to_string(uploads.shared.join("7/drop-1/0/file"))?,
            "selected"
        );
        Ok(())
    }

    #[test]
    fn file_drop_rejects_directories_and_symlinks() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("link");
        let file = root.path().join("target");
        fs::write(&file, "private")?;
        std::os::unix::fs::symlink(&file, &path)?;
        assert!(Selection::prepare(root.path(), vec![file, path]).is_err());
        assert!(Selection::prepare(root.path(), vec![root.path().to_owned()]).is_err());
        Ok(())
    }
}
