//! Converts GeoJSON from lng/lat to the world square of a map's projection,
//! where the map tiles it.

use geo_types::{Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};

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
    raised_features_to_world(features, &mut [], world)
}

/// [`features_to_world`] of features whose positions have heights: `heights`
/// has those of each feature
/// ([`feature::geojson::heights`](crate::feature::geojson::heights)), and
/// becomes those of the positions it ends up with. Features past the end of
/// `heights` have none.
#[must_use]
pub fn raised_features_to_world(mut features: Features, heights: &mut [Vec<f32>], world: &WorldMapping) -> Features {
    let range = OntoLatitudeRange::new(world.latitude_range());
    map_features(&mut features, heights, &range);
    if !project(&mut features, world) {
        map_features(&mut features, heights, &Finite);
    }
    features
}

/// Maps the positions of `features`, and their `heights` with them, by
/// `positions`.
fn map_features(features: &mut Features, heights: &mut [Vec<f32>], positions: &impl Positions) {
    let mut heights = heights.iter_mut();
    for feature in features {
        let mut of_feature = heights.next();
        let mut mapped = MappedHeights {
            given: of_feature.as_mut().map(|heights| std::mem::take(&mut **heights).into_iter()),
            mapped: Vec::new(),
        };
        feature.geometry = feature.geometry.take().and_then(|geometry| map_geometry(geometry, positions, &mut mapped));
        if let Some(of_feature) = of_feature {
            *of_feature = mapped.mapped;
        }
    }
}

/// The heights of a feature's positions as the positions map: each position
/// takes its own, in order, and those it maps to push theirs. Without
/// heights, positions take 0 and push nothing.
struct MappedHeights {
    given: Option<std::vec::IntoIter<f32>>,
    mapped: Vec<f32>,
}

impl MappedHeights {
    fn take(&mut self) -> f32 {
        self.given.as_mut().and_then(Iterator::next).unwrap_or_default()
    }

    fn push(&mut self, height: f32) {
        if self.given.is_some() {
            self.mapped.push(height);
        }
    }

    /// Takes the next position's height, and pushes it if the position is
    /// `kept`, which it returns.
    fn keep(&mut self, kept: bool) -> bool {
        let height = self.take();
        if kept {
            self.push(height);
        }
        kept
    }
}

/// Projects the positions, returning whether all of them have finite places.
fn project(features: &mut Features, world: &WorldMapping) -> bool {
    if *world == MERCATOR {
        let mut finite = true;
        for geometry in features.iter_mut().filter_map(|feature| feature.geometry.as_mut()) {
            for_each_position(geometry, &mut |position| {
                let mut place = [[0.0; 2]];
                MERCATOR.world_from_lat_lngs(&[CrsLatLng::new(position.y, position.x)], &mut place);
                let [[x, y]] = place;
                finite &= x.is_finite() && y.is_finite();
                *position = Coord { x, y };
            });
        }
        return finite;
    }

    let mut coords = Vec::new();
    for geometry in features.iter_mut().filter_map(|feature| feature.geometry.as_mut()) {
        for_each_position(geometry, &mut |position| coords.push(CrsLatLng::new(position.y, position.x)));
    }
    let mut converted = vec![[0.0; 2]; coords.len()];
    world.world_from_lat_lngs(&coords, &mut converted);
    let finite = converted.iter().all(|[x, y]| x.is_finite() && y.is_finite());
    let mut converted = converted.into_iter();
    for geometry in features.iter_mut().filter_map(|feature| feature.geometry.as_mut()) {
        for_each_position(geometry, &mut |position| {
            if let Some([x, y]) = converted.next() {
                *position = Coord { x, y };
            }
        });
    }
    finite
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
    /// The position `position` maps to, if any.
    fn point(&self, position: Coord) -> Option<Coord>;

    /// The positions that the line or ring `positions` maps to, with their
    /// `heights`.
    fn line(&self, positions: Vec<Coord>, heights: &mut MappedHeights) -> Vec<Coord>;
}

/// `geometry` with its positions mapped by `positions`, or `None` for a
/// point that maps to none. Lines and rectangles become line strings and
/// polygons, which can gain positions.
fn map_geometry(geometry: Geometry, positions: &impl Positions, heights: &mut MappedHeights) -> Option<Geometry> {
    let point = |point: Point, heights: &mut MappedHeights| {
        let mapped = positions.point(point.0);
        heights.keep(mapped.is_some());
        mapped.map(Point)
    };
    Some(match geometry {
        Geometry::Point(p) => Geometry::Point(point(p, heights)?),
        Geometry::MultiPoint(points) => {
            Geometry::MultiPoint(MultiPoint(points.0.into_iter().filter_map(|p| point(p, heights)).collect()))
        }
        Geometry::Line(line) => Geometry::LineString(LineString(positions.line(vec![line.start, line.end], heights))),
        Geometry::LineString(line) => Geometry::LineString(LineString(positions.line(line.0, heights))),
        Geometry::MultiLineString(lines) => Geometry::MultiLineString(MultiLineString(
            lines.0.into_iter().map(|line| LineString(positions.line(line.0, heights))).collect(),
        )),
        Geometry::Polygon(polygon) => Geometry::Polygon(map_polygon(polygon, positions, heights)),
        Geometry::MultiPolygon(polygons) => Geometry::MultiPolygon(MultiPolygon(
            polygons.0.into_iter().map(|polygon| map_polygon(polygon, positions, heights)).collect(),
        )),
        Geometry::Rect(rect) => Geometry::Polygon(map_polygon(rect.to_polygon(), positions, heights)),
        Geometry::Triangle(triangle) => Geometry::Polygon(map_polygon(triangle.to_polygon(), positions, heights)),
        Geometry::GeometryCollection(geometries) => Geometry::GeometryCollection(
            geometries.into_iter().filter_map(|geometry| map_geometry(geometry, positions, heights)).collect(),
        ),
    })
}

fn map_polygon(polygon: Polygon, positions: &impl Positions, heights: &mut MappedHeights) -> Polygon {
    let mut map_ring = |ring: LineString| {
        let start = heights.mapped.len();
        let mut ring = LineString(positions.line(ring.0, heights));
        // The polygon closes a ring that lost its first or last position.
        if !ring.is_closed()
            && let Some(&height) = heights.mapped.get(start)
        {
            heights.push(height);
        }
        ring.close();
        ring
    };
    let (exterior, interiors) = polygon.into_inner();
    let exterior = map_ring(exterior);
    Polygon::new(exterior, interiors.into_iter().map(map_ring).collect())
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
    fn point(&self, position: Coord) -> Option<Coord> {
        is_lng_lat(position).then_some(position)
    }

    fn line(&self, mut positions: Vec<Coord>, heights: &mut MappedHeights) -> Vec<Coord> {
        if positions.iter().all(|position| position.y >= self.south && position.y <= self.north) {
            positions.retain(|&position| heights.keep(is_lng_lat(position)));
            return positions;
        }
        let mut line = Vec::with_capacity(positions.len());
        let mut add = |position: Coord, height: f32, heights: &mut MappedHeights| {
            if is_lng_lat(position) {
                line.push(position);
                heights.push(height);
            }
        };
        let mut previous_longitude = 0.0;
        let mut previous_latitude = f64::NAN;
        let mut previous_height = 0.0;
        for position in positions {
            let height = heights.take();
            if !position.x.is_finite() || position.y.is_nan() {
                continue;
            }
            let latitude = position.y.max(self.south).min(self.north);
            if latitude == previous_latitude && self.is_limit(latitude) {
                let span = parallel_span(position.x - previous_longitude);
                let steps = (span.abs() / PARALLEL_STEP).ceil() as u32;
                for step in 1..steps {
                    let along = f64::from(step) / f64::from(steps);
                    let height = previous_height + (height - previous_height) * along as f32;
                    add(Coord { x: previous_longitude + span * along, y: latitude }, height, heights);
                }
            }
            add(Coord { x: position.x, y: latitude }, height, heights);
            previous_longitude = position.x;
            previous_latitude = latitude;
            previous_height = height;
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

/// Positions without a finite place left out.
struct Finite;

impl Positions for Finite {
    fn point(&self, position: Coord) -> Option<Coord> {
        (position.x.is_finite() && position.y.is_finite()).then_some(position)
    }

    fn line(&self, mut positions: Vec<Coord>, heights: &mut MappedHeights) -> Vec<Coord> {
        positions.retain(|&position| heights.keep(self.point(position).is_some()));
        positions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Heights follow their positions: one left out takes its height with
    /// it, and those added along a parallel get heights in between.
    #[test]
    fn heights_follow_the_positions() {
        let line = LineString::from(vec![(0.0, 0.0), (5.0, 95.0), (f64::NAN, 1.0), (0.0, 89.0), (30.0, 89.0)]);
        let mut heights = [vec![1.0, 2.0, 3.0, 40.0, 70.0]];
        let features = vec![Feature::new(line)];
        let features = raised_features_to_world(features, &mut heights, &MERCATOR);
        let Some(Geometry::LineString(line)) = &features[0].geometry else { panic!("{features:?}") };
        // The last two move onto the latitude limit, which the edge between
        // them then follows in steps.
        assert_eq!(heights, [vec![1.0, 2.0, 40.0, 50.0, 60.0, 70.0]]);
        assert_eq!(line.0.len(), heights[0].len());
    }
}
