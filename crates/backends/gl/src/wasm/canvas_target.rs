//! Browser canvas target backed by a WebGL2 context on an `OffscreenCanvas` or
//! an `HTMLCanvasElement`.

use mln_gfx::frame::{FrameImage, FrameTarget, Handoff};
use mln_gfx::{Error, Size};
use wasm_bindgen::JsValue;
use web_sys::{HtmlCanvasElement, OffscreenCanvas};

use super::gpu::{FrameImports, GlGpu, RendererBackend, default_framebuffer, open_offscreen_ctx};
use super::js::{self, open_kind as open_op};
use super::web_borrowed::WebGlDevice;
use crate::gl_err;

/// Creates a headless WebGL2 backend backed by a 1x1 `OffscreenCanvas`, for
/// offscreen FBO rendering and pixel readback.
pub(crate) fn offscreen_webgl2_backend() -> Result<RendererBackend, Error> {
    let packed = open_offscreen_ctx();
    let ctx = packed >> 2;
    if ctx == 0 {
        return Err(if packed == 1 {
            gl_err!(Unsupported, "the canvas has no WebGL2 context")
        } else {
            gl_err!(Failed, "creating an offscreen WebGL2 context failed")
        });
    }
    Ok(RendererBackend::from_context(ctx))
}

/// A canvas that a [`CanvasTarget`] draws into.
#[derive(Clone, Debug)]
pub enum WebCanvas {
    /// A canvas off the page, such as one that the page transferred to a Web
    /// Worker.
    Offscreen(OffscreenCanvas),
    /// A canvas element of the page.
    Element(HtmlCanvasElement),
}

impl From<OffscreenCanvas> for WebCanvas {
    fn from(canvas: OffscreenCanvas) -> WebCanvas {
        WebCanvas::Offscreen(canvas)
    }
}

impl From<HtmlCanvasElement> for WebCanvas {
    fn from(canvas: HtmlCanvasElement) -> WebCanvas {
        WebCanvas::Element(canvas)
    }
}

impl WebCanvas {
    fn as_js_value(&self) -> &JsValue {
        match self {
            WebCanvas::Offscreen(canvas) => canvas.as_ref(),
            WebCanvas::Element(canvas) => canvas.as_ref(),
        }
    }

    fn set_size(&self, size: Size) {
        js::open_ctx(open_op::SET_SIZE, self.as_js_value(), size.width, size.height);
    }
}

/// Frames drawn into a canvas, which the browser presents.
pub struct CanvasTarget {
    canvas: WebCanvas,
    size: Size,
    canvas_size: Size,
    keeps_depth: bool,
    image: FrameImports,
}

impl CanvasTarget {
    /// A backend on the WebGL2 context of `canvas`, which the canvas makes
    /// unless it has one, and a target that draws into the canvas, whose
    /// drawing buffer becomes `size` pixels.
    pub fn with_backend(canvas: impl Into<WebCanvas>, size: Size) -> Result<(RendererBackend, CanvasTarget), Error> {
        let canvas = canvas.into();
        let packed = js::open_ctx(open_op::CANVAS, canvas.as_js_value(), size.width, size.height);
        let ctx = packed >> 2;
        if ctx == 0 {
            return Err(if packed == 1 {
                gl_err!(Unsupported, "the canvas has no WebGL2 context")
            } else {
                gl_err!(Failed, "creating a WebGL2 context failed")
            });
        }
        let keeps_depth = (packed & 2) != 0;
        let backend = RendererBackend::from_context(ctx);
        Ok((backend, CanvasTarget { canvas, size, canvas_size: size, keeps_depth, image: FrameImports::default() }))
    }

    /// A backend on the host's wrapped WebGL2 context `device`, and a target
    /// that draws into `canvas`, which must be the context's own canvas.
    pub fn with_wrapped(
        device: &WebGlDevice,
        canvas: impl Into<WebCanvas>,
        size: Size,
    ) -> Result<(RendererBackend, CanvasTarget), Error> {
        let canvas = canvas.into();
        if !device.matches_canvas(canvas.as_js_value()) {
            return Err(gl_err!(
                InvalidArgument,
                "a web canvas target on a wrapped WebGL2 device must use that context's canvas"
            ));
        }
        canvas.set_size(size);
        let keeps_depth = js::open_ctx(open_op::PRESERVES_DB, device.context().as_ref(), 0, 0) != 0;
        let backend = RendererBackend::from_web_gl(device);
        Ok((backend, CanvasTarget { canvas, size, canvas_size: size, keeps_depth, image: FrameImports::default() }))
    }
}

impl FrameTarget for CanvasTarget {
    type Gpu = GlGpu;

    fn resize(&mut self, _gpu: &mut GlGpu, size: Size) {
        self.size = size;
    }

    fn begin_frame(&mut self, gpu: &mut GlGpu) -> Option<FrameImage> {
        let size = self.size;
        if size != std::mem::replace(&mut self.canvas_size, size) {
            self.canvas.set_size(size);
        }
        let keeps_depth = self.keeps_depth;
        self.image.get_or_import(|| {
            let (mut image, imported) = default_framebuffer(gpu, size)?;
            image.keeps_depth = keeps_depth;
            Some((image, imported))
        })
    }

    fn end_frame(&mut self, gpu: &mut GlGpu) -> Result<Handoff, Error> {
        self.image.release(gpu);
        Ok(Handoff::Presented)
    }

    fn tear_down(&mut self, gpu: &mut GlGpu) {
        self.image.release(gpu);
    }
}
