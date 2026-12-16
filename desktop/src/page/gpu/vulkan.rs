use super::gbm::{Allocator, Plane};
use anyhow::{Context, Result, ensure};
use ash::vk;
use gpui_renderer_wgpu::wgpu::{
    self,
    hal::{self, Device as _, api::Vulkan},
};
use std::sync::{
    Arc,
    mpsc::{Receiver, SyncSender, sync_channel},
};

pub(super) struct Importer {
    allocator: Allocator,
    pub device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    retire: SyncSender<Target>,
    retired: Receiver<Target>,
    recycle: SyncSender<Target>,
    ready: Receiver<Target>,
}

impl Importer {
    pub fn new(device: Arc<wgpu::Device>, queue: Arc<wgpu::Queue>) -> Result<Self> {
        // SAFETY: Vulkan handles stay borrowed from the same live GPUI device.
        let minor = unsafe {
            let hal = device
                .as_hal::<Vulkan>()
                .context("GPUI is not using Vulkan")?;
            let physical = hal.raw_physical_device();
            let instance = hal.shared_instance().raw_instance();
            for extension in [
                ash::khr::external_memory_fd::NAME,
                ash::ext::external_memory_dma_buf::NAME,
                ash::ext::image_drm_format_modifier::NAME,
            ] {
                ensure!(
                    hal.enabled_device_extensions().contains(&extension),
                    "missing {extension:?}"
                );
            }
            ensure!(
                instance
                    .enumerate_device_extension_properties(physical)?
                    .iter()
                    .any(|e| e.extension_name_as_c_str().ok()
                        == Some(ash::ext::physical_device_drm::NAME)),
                "Vulkan adapter has no DRM properties"
            );
            let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
            let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
            instance.get_physical_device_properties2(physical, &mut properties);
            ensure!(
                drm.has_render != 0 && drm.render_major == 226,
                "missing DRM render node"
            );
            drm.render_minor
        };
        let (retire, retired) = sync_channel(2);
        let (recycle, ready) = sync_channel(1);
        Ok(Self {
            retire,
            retired,
            recycle,
            ready,
            allocator: Allocator::open(minor)?,
            device,
            queue,
        })
    }

    pub fn allocate(&self, width: u32, height: u32) -> Result<Target> {
        if let Ok(target) = self.ready.try_recv()
            && target.size.width == width
            && target.size.height == height
        {
            return Ok(target);
        }
        let plane = self.allocator.allocate(width, height)?;
        let descriptor = descriptor(wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        });
        // SAFETY: the host allocated this single plane on the same GPU. No layout or fd comes from the helper.
        let texture = unsafe {
            self.device
                .as_hal::<Vulkan>()
                .unwrap()
                .texture_from_dmabuf_fd(
                    plane.fd.try_clone()?,
                    &descriptor,
                    plane.modifier,
                    plane.stride.into(),
                    plane.offset.into(),
                )
        }
        .context("Vulkan DMA-BUF import")?;
        // SAFETY: Target owns the imported texture and balances this registration on drop.
        unsafe {
            self.device
                .as_hal::<Vulkan>()
                .unwrap()
                .add_raw_texture(&texture)
        };
        Ok(Target {
            device: self.device.clone(),
            plane,
            texture: Some(texture),
            size: descriptor.size,
        })
    }
}

fn descriptor(size: wgpu::Extent3d) -> hal::TextureDescriptor<'static> {
    hal::TextureDescriptor {
        label: Some("page"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUses::RESOURCE | wgpu::TextureUses::COPY_SRC,
        memory_flags: hal::MemoryFlags::empty(),
        texture_binding_view_dimension: None,
        view_formats: vec![],
    }
}

pub(super) struct Target {
    device: Arc<wgpu::Device>,
    pub plane: Plane,
    texture: Option<hal::vulkan::Texture>,
    size: wgpu::Extent3d,
}

impl Drop for Target {
    fn drop(&mut self) {
        if let Some(texture) = self.texture.take() {
            // SAFETY: the borrowed image keeps this allocation alive through its final use.
            unsafe {
                self.device
                    .as_hal::<Vulkan>()
                    .unwrap()
                    .destroy_texture(texture)
            };
        }
    }
}

impl Importer {
    pub fn acquire(&self, target: Target) -> Result<wgpu::Texture> {
        let retired = self.retired.try_recv().ok();
        let size = target.size;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let retire = self.retire.clone();
        // SAFETY: GL finished writing before its reply. The external wrapper owns the
        // target until wgpu retires the last view and all draws that referenced it.
        let borrowed = unsafe {
            let hal = self.device.as_hal::<Vulkan>().unwrap();
            let family = hal.queue_family_index();
            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1);
            let image = target.texture.as_ref().unwrap().raw_handle();
            let acquire = vk::ImageMemoryBarrier::default()
                .image(image)
                .old_layout(vk::ImageLayout::GENERAL)
                .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
                .dst_queue_family_index(family)
                .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::TRANSFER_READ)
                .subresource_range(range);
            let mut barriers = [acquire, Default::default()];
            if let Some(old) = &retired {
                // GL overwrites the entire plane, so discard the old contents regardless
                // of whether the last consumer sampled the image or copied it.
                barriers[1] = vk::ImageMemoryBarrier::default()
                    .image(old.texture.as_ref().unwrap().raw_handle())
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .src_queue_family_index(family)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
                    .subresource_range(range);
            }
            encoder.as_hal_mut::<Vulkan, _, _>(|commands| {
                let commands = commands.context("Vulkan command encoder unavailable")?;
                hal.raw_device().cmd_pipeline_barrier(
                    commands.raw_handle(),
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::PipelineStageFlags::FRAGMENT_SHADER | vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &barriers[..1 + usize::from(retired.is_some())],
                );
                Ok::<_, anyhow::Error>(())
            })?;
            hal.texture_from_raw(
                image,
                &descriptor(size),
                Some(Box::new(move || {
                    let _ = retire.try_send(target);
                })),
                hal::vulkan::TextureMemory::External,
            )
        };
        let descriptor = wgpu::TextureDescriptor {
            label: Some("page"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        // SAFETY: the acquire runs on the same queue before this texture can be sampled.
        let texture = unsafe {
            self.device.create_texture_from_hal::<Vulkan>(
                borrowed,
                &descriptor,
                wgpu::TextureUses::RESOURCE,
                true,
            )
        };
        let submitted = texture.clone();
        let recycle = self.recycle.clone();
        // Raw Vulkan barriers are invisible to wgpu's lifetime tracker.
        encoder.on_submitted_work_done(move || {
            drop(submitted);
            if let Some(old) = retired {
                let _ = recycle.try_send(old);
            }
        });
        self.queue
            .submit([encoder.finish()])
            .context("no GPU submission")?;
        Ok(texture)
    }
}
