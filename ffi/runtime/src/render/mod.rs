//! Render sessions: the renderers that draw maps into their targets.

mod backends;
#[cfg(not(target_family = "wasm"))]
mod driver;
mod frame;
mod local;
mod query;
#[cfg(not(target_family = "wasm"))]
mod session;
mod target;
#[cfg(target_family = "wasm")]
mod wasm;
#[cfg(not(target_family = "wasm"))]
mod worker;

#[cfg(not(target_family = "wasm"))]
pub use driver::DriverWork;
pub use frame::{DemandMode, DemandOrigin, FrameDemand, FrameDisposition, FrameResult};
pub use local::{BackendRef, LocalTarget};
use mln_style::error::{Error, ErrorKind};
use mln_style::size::Size;
pub use query::RenderedQueryGeometry;
#[cfg(not(target_family = "wasm"))]
pub(crate) use session::{Abandoner, SessionId, SessionShared, WorkId, attach};
#[cfg(not(target_family = "wasm"))]
pub use session::{
    AcquiredFrame, FrameView, RenderSession, RenderSessionCapabilities, RenderSessionSnapshot, RenderSessionState,
    SendScope,
};
pub use target::{
    Adapter, AttachOptions, BackendType, BorrowedRing, CanvasFormat, ConsumerSync, DepthStencilFormat,
    DepthStencilFormats, Device, DeviceOptions, DmaBufFormat, DmaBufPlane, Driver, ExportKind, ExportKinds, ExportPlan,
    ExportedImage, ExportedRing, FrameDepth, FrameTexture, FrameTextureKind, GlApi, GpuSync, NativeTexture,
    PowerPreference, RenderTarget, Surface, SurfaceOverlay, SurfaceType, SyncKind, SyncKinds, SyncPlan, Wake,
};
#[cfg(target_family = "wasm")]
pub(crate) use wasm::{Abandoner, SessionId, SessionShared, attach};
#[cfg(target_family = "wasm")]
pub use wasm::{
    AcquiredFrame, DriverWork, FrameView, RenderSession, RenderSessionCapabilities, RenderSessionSnapshot,
    RenderSessionState, SendScope,
};
#[cfg(not(target_family = "wasm"))]
pub(crate) use worker::{ResizeKind, ResizeLanding, SessionQueue, WorkerTask, post as worker_post};

/// What a [`DriverWork::service`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceOutcome {
    /// The service ran the session's work that was ready.
    Ran,
    /// The session ended before the call: its detach or release completed,
    /// or it was abandoned. A service of an abandoned session lets go of its
    /// graphics objects before it reports this.
    Ended,
}

/// A graphics backend's `error` as the runtime's.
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
