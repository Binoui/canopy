use std::io::Read;

use anyhow::ensure;

use super::*;

const ORPHAN_GRACE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Action {
    Upload(PathBuf),
    Download,
    Delete,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Transfer {
    pub(crate) action: Action,
    hash: String,
    part: Part,
    dir: PathBuf,
    account: String,
    epoch: u32,
}

pub(crate) enum Completion {
    Uploaded,
    Downloaded(Staged),
    Deleted,
    Failed(&'static str),
}

impl Transfer {
    pub(crate) fn identity(&self) -> (&str, &str) {
        (&self.hash, self.part.name())
    }

    pub(crate) fn limit(&self) -> usize {
        self.part.byte_limit()
    }

    pub(crate) fn read(&self, path: &Path) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(self.limit() as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= self.limit(), "Image file is too large");
        match self.part {
            Part::Preview => {
                files::decode(&bytes, Part::Preview)?;
            }
            Part::Original => ensure!(files::digest(&bytes) == self.hash, "Original has changed"),
        }
        Ok(bytes)
    }

    pub(crate) fn stage(&self, bytes: &[u8]) -> Result<Completion> {
        if self.part == Part::Original {
            ensure!(files::digest(bytes) == self.hash, "Incorrect image");
        }
        let (_, extension) = files::decode(bytes, self.part)?;
        Ok(Completion::Downloaded(Staged::new(
            &self.dir, &self.hash, self.part, extension, bytes,
        )?))
    }
}

impl Browser {
    pub(crate) fn image_retry_at(&self) -> Result<Option<i64>> {
        Ok(self.connection.query_row(
            "SELECT min(retry_at) FROM image_transfers WHERE retry_at>?1",
            [now_ms()?],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn next_image_transfer(
        &self,
        account: &str,
        epoch: u32,
        cleanup: bool,
    ) -> Result<Option<Transfer>> {
        self.image_transfer(account, epoch, cleanup, None)
    }

    fn image_transfer(
        &self,
        account: &str,
        epoch: u32,
        cleanup: bool,
        current: Option<&Transfer>,
    ) -> Result<Option<Transfer>> {
        let now = now_ms()?;
        let mut stmt = self.connection.prepare_cached(
            "SELECT i.hash, part, extension, orphaned_at IS NOT NULL
             FROM image_transfers t JOIN image_files i USING(hash)
             CROSS JOIN image_settings s CROSS JOIN image_context c
             WHERE i.account=?1 AND i.account=c.account AND retry_at<=?2
             AND (?3 IS NULL OR (i.hash=?3 AND t.part=?4))
             AND ((orphaned_at IS NULL AND (
                (extension IS NOT NULL AND imported AND remote_epoch IS NOT ?5 AND (part='preview' OR s.sync))
                OR (extension IS NULL AND (
                    part='preview' OR keep OR demand='requested' OR i.hash IN offline_images
                    OR (demand='auto' AND (download='always' OR (download='wifi' AND wifi)))
                ))
             )) OR (
                 ?6 AND orphaned_at <= ?7 AND NOT keep AND remote_epoch=?5
                 AND NOT EXISTS (SELECT 1 FROM visits WHERE url GLOB 'canopy:image/*' AND url='canopy:image/'||i.hash)
                 AND (SELECT min(g.value IS 'true' AND g.out_seq IS NULL)
                      FROM sync_ledger u LEFT JOIN sync_ledger g ON u.entity=g.entity AND g.field='gone'
                      WHERE u.field='url' AND u.value=json_quote('canopy:image/'||i.hash))
             ))
             ORDER BY orphaned_at IS NOT NULL, demand='requested' DESC, part='preview' DESC, keep DESC, retry_at
             LIMIT 1")?;
        let candidate = stmt
            .query_row(
                params![
                    account,
                    now,
                    current.map(|j| &j.hash),
                    current.map(|j| j.part.name()),
                    epoch,
                    cleanup,
                    now - ORPHAN_GRACE_MS
                ],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, bool>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((hash, part, extension, delete)) = candidate else {
            return Ok(None);
        };
        let part = match part.as_str() {
            "preview" => Part::Preview,
            "original" => Part::Original,
            _ => bail!("Unknown image transfer"),
        };
        let dir = directory(&self.connection)?;
        let action = if delete {
            Action::Delete
        } else if let Some(ext) = extension {
            Action::Upload(file_path(&dir, &hash, part, &ext)?)
        } else {
            Action::Download
        };
        Ok(Some(Transfer {
            action,
            hash,
            part,
            dir,
            account: account.to_owned(),
            epoch,
        }))
    }

    pub(crate) fn finish_image_transfer(
        &mut self,
        job: Transfer,
        result: Completion,
        cleanup: bool,
    ) -> Result<bool> {
        let (hash, part) = job.identity();
        let wanted = self
            .image_transfer(&job.account, job.epoch, cleanup, Some(&job))?
            .as_ref()
            == Some(&job);
        if !wanted {
            if matches!(result, Completion::Deleted) {
                self.connection.execute(
                    "UPDATE image_transfers SET remote_epoch=NULL WHERE hash=?1 AND part=?2 AND remote_epoch=?3
                     AND EXISTS (SELECT 1 FROM image_files WHERE hash=?1 AND account=?4)",
                    params![hash,part,job.epoch,job.account])?;
            }
            return Ok(false);
        }
        let tx = self.connection.transaction()?;
        match result {
            Completion::Failed(message) => {
                tx.execute(
                    "UPDATE image_transfers SET failures=failures+1, problem=?3,
                     retry_at=?4 + min(300000, 2000 << min(failures,8)) WHERE hash=?1 AND part=?2",
                    params![hash, part, message, now_ms()?],
                )?;
            }
            Completion::Deleted => {
                let extension: Option<String> = tx.query_row(
                    "SELECT extension FROM image_transfers WHERE hash=?1 AND part=?2",
                    params![hash, part],
                    |row| row.get(0),
                )?;
                if let Some(extension) = extension {
                    files::remove(&file_path(&job.dir, hash, job.part, &extension)?)?;
                }
                tx.execute(
                    "UPDATE image_transfers SET remote_epoch=NULL, extension=NULL, failures=0, retry_at=0, problem=NULL
                     WHERE hash=?1 AND part=?2", params![hash,part])?;
                tx.execute("DELETE FROM image_files WHERE hash=?1 AND NOT EXISTS (
                    SELECT 1 FROM image_transfers WHERE hash=?1 AND (extension IS NOT NULL OR remote_epoch IS NOT NULL)
                )",[hash])?;
            }
            Completion::Downloaded(_) | Completion::Uploaded => {
                let extension = if let Completion::Downloaded(file) = result {
                    let extension = file.extension;
                    file.publish()?;
                    if job.part == Part::Original {
                        tx.execute("UPDATE image_files SET demand='auto' WHERE hash=?1", [hash])?;
                    }
                    Some(extension)
                } else {
                    None
                };
                tx.execute(
                    "UPDATE image_transfers SET extension=coalesce(?3,extension),remote_epoch=?4,
                     failures=0, retry_at=0, problem=NULL WHERE hash=?1 AND part=?2",
                    params![hash, part, extension, job.epoch],
                )?;
            }
        }
        tx.commit()?;
        Ok(true)
    }
}
