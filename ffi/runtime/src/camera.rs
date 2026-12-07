//! The options of the camera commands that the core map takes as separate
//! calls: fitting an area, the viewport and the tile settings.

pub use mln_engine::camera::{CameraFitArea, CameraFitUpdate, TileOptions, ViewportOptions};
pub(crate) use mln_engine::camera::{camera_for, set_tile_options, set_viewport};
