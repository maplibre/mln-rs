//! Values of every shape.

use crate::ffi;

/// A point on the map.
#[ffi::record(c_receiver = "coordinate")]
pub struct LatLng {
    pub latitude: f64,
    pub longitude: f64,
}

/// The overlays that show how the map draws, each a bit of its own.
#[ffi::flags(
    bits(
        /// The borders of each tile.
        TILE_BORDERS = 0,
        COLLISION = 40,
    ),
    constants(
        /// Every overlay.
        ALL = [TILE_BORDERS, COLLISION],
    ),
    c_bit_prefix = "debug_overlay",
)]
pub struct DebugOverlays(u64);

/// Space around the map's center, in pixels.
#[ffi::options(unsized, c_mask = "edge")]
#[derive(Default)]
pub struct Edges {
    #[ffi(bit = 0)]
    pub top: Option<f64>,
    #[ffi(bit = 1)]
    pub bottom: Option<f64>,
}

/// How the camera moves.
#[ffi::options(c_mask = "camera_option")]
#[derive(Default)]
pub struct CameraOptions {
    /// Where the camera looks, or none to keep its center.
    #[ffi(bit = 0)]
    pub center: Option<LatLng>,
    pub padding: Edges,
}

/// What a source reports about itself.
#[ffi::record]
pub struct SourceState {
    /// The zoom that the source has loaded, if any.
    #[ffi(bit = 0)]
    pub zoom: Option<f64>,
    /// Why the source failed, or none.
    pub error: Option<ErrorKind>,
}

/// Where a map draws.
#[ffi::union(sized, c_kind = "surface_kind")]
#[repr(u32)]
pub enum Surface {
    /// Nowhere, until it gets a surface.
    Detached = 0,
    /// Around a point.
    Anchored(LatLng) = 1,
}

/// A map.
#[ffi::object]
#[derive(Clone)]
pub struct Map(Arc<Inner>);

#[ffi::export]
impl Map {
    /// Creates a map.
    pub fn new(surface: Surface) -> Result<Self, Error> {}

    /// Moves the camera.
    pub fn jump_to(&self, options: CameraOptions) -> Result<(), Error> {}

    /// Centers the map, or keeps its center for none, at a zoom, or its zoom
    /// for none, and shows overlays, or keeps its overlays for none.
    pub fn set_center(
        &self,
        center: Option<LatLng>,
        zoom: Option<f64>,
        overlays: Option<DebugOverlays>,
    ) -> Result<(), Error> {
    }

    /// Reads the map's center.
    pub fn get_center(&self) -> LatLng {}

    /// Reads the map's zoom, if it has one.
    #[ffi(c_result = "zoom")]
    pub fn get_zoom(&self) -> Option<f64> {}

    /// Reads the overlays that the map shows.
    pub fn get_debug(&self) -> DebugOverlays {}

    /// Reads a source's state, or none when the map has no such source.
    pub fn get_source_state(&self, id: &str) -> Result<Option<SourceState>, Error> {}

    /// Reads the map that this one follows, if any.
    pub fn get_leader(&self) -> Option<Map> {}

    /// Follows another map, or stops following for none.
    pub fn follow(&self, leader: Option<&Map>) -> Result<(), Error> {}
}

/// The most maps at once.
#[ffi::export]
pub fn max_maps() -> u32 {}
