//! The map's geometry: the camera's screen coordinates, edge insets and
//! orientation; spherical Mercator ([`projection`]); the camera's frustum
//! and the bounding volumes it culls (`bounding_volumes`); intersection
//! tests, point math, and the Earth's size ([`constants`]). How lng/lat maps
//! to the world square is [`mln_style::crs::WorldMapping`].

pub(crate) mod bounding_volumes;
pub mod constants;
pub mod intersection_tests;
pub mod math;
pub mod projection;

#[cfg(test)]
#[path = "world_test.rs"]
mod world_test;

use mln_style::crs::{CrsLatLng, GroundFrame, WorldMapping};
use mln_style::geo::LatLng;
use mln_style::geometry::Point;
use mln_style::size::Size;

pub type ScreenCoordinate = Point<f64>;

/// The screen direction that north points to when the bearing is 0. In a
/// registered projection, the direction that its y axis points to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NorthOrientation {
    #[default]
    Upwards,
    Rightwards,
    Downwards,
    Leftwards,
}

/// The distance on each side between a rectangle and a rectangle within.
///
/// Any values are allowed; the users of insets say which they accept.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EdgeInsets {
    /// Number of pixels inset from the top edge.
    pub top: f64,
    /// Number of pixels inset from the left edge.
    pub left: f64,
    /// Number of pixels inset from the bottom edge.
    pub bottom: f64,
    /// Number of pixels inset from the right edge.
    pub right: f64,
}

impl EdgeInsets {
    #[must_use]
    pub const fn new(top: f64, left: f64, bottom: f64, right: f64) -> Self {
        EdgeInsets { top, left, bottom, right }
    }

    #[must_use]
    pub fn top(&self) -> f64 {
        self.top
    }
    #[must_use]
    pub fn left(&self) -> f64 {
        self.left
    }
    #[must_use]
    pub fn bottom(&self) -> f64 {
        self.bottom
    }
    #[must_use]
    pub fn right(&self) -> f64 {
        self.right
    }

    /// The center of the area these insets leave in a viewport of `size`, in
    /// pixels from its top left.
    #[must_use]
    pub(crate) fn center_in(&self, size: Size) -> ScreenCoordinate {
        Point::new(
            (f64::from(size.width) - self.left() - self.right()) / 2.0 + self.left(),
            (f64::from(size.height) - self.top() - self.bottom()) / 2.0 + self.top(),
        )
    }
}

impl std::ops::AddAssign for EdgeInsets {
    fn add_assign(&mut self, o: EdgeInsets) {
        self.top += o.top;
        self.left += o.left;
        self.bottom += o.bottom;
        self.right += o.right;
    }
}

impl std::ops::Add for EdgeInsets {
    type Output = EdgeInsets;
    fn add(mut self, o: EdgeInsets) -> EdgeInsets {
        self += o;
        self
    }
}

/// The latitudes of the north and the south edges of `id`, in degrees, by
/// which the hillshade shader undoes Mercator's stretch of slopes: `[0, 0]`,
/// no correction, in a registered projection's `world`, which draws in its own
/// units.
#[must_use]
pub fn lat_range(id: &crate::tile::UnwrappedTileID, world: &WorldMapping) -> [f32; 2] {
    if !world.is_mercator() {
        return [0.0, 0.0];
    }
    let canonical = id.canonical;
    let north = LatLng::from_unwrapped_tile(canonical.z, canonical.x, canonical.y, id.wrap);
    // The south edge is the north edge of the row below, which for the
    // bottom row is past the last tile, at the world's south edge.
    let south = LatLng::from_unwrapped_tile(canonical.z, canonical.x, canonical.y + 1, id.wrap);
    [north.latitude() as f32, south.latitude() as f32]
}

/// The square's axes at every corner of a tile, as
/// [`hillshade_ground_frames`] gives them on Mercator.
pub const HILLSHADE_SQUARE_AXES: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, -1.0]; 4];

/// The ground's frame at each corner of `tile`, in the units a hillshade's
/// slopes are prepared in: `[east x, east y, north x, north y]`, the world
/// units, y down, that a step east and a step north of
/// [`WorldMapping::world_extent_meters`] span there, at the tile's top left,
/// top right, bottom left and bottom right corners. A prepared slope's dot
/// product with the east vector is the slope east on the ground, and with the
/// north vector the slope north, which the shader blends across the tile.
///
/// The slopes are prepared as though each world unit spans
/// [`WorldMapping::world_extent_meters`] along both axes, so that on a planar
/// projection's ground the frame is the square's axes, and on Mercator's too,
/// apart from the latitude that [`lat_range`] corrects. In a spherical
/// projection the frame stretches and turns across the map: in an
/// equirectangular one a step east spans more of the square the farther it is
/// from the equator, and in a polar one north points at the pole. A corner on
/// a pole, where north has no direction, or whose ground the projection has no
/// frame for, takes the tile's center's, and a tile with none the square's
/// axes.
#[must_use]
pub fn hillshade_ground_frames(tile: &mln_style::tile_id::CanonicalTileID, world: &WorldMapping) -> [[f32; 4]; 4] {
    if world.is_mercator() {
        return HILLSHADE_SQUARE_AXES;
    }
    let tiles = 2f64.powi(i32::from(tile.z));
    let place = |[x, y]: [f64; 2]| [(f64::from(tile.x) + x) / tiles, (f64::from(tile.y) + y) / tiles];
    let places = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0], [0.5, 0.5]].map(place);
    let mut frames = [None; 5];
    world.ground_frames(&places, &mut frames);
    // The places of the poles, where a polar projection's frame stands in
    // with the square's axes. A corner closer to one than a millionth of the
    // tile is on it.
    let mut poles = [[f64::NAN; 2]; 2];
    world.world_from_lat_lngs(&[CrsLatLng::new(90.0, 0.0), CrsLatLng::new(-90.0, 0.0)], &mut poles);
    let near = 1e-6 / tiles;
    let extent = world.world_extent_meters();
    let frame_at = |i: usize| {
        let GroundFrame { east: [ex, ey], north: [nx, ny] } = frames[i]?;
        let [x, y] = places[i];
        if poles.iter().any(|pole| (pole[0] - x).hypot(pole[1] - y) < near) {
            return None;
        }
        let frame = [ex, ey, nx, ny].map(|v| (v * extent) as f32);
        (frame.iter().all(|v| v.is_finite()) && ex * ny != nx * ey).then_some(frame)
    };
    let center = frame_at(4).unwrap_or(HILLSHADE_SQUARE_AXES[0]);
    [0, 1, 2, 3].map(|i| frame_at(i).unwrap_or(center))
}

/// `frames`, [`hillshade_ground_frames`], for a light anchored to the
/// viewport, whose azimuths count from up the tile and turn with the bearing:
/// at each corner, the square's axes, each as long as the step along it spans
/// of the prepared slopes' meters, so that the slopes run along the square's
/// axes, measured on the ground.
#[must_use]
pub fn hillshade_viewport_frames(frames: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    frames.map(|[ex, ey, nx, ny]| {
        let area = (ex * ny - nx * ey).abs();
        [area / ey.hypot(ny), 0.0, 0.0, -area / ex.hypot(nx)]
    })
}
