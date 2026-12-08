//! How geographic coordinates map to and from the world square of a
//! registered projection.

use std::sync::Arc;

#[cfg(not(target_family = "wasm"))]
use smallvec::{SmallVec, smallvec};

use super::{Crs, CrsLatLng, CrsPoint, TileMatrixSet};
use crate::geo::LatLngBounds;
use crate::geometry::Point;

/// How far `forward` may take an inverse from the position it came from, as
/// a fraction of the zoom 0 extent, for the inverse to count as that
/// position's answer: loose enough for a converter that is only nearly
/// invertible, tight enough to refuse an answer from the other side of the
/// world.
const ROUND_TRIP_TOLERANCE: f64 = 1e-3;

/// How many times the line to the center of the valid world box is halved in
/// the search for the last position with an answer: enough to place it within
/// a billionth of the line.
const EDGE_SEARCH_STEPS: usize = 30;

/// How many parts a lng/lat box is cut into along each axis when it is
/// sampled.
const BOX_SAMPLE_STEPS: usize = 16;

/// How many samples a side of a lng/lat box has, its corners included.
const BOX_SAMPLE_SIDE: usize = BOX_SAMPLE_STEPS + 1;

/// Positions for one call of a converter, inline for a single one on native so
/// converting one position allocates nothing; plain `Vec` on wasm32 for size.
#[cfg(not(target_family = "wasm"))]
type CrsPoints = SmallVec<[CrsPoint; 1]>;
#[cfg(not(target_family = "wasm"))]
type Coords = SmallVec<[CrsLatLng; 1]>;
#[cfg(not(target_family = "wasm"))]
type Copies = SmallVec<[f64; 1]>;

#[cfg(target_family = "wasm")]
type CrsPoints = Vec<CrsPoint>;
#[cfg(target_family = "wasm")]
type Coords = Vec<CrsLatLng>;
#[cfg(target_family = "wasm")]
type Copies = Vec<f64>;

fn crs_points_filled(len: usize) -> CrsPoints {
    #[cfg(not(target_family = "wasm"))]
    {
        smallvec![CrsPoint::INVALID; len]
    }
    #[cfg(target_family = "wasm")]
    {
        vec![CrsPoint::INVALID; len]
    }
}

/// A rectangle in the world square, its sides along the axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldBox {
    pub min: Point<f64>,
    pub max: Point<f64>,
}

impl WorldBox {
    /// The full `[0, 1] × [0, 1]` world square.
    pub const FULL: Self = Self { min: Point::new(0.0, 0.0), max: Point::new(1.0, 1.0) };

    /// The center point of this box.
    #[must_use]
    pub fn center(self) -> [f64; 2] {
        [f64::midpoint(self.min.x, self.max.x), f64::midpoint(self.min.y, self.max.y)]
    }

    /// Whether canonical tile `(zoom, x, y)` overlaps the interior of this box
    /// (tiles that only touch an edge do not count). Overflow-free up to
    /// `zoom == 32`.
    #[must_use]
    pub fn overlaps_tile(self, zoom: u8, x: u32, y: u32) -> bool {
        let tiles = 2.0f64.powi(i32::from(zoom));
        let min_x = f64::from(x) / tiles;
        let max_x = (f64::from(x) + 1.0) / tiles;
        let min_y = f64::from(y) / tiles;
        let max_y = (f64::from(y) + 1.0) / tiles;
        max_x > self.min.x && min_x < self.max.x && max_y > self.min.y && min_y < self.max.y
    }
}

/// A lng/lat box as places in the world square
/// ([`WorldMapping::lng_lat_box_samples`](super::WorldMapping::lng_lat_box_samples)).
#[derive(Clone, Debug, PartialEq)]
pub struct BoxSamples {
    /// The box's samples, row by row from its north-west corner.
    pub points: Vec<Point<f64>>,
    /// How far, in world units, the box's edges stray from the lines
    /// between neighboring samples.
    pub bulge: f64,
}

impl BoxSamples {
    /// The samples of `bounds`, as
    /// [`WorldMapping::lng_lat_box_samples`](super::WorldMapping::lng_lat_box_samples)
    /// takes them, at the places in the world square that
    /// `world_from_lat_lngs` finds for a batch of coordinates.
    #[must_use]
    pub(crate) fn new(
        bounds: &LatLngBounds,
        world_from_lat_lngs: impl FnOnce(&[CrsLatLng], &mut [[f64; 2]]),
    ) -> BoxSamples {
        let longitude_at = |step: usize| {
            if step == BOX_SAMPLE_STEPS {
                bounds.east()
            } else {
                bounds.west() + (bounds.east() - bounds.west()) * step as f64 / BOX_SAMPLE_STEPS as f64
            }
        };
        let latitude_at = |step: usize| {
            if step == BOX_SAMPLE_STEPS {
                bounds.south()
            } else {
                bounds.north() + (bounds.south() - bounds.north()) * step as f64 / BOX_SAMPLE_STEPS as f64
            }
        };
        // The grid, row by row from the north-west, then the halfway points
        // along its edges: north, south, west and east for each step, all in
        // one batch.
        let mut coords = Vec::with_capacity(BOX_SAMPLE_SIDE * BOX_SAMPLE_SIDE + 4 * BOX_SAMPLE_STEPS);
        for row in 0..BOX_SAMPLE_SIDE {
            let lat = latitude_at(row);
            for column in 0..BOX_SAMPLE_SIDE {
                coords.push(CrsLatLng::new(lat, longitude_at(column)));
            }
        }
        for step in 0..BOX_SAMPLE_STEPS {
            let longitude_halfway = f64::midpoint(longitude_at(step), longitude_at(step + 1));
            let latitude_halfway = f64::midpoint(latitude_at(step), latitude_at(step + 1));
            coords.push(CrsLatLng::new(bounds.north(), longitude_halfway));
            coords.push(CrsLatLng::new(bounds.south(), longitude_halfway));
            coords.push(CrsLatLng::new(latitude_halfway, bounds.west()));
            coords.push(CrsLatLng::new(latitude_halfway, bounds.east()));
        }
        let mut world = vec![[0.0; 2]; coords.len()];
        world_from_lat_lngs(&coords, &mut world);
        let (grid, halfway) = world.split_at(BOX_SAMPLE_SIDE * BOX_SAMPLE_SIDE);
        let at = |row: usize, column: usize| grid[row * BOX_SAMPLE_SIDE + column];

        let mut bulge = 0.0;
        for step in 0..BOX_SAMPLE_STEPS {
            let h = &halfway[step * 4..];
            let edges = [
                (at(0, step), at(0, step + 1), h[0]),
                (at(BOX_SAMPLE_STEPS, step), at(BOX_SAMPLE_STEPS, step + 1), h[1]),
                (at(step, 0), at(step + 1, 0), h[2]),
                (at(step, BOX_SAMPLE_STEPS), at(step + 1, BOX_SAMPLE_STEPS), h[3]),
            ];
            for (start, end, middle) in edges {
                let chord = [end[0] - start[0], end[1] - start[1]];
                let to_middle = [middle[0] - start[0], middle[1] - start[1]];
                let chord_length = chord[0].hypot(chord[1]);
                let distance = if chord_length > 0.0 {
                    (chord[0] * to_middle[1] - chord[1] * to_middle[0]).abs() / chord_length
                } else {
                    to_middle[0].hypot(to_middle[1])
                };
                bulge = f64::max(bulge, distance);
            }
        }
        let mut points = Vec::with_capacity(grid.len());
        for point in grid {
            points.push(Point::new(point[0], point[1]));
        }
        BoxSamples { points, bulge }
    }

    /// The rectangle around the samples, grown by their bulge.
    #[must_use]
    pub fn world_box(&self) -> WorldBox {
        let mut min = Point::new(f64::INFINITY, f64::INFINITY);
        let mut max = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
        for point in &self.points {
            min = Point::new(min.x.min(point.x), min.y.min(point.y));
            max = Point::new(max.x.max(point.x), max.y.max(point.y));
        }
        let bulge = self.bulge;
        WorldBox { min: Point::new(min.x - bulge, min.y - bulge), max: Point::new(max.x + bulge, max.y + bulge) }
    }
}

/// How geographic coordinates map to and from the world square of a registered
/// projection, where tile 0/0/0 spans 0 to 1 on both axes: world x and y are
/// the CRS's coordinates from its tile matrix set's origin, over the extent at
/// zoom 0, with y growing down.
///
/// A place without an answer of its own falls back to the nearest place
/// inside `valid_world_box`, then the edge of the answers on the line to its
/// center, then the converter's own finite answer.
#[derive(Debug)]
pub(crate) struct CrsMapping {
    crs: Arc<Crs>,
    valid_world_box: WorldBox,
}

impl CrsMapping {
    /// The mapping of `crs`.
    #[must_use]
    pub(crate) fn new(crs: Arc<Crs>) -> CrsMapping {
        let valid_world_box = crs.tile_matrix_set.world_box_from_crs_bounds(crs.valid_bounds);
        CrsMapping { crs, valid_world_box }
    }

    /// The projection's coordinate reference system.
    #[must_use]
    pub(crate) fn crs(&self) -> &Arc<Crs> {
        &self.crs
    }

    /// The normalized `[0, 1]` world rectangle covered by `crs.valid_bounds`.
    #[must_use]
    pub(crate) fn valid_world_box(&self) -> WorldBox {
        self.valid_world_box
    }

    /// Each geographic coordinate in `coords` to its place in the world
    /// square, into `world`, which is as long: NaN where the projection has
    /// none.
    pub(crate) fn world_from_lat_lngs(&self, coords: &[CrsLatLng], world: &mut [[f64; 2]]) {
        if coords.is_empty() {
            return;
        }
        let mut points = crs_points_filled(coords.len());
        let TileMatrixSet { origin, extent_at_zoom0: extent } = self.crs.tile_matrix_set;
        if self.crs.wraps {
            let mut wrapped = Coords::with_capacity(coords.len());
            let mut copies = Copies::with_capacity(coords.len());
            for &coord in coords {
                if coord.is_finite() && (coord.longitude < -180.0 || coord.longitude > 180.0) {
                    let copy = (coord.longitude + 180.0).div_euclid(360.0);
                    wrapped.push(CrsLatLng::new(coord.latitude, coord.longitude - copy * 360.0));
                    copies.push(copy);
                } else {
                    wrapped.push(coord);
                    copies.push(0.0);
                }
            }
            self.crs.converter.forward(&wrapped, &mut points);
            let len = world.len().min(points.len()).min(copies.len());
            for i in 0..len {
                let point = points[i];
                world[i] = [(point.x - origin.x) / extent + copies[i], (origin.y - point.y) / extent];
            }
        } else {
            self.crs.converter.forward(coords, &mut points);
            let len = world.len().min(points.len());
            for i in 0..len {
                let point = points[i];
                world[i] = [(point.x - origin.x) / extent, (origin.y - point.y) / extent];
            }
        }
    }

    /// Each place in the world square of `world` to geographic coordinates in
    /// `coords`, which is as long, with latitude clamped to `[-90, 90]`. A
    /// place that has no answer of its own takes the nearest one inside
    /// `valid_world_box`, or else the last one with an answer on the line to
    /// its center, or else the converter's own finite answer there; NaN where
    /// there is none of these.
    #[cfg_attr(target_family = "wasm", inline(never))]
    pub(crate) fn lat_lngs_from_world(&self, world: &[[f64; 2]], coords: &mut [CrsLatLng]) {
        self.own_answers(world, coords);
        let mut rest: Vec<usize> = Vec::new();
        let mut inside: Vec<[f64; 2]> = Vec::new();
        let WorldBox { min, max } = self.valid_world_box;
        let len = world.len().min(coords.len());
        for i in 0..len {
            if !coords[i].is_finite() {
                rest.push(i);
                let point = world[i];
                let x = if self.crs.wraps { point[0] } else { point[0].clamp(min.x, max.x) };
                let y = point[1].clamp(min.y, max.y);
                inside.push([x, y]);
            }
        }
        fall_back(self, &mut rest, &mut inside, coords, CrsMapping::own_answers);
        fall_back(self, &mut rest, &mut inside, coords, CrsMapping::answers_toward_center);
        fall_back(self, &mut rest, &mut inside, coords, CrsMapping::raw_inverses);
        for coord in coords {
            coord.latitude = coord.latitude.clamp(-90.0, 90.0);
        }
    }

    /// Whether the place `world` in the world square has a location of its
    /// own, rather than the nearest one that
    /// [`lat_lngs_from_world`](Self::lat_lngs_from_world) falls back on.
    #[must_use]
    pub(crate) fn has_lat_lng(&self, world: [f64; 2]) -> bool {
        let mut coord = [CrsLatLng::INVALID];
        self.own_answers(&[world], &mut coord);
        coord[0].is_finite() && coord[0].latitude.abs() <= 90.0
    }

    /// The declared `[south, north]` latitude range in degrees.
    #[must_use]
    pub(crate) fn latitude_range(&self) -> [f64; 2] {
        self.crs.latitude_range
    }

    /// The CRS position of a place in the world square (for `local_x`, `y`).
    fn crs_position(&self, world: [f64; 2]) -> CrsPoint {
        let TileMatrixSet { origin, extent_at_zoom0: extent } = self.crs.tile_matrix_set;
        CrsPoint::new(origin.x + world[0] * extent, origin.y - world[1] * extent)
    }

    /// Splits a world x coordinate into `(world_copy, local_x)` when the
    /// projection wraps; otherwise `(0.0, x)`.
    fn split_copy(&self, x: f64) -> (f64, f64) {
        if self.crs.wraps && x.is_finite() && !(0.0..=1.0).contains(&x) {
            let copy = x.floor();
            (copy, x - copy)
        } else {
            (0.0, x)
        }
    }

    /// The converter's inverse of each CRS position, `INVALID` where it isn't
    /// finite.
    fn finite_inverses(&self, positions: &[CrsPoint], coords: &mut [CrsLatLng]) {
        self.crs.converter.inverse(positions, coords);
        for coord in coords {
            if !coord.is_finite() {
                *coord = CrsLatLng::INVALID;
            }
        }
    }

    /// Splits `world` into CRS positions and world-copy offsets, then writes
    /// their finite inverses into `coords`.
    fn split_and_invert(&self, world: &[[f64; 2]], coords: &mut [CrsLatLng]) -> (CrsPoints, Copies) {
        let mut positions = CrsPoints::with_capacity(world.len());
        let mut copies = Copies::with_capacity(world.len());
        for &point in world {
            let (copy, local_x) = self.split_copy(point[0]);
            positions.push(self.crs_position([local_x, point[1]]));
            copies.push(copy);
        }
        self.finite_inverses(&positions, coords);
        (positions, copies)
    }

    /// Raw finite inverses of world points (applying world-copy shift when
    /// wrapping), without round-trip verification.
    #[cfg_attr(target_family = "wasm", inline(never))]
    fn raw_inverses(&self, world: &[[f64; 2]], coords: &mut [CrsLatLng]) {
        let (_, copies) = self.split_and_invert(world, coords);
        if self.crs.wraps {
            let len = coords.len().min(copies.len());
            for i in 0..len {
                if coords[i].is_finite() {
                    coords[i].longitude += copies[i] * 360.0;
                }
            }
        }
    }

    /// The answer of each place in the world square of its own: the
    /// converter's inverse, where `forward` takes it back to the place's
    /// position within the tolerance; `INVALID` elsewhere.
    #[cfg_attr(target_family = "wasm", inline(never))]
    pub(crate) fn own_answers(&self, world: &[[f64; 2]], coords: &mut [CrsLatLng]) {
        if world.is_empty() {
            return;
        }
        let (mut positions, copies) = self.split_and_invert(world, coords);
        let Some(first) = coords.iter().copied().find(|coord| coord.is_finite()) else {
            return;
        };
        let len = coords.len().min(positions.len());
        // A position without an answer sends the first answer in its place,
        // so the converter sees only answers, and its own position becomes
        // INVALID, so that the comparison fails.
        for i in 0..len {
            if !coords[i].is_finite() {
                coords[i] = first;
                positions[i] = CrsPoint::INVALID;
            }
        }
        let mut back = crs_points_filled(world.len());
        self.crs.converter.forward(coords, &mut back);
        let tolerance = ROUND_TRIP_TOLERANCE * self.crs.tile_matrix_set.extent_at_zoom0;
        let check_len = len.min(back.len()).min(copies.len());
        for i in 0..check_len {
            let distance = (back[i].x - positions[i].x).hypot(back[i].y - positions[i].y);
            if distance.is_nan() || distance > tolerance {
                coords[i] = CrsLatLng::INVALID;
            } else if self.crs.wraps {
                coords[i].longitude += copies[i] * 360.0;
            }
        }
    }

    /// Each place's answer at the edge of the answers on the line from it to
    /// the center of `valid_world_box`, found by halving the line: it assumes
    /// the answers form one stretch from the center outwards. `INVALID` where
    /// the center has no answer either.
    #[cfg_attr(target_family = "wasm", inline(never))]
    fn answers_toward_center(&self, world: &[[f64; 2]], coords: &mut [CrsLatLng]) {
        let [cx, cy] = self.valid_world_box.center();
        let n = world.len();
        let mut bounds = vec![(0.0f64, 1.0f64); n];
        let mut along = vec![[0.0; 2]; n];
        for step in 0..=EDGE_SEARCH_STEPS {
            for i in 0..n {
                let (lo, hi) = bounds[i];
                let fraction = if step == EDGE_SEARCH_STEPS { lo } else { f64::midpoint(lo, hi) };
                let (copy, local_x) = self.split_copy(world[i][0]);
                along[i] = [copy + cx + (local_x - cx) * fraction, cy + (world[i][1] - cy) * fraction];
            }
            self.own_answers(&along, coords);
            if step == EDGE_SEARCH_STEPS {
                break;
            }
            let len = coords.len().min(n);
            for i in 0..len {
                let (lo, hi) = &mut bounds[i];
                let fraction = f64::midpoint(*lo, *hi);
                if coords[i].is_finite() {
                    *lo = fraction;
                } else {
                    *hi = fraction;
                }
            }
        }
    }
}

/// Answers the positions of `coords` that `rest` names, by index, with
/// `answer` of their places `inside` the valid world box, in one batch, and
/// leaves in `rest` and `inside` those still without an answer.
#[cfg_attr(target_family = "wasm", inline(never))]
fn fall_back(
    mapping: &CrsMapping,
    rest: &mut Vec<usize>,
    inside: &mut Vec<[f64; 2]>,
    coords: &mut [CrsLatLng],
    answer: fn(&CrsMapping, &[[f64; 2]], &mut [CrsLatLng]),
) {
    if rest.is_empty() {
        return;
    }
    let mut found = vec![CrsLatLng::INVALID; rest.len()];
    answer(mapping, inside, &mut found);
    let len = rest.len().min(inside.len()).min(found.len());
    let mut write = 0;
    for i in 0..len {
        if found[i].is_finite() {
            coords[rest[i]] = found[i];
        } else {
            rest[write] = rest[i];
            inside[write] = inside[i];
            write += 1;
        }
    }
    rest.truncate(write);
    inside.truncate(write);
}
