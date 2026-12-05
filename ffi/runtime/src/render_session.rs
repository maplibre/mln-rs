//! Render sessions' frame pacing ([`crate::api::render_session`]): the
//! pacer of the display that a session's options name.

use std::sync::Arc;

use mln_runtime::frame_pacer::{FramePacer, Limit};
use mln_style::error::Error;

use crate::api::render_session::FramePacingOptions;

/// A pacer of the display that `options` names, at its frame rate limit.
pub(crate) fn frame_pacer(options: FramePacingOptions) -> Result<Arc<FramePacer>, Error> {
    let limit = match options.maximum_frames_per_second {
        Some(frames_per_second) => Some(Limit::new(frames_per_second).ok_or_else(|| {
            Error::invalid_argument("the frame pacing's maximum_frames_per_second must be greater than zero")
        })?),
        None => None,
    };
    let Some(view) = options.view else {
        return FramePacer::new(limit);
    };
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos"))]
    {
        // SAFETY: the adapter vouches that the pointer is the host's NSView
        // or UIView, as the option's docs say.
        unsafe { FramePacer::for_view(view.as_non_null(), limit) }
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "tvos")))]
    {
        let _ = view;
        Err(Error::unsupported("the frame pacing's view needs macOS, iOS or tvOS"))
    }
}
