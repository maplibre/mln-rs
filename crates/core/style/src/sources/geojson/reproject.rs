//! Converts GeoJSON from lng/lat to the world square of a map's projection,
//! where the map tiles it.

use geo_types::{Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};

use super::SourceFeatures;
use crate::crs::{CrsLatLng, MERCATOR, WorldMapping};
use crate::feature::Feature;

/// Features in lng/lat, or in a world square.
type Features = Vec<Feature<f64>>;

/// The longitude step, in degrees, between the positions that an edge along
/// a limit of the latitude range gets, so that it follows the parallel in
/// the projection instead of cutting across it.
const PARALLEL_STEP: f64 = 10.0;

/// A turn around the pole, in degrees of longitude, past which an edge along
/// a parallel traces it again.
const TURN: f64 = 360.0;

/// `features` with every position moved from lng/lat to its place in the
/// world square of `world`. Registered projections receive one batch.
///
/// The positions of lines and rings that reach past the projection's
/// latitude range move onto it first, and an edge that then runs along it
/// gets a position every 10 degrees of longitude, over a turn at most, so
/// that what lies past it, such as the far pole of a polar projection, ends
/// up along it, off the map. Points move as they are. A position that isn't
/// a lng/lat, or that the projection has no finite place for, is left out,
/// and a geometry left without positions with it.
#[must_use]
pub fn features_to_world(features: Features, world: &WorldMapping) -> Features {
    SourceFeatures { features, heights: None }.into_world(world).into_features()
}

impl SourceFeatures {
    /// Projects as in [`features_to_world`], interpolating heights along
    /// parallels and dropping the heights of positions without a place.
    #[must_use]
    pub fn into_world(mut self, world: &WorldMapping) -> Self {
        self.map(&mut OntoLatitudeRange::new(world.latitude_range()));
        if *world == MERCATOR {
            for geometry in self.features.iter_mut().filter_map(|feature| feature.geometry.as_mut()) {
                for_each_position(geometry, &mut |position| {
                    let mut place = [[0.0; 2]];
                    MERCATOR.world_from_lat_lngs(&[CrsLatLng::new(position.y, position.x)], &mut place);
                    let [[x, y]] = place;
                    *position = Coord { x, y };
                });
            }
        } else {
            let mut coords = Vec::new();
            for geometry in self.features.iter_mut().filter_map(|feature| feature.geometry.as_mut()) {
                for_each_position(geometry, &mut |position| coords.push(CrsLatLng::new(position.y, position.x)));
            }
            let mut converted = vec![[0.0; 2]; coords.len()];
            world.world_from_lat_lngs(&coords, &mut converted);
            // Drop nonfinite places before constructing polygons. A NaN at
            // both ends would make geo_types append another closing point.
            self.map(&mut Places(converted.into_iter()));
        }
        self
    }

    fn map(&mut self, projection: &mut impl Positions) {
        for (i, feature) in self.features.iter_mut().enumerate() {
            let heights = self.heights.as_mut().and_then(|h| h.get_mut(i));
            let mut z = Elevations::default();
            if let Some(heights) = &heights {
                z.input = heights.meters.iter();
                z.output.reserve(heights.meters.len());
            }
            feature.geometry = feature.geometry.take().and_then(|g| map_geometry(g, projection, &mut z));
            let output = z.output;
            if let Some(heights) = heights {
                heights.meters = output;
            }
        }
    }
}

/// Reads Z in the same order as XY and emits one height per retained or
/// inserted position. Two-dimensional features leave both buffers empty.
#[derive(Default)]
struct Elevations<'a> {
    input: std::slice::Iter<'a, f32>,
    output: Vec<f32>,
}

impl Elevations<'_> {
    fn retain(&mut self, keep: bool) -> bool {
        if let Some(&z) = self.input.next()
            && keep
        {
            self.output.push(z);
        }
        keep
    }
}

/// Calls `visit` with each position of `geometry`, in order.
fn for_each_position(geometry: &mut Geometry, visit: &mut impl FnMut(&mut Coord)) {
    match geometry {
        Geometry::Point(point) => visit(&mut point.0),
        Geometry::Line(line) => {
            visit(&mut line.start);
            visit(&mut line.end);
        }
        Geometry::LineString(line) => line.0.iter_mut().for_each(visit),
        Geometry::Polygon(polygon) => for_each_polygon_position(polygon, visit),
        Geometry::MultiPoint(points) => points.0.iter_mut().for_each(|point| visit(&mut point.0)),
        Geometry::MultiLineString(lines) => lines.0.iter_mut().flat_map(|line| &mut line.0).for_each(visit),
        Geometry::MultiPolygon(polygons) => {
            for polygon in &mut polygons.0 {
                for_each_polygon_position(polygon, visit);
            }
        }
        Geometry::GeometryCollection(geometries) => {
            for geometry in &mut geometries.0 {
                for_each_position(geometry, visit);
            }
        }
        Geometry::Rect(rect) => {
            let (mut min, mut max) = (rect.min(), rect.max());
            visit(&mut min);
            visit(&mut max);
            *rect = geo_types::Rect::new(min, max);
        }
        Geometry::Triangle(triangle) => {
            let [mut a, mut b, mut c] = triangle.to_array();
            visit(&mut a);
            visit(&mut b);
            visit(&mut c);
            *triangle = geo_types::Triangle::new(a, b, c);
        }
    }
}

fn for_each_polygon_position(polygon: &mut Polygon, visit: &mut impl FnMut(&mut Coord)) {
    polygon.exterior_mut(|ring| ring.0.iter_mut().for_each(&mut *visit));
    polygon.interiors_mut(|rings| rings.iter_mut().flat_map(|ring| &mut ring.0).for_each(&mut *visit));
}

/// How a geometry's positions map: points one by one, and lines and rings
/// as a whole, which may gain or lose positions.
trait Positions {
    fn point(&mut self, position: Coord) -> Option<Coord>;

    fn line(&mut self, positions: Vec<Coord>, z: &mut Elevations<'_>) -> Vec<Coord>;
}

/// Lines and rectangles become line strings and polygons, which can gain
/// positions.
fn map_geometry(geometry: Geometry, positions: &mut impl Positions, z: &mut Elevations<'_>) -> Option<Geometry> {
    let mut point = |point: Point| {
        let mapped = positions.point(point.0);
        z.retain(mapped.is_some());
        mapped.map(Point)
    };
    Some(match geometry {
        Geometry::Point(p) => Geometry::Point(point(p)?),
        Geometry::MultiPoint(points) => {
            Geometry::MultiPoint(MultiPoint(points.0.into_iter().filter_map(point).collect()))
        }
        Geometry::Line(line) => Geometry::LineString(LineString(positions.line(vec![line.start, line.end], z))),
        Geometry::LineString(line) => Geometry::LineString(LineString(positions.line(line.0, z))),
        Geometry::MultiLineString(lines) => Geometry::MultiLineString(MultiLineString(
            lines.0.into_iter().map(|line| LineString(positions.line(line.0, z))).collect(),
        )),
        Geometry::Polygon(polygon) => Geometry::Polygon(map_polygon(polygon, positions, z)),
        Geometry::MultiPolygon(polygons) => Geometry::MultiPolygon(MultiPolygon(
            polygons.0.into_iter().map(|polygon| map_polygon(polygon, positions, z)).collect(),
        )),
        Geometry::Rect(rect) => Geometry::Polygon(map_polygon(rect.to_polygon(), positions, z)),
        Geometry::Triangle(triangle) => Geometry::Polygon(map_polygon(triangle.to_polygon(), positions, z)),
        Geometry::GeometryCollection(geometries) => Geometry::GeometryCollection(
            geometries.into_iter().filter_map(|geometry| map_geometry(geometry, positions, z)).collect(),
        ),
    })
}

fn map_polygon(polygon: Polygon, positions: &mut impl Positions, z: &mut Elevations<'_>) -> Polygon {
    let mut map_ring = |ring: LineString| {
        let start = z.output.len();
        let mapped = LineString(positions.line(ring.0, z));
        // Polygon::new will close a ring whose endpoint was removed.
        if !mapped.is_closed()
            && let Some(&first) = z.output.get(start)
        {
            z.output.push(first);
        }
        mapped
    };
    let (exterior, interiors) = polygon.into_inner();
    Polygon::new(map_ring(exterior), interiors.into_iter().map(map_ring).collect())
}

/// Whether `position` is a lng/lat: a finite longitude and a latitude within
/// 90 degrees of the equator.
fn is_lng_lat(position: Coord) -> bool {
    position.x.is_finite() && position.y.abs() <= 90.0
}

/// Lines and rings moved onto a latitude range, still in lng/lat, and
/// positions that aren't lng/lat left out.
struct OntoLatitudeRange {
    south: f64,
    north: f64,
}

impl OntoLatitudeRange {
    fn new([south, north]: [f64; 2]) -> Self {
        OntoLatitudeRange { south, north }
    }

    /// Whether `latitude` is a limit of the range short of a pole, along
    /// which an edge follows the parallel.
    fn is_limit(&self, latitude: f64) -> bool {
        (latitude == self.south && self.south > -90.0) || (latitude == self.north && self.north < 90.0)
    }
}

impl Positions for OntoLatitudeRange {
    fn point(&mut self, position: Coord) -> Option<Coord> {
        is_lng_lat(position).then_some(position)
    }

    fn line(&mut self, mut positions: Vec<Coord>, z: &mut Elevations<'_>) -> Vec<Coord> {
        if positions.iter().all(|position| position.y >= self.south && position.y <= self.north) {
            positions.retain(|&position| z.retain(is_lng_lat(position)));
            return positions;
        }
        let mut line = Vec::with_capacity(positions.len());
        let mut add = |position: Coord, height: Option<f32>| {
            if is_lng_lat(position) {
                line.push(position);
                z.output.extend(height);
            }
        };
        let mut previous_longitude = 0.0;
        let mut previous_latitude = f64::NAN;
        let mut previous_height = None;
        for position in positions {
            let height = z.input.next().copied();
            if !position.x.is_finite() || position.y.is_nan() {
                continue;
            }
            let latitude = position.y.max(self.south).min(self.north);
            if latitude == previous_latitude && self.is_limit(latitude) {
                let span = parallel_span(position.x - previous_longitude);
                let steps = (span.abs() / PARALLEL_STEP).ceil() as u32;
                for step in 1..steps {
                    let longitude = previous_longitude + span * f64::from(step) / f64::from(steps);
                    let interpolated = previous_height.zip(height).map(|(a, b)| {
                        let sum = f64::from(a) * f64::from(steps - step) + f64::from(b) * f64::from(step);
                        (sum / f64::from(steps)) as f32
                    });
                    add(Coord { x: longitude, y: latitude }, interpolated);
                }
            }
            add(Coord { x: position.x, y: latitude }, height);
            previous_height = height;
            previous_longitude = position.x;
            previous_latitude = latitude;
        }
        line
    }
}

/// The longitude that an edge along a parallel, spanning `span` degrees,
/// gets positions over: `span` up to a turn, and past one what is left of
/// it after its whole turns, or a turn if nothing is, which ends where
/// `span` does and draws the same parallel.
fn parallel_span(span: f64) -> f64 {
    if span.abs() <= TURN {
        return span;
    }
    let rest = span % TURN;
    if rest == 0.0 { TURN.copysign(span) } else { rest }
}

/// A registered projection's answers in traversal order.
struct Places(std::vec::IntoIter<[f64; 2]>);

impl Positions for Places {
    fn point(&mut self, _: Coord) -> Option<Coord> {
        let [x, y] = self.0.next()?;
        (x.is_finite() && y.is_finite()).then_some(Coord { x, y })
    }

    fn line(&mut self, mut positions: Vec<Coord>, z: &mut Elevations<'_>) -> Vec<Coord> {
        positions.retain_mut(|position| {
            let place = self.point(*position);
            if let Some(place) = place {
                *position = place;
            }
            z.retain(place.is_some())
        });
        positions
    }
}
