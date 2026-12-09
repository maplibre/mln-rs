//! GPU devices, surfaces, rings, frame demands, and thread-local render targets.

mod attachment;
#[cfg(has_any_backend)]
mod backends;
mod device;
mod frame;
mod local;
mod ring;

pub use attachment::{MapTarget, RingPlan, physical_size};
#[doc(hidden)]
pub use attachment::{
    RenderStep, RenderedFrame, RendererFactory, StillOutcome, TargetAttachment, TargetPlan, disown_still,
};
#[doc(hidden)]
pub use device::DeviceLease;
#[cfg(target_family = "wasm")]
#[doc(hidden)]
pub use device::WebSurface;
pub use device::{
    Adapter, BackendType, BorrowedRing, CanvasFormat, ConsumerSync, DepthStencilFormat, DepthStencilFormats, Device,
    DeviceOptions, DmaBufFormat, DmaBufPlane, ExportKind, ExportKinds, ExportPlan, ExportedImage, ExportedRing,
    FrameDepth, FrameTexture, FrameTextureKind, GlApi, GpuSync, NativeTexture, PowerPreference, Surface,
    SurfaceOverlay, SurfaceType, SyncKind, SyncKinds, SyncPlan,
};
pub use frame::{DemandMode, DemandOrigin, FrameDemand, FrameDisposition, FrameResult};
pub use local::{BackendRef, LocalTarget};
#[cfg(has_any_backend)]
use mln_style::error::{Error, ErrorKind};
use mln_style::size::Size;
pub use ring::{AcquiredFrame, DiscardFrameError, ReleaseFrameError};
#[doc(hidden)]
pub use ring::{PublishedFrame, RingPick, RingState};

/// A graphics backend's `error` as the engine's.
#[cfg(has_any_backend)]
pub(crate) fn gfx_error(error: mln_gfx::Error) -> Error {
    let kind = match error.kind {
        mln_gfx::ErrorKind::InvalidArgument => ErrorKind::InvalidArgument,
        mln_gfx::ErrorKind::InvalidState => ErrorKind::InvalidState,
        mln_gfx::ErrorKind::Unsupported => ErrorKind::Unsupported,
        mln_gfx::ErrorKind::Failed => ErrorKind::Failed,
        mln_gfx::ErrorKind::NotFound => ErrorKind::NotFound,
    };
    Error::new(kind, error.message)
}

/// `size` as the graphics backends take it.
pub(crate) fn gfx_size(size: Size) -> mln_gfx::Size {
    mln_gfx::Size::new(size.width, size.height)
}
