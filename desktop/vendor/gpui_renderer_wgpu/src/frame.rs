use gpui::{ImageId, RenderImage};
use gpui_util::collections::FxHashMap;
use parking_lot::Mutex;
use std::sync::{Arc, Weak};
use wgpu::{Device, Queue, Texture, TextureFormat, TextureUsages, wgc::resource::ParentDevice};

static DEVICES: Mutex<Vec<Weak<Frames>>> = Mutex::new(Vec::new());

pub(crate) struct Frames {
    device: Weak<Device>,
    queue: Weak<Queue>,
    images: Mutex<FxHashMap<ImageId, (Weak<RenderImage>, Texture)>>,
}

impl Frames {
    fn for_device(devices: &[Weak<Self>], device: &Arc<Device>) -> Option<Arc<Self>> {
        devices
            .iter()
            .filter_map(Weak::upgrade)
            .find(|frames| frames.device.as_ptr() == Arc::as_ptr(device))
    }

    pub fn for_atlas(device: &Arc<Device>, queue: &Arc<Queue>) -> Arc<Self> {
        let mut devices = DEVICES.lock();
        let frames = Self::for_device(&devices, device).unwrap_or_else(|| {
            Arc::new(Self {
                device: Arc::downgrade(device),
                queue: Arc::downgrade(queue),
                images: Mutex::default(),
            })
        });
        let active = Arc::downgrade(&frames);
        devices.retain(|entry| entry.strong_count() > 0 && !entry.ptr_eq(&active));
        devices.push(active);
        frames
    }

    pub fn texture(&self, id: ImageId) -> Option<Texture> {
        let images = self.images.lock();
        let (image, texture) = images.get(&id)?;
        (image.strong_count() > 0).then(|| texture.clone())
    }

    pub fn prune(&self) {
        self.images
            .lock()
            .retain(|_, (image, _)| image.strong_count() > 0);
    }
}

/// Returns the device and queue of the most recently created live atlas.
pub fn frame_device() -> Option<(Arc<Device>, Arc<Queue>)> {
    DEVICES.lock().iter().rev().find_map(|entry| {
        let frames = entry.upgrade()?;
        let device = frames.device.upgrade()?;
        if !device.as_core()?.is_valid() {
            return None;
        }
        Some((device, frames.queue.upgrade()?))
    })
}

/// Look up a registered image for the video probe's pixel check.
pub fn frame_texture(device: &Arc<Device>, image: ImageId) -> Option<Texture> {
    Frames::for_device(&DEVICES.lock(), device)?.texture(image)
}

/// Register one sampleable BGRA texture per fresh image token before its first paint.
pub fn register_frame(image: &Arc<RenderImage>, device: &Arc<Device>, texture: Texture) {
    let Some(frames) = Frames::for_device(&DEVICES.lock(), device) else {
        return;
    };
    let (Some(owner), Some(native)) = (device.as_core(), texture.as_core()) else {
        return;
    };
    if !owner.is_valid()
        || !Arc::ptr_eq(native.device(), &owner)
        || texture.format() != TextureFormat::Bgra8Unorm
        || !texture.usage().contains(TextureUsages::TEXTURE_BINDING)
        || texture.dimension() != wgpu::TextureDimension::D2
        || texture.depth_or_array_layers() != 1
        || texture.sample_count() != 1
    {
        return;
    }
    let mut images = frames.images.lock();
    images.retain(|_, (image, _)| image.strong_count() > 0);
    images.insert(image.id, (Arc::downgrade(image), texture));
}
