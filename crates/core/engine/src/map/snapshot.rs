//! A copy of a map's state, which [`Map::snapshot`](crate::map::Map::snapshot)
//! takes.

use glam::{DQuat, DVec3};
use mln_style::HostTransitionSettings;
use mln_style::crs::NorthDirection;
use mln_style::geo::LatLngBounds;

use crate::camera::{
    BearingLimit, BoundOptions, CameraElasticity, ConstrainMode, FreeCameraOptions, GlobePanMode, MapView, PitchLimit,
};

/// A map's state at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct MapSnapshot {
    /// Grows with each change to the map's state. Two snapshots with the same
    /// generation show the same state.
    pub generation: u64,
    /// Counts the updates that the map has sent to its renderer. A frame shows
    /// the map's state as of this snapshot once it renders this update.
    pub update_generation: u64,
    /// Whether the style and every resource that the view needs have loaded,
    /// and the renderer has drawn them.
    pub fully_loaded: bool,
    pub gesture_in_progress: bool,
    /// Whether any camera command is still animating.
    pub transition_in_progress: bool,
    pub tile: TileSettings,
    pub bounds: CameraBounds,
    pub free_camera: FreeCamera,
    pub view: MapView,
    /// Whether the map draws as a globe, alone or blending into Mercator.
    pub globe_rendering: bool,
    /// Where true geographic North points on screen at the camera's center,
    /// ignoring pitch perspective.
    pub north_direction: NorthDirection,
    /// How the style's transitions run, as
    /// [`Map::set_host_transition_settings`](crate::map::Map::set_host_transition_settings)
    /// sets them.
    pub host_transition: HostTransitionSettings,
}

/// How a map picks the tiles to load.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileSettings {
    /// How many zoom levels lower the map also loads tiles for, so it can show
    /// a coarse map while the current tiles load.
    pub prefetch_zoom_delta: u8,
    /// How many zoom levels a tile's zoom may be from the one its size on
    /// screen calls for before the map loads it at another: finer for a tile
    /// that the camera magnifies more than that, and coarser for one it
    /// shrinks more. At 0 every tile loads at the zoom its size on screen
    /// calls for; higher values keep more of a pitched view, a globe or
    /// terrain at the map's zoom, with the layers and the detail that zoom
    /// shows. On a globe zoomed out until a source's tiles are at zoom 4 or
    /// below, it has no effect on that source: the view's tiles are all at
    /// that zoom.
    pub lod_zoom_tolerance: f64,
    /// Zoom levels to add for picking the detail. Below 0 loads fewer tiles.
    pub lod_zoom_shift: f64,
}

/// All the limits on a map's camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraBounds {
    /// The area that the camera's center stays within, or `None` when no area
    /// limits it.
    pub bounds: Option<LatLngBounds>,
    /// How the map constrains the camera to the world or `bounds`.
    pub constrain_mode: ConstrainMode,
    pub min_zoom: f64,
    pub max_zoom: f64,
    /// The lowest pitch, in degrees.
    pub min_pitch: f64,
    /// The highest pitch ceiling, in degrees (fixed or zoom-curved).
    pub max_pitch: PitchLimit,
    /// Bearing constraint, in degrees.
    pub bearing: BearingLimit,
    /// How pan, fling, and anchored zoom move the camera on a globe.
    pub globe_pan_mode: GlobePanMode,
    /// Interactive rubber-band and spring-back parameters (pitch and bearing
    /// overscroll in degrees).
    pub elasticity: CameraElasticity,
}

impl From<CameraBounds> for BoundOptions {
    /// Options that set every limit.
    fn from(bounds: CameraBounds) -> Self {
        BoundOptions {
            bounds: Some(bounds.bounds.unwrap_or_else(LatLngBounds::infinite)),
            constrain_mode: Some(bounds.constrain_mode),
            min_zoom: Some(bounds.min_zoom),
            max_zoom: Some(bounds.max_zoom),
            min_pitch: Some(bounds.min_pitch),
            max_pitch: Some(bounds.max_pitch),
            bearing: Some(bounds.bearing),
            globe_pan_mode: Some(bounds.globe_pan_mode),
            elasticity: Some(bounds.elasticity),
            animation: None,
        }
    }
}

/// A camera's whole position and orientation in three dimensions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FreeCamera {
    /// The position in the map's world square, which is 1 wide: (0, 0) is its
    /// northwest corner and (1, 1) its southeast corner. `z` is the altitude
    /// in the same units. These are Web Mercator units on a Mercator map, and
    /// a registered projection's on a map drawn in one
    /// ([`FreeCameraOptions::position`]).
    pub position: DVec3,
    /// The rotation from looking straight down with north at the top of the
    /// screen, as a unit quaternion.
    pub orientation: DQuat,
}

impl From<FreeCamera> for FreeCameraOptions {
    /// Options that set the position and the orientation.
    fn from(camera: FreeCamera) -> Self {
        FreeCameraOptions { position: Some(camera.position), orientation: Some(camera.orientation) }
    }
}
