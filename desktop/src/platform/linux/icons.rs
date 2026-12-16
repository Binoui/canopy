use canopy::address::WebOrigin;
use gpui::RenderImage;
use image::{Frame, ImageFormat, ImageReader, Limits};
use rusqlite::{Connection, OpenFlags};
use std::{collections::HashMap, io::Cursor, path::Path, sync::Arc, time::Duration};

type Images = HashMap<WebOrigin, Arc<RenderImage>>;

// Chromium holds an exclusive lock on Favicons while the page helper runs.
pub(in crate::app) fn load(dir: &Path, limit: usize) -> Images {
    let mut images = Images::new();
    for (file, pages, bitmap) in [
        (
            "web/Default/Favicons",
            "SELECT page_url, icon_id FROM icon_mapping ORDER BY id DESC LIMIT 8192",
            "SELECT image_data FROM favicon_bitmaps
             WHERE icon_id = ?1 AND length(image_data) BETWEEN 1 AND 1048576
             ORDER BY width DESC LIMIT 1",
        ),
        (
            "profile/favicons/WebpageIcons.db",
            "SELECT url, iconID FROM PageURL ORDER BY rowid DESC LIMIT 8192",
            "SELECT data FROM IconData WHERE iconID = ?1 AND length(data) BETWEEN 1 AND 1048576",
        ),
    ] {
        let path = dir.join(file);
        if path.is_file() && images.len() < limit {
            let _ = read(&path, pages, bitmap, &mut images, limit);
        }
    }
    images
}

fn read(
    path: &Path,
    pages: &str,
    bitmap: &str,
    images: &mut Images,
    limit: usize,
) -> rusqlite::Result<()> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::ZERO)?;
    let mut pages = db.prepare(pages)?;
    let mut bitmap = db.prepare(bitmap)?;
    let mut decoded = HashMap::new();
    let mut rows = pages.query([])?;
    while let Some(row) = rows.next()? {
        let Ok(url) = row.get_ref(0)?.as_str() else {
            continue;
        };
        if url.len() > 8192 {
            continue;
        }
        let Some(origin) = WebOrigin::parse(url) else {
            continue;
        };
        if images.contains_key(&origin) {
            continue;
        }
        let Ok(id) = row.get::<_, i64>(1) else {
            continue;
        };
        let image = decoded.entry(id).or_insert_with(|| {
            let bytes = bitmap.query_row([id], |r| r.get::<_, Vec<u8>>(0)).ok()?;
            decode(&bytes).map(Arc::new)
        });
        if let Some(image) = image {
            images.insert(origin, image.clone());
        }
        if images.len() == limit || decoded.len() >= limit.saturating_mul(2) {
            break;
        }
    }
    Ok(())
}

fn decode(bytes: &[u8]) -> Option<RenderImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Ico)) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(4 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let mut pixels = if image.width().max(image.height()) > 64 {
        image.thumbnail(64, 64).into_rgba8()
    } else {
        image.into_rgba8()
    };
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(RenderImage::new([Frame::new(pixels)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn encoded(red: u8, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        RgbaImage::from_pixel(16, 16, Rgba([red, 2, 3, 255]))
            .write_to(&mut bytes, format)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn oversized_icons_are_rejected_before_rendering() {
        let mut bytes = Cursor::new(Vec::new());
        RgbaImage::new(513, 16)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        assert!(decode(bytes.get_ref()).is_none());
    }

    #[test]
    fn restores_page_origins_and_falls_back_to_webkit_for_missing_images() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let chromium = dir.path().join("web/Default");
        let webkit = dir.path().join("profile/favicons");
        std::fs::create_dir_all(&chromium)?;
        std::fs::create_dir_all(&webkit)?;
        let db = Connection::open(chromium.join("Favicons"))?;
        db.execute_batch(
            "CREATE TABLE icon_mapping(id INTEGER PRIMARY KEY, page_url TEXT, icon_id INTEGER);
             CREATE TABLE favicon_bitmaps(icon_id INTEGER, image_data BLOB, width INTEGER);
             INSERT INTO icon_mapping VALUES (1, 'https://news.test/read', 1),
                 (2, 'https://news.test:8888/read', 2);
             INSERT INTO favicon_bitmaps VALUES (2, x'00', 32);",
        )?;
        db.execute(
            "INSERT INTO favicon_bitmaps VALUES (1, ?1, 16)",
            [encoded(10, ImageFormat::Png)],
        )?;
        let db = Connection::open(webkit.join("WebpageIcons.db"))?;
        db.execute_batch(
            "CREATE TABLE PageURL(url TEXT, iconID INTEGER);
             CREATE TABLE IconData(iconID INTEGER PRIMARY KEY, data BLOB);
             INSERT INTO PageURL VALUES ('https://news.test/', 1), ('https://news.test:8888/', 1);",
        )?;
        db.execute(
            "INSERT INTO IconData VALUES (1, ?1)",
            [encoded(20, ImageFormat::Ico)],
        )?;
        let images = load(dir.path(), 8);
        let red = |url| {
            images
                .get(&WebOrigin::parse(url)?)
                .and_then(|i| i.as_bytes(0))
                .map(|p| p[2])
        };
        assert_eq!(red("https://news.test/another"), Some(10));
        assert_eq!(red("https://news.test:8888/"), Some(20));
        assert_eq!(red("http://news.test/"), None);
        let first = load(dir.path(), 1);
        assert_eq!(first.len(), 1);
        assert!(first.contains_key(&WebOrigin::parse("https://news.test").unwrap()));
        Ok(())
    }
}
