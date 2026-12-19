//! The texture that a video source's frames go into, which raster layers
//! sample as they sample an image source's image.

use std::sync::Arc;

use mln_gfx::gpu::{Gpu, GpuError, TextureFormat};

use crate::draw::context::Context;
use crate::draw::store::Texture;
use crate::draw::texture2d::texture_size;
use crate::image::ImageFrame;
use crate::video::{FrameSlot, VideoFrame, VideoPixels};

/// Outcome of writing a video source's newest frame into `ImageTile::dynamic_texture`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VideoUpload {
    /// Whether the source can satisfy a still render request.
    pub(crate) ready: bool,
    /// Whether a new frame was written into the texture (invalidating terrain drapes).
    pub(crate) changed: bool,
    /// Whether the target texture was created or replaced (requiring raster layer rebind).
    pub(crate) rebound: bool,
}

/// Uploads a video source's frames into the shared standalone texture owned by
/// [`ImageTile`](super::render_image_source::ImageTile).
pub(crate) struct VideoTexture {
    frames: Arc<FrameSlot>,
    /// The generation of the frame the texture holds, 0 for none.
    seen: u64,
}

impl VideoTexture {
    pub(crate) fn new(frames: Arc<FrameSlot>) -> VideoTexture {
        VideoTexture { frames, seen: 0 }
    }

    /// Whether this uploader tracks the exact same `FrameSlot`.
    pub(crate) fn is_same_stream(&self, frames: &Arc<FrameSlot>) -> bool {
        Arc::ptr_eq(&self.frames, frames)
    }

    /// Resets GPU state on context loss so the next frame re-uploads cleanly.
    pub(crate) fn reset(&mut self) {
        self.seen = 0;
    }

    /// Writes the slot's newest frame into `target` through `gpu`, if `target`
    /// doesn't hold it yet.
    pub(crate) fn upload(
        &mut self,
        gpu: &mut dyn Gpu,
        context: &mut Context,
        target: &mut Option<Texture>,
    ) -> VideoUpload {
        let Some(newest) = self.frames.newer_than(self.seen) else {
            return VideoUpload {
                ready: target.is_some() || self.frames.failure().is_some(),
                changed: false,
                rebound: false,
            };
        };
        let size = newest.frame.size;
        let had_target = target.is_some();
        // Leave the last drawable frame intact if uploading a replacement
        // resolution fails.
        let previous = target.take_if(|texture| context.texture(texture).is_none_or(|t| t.size() != size));
        let rebound = !had_target || previous.is_some();
        let result = Self::write(gpu, context, target, &newest.frame);
        if result.is_err() {
            if previous.is_some() {
                *target = previous;
            } else if !had_target {
                *target = None;
            }
        }
        match result {
            Ok(()) => {
                self.seen = newest.generation;
                VideoUpload { ready: true, changed: true, rebound }
            }
            Err(error) => {
                if !matches!(error, GpuError::OutOfMemory(_)) {
                    self.seen = newest.generation;
                }
                context.fail(format!("Drawing a video frame failed: {error}"));
                VideoUpload { ready: false, changed: false, rebound: false }
            }
        }
    }

    fn write(
        gpu: &mut dyn Gpu,
        context: &mut Context,
        target: &mut Option<Texture>,
        frame: &VideoFrame,
    ) -> Result<(), GpuError> {
        let size = frame.size;
        if size.is_empty() || size.width.max(size.height) > context.caps().max_texture_size {
            return Err(GpuError::Invalid("invalid video frame dimensions".to_owned()));
        }
        let texture = target
            .get_or_insert_with(|| {
                context.add_texture_with(|texture| {
                    texture.set_format(TextureFormat::Rgba8Unorm);
                })
            })
            .clone();
        match &frame.pixels {
            VideoPixels::Image(image) => {
                if texture_size(image.size()) != size || matches!(image, ImageFrame::Pixels(pixels) if !pixels.valid())
                {
                    return Err(GpuError::Invalid("invalid video image".into()));
                }
                context.upload_image_frame(gpu, &texture, image)
            }
        }
    }
}
