use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

pub(crate) const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_DECODED: u64 = 128 * 1024 * 1024;
const PREVIEW_SIZE: u32 = 384;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Part {
    Preview,
    Original,
}

impl Part {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Preview => "preview",
            Self::Original => "original",
        }
    }

    pub(crate) fn byte_limit(self) -> usize {
        match self {
            Self::Preview => 1024 * 1024,
            Self::Original => MAX_BYTES,
        }
    }
}

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn decode(bytes: &[u8], part: Part) -> Result<(DynamicImage, &'static str)> {
    ensure!(
        bytes.len() <= part.byte_limit(),
        "Images can be up to 32 MiB."
    );
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let extension = match reader.format() {
        Some(ImageFormat::Png) => "png",
        Some(ImageFormat::Jpeg) => "jpg",
        Some(ImageFormat::Gif) => "gif",
        Some(ImageFormat::WebP) => "webp",
        _ => anyhow::bail!("Choose a JPEG, PNG, GIF or WebP image."),
    };
    let side = match part {
        Part::Original => 16_384,
        Part::Preview => {
            ensure!(extension == "png", "Invalid preview format");
            PREVIEW_SIZE
        }
    };
    let mut limits = Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some(MAX_DECODED);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    ensure!(
        width > 0
            && height > 0
            && u64::from(width) * u64::from(height) <= MAX_DECODED / 4
            && decoder.total_bytes() <= MAX_DECODED,
        "Image dimensions are too large."
    );
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok((image, extension))
}

pub(super) fn preview(image: DynamicImage) -> Result<Vec<u8>> {
    let thumbnail = if image.width().max(image.height()) > PREVIEW_SIZE {
        image.thumbnail(PREVIEW_SIZE, PREVIEW_SIZE)
    } else {
        image
    };
    let mut bytes = Cursor::new(Vec::new());
    thumbnail
        .to_rgba8()
        .write_to(&mut bytes, ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

pub(super) fn directory(db: &Connection) -> Result<PathBuf> {
    let file = db
        .path()
        .filter(|path| !path.is_empty())
        .context("Images need a saved profile.")?;
    Ok(Path::new(file).with_added_extension("images"))
}

pub(super) fn file_path(dir: &Path, hash: &str, part: Part, extension: &str) -> Result<PathBuf> {
    ensure!(
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && matches!(extension, "png" | "jpg" | "gif" | "webp"),
        "Invalid image path"
    );
    Ok(dir.join(format!("{hash}-{}.{extension}", part.name())))
}

pub(crate) struct Staged {
    temporary: Option<NamedTempFile>,
    path: PathBuf,
    pub(super) extension: &'static str,
}

impl Staged {
    pub(super) fn new(
        dir: &Path,
        hash: &str,
        part: Part,
        extension: &'static str,
        bytes: &[u8],
    ) -> Result<Self> {
        let path = file_path(dir, hash, part, extension)?;
        let existing = path
            .symlink_metadata()
            .is_ok_and(|info| info.is_file() && info.len() == bytes.len() as u64);
        let temporary = if existing && fs::read(&path)? == bytes {
            None
        } else {
            fs::create_dir_all(dir)?;
            let mut file = NamedTempFile::new_in(dir)?;
            file.write_all(bytes)?;
            file.as_file().sync_all()?;
            Some(file)
        };
        Ok(Self {
            temporary,
            path,
            extension,
        })
    }

    pub(super) fn publish(self) -> Result<()> {
        if let Some(file) = self.temporary {
            file.persist(self.path)?;
        }
        Ok(())
    }
}

pub(super) fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
