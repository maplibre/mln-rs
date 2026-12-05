//! Maps, the types that describe their camera and view, and offline regions.

use mln_style::error::Error;

use crate::ffi;

/// A size in logical pixels, which the map's scale factor turns into pixels.
#[ffi::remote(mln_style::size::Size)]
pub struct LogicalSize {
    pub width: u32,
    pub height: u32,
}

/// A geographic coordinate, in degrees.
#[ffi::record(c_receiver = "coordinate")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LatLng {
    pub latitude: f64,
    pub longitude: f64,
}

/// The coordinate, checked to have a finite latitude from -90 to 90 and a
/// finite longitude. The longitude keeps the copy of the world that it names.
impl TryFrom<LatLng> for mln_style::geo::LatLng {
    type Error = Error;

    fn try_from(coordinate: LatLng) -> Result<Self, Error> {
        let LatLng { latitude, longitude } = coordinate;
        if !(-90.0..=90.0).contains(&latitude) || !longitude.is_finite() {
            return Err(Error::invalid_argument(
                "latitude must be finite and within [-90, 90], and longitude must be finite",
            ));
        }
        Self::new(latitude, longitude)
    }
}

impl From<mln_style::geo::LatLng> for LatLng {
    fn from(coordinate: mln_style::geo::LatLng) -> Self {
        Self { latitude: coordinate.latitude(), longitude: coordinate.longitude() }
    }
}

/// A size in logical pixels, and the physical pixels in each logical pixel.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LogicalExtent {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
}

/// The extent, checked to have a positive size and a finite, positive scale
/// factor.
impl TryFrom<LogicalExtent> for mln_runtime::LogicalExtent {
    type Error = Error;

    fn try_from(extent: LogicalExtent) -> Result<Self, Error> {
        let LogicalExtent { width, height, scale_factor } = extent;
        if width == 0 || height == 0 || !scale_factor.is_finite() || scale_factor <= 0.0 {
            return Err(Error::invalid_argument("an extent's size and scale factor must be positive"));
        }
        Ok(Self::new(mln_style::size::Size::new(width, height), scale_factor))
    }
}

/// A point on the screen, in logical pixels from the map's top-left corner.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenPoint {
    pub x: f64,
    pub y: f64,
}

/// A rectangle of the screen, from its `min` corner to its `max` corner.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenBox {
    pub min: ScreenPoint,
    pub max: ScreenPoint,
}

/// Distances in logical pixels from each edge of the map.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EdgeInsets {
    pub top: f64,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
}

/// A rectangle of coordinates, from its southwest to its northeast corner.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LatLngBounds {
    pub southwest: LatLng,
    pub northeast: LatLng,
}

/// A vector in three dimensions.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// A vector in four dimensions, such as a point in homogeneous coordinates.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec4 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

/// A 4×4 matrix, by its columns: it takes a vector to `x` times the vector's
/// x, plus `y` times its y, `z` times its z, and `w` times its w. In memory it
/// is 16 doubles in column-major order, as OpenGL, Metal, Vulkan, and WebGPU
/// shaders take a matrix.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mat4 {
    pub x: Vec4,
    pub y: Vec4,
    pub z: Vec4,
    pub w: Vec4,
}

/// A rotation, as a quaternion.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quaternion {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

/// A timing curve from (0, 0) to (1, 1), with the control points (`x1`,
/// `y1`) and (`x2`, `y2`).
///
/// `x1` and `x2` are between 0 and 1.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UnitBezier {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

/// A map's whole camera.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Camera {
    pub center: LatLng,
    /// The altitude of the center, in meters above sea level.
    pub center_altitude: f64,
    /// Insets from the map's edges. The camera centers within the rest.
    pub padding: EdgeInsets,
    pub zoom: f64,
    /// The rotation from north, in degrees.
    pub bearing: f64,
    /// The tilt toward the horizon, in degrees. 0 looks straight down.
    pub pitch: f64,
    /// The roll, in degrees.
    pub roll: f64,
    /// The vertical field of view, in degrees.
    pub field_of_view: f64,
}

/// A camera, with only the parts that it sets.
#[ffi::options]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraOptions {
    #[ffi(bit = 0)]
    pub center: Option<LatLng>,
    /// The altitude of the center, in meters above sea level.
    #[ffi(bit = 4)]
    pub center_altitude: Option<f64>,
    /// Insets from the map's edges. The camera centers within the rest.
    #[ffi(bit = 5)]
    pub padding: Option<EdgeInsets>,
    /// The screen point that a change to the zoom, bearing, or pitch keeps in
    /// place. A [center](CameraOptions::center) overrides it.
    #[ffi(bit = 6)]
    pub anchor: Option<ScreenPoint>,
    #[ffi(bit = 1)]
    pub zoom: Option<f64>,
    /// The rotation from north, in degrees.
    #[ffi(bit = 2)]
    pub bearing: Option<f64>,
    /// The tilt toward the horizon, in degrees. 0 looks straight down.
    #[ffi(bit = 3)]
    pub pitch: Option<f64>,
    /// The roll, in degrees.
    #[ffi(bit = 7)]
    pub roll: Option<f64>,
    /// The vertical field of view, in degrees.
    #[ffi(bit = 8)]
    pub field_of_view: Option<f64>,
}

/// Options that set every part of `camera`, and no anchor.
impl From<Camera> for CameraOptions {
    fn from(camera: Camera) -> Self {
        let Camera { center, center_altitude, padding, zoom, bearing, pitch, roll, field_of_view } = camera;
        Self {
            center: Some(center),
            center_altitude: Some(center_altitude),
            padding: Some(padding),
            anchor: None,
            zoom: Some(zoom),
            bearing: Some(bearing),
            pitch: Some(pitch),
            roll: Some(roll),
            field_of_view: Some(field_of_view),
        }
    }
}

/// Which edge of the screen north points to.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum NorthOrientation {
    #[default]
    Up = 0,
    Right = 1,
    Down = 2,
    Left = 3,
}

/// How the map keeps the camera within the world or within its bounds.
#[ffi::remote(mln_engine::camera::ConstrainMode)]
#[repr(u32)]
pub enum ConstrainMode {
    None = 0,
    /// Keeps the world filling the view from top to bottom.
    HeightOnly = 1,
    /// Keeps the world filling the view in both directions.
    WidthAndHeight = 2,
    /// Keeps the whole view inside the map's bounds.
    Screen = 3,
}

/// A map's whole viewport: how it orients and constrains its view.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapViewport {
    pub north_orientation: NorthOrientation,
    pub constrain_mode: ConstrainMode,
    pub frustum_offset: EdgeInsets,
    /// Whether the camera's center stands on the terrain, in place of the
    /// center altitude it's given, the style's included.
    pub center_clamped_to_ground: bool,
    /// Whether drags and zooms on a globe turn the bearing to keep the
    /// planet's orientation, which lets a drag carry the camera over a pole.
    pub globe_free_bearing: bool,
}

/// A map's whole projection mode: whether it skews the map or draws it
/// without perspective.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProjectionMode {
    /// Whether the map draws without perspective.
    pub axonometric: bool,
    pub x_skew: f64,
    pub y_skew: f64,
}

/// A projection that a style's
/// [projection](https://maplibre.org/maplibre-style-spec/projection/) names.
#[ffi::remote(mln_style::types::ProjectionType)]
#[repr(u32)]
pub enum ProjectionType {
    Mercator = 0,
    /// Draws the map as a globe.
    VerticalPerspective = 1,
    /// Draws the map as a globe at low zooms, and hands over to Mercator
    /// between zoom 11 and 12.
    Globe = 2,
}

/// A style's projection at one zoom: `from` turning into `to`.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProjectionDefinition {
    pub from: ProjectionType,
    pub to: ProjectionType,
    /// How far `from` has turned into `to`, from 0 to 1. Ignored when `from`
    /// equals `to`. A value outside that range holds at the nearer end.
    pub transition: f64,
}

/// One view of a map: its camera, size, and projection.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapView {
    pub camera: Camera,
    pub extent: LogicalExtent,
    pub projection_mode: ProjectionMode,
    pub viewport: MapViewport,
    /// The style's projection at the camera's zoom.
    pub projection: ProjectionDefinition,
}

/// How a graphics API's clip space holds depth.
#[ffi::remote(mln_runtime::ClipDepthRange)]
#[repr(u32)]
pub enum ClipDepthRange {
    /// Clip z runs from 0 to w, as in Metal, Vulkan, WebGPU, Direct3D, and
    /// OpenGL with `glClipControl(GL_LOWER_LEFT, GL_ZERO_TO_ONE)`.
    ZeroToOne = 1,
    /// Clip z runs from -w to w, as in OpenGL by default.
    NegativeOneToOne = 2,
}

/// Where a frame drew the map, and the depth that it wrote there.
///
/// World coordinates are Web Mercator's. x runs from 0 at 180° west to 1 at
/// 180° east, and on past both into the copies of the world beside the
/// first. y runs from 0 at the north edge of the Mercator world, about 85.05°
/// north, to 1 at its south edge. z is the altitude in meters above sea level,
/// at the scale of the heights of the map's 3D layers, and the map draws its
/// ground at 0.
///
/// When the frame drew the map in a registered projection, such as
/// `identity`, x and y are that projection's instead, and the world has no
/// copies: (0, 0) is the top-left corner of the projection's tile 0/0/0, and
/// (1, 1) its bottom-right corner. For `identity`, the tile spans -90° to 90°
/// of longitude and of latitude.
///
/// `matrix` takes a world point to the clip coordinates where the frame drew
/// it, with the camera's padding, roll, field of view, and center altitude,
/// and the map's viewport and projection mode. Clip y points up, as the map
/// draws with OpenGL, Metal, and WebGPU. The map negates clip y with Vulkan,
/// so negate it there too. At high zooms, single precision can't tell nearby
/// world points apart: subtract an origin near your geometry from its
/// coordinates in double precision, and fold the origin into the matrix,
/// before you convert to float.
///
/// Clip z follows `clip_depth_range`, the convention of the device's graphics
/// API. With the API's default depth range of 0 to 1, a fragment that you
/// draw through `matrix` gets the depth that the map's 3D layers, such as fill
/// extrusions, wrote at the same place: 0 at `near_distance` from the camera,
/// up to `far_depth` at `far_distance`. Depth-tested against the frame's
/// depth, your fragments hide behind the map's 3D layers where those stand in
/// front of them.
///
/// The frame's depth starts at 1. The map's 3D layers write the depth of each
/// of their fragments. A 2D layer below every 3D layer of the style that
/// draws opaque fragments, such as an opaque fill, writes one depth over all
/// of them, wherever they are: the higher the layer, the lower its depth, and
/// every one between `far_depth` and 1. Backgrounds, translucent fragments,
/// and the 2D layers above a 3D layer, such as labels, write no depth. So
/// what you draw through `matrix`, even on the ground, lies in front of every
/// 2D layer.
///
/// While `globe` is true, the frame drew the map onto a globe, and its 2D
/// layers wrote no depth. `matrix` then is the map's Mercator one, which
/// doesn't place points on the globe.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameProjection {
    pub matrix: Mat4,
    pub clip_depth_range: ClipDepthRange,
    /// The distance from the camera to the plane where the depth that you get
    /// through `matrix` is 0, along the camera's view. Like `far_distance`, it
    /// is in pixels of the map at the camera's zoom, where the world is
    /// 512 × 2^zoom pixels wide.
    pub near_distance: f64,
    /// The distance to the plane where the depth is `far_depth`.
    pub far_distance: f64,
    /// The depth at `far_distance`, below 1.
    pub far_depth: f64,
    /// Whether the frame drew the map as a globe, alone or blending into
    /// Mercator.
    pub globe: bool,
}

/// How a map renders.
#[ffi::remote(mln_engine::map::MapMode)]
#[repr(u32)]
pub enum MapMode {
    /// Renders continually as the map changes.
    Continuous = 0,
    /// Renders still images of a view.
    Static = 1,
    /// Renders still images of single tiles.
    Tile = 2,
}

/// How far the terrain's skirts reach down from the edges of its tiles,
/// which hide the gaps between tiles of different zooms.
#[ffi::remote(mln_engine::map::TerrainSkirtLength)]
#[repr(u32)]
pub enum TerrainSkirtLength {
    /// A fifth of a tile's width at the map's zoom.
    Auto = 0,
    /// No skirts.
    None = 1,
}

/// What a command of a map or its render session changed, which its
/// completion resolves with.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MapUpdate {
    /// The first generation of the map's snapshots that includes the change.
    pub generation: u64,
    /// The first generation of the map's render updates, as its frames report
    /// them, that includes the change.
    pub render_update_generation: u64,
}

impl From<mln_runtime::Applied> for MapUpdate {
    fn from(applied: mln_runtime::Applied) -> Self {
        Self { generation: applied.generation, render_update_generation: applied.render_update_generation }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_must_be_on_the_globe() {
        let inside = mln_style::geo::LatLng::try_from(LatLng { latitude: 90.0, longitude: 540.0 }).unwrap();
        assert_eq!(LatLng::from(inside), LatLng { latitude: 90.0, longitude: 540.0 });
        for (latitude, longitude) in [(90.5, 0.0), (f64::NAN, 0.0), (0.0, f64::INFINITY)] {
            let error = mln_style::geo::LatLng::try_from(LatLng { latitude, longitude }).unwrap_err();
            assert!(error.message.contains("within [-90, 90]"), "{error}");
        }
    }
}
