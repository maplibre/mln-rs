//! Takes GeoJSON features in the world square apart into the tiler's
//! geometry, and ranks their lines' points for simplification.

use std::sync::Arc;

use geo_types::{Coord, Geometry as GeoGeometry};
use mln_style::feature::{Identifier, PropertyMap};

use super::geometry::{Feature, Geometry, Line, Polygon, Ring, Vertex};
use super::simplify::simplify;

/// The heights of features' positions, in meters.
#[derive(Clone, Copy)]
pub(crate) struct FeatureHeights<'a> {
    /// Those of each feature, in the order of its positions
    /// (`mln_style::feature::geojson::heights`). A position past their end
    /// has a height of 0.
    pub(crate) meters: &'a [Vec<f32>],
    /// How long a meter is in the world square at a place in it.
    pub(crate) scale: &'a dyn Fn(Coord) -> f64,
}

/// The features of `features`, whose positions are in the world square and
/// have `heights` if any, simplified with `tolerance` (in the world square). A
/// feature without geometry or points has none. A geometry collection becomes
/// a feature for each of its geometries, and, with `line_metrics`, a multi line
/// string one for each line, so that each line has its own metrics.
pub(super) fn convert(
    features: &[mln_style::feature::Feature<f64>],
    heights: Option<FeatureHeights<'_>>,
    tolerance: f64,
    line_metrics: bool,
) -> Vec<Feature> {
    let mut converted = Vec::with_capacity(features.len());
    for (i, f) in features.iter().enumerate() {
        if let Some(geometry) = &f.geometry {
            let properties = Arc::new(f.properties.clone());
            Converter {
                tolerance,
                line_metrics,
                heights: heights.and_then(|heights| heights.meters.get(i)).map_or([].iter(), |meters| meters.iter()),
                height_scale: heights.map(|heights| heights.scale),
                properties: &properties,
                id: &f.id,
                features: &mut converted,
            }
            .geometry(geometry);
        }
    }
    converted
}

struct Converter<'a> {
    tolerance: f64,
    line_metrics: bool,
    /// The heights of the positions still to convert.
    heights: std::slice::Iter<'a, f32>,
    height_scale: Option<&'a dyn Fn(Coord) -> f64>,
    properties: &'a Arc<PropertyMap>,
    id: &'a Identifier,
    features: &'a mut Vec<Feature>,
}

impl Converter<'_> {
    fn geometry(&mut self, geometry: &GeoGeometry) {
        match geometry {
            GeoGeometry::Point(p) => self.points([p.0]),
            GeoGeometry::MultiPoint(points) => self.points(points.iter().map(|p| p.0)),
            GeoGeometry::Line(line) => self.lines([&[line.start, line.end][..]]),
            GeoGeometry::LineString(line) => self.lines([&line.0[..]]),
            GeoGeometry::MultiLineString(lines) if self.line_metrics => {
                for line in lines {
                    self.lines([&line.0[..]]);
                }
            }
            GeoGeometry::MultiLineString(lines) => self.lines(lines.iter().map(|line| &line.0[..])),
            GeoGeometry::Polygon(polygon) => self.polygons(std::slice::from_ref(polygon)),
            GeoGeometry::MultiPolygon(polygons) => self.polygons(&polygons.0),
            GeoGeometry::Rect(rect) => self.polygons(&[rect.to_polygon()]),
            GeoGeometry::Triangle(triangle) => self.polygons(&[triangle.to_polygon()]),
            GeoGeometry::GeometryCollection(geometries) => {
                for geometry in geometries {
                    self.geometry(geometry);
                }
            }
        }
    }

    fn push(&mut self, geometry: Geometry) {
        if let Some(feature) = Feature::new(geometry, Arc::clone(self.properties), self.id.clone()) {
            self.features.push(feature);
        }
    }

    fn points(&mut self, coords: impl IntoIterator<Item = Coord>) {
        let points = self.vertices(coords);
        self.push(Geometry::Points(points));
    }

    fn lines<'l>(&mut self, lines: impl IntoIterator<Item = &'l [Coord]>) {
        let lines = lines.into_iter().map(|coords| self.line(coords)).collect();
        self.push(Geometry::Lines(lines));
    }

    fn polygons(&mut self, polygons: &[geo_types::Polygon]) {
        let polygons = polygons.iter().map(|polygon| self.polygon(polygon)).collect();
        self.push(Geometry::Polygons(polygons));
    }

    /// The next positions, `coords`, with their heights.
    fn vertices<V: FromIterator<Vertex>>(&mut self, coords: impl IntoIterator<Item = Coord>) -> V {
        let heights = &mut self.heights;
        let vertex = |c: Coord| Vertex::new(c.x, c.y, heights.next().copied().unwrap_or_default(), 0.0);
        coords.into_iter().map(vertex).collect()
    }

    /// How long a meter of height is in the world square along `points`,
    /// taken where they start.
    fn height_scale(&self, points: &[Vertex]) -> f64 {
        self.height_scale.zip(points.first()).map_or(0.0, |(scale, first)| scale(first.coord()))
    }

    fn line(&mut self, coords: &[Coord]) -> Line {
        let mut points: Vec<Vertex> = self.vertices(coords.iter().copied());
        let height_scale = self.height_scale(&points);
        let length = points.windows(2).map(|w| w[0].distance(w[1], height_scale)).sum();
        simplify(&mut points, self.tolerance, height_scale);
        Line { points, length, start: 0.0, end: length, height_scale }
    }

    /// A ring of `coords`, closed if it isn't.
    fn ring(&mut self, coords: &[Coord]) -> Ring {
        let mut points: Vec<Vertex> = self.vertices(coords.iter().copied());
        if let (Some(&first), Some(&last)) = (points.first(), points.last())
            && !first.same_position(last)
        {
            points.push(first);
        }
        let area = points.windows(2).map(|w| w[0].x * w[1].y - w[1].x * w[0].y).sum::<f64>().abs() / 2.0;
        let height_scale = self.height_scale(&points);
        simplify(&mut points, self.tolerance, height_scale);
        Ring { points, area }
    }

    fn polygon(&mut self, polygon: &geo_types::Polygon) -> Polygon {
        Polygon::new(
            std::iter::once(polygon.exterior()).chain(polygon.interiors()).map(|ring| self.ring(&ring.0)).collect(),
        )
    }
}
