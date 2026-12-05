//! Read the pixels and textures of the frames that a render session renders.

use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;

use crate::api::render_session::RenderSession;
use crate::api::style::PremultipliedRgba8Image;
use crate::ffi;
use crate::vocab::Completion;

#[ffi::export]
impl RenderSession {
    /// Reads the pixels of the last frame that the session rendered, with
    /// their rows packed.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the session's capabilities lack
    ///   readback.
    /// - [`ErrorKind::InvalidState`] when the session was detached, abandoned,
    ///   released or disposed.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidState`] when the session hasn't rendered a frame
    ///   since it attached, resized, or changed its target.
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the readback runs.
    #[ffi(execution = query)]
    pub fn read_texture(&self) -> Result<Completion<PremultipliedRgba8Image>, Error> {
        Ok(self.inner().read_texture()?.map(packed_image))
    }
}

/// An image of `image`'s pixels, whose rows of 4 bytes a pixel it packs.
fn packed_image(image: PremultipliedImage) -> PremultipliedRgba8Image {
    let width = image.size.width;
    PremultipliedRgba8Image { width, height: image.size.height, stride: width.saturating_mul(4), pixels: image.data }
}
