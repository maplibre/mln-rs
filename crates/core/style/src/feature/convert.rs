// Ring classification and the conversions between tile coordinates and
// longitude/latitude, which expressions and the tile decoders share.

use std::f64::consts::PI;

use geo_types::{Coord, CoordNum, Geometry, LineString, MultiLineString, MultiPolygon, Polygon};

use super::GeometryCollection;
use crate::constants::EXTENT;
use crate::crs::WorldMapping;
use crate::geometry::{FeatureType, Point};
use crate::tile_id::CanonicalTileID;

/// An index past the end of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("index {index} is out of range for {len} elements")]
pub struct OutOfRange {
    pub index: usize,
    pub len: usize,
}

/// Twice the signed area of `ring`, positive for a ring that is clockwise
/// with y down.
#[must_use]
pub fn signed_area(ring: &[Point<i16>]) -> f64 {
    let Some(&last) = ring.last() else {
        return 0.0;
    };
    let mut prev = last;
    let mut sum = 0i64;
    for &p in ring {
        sum += (i64::from(prev.x) - i64::from(p.x)) * (i64::from(p.y) + i64::from(prev.y));
        prev = p;
    }
    sum as f64
}

/// Classifies an array of rings into polygons with outer rings and holes.
#[must_use]
pub fn classify_rings(rings: &GeometryCollection) -> Vec<GeometryCollection> {
    let mut polygons: Vec<GeometryCollection> = Vec::new();

    let len = rings.len();

    if len <= 1 {
        polygons.push(rings.clone());
        return polygons;
    }

    let mut polygon = GeometryCollection::new();
    let mut ccw: i8 = 0;

    for ring in rings.iter() {
        let area = signed_area(ring);
        if area == 0.0 {
            continue;
        }

        if ccw == 0 {
            ccw = if area < 0.0 { -1 } else { 1 };
        }

        if ccw == (if area < 0.0 { -1 } else { 1 }) && !polygon.is_empty() {
            polygons.push(std::mem::take(&mut polygon));
        }

        polygon.push(ring.clone());
    }

    if !polygon.is_empty() {
        polygons.push(polygon);
    }

    polygons
}

/// Converts `geometries`, the geometry of a feature of type `feature_type`
/// in `tile_id`, from tile coordinates to the world square, which tile
/// 0/0/0 covers from 0 to 1 on both axes, y down: the place of a map in a
/// map, whose world mapping takes it to longitude/latitude. Fails with
/// [`OutOfRange`] for a point feature without rings. A feature of
/// `FeatureType::Unknown` fails a debug assertion and otherwise converts to
/// `Point(NaN, NaN)`.
pub fn convert_geometry_to_world(
    feature_type: FeatureType,
    geometries: &GeometryCollection,
    tile_id: &CanonicalTileID,
) -> Result<Geometry<f64>, OutOfRange> {
    let size = f64::from(EXTENT) * 2f64.powi(i32::from(tile_id.z));
    let x0 = f64::from(EXTENT) * f64::from(tile_id.x);
    let y0 = f64::from(EXTENT) * f64::from(tile_id.y);
    tile_geometry(feature_type, geometries, |p: &Point<i16>| Coord {
        x: (f64::from(p.x) + x0) / size,
        y: (f64::from(p.y) + y0) / size,
    })
}

/// Converts `geometries`, the geometry of a feature of type `feature_type`
/// in `tile_id`, a tile of the world square of `world`, from tile
/// coordinates to longitude/latitude, every point in one batch: NaN where
/// `world` has none. Fails as [`convert_geometry_to_world`] does.
pub fn convert_geometry(
    feature_type: FeatureType,
    geometries: &GeometryCollection,
    tile_id: &CanonicalTileID,
    world: &WorldMapping,
) -> Result<Geometry<f64>, OutOfRange> {
    let mut geometry = convert_geometry_to_world(feature_type, geometries, tile_id)?;
    let mut places = Vec::new();
    for_each_coord_mut(&mut geometry, &mut |coord| places.push([coord.x, coord.y]));
    let mut coords = vec![crate::crs::CrsLatLng::INVALID; places.len()];
    world.lat_lngs_from_world(&places, &mut coords);
    let mut coords = coords.into_iter();
    for_each_coord_mut(&mut geometry, &mut |coord| {
        if let Some(ll) = coords.next() {
            *coord = Coord { x: ll.longitude, y: ll.latitude };
        }
    });
    Ok(geometry)
}

/// Calls `f` with every point of `geometry`, of the kinds that
/// [`tile_geometry`] makes, in order.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn for_each_coord_mut(geometry: &mut Geometry<f64>, f: &mut dyn FnMut(&mut Coord<f64>)) {
    match geometry {
        Geometry::Point(point) => f(&mut point.0),
        Geometry::Line(line) => {
            f(&mut line.start);
            f(&mut line.end);
        }
        Geometry::MultiPoint(points) => {
            for point in &mut points.0 {
                f(&mut point.0);
            }
        }
        Geometry::LineString(line) => {
            for coord in &mut line.0 {
                f(coord);
            }
        }
        Geometry::MultiLineString(lines) => {
            for line in &mut lines.0 {
                for coord in &mut line.0 {
                    f(coord);
                }
            }
        }
        Geometry::Polygon(polygon) => polygon_coords_mut(polygon, f),
        Geometry::MultiPolygon(polygons) => {
            for polygon in &mut polygons.0 {
                polygon_coords_mut(polygon, f);
            }
        }
        Geometry::GeometryCollection(geometries) => {
            for geometry in &mut geometries.0 {
                for_each_coord_mut(geometry, f);
            }
        }
        Geometry::Rect(rect) => {
            let (mut min, mut max) = (rect.min(), rect.max());
            f(&mut min);
            f(&mut max);
            *rect = geo_types::Rect::new(min, max);
        }
        Geometry::Triangle(triangle) => {
            let [mut a, mut b, mut c] = triangle.to_array();
            f(&mut a);
            f(&mut b);
            f(&mut c);
            *triangle = geo_types::Triangle::new(a, b, c);
        }
    }
}

/// Calls `f` with every point of `polygon`'s exterior, then of its
/// interiors.
fn polygon_coords_mut(polygon: &mut Polygon<f64>, f: &mut dyn FnMut(&mut Coord<f64>)) {
    polygon.exterior_mut(|exterior| {
        for coord in &mut exterior.0 {
            f(coord);
        }
    });
    polygon.interiors_mut(|interiors| {
        for ring in interiors.iter_mut() {
            for coord in &mut ring.0 {
                f(coord);
            }
        }
    });
}

/// `geometries`, the geometry of a feature of type `feature_type`, as a
/// geometry of `point`'s coordinates of its tile coordinates. Fails as
/// [`convert_geometry_to_world`] does.
fn tile_geometry(
    feature_type: FeatureType,
    geometries: &GeometryCollection,
    point: impl Fn(&Point<i16>) -> Coord<f64>,
) -> Result<Geometry<f64>, OutOfRange> {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn map_line<F: Fn(&Point<i16>) -> Coord<f64>>(points: &[Point<i16>], point: &F) -> LineString<f64> {
        let mut out = Vec::with_capacity(points.len());
        for p in points {
            out.push(point(p));
        }
        LineString(out)
    }

    match feature_type {
        FeatureType::Unknown => {
            debug_assert!(false, "convert_geometry_to_world of a feature of unknown type");
            Ok(Geometry::Point(geo_types::Point::new(f64::NAN, f64::NAN)))
        }

        FeatureType::Point => {
            let first = geometries.first().ok_or(OutOfRange { index: 0, len: geometries.len() })?;
            if let [p] = first.as_slice() {
                Ok(Geometry::Point(point(p).into()))
            } else {
                let mut out = Vec::with_capacity(first.len());
                for p in first {
                    out.push(geo_types::Point(point(p)));
                }
                Ok(Geometry::MultiPoint(geo_types::MultiPoint(out)))
            }
        }

        FeatureType::LineString => {
            if let [g] = geometries.as_slice() {
                Ok(Geometry::LineString(map_line(g, &point)))
            } else {
                let mut out = Vec::with_capacity(geometries.len());
                for g in geometries.iter() {
                    out.push(map_line(g, &point));
                }
                Ok(Geometry::MultiLineString(MultiLineString(out)))
            }
        }

        FeatureType::Polygon => {
            let classified = classify_rings(geometries);
            let mut multi_polygon = Vec::with_capacity(classified.len());
            for pg in &classified {
                let mut iter = pg.iter();
                let exterior = iter.next().map_or_else(|| LineString(Vec::new()), |r| map_line(r, &point));
                let mut interiors = Vec::with_capacity(iter.len());
                for r in iter {
                    interiors.push(map_line(r, &point));
                }
                multi_polygon.push(Polygon::new(exterior, interiors));
            }
            if multi_polygon.len() == 1 {
                Ok(Geometry::Polygon(multi_polygon.swap_remove(0)))
            } else {
                Ok(Geometry::MultiPolygon(MultiPolygon(multi_polygon)))
            }
        }
    }
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn lat_lon_to_tile_coord(c: Coord<f64>, size: f64, x0: f64, y0: f64) -> Point<i16> {
    let x = (c.x + 180.0) * size / 360.0 - x0;
    let y = (180.0 - (((c.y + 90.0) * PI / 360.0).tan().ln() * 180.0 / PI)) * size / 360.0 - y0;
    Point::new(x as i16, y as i16)
}

/// Converts `geometry` from longitude/latitude to the coordinates of
/// `tile_id`, truncated toward zero and clamped to the `i16` range.
#[must_use]
pub fn convert_geometry_to_tile(geometry: &Geometry<f64>, tile_id: &CanonicalTileID) -> GeometryCollection {
    let size = f64::from(EXTENT) * 2f64.powi(i32::from(tile_id.z));
    let x0 = f64::from(EXTENT) * f64::from(tile_id.x);
    let y0 = f64::from(EXTENT) * f64::from(tile_id.y);

    GeometryCollection::from(geometry_rings(geometry, &|c| lat_lon_to_tile_coord(c, size, x0, y0)))
}

/// The points of `geometry` as lines or rings: one for a point, its line
/// for a line string, one per line, and a polygon's exterior then its
/// interiors. A geometry collection has none.
fn geometry_rings<T: CoordNum, U, F: Fn(Coord<T>) -> U>(geometry: &Geometry<T>, point: &F) -> Vec<Vec<U>> {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn map_coords<T: CoordNum, U, F: Fn(Coord<T>) -> U>(coords: &[Coord<T>], point: &F) -> Vec<U> {
        let mut out = Vec::with_capacity(coords.len());
        for &c in coords {
            out.push(point(c));
        }
        out
    }
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn push_polygon<T: CoordNum, U, F: Fn(Coord<T>) -> U>(out: &mut Vec<Vec<U>>, polygon: &Polygon<T>, point: &F) {
        // A polygon of no rings has an empty exterior.
        if !polygon.exterior().0.is_empty() || !polygon.interiors().is_empty() {
            out.push(map_coords(&polygon.exterior().0, point));
        }
        for ring in polygon.interiors() {
            out.push(map_coords(&ring.0, point));
        }
    }
    let mut out = Vec::new();
    match geometry {
        Geometry::Point(p) => out.push(map_coords(&[p.0], point)),
        Geometry::MultiPoint(points) => {
            let mut ring = Vec::with_capacity(points.0.len());
            for p in &points.0 {
                ring.push(point(p.0));
            }
            out.push(ring);
        }
        Geometry::Line(l) => out.push(map_coords(&[l.start, l.end], point)),
        Geometry::LineString(l) => out.push(map_coords(&l.0, point)),
        Geometry::MultiLineString(lines) => {
            out.reserve(lines.0.len());
            for l in &lines.0 {
                out.push(map_coords(&l.0, point));
            }
        }
        Geometry::Polygon(p) => push_polygon(&mut out, p, point),
        Geometry::MultiPolygon(polygons) => {
            for p in &polygons.0 {
                push_polygon(&mut out, p, point);
            }
        }
        Geometry::Rect(r) => {
            let (min, max) = (r.min(), r.max());
            out.push(map_coords(&[min, Coord { x: min.x, y: max.y }, max, Coord { x: max.x, y: min.y }, min], point));
        }
        Geometry::Triangle(t) => {
            let [a, b, c] = t.to_array();
            out.push(map_coords(&[a, b, c, a], point));
        }
        Geometry::GeometryCollection(_) => {}
    }
    out
}

/// The lines or rings of a tile feature's geometry; a null geometry has
/// none.
#[must_use]
pub fn to_geometry_collection(geom: Option<&Geometry<i16>>) -> GeometryCollection {
    geom.map_or_else(GeometryCollection::new, |geom| GeometryCollection::from(geometry_rings(geom, &Point::from)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collection(rings: &[&[(i16, i16)]]) -> GeometryCollection {
        GeometryCollection::from(
            rings.iter().map(|r| r.iter().map(|&(x, y)| Point::new(x, y)).collect()).collect::<Vec<_>>(),
        )
    }

    /// A ring of the first ring's winding starts a polygon; rings of the
    /// other winding are its holes; rings without area are dropped.
    #[test]
    fn classify_rings_groups_holes_under_their_exterior() {
        type Ring = &'static [(i16, i16)];
        let exterior: Ring = &[(0, 0), (0, 40), (40, 40), (40, 0), (0, 0)];
        let hole: Ring = &[(10, 10), (20, 10), (20, 20), (10, 10)];
        let flat: Ring = &[(0, 0), (10, 0), (0, 0)];
        // (rings, the rings of each polygon)
        let cases: [(&[Ring], &[usize]); 5] = [
            (&[exterior], &[1]),
            (&[exterior, hole], &[2]),
            (&[exterior, hole, exterior, hole, hole], &[2, 3]),
            (&[exterior, flat, hole], &[2]),
            (&[hole, exterior], &[2]),
        ];
        for (rings, expected) in cases {
            let polygons = classify_rings(&collection(rings));
            assert_eq!(polygons.iter().map(|p| p.len()).collect::<Vec<_>>(), expected, "{rings:?}");
        }
    }
}
