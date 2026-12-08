//! Frames presented to a browser `HTMLCanvasElement` or `OffscreenCanvas`
//! through its `"webgpu"` `GPUCanvasContext`.

use mln_gfx::frame::{FrameImage, FrameTarget, Handoff};
use mln_gfx::gpu::{
    Gpu as _, ReadbackId, ResourceId, TargetFormats, TextureFormat, TextureId, TextureRegion, TextureUsage,
    destroy_unused,
};
use mln_gfx::{Error, ErrorKind, FramePixels, Size};
use wasm_bindgen::JsValue;

use super::device::{Device, RendererBackend, SurfaceFormat};
use super::gpu::WebGpu;
use super::js::{self, texture_usage};
use crate::log_target;

/// What an overlay draws into ([`SurfaceTarget::set_overlay`]): the frame's
/// surface texture view, after the map and before it is presented.
pub struct OverlayTarget<'a> {
    pub device: &'a JsValue,
    pub queue: &'a JsValue,
    pub view: &'a JsValue,
    pub format: SurfaceFormat,
    /// In physical pixels.
    pub size: Size,
}

/// Draws over a frame ([`SurfaceTarget::set_overlay`]), submitting its own
/// commands to the queue.
pub type Overlay = Box<dyn FnMut(&OverlayTarget<'_>)>;

/// How a [`SurfaceTarget`] configures its canvas context.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceOptions {
    /// Ignored in the browser (the compositor paces presentation).
    pub cap_frame_rate: bool,
    /// The canvas texture format, or `None` for the browser's preferred canvas
    /// format (`navigator.gpu.getPreferredCanvasFormat()`).
    pub format: Option<SurfaceFormat>,
}

impl Default for SurfaceOptions {
    fn default() -> Self {
        Self { cap_frame_rate: true, format: None }
    }
}

/// Frames presented to a browser WebGPU canvas context.
pub struct SurfaceTarget {
    state: Box<State>,
}

struct State {
    ctx: u32,
    /// Current swapchain texture handle and physical size, until `end_frame`.
    current: Option<(u32, Size)>,
    /// Depth-stencil texture handle and physical size.
    depth_stencil: Option<(u32, Size)>,
    overlay: Option<Overlay>,

    format: SurfaceFormat,
    usage: u32,
    depth_stencil_format: TextureFormat,
    size: Size,
    configured: Option<Size>,

    color_import: Option<TextureId>,
    depth_import: Option<TextureId>,

    readback_requested: bool,
    pending_readback: Option<(ReadbackId, Size)>,
    readback: Option<FramePixels>,
    device: Device,
}

impl SurfaceTarget {
    /// A target on `backend` presenting to `canvas` (`HTMLCanvasElement` or
    /// `OffscreenCanvas`) at `framebuffer_size` physical pixels.
    pub fn from_canvas(
        backend: &RendererBackend,
        canvas: &JsValue,
        framebuffer_size: Size,
        options: SurfaceOptions,
    ) -> Result<SurfaceTarget, Error> {
        let ctx = js::get_canvas_context(canvas);
        if ctx == 0 {
            return Err(Error::wasm_kind(ErrorKind::Unsupported));
        }
        let device = backend.device();
        let format = options.format.unwrap_or_else(|| SurfaceFormat::from_code(js::preferred_canvas_format()));
        let depth_stencil_format = if device.limits().has_depth32float_stencil8 {
            TextureFormat::Depth32FloatStencil8
        } else {
            TextureFormat::Depth24PlusStencil8
        };
        let usage = texture_usage::RENDER_ATTACHMENT | texture_usage::COPY_SRC;

        Ok(SurfaceTarget {
            state: Box::new(State {
                ctx,
                current: None,
                depth_stencil: None,
                overlay: None,
                format,
                usage,
                depth_stencil_format,
                size: framebuffer_size,
                configured: None,
                color_import: None,
                depth_import: None,
                readback_requested: false,
                pending_readback: None,
                readback: None,
                device: device.clone(),
            }),
        })
    }

    /// The format the surface is configured with.
    #[must_use]
    pub fn format(&self) -> SurfaceFormat {
        self.state.format
    }

    /// The size of the frames, in physical pixels.
    #[must_use]
    pub fn size(&self) -> Size {
        self.state.size
    }

    /// Copies the next presented frame, for [`take_readback`](Self::take_readback).
    pub fn request_readback(&mut self) {
        self.state.readback_requested = true;
    }

    /// The frame copied after [`request_readback`](Self::request_readback),
    /// once it is mapped on a later turn of the event loop.
    #[must_use]
    pub fn take_readback(&mut self, gpu: &mut WebGpu) -> Option<FramePixels> {
        self.state.finish_readback(gpu);
        self.state.readback.take()
    }

    /// Draws `overlay` over each frame from now on, after the map and before
    /// the frame is presented and read back, or stops with `None`.
    pub fn set_overlay(&mut self, overlay: Option<Overlay>) {
        self.state.overlay = overlay;
    }
}

impl State {
    fn acquire(&mut self) -> Option<Size> {
        if let Some((_, size)) = self.current {
            return Some(size);
        }
        let size = self.size;
        if self.configured != Some(size) && size.width != 0 && size.height != 0 {
            js::configure_context(self.ctx, self.device.id(), self.format.code(), self.usage, size.width, size.height);
            self.configured = Some(size);
        }
        self.configured?;
        let mut dims = [0u32; 2];
        let tex = js::current_texture(self.ctx, &mut dims);
        if tex == 0 {
            self.configured = None;
            return None;
        }
        let actual = Size::new(dims[0], dims[1]);
        self.current = Some((tex, actual));
        Some(actual)
    }

    fn depth_stencil_import(&mut self, gpu: &mut WebGpu, size: Size) -> TextureId {
        let existing = match self.depth_stencil {
            Some((tex, current_size)) if current_size == size => Some(tex),
            Some((old_tex, _)) => {
                if let Some(import) = self.depth_import.take() {
                    destroy_unused(gpu, [ResourceId::Texture(import)]);
                }
                gpu.defer_destroy(old_tex);
                self.depth_stencil = None;
                None
            }
            None => None,
        };
        let tex = existing.unwrap_or_else(|| {
            let fmt = super::gpu::texture_format_code(self.depth_stencil_format);
            let tex =
                js::create_texture(self.device.id(), size.width, size.height, 1, fmt, texture_usage::RENDER_ATTACHMENT);
            self.depth_stencil = Some((tex, size));
            tex
        });
        *self.depth_import.get_or_insert_with(|| {
            gpu.import_texture_handle(
                tex,
                size,
                Some(self.depth_stencil_format),
                TextureUsage { sampled: false, render_target: true, copy_src: false },
            )
        })
    }

    fn read_back(&mut self, gpu: &mut WebGpu, tex: u32, size: Size) {
        let imported = gpu.import_texture_handle(
            tex,
            size,
            Some(self.format.to_texture_format()),
            TextureUsage { sampled: false, render_target: true, copy_src: true },
        );
        let readback = gpu.read_texture(imported, TextureRegion::whole(size));
        destroy_unused(gpu, [ResourceId::Texture(imported)]);
        match readback {
            Ok(readback) => {
                if let Some((stale, _)) = self.pending_readback.replace((readback, size)) {
                    destroy_unused(gpu, [ResourceId::Readback(stale)]);
                }
            }
            Err(error) => log_readback_failed(error),
        }
    }

    fn finish_readback(&mut self, gpu: &mut WebGpu) {
        let Some((readback, size)) = self.pending_readback.take() else {
            return;
        };
        let mut texels = match gpu.take_readback(readback, false) {
            Ok(Some(texels)) => texels,
            Ok(None) => {
                self.pending_readback = Some((readback, size));
                return;
            }
            Err(error) => {
                log_readback_failed(error);
                return;
            }
        };
        if self.format == SurfaceFormat::Bgra8Unorm {
            for texel in texels.as_chunks_mut::<4>().0 {
                texel.swap(0, 2);
            }
        }
        self.readback = Some(FramePixels { size, data: texels });
    }

    fn begin_frame(&mut self, gpu: &mut WebGpu) -> Option<FrameImage> {
        let size = self.acquire()?;
        let depth_stencil = self.depth_stencil_import(gpu, size);
        let (tex, _) = self.current?;
        let color_format = self.format.to_texture_format();
        let color = *self.color_import.get_or_insert_with(|| {
            gpu.import_texture_handle(
                tex,
                size,
                Some(color_format),
                TextureUsage { sampled: false, render_target: true, copy_src: true },
            )
        });
        let targets = TargetFormats { color: Some(color_format), depth_stencil: Some(self.depth_stencil_format) };
        Some(FrameImage { size, color, depth_stencil: Some(depth_stencil), keeps_depth: false, targets })
    }

    fn end_frame(&mut self, gpu: &mut WebGpu) -> Result<Handoff, Error> {
        if let Some(color) = self.color_import.take() {
            destroy_unused(gpu, [ResourceId::Texture(color)]);
        }
        let Some((tex, size)) = self.current.take() else {
            return Ok(Handoff::Dropped);
        };
        if let Some(overlay) = self.overlay.as_mut() {
            let view_id = js::create_texture_view(tex, 0, 0);
            let device = js::get_handle(self.device.id());
            let queue = js::get_handle(self.device.queue_id());
            let view = js::get_handle(view_id);
            overlay(&OverlayTarget { device: &device, queue: &queue, view: &view, format: self.format, size });
            js::free(view_id);
        }
        if std::mem::take(&mut self.readback_requested) {
            self.read_back(gpu, tex, size);
            self.finish_readback(gpu);
        }
        // Release our reference to the canvas texture; the browser compositor
        // presents it when this turn yields.
        js::free(tex);
        if self.device.lost().is_some() {
            return Err(Error::wasm_kind(ErrorKind::Failed));
        }
        Ok(Handoff::Presented)
    }
}

impl FrameTarget for SurfaceTarget {
    type Gpu = WebGpu;

    fn resize(&mut self, _gpu: &mut WebGpu, size: Size) {
        self.state.size = size;
    }

    fn begin_frame(&mut self, gpu: &mut WebGpu) -> Option<FrameImage> {
        self.state.begin_frame(gpu)
    }

    fn end_frame(&mut self, gpu: &mut WebGpu) -> Result<Handoff, Error> {
        self.state.end_frame(gpu)
    }

    fn tear_down(&mut self, gpu: &mut WebGpu) {
        let state = &mut *self.state;
        if let Some((readback, _)) = state.pending_readback.take() {
            destroy_unused(gpu, [ResourceId::Readback(readback)]);
        }
        if let Some(id) = state.color_import.take() {
            destroy_unused(gpu, [ResourceId::Texture(id)]);
        }
        if let Some(id) = state.depth_import.take() {
            destroy_unused(gpu, [ResourceId::Texture(id)]);
        }
        if let Some((tex, _)) = state.depth_stencil.take() {
            gpu.defer_destroy(tex);
        }
    }
}

#[inline(never)]
fn log_readback_failed(_error: mln_gfx::gpu::GpuError) {
    mln_gfx::log::emit_wasm(mln_gfx::log::LEVEL_ERROR, log_target::RENDER, log_target::RENDER);
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some((tex, _)) = self.current {
            js::free(tex);
        }
        if let Some((tex, _)) = self.depth_stencil {
            js::destroy_free(tex);
        }
        js::unconfigure_context(self.ctx);
    }
}
