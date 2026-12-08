//! The WebGPU backend, on the `wgpu` crate: [`WebGpu`], the backend's
//! [`Gpu`](mln_gfx::gpu::Gpu), with its shaders, and the targets the
//! renderer draws frames into.
//!
//! A [`RendererBackend`] renders on a [`Device`], into an
//! [`OffscreenTarget`], a [`SurfaceTarget`] or a [`BorrowedTarget`] built on
//! it.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

#[cfg(all(feature = "bench", not(target_family = "wasm")))]
#[doc(hidden)]
pub mod bench;
#[cfg(not(target_family = "wasm"))]
mod borrowed_target;
mod bundles;
#[cfg(not(target_family = "wasm"))]
mod custom_layer;
#[cfg(not(target_family = "wasm"))]
mod device;
#[cfg(not(target_family = "wasm"))]
mod gpu;
#[cfg(not(target_family = "wasm"))]
mod index_table;
mod mipmaps;
#[cfg(not(target_family = "wasm"))]
mod renderer_backend;
mod shaders;
#[cfg(not(target_family = "wasm"))]
mod surface_target;
#[cfg(target_family = "wasm")]
mod wasm;
mod writes;

/// The `tracing` targets of this crate's events (`mln_gfx`'s crate docs).
mod log_target {
    pub(crate) const RENDER: &str = "mln_webgpu::render";
}

#[cfg(not(target_family = "wasm"))]
pub use borrowed_target::{BorrowedTarget, BorrowedTextures, WebGpuRing, depth_stencil_format};
#[cfg(not(target_family = "wasm"))]
pub use custom_layer::{CustomLayerEncoder, CustomLayerPass};
#[cfg(not(target_family = "wasm"))]
pub use device::{Device, DeviceOptions};
#[cfg(not(target_family = "wasm"))]
pub use gpu::WebGpu;
#[cfg(not(target_family = "wasm"))]
pub use renderer_backend::RendererBackend;
#[cfg(not(target_family = "wasm"))]
pub use surface_target::{Overlay, OverlayTarget, SurfaceOptions, SurfaceTarget};
#[cfg(target_family = "wasm")]
pub use wasm::{
    CustomLayerEncoder, CustomLayerPass, Device, DeviceOptions, Overlay, OverlayTarget, PowerPreference,
    RendererBackend, SurfaceFormat, SurfaceOptions, SurfaceTarget, WebGpu,
};

/// Frames drawn into textures of the library's and read back.
pub type OffscreenTarget = mln_gfx::offscreen_target::OffscreenTarget<WebGpu>;

#[cfg(test)]
#[cfg(not(target_family = "wasm"))]
mod tests;
