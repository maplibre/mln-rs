//! A complete map frame copied to a desynchronized canvas in one WebGL call.

use mln_engine::camera::LogicalExtent;
use mln_engine::target::{BorrowedRing, ConsumerSync, Device, GpuSync, SyncKind, SyncKinds, physical_size};
use mln_engine::{Map, MapTarget};
use mln_gl::{BorrowedTextures, WebTexture};
use mln_style::error::Error;
use web_sys::{OffscreenCanvas, WebGl2RenderingContext as Gl, WebGlFramebuffer, WebGlTexture};

pub(crate) struct Blit {
    canvas: OffscreenCanvas,
    gl: Gl,
    frame: WebGlFramebuffer,
    color: WebGlTexture,
    size: mln_gfx::Size,
    resize_canvas: bool,
}

impl Blit {
    pub(crate) fn new(canvas: OffscreenCanvas, gl: Gl, extent: LogicalExtent) -> Result<(Self, MapTarget), Error> {
        let device = Device::web_gl(&gl)?;
        let blit = Self::allocate(canvas, gl, extent)?;
        let target = MapTarget::Borrowed {
            size: extent.size,
            device,
            ring: blit.ring(),
            producer_sync_kinds: SyncKinds::of(&[SyncKind::QueueOrder]),
        };
        Ok((blit, target))
    }

    fn allocate(canvas: OffscreenCanvas, gl: Gl, extent: LogicalExtent) -> Result<Self, Error> {
        let size = physical_size(extent.size, extent.scale_factor)?;
        let frame = gl.create_framebuffer().ok_or_else(|| Error::failed("creating a WebGL framebuffer"))?;
        let Some(color) = gl.create_texture() else {
            gl.delete_framebuffer(Some(&frame));
            return Err(Error::failed("creating a WebGL texture"));
        };
        let blit =
            Self { canvas, gl, frame, color, size: mln_gfx::Size::new(size.width, size.height), resize_canvas: true };
        let gl = &blit.gl;
        gl.bind_texture(Gl::TEXTURE_2D, Some(&blit.color));
        gl.tex_storage_2d(Gl::TEXTURE_2D, 1, Gl::RGBA8, size.width as i32, size.height as i32);
        gl.bind_texture(Gl::TEXTURE_2D, None);
        gl.bind_framebuffer(Gl::READ_FRAMEBUFFER, Some(&blit.frame));
        gl.framebuffer_texture_2d(Gl::READ_FRAMEBUFFER, Gl::COLOR_ATTACHMENT0, Gl::TEXTURE_2D, Some(&blit.color), 0);
        let status = gl.check_framebuffer_status(Gl::READ_FRAMEBUFFER);
        gl.bind_framebuffer(Gl::READ_FRAMEBUFFER, None);
        if status != Gl::FRAMEBUFFER_COMPLETE {
            return Err(Error::failed("incomplete WebGL blit framebuffer"));
        }
        Ok(blit)
    }

    // Rendering and blitting share one command stream, so a single slot suffices.
    fn ring(&self) -> BorrowedRing {
        BorrowedRing::gl(BorrowedTextures {
            textures: vec![WebTexture::new(self.color.clone())],
            depth_textures: Vec::new(),
            size: self.size,
        })
    }

    pub(crate) fn resize(&mut self, map: &mut Map, extent: LogicalExtent) -> Result<(), Error> {
        let next = Self::allocate(self.canvas.clone(), self.gl.clone(), extent)?;
        map.set_ring(extent, next.ring())?;
        *self = next;
        Ok(())
    }

    pub(crate) fn present(&mut self, map: &mut Map) -> Result<(), Error> {
        let frame = map.acquire_frame()?.ok_or_else(|| Error::failed("no rendered frame to blit"))?;
        // Resizing clears the canvas. Do it in the same task as the first copy.
        let (width, height) = (self.size.width, self.size.height);
        if std::mem::take(&mut self.resize_canvas) {
            if self.canvas.width() != width {
                self.canvas.set_width(width);
            }
            if self.canvas.height() != height {
                self.canvas.set_height(height);
            }
        }
        let gl = &self.gl;
        gl.disable(Gl::SCISSOR_TEST);
        gl.bind_framebuffer(Gl::READ_FRAMEBUFFER, Some(&self.frame));
        gl.bind_framebuffer(Gl::DRAW_FRAMEBUFFER, None);
        let (w, h) = (width as i32, height as i32);
        gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, Gl::COLOR_BUFFER_BIT, Gl::NEAREST);
        gl.bind_framebuffer(Gl::READ_FRAMEBUFFER, None);
        map.release_frame(frame, ConsumerSync::of(GpuSync::of(SyncKind::QueueOrder))).map_err(|err| err.error)
    }
}

impl Drop for Blit {
    fn drop(&mut self) {
        self.gl.delete_framebuffer(Some(&self.frame));
        self.gl.delete_texture(Some(&self.color));
    }
}
