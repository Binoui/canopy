use super::*;

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageDownload {
    #[default]
    OnDemand,
    Wifi,
    Always,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageSettings {
    pub upload_originals: bool,
    pub download: ImageDownload,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageTab {
    pub preview: Option<PathBuf>,
    pub original: Option<PathBuf>,
    pub keep: bool,
    pub status: String,
}

mod files;
use files::{directory, file_path, Part, Staged};
#[cfg(feature = "sync")]
mod transfers;
#[cfg(feature = "sync")]
pub(crate) use transfers::{Action, Completion, Transfer};
#[cfg(test)]
mod tests;

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS image_settings (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            sync INTEGER NOT NULL DEFAULT 1,
            download TEXT NOT NULL DEFAULT 'on-demand'
         );
         INSERT OR IGNORE INTO image_settings(singleton) VALUES(1);
         CREATE TABLE IF NOT EXISTS offline_sessions (id TEXT PRIMARY KEY NOT NULL);
         CREATE TEMP VIEW IF NOT EXISTS offline_images AS
            WITH RECURSIVE pinned(id) AS (
                SELECT t.root_id FROM offline_sessions o
                JOIN sync_ledger s ON s.entity='w:s:'||o.id AND json_extract(s.value,'$.Session.title') IS NOT NULL
                JOIN sync_ledger m ON m.entity >= 'w:m:' AND m.entity < 'w:m;'
                    AND json_extract(m.value,'$.Member.session')=o.id
                JOIN tree_state t ON t.life=substr(m.entity,5)
                UNION ALL
                SELECT v.id FROM pinned p JOIN visits v ON v.parent_id=p.id
            )
            SELECT substr(v.url,length('canopy:image/')+1) AS hash
            FROM pinned p JOIN visits v ON v.id=p.id WHERE v.url GLOB 'canopy:image/*';
         CREATE TEMP TABLE IF NOT EXISTS image_context (wifi INTEGER NOT NULL, account TEXT);
         DELETE FROM image_context;
         INSERT INTO image_context SELECT 0,bound_to FROM sync_state;
         CREATE TABLE IF NOT EXISTS image_files (
            hash TEXT PRIMARY KEY NOT NULL,
            account TEXT,
            imported INTEGER NOT NULL DEFAULT 0,
            keep INTEGER NOT NULL DEFAULT 0,
            demand TEXT NOT NULL DEFAULT 'auto',
            orphaned_at INTEGER
         );
         CREATE TABLE IF NOT EXISTS image_transfers (
            hash TEXT NOT NULL REFERENCES image_files(hash) ON DELETE CASCADE,
            part TEXT NOT NULL,
            extension TEXT,
            remote_epoch INTEGER,
            failures INTEGER NOT NULL DEFAULT 0,
            retry_at INTEGER NOT NULL DEFAULT 0,
            problem TEXT,
            PRIMARY KEY(hash, part)
         );
         CREATE TEMP TRIGGER IF NOT EXISTS image_registered AFTER INSERT ON image_files BEGIN
             INSERT INTO image_transfers(hash, part) VALUES (NEW.hash, 'preview'), (NEW.hash, 'original');
         END;
         CREATE TEMP TRIGGER IF NOT EXISTS image_enrolled AFTER UPDATE OF bound_to ON sync_state
         BEGIN
            UPDATE image_context SET account=NEW.bound_to;
            UPDATE image_files SET account=NEW.bound_to WHERE account IS NULL;
         END;
         CREATE INDEX IF NOT EXISTS image_visits ON visits(url) WHERE url GLOB 'canopy:image/*';",
    )?;
    for (name, action) in [("added", "INSERT"), ("changed", "UPDATE OF url")] {
        db.execute_batch(&format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS image_{name} AFTER {action} ON visits
             WHEN NEW.url GLOB 'canopy:image/*' BEGIN
                INSERT INTO image_files(hash, account)
                    VALUES(substr(NEW.url,length('canopy:image/')+1), (SELECT account FROM image_context))
                    ON CONFLICT(hash) DO UPDATE SET orphaned_at=NULL;
             END;"
        ))?;
    }
    for (name, action) in [("removed", "DELETE"), ("replaced", "UPDATE OF url")] {
        db.execute_batch(&format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS image_{name} AFTER {action} ON visits
             WHEN OLD.url GLOB 'canopy:image/*' AND NOT EXISTS (
                 SELECT 1 FROM visits WHERE url GLOB 'canopy:image/*' AND url=OLD.url
             ) BEGIN
                UPDATE image_files SET orphaned_at=CAST(strftime('%s','now') AS INTEGER)*1000
                WHERE hash=substr(OLD.url,length('canopy:image/')+1);
             END;"
        ))?;
    }
    Ok(())
}

#[derive(Clone)]
pub struct ImageImporter(PathBuf);

pub struct PreparedImage {
    directory: PathBuf,
    hash: String,
    original: Staged,
    preview: Staged,
}

impl ImageImporter {
    pub fn from_file(&self, path: &Path) -> Result<PreparedImage> {
        use std::io::Read;
        anyhow::ensure!(path.is_file(), "Choose an image file.");
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(files::MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        self.prepare(&bytes)
    }

    pub fn prepare(&self, bytes: &[u8]) -> Result<PreparedImage> {
        let (image, extension) = files::decode(bytes, Part::Original)?;
        let hash = files::digest(bytes);
        let preview = files::preview(image)?;
        let original = Staged::new(&self.0, &hash, Part::Original, extension, bytes)?;
        let preview = Staged::new(&self.0, &hash, Part::Preview, "png", &preview)?;
        Ok(PreparedImage {
            directory: self.0.clone(),
            hash,
            original,
            preview,
        })
    }
}

impl Browser {
    fn image_hash(&self, id: VisitId) -> Result<String> {
        Ok(self
            .visit(id)?
            .url
            .as_str()
            .strip_prefix("canopy:image/")
            .context("Expected an image tab.")?
            .to_owned())
    }

    pub fn create_image(
        &mut self,
        at: NavigationTarget,
        title: &str,
        bytes: &[u8],
    ) -> Result<VisitId> {
        let prepared = self.image_importer()?.prepare(bytes)?;
        self.insert_image(at, title, prepared)
    }

    pub fn image_importer(&self) -> Result<ImageImporter> {
        Ok(ImageImporter(directory(&self.connection)?))
    }

    pub fn insert_image(
        &mut self,
        at: NavigationTarget,
        title: &str,
        image: PreparedImage,
    ) -> Result<VisitId> {
        anyhow::ensure!(
            image.directory == directory(&self.connection)?,
            "The image belongs to a different profile."
        );
        let PreparedImage {
            hash,
            original,
            preview,
            ..
        } = image;
        let tx = self.connection.transaction()?;
        let title = title.trim();
        let title = if title.is_empty() { "Image" } else { title };
        let id = content::insert_content(&tx, at, &format!("canopy:image/{hash}"), title)?;
        tx.execute(
            "UPDATE image_transfers SET extension=CASE part WHEN 'preview' THEN 'png' ELSE ?2 END,
                remote_epoch=CASE WHEN (SELECT account FROM image_files WHERE hash=?1)
                                     IS (SELECT bound_to FROM sync_state) THEN remote_epoch END,
                failures=0, retry_at=0, problem=NULL WHERE hash=?1",
            params![hash, original.extension],
        )?;
        tx.execute(
            "UPDATE image_files SET imported=1, demand='auto', account=(SELECT bound_to FROM sync_state)
             WHERE hash=?1", [&hash])?;
        preview.publish()?;
        original.publish()?;
        tx.commit()?;
        Ok(id)
    }

    pub fn image_tab(&self, id: VisitId) -> Result<ImageTab> {
        let hash = self.image_hash(id)?;
        let dir = directory(&self.connection)?;
        let (keep, demand, preview, original, backed_up, problem, owner) = self.connection.query_row(
            "SELECT i.keep, i.demand, p.extension, o.extension, o.remote_epoch IS NOT NULL,
                    coalesce(o.problem,p.problem), s.bound_to IS NULL OR i.account IS s.bound_to
             FROM image_files i JOIN image_transfers p USING(hash) JOIN image_transfers o USING(hash)
             CROSS JOIN sync_state s WHERE i.hash=?1 AND p.part='preview' AND o.part='original'",
            [&hash],
            |r| {
                Ok((
                    r.get::<_, bool>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, bool>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, bool>(6)?,
                ))
            },
        )?;
        let local = |part, extension: Option<String>| -> Result<Option<PathBuf>> {
            let Some(extension) = extension else {
                return Ok(None);
            };
            let path = file_path(&dir, &hash, part, &extension)?;
            if path.is_file() {
                return Ok(Some(path));
            }
            self.connection.execute(
                "UPDATE image_transfers SET extension=NULL, retry_at=0 WHERE hash=?1 AND part=?2",
                params![hash, part.name()],
            )?;
            Ok(None)
        };
        let original = local(Part::Original, original)?;
        let preview = local(Part::Preview, preview)?;
        let status = if !owner {
            "Saved under another sync account"
        } else if let Some(message) = problem.as_deref() {
            message
        } else if original.is_some() {
            if backed_up {
                "Available offline"
            } else {
                "On this device"
            }
        } else if keep || demand == "requested" {
            "Waiting for original"
        } else if preview.is_some() {
            "Preview"
        } else {
            "Waiting for preview"
        };
        Ok(ImageTab {
            preview,
            original,
            keep,
            status: status.to_owned(),
        })
    }

    pub fn request_image(&mut self, id: VisitId) -> Result<()> {
        self.set_image_demand(id, None)
    }

    pub fn keep_image(&mut self, id: VisitId, keep: bool) -> Result<()> {
        self.set_image_demand(id, Some(keep))
    }

    fn set_image_demand(&mut self, id: VisitId, keep: Option<bool>) -> Result<()> {
        let hash = self.image_hash(id)?;
        let tx = self.connection.transaction()?;
        tx.execute(
            "UPDATE image_files SET keep=coalesce(?2,keep),
             demand=CASE WHEN ?2 IS NULL THEN 'requested' ELSE 'auto' END WHERE hash=?1",
            params![hash, keep],
        )?;
        tx.execute(
            "UPDATE image_transfers SET failures=0,retry_at=0,problem=NULL WHERE hash=?1",
            [hash],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn image_settings(&self) -> Result<ImageSettings> {
        let (upload_originals, download) =
            self.connection
                .query_row("SELECT sync, download FROM image_settings", [], |r| {
                    Ok((r.get(0)?, r.get::<_, String>(1)?))
                })?;
        let download = match download.as_str() {
            "on-demand" => ImageDownload::OnDemand,
            "wifi" => ImageDownload::Wifi,
            "always" => ImageDownload::Always,
            _ => bail!("Unknown image download setting"),
        };
        Ok(ImageSettings {
            upload_originals,
            download,
        })
    }

    pub fn set_image_settings(&mut self, settings: ImageSettings) -> Result<()> {
        let download = match settings.download {
            ImageDownload::OnDemand => "on-demand",
            ImageDownload::Wifi => "wifi",
            ImageDownload::Always => "always",
        };
        let tx = self.connection.transaction()?;
        tx.execute(
            "UPDATE image_settings SET sync=?1,download=?2",
            params![settings.upload_originals, download],
        )?;
        tx.execute(
            "UPDATE image_files SET demand='auto' WHERE demand='cleared'",
            [],
        )?;
        tx.execute(
            "UPDATE image_transfers SET failures=0, retry_at=0, problem=NULL
             WHERE part='original' AND failures>0",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn offline_sessions(&self) -> Result<HashSet<SessionId>> {
        let mut stmt = self
            .connection
            .prepare_cached("SELECT id FROM offline_sessions")?;
        let ids = stmt.query_map([], |r| r.get::<_, String>(0))?;
        ids.map(|id| Ok(id?.parse()?)).collect()
    }

    pub fn keep_session_images(&mut self, session: SessionId, keep: bool) -> Result<()> {
        let sql = if keep {
            "INSERT OR IGNORE INTO offline_sessions VALUES(?1)"
        } else {
            "DELETE FROM offline_sessions WHERE id=?1"
        };
        self.connection.execute(sql, [session.to_string()])?;
        Ok(())
    }

    pub fn clear_image_cache(&mut self) -> Result<()> {
        let dir = directory(&self.connection)?;
        let tx = self.connection.transaction()?;
        let files = tx
            .prepare(
                "SELECT hash,extension FROM image_files JOIN image_transfers USING(hash)
             WHERE keep=0 AND imported=0 AND hash NOT IN offline_images AND part='original' AND extension IS NOT NULL",
            )?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (hash, extension) in files {
            let path = file_path(&dir, &hash, Part::Original, &extension)?;
            files::remove(&path)?;
        }
        tx.execute(
            "UPDATE image_files SET demand='cleared' WHERE keep=0 AND imported=0 AND hash NOT IN offline_images",
            [],
        )?;
        tx.execute("UPDATE image_transfers SET extension=NULL, failures=0,retry_at=0,problem=NULL
            WHERE part='original' AND hash IN (SELECT hash FROM image_files WHERE demand='cleared' AND hash NOT IN offline_images)",[])?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_image_wifi(&mut self, wifi: bool) -> Result<()> {
        self.connection
            .execute("UPDATE image_context SET wifi=?1", [wifi])?;
        Ok(())
    }
}
