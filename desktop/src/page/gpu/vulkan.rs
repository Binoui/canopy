use super::gbm::{Allocator, Plane};
use anyhow::{Context, Result, ensure};
use ash::vk;
use gpui_renderer_wgpu::wgpu::{
    self,
    hal::{self, Device as _, api::Vulkan},
};
use std::sync::Arc;

pub(super) struct Importer {
    allocator: Allocator,
    pub device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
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
        Ok(Self {
            allocator: Allocator::open(minor)?,
            device,
            queue,
        })
    }

    pub fn allocate(&self, width: u32, height: u32) -> Result<Target> {
        let plane = self.allocator.allocate(width, height)?;
        let descriptor = hal::TextureDescriptor {
            label: Some("page"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUses::RESOURCE | wgpu::TextureUses::COPY_SRC,
            memory_flags: hal::MemoryFlags::empty(),
            texture_binding_view_dimension: None,
            view_formats: vec![],
        };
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
        Ok(Target {
            device: self.device.clone(),
            queue: self.queue.clone(),
            plane,
            texture: Some(texture),
            size: descriptor.size,
        })
    }
}

pub(super) struct Target {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    pub plane: Plane,
    texture: Option<hal::vulkan::Texture>,
    size: wgpu::Extent3d,
}

impl Drop for Target {
    fn drop(&mut self) {
        if let Some(texture) = self.texture.take() {
            // SAFETY: a failed transaction never handed this allocation to wgpu.
            unsafe {
                self.device
                    .as_hal::<Vulkan>()
                    .unwrap()
                    .destroy_texture(texture)
            };
        }
    }
}

impl Target {
    pub fn acquire(mut self) -> Result<wgpu::Texture> {
        let device = &self.device;
        let mut encoder = device.create_command_encoder(&Default::default());
        // SAFETY: CEF has completed its only write. The imported image is in GENERAL
        // and belongs to the external GL queue until the acquire barrier completes.
        unsafe {
            let hal = device.as_hal::<Vulkan>().unwrap();
            let barrier = vk::ImageMemoryBarrier::default()
                .image(self.texture.as_ref().unwrap().raw_handle())
                .old_layout(vk::ImageLayout::GENERAL)
                .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
                .dst_queue_family_index(hal.queue_family_index())
                .dst_access_mask(vk::AccessFlags::SHADER_READ)
                .subresource_range(
                    vk::ImageSubresourceRange::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .level_count(1)
                        .layer_count(1),
                );
            encoder.as_hal_mut::<Vulkan, _, _>(|commands| {
                hal.raw_device().cmd_pipeline_barrier(
                    commands.unwrap().raw_handle(),
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[barrier],
                );
            });
        }
        let submission = self.queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission.context("no GPU submission")?),
            timeout: None,
        })?;
        let descriptor = wgpu::TextureDescriptor {
            label: Some("page"),
            size: self.size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        // SAFETY: the helper filled the entire plane and the barrier established RESOURCE layout.
        Ok(unsafe {
            device.create_texture_from_hal::<Vulkan>(
                self.texture.take().unwrap(),
                &descriptor,
                wgpu::TextureUses::RESOURCE,
                true,
            )
        })
    }
}
