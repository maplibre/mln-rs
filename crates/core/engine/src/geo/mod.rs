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

/// How many times as many meters on the ground a step along each axis of
/// `tile` spans as the hillshade's prepared slopes take it to, which divides
/// the slopes along that axis: `[x, y]` at the tile's top left corner and its
/// top right one, then at its bottom left and bottom right, for the shader to
/// blend between across the tile.
///
/// The slopes are prepared as though each world unit spans
/// [`WorldMapping::world_extent_meters`] along both axes. That holds on a
/// planar projection's ground, and on Mercator's apart from the latitude that
/// [`lat_range`] corrects, where this is 1. In a spherical projection the
/// ground's scale changes across the map: in an equirectangular one a step
/// east spans fewer meters the farther it is from the equator, and in a polar
/// one a step's meters change with its distance from the pole, along both
/// axes.
/// Blending each axis's scale between the corners follows both, and is exact
/// for a conformal projection, whose scale is the same along both axes,
/// and for a cylindrical one, whose axes are east and north. A corner whose
/// ground the projection has no frame for, such as a pole on a cylindrical
/// projection, takes the tile's center's, and a tile with none takes 1.
#[must_use]
pub fn hillshade_ground_scale(tile: &mln_style::tile_id::CanonicalTileID, world: &WorldMapping) -> [[f32; 4]; 2] {
    if world.is_mercator() {
        return [[1.0; 4]; 2];
    }
    let extent = world.world_extent_meters();
    // A frame maps a meter east and north to world units; its inverse maps a
    // world unit along x and y to meters on the ground.
    corner_values(tile, world, [1.0; 2], |GroundFrame { east: [ex, ey], north: [nx, ny] }, _| {
        let det = (ex * ny - nx * ey).abs();
        let scale = [ey.hypot(ny) / det / extent, ex.hypot(nx) / det / extent];
        scale.iter().all(|s| s.is_finite() && *s > 0.0).then_some(scale)
    })
}

/// The direction that north points to in the world square, y down, at each
/// corner of `tile`, a unit vector `[x, y]`: at its top left corner and its
/// top right one, then at its bottom left and bottom right, for the shader to
/// blend between across the tile and turn a map-anchored light's slopes by.
///
/// On Mercator north is up the square, `[0, -1]`, everywhere. In a
/// registered projection it is the direction latitude grows in, which in a
/// polar projection points toward the pole and turns across the map. A corner
/// on a pole, where north has no direction, or whose ground the projection
/// has no frame for, takes the tile's center's, and a tile with none takes up
/// the square.
#[must_use]
pub fn hillshade_north(tile: &mln_style::tile_id::CanonicalTileID, world: &WorldMapping) -> [[f32; 4]; 2] {
    const UP: [f64; 2] = [0.0, -1.0];
    if world.is_mercator() {
        return [[UP[0] as f32, UP[1] as f32, UP[0] as f32, UP[1] as f32]; 2];
    }
    // The places of the poles, which a polar projection's frames stand in for
    // with the square's axes. A corner closer to one than a millionth of the
    // tile is on it.
    let mut poles = [[f64::NAN; 2]; 2];
    world.world_from_lat_lngs(&[CrsLatLng::new(90.0, 0.0), CrsLatLng::new(-90.0, 0.0)], &mut poles);
    let near = 1e-6 / 2f64.powi(i32::from(tile.z));
    let on_a_pole = |[x, y]: [f64; 2]| poles.iter().any(|pole| (pole[0] - x).hypot(pole[1] - y) < near);
    corner_values(tile, world, UP, |GroundFrame { north: [x, y], .. }, place| {
        let length = x.hypot(y);
        (length.is_finite() && length > 0.0 && !on_a_pole(place)).then(|| [x / length, y / length])
    })
}

/// `value` of the [`GroundFrame`] at each corner of `tile` and of the corner's
/// place in the world square, packed as [`hillshade_ground_scale`] packs its
/// values: where a corner has no frame or `value` none of it, the tile's
/// center's, and where that has none, `fallback`.
fn corner_values(
    tile: &mln_style::tile_id::CanonicalTileID,
    world: &WorldMapping,
    fallback: [f64; 2],
    value: impl Fn(GroundFrame, [f64; 2]) -> Option<[f64; 2]>,
) -> [[f32; 4]; 2] {
    let tiles = 2f64.powi(i32::from(tile.z));
    let place = |[x, y]: [f64; 2]| [(f64::from(tile.x) + x) / tiles, (f64::from(tile.y) + y) / tiles];
    let places = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0], [0.5, 0.5]].map(place);
    let mut frames = [None; 5];
    world.ground_frames(&places, &mut frames);
    let value_at = |i: usize| {
        let frame = frames[i]?;
        value(frame, places[i])
    };
    let center = value_at(4).unwrap_or(fallback);
    let [top_left, top_right, bottom_left, bottom_right] =
        [0, 1, 2, 3].map(|i| value_at(i).unwrap_or(center).map(|v| v as f32));
    [
        [top_left[0], top_left[1], top_right[0], top_right[1]],
        [bottom_left[0], bottom_left[1], bottom_right[0], bottom_right[1]],
    ]
}
