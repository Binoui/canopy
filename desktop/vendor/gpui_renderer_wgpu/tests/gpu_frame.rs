#![cfg(target_os = "linux")]

use gpui::{AtlasKey, DevicePixels, PlatformAtlas, RenderImage, RenderImageParams, block_on, size};
use gpui_renderer_wgpu::{WgpuAtlas, frame_device, register_frame, wgpu};
use std::sync::Arc;

#[test]
#[ignore = "requires a Vulkan GPU"]
fn native_frame_uses_the_registered_texture_only_on_its_device() -> anyhow::Result<()> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let new_atlas = || -> anyhow::Result<_> {
        let adapter = block_on(instance.request_adapter(&Default::default()))?;
        assert_ne!(adapter.get_info().device_type, wgpu::DeviceType::Cpu);
        let (device, queue) = block_on(adapter.request_device(&Default::default()))?;
        Ok(WgpuAtlas::new(
            Arc::new(device),
            Arc::new(queue),
            wgpu::TextureFormat::Rgba8Unorm,
        ))
    };
    let atlas = new_atlas()?;
    let (device, queue) = frame_device().unwrap();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 17,
            height: 9,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let image = Arc::new(RenderImage::new([image::Frame::new(
        image::RgbaImage::new(1, 1),
    )]));
    let key = AtlasKey::Image(RenderImageParams {
        image_id: image.id,
        frame_index: 0,
    });
    let allocation = Arc::downgrade(&texture.as_core().unwrap());
    register_frame(&image, &device, texture.clone());

    let paint = || atlas.get_or_insert_with(key.clone(), &mut || panic!("read token pixels"));
    let tile = paint()?.unwrap();
    assert_eq!(tile.bounds.origin, Default::default());
    assert_eq!(tile.bounds.size, size(DevicePixels(17), DevicePixels(9)));
    assert_eq!(atlas.texture_bytes(tile.texture_id), 17 * 9 * 4);
    assert_eq!(paint()?.unwrap().texture_id, tile.texture_id);
    atlas.before_frame();
    let info = atlas.get_texture_info(tile.texture_id).unwrap();
    assert_eq!(info.view.texture(), &texture);
    drop(info);
    atlas.remove(&key);
    assert!(atlas.get_texture_info(tile.texture_id).is_none());
    assert_eq!(paint()?.unwrap().bounds, tile.bounds);

    let replacement = new_atlas()?;
    let (other_device, _) = frame_device().unwrap();
    assert!(!Arc::ptr_eq(&other_device, &device));
    register_frame(&image, &other_device, texture);
    let ordinary = replacement
        .get_or_insert_with(key.clone(), &mut || {
            Ok(Some((image.size(0), image.as_bytes(0).unwrap().into())))
        })?
        .unwrap();
    assert_eq!(ordinary.bounds.size, image.size(0));
    replacement.before_frame();

    let shared = WgpuAtlas::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Bgra8Unorm,
    );
    assert!(Arc::ptr_eq(&frame_device().unwrap().1, &queue));
    let shared_tile = shared
        .get_or_insert_with(key.clone(), &mut || Ok(None))?
        .unwrap();
    assert_eq!(shared_tile.bounds, tile.bounds);
    drop(shared);

    atlas.clear();
    drop(image);
    atlas.before_frame();
    assert!(allocation.upgrade().is_none());
    assert!(atlas.get_or_insert_with(key, &mut || Ok(None))?.is_none());
    drop((atlas, replacement));
    assert!(frame_device().is_none());
    drop((device, queue, other_device));
    Ok(())
}
