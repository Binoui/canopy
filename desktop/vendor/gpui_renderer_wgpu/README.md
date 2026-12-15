# Canopy's GPUI renderer patch

The base is the Apache-2.0 `gpui_renderer_wgpu` 0.3.0 crate from crates.io,
published from `zed-industries/gpui` at `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`.
The archive SHA-256 is `4e18c61ed6fc8c58788a14d847138a601f80e35298c7a51c03e5063624ab1a60`.

On Linux, use `frame_device()` to create a sampleable `Bgra8Unorm` texture.
Call `register_frame` with a fresh 1×1 `RenderImage` before painting frame zero.
GPUI uses the texture's full dimensions for clipping and keeps its usual atlas eviction rules.

Run the headless Vulkan test from the Canopy workspace with
`cargo test --locked -j 6 -p canopy-desktop --test gpu_frame -- --ignored`.
