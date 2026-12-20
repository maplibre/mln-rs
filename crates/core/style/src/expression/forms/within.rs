// The geometry tests take differences and products of tile coordinates in
// `i128`, where they are exact. Rings and lines with fewer than two points
// have no edges.

use std::sync::Arc;

use geo_types::{Coord, Geometry, Polygon};
use geojson::GeoJson;
use parking_lot::RwLock;

use super::spatial::{
    BBox, BoundaryMode, Scalar, box_within_box, geojson_geometries, point_within_polygon, segment_intersect_segment,
    update_bbox,
};
use crate::constants::EXTENT;
use crate::conversion::{Convertible, Error};
use crate::crs::WorldMapping;
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::{EvaluationContext, Expr, Node};
use crate::feature::{Feature, GeometryCoordinates, GeometryTileFeature, Value as FeatureValue};
use crate::geometry::{FeatureType, Point};
use crate::log_target;
use crate::sources::geojson::features_to_world;
use crate::tile_id::CanonicalTileID;

type TilePolygon = Vec<Vec<Point<i64>>>;

/// The largest polygon coordinate, in magnitude. A feature's coordinates,
/// from a tile's `u32` coordinates and `i16` offsets, shifted by at most a
/// world's width toward the polygon, stay within 2^63 of it. Differences
/// then fit in 64 bits and cross products of two differences in `i128`.
const COORDINATE_LIMIT: i64 = 1 << 61;

fn line_intersect_polygon(p1: &Point<i64>, p2: &Point<i64>, polygon: &TilePolygon) -> bool {
    // loop through every edge of every ring
    polygon.iter().any(|ring| ring.windows(2).any(|edge| segment_intersect_segment(p1, p2, &edge[0], &edge[1])))
}

fn point_within_polygons(point: &Point<i64>, polygons: &[TilePolygon], boundary_mode: BoundaryMode) -> bool {
    polygons.iter().any(|polygon| point_within_polygon(point, polygon, boundary_mode))
}

fn line_string_within_polygon(line: &[Point<i64>], polygon: &TilePolygon) -> bool {
    // First, check if geometry points of line segments are all inside polygon
    if !line.iter().all(|point| point_within_polygon(point, polygon, BoundaryMode::Outside)) {
        return false;
    }

    // Second, check if there is line segment intersecting polygon edge
    !line.windows(2).any(|segment| line_intersect_polygon(&segment[0], &segment[1], polygon))
}

fn line_string_within_polygons(line: &[Point<i64>], polygons: &[TilePolygon]) -> bool {
    polygons.iter().any(|polygon| line_string_within_polygon(line, polygon))
}

/// The polygons of `polygon_geo_set` projected to world-square coordinates.
#[derive(Clone, Debug)]
struct WorldPolygons {
    polygons: Vec<Vec<Vec<Coord<f64>>>>,
}

/// The polygons of `polygon_geo_set` in tile coordinates at a specific zoom,
/// along with their tight tile-space bounding box.
#[derive(Clone, Debug)]
struct TilePolygons {
    polygons: Vec<TilePolygon>,
    bbox: BBox<i64>,
}

const TILE_CACHE_LIMIT: usize = 8;

/// Cached projected polygons shared across evaluations of a [`Within`] node.
#[derive(Default)]
struct PolygonCache {
    world: Option<(WorldMapping, WorldPolygons)>,
    tiles: Vec<(WorldMapping, u8, Arc<TilePolygons>)>,
}

/// `point`, a place in the world square, in the coordinates of the tiles at
/// zoom `z`.
fn world_to_tile_coordinates(point: &Coord<f64>, size: f64) -> Point<i64> {
    // A coordinate beyond the limit, far outside the square, is clamped to it.
    let limit = COORDINATE_LIMIT as f64;
    Point::new((point.x * size).clamp(-limit, limit) as i64, (point.y * size).clamp(-limit, limit) as i64)
}

fn world_rings_from_polygon(polygon: &Polygon<f64>) -> Vec<Vec<Coord<f64>>> {
    std::iter::once(polygon.exterior()).chain(polygon.interiors()).map(|ring| ring.0.clone()).collect()
}

fn world_polygons_from_geometry(polygon_geo_set: &Geometry<f64>) -> WorldPolygons {
    let polygons = match polygon_geo_set {
        Geometry::MultiPolygon(polygons) => polygons.iter().map(world_rings_from_polygon).collect(),
        Geometry::Polygon(polygon) => vec![world_rings_from_polygon(polygon)],
        Geometry::Rect(rect) => vec![world_rings_from_polygon(&rect.to_polygon())],
        Geometry::Triangle(triangle) => vec![world_rings_from_polygon(&triangle.to_polygon())],
        _ => Vec::new(),
    };
    WorldPolygons { polygons }
}

/// Projects `polygon_geo_set`, in lng/lat, to places on the plane of `world`'s
/// world square ([`WorldMapping::places_from_lat_lngs`]), past Mercator's
/// latitude limit too, where tile buffers reach. Where the projection has no
/// finite place for one of their positions, falls back to [`features_to_world`].
fn project_polygons_to_world(polygon_geo_set: &Geometry<f64>, world: &WorldMapping) -> WorldPolygons {
    let polygons: &[Polygon<f64>] = match polygon_geo_set {
        Geometry::MultiPolygon(polygons) => &polygons.0,
        Geometry::Polygon(polygon) => std::slice::from_ref(polygon),
        Geometry::Rect(rect) => {
            return project_polygons_to_world(&Geometry::Polygon(rect.to_polygon()), world);
        }
        Geometry::Triangle(triangle) => {
            return project_polygons_to_world(&Geometry::Polygon(triangle.to_polygon()), world);
        }
        _ => return WorldPolygons { polygons: Vec::new() },
    };
    let total_coords: usize = polygons
        .iter()
        .map(|polygon| polygon.exterior().0.len() + polygon.interiors().iter().map(|r| r.0.len()).sum::<usize>())
        .sum();
    let mut coords = Vec::with_capacity(total_coords);
    for polygon in polygons {
        for ring in std::iter::once(polygon.exterior()).chain(polygon.interiors()) {
            coords.extend(ring.0.iter().map(|c| crate::crs::CrsLatLng::new(c.y, c.x)));
        }
    }
    let mut places = vec![[0.0; 2]; coords.len()];
    world.places_from_lat_lngs(&coords, &mut places);
    if places.iter().all(|[x, y]| x.is_finite() && y.is_finite()) {
        let mut places = places.into_iter().map(|[x, y]| Coord { x, y });
        let placed = polygons
            .iter()
            .map(|polygon| {
                std::iter::once(polygon.exterior())
                    .chain(polygon.interiors())
                    .map(|ring| places.by_ref().take(ring.0.len()).collect())
                    .collect()
            })
            .collect();
        return WorldPolygons { polygons: placed };
    }
    let places = features_to_world(vec![Feature::new(polygon_geo_set.clone())], world);
    match places.first().and_then(|feature| feature.geometry.as_ref()) {
        Some(places) => world_polygons_from_geometry(places),
        None => WorldPolygons { polygons: Vec::new() },
    }
}

/// Scales `world_polygons` into tile coordinates at zoom `z` and computes
/// their tile-space bounding box.
fn scale_world_polygons_to_zoom(world_polygons: &WorldPolygons, z: u8) -> TilePolygons {
    let size = f64::from(EXTENT) * 2f64.powi(i32::from(z));
    let mut bbox = i64::EMPTY_BBOX;
    let mut polygons = Vec::with_capacity(world_polygons.polygons.len());
    for polygon in &world_polygons.polygons {
        let mut rings = Vec::with_capacity(polygon.len());
        for ring in polygon {
            let mut tile_ring = Vec::with_capacity(ring.len());
            for p in ring {
                let coord = world_to_tile_coordinates(p, size);
                update_bbox(&mut bbox, &coord);
                tile_ring.push(coord);
            }
            rings.push(tile_ring);
        }
        polygons.push(rings);
    }
    TilePolygons { polygons, bbox }
}

/// Whether any `Point<i16>` coordinate in `canonical` (including its full
/// `i16::MIN..=i16::MAX` buffer range, and wrapping ±1 world when `wraps`)
/// can lie strictly inside `poly_bbox`.
fn tile_bounds_intersect_poly_bbox(canonical: &CanonicalTileID, wraps: bool, poly_bbox: &BBox<i64>) -> bool {
    let tile_y_min = tile_shift(canonical.y) + i64::from(i16::MIN);
    let tile_y_max = tile_shift(canonical.y) + i64::from(i16::MAX);
    if tile_y_max <= poly_bbox[1] || tile_y_min >= poly_bbox[3] {
        return false;
    }
    let tile_x_min = tile_shift(canonical.x) + i64::from(i16::MIN);
    let tile_x_max = tile_shift(canonical.x) + i64::from(i16::MAX);
    if !wraps {
        return tile_x_max > poly_bbox[0] && tile_x_min < poly_bbox[2];
    }
    let size = world_size(canonical);
    [-size, 0, size]
        .into_iter()
        .any(|shift| tile_x_max.saturating_add(shift) > poly_bbox[0] && tile_x_min.saturating_add(shift) < poly_bbox[2])
}

fn update_point(p: &mut Point<i64>, bbox: &mut BBox<i64>, poly_bbox: &BBox<i64>, world_size: i64) {
    if p.x < poly_bbox[0] || p.x > poly_bbox[2] {
        let get_shift = |point: &Point<i64>, polygon_side: i64, size: i64| -> i64 {
            if point.x - polygon_side > size / 2 {
                return -size;
            }
            if polygon_side - point.x > size / 2 {
                return size;
            }
            0
        };

        let mut shift = get_shift(p, poly_bbox[0], world_size);
        if shift == 0 {
            shift = get_shift(p, poly_bbox[2], world_size);
        }
        p.x += shift;
    }
    update_bbox(bbox, p);
}

/// The world coordinate of a tile's edge, from its tile coordinate.
fn tile_shift(coordinate: u32) -> i64 {
    i64::from(EXTENT) * i64::from(coordinate)
}

fn world_size(canonical: &CanonicalTileID) -> i64 {
    (f64::from(EXTENT) * 2f64.powi(i32::from(canonical.z))) as i64
}

/// The points of `points`, in `canonical`, in the coordinates of the tiles
/// at its zoom. Where the world `wraps`, a point more than half the world
/// east or west of the polygons moves a world toward them.
fn tile_points(
    points: &GeometryCoordinates,
    canonical: &CanonicalTileID,
    wraps: bool,
    bbox: &mut BBox<i64>,
    poly_bbox: &BBox<i64>,
) -> Vec<Point<i64>> {
    let x_shift = tile_shift(canonical.x);
    let y_shift = tile_shift(canonical.y);
    let world_size = world_size(canonical);
    let mut results = Vec::with_capacity(points.len());
    for p in points {
        let mut point = Point::new(i64::from(p.x) + x_shift, i64::from(p.y) + y_shift);
        if wraps {
            update_point(&mut point, bbox, poly_bbox, world_size);
        } else {
            update_bbox(bbox, &point);
        }
        results.push(point);
    }
    results
}

/// The lines of `lines`, in `canonical`, in the coordinates of the tiles at
/// its zoom. Where the world `wraps`, lines that span less than half the
/// world move as points do.
fn tile_lines(
    lines: &[GeometryCoordinates],
    canonical: &CanonicalTileID,
    wraps: bool,
    bbox: &mut BBox<i64>,
    poly_bbox: &BBox<i64>,
) -> Vec<Vec<Point<i64>>> {
    let x_shift = tile_shift(canonical.x);
    let y_shift = tile_shift(canonical.y);
    let mut results = Vec::with_capacity(lines.len());
    for line in lines {
        let mut line_string = Vec::with_capacity(line.len());
        for p in line {
            let point = Point::new(i64::from(p.x) + x_shift, i64::from(p.y) + y_shift);
            update_bbox(bbox, &point);
            line_string.push(point);
        }
        results.push(line_string);
    }

    let world_size = world_size(canonical);
    // An empty bbox, max below min, is narrow too.
    if wraps && bbox[2].saturating_sub(bbox[0]) <= world_size / 2 {
        *bbox = i64::EMPTY_BBOX;
        for line in &mut results {
            for p in line.iter_mut() {
                update_point(p, bbox, poly_bbox, world_size);
            }
        }
    }
    results
}

/// Whether `feature`, in `canonical` of the world square of `world`, lies
/// inside `cached` tile-space polygons.
fn feature_within_polygons(
    feature: &dyn GeometryTileFeature,
    canonical: &CanonicalTileID,
    world: &WorldMapping,
    cached: &TilePolygons,
) -> bool {
    let polygons = &cached.polygons;
    let poly_bbox = cached.bbox;
    let wraps = world.wraps();
    // Polygons without a position, such as an empty multi-polygon or a
    // polygon whose rings are empty, contain nothing.
    if polygons.is_empty() || poly_bbox == i64::EMPTY_BBOX {
        return false;
    }
    // Reject tiles whose coordinate range cannot overlap the polygon bbox
    // before decoding the feature's geometry.
    if !tile_bounds_intersect_poly_bbox(canonical, wraps, &poly_bbox) {
        return false;
    }
    // A geometry that can't be decoded is within nothing.
    let Ok(geometries) = feature.geometries() else {
        return false;
    };
    match feature.feature_type() {
        FeatureType::Point => {
            // A point feature without a geometry is within nothing.
            let Some(first) = geometries.first() else {
                return false;
            };
            let mut point_bbox = i64::EMPTY_BBOX;
            let points = tile_points(first, canonical, wraps, &mut point_bbox, &poly_bbox);
            if !box_within_box(&point_bbox, &poly_bbox) {
                return false;
            }

            points.iter().all(|p| point_within_polygons(p, polygons, BoundaryMode::Outside))
        }
        FeatureType::LineString => {
            let mut line_bbox = i64::EMPTY_BBOX;
            let multi_line_string = tile_lines(&geometries, canonical, wraps, &mut line_bbox, &poly_bbox);
            if !box_within_box(&line_bbox, &poly_bbox) {
                return false;
            }

            multi_line_string.iter().all(|line| line_string_within_polygons(line, polygons))
        }
        _ => false,
    }
}

const POLYGON_REQUIRED: &str = "'within' expression requires valid geojson source that contains polygon geometry type.";

fn parse_value(value: &Convertible<'_>, ctx: &mut ParsingContext) -> Option<GeoJson> {
    if value.is_object() {
        let mut error = Error::default();
        let geojson = value.to_geojson(&mut error);
        if let Some(geojson) = geojson
            && error.message.is_empty()
        {
            return Some(geojson);
        }
        ctx.error(error.message);
    }

    ctx.error(POLYGON_REQUIRED.to_owned());
    None
}

/// `["within", geojson]`: whether the feature lies inside the polygons.
#[derive(Clone)]
pub(crate) struct Within {
    geojson_source: GeoJson,
    geometries: Geometry<f64>,
    cache: Arc<RwLock<PolygonCache>>,
}

impl PartialEq for Within {
    fn eq(&self, other: &Self) -> bool {
        self.geojson_source == other.geojson_source && self.geometries == other.geometries
    }
}

/// A `within` crosses as its GeoJSON, as the style writes it, and finds its
/// polygons again.
impl mln_wire::Wire for Within {
    fn write(&self, w: &mut mln_wire::Writer<'_>) {
        self.source_value().write(w);
    }

    fn read(r: &mut mln_wire::Reader<'_>) -> Option<Self> {
        Within::try_from(FeatureValue::read(r)?).ok().or_else(|| r.fail("invalid within GeoJSON"))
    }
}

impl TryFrom<FeatureValue> for Within {
    type Error = String;

    fn try_from(value: FeatureValue) -> Result<Self, String> {
        let mut ctx = ParsingContext::without_functions();
        parse_value(&Convertible::from(&value), &mut ctx)
            .and_then(|geojson_source| Within::from_source(geojson_source, &mut ctx))
            .ok_or_else(|| ctx.combined_errors())
    }
}

impl From<Within> for FeatureValue {
    fn from(within: Within) -> Self {
        within.source_value()
    }
}

impl Within {
    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        // object value, quoted with ["within", value]
        if value.array_length() != 2 {
            ctx.error(format!(
                "'within' expression requires exactly one argument, but found {} instead.",
                value.array_length() - 1
            ));
            return None;
        }

        let parsed_value = parse_value(&value.array_member(1), ctx)?;
        Within::from_source(parsed_value, ctx).map(|within| Expr::new(Node::Within(Box::new(within))))
    }

    /// The `within` of a GeoJSON value: of every Polygon and `MultiPolygon` in
    /// it, skipping its other geometries. One without a Polygon or
    /// `MultiPolygon`, or with an invalid geometry, is an error.
    fn from_source(geojson_source: GeoJson, ctx: &mut ParsingContext) -> Option<Within> {
        let mut polygons = Vec::new();
        let mut found = false;
        for geometry in geojson_geometries(&geojson_source) {
            match crate::feature::geojson::geometry(geometry.clone()) {
                Ok(Geometry::Polygon(polygon)) => polygons.push(polygon),
                Ok(Geometry::MultiPolygon(multi_polygon)) => polygons.extend(multi_polygon),
                Ok(_) => continue,
                Err(e) => {
                    ctx.error(e.to_string());
                    return None;
                }
            }
            found = true;
        }
        if !found {
            ctx.error(POLYGON_REQUIRED.to_owned());
            return None;
        }
        Some(Within {
            geometries: Geometry::MultiPolygon(polygons.into()),
            geojson_source,
            cache: Arc::new(RwLock::new(PolygonCache::default())),
        })
    }

    fn cached_tile_polygons(&self, z: u8, world: &WorldMapping) -> Arc<TilePolygons> {
        {
            let cache = self.cache.read();
            if let Some((_, _, tiles)) = cache.tiles.iter().find(|(w, cached_z, _)| *cached_z == z && w == world) {
                return Arc::clone(tiles);
            }
        }
        let mut cache = self.cache.write();
        if let Some((_, _, tiles)) = cache.tiles.iter().find(|(w, cached_z, _)| *cached_z == z && w == world) {
            return Arc::clone(tiles);
        }
        let world_polygons = match &cache.world {
            Some((cached_world, cached_polys)) if cached_world == world => cached_polys,
            _ => {
                let projected = project_polygons_to_world(&self.geometries, world);
                &cache.world.insert((world.clone(), projected)).1
            }
        };
        let tiles = Arc::new(scale_world_polygons_to_zoom(world_polygons, z));
        if cache.tiles.len() >= TILE_CACHE_LIMIT {
            cache.tiles.remove(0);
        }
        cache.tiles.push((world.clone(), z, Arc::clone(&tiles)));
        tiles
    }
}

impl Within {
    pub(crate) fn eval_bool(&self, params: &EvaluationContext<'_>) -> bool {
        let (Some(feature), Some(canonical)) = (params.feature, params.canonical) else {
            return false;
        };
        let geometry_type = feature.feature_type();
        // Currently only support Point and LineString types in Polygon/Polygons
        if geometry_type == FeatureType::Point || geometry_type == FeatureType::LineString {
            let world = params.world();
            let cached = self.cached_tile_polygons(canonical.z, world);
            return feature_within_polygons(feature, canonical, world, &cached);
        }
        tracing::warn!(
            target: log_target::GENERAL,
            "within expression currently only support Point/LineString geometry type."
        );

        false
    }

    pub(crate) fn serialize(&self) -> FeatureValue {
        FeatureValue::Array(vec![FeatureValue::String("within".to_owned()), self.source_value()])
    }

    /// The GeoJSON, as a style value.
    fn source_value(&self) -> FeatureValue {
        crate::conversion::json_to_value(&serde_json::to_value(&self.geojson_source).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::super::spatial::ray_intersect;
    use super::*;
    use crate::expression::Functions;
    use crate::expression::value::Value;

    #[test]
    fn empty_feature_collection_is_a_parse_error() {
        let document = serde_json::json!(["within", {"type": "FeatureCollection", "features": []}]);
        let mut ctx = ParsingContext::new(&Functions::with_builtins());
        assert!(ctx.parse_expression(&Convertible::from(&document), None).is_none());
        assert_eq!(ctx.errors().len(), 1);
        assert_eq!(ctx.errors()[0].message, POLYGON_REQUIRED);
    }

    struct PointFeature(crate::feature::GeometryCollection);

    impl GeometryTileFeature for PointFeature {
        fn feature_type(&self) -> FeatureType {
            FeatureType::Point
        }

        fn value_ref(&self, _key: &str) -> Option<crate::feature::ValueRef<'_>> {
            None
        }

        fn geometries(&self) -> Result<Cow<'_, crate::feature::GeometryCollection>, crate::error::Error> {
            Ok(Cow::Borrowed(&self.0))
        }
    }

    /// A square around `center`, far out in tile coordinates, where the
    /// cross products of its edges overflow `i64`.
    fn far_square(half: i64, center: Point<i64>) -> Vec<Point<i64>> {
        [(-half, -half), (half, -half), (half, half), (-half, half), (-half, -half)]
            .into_iter()
            .map(|(x, y)| Point::new(center.x + x, center.y + y))
            .collect()
    }

    #[test]
    fn far_coordinates_do_not_overflow() {
        let half = 1 << 40;
        let center = Point::new(COORDINATE_LIMIT - half, -(COORDINATE_LIMIT - half));
        let polygon = vec![far_square(half, center)];
        assert!(point_within_polygon(&center, &polygon, BoundaryMode::Outside));
        let outside = Point::new(center.x - half - 1, center.y);
        assert!(!point_within_polygon(&outside, &polygon, BoundaryMode::Outside));
        let on_edge = Point::new(center.x + half, center.y + 3);
        assert!(point_within_polygon(&on_edge, &polygon, BoundaryMode::Inside));
        assert!(!point_within_polygon(&on_edge, &polygon, BoundaryMode::Outside));
        // A line from the center out of the square crosses its edge.
        assert!(!line_string_within_polygon(&[center, outside], &polygon));
        assert!(line_string_within_polygon(&[center, Point::new(center.x + 5, center.y - 7)], &polygon));
    }

    /// The edge's crossing of the point's y is compared exactly, not
    /// truncated: (1, 1) is left of the edge from (0, 0) to (3, 2), which
    /// crosses y = 1 at x = 1.5.
    #[test]
    fn ray_crossing_is_exact() {
        let (p1, p2) = (Point::new(0, 0), Point::new(3, 2));
        assert!(ray_intersect(&Point::new(1, 1), &p1, &p2));
        assert!(!ray_intersect(&Point::new(2, 1), &p1, &p2));
        assert!(ray_intersect(&Point::new(1, 1), &p2, &p1));
        assert!(!ray_intersect(&Point::new(2, 1), &p2, &p1));
    }

    /// A collection's polygons and multi-polygons all count, and its other
    /// geometries are skipped.
    #[test]
    fn within_a_collection_is_within_any_of_its_polygons() {
        // At z3, tile (4, 3) spans 0° to 45° east and 0° to about 41° north.
        let document = serde_json::json!(["within", {"type": "FeatureCollection", "features": [
            {"type": "Feature", "properties": {}, "geometry": {"type": "Polygon", "coordinates": [[[0, 0], [1, 0], [1, 1], [0, 0]]]}},
            {"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [10, 10]}},
            {"type": "Feature", "properties": {}, "geometry": null},
            {"type": "Feature", "properties": {}, "geometry": {"type": "MultiPolygon", "coordinates": [
                [[[2, 2], [3, 2], [3, 3], [2, 2]]],
                [[[30, 0], [40, 0], [40, 10], [30, 10], [30, 0]]]
            ]}}
        ]}]);
        let mut ctx = ParsingContext::new(&Functions::with_builtins());
        let within = ctx.parse_expression(&Convertible::from(&document), None).expect("parses");
        assert!(ctx.errors().is_empty(), "{:?}", ctx.errors());
        let canonical = CanonicalTileID::new(3, 4, 3);
        let is_within = |x, y| {
            let feature = PointFeature(vec![vec![Point::new(x, y)]].into());
            let params = EvaluationContext::from_feature(Some(&feature)).with_canonical_tile_id(Some(&canonical));
            within.evaluate(&params)
        };
        // 35°E 5°N, in the last polygon.
        assert_eq!(is_within(6372, 7281), Ok(Value::Bool(true)));
        // 20°E 5°N, in none.
        assert_eq!(is_within(3641, 7281), Ok(Value::Bool(false)));
    }

    /// Polygons without a position parse, and contain nothing, even a point
    /// in a tile's buffer.
    #[test]
    fn nothing_is_within_polygons_without_a_position() {
        let mut ctx = ParsingContext::new(&Functions::with_builtins());
        for document in [
            serde_json::json!(["within", {"type": "MultiPolygon", "coordinates": []}]),
            serde_json::json!(["within", {"type": "Polygon", "coordinates": [[]]}]),
        ] {
            let within = ctx.parse_expression(&Convertible::from(&document), None).expect("parses");
            for (canonical, point) in [
                (CanonicalTileID::new(3, 3, 3), Point::new(10, 10)),
                (CanonicalTileID::new(3, 0, 3), Point::new(-5, 10)),
            ] {
                let feature = PointFeature(vec![vec![point]].into());
                let params = EvaluationContext::from_feature(Some(&feature)).with_canonical_tile_id(Some(&canonical));
                assert_eq!(within.evaluate(&params), Ok(Value::Bool(false)), "{document} at {point:?} of {canonical}");
            }
        }
    }

    /// A polygon keeps its place past Mercator's latitude limit: a point on
    /// the top edge of the tile grid, about 85.05 N, is inside one that
    /// reaches 86 N, where the polygon's edge is above the grid.
    #[test]
    fn a_polygon_reaches_past_mercators_latitude_limit() {
        let document = serde_json::json!(["within", {"type": "Polygon",
            "coordinates": [[[-10, 80], [10, 80], [10, 86], [-10, 86], [-10, 80]]]}]);
        let mut ctx = ParsingContext::new(&Functions::with_builtins());
        let within = ctx.parse_expression(&Convertible::from(&document), None).expect("parses");
        let canonical = CanonicalTileID::new(0, 0, 0);
        let point = PointFeature(vec![vec![Point::new(4096, 0)]].into());
        let params = EvaluationContext::from_feature(Some(&point)).with_canonical_tile_id(Some(&canonical));
        assert_eq!(within.evaluate(&params), Ok(Value::Bool(true)));
    }

    /// A feature's tile coordinates are a place in the world square of its
    /// map's projection: in the identity's, where tile 0/0/0 spans -90 to 90
    /// on both axes, the point at 45 E, 45 N is three quarters across and a
    /// quarter down, which Web Mercator's formulas would put at 90 E, 66.5 N.
    #[test]
    fn features_are_within_in_the_world_of_their_tile() {
        let document = serde_json::json!(["within", {"type": "Polygon",
            "coordinates": [[[44, 44], [46, 44], [46, 46], [44, 46], [44, 44]]]}]);
        let mut ctx = ParsingContext::new(&Functions::with_builtins());
        let within = ctx.parse_expression(&Convertible::from(&document), None).expect("parses");
        let identity = WorldMapping::new(Arc::new(crate::crs::Crs::identity()));
        let canonical = CanonicalTileID::new(0, 0, 0);
        let point = PointFeature(vec![vec![Point::new(6144, 2048)]].into());
        let params = EvaluationContext::from_feature(Some(&point)).with_canonical_tile_id(Some(&canonical));
        assert_eq!(within.evaluate(&params.with_world(Some(&identity))), Ok(Value::Bool(true)));
        assert_eq!(within.evaluate(&params), Ok(Value::Bool(false)));
        assert_eq!(within.evaluate(&params.with_world(Some(&WorldMapping::default()))), Ok(Value::Bool(false)));

        // A world that doesn't wrap has no copy to move a point to: one at
        // the identity's left edge, 90 W, stays there, where a world east
        // would put it at 90 E, inside the polygon.
        let document = serde_json::json!(["within", {"type": "Polygon",
            "coordinates": [[[80, -10], [100, -10], [100, 10], [80, 10], [80, -10]]]}]);
        let within = ctx.parse_expression(&Convertible::from(&document), None).expect("parses");
        let at_the_left_edge = PointFeature(vec![vec![Point::new(1, 4096)]].into());
        let params = EvaluationContext::from_feature(Some(&at_the_left_edge))
            .with_canonical_tile_id(Some(&canonical))
            .with_world(Some(&identity));
        assert_eq!(within.evaluate(&params), Ok(Value::Bool(false)));
    }

    #[test]
    fn distant_tile_rejects_before_decoding_feature_geometry_and_caches_projection() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingPointFeature {
            geom: crate::feature::GeometryCollection,
            decodes: AtomicUsize,
        }

        impl GeometryTileFeature for CountingPointFeature {
            fn feature_type(&self) -> FeatureType {
                FeatureType::Point
            }
            fn value_ref(&self, _key: &str) -> Option<crate::feature::ValueRef<'_>> {
                None
            }
            fn geometries(&self) -> Result<Cow<'_, crate::feature::GeometryCollection>, crate::error::Error> {
                self.decodes.fetch_add(1, Ordering::Relaxed);
                Ok(Cow::Borrowed(&self.geom))
            }
        }

        // Small polygon near (10°E, 10°N).
        let document = serde_json::json!(["within", {"type": "Polygon",
            "coordinates": [[[9.5, 9.5], [10.5, 9.5], [10.5, 10.5], [9.5, 10.5], [9.5, 9.5]]]}]);
        let mut ctx = ParsingContext::new(&Functions::with_builtins());
        let within = ctx.parse_expression(&Convertible::from(&document), None).expect("parses");

        // At z10, tile (0, 0) is near (-180°, +85°N), far away from (10°E, 10°N).
        let far_tile = CanonicalTileID::new(10, 0, 0);
        let far_feature =
            CountingPointFeature { geom: vec![vec![Point::new(100, 100)]].into(), decodes: AtomicUsize::new(0) };
        let params = EvaluationContext::from_feature(Some(&far_feature)).with_canonical_tile_id(Some(&far_tile));
        assert_eq!(within.evaluate(&params), Ok(Value::Bool(false)));
        assert_eq!(far_feature.decodes.load(Ordering::Relaxed), 0);

        // Tile overlapping (10°E, 10°N) at z10 decodes and evaluates accurately.
        // x = floor((10 + 180) / 360 * 1024) = 540, y = floor((1 - asinh(tan(10°))/pi)/2 * 1024) = 483.
        let near_tile = CanonicalTileID::new(10, 540, 483);
        let near_feature =
            CountingPointFeature { geom: vec![vec![Point::new(4096, 4096)]].into(), decodes: AtomicUsize::new(0) };
        let params = EvaluationContext::from_feature(Some(&near_feature)).with_canonical_tile_id(Some(&near_tile));
        assert_eq!(within.evaluate(&params), Ok(Value::Bool(true)));
        assert_eq!(near_feature.decodes.load(Ordering::Relaxed), 1);

        // Antimeridian wrap: polygon spanning 178°..182°E must NOT falsely reject tile x=0 at z6.
        let wrap_doc = serde_json::json!(["within", {"type": "Polygon",
            "coordinates": [[[178.0, -5.0], [182.0, -5.0], [182.0, 5.0], [178.0, 5.0], [178.0, -5.0]]]}]);
        let wrap_within = ctx.parse_expression(&Convertible::from(&wrap_doc), None).expect("parses");
        let wrap_tile = CanonicalTileID::new(6, 0, 31); // 180°W..174.375°W, 0°..5.6°N
        let wrap_point = PointFeature(vec![vec![Point::new(1000, 6000)]].into());
        let wrap_params = EvaluationContext::from_feature(Some(&wrap_point)).with_canonical_tile_id(Some(&wrap_tile));
        assert_eq!(wrap_within.evaluate(&wrap_params), Ok(Value::Bool(true)));

        // Equality ignores cache state.
        let fresh = ctx.parse_expression(&Convertible::from(&document), None).expect("parses");
        assert_eq!(within, fresh);
    }
}
