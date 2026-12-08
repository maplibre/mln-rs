//! Maps, the types that describe their camera and view, and offline regions.

use std::sync::Arc;

use mln_engine::map::TerrainOptions;
use mln_runtime::{EventMask, MapId};
use mln_style::error::{Error, ErrorKind};

use crate::api::registry::KeepAlive;
use crate::api::runtime::{Runtime, RuntimeEvents};
use crate::vocab::{Completion, Json, Started};
use crate::{ffi, map};

mod offline;

pub use offline::*;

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
#[ffi::record]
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
/// Clip z follows [`clip_depth_range`](Self::clip_depth_range), the convention
/// of the device's graphics API. With the API's default depth range of 0 to 1,
/// a fragment that you draw through `matrix` gets the depth that the map's 3D
/// layers, such as fill extrusions, wrote at the same place: 0 at
/// [`near_distance`](Self::near_distance) from the camera, up to
/// [`far_depth`](Self::far_depth) at [`far_distance`](Self::far_distance).
/// Depth-tested against the frame's depth, your fragments hide behind the map's
/// 3D layers where those stand in front of them.
///
/// The frame's depth starts at 1. The map's 3D layers write the depth of each
/// of their fragments. A 2D layer below every 3D layer of the style that draws
/// opaque fragments, such as an opaque fill, writes one depth over all of them,
/// wherever they are: the higher the layer, the lower its depth, and every one
/// between [`far_depth`](Self::far_depth) and 1. Backgrounds, translucent
/// fragments, and the 2D layers above a 3D layer, such as labels, write no
/// depth. So what you draw through `matrix`, even on the ground, lies in front
/// of every 2D layer.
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
    /// through `matrix` is 0, along the camera's view. Like
    /// [`far_distance`](Self::far_distance), it is in pixels of the map at the
    /// camera's zoom, where the world is 512 × 2^zoom pixels wide.
    pub near_distance: f64,
    /// The distance to the plane where the depth is
    /// [`far_depth`](Self::far_depth).
    pub far_distance: f64,
    /// The depth at [`far_distance`](Self::far_distance), below 1.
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

/// Options for [`Runtime::create_map`].
#[ffi::options]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapOptions {
    /// The map's first size, and its scale factor. The map's render sessions
    /// render at its scale factor.
    pub initial_extent: LogicalExtent,
    pub map_mode: MapMode,
    /// The events that the map reports. Without it, the map reports them all.
    #[ffi(bit = 0)]
    pub event_mask: Option<RuntimeEvents>,
    /// Whether the map keeps tiles in memory after they leave the view, so
    /// they show again without loading. Without it, the map keeps them.
    #[ffi(bit = 1)]
    pub tile_cache_enabled: Option<bool>,
    /// Fonts for the text that a style's own fonts don't draw. A JSON array of
    /// font files, each an object with a `url` and an optional
    /// `unicode-range`, as in a font face of a style's `font-faces`. They
    /// shape, in order, the text that glyph PBFs can't shape, such as Myanmar
    /// or Devanagari, or all the text of a style without glyph PBFs, and draw
    /// the glyphs that come from local fonts: those a style's PBFs lack, and
    /// CJK with [local ideographs](MapOptions::local_ideographs_enabled). Without
    /// them, the system's fonts alone.
    pub fallback_font_faces: Option<Json>,
    /// Whether the map draws from the system's fonts what the style's fonts
    /// and the [fallback font faces](MapOptions::fallback_font_faces) don't: fonts
    /// that the platform's font matcher picks for the font stack's names, or
    /// for the character and the user's preferred languages. It shapes with
    /// them the text that glyph PBFs can't shape, and all the text of a style
    /// without glyph PBFs. Without it, the map does. The first map that uses
    /// them waits for the matcher to load. In the browser, the browser draws
    /// those glyphs in the font stack's families, then its sans-serif font,
    /// one at a time.
    #[ffi(bit = 2)]
    pub system_fonts_enabled: Option<bool>,
    /// Whether CJK ideographs, kana and hangul come from local fonts (the
    /// [fallback font faces](MapOptions::fallback_font_faces), then the system's)
    /// before glyph PBFs, rather than from a glyph PBF downloaded for every
    /// few characters. Without it, they do.
    #[ffi(bit = 3)]
    pub local_ideographs_enabled: Option<bool>,
    /// The terrain's skirts. Without it, [`TerrainSkirtLength::Auto`].
    #[ffi(bit = 4)]
    pub terrain_skirt_length: Option<TerrainSkirtLength>,
    /// The most GPU memory, in bytes, for the layers drawn over the terrain.
    /// Past it, the terrain farthest from the center of the view looks
    /// blurrier. Without it, there's no limit.
    #[ffi(bit = 5)]
    pub terrain_drape_memory_limit: Option<u64>,
    /// The language of the map's text, a BCP 47 tag such as `sr` or
    /// `zh-Hant`. Fonts that draw some letters in forms of their own for a
    /// language, such as Serbian Cyrillic's or Traditional Chinese's, draw the
    /// text in that language's forms. It applies to the text that the map
    /// shapes with font files: a style's `font-faces`, the
    /// [fallback font faces](MapOptions::fallback_font_faces) and the system's
    /// fonts. Without it, each font's default forms.
    pub text_language: Option<String>,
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

/// The runtime's options for a map, checked: a positive initial extent,
/// fallback font faces that are a list of font files, and a text language
/// that is a BCP 47 tag.
impl TryFrom<MapOptions> for mln_runtime::MapOptions {
    type Error = Error;

    fn try_from(options: MapOptions) -> Result<Self, Error> {
        let MapOptions {
            initial_extent,
            map_mode,
            event_mask,
            tile_cache_enabled,
            fallback_font_faces,
            system_fonts_enabled,
            local_ideographs_enabled,
            terrain_skirt_length,
            terrain_drape_memory_limit,
            text_language,
        } = options;
        let extent = mln_runtime::LogicalExtent::try_from(initial_extent)
            .map_err(|error| Error::invalid_argument(format!("the initial extent is invalid: {}", error.message)))?;
        let fallback_font_faces = match fallback_font_faces {
            Some(Json(faces)) if !faces.is_empty() => {
                // Checked here, so that the call fails rather than the map's
                // creation.
                map::check_fallback_font_faces(&faces, "fallback font faces")?;
                Some(faces)
            }
            _ => None,
        };
        let text_language = text_language.filter(|language| !language.is_empty());
        if let Some(language) = &text_language
            && !map::is_language_tag(language)
        {
            return Err(Error::invalid_argument(format!("the text language {language:?} isn't a BCP 47 language tag")));
        }
        let terrain = TerrainOptions {
            skirt_length: terrain_skirt_length.unwrap_or_default(),
            drape_memory_limit: terrain_drape_memory_limit,
        };
        Ok(Self {
            map: mln_engine::map::MapOptions {
                map_mode,
                size: extent.size,
                pixel_ratio: extent.scale_factor as f32,
                terrain,
                ..Default::default()
            },
            event_mask: event_mask.map_or(EventMask::ALL, EventMask::from),
            fallback_font_faces,
            system_fonts: system_fonts_enabled.unwrap_or(true),
            local_ideographs: local_ideographs_enabled.unwrap_or(true),
            text_language,
            tile_cache_enabled: tile_cache_enabled.unwrap_or(true),
        })
    }
}

/// A map: a style, a camera, and the state that its render session draws.
#[ffi::object]
#[derive(Clone)]
pub struct Map(Arc<MapInner>);

/// What a map and its clones share.
pub struct MapInner {
    map: mln_runtime::Map,
    /// The scale factor that the map was created with, which its views
    /// report exactly rather than at the runtime's single precision.
    initial_scale_factor: f64,
    /// Keeps the state of the plugins of the runtime's registry while the
    /// map lives.
    _keep_alive: KeepAlive,
}

impl MapInner {
    /// The ID that the runtime's events name the map by.
    pub(crate) fn id(&self) -> MapId {
        self.map.id()
    }
}

#[ffi::export]
impl Runtime {
    /// Creates a map on the runtime.
    ///
    /// Calls on the map before it's ready wait for it, and those that
    /// complete fail as invalid state when its creation fails.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the
    ///   [initial extent](MapOptions::initial_extent) has no area or a scale
    ///   factor that isn't finite and positive, or the
    ///   [fallback font faces](MapOptions::fallback_font_faces) aren't a list
    ///   of font files.
    #[ffi(execution = operation)]
    pub fn create_map(&self, options: MapOptions) -> Result<Started<Map>, Error> {
        let initial_scale_factor = options.initial_extent.scale_factor;
        let options = mln_runtime::MapOptions::try_from(options)?;
        let keep_alive = Arc::clone(self.registry().keep_alive());
        let (map, created) = self.add_map(|runtime| {
            let (map, created) = runtime.create_map(options)?;
            let inner = MapInner { map, initial_scale_factor, _keep_alive: keep_alive };
            Ok((Arc::new(inner), created.map(drop)))
        })?;
        Ok(Started { object: map, ready: created })
    }
}

#[ffi::export]
impl Map {
    /// Releases a map.
    ///
    /// Detach the map's render session first.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] while a render session that wasn't
    ///   released is attached to the map, or when the map was released.
    pub fn release(&self) -> Result<Completion<()>, Error> {
        self.0.map.release()
    }

    /// Releases a map in any state, and finishes in the background.
    ///
    /// Use it from destructors and finalizers, and [`release`](Self::release)
    /// elsewhere. A map that was released or disposed already is left as it
    /// is.
    pub fn dispose(&self) -> Result<(), Error> {
        match self.0.map.dispose() {
            // The runtime finishes in the background.
            Ok(_disposed) => Ok(()),
            // The only error is that the map was released or disposed
            // already, which leaves nothing to do.
            Err(error) if error.kind == ErrorKind::InvalidState => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl Map {
    pub(crate) fn from_inner(inner: Arc<MapInner>) -> Self {
        Self(inner)
    }

    /// The wrapped map of mln-rs's Rust API, for adapter code outside the
    /// binding surface.
    #[must_use]
    pub fn inner(&self) -> &mln_runtime::Map {
        &self.0.map
    }

    /// The scale factor that the map was created with: its views report it
    /// rather than the single-precision one that the runtime keeps, until a
    /// resize changes it.
    #[must_use]
    pub fn initial_scale_factor(&self) -> f64 {
        self.0.initial_scale_factor
    }
}

impl std::fmt::Debug for Map {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Map").field(&self.0.map.id()).finish()
    }
}

/// How the map picks the level of detail of its tiles.
#[ffi::remote(mln_engine::tile_store::TileLodMode)]
#[repr(u32)]
pub enum TileLodMode {
    /// Uses the most detail at the center of the screen.
    Default = 0,
    /// Uses the most detail closest to the camera.
    Distance = 1,
}

/// All the settings for how a map picks the tiles to load, as
/// [`MapTileOptions`](crate::api::camera::MapTileOptions) sets them.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapTileSettings {
    /// How many zoom levels lower the map also loads tiles for.
    pub prefetch_zoom_delta: u32,
    /// The radius around the view point, in tiles, that keeps full detail.
    pub lod_min_radius: f64,
    /// Scales the distance to the view point.
    pub lod_scale: f64,
    /// The pitch, in degrees, above which the map lowers the detail.
    pub lod_pitch_threshold: f64,
    /// Zoom levels to add for picking the detail.
    pub lod_zoom_shift: f64,
    pub lod_mode: TileLodMode,
}

/// All the limits on a map's camera, as
/// [`BoundOptions`](crate::api::camera::BoundOptions) sets them.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraBounds {
    /// The area that the camera's center stays within, which covers the
    /// whole world when the camera is [unbounded](CameraBounds::unbounded).
    pub bounds: LatLngBounds,
    /// Whether no area limits the camera's center.
    pub unbounded: bool,
    pub min_zoom: f64,
    pub max_zoom: f64,
    /// The lowest pitch, in degrees.
    pub min_pitch: f64,
    /// The highest pitch, in degrees.
    pub max_pitch: f64,
}

/// A map camera's whole position and orientation in three dimensions, as
/// [`FreeCameraOptions`](crate::api::camera::FreeCameraOptions) sets them.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FreeCamera {
    pub position: Vec3,
    pub orientation: Quaternion,
}

/// A map's state, as [`Map::get_snapshot`] reads it.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapSnapshot {
    /// Grows with each change to the map's state.
    pub generation: u64,
    /// Whether the style and every resource that the view needs have loaded.
    pub fully_loaded: bool,
    /// Whether a gesture recognizer's gesture, or the glide and snap after
    /// it, moves the camera.
    pub gesture_in_progress: bool,
    /// Whether a camera change is still animating.
    pub transition_in_progress: bool,
    /// The events that the map reports.
    pub event_mask: RuntimeEvents,
    /// Counts the render updates that the map has made for its render
    /// session.
    pub latest_render_update_generation: u64,
    pub tile: MapTileSettings,
    pub bounds: CameraBounds,
    pub free_camera: FreeCamera,
    pub view: MapView,
    /// Whether the map draws as a globe, alone or blending into Mercator.
    pub globe_rendering: bool,
}

/// The ID of a feature in a source, as the source's data gives it.
///
/// The map compares feature IDs as text. A number names the same feature as
/// the string of its shortest decimal form, so 7, 7.0, and "7" name one
/// feature.
#[ffi::union(c_kind = "feature_id_type")]
#[derive(Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum FeatureId {
    String(String) = 1,
    UnsignedInteger(u64) = 2,
    SignedInteger(i64) = 3,
    /// A finite number.
    Number(f64) = 4,
}

/// The features whose state to set, read, or remove.
#[ffi::record(sized)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeatureStateSelector {
    pub source_id: String,
    /// The source layer, for a vector source. Other sources have none.
    pub source_layer_id: Option<String>,
    /// The feature's ID. Setting or reading state needs it. Without it,
    /// [`Map::remove_feature_state`] removes the state of every feature in
    /// the source layer.
    #[ffi(bit = 0)]
    pub feature_id: Option<FeatureId>,
    /// The one key that [`Map::remove_feature_state`] removes, which needs a
    /// [feature ID](FeatureStateSelector::feature_id). Without it, it removes
    /// every key.
    pub state_key: Option<String>,
}

#[ffi::export]
impl Map {
    /// Copies the map's state.
    ///
    /// The copy doesn't wait for pending commands. To read the camera after
    /// they apply, use [`get_camera`](Self::get_camera).
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] until the map is ready, or when it was
    ///   released.
    pub fn get_snapshot(&self) -> Result<MapSnapshot, Error> {
        map::snapshot(self)
    }

    /// Sets the map's size and scale factor.
    ///
    /// The map keeps its loaded tiles. A map with a render session takes its
    /// size and scale factor from the session, so resize the session instead.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the extent has no area, or a
    ///   scale factor that isn't finite and positive.
    /// - [`ErrorKind::InvalidState`] when the map has a render session, or was
    ///   released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidState`] when a render session attached to the
    ///   map before the resize applied.
    #[ffi(execution = command)]
    pub fn resize(&self, extent: LogicalExtent) -> Result<Completion<MapUpdate>, Error> {
        let extent = mln_runtime::LogicalExtent::try_from(extent)?;
        Ok(self.inner().resize(extent)?.map(MapUpdate::from))
    }

    /// Renders a new frame of a continuous map, even when nothing changed.
    #[ffi(execution = command)]
    pub fn request_repaint(&self) -> Result<Completion<MapUpdate>, Error> {
        Ok(self.inner().request_repaint()?.map(MapUpdate::from))
    }

    /// Holds back the map's changes from rendering until
    /// [`end_command_group`](Self::end_command_group), so they show in the
    /// same frame.
    ///
    /// Groups nest, and the changes render when the outermost group ends.
    #[ffi(execution = command)]
    pub fn begin_command_group(&self) -> Result<Completion<MapUpdate>, Error> {
        Ok(self.inner().begin_command_group()?.map(MapUpdate::from))
    }

    /// Ends the group that [`begin_command_group`](Self::begin_command_group)
    /// began.
    #[ffi(execution = command)]
    pub fn end_command_group(&self) -> Result<Completion<MapUpdate>, Error> {
        Ok(self.inner().end_command_group()?.map(MapUpdate::from))
    }

    /// Merges `state` into the state of a feature.
    ///
    /// The state is a JSON object. Its keys replace the same keys in the
    /// feature's state, and the other keys stay.
    ///
    /// The map keeps the state until it is removed, its source leaves the
    /// style, or a style loads. Removing a source from the style removes the
    /// state of its features, and a style that loads removes the state of
    /// every source, so a later source with the same ID starts with no state.
    /// To set state for a new style's sources, wait until
    /// [`set_style_url`](Self::set_style_url) or
    /// [`set_style_json`](Self::set_style_json) completes. The style load
    /// removes state set before then.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the selector has no source ID or
    ///   feature ID, or the state isn't a JSON object.
    #[ffi(execution = command)]
    pub fn set_feature_state(
        &self,
        selector: FeatureStateSelector,
        state: Json,
    ) -> Result<Completion<MapUpdate>, Error> {
        let selector = selector.try_into()?;
        let Json(state) = state;
        let state = map::feature_state(&state)?;
        Ok(self.inner().set_feature_state(&selector, state)?.map(MapUpdate::from))
    }

    /// Reads the state of a feature, as a JSON object.
    ///
    /// The object is empty when the feature has no state, including after its
    /// source leaves the style or a style loads, as
    /// [`set_feature_state`](Self::set_feature_state) describes.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the selector has no source ID or
    ///   feature ID.
    #[ffi(execution = query)]
    pub fn get_feature_state(&self, selector: FeatureStateSelector) -> Result<Completion<Json>, Error> {
        let selector = selector.try_into()?;
        Ok(self.inner().feature_state(&selector)?.map(map::feature_state_json))
    }

    /// Removes the feature state that a selector selects.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the selector has no source ID,
    ///   or a [state key](FeatureStateSelector::state_key) without a feature
    ///   ID.
    #[ffi(execution = command)]
    pub fn remove_feature_state(&self, selector: FeatureStateSelector) -> Result<Completion<MapUpdate>, Error> {
        let selector = selector.try_into()?;
        Ok(self.inner().remove_feature_state(&selector)?.map(MapUpdate::from))
    }

    /// Renders a still image of a static or tile map.
    ///
    /// The map's render session draws the image once every resource that the
    /// image needs has loaded. While the image waits, the session holds a
    /// frame demand of its own for it, whose frame result names the still
    /// image:
    ///
    /// - It waits for the map to load what the image needs, and while every
    ///   texture of a borrowed ring holds a frame.
    /// - It finishes with the image's frame, and the image completes once
    ///   that frame's result is queued. Frames of your own demands complete
    ///   no image.
    /// - Your demands never replace it, nor it them.
    /// - A barrier ends it with no update, and a detach or a release of the
    ///   session's target ends it as the target not being ready. The image
    ///   gets a new demand once the barrier runs, the session has a target
    ///   again, or the next session attaches.
    /// - An image that fails ends its demand with no update.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map is
    ///   [continuous](MapMode::Continuous), or was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidState`] while another still image is on its way
    ///   or a command group is open.
    /// - [`ErrorKind::Cancelled`] when the map is released before the image
    ///   is done.
    /// - [`ErrorKind::Failed`] when the style or a resource that the image
    ///   needs fails to load, or rendering the image fails on the GPU.
    #[ffi(execution = operation)]
    pub fn request_still_image(&self) -> Result<Completion<()>, Error> {
        self.inner().request_still_image()
    }

    /// Loads the map's style from `url`.
    ///
    /// The command completes once the style document has loaded and parsed.
    /// The style's sources, sprites, and glyphs then load in the background.
    ///
    /// The map's style is loaded from the time a style document parses until
    /// the next style load. While the style isn't loaded, the commands that
    /// change it fail as invalid state. To change a new map's style without a
    /// style document, first load an empty style, such as
    /// `{"version":8,"sources":{},"layers":[]}`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the URL is empty.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::Failed`] when the style document fails to load or isn't
    ///   a valid style.
    /// - [`ErrorKind::Cancelled`] when the map is released, or another style
    ///   load begins, before the style document parses.
    #[ffi(execution = command)]
    pub fn set_style_url(&self, url: &str) -> Result<Completion<MapUpdate>, Error> {
        Ok(self.inner().set_style_url(url)?.map(MapUpdate::from))
    }

    /// Loads the map's style from `json`.
    ///
    /// The command completes once the style has parsed, and the map's style
    /// is then loaded, as [`set_style_url`](Self::set_style_url) describes.
    /// The style's sources, sprites, and glyphs load in the background.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the JSON isn't a valid style.
    ///   The map keeps its current style.
    #[ffi(execution = command)]
    pub fn set_style_json(&self, json: Json) -> Result<Completion<MapUpdate>, Error> {
        Ok(self.inner().set_style_json(json.0)?.map(MapUpdate::from))
    }

    /// Reads the JSON of the style that the map loaded.
    ///
    /// The JSON doesn't include the changes made to the style since it
    /// loaded.
    #[ffi(execution = query)]
    pub fn get_loaded_style_json(&self) -> Result<Completion<Json>, Error> {
        Ok(self.inner().loaded_style_json()?.map(Json))
    }

    /// Reads the URL of the map's style, which is empty when the style came
    /// from [`set_style_json`](Self::set_style_json).
    #[ffi(execution = query)]
    pub fn get_style_url(&self) -> Result<Completion<String>, Error> {
        Ok(self.inner().style_url()?.map(Option::unwrap_or_default))
    }

    /// Selects the events that the map reports.
    #[ffi(execution = command)]
    pub fn set_events(&self, events: RuntimeEvents) -> Result<Completion<MapUpdate>, Error> {
        Ok(self.inner().set_event_mask(events.into())?.map(MapUpdate::from))
    }
}

#[cfg(test)]
mod tests {
    use mln_engine::map::TerrainSkirtLength as EngineSkirtLength;

    use super::*;
    use crate::api::runtime::{RuntimeEventType, RuntimeOptions};

    fn options() -> MapOptions {
        MapOptions { initial_extent: LogicalExtent { width: 64, height: 32, scale_factor: 2.0 }, ..Default::default() }
    }

    fn checked(options: MapOptions) -> Result<mln_runtime::MapOptions, Error> {
        mln_runtime::MapOptions::try_from(options)
    }

    #[test]
    fn map_options_without_their_settings_take_the_defaults() {
        let checked = checked(options()).unwrap();
        assert_eq!(checked.map.size, mln_style::size::Size::new(64, 32));
        assert_eq!(checked.map.terrain, TerrainOptions::default());
        assert_eq!(checked.event_mask, EventMask::ALL);
        assert_eq!(checked.fallback_font_faces, None);
        assert!(checked.system_fonts && checked.local_ideographs && checked.tile_cache_enabled);
    }

    #[test]
    fn map_options_carry_their_settings() {
        let set = MapOptions {
            event_mask: Some(RuntimeEvents::of(RuntimeEventType::MapIdle)),
            tile_cache_enabled: Some(false),
            system_fonts_enabled: Some(false),
            local_ideographs_enabled: Some(false),
            terrain_skirt_length: Some(TerrainSkirtLength::None),
            terrain_drape_memory_limit: Some(1 << 20),
            ..options()
        };
        let checked = checked(set).unwrap();
        let terrain = TerrainOptions { skirt_length: EngineSkirtLength::None, drape_memory_limit: Some(1 << 20) };
        assert_eq!(checked.map.terrain, terrain);
        assert_eq!(checked.event_mask, EventMask::NONE.with(mln_runtime::EventType::MapIdle));
        assert!(!checked.system_fonts && !checked.local_ideographs && !checked.tile_cache_enabled);
    }

    /// The text language is a BCP 47 tag, or none when it's empty.
    #[test]
    fn the_text_language_is_a_language_tag() {
        let read = |language: &str| {
            checked(MapOptions { text_language: Some(language.to_owned()), ..options() })
                .map(|options| options.text_language)
        };
        for (language, expected) in [("", None), ("sr", Some("sr")), ("zh-Hant-TW", Some("zh-Hant-TW"))] {
            assert_eq!(read(language).unwrap(), expected.map(str::to_owned), "{language:?}");
        }
        for language in ["en_US.UTF-8", "sr-", "-sr", "sr Latn", "toolongsubtag"] {
            assert_eq!(read(language).unwrap_err().kind, ErrorKind::InvalidArgument, "{language:?}");
        }
    }

    #[test]
    fn map_options_reject_an_empty_extent_and_fallback_faces_that_arent_font_files() {
        let cases = [
            (
                "no width",
                MapOptions { initial_extent: LogicalExtent { width: 0, ..options().initial_extent }, ..options() },
            ),
            (
                "no scale",
                MapOptions {
                    initial_extent: LogicalExtent { scale_factor: 0.0, ..options().initial_extent },
                    ..options()
                },
            ),
            (
                "an infinite scale",
                MapOptions {
                    initial_extent: LogicalExtent { scale_factor: f64::INFINITY, ..options().initial_extent },
                    ..options()
                },
            ),
            ("faces that aren't JSON", MapOptions { fallback_font_faces: Some(Json("[".into())), ..options() }),
        ];
        for (name, options) in cases {
            let error = checked(options).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidArgument, "{name}: {error}");
        }
    }

    #[test]
    fn a_runtime_finds_its_maps_by_their_ids_while_they_live() {
        let runtime = Runtime::create(RuntimeOptions::default()).unwrap();
        let created = runtime.create_map(options()).unwrap();
        created.ready.wait().unwrap();
        let map = created.object;
        let id = map.inner().id();
        assert_eq!(runtime.maps().get(id), Some(map.clone()));
        map.release().unwrap().wait().unwrap();
        drop(map);
        assert_eq!(runtime.maps().get(id), None);
        runtime.release().unwrap().wait().unwrap();
    }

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
