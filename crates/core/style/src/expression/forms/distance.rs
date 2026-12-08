// Distances are in meters, measured with a cheap ruler at the latitude of
// the feature's first point.

use cheap_ruler::{CheapRuler, DistanceUnit};
#[cfg(not(target_family = "wasm"))]
use geojson::GeoJson;

#[cfg(not(target_family = "wasm"))]
use super::spatial::{BBox, Scalar, box_within_box, geojson_geometries, update_bbox};
use super::spatial::{BoundaryMode, point_within_polygon, segment_intersect_segment};
use crate::conversion::{Convertible, Error};
use crate::crs::WorldMapping;
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::{EvalResult, EvaluationContext, EvaluationError, Expr, Node};
#[cfg(target_family = "wasm")]
use crate::feature::geojson::ParsedGeoJson;
use crate::feature::{GeometryTileFeature, Value as FeatureValue, convert_geometry};
use crate::geometry::{FeatureType, Point, to_feature_type};
use crate::log_target;
use crate::tile_id::CanonicalTileID;

// The algorithms work on `geometry`'s points, in the shapes below: a polygon
// is its rings, the exterior first. `Geometry::from_geo` converts to them.
type LineString<T> = Vec<Point<T>>;
type MultiPoint<T> = Vec<Point<T>>;
type MultiLineString<T> = Vec<LineString<T>>;
type Polygon<T> = Vec<LineString<T>>;

/// A polygon's rings and, on native targets, where the distance algorithms
/// prune by it, their bounding box.
#[derive(Clone, Debug)]
struct BoundedPolygon {
    rings: Polygon<f64>,
    #[cfg(not(target_family = "wasm"))]
    bbox: BBox<f64>,
}

impl BoundedPolygon {
    fn new(rings: Polygon<f64>) -> Self {
        #[cfg(not(target_family = "wasm"))]
        let bbox = polygon_bbox(&rings);
        Self {
            rings,
            #[cfg(not(target_family = "wasm"))]
            bbox,
        }
    }
}

#[derive(Clone, Debug)]
enum Geometry<T> {
    Point(Point<T>),
    MultiPoint(MultiPoint<T>),
    LineString(LineString<T>),
    MultiLineString(MultiLineString<T>),
    Polygon(BoundedPolygon),
    MultiPolygon(Vec<BoundedPolygon>),
    /// A geometry collection, which has no distance.
    Collection,
}

fn convert_line(l: &geo_types::LineString<f64>) -> LineString<f64> {
    let mut out = Vec::with_capacity(l.0.len());
    for &c in &l.0 {
        out.push(Point::from(c));
    }
    out
}

fn convert_polygon(p: &geo_types::Polygon<f64>) -> BoundedPolygon {
    let mut rings = Vec::new();
    if !p.exterior().0.is_empty() || !p.interiors().is_empty() {
        rings.push(convert_line(p.exterior()));
    }
    for ring in p.interiors() {
        rings.push(convert_line(ring));
    }
    BoundedPolygon::new(rings)
}

impl Geometry<f64> {
    fn from_geo(geometry: &geo_types::Geometry<f64>) -> Self {
        match geometry {
            geo_types::Geometry::Point(p) => Geometry::Point(p.0.into()),
            geo_types::Geometry::MultiPoint(points) => {
                let mut out = Vec::with_capacity(points.0.len());
                for p in &points.0 {
                    out.push(p.0.into());
                }
                Geometry::MultiPoint(out)
            }
            geo_types::Geometry::Line(l) => Geometry::LineString(vec![l.start.into(), l.end.into()]),
            geo_types::Geometry::LineString(l) => Geometry::LineString(convert_line(l)),
            geo_types::Geometry::MultiLineString(lines) => {
                let mut out = Vec::with_capacity(lines.0.len());
                for l in &lines.0 {
                    out.push(convert_line(l));
                }
                Geometry::MultiLineString(out)
            }
            geo_types::Geometry::Polygon(p) => Geometry::Polygon(convert_polygon(p)),
            geo_types::Geometry::MultiPolygon(polygons) => {
                let mut out = Vec::with_capacity(polygons.0.len());
                for p in &polygons.0 {
                    out.push(convert_polygon(p));
                }
                Geometry::MultiPolygon(out)
            }
            geo_types::Geometry::Rect(r) => Geometry::Polygon(convert_polygon(&crate::geometry::rect_to_polygon(r))),
            geo_types::Geometry::Triangle(t) => {
                Geometry::Polygon(convert_polygon(&crate::geometry::triangle_to_polygon(t)))
            }
            geo_types::Geometry::GeometryCollection(_) => Geometry::Collection,
        }
    }
}

/// A cheap ruler in meters, over `geometry`'s points.
struct Ruler(CheapRuler<f64>);

impl Ruler {
    fn new(latitude: f64) -> Self {
        Ruler(CheapRuler::new(latitude, DistanceUnit::Meters))
    }

    fn distance(&self, a: Point<f64>, b: Point<f64>) -> f64 {
        self.0.distance(&(a.x, a.y).into(), &(b.x, b.y).into())
    }
}

#[cfg(not(target_family = "wasm"))]
const MIN_POINTS_SIZE: usize = 100;
#[cfg(not(target_family = "wasm"))]
const MIN_LINE_POINTS_SIZE: usize = 50;
const INFINITE_DISTANCE: f64 = f64::INFINITY;

/// Inclusive index range for a multipoint or linestring container.
#[cfg(not(target_family = "wasm"))]
type IndexRange = (usize, usize);

#[cfg(not(target_family = "wasm"))]
fn range_size(range: &IndexRange) -> usize {
    range.1 - range.0 + 1
}

#[cfg(not(target_family = "wasm"))]
fn is_range_safe(range: &IndexRange, threshold: usize) -> bool {
    let ret = range.1 >= range.0 && range.1 < threshold;
    if !ret {
        crate::log_error!(target: log_target::STYLE, "Index is out of range");
    }
    ret
}

#[cfg(not(target_family = "wasm"))]
fn split_range(range: &IndexRange, is_line: bool) -> (Option<IndexRange>, Option<IndexRange>) {
    if range.0 > range.1 {
        return (None, None);
    }
    let size = range_size(range);
    if is_line {
        if size == 2 {
            return (Some(*range), None);
        }
        let size1 = size / 2;
        (Some((range.0, range.0 + size1)), Some((range.0 + size1, range.1)))
    } else {
        if size == 1 {
            return (Some(*range), None);
        }
        let size1 = size / 2 - 1;
        (Some((range.0, range.0 + size1)), Some((range.0 + size1 + 1, range.1)))
    }
}

/// The bounding box of `points[range]` (a multipoint or a linestring).
#[cfg(not(target_family = "wasm"))]
fn range_bbox(points: &[Point<f64>], range: &IndexRange) -> BBox<f64> {
    if !is_range_safe(range, points.len()) {
        return f64::EMPTY_BBOX;
    }

    let mut bbox = f64::EMPTY_BBOX;
    for p in &points[range.0..=range.1] {
        update_bbox(&mut bbox, p);
    }
    bbox
}

#[cfg(not(target_family = "wasm"))]
fn polygon_bbox(polygon: &Polygon<f64>) -> BBox<f64> {
    let mut bbox = f64::EMPTY_BBOX;
    for p in polygon.iter().flatten() {
        update_bbox(&mut bbox, p);
    }
    bbox
}

fn is_multi_point_valid(points: &[Point<f64>]) -> bool {
    if points.is_empty() {
        crate::log_error!(target: log_target::STYLE, "Invalid MultiPoint with empty geometry points");
        return false;
    }
    true
}

fn is_line_string_valid(line: &[Point<f64>]) -> bool {
    if line.len() < 2 {
        crate::log_error!(target: log_target::STYLE, "Invalid LineString with fewer than 2 geometry points");
        return false;
    }
    true
}

fn is_polygon_valid(polygon: &Polygon<f64>) -> bool {
    if polygon.is_empty() {
        crate::log_error!(target: log_target::STYLE, "Invalid Polygon with empty rings");
        return false;
    }
    for ring in polygon {
        if ring.len() < 3 {
            crate::log_error!(target: log_target::STYLE, "Invalid Polygon with ring having fewer than 3 geometry points");
            return false;
        }
    }
    true
}

/// The distance between two bounding boxes: the ruler's distance from
/// `{0, 0}` to `{dx, dy}`, the gaps between them on each axis. Zero when
/// they overlap.
#[cfg(not(target_family = "wasm"))]
fn bbox_to_bbox_distance(bbox1: &BBox<f64>, bbox2: &BBox<f64>, ruler: &Ruler) -> Option<f64> {
    if *bbox1 == f64::EMPTY_BBOX || *bbox2 == f64::EMPTY_BBOX {
        return None;
    }
    let mut dx = 0.0;
    let mut dy = 0.0;
    // bbox1 in left side
    if bbox1[2] < bbox2[0] {
        dx = bbox2[0] - bbox1[2];
    }
    // bbox1 in right side
    if bbox1[0] > bbox2[2] {
        dx = bbox1[0] - bbox2[2];
    }
    // bbox1 in above side
    if bbox1[1] > bbox2[3] {
        dy = bbox1[1] - bbox2[3];
    }
    // bbox1 in down side
    if bbox1[3] < bbox2[1] {
        dy = bbox2[1] - bbox1[3];
    }
    Some(ruler.distance(Point::new(0.0, 0.0), Point::new(dx, dy)))
}

/// The distance from `point` to the nearest point of `line`, which has at
/// least two points.
fn point_to_line_distance(point: &Point<f64>, line: &[Point<f64>], ruler: &Ruler) -> f64 {
    // The nearest of the segments' nearest points is the one that
    // CheapRuler::point_on_line finds, and the minimum of their distances is
    // the distance to it, without building a geo_types line.
    let p = (point.x, point.y).into();
    let mut dist = INFINITE_DISTANCE;
    for s in line.windows(2) {
        dist = dist.min(ruler.0.point_to_segment_distance(&p, &(s[0].x, s[0].y).into(), &(s[1].x, s[1].y).into()));
    }
    dist
}

/// Precondition: the two segments don't intersect.
fn segment_to_segment_distance(
    p1: &Point<f64>,
    p2: &Point<f64>,
    q1: &Point<f64>,
    q2: &Point<f64>,
    ruler: &Ruler,
) -> f64 {
    let q = [*q1, *q2];
    let p = [*p1, *p2];
    let dist1 = point_to_line_distance(p1, &q, ruler).min(point_to_line_distance(p2, &q, ruler));
    let dist2 = point_to_line_distance(q1, &p, ruler).min(point_to_line_distance(q2, &p, ruler));
    dist1.min(dist2)
}

fn line_to_line_slice_distance(line1: &[Point<f64>], line2: &[Point<f64>], ruler: &Ruler) -> f64 {
    let mut dist = INFINITE_DISTANCE;
    for p in line1.windows(2) {
        for q in line2.windows(2) {
            if segment_intersect_segment(&p[0], &p[1], &q[0], &q[1]) {
                return 0.0;
            }
            dist = dist.min(segment_to_segment_distance(&p[0], &p[1], &q[0], &q[1], ruler));
        }
    }
    dist
}

#[cfg(not(target_family = "wasm"))]
fn line_to_line_range_distance(
    line1: &[Point<f64>],
    range1: &IndexRange,
    line2: &[Point<f64>],
    range2: &IndexRange,
    ruler: &Ruler,
) -> Option<f64> {
    if !is_range_safe(range1, line1.len()) || !is_range_safe(range2, line2.len()) {
        return None;
    }
    Some(line_to_line_slice_distance(&line1[range1.0..=range1.1], &line2[range2.0..=range2.1], ruler))
}

fn points_to_points_slice_distance(points1: &[Point<f64>], points2: &[Point<f64>], ruler: &Ruler) -> f64 {
    let mut dist = INFINITE_DISTANCE;
    for p in points1 {
        for q in points2 {
            dist = dist.min(ruler.distance(*p, *q));
            if dist == 0.0 {
                return 0.0;
            }
        }
    }
    dist
}

#[cfg(not(target_family = "wasm"))]
fn points_to_points_range_distance(
    points1: &[Point<f64>],
    range1: &IndexRange,
    points2: &[Point<f64>],
    range2: &IndexRange,
    ruler: &Ruler,
) -> Option<f64> {
    if !is_range_safe(range1, points1.len()) || !is_range_safe(range2, points2.len()) {
        return None;
    }
    Some(points_to_points_slice_distance(&points1[range1.0..=range1.1], &points2[range2.0..=range2.1], ruler))
}

fn point_to_polygon_distance(point: &Point<f64>, polygon: &Polygon<f64>, ruler: &Ruler) -> f64 {
    if point_within_polygon(point, polygon, BoundaryMode::Inside) {
        return 0.0;
    }
    let mut dist = INFINITE_DISTANCE;
    for ring in polygon {
        if let (Some(front), Some(back)) = (ring.first(), ring.last())
            && front != back
        {
            dist = dist.min(point_to_line_distance(point, &[*back, *front], ruler));
            if dist == 0.0 {
                return dist;
            }
        }
        dist = dist.min(point_to_line_distance(point, ring, ruler));
        if dist == 0.0 {
            return dist;
        }
    }
    dist
}

fn segment_to_polygon_edges_distance(p1: &Point<f64>, p2: &Point<f64>, polygon: &Polygon<f64>, ruler: &Ruler) -> f64 {
    let mut dist = INFINITE_DISTANCE;
    for ring in polygon {
        let len = ring.len();
        for i in 0..len {
            let q1 = &ring[if i == 0 { len - 1 } else { i - 1 }];
            let q2 = &ring[i];
            if segment_intersect_segment(p1, p2, q1, q2) {
                return 0.0;
            }
            dist = dist.min(segment_to_segment_distance(p1, p2, q1, q2, ruler));
        }
    }
    dist
}

fn line_to_polygon_slice_distance(line: &[Point<f64>], polygon: &Polygon<f64>, ruler: &Ruler) -> f64 {
    if line.iter().any(|p| point_within_polygon(p, polygon, BoundaryMode::Inside)) {
        return 0.0;
    }

    let mut dist = INFINITE_DISTANCE;
    for p in line.windows(2) {
        dist = dist.min(segment_to_polygon_edges_distance(&p[0], &p[1], polygon, ruler));
        if dist == 0.0 {
            return 0.0;
        }
    }
    dist
}

#[cfg(not(target_family = "wasm"))]
fn line_to_polygon_range_distance(
    line: &[Point<f64>],
    range: &IndexRange,
    polygon: &Polygon<f64>,
    ruler: &Ruler,
) -> Option<f64> {
    if !is_range_safe(range, line.len()) {
        return None;
    }
    Some(line_to_polygon_slice_distance(&line[range.0..=range.1], polygon, ruler))
}

fn polygon_has_point_in(poly1: &Polygon<f64>, poly2: &Polygon<f64>) -> bool {
    for ring in poly1 {
        for p in ring {
            if point_within_polygon(p, poly2, BoundaryMode::Inside) {
                return true;
            }
        }
    }
    false
}

#[cfg(target_family = "wasm")]
#[inline(never)]
fn polygon_to_polygon_distance(polygon1: &BoundedPolygon, polygon2: &BoundedPolygon, ruler: &Ruler) -> f64 {
    let (polygon1, polygon2) = (&polygon1.rings, &polygon2.rings);
    if polygon_has_point_in(polygon1, polygon2) || polygon_has_point_in(polygon2, polygon1) {
        return 0.0;
    }

    let mut dist = INFINITE_DISTANCE;
    for ring1 in polygon1 {
        let len = ring1.len();
        for i in 0..len {
            let p1 = &ring1[if i == 0 { len - 1 } else { i - 1 }];
            let p2 = &ring1[i];
            dist = dist.min(segment_to_polygon_edges_distance(p1, p2, polygon2, ruler));
            if dist == 0.0 {
                return 0.0;
            }
        }
    }
    dist
}

#[cfg(not(target_family = "wasm"))]
fn polygon_to_polygon_distance(
    polygon1: &BoundedPolygon,
    polygon2: &BoundedPolygon,
    ruler: &Ruler,
    current_mini_dist: f64,
) -> Option<f64> {
    let bbox_dist = bbox_to_bbox_distance(&polygon1.bbox, &polygon2.bbox, ruler)?;
    if current_mini_dist != INFINITE_DISTANCE && bbox_dist >= current_mini_dist {
        return Some(current_mini_dist);
    }
    // Polygons whose bounding boxes are apart can't overlap or cross.
    let overlapping = bbox_dist == 0.0;
    if overlapping {
        if box_within_box(&polygon1.bbox, &polygon2.bbox) {
            if polygon_has_point_in(&polygon1.rings, &polygon2.rings) {
                return Some(0.0);
            }
        } else if polygon_has_point_in(&polygon2.rings, &polygon1.rings) {
            return Some(0.0);
        }
    }

    let mut dist = current_mini_dist;
    for ring1 in &polygon1.rings {
        let len = ring1.len();
        for i in 0..len {
            let p1 = &ring1[if i == 0 { len - 1 } else { i - 1 }];
            let p2 = &ring1[i];
            dist = dist.min(segment_to_polygon_edges_distance(p1, p2, &polygon2.rings, ruler));
            if dist == 0.0 {
                return Some(0.0);
            }
        }
    }
    Some(dist)
}

// Divide and conquer: O(n log n), against O(n²) by brute force. The ranges
// index into the geometries rather than copying them. On wasm32, use the
// direct loops to save binary size.

/// Distance from a point set (`is_line == false`) or line (`is_line == true`)
/// to a polygon. Precondition: both inputs are valid.
#[cfg(target_family = "wasm")]
#[inline(never)]
fn geom_to_polygon_distance(
    pts: &[Point<f64>],
    is_line: bool,
    polygon: &BoundedPolygon,
    ruler: &Ruler,
    current_mini_dist: f64,
) -> f64 {
    let polygon = &polygon.rings;
    if is_line {
        return current_mini_dist.min(line_to_polygon_slice_distance(pts, polygon, ruler));
    }
    let mut dist = current_mini_dist;
    for p in pts {
        dist = dist.min(point_to_polygon_distance(p, polygon, ruler));
        if dist == 0.0 {
            return 0.0;
        }
    }
    dist
}

/// Divide-and-conquer distance from a point set (`is_line == false`) or line
/// (`is_line == true`) to a polygon. Precondition: both inputs are valid.
#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn geom_to_polygon_distance(
    pts: &[Point<f64>],
    is_line: bool,
    polygon: &BoundedPolygon,
    ruler: &Ruler,
    current_mini_dist: f64,
) -> Option<f64> {
    let poly_bbox = polygon.bbox;
    let polygon = &polygon.rings;
    let mut mini_dist = ruler.distance(pts[0], polygon[0][0]).min(current_mini_dist);
    if mini_dist == 0.0 {
        return Some(mini_dist);
    }

    let mut stack = vec![(0.0, (0, pts.len() - 1))];
    while let Some((dist, range)) = stack.pop() {
        if dist >= mini_dist {
            continue;
        }

        if range_size(&range) <= MIN_LINE_POINTS_SIZE {
            let temp_dist = if is_line {
                line_to_polygon_range_distance(pts, &range, polygon, ruler)?
            } else {
                if !is_range_safe(&range, pts.len()) {
                    crate::log_error!(target: log_target::STYLE, "Index is out of range");
                    return None;
                }
                let mut d = mini_dist;
                for p in &pts[range.0..=range.1] {
                    d = d.min(point_to_polygon_distance(p, polygon, ruler));
                    if d == 0.0 {
                        return Some(0.0);
                    }
                }
                d
            };
            if temp_dist == 0.0 {
                return Some(0.0);
            }
            mini_dist = mini_dist.min(temp_dist);
        } else {
            for range_a in <[_; 2]>::from(split_range(&range, is_line)).into_iter().flatten() {
                let temp_dist = bbox_to_bbox_distance(&range_bbox(pts, &range_a), &poly_bbox, ruler)?;
                if temp_dist < mini_dist {
                    stack.push((temp_dist, range_a));
                }
            }
        }
    }
    Some(mini_dist)
}

/// Distance between two point sets or lines.
/// Precondition: both inputs are valid, and `(a_line, b_line)` is not `(true, false)`.
#[cfg(target_family = "wasm")]
#[inline(never)]
fn geom_to_geom_distance(
    a: &[Point<f64>],
    a_line: bool,
    b: &[Point<f64>],
    b_line: bool,
    ruler: &Ruler,
    current_mini_dist: f64,
) -> f64 {
    let dist = match (a_line, b_line) {
        (true, true) => line_to_line_slice_distance(a, b, ruler),
        (false, false) => points_to_points_slice_distance(a, b, ruler),
        _ => {
            let mut d = current_mini_dist;
            for p in a {
                d = d.min(point_to_line_distance(p, b, ruler));
                if d == 0.0 {
                    return 0.0;
                }
            }
            d
        }
    };
    current_mini_dist.min(dist)
}

/// Divide-and-conquer distance between two point sets or lines.
/// Precondition: both inputs are valid, and `(a_line, b_line)` is not `(true, false)`.
#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn geom_to_geom_distance(
    a: &[Point<f64>],
    a_line: bool,
    b: &[Point<f64>],
    b_line: bool,
    ruler: &Ruler,
    current_mini_dist: f64,
) -> Option<f64> {
    let mut mini_dist = current_mini_dist.min(ruler.distance(a[0], b[0]));
    if mini_dist == 0.0 {
        return Some(mini_dist);
    }

    let min_a = if a_line { MIN_LINE_POINTS_SIZE } else { MIN_POINTS_SIZE };
    let min_b = if b_line { MIN_LINE_POINTS_SIZE } else { MIN_POINTS_SIZE };

    let mut stack = vec![(0.0, (0, a.len() - 1), (0, b.len() - 1))];
    while let Some((dist, range_a, range_b)) = stack.pop() {
        if dist >= mini_dist {
            continue;
        }

        if range_size(&range_a) <= min_a && range_size(&range_b) <= min_b {
            let temp_dist = match (a_line, b_line) {
                (true, true) => line_to_line_range_distance(a, &range_a, b, &range_b, ruler)?,
                (false, false) => points_to_points_range_distance(a, &range_a, b, &range_b, ruler)?,
                _ => {
                    if !is_range_safe(&range_a, a.len()) || !is_range_safe(&range_b, b.len()) {
                        crate::log_error!(target: log_target::STYLE, "Index is out of range");
                        return None;
                    }
                    let sub_line = &b[range_b.0..=range_b.1];
                    let mut d = mini_dist;
                    for p in &a[range_a.0..=range_a.1] {
                        d = d.min(point_to_line_distance(p, sub_line, ruler));
                        if d == 0.0 {
                            return Some(0.0);
                        }
                    }
                    d
                }
            };
            if temp_dist == 0.0 {
                return Some(0.0);
            }
            mini_dist = mini_dist.min(temp_dist);
        } else {
            let a_halves = <[_; 2]>::from(split_range(&range_a, a_line));
            let b_halves = <[_; 2]>::from(split_range(&range_b, b_line));
            for range1 in a_halves.into_iter().flatten() {
                let bb1 = range_bbox(a, &range1);
                for range2 in b_halves.into_iter().flatten() {
                    let temp_dist = bbox_to_bbox_distance(&bb1, &range_bbox(b, &range2), ruler)?;
                    if temp_dist < mini_dist {
                        stack.push((temp_dist, range1, range2));
                    }
                }
            }
        }
    }
    Some(mini_dist)
}

#[derive(Clone, Copy)]
enum Atom<'a> {
    Points(&'a [Point<f64>]),
    Line(&'a [Point<f64>]),
    Polygon(&'a BoundedPolygon),
}

impl Atom<'_> {
    fn is_valid(self) -> bool {
        match self {
            Atom::Points(p) => is_multi_point_valid(p),
            Atom::Line(l) => is_line_string_valid(l),
            Atom::Polygon(poly) => is_polygon_valid(&poly.rings),
        }
    }

    fn first_y(self) -> Option<f64> {
        match self {
            Atom::Points(p) | Atom::Line(p) => p.first().map(|pt| pt.y),
            Atom::Polygon(poly) => poly.rings.first().and_then(|ring| ring.first()).map(|pt| pt.y),
        }
    }
}

fn each_atom<'a>(geo: &'a Geometry<f64>, f: &mut dyn FnMut(Atom<'a>) -> Option<bool>) -> Option<()> {
    match geo {
        Geometry::Point(p) => {
            f(Atom::Points(std::slice::from_ref(p)))?;
            Some(())
        }
        Geometry::MultiPoint(pts) => {
            let a = Atom::Points(pts);
            if !a.is_valid() {
                return None;
            }
            f(a)?;
            Some(())
        }
        Geometry::LineString(line) => {
            let a = Atom::Line(line);
            if !a.is_valid() {
                return None;
            }
            f(a)?;
            Some(())
        }
        Geometry::MultiLineString(lines) => {
            for line in lines {
                if !is_line_string_valid(line) {
                    return None;
                }
            }
            for line in lines {
                if f(Atom::Line(line))? {
                    return Some(());
                }
            }
            Some(())
        }
        Geometry::Polygon(poly) => {
            let a = Atom::Polygon(poly);
            if !a.is_valid() {
                return None;
            }
            f(a)?;
            Some(())
        }
        Geometry::MultiPolygon(polys) => {
            for poly in polys {
                if !is_polygon_valid(&poly.rings) {
                    return None;
                }
                if f(Atom::Polygon(poly))? {
                    return Some(());
                }
            }
            Some(())
        }
        Geometry::Collection => None,
    }
}

#[cfg(target_family = "wasm")]
fn atom_to_atom_distance(a: Atom<'_>, b: Atom<'_>, ruler: &Ruler, best: f64) -> f64 {
    match (a, b) {
        (Atom::Points(p1), Atom::Points(p2)) => geom_to_geom_distance(p1, false, p2, false, ruler, best),
        (Atom::Points(p), Atom::Line(l)) | (Atom::Line(l), Atom::Points(p)) => {
            geom_to_geom_distance(p, false, l, true, ruler, best)
        }
        (Atom::Line(l1), Atom::Line(l2)) => geom_to_geom_distance(l1, true, l2, true, ruler, best),
        (Atom::Points(p), Atom::Polygon(poly)) | (Atom::Polygon(poly), Atom::Points(p)) => {
            geom_to_polygon_distance(p, false, poly, ruler, best)
        }
        (Atom::Line(l), Atom::Polygon(poly)) | (Atom::Polygon(poly), Atom::Line(l)) => {
            geom_to_polygon_distance(l, true, poly, ruler, best)
        }
        (Atom::Polygon(p1), Atom::Polygon(p2)) => polygon_to_polygon_distance(p1, p2, ruler),
    }
}

#[cfg(not(target_family = "wasm"))]
fn atom_to_atom_distance(a: Atom<'_>, b: Atom<'_>, ruler: &Ruler, best: f64) -> Option<f64> {
    match (a, b) {
        (Atom::Points(p1), Atom::Points(p2)) => geom_to_geom_distance(p1, false, p2, false, ruler, best),
        (Atom::Points(p), Atom::Line(l)) | (Atom::Line(l), Atom::Points(p)) => {
            geom_to_geom_distance(p, false, l, true, ruler, best)
        }
        (Atom::Line(l1), Atom::Line(l2)) => geom_to_geom_distance(l1, true, l2, true, ruler, best),
        (Atom::Points(p), Atom::Polygon(poly)) | (Atom::Polygon(poly), Atom::Points(p)) => {
            geom_to_polygon_distance(p, false, poly, ruler, best)
        }
        (Atom::Line(l), Atom::Polygon(poly)) | (Atom::Polygon(poly), Atom::Line(l)) => {
            geom_to_polygon_distance(l, true, poly, ruler, best)
        }
        (Atom::Polygon(p1), Atom::Polygon(p2)) => polygon_to_polygon_distance(p1, p2, ruler, best),
    }
}

/// The distance from `a` to `geo_set`, or `current_mini_dist` if that's
/// nearer; `None` when either is invalid.
fn atom_to_geometry_distance(a: Atom<'_>, geo_set: &Geometry<f64>, current_mini_dist: f64) -> Option<f64> {
    if !a.is_valid() {
        return None;
    }
    let ruler = Ruler::new(a.first_y()?);
    let mut dist = current_mini_dist;
    // Seed with a cheap vertex-to-vertex upper bound so distant polygons skip
    // exact edge checks.
    #[cfg(not(target_family = "wasm"))]
    if let (Atom::Polygon(polygon), Geometry::MultiPolygon(polygons)) = (a, geo_set) {
        let first = polygon.rings[0][0];
        for polygon1 in polygons {
            if !is_polygon_valid(&polygon1.rings) {
                return None;
            }
            dist = dist.min(ruler.distance(first, polygon1.rings[0][0]));
            if dist == 0.0 {
                return Some(0.0);
            }
        }
    }
    each_atom(geo_set, &mut |b| {
        #[cfg(target_family = "wasm")]
        let d = atom_to_atom_distance(a, b, &ruler, dist);
        #[cfg(not(target_family = "wasm"))]
        let d = atom_to_atom_distance(a, b, &ruler, dist)?;
        dist = dist.min(d);
        Some(dist == 0.0)
    })?;
    Some(dist)
}

#[cfg(test)]
fn seq_to_geometry_distance(pts: &[Point<f64>], is_line: bool, geo_set: &Geometry<f64>) -> Option<f64> {
    atom_to_geometry_distance(if is_line { Atom::Line(pts) } else { Atom::Points(pts) }, geo_set, INFINITE_DISTANCE)
}

#[cfg(test)]
fn polygon_to_geometry_distance(
    polygon: &BoundedPolygon,
    geo_set: &Geometry<f64>,
    current_mini_dist: f64,
) -> Option<f64> {
    atom_to_geometry_distance(Atom::Polygon(polygon), geo_set, current_mini_dist)
}

/// The distance from the feature, in `canonical` of the world square of
/// `world`, to the nearest of `geo_sets`; None when the feature's geometry
/// or one of theirs is invalid. Fails for a feature geometry that can't be
/// decoded, and with the error of `convert_geometry` for a point feature
/// without rings.
fn calculate_distance(
    feature: &dyn GeometryTileFeature,
    canonical: &CanonicalTileID,
    world: &WorldMapping,
    geo_sets: &[Geometry<f64>],
) -> Result<Option<f64>, EvaluationError> {
    let geometries = feature.geometries().map_err(|e| {
        let _ = &e;
        EvaluationError::new(crate::error::diag_owned!("invalid geometry", "{e}"))
    })?;
    let geometry = convert_geometry(feature.feature_type(), &geometries, canonical, world).map_err(|e| {
        let _ = &e;
        EvaluationError::new(crate::error::diag_owned!("invalid geometry", "{e}"))
    })?;
    let geometry = Geometry::from_geo(&geometry);
    let mut dist = INFINITE_DISTANCE;
    for geo_set in geo_sets {
        let Some(temp_dist) = geometry_to_geometry_distance(&geometry, geo_set, dist) else {
            return Ok(None);
        };
        if temp_dist == 0.0 {
            return Ok(Some(temp_dist));
        }
        dist = dist.min(temp_dist);
    }
    Ok(Some(dist))
}

/// The distance from `geometry` to `geo_set`, or `current_mini_dist` if
/// that's nearer; `None` when either is invalid.
fn geometry_to_geometry_distance(
    geometry: &Geometry<f64>,
    geo_set: &Geometry<f64>,
    current_mini_dist: f64,
) -> Option<f64> {
    let mut dist = current_mini_dist;
    each_atom(geometry, &mut |a| {
        let temp_dist = atom_to_geometry_distance(a, geo_set, dist)?;
        dist = dist.min(temp_dist);
        Some(dist == 0.0)
    })?;
    Some(dist)
}

#[cfg(not(target_family = "wasm"))]
type DistanceGeoJson = GeoJson;
#[cfg(target_family = "wasm")]
type DistanceGeoJson = ParsedGeoJson;

fn parse_value(value: &Convertible<'_>, ctx: &mut ParsingContext) -> Option<(DistanceGeoJson, FeatureValue)> {
    if value.is_array() {
        // object value, quoted with ["distance", GeoJSONObj]
        let length = value.array_length();
        if length != 2 {
            ctx.error(crate::error::diag!(
                "invalid argument count",
                "'distance' expression requires one argument, but found {} instead.",
                length - 1
            ));
            return None;
        }

        // Parse geometry info
        let argument = value.array_member(1);
        if argument.is_object() {
            let mut error = Error::default();
            #[cfg(not(target_family = "wasm"))]
            let geojson = argument.to_geojson(&mut error);
            #[cfg(target_family = "wasm")]
            let geojson = argument.to_parsed_geojson(&mut error);
            if let Some(geojson) = geojson
                && error.message.is_empty()
            {
                return Some((geojson, crate::property::function::owned(&argument)));
            }
            ctx.error(error.message);
        }
    }
    ctx.error_str("'distance' expression needs to be an array with format [\"distance\", GeoJSONObj].");
    None
}

const NO_SUPPORTED_GEOMETRY: &str = crate::error::diag_str!(
    "invalid distance",
    "'distance' expression requires valid geojson that contains Point/LineString/Polygon geometries."
);

/// The distance in meters from the feature to the nearest of a GeoJSON
/// value's geometries.
#[derive(Clone)]
pub(crate) struct Distance {
    geojson_source: FeatureValue,
    geometries: Vec<Geometry<f64>>,
}

impl PartialEq for Distance {
    fn eq(&self, other: &Self) -> bool {
        self.geojson_source == other.geojson_source
    }
}

impl TryFrom<FeatureValue> for Distance {
    type Error = String;

    fn try_from(value: FeatureValue) -> Result<Self, String> {
        let mut ctx = ParsingContext::without_functions();
        parse_value(&Convertible::from(&value), &mut ctx)
            .and_then(|(geojson, source)| Distance::from_source(&geojson, source, &mut ctx))
            .ok_or_else(|| ctx.combined_errors())
    }
}

impl From<Distance> for FeatureValue {
    fn from(distance: Distance) -> Self {
        FeatureValue::Array(vec![FeatureValue::String("distance".to_owned()), distance.geojson_source])
    }
}

impl Distance {
    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        let (geojson, source) = parse_value(value, ctx)?;
        Distance::from_source(&geojson, source, ctx).map(|distance| Expr::new(Node::Distance(Box::new(distance))))
    }

    /// The `distance` to every Point, `LineString` and Polygon geometry (or a
    /// multi- one) in a GeoJSON value, skipping its other geometries. One
    /// without such a geometry, or with an invalid geometry, is an error.
    fn from_source(
        geojson: &DistanceGeoJson,
        geojson_source: FeatureValue,
        ctx: &mut ParsingContext,
    ) -> Option<Distance> {
        let mut geometries = Vec::new();
        #[cfg(not(target_family = "wasm"))]
        for geometry in geojson_geometries(geojson) {
            match crate::feature::geojson::geometry_ref(geometry) {
                Ok(geometry)
                    if matches!(
                        to_feature_type(Some(&geometry)),
                        FeatureType::Point | FeatureType::LineString | FeatureType::Polygon
                    ) =>
                {
                    geometries.push(Geometry::from_geo(&geometry));
                }
                Ok(_) => {}
                Err(e) => {
                    ctx.error(crate::feature::geojson::format_error(&e));
                    return None;
                }
            }
        }
        #[cfg(target_family = "wasm")]
        for geometry in geojson.geometries() {
            if matches!(
                to_feature_type(Some(geometry)),
                FeatureType::Point | FeatureType::LineString | FeatureType::Polygon
            ) {
                geometries.push(Geometry::from_geo(geometry));
            }
        }
        if geometries.is_empty() {
            ctx.error_str(NO_SUPPORTED_GEOMETRY);
            return None;
        }
        Some(Distance { geojson_source, geometries })
    }
}

impl Distance {
    pub(crate) fn eval_num(&self, params: &EvaluationContext<'_>) -> EvalResult<f64> {
        let (Some(feature), Some(canonical)) = (params.feature, params.canonical) else {
            return Err(EvaluationError::new(crate::error::diag_str!(
                "invalid feature",
                "distance expression requires valid feature and canonical information."
            )));
        };
        let geometry_type = feature.feature_type();
        if matches!(geometry_type, FeatureType::Point | FeatureType::LineString | FeatureType::Polygon)
            && let Some(distance) = calculate_distance(feature, canonical, params.world(), &self.geometries)?
        {
            debug_assert!(distance >= 0.0);
            return Ok(distance);
        }
        Err(EvaluationError::new(crate::error::diag_str!(
            "invalid geometry",
            "distance expression currently only evaluates valid Point/LineString/Polygon geometries."
        )))
    }

    /// The GeoJSON, as a style value.
    pub(crate) fn source_value(&self) -> FeatureValue {
        self.geojson_source.clone()
    }
}

#[cfg(test)]
fn points_to_geometry_distance(points: &[Point<f64>], geo_set: &Geometry<f64>) -> Option<f64> {
    seq_to_geometry_distance(points, false, geo_set)
}

#[cfg(test)]
fn line_to_geometry_distance(line: &[Point<f64>], geo_set: &Geometry<f64>) -> Option<f64> {
    seq_to_geometry_distance(line, true, geo_set)
}

#[cfg(test)]
fn points_to_polygon_distance(
    points: &[Point<f64>],
    polygon: &BoundedPolygon,
    ruler: &Ruler,
    current_mini_dist: f64,
) -> Option<f64> {
    geom_to_polygon_distance(points, false, polygon, ruler, current_mini_dist)
}

#[cfg(test)]
fn line_to_polygon_distance(
    line: &[Point<f64>],
    polygon: &BoundedPolygon,
    ruler: &Ruler,
    current_mini_dist: f64,
) -> Option<f64> {
    geom_to_polygon_distance(line, true, polygon, ruler, current_mini_dist)
}

#[cfg(test)]
fn points_to_points_distance(point_set1: &[Point<f64>], point_set2: &[Point<f64>], ruler: &Ruler) -> Option<f64> {
    geom_to_geom_distance(point_set1, false, point_set2, false, ruler, INFINITE_DISTANCE)
}

#[cfg(test)]
fn points_to_line_distance(
    points: &[Point<f64>],
    line: &[Point<f64>],
    ruler: &Ruler,
    current_mini_dist: f64,
) -> Option<f64> {
    geom_to_geom_distance(points, false, line, true, ruler, current_mini_dist)
}

#[cfg(test)]
fn line_to_line_distance(
    line1: &[Point<f64>],
    line2: &[Point<f64>],
    ruler: &Ruler,
    current_mini_dist: f64,
) -> Option<f64> {
    geom_to_geom_distance(line1, true, line2, true, ruler, current_mini_dist)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use approx::assert_relative_eq;

    use super::*;
    use crate::expression::parse::create_expression_from_str;
    use crate::expression::value::Value;
    use crate::expression::{EvaluationResult, Functions};
    use crate::feature::{
        GeometryCollection, GeometryCoordinate, Identifier, Value as FeatureValue, convert_geometry_to_tile,
    };

    struct Feature {
        kind: FeatureType,
        geometry: GeometryCollection,
    }

    impl GeometryTileFeature for Feature {
        fn feature_type(&self) -> FeatureType {
            self.kind
        }

        fn value_ref(&self, _key: &str) -> Option<crate::feature::ValueRef<'_>> {
            None
        }

        fn id(&self) -> Identifier {
            Identifier::Null
        }

        fn geometries(&self) -> Result<Cow<'_, GeometryCollection>, crate::error::Error> {
            Ok(Cow::Borrowed(&self.geometry))
        }
    }

    const CANONICAL: CanonicalTileID = CanonicalTileID { z: 15, x: 18653, y: 9484 };

    fn evaluate(expression: &str, feature: &Feature) -> EvaluationResult {
        let expression = create_expression_from_str(expression, &Functions::with_builtins())
            .unwrap_or_else(|| panic!("{expression} fails to parse"));
        expression.evaluate(&EvaluationContext::from_feature(Some(feature)).with_canonical_tile_id(Some(&CANONICAL)))
    }

    fn parse_errors(expression: &str) -> Vec<String> {
        let document: serde_json::Value = serde_json::from_str(expression).expect("test JSON");
        let mut ctx = ParsingContext::new(&Functions::with_builtins());
        let parsed = ctx.parse_expression(&Convertible::from(&document), None);
        assert!(parsed.is_none(), "{expression} parsed");
        ctx.errors().into_iter().map(|e| e.message).collect()
    }

    fn tile_feature(kind: FeatureType, rings: Vec<Vec<(i16, i16)>>) -> Feature {
        let rings: Vec<Vec<GeometryCoordinate>> =
            rings.into_iter().map(|ring| ring.into_iter().map(|(x, y)| Point::new(x, y)).collect()).collect();
        Feature { kind, geometry: GeometryCollection::from(rings) }
    }

    /// Malformed GeoJSON fails to parse with an error, never a panic.
    #[test]
    fn malformed_argument_is_a_parse_error() {
        let point = r#"{"type": "Point", "coordinates": [0, 0]}"#;
        for expression in [
            r#"["distance"]"#.to_owned(),
            format!(r#"["distance", {point}, {point}]"#),
            r#"["distance", 1]"#.to_owned(),
            r#"["distance", "Point"]"#.to_owned(),
            r#"["distance", {}]"#.to_owned(),
            r#"["distance", {"type": "Point"}]"#.to_owned(),
            r#"["distance", {"type": "Point", "coordinates": "here"}]"#.to_owned(),
            r#"["distance", {"type": "Unknown", "coordinates": [0, 0]}]"#.to_owned(),
            r#"["distance", {"type": "GeometryCollection", "geometries": [{"type": "Point", "coordinates": [0, 0]}]}]"#
                .to_owned(),
            r#"["distance", {"type": "Feature", "properties": {}, "geometry": {"type": "GeometryCollection", "geometries": []}}]"#.to_owned(),
        ] {
            let errors = parse_errors(&expression);
            assert!(!errors.is_empty(), "{expression}");
        }
        let errors = parse_errors(r#"["distance", {"type": "FeatureCollection", "features": []}]"#);
        assert_eq!(errors, [NO_SUPPORTED_GEOMETRY]);
    }

    /// A collection's distance is to its nearest supported geometry, wherever
    /// it lies in the collection.
    #[test]
    fn distance_to_a_collection_is_to_its_nearest_geometry() {
        let near = r#"{"type": "Point", "coordinates": [24.93, 60.17]}"#;
        let far = r#"{"type": "LineString", "coordinates": [[25.0, 60.0], [25.1, 60.0]]}"#;
        let skipped = r#"{"type": "GeometryCollection", "geometries": []}"#;
        let feature = tile_feature(FeatureType::Point, vec![vec![(10, 10)]]);
        let Ok(Value::Number(to_near)) = evaluate(&format!(r#"["distance", {near}]"#), &feature) else {
            panic!("distance to the near point");
        };
        let Ok(Value::Number(to_far)) = evaluate(&format!(r#"["distance", {far}]"#), &feature) else {
            panic!("distance to the far line");
        };
        assert!(to_near < to_far, "{to_near} >= {to_far}");
        let feature_of =
            |geometry: &str| format!(r#"{{"type": "Feature", "properties": {{}}, "geometry": {geometry}}}"#);
        for features in [[skipped, far, near], [near, skipped, far]] {
            let features = features.map(feature_of).join(", ");
            let expression = format!(r#"["distance", {{"type": "FeatureCollection", "features": [{features}]}}]"#);
            assert_eq!(evaluate(&expression, &feature), Ok(Value::Number(to_near)), "{expression}");
        }
    }

    /// Degenerate geometries on either side give an evaluation error, never a
    /// panic.
    #[test]
    fn degenerate_geometry_is_an_evaluation_error() {
        let point = r#"["distance", {"type": "Point", "coordinates": [24.93, 60.17]}]"#;
        let short_line = r#"["distance", {"type": "LineString", "coordinates": [[24.93, 60.17]]}]"#;
        // `geo_types` closes rings, so a ring needs a single position to stay
        // shorter than the three the algorithms need.
        let short_ring = r#"["distance", {"type": "Polygon", "coordinates": [[[24.93, 60.17]]]}]"#;
        let no_rings = r#"["distance", {"type": "Polygon", "coordinates": []}]"#;
        let empty_points = r#"["distance", {"type": "MultiPoint", "coordinates": []}]"#;
        let good_point = tile_feature(FeatureType::Point, vec![vec![(10, 10)]]);
        for expression in [short_line, short_ring, no_rings, empty_points] {
            let document: serde_json::Value = serde_json::from_str(expression).expect("test JSON");
            let mut ctx = ParsingContext::new(&Functions::with_builtins());
            match ctx.parse_expression(&Convertible::from(&document), None) {
                Some(parsed) => {
                    let params =
                        EvaluationContext::from_feature(Some(&good_point)).with_canonical_tile_id(Some(&CANONICAL));
                    assert!(parsed.evaluate(&params).is_err(), "{expression}");
                }
                None => assert!(ctx.has_errors(), "{expression}"),
            }
        }

        let features = [
            tile_feature(FeatureType::Point, vec![]),
            tile_feature(FeatureType::Point, vec![vec![]]),
            tile_feature(FeatureType::LineString, vec![vec![(10, 10)]]),
            tile_feature(FeatureType::LineString, vec![vec![(10, 10), (20, 20)], vec![]]),
            tile_feature(FeatureType::Unknown, vec![vec![(10, 10)]]),
        ];
        for feature in &features {
            assert!(evaluate(point, feature).is_err(), "{:?}", feature.geometry);
        }

        let expression = create_expression_from_str(point, &Functions::with_builtins()).expect("expression parses");
        assert!(expression.evaluate(&EvaluationContext::from_feature(Some(&good_point))).is_err());
        assert!(expression.evaluate(&EvaluationContext::default()).is_err());
    }

    #[test]
    fn serializes_its_geojson() {
        let expression = r#"["distance", {"type": "LineString", "coordinates": [[0, 0], [0, 5], [5, 5]]}]"#;
        let parsed = create_expression_from_str(expression, &Functions::with_builtins()).expect("expression parses");
        let FeatureValue::Array(serialized) = parsed.serialize() else {
            panic!("not an array");
        };
        assert_eq!(serialized[0], FeatureValue::String("distance".to_owned()));
        let FeatureValue::Object(geojson) = &serialized[1] else {
            panic!("not an object");
        };
        assert_eq!(geojson.get("type"), Some(&FeatureValue::String("LineString".to_owned())));
    }

    /// Pseudo-random points around Helsinki, deterministic.
    fn points(count: usize, seed: u64, x0: f64) -> Vec<Point<f64>> {
        let mut state = seed;
        let mut next = move || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        (0..count).map(|_| Point::new(x0 + next() * 0.02, 60.16 + next() * 0.01)).collect()
    }

    #[test]
    fn invalid_distance_ranges_and_bounding_boxes_are_none() {
        let ruler = Ruler::new(60.16);
        let line = points(2, 7, 24.90);
        let polygon = vec![points(3, 8, 24.94)];
        let valid = (0, 1);
        let bbox = range_bbox(&line, &valid);
        assert_eq!(bbox_to_bbox_distance(&f64::EMPTY_BBOX, &bbox, &ruler), None);
        assert_eq!(bbox_to_bbox_distance(&bbox, &f64::EMPTY_BBOX, &ruler), None);
        assert_eq!(bbox_to_bbox_distance(&bbox, &bbox, &ruler), Some(0.0));
        for invalid in [(1, 0), (0, 2)] {
            assert_eq!(points_to_points_range_distance(&line, &invalid, &line, &valid, &ruler), None);
            assert_eq!(points_to_points_range_distance(&line, &valid, &line, &invalid, &ruler), None);
            assert_eq!(line_to_line_range_distance(&line, &invalid, &line, &valid, &ruler), None);
            assert_eq!(line_to_line_range_distance(&line, &valid, &line, &invalid, &ruler), None);
            assert_eq!(line_to_polygon_range_distance(&line, &invalid, &polygon, &ruler), None);
        }
    }

    #[test]
    fn invalid_geometries_are_none() {
        let point = points(1, 7, 24.90);
        let line = points(2, 8, 24.94);
        let polygon = BoundedPolygon::new(vec![points(3, 9, 24.95)]);
        for geometry in [
            Geometry::MultiPoint(vec![]),
            Geometry::LineString(point.clone()),
            Geometry::MultiLineString(vec![point.clone()]),
            Geometry::Polygon(BoundedPolygon::new(vec![])),
            Geometry::Polygon(BoundedPolygon::new(vec![point.clone()])),
            Geometry::MultiPolygon(vec![BoundedPolygon::new(vec![point.clone()])]),
            Geometry::Collection,
        ] {
            assert_eq!(points_to_geometry_distance(&point, &geometry), None);
            assert_eq!(line_to_geometry_distance(&line, &geometry), None);
            assert_eq!(polygon_to_geometry_distance(&polygon, &geometry, INFINITE_DISTANCE), None);
        }
        let geometry = Geometry::Point(point[0]);
        assert_eq!(points_to_geometry_distance(&[], &geometry), None);
        assert_eq!(line_to_geometry_distance(&point, &geometry), None);
        assert_eq!(polygon_to_geometry_distance(&BoundedPolygon::new(vec![]), &geometry, INFINITE_DISTANCE), None);
        assert_eq!(points_to_geometry_distance(&point, &geometry), Some(0.0));
    }

    #[test]
    fn coincident_points_evaluate_to_zero() {
        let canonical = CanonicalTileID { z: 0, x: 0, y: 0 };
        let feature = tile_feature(FeatureType::Point, vec![vec![(4096, 4096)]]);
        let expression = create_expression_from_str(
            r#"["distance", {"type": "Point", "coordinates": [0, 0]}]"#,
            &Functions::with_builtins(),
        )
        .expect("expression parses");
        let params = EvaluationContext::from_feature(Some(&feature)).with_canonical_tile_id(Some(&canonical));
        assert_eq!(expression.evaluate(&params).expect("distance"), Value::Number(0.0));
    }

    /// A feature's tile coordinates are a place in the world square of its
    /// map's projection: in the identity's, where tile 0/0/0 spans -90 to 90
    /// on both axes, the point three quarters across and a quarter down is
    /// at 45 E, 45 N, which Web Mercator's formulas would put at 90 E,
    /// 66.5 N.
    #[test]
    fn distance_is_from_the_place_in_the_world_of_the_tile() {
        let canonical = CanonicalTileID::new(0, 0, 0);
        let feature = tile_feature(FeatureType::Point, vec![vec![(6144, 2048)]]);
        let expression = create_expression_from_str(
            r#"["distance", {"type": "Point", "coordinates": [45, 45]}]"#,
            &Functions::with_builtins(),
        )
        .expect("expression parses");
        let identity = WorldMapping::new(std::sync::Arc::new(crate::crs::Crs::identity()));
        let params = EvaluationContext::from_feature(Some(&feature)).with_canonical_tile_id(Some(&canonical));
        let distance = |params: &EvaluationContext<'_>| match expression.evaluate(params) {
            Ok(Value::Number(meters)) => meters,
            other => panic!("not a distance: {other:?}"),
        };
        assert_relative_eq!(distance(&params.with_world(Some(&identity))), 0.0);
        assert!(distance(&params) > 2_500_000.0, "{}", distance(&params));
    }

    /// The divide-and-conquer searches find the brute-force minimum.
    #[test]
    fn divide_and_conquer_matches_brute_force() {
        let ruler = Ruler::new(60.16);
        let polygon_rings: Polygon<f64> = vec![vec![
            Point::new(24.95, 60.162),
            Point::new(24.96, 60.162),
            Point::new(24.96, 60.168),
            Point::new(24.95, 60.168),
            Point::new(24.95, 60.162),
        ]];
        let polygon = BoundedPolygon::new(polygon_rings.clone());
        for (size1, size2) in [(1, 1), (2, 3), (60, 2), (101, 51), (250, 130)] {
            let set1 = points(size1, size1 as u64, 24.90);
            let set2 = points(size2, 1000 + size2 as u64, 24.925);

            let brute =
                set1.iter().flat_map(|p| set2.iter().map(|q| ruler.distance(*p, *q))).fold(f64::INFINITY, f64::min);
            assert_relative_eq!(brute, points_to_points_distance(&set1, &set2, &ruler).unwrap(), max_relative = 1e-6);

            if size2 >= 2 {
                let brute = set1.iter().map(|p| point_to_line_distance(p, &set2, &ruler)).fold(f64::INFINITY, f64::min);
                assert_relative_eq!(
                    brute,
                    points_to_line_distance(&set1, &set2, &ruler, INFINITE_DISTANCE).unwrap(),
                    max_relative = 1e-6
                );
            }
            if size1 >= 2 && size2 >= 2 {
                let brute =
                    line_to_line_range_distance(&set1, &(0, size1 - 1), &set2, &(0, size2 - 1), &ruler).unwrap();
                assert_relative_eq!(
                    brute,
                    line_to_line_distance(&set1, &set2, &ruler, INFINITE_DISTANCE).unwrap(),
                    max_relative = 1e-6
                );
                let brute = line_to_polygon_range_distance(&set1, &(0, size1 - 1), &polygon_rings, &ruler).unwrap();
                assert_relative_eq!(
                    brute,
                    line_to_polygon_distance(&set1, &polygon, &ruler, INFINITE_DISTANCE).unwrap(),
                    max_relative = 1e-6
                );
            }
            let brute =
                set1.iter().map(|p| point_to_polygon_distance(p, &polygon_rings, &ruler)).fold(f64::INFINITY, f64::min);
            assert_relative_eq!(
                brute,
                points_to_polygon_distance(&set1, &polygon, &ruler, INFINITE_DISTANCE).unwrap(),
                max_relative = 1e-6
            );
        }
    }

    #[test]
    fn evaluates_large_geometries_from_tiles() {
        let line: Vec<Point<f64>> = points(300, 7, 24.90);
        let feature = Feature {
            kind: FeatureType::LineString,
            geometry: convert_geometry_to_tile(
                &geo_types::Geometry::LineString(line.into_iter().map(geo_types::Coord::from).collect()),
                &CANONICAL,
            ),
        };
        let coordinates: Vec<String> = points(200, 8, 24.94).iter().map(|p| format!("[{}, {}]", p.x, p.y)).collect();
        let expression =
            format!(r#"["distance", {{"type": "MultiPoint", "coordinates": [{}]}}]"#, coordinates.join(", "));
        let distance = evaluate(&expression, &feature).expect("distance");
        assert!(matches!(distance, Value::Number(d) if d.is_finite() && d >= 0.0), "{distance:?}");
    }

    /// GeoJSON as written, or the fixture of `geometry_data/` it names.
    fn geojson(source: &str) -> String {
        if source.ends_with(".geojson") {
            crate::tests::util::read_file(&format!("geometry_data/{source}"))
        } else {
            source.to_owned()
        }
    }

    /// The distance in meters from each kind of geometry to each kind, and 0
    /// where one overlaps the other, within 1 cm; between the two multipoints,
    /// whose distance differs by centimeters across platforms, within 10 cm.
    #[test]
    fn distances_between_kinds_of_geometry() {
        let point = r#"{"type": "Point", "coordinates": [24.938492774963375, 60.16980226227959]}"#;
        let line = "[[24.93621826171875, 60.17131789507754], [24.941453933715817, 60.170229208170014], [24.941110610961914, 60.16850004304534]]";
        let square = r#"{"type": "Polygon", "coordinates": [[[24.937891960144043, 60.16730451765011], [24.94892120361328, 60.16730451765011], [24.94892120361328, 60.17010112498546], [24.937891960144043, 60.17010112498546], [24.937891960144043, 60.16730451765011]]]}"#;
        let multi_point = r#"{"type": "MultiPoint", "coordinates": [[24.931159615516663, 60.16733387258923], [24.936089515686035, 60.169033745694826]]}"#;
        let multi_line = format!(
            r#"{{"type": "MultiLineString", "coordinates": [{line}, [[24.937773942947388, 60.16940199546824], [24.933900833129883, 60.17007977773949]]]}}"#
        );
        let line = format!(r#"{{"type": "LineString", "coordinates": {line}}}"#);
        let polygon = |ring: &str| format!(r#"{{"type": "Polygon", "coordinates": [{ring}]}}"#);
        let inside_square = polygon(
            "[[24.941797256469727, 60.16850004304534], [24.94235515594482, 60.16850004304534], [24.94235515594482, 60.169439353910285], [24.941797256469727, 60.169439353910285], [24.941797256469727, 60.16850004304534]]",
        );
        let across_square = polygon(
            "[[24.943385124206543, 60.166066249059554], [24.94596004486084, 60.166066249059554], [24.94596004486084, 60.1714246271462], [24.943385124206543, 60.1714246271462], [24.943385124206543, 60.166066249059554]]",
        );
        let corner_in_square = polygon(
            "[[24.94797706604004, 60.1694607015724], [24.952354431152344, 60.1694607015724], [24.952354431152344, 60.17082692309542], [24.94797706604004, 60.17082692309542], [24.94797706604004, 60.1694607015724]]",
        );
        let near_multi_polygon = polygon(
            "[[24.94171142578125, 60.16777419352904], [24.948577880859375, 60.16777419352904], [24.948577880859375, 60.170122472217564], [24.94171142578125, 60.170122472217564], [24.94171142578125, 60.16777419352904]]",
        );
        let line_in_square = r#"{"type": "LineString", "coordinates": [[24.947097301483154, 60.16921520262075], [24.947311878204346, 60.1680197032483]]}"#;
        let line_across_square = r#"{"type": "LineString", "coordinates": [[24.93999481201172, 60.17116846959888], [24.940037727355957, 60.16542574699484]]}"#;
        let point_feature = r#"{"type": "Point", "coordinates": [24.931159615516663, 60.16733387258923]}"#;
        for (argument, feature, meters, within) in [
            (point, point_feature, 491.307, 0.01),
            (point, multi_point, 158.541, 0.01),
            (point, line.as_str(), 107.211, 0.01),
            (point, multi_line.as_str(), 59.845, 0.01),
            ("multi_point_1.geojson", "multi_point_2.geojson", 283.60, 0.1),
            ("multi_point_1.geojson", "line_string_2.geojson", 258.691, 0.01),
            ("line_string_2.geojson", "multi_point_1.geojson", 258.691, 0.01),
            ("line_string_1.geojson", "line_string_2.geojson", 180.408, 0.01),
            ("multi_point_2.geojson", "multi_line_string_1.geojson", 937.632, 0.01),
            ("line_string_1.geojson", "multi_line_string_2.geojson", 17.511, 0.01),
            ("multi_line_string_1.geojson", "multi_line_string_2.geojson", 384.109, 0.01),
            ("multi_polygon_1.geojson", "multi_point_3.geojson", 27.917, 0.01),
            ("multi_polygon_1.geojson", "multi_point_2.geojson", 0.0, 0.01),
            ("multi_polygon_1.geojson", "multi_line_string_1.geojson", 193.450, 0.01),
            ("multi_polygon_1.geojson", "multi_line_string_2.geojson", 0.0, 0.01),
            ("multi_polygon_1.geojson", near_multi_polygon.as_str(), 203.876, 0.01),
            ("multi_polygon_1.geojson", "multi_polygon_2.geojson", 21.446, 0.01),
            (square, inside_square.as_str(), 0.0, 0.01),
            (square, across_square.as_str(), 0.0, 0.01),
            (square, corner_in_square.as_str(), 0.0, 0.01),
            (square, line_in_square, 0.0, 0.01),
            (square, line_across_square, 0.0, 0.01),
        ] {
            let features =
                crate::feature::geojson::features(geojson(feature).parse().expect("GeoJSON")).expect("geometry");
            let geometry = features[0].geometry.as_ref().expect("a geometry");
            let kind = match geometry {
                geo_types::Geometry::Point(_) | geo_types::Geometry::MultiPoint(_) => FeatureType::Point,
                geo_types::Geometry::LineString(_) | geo_types::Geometry::MultiLineString(_) => FeatureType::LineString,
                _ => FeatureType::Polygon,
            };
            let feature_tile = Feature { kind, geometry: convert_geometry_to_tile(geometry, &CANONICAL) };
            let expression = format!(r#"["distance", {}]"#, geojson(argument));
            let Ok(Value::Number(distance)) = evaluate(&expression, &feature_tile) else {
                panic!("{argument} to {feature}: no distance");
            };
            assert!((distance - meters).abs() < within, "{argument} to {feature}: {distance}, not {meters}");
        }
    }
}
