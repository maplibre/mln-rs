//! Converts GeoJSON from lng/lat to the world square of a map's projection,
//! where the map tiles it.

use geo_types::{Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};

use crate::crs::{CrsLatLng, WorldMapping};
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
/// world square of `world`, which converts them in one batch.
///
/// The positions of lines and rings that reach past the projection's
/// latitude range move onto it first, and an edge that then runs along it
/// gets a position every 10 degrees of longitude, over a turn at most, so
/// that what lies past it, such as the far pole of a polar projection, ends
/// up along it, off the map. Points move as they are. A position that isn't
/// a lng/lat, or that the projection has no finite place for, is left out,
/// and a geometry left without positions with it.
#[must_use]
pub fn features_to_world(mut features: Features, world: &WorldMapping) -> Features {
    let range = PositionMap::Range(OntoLatitudeRange::new(world.latitude_range()));
    for feature in &mut features {
        feature.geometry = feature.geometry.take().and_then(|geometry| map_geometry(geometry, &range));
    }
    let mut coords = Vec::new();
    for feature in &mut features {
        if let Some(geometry) = feature.geometry.as_mut() {
            crate::feature::for_each_coord_mut(geometry, &mut |position| {
                coords.push(CrsLatLng::new(position.y, position.x));
            });
        }
    }
    let mut converted = vec![[0.0; 2]; coords.len()];
    world.world_from_lat_lngs(&coords, &mut converted);
    let finite = converted.iter().all(|place| place[0].is_finite() && place[1].is_finite());
    let mut idx = 0usize;
    for feature in &mut features {
        if let Some(geometry) = feature.geometry.as_mut() {
            crate::feature::for_each_coord_mut(geometry, &mut |position| {
                if let Some(&[x, y]) = converted.get(idx) {
                    *position = Coord { x, y };
                    idx += 1;
                }
            });
        }
    }
    if !finite {
        for feature in &mut features {
            feature.geometry =
                feature.geometry.take().and_then(|geometry| map_geometry(geometry, &PositionMap::Finite));
        }
    }
    features
}

/// How a geometry's positions map: points one by one, and lines and rings
/// as a whole, which may gain or lose positions.
enum PositionMap {
    Range(OntoLatitudeRange),
    Finite,
}

impl PositionMap {
    fn point(&self, position: Coord) -> Option<Coord> {
        match self {
            PositionMap::Range(_) => is_lng_lat(position).then_some(position),
            PositionMap::Finite => (position.x.is_finite() && position.y.is_finite()).then_some(position),
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn line(&self, mut positions: Vec<Coord>) -> Vec<Coord> {
        match self {
            PositionMap::Range(range) => range.line(positions),
            PositionMap::Finite => {
                retain_coords(&mut positions, false);
                positions
            }
        }
    }
}

fn retain_coords(positions: &mut Vec<Coord>, check_lat: bool) {
    let mut write = 0;
    for read in 0..positions.len() {
        let p = positions[read];
        let keep = p.x.is_finite() && if check_lat { p.y.abs() <= 90.0 } else { p.y.is_finite() };
        if keep {
            positions[write] = p;
            write += 1;
        }
    }
    positions.truncate(write);
}

/// `geometry` with its positions mapped by `positions`, or `None` for a
/// point that maps to none. Lines and rectangles become line strings and
/// polygons, which can gain positions.
fn map_geometry(geometry: Geometry, positions: &PositionMap) -> Option<Geometry> {
    Some(match geometry {
        Geometry::Point(point) => Geometry::Point(Point(positions.point(point.0)?)),
        Geometry::MultiPoint(points) => {
            let mut out = Vec::with_capacity(points.0.len());
            for point in points.0 {
                if let Some(p) = positions.point(point.0) {
                    out.push(Point(p));
                }
            }
            Geometry::MultiPoint(MultiPoint(out))
        }
        Geometry::Line(line) => Geometry::LineString(LineString(positions.line(vec![line.start, line.end]))),
        Geometry::LineString(line) => Geometry::LineString(LineString(positions.line(line.0))),
        Geometry::MultiLineString(lines) => {
            let mut out = Vec::with_capacity(lines.0.len());
            for line in lines.0 {
                out.push(LineString(positions.line(line.0)));
            }
            Geometry::MultiLineString(MultiLineString(out))
        }
        Geometry::Polygon(polygon) => Geometry::Polygon(map_polygon(polygon, positions)),
        Geometry::MultiPolygon(polygons) => {
            let mut out = Vec::with_capacity(polygons.0.len());
            for polygon in polygons.0 {
                out.push(map_polygon(polygon, positions));
            }
            Geometry::MultiPolygon(MultiPolygon(out))
        }
        Geometry::Rect(rect) => Geometry::Polygon(map_polygon(crate::geometry::rect_to_polygon(&rect), positions)),
        Geometry::Triangle(triangle) => {
            Geometry::Polygon(map_polygon(crate::geometry::triangle_to_polygon(&triangle), positions))
        }
        Geometry::GeometryCollection(geometries) => {
            let mut out = Vec::with_capacity(geometries.0.len());
            for geometry in geometries {
                if let Some(g) = map_geometry(geometry, positions) {
                    out.push(g);
                }
            }
            Geometry::GeometryCollection(geo_types::GeometryCollection(out))
        }
    })
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn map_polygon(polygon: Polygon, positions: &PositionMap) -> Polygon {
    let (exterior, interiors) = polygon.into_inner();
    let mut out_interiors = Vec::with_capacity(interiors.len());
    for ring in interiors {
        out_interiors.push(LineString(positions.line(ring.0)));
    }
    Polygon::new(LineString(positions.line(exterior.0)), out_interiors)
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

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn line(&self, mut positions: Vec<Coord>) -> Vec<Coord> {
        if positions.iter().all(|position| position.y >= self.south && position.y <= self.north) {
            retain_coords(&mut positions, true);
            return positions;
        }
        let mut line = Vec::with_capacity(positions.len());
        let mut add = |position: Coord| {
            if is_lng_lat(position) {
                line.push(position);
            }
        };
        let mut previous_longitude = 0.0;
        let mut previous_latitude = f64::NAN;
        for position in positions {
            if !position.x.is_finite() || position.y.is_nan() {
                continue;
            }
            let latitude = position.y.max(self.south).min(self.north);
            if latitude == previous_latitude && self.is_limit(latitude) {
                let span = parallel_span(position.x - previous_longitude);
                let steps = (span.abs() / PARALLEL_STEP).ceil() as u32;
                for step in 1..steps {
                    let longitude = previous_longitude + span * f64::from(step) / f64::from(steps);
                    add(Coord { x: longitude, y: latitude });
                }
            }
            add(Coord { x: position.x, y: latitude });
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
