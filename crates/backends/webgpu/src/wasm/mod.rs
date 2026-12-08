//! Direct browser WebGPU backend for `wasm32-unknown-unknown`.

mod device;
mod gpu;
mod js;
mod surface_target;

pub use self::device::{Device, DeviceOptions, PowerPreference, RendererBackend, SurfaceFormat};
pub use self::gpu::{CustomLayerEncoder, CustomLayerPass, WebGpu};
pub use self::surface_target::{Overlay, OverlayTarget, SurfaceOptions, SurfaceTarget};
