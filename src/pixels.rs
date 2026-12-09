use gtk::{cairo, gdk_pixbuf};

pub(crate) struct Pixels {
    bytes: Vec<u8>,
    width: i32,
    height: i32,
    alpha: bool,
}

impl Pixels {
    pub(crate) fn copy(surface: cairo::Surface) -> Option<Self> {
        Self::read(surface, None)
    }

    pub(crate) fn copy_top(surface: cairo::Surface, raw_limit: usize) -> Option<Self> {
        Self::read(surface, Some(raw_limit))
    }

    fn read(surface: cairo::Surface, top_limit: Option<usize>) -> Option<Self> {
        let image = cairo::ImageSurface::try_from(surface).ok()?;
        let (width, height, stride) = (image.width(), image.height(), image.stride());
        let row_bytes = width.checked_mul(4)?;
        if width <= 0 || height <= 0 || stride < row_bytes {
            return None;
        }
        let size = (stride as usize).checked_mul(height as usize)?;
        let alpha = match image.format() {
            cairo::Format::ARgb32 => true,
            cairo::Format::Rgb24 => false,
            _ => return None,
        };
        let (crop_width, crop_height) = match top_limit {
            Some(limit) if size > limit => return None,
            Some(_) => (
                width.min(height.saturating_mul(2)),
                height.min((width / 2).max(1)),
            ),
            None => (width, height),
        };
        let left = ((width - crop_width) / 2) as usize * 4;
        let row_end = left + crop_width as usize * 4;
        let mut bytes = Vec::new();
        image
            .with_data(|data| {
                if let Some(data) = data.get(..size) {
                    bytes.reserve_exact(crop_width as usize * crop_height as usize * 4);
                    for row in data
                        .chunks_exact(stride as usize)
                        .take(crop_height as usize)
                    {
                        bytes.extend_from_slice(&row[left..row_end]);
                    }
                }
            })
            .ok()?;
        if top_limit.is_some()
            && alpha
            && bytes
                .as_chunks::<4>()
                .0
                .iter()
                .all(|&pixel| u32::from_ne_bytes(pixel) >> 24 == 0)
        {
            return None;
        }
        (!bytes.is_empty()).then_some(Self {
            bytes,
            width: crop_width,
            height: crop_height,
            alpha,
        })
    }

    pub(crate) fn rgb(self) -> gdk_pixbuf::Pixbuf {
        let Self {
            mut bytes,
            width,
            height,
            alpha,
        } = self;
        let pixels = bytes.len() / 4;
        for index in 0..pixels {
            let source = index * 4;
            let [a, r, g, b] =
                u32::from_ne_bytes(bytes[source..source + 4].try_into().unwrap()).to_be_bytes();
            let white = if alpha { 255 - a } else { 0 };
            let rgb = [
                r.saturating_add(white),
                g.saturating_add(white),
                b.saturating_add(white),
            ];
            let target = index * 3;
            bytes[target..target + 3].copy_from_slice(&rgb);
        }
        bytes.truncate(pixels * 3);
        gdk_pixbuf::Pixbuf::from_bytes(
            &glib::Bytes::from_owned(bytes),
            gdk_pixbuf::Colorspace::Rgb,
            false,
            8,
            width,
            height,
            width * 3,
        )
    }
}

pub(crate) fn jpeg(
    pixbuf: &gdk_pixbuf::Pixbuf,
    width: i32,
    height: i32,
    quality: &str,
) -> Option<Vec<u8>> {
    let scaled = pixbuf.scale_simple(width, height, gdk_pixbuf::InterpType::Bilinear)?;
    save_jpeg(&scaled, quality)
}

pub(crate) fn save_jpeg(pixbuf: &gdk_pixbuf::Pixbuf, quality: &str) -> Option<Vec<u8>> {
    pixbuf.save_to_bufferv("jpeg", &[("quality", quality)]).ok()
}
