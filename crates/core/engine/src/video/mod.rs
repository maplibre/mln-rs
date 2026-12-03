//! The video of a style's video sources.
//!
//! The map never decodes video. A source type whose sources play a video
//! describes each with a [`Video`]: its URLs and the [`FrameSlot`] its frames
//! go to. For each source so described, the map opens a [`VideoPlayer`] of
//! the [`VideoPlayers`] it was given ([`Map::set_video_players`]), which
//! reads the video's bytes through the map's storage ([`ByteSource`]) and
//! pushes each frame it decodes to the slot, in memory or on the GPU, from
//! its own threads. Each frame asks the map for an update, and the
//! renderer draws the slot's newest frame where the type supplies it
//! ([`Supply::video`]).
//!
//! A player plays at once, muted, from the start and in a loop; the map
//! steers it ([`Map::control_video`]) and drops it with its source, or when
//! the source's URLs change.
//!
//! [`Map::set_video_players`]: crate::map::Map::set_video_players
//! [`Map::control_video`]: crate::map::Map::control_video
//! [`Supply::video`]: crate::source::Supply::video

mod bytes;
mod player;
mod slot;
pub(crate) mod videos;

use std::sync::Arc;

pub use bytes::ByteSource;
#[cfg(unix)]
pub use mln_gfx::video::DmaBufPlane;
#[cfg(target_family = "wasm")]
pub use mln_gfx::video::WebImage;
pub use mln_gfx::video::{
    CpuPlane, FrameKeepAlive, FrameLease, GpuFrame, ImportedFrame, PlaneLayout, VideoFrame, VideoPixels, YuvColor,
    YuvMatrix, YuvRange,
};
pub use player::{NoPlayers, OpenRequest, VideoControl, VideoPlayer, VideoPlayers};
pub use slot::{FrameSink, FrameSlot, Newest};

/// What a video source's description is: the video's URLs, which its player
/// tries in order, and the slot its frames go to. A new description, as
/// a change of the URLs loads, plays the video anew in a new slot.
#[derive(Debug)]
pub struct Video {
    urls: Arc<[String]>,
    frames: Arc<FrameSlot>,
}

impl Video {
    /// The video at the first of `urls` a player plays, which no frame has
    /// come of yet.
    #[must_use]
    pub fn new(urls: Arc<[String]>) -> Video {
        Video { urls, frames: FrameSlot::new() }
    }

    /// The video's URLs, in the order a player tries them.
    #[must_use]
    pub fn urls(&self) -> &Arc<[String]> {
        &self.urls
    }

    /// Where the video's player pushes its frames.
    #[must_use]
    pub fn frames(&self) -> &Arc<FrameSlot> {
        &self.frames
    }
}
