//! The backend-independent graphics layer: the [`gpu::Gpu`] interface a
//! backend implements, and the renderer data drawn through it. `mln_webgpu`
//! implements it on `wgpu`, `mln_mtl` on Metal, `mln_vulkan` on Vulkan and
//! `mln_gl` on OpenGL ES 3.0.
//!
//! A backend's `RendererBackend` owns its `Gpu` and lends it, to the
//! renderer and to the `FrameTarget` that the renderer draws into; the `Gpu`
//! owns the renderer's buffers, textures and the groups of buffers its
//! draws bind, which the renderer keeps in `mln_engine`. The targets that
//! draw into rings of the host's textures, or of images they export, are
//! generic over each backend's part, in [`ring`]. What each program reads, and
//! the text it compiles from, is in `shaders::program`; the renderer
//! declares the programs.
//!
//! gfx and the backends log through `tracing`, as the rest of the library
//! does, under targets that name the event: `<crate>::render` for
//! devices, frames and presenting, and `<crate>::graphics_backend` for the
//! calls of a graphics API's platform layer, such as EGL's or WGL's.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

pub mod backend;
pub mod color_mode;
pub mod cull_face_mode;
pub mod depth_mode;
#[cfg(not(target_family = "wasm"))]
pub mod disk_cache;
pub mod draw_mode;
pub mod error;
pub mod export;
pub mod frame;
pub mod gfx_types;
pub mod gpu;
pub mod offscreen_target;
pub mod projection_variant;
pub mod renderer_backend;
pub mod rendering_stats;
pub mod ring;
pub mod shaders;
mod size;
pub mod stencil_mode;
pub mod texture2d;
pub mod types;
pub mod util_hash;
pub mod window;

pub use color_mode::{ColorMode, Rgba};
/// The `tracing` targets of this crate's events (see the crate docs).
mod log_target {
    pub(crate) const RENDER: &str = "mln_gfx::render";
}

/// Compact `wasm32` log sink mirroring `mln_style::log`, so `mln_gfx` and
/// browser backends report errors to the host log callback without linking
/// `tracing_core`, `once_cell`, or per-callsite metadata into Wasm builds.
#[cfg(target_family = "wasm")]
pub mod log {
    use core::cell::Cell;

    pub const LEVEL_ERROR: u8 = 0;
    pub const LEVEL_WARN: u8 = 1;
    pub const LEVEL_INFO: u8 = 2;

    /// Callback installed by the C API host logger on `wasm32`.
    pub type WasmLogSink = fn(level: u8, target: &'static str, msg: &str);

    struct SinkCell(Cell<Option<WasmLogSink>>);

    #[expect(unsafe_code, reason = "wasm32 without atomics is single-threaded")]
    // SAFETY: `wasm32-unknown-unknown` without atomics has a single thread.
    unsafe impl Sync for SinkCell {}

    static SINK: SinkCell = SinkCell(Cell::new(None));

    /// Installs the `wasm32` log sink.
    pub fn set_wasm_log_sink(sink: WasmLogSink) {
        SINK.0.set(Some(sink));
    }

    /// Emits a log event directly to the installed `wasm32` sink.
    #[inline(never)]
    pub fn emit_wasm(level: u8, target: &'static str, msg: &str) {
        if let Some(sink) = SINK.0.get() {
            sink(level, target, msg);
        }
    }
}

#[cfg(not(target_family = "wasm"))]
macro_rules! gfx_log_error {
    ($($tt:tt)+) => {
        tracing::error!($($tt)+)
    };
}

#[cfg(target_family = "wasm")]
macro_rules! gfx_log_error {
    (target: $target:expr, $($rest:tt)+) => {{
        $crate::log::emit_wasm($crate::log::LEVEL_ERROR, $target, $target);
    }};
}

pub use cull_face_mode::CullFaceMode;
pub use depth_mode::DepthMode;
pub use draw_mode::DrawMode;
pub use error::{Error, ErrorKind};
pub use export::{
    DepthStencilFormat, DepthStencilFormats, DmaBufFormat, DmaBufPlane, ExportKind, ExportKinds, ExportPlan,
    ExportedFrame, ExportedImage, ExportedRing, FrameDepth, NativeTexture,
};
pub use frame::{ConsumerSync, FrameImage, FramePixels, FrameTarget, GpuSync, Handoff, SyncKind, SyncKinds, SyncPlan};
pub(crate) use gfx_log_error;
pub use gfx_types::{AttributeDataType, DrawModeType, PrimitiveType};
pub use renderer_backend::RendererBackend;
pub use size::Size;
pub use stencil_mode::StencilMode;
pub use types::DepthMaskType;
pub use window::Window;
