//! Takes GeoJSON features in the world square apart into the tiler's
//! geometry, and ranks their lines' points for simplification.

use std::sync::Arc;

use geo_types::{Coord, Geometry as GeoGeometry};
use mln_style::feature::{Identifier, PropertyMap};
use smallvec::smallvec;

use super::geometry::{Feature, Geometry, Line, Polygon, Ring, SharedFeature, Vertex};
use super::simplify::simplify;

/// The features of `features`, whose positions are in the world square,
/// simplified with `tolerance` (in the world square). A feature without
/// geometry or points has none. A geometry collection becomes a feature for
/// each of its geometries, and, with `line_metrics`, a multi line string one
/// for each line, so that each line has its own metrics.
pub(super) fn convert(
    features: &[mln_style::feature::Feature<f64>],
    tolerance: f64,
    line_metrics: bool,
) -> Vec<SharedFeature> {
    let mut converted = Vec::with_capacity(features.len());
    for f in features {
        if let Some(geometry) = &f.geometry {
            let properties = Arc::new(f.properties.clone());
            Converter {
                tolerance,
                line_metrics,
                properties: &properties,
                id: Some(f.id.clone()),
                features: &mut converted,
            }
            .geometry(geometry);
        }
    }
    converted
}

/// Like [`convert`], taking ownership of `features` so each feature's
/// [`PropertyMap`] and [`Identifier`] are moved into the tile features without
/// cloning.
pub(super) fn convert_owned(
    features: Vec<mln_style::feature::Feature<f64>>,
    tolerance: f64,
    line_metrics: bool,
) -> Vec<SharedFeature> {
    let mut converted = Vec::with_capacity(features.len());
    for f in features {
        if let Some(geometry) = f.geometry {
            let properties = Arc::new(f.properties);
            Converter { tolerance, line_metrics, properties: &properties, id: Some(f.id), features: &mut converted }
                .geometry(&geometry);
        }
    }
    converted
}

struct Converter<'a> {
    tolerance: f64,
    line_metrics: bool,
    properties: &'a Arc<PropertyMap>,
    /// Moved out on the single-feature fast path; borrowed/cloned when one
    /// source feature splits into multiple output features.
    id: Option<Identifier>,
    features: &'a mut Vec<SharedFeature>,
}

impl Converter<'_> {
    fn geometry(&mut self, geometry: &GeoGeometry) {
        match geometry {
            GeoGeometry::Point(p) => self.push(Geometry::Points(smallvec![vertex(p.0)]), true),
            GeoGeometry::MultiPoint(points) => {
                self.push(Geometry::Points(points.iter().map(|p| vertex(p.0)).collect()), true);
            }
            GeoGeometry::Line(line) => {
                self.push(Geometry::Lines(smallvec![self.line(&[line.start, line.end])]), true);
            }
            GeoGeometry::LineString(line) => self.push(Geometry::Lines(smallvec![self.line(&line.0)]), true),
            GeoGeometry::MultiLineString(lines) if self.line_metrics => {
                for line in lines {
                    self.push(Geometry::Lines(smallvec![self.line(&line.0)]), false);
                }
            }
            GeoGeometry::MultiLineString(lines) => {
                self.push(Geometry::Lines(lines.iter().map(|line| self.line(&line.0)).collect()), true);
            }
            GeoGeometry::Polygon(polygon) => self.push(Geometry::Polygons(smallvec![self.polygon(polygon)]), true),
            GeoGeometry::MultiPolygon(polygons) => {
                self.push(Geometry::Polygons(polygons.iter().map(|p| self.polygon(p)).collect()), true);
            }
            GeoGeometry::Rect(rect) => {
                self.push(Geometry::Polygons(smallvec![self.polygon(&rect.to_polygon())]), true);
            }
            GeoGeometry::Triangle(triangle) => {
                self.push(Geometry::Polygons(smallvec![self.polygon(&triangle.to_polygon())]), true);
            }
            GeoGeometry::GeometryCollection(geometries) => {
                for geometry in geometries {
                    self.geometry_split(geometry);
                }
            }
        }
    }

    fn geometry_split(&mut self, geometry: &GeoGeometry) {
        match geometry {
            GeoGeometry::Point(p) => self.push(Geometry::Points(smallvec![vertex(p.0)]), false),
            GeoGeometry::MultiPoint(points) => {
                self.push(Geometry::Points(points.iter().map(|p| vertex(p.0)).collect()), false);
            }
            GeoGeometry::Line(line) => {
                self.push(Geometry::Lines(smallvec![self.line(&[line.start, line.end])]), false);
            }
            GeoGeometry::LineString(line) => self.push(Geometry::Lines(smallvec![self.line(&line.0)]), false),
            GeoGeometry::MultiLineString(lines) if self.line_metrics => {
                for line in lines {
                    self.push(Geometry::Lines(smallvec![self.line(&line.0)]), false);
                }
            }
            GeoGeometry::MultiLineString(lines) => {
                self.push(Geometry::Lines(lines.iter().map(|line| self.line(&line.0)).collect()), false);
            }
            GeoGeometry::Polygon(polygon) => self.push(Geometry::Polygons(smallvec![self.polygon(polygon)]), false),
            GeoGeometry::MultiPolygon(polygons) => {
                self.push(Geometry::Polygons(polygons.iter().map(|p| self.polygon(p)).collect()), false);
            }
            GeoGeometry::Rect(rect) => {
                self.push(Geometry::Polygons(smallvec![self.polygon(&rect.to_polygon())]), false);
            }
            GeoGeometry::Triangle(triangle) => {
                self.push(Geometry::Polygons(smallvec![self.polygon(&triangle.to_polygon())]), false);
            }
            GeoGeometry::GeometryCollection(geometries) => {
                for geometry in geometries {
                    self.geometry_split(geometry);
                }
            }
        }
    }

    fn push(&mut self, geometry: Geometry, take_id: bool) {
        let id = if take_id {
            self.id.take().unwrap_or(Identifier::Null)
        } else {
            self.id.clone().unwrap_or(Identifier::Null)
        };
        if let Some(feature) = Feature::new(geometry, Arc::clone(self.properties), id) {
            self.features.push(Arc::new(feature));
        }
    }

    fn line(&self, coords: &[Coord]) -> Line {
        let mut points: Vec<Vertex> = coords.iter().map(|&c| vertex(c)).collect();
        let length = points.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).sum();
        simplify(&mut points, self.tolerance);
        Line { points, length, start: 0.0, end: length }
    }

    /// A ring of `coords`, closed if it isn't.
    fn ring(&self, coords: &[Coord]) -> Ring {
        let mut points: Vec<Vertex> = coords.iter().map(|&c| vertex(c)).collect();
        if let (Some(&first), Some(&last)) = (points.first(), points.last())
            && !first.same_position(last)
        {
            points.push(first);
        }
        let area = points.windows(2).map(|w| w[0].x * w[1].y - w[1].x * w[0].y).sum::<f64>().abs() / 2.0;
        simplify(&mut points, self.tolerance);
        Ring { points, area }
    }

    fn polygon(&self, polygon: &geo_types::Polygon) -> Polygon {
        Polygon::new(
            std::iter::once(polygon.exterior()).chain(polygon.interiors()).map(|ring| self.ring(&ring.0)).collect(),
        )
    }
}

fn vertex(c: Coord) -> Vertex {
    Vertex::new(c.x, c.y, 0.0)
}
