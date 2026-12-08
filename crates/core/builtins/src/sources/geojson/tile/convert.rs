//! Takes GeoJSON features in the world square apart into the tiler's
//! geometry, and ranks their lines' points for simplification.

use std::sync::Arc;

use geo_types::{Coord, Geometry as GeoGeometry};
use mln_style::feature::{Identifier, PropertyMap};

use super::geometry::{Feature, Geometry, Line, Parts, Ring, Vertex, single_part};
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
) -> Vec<Feature> {
    let mut converted = Vec::with_capacity(features.len());
    for f in features {
        if let Some(geometry) = &f.geometry {
            let properties = Arc::new(f.properties.clone());
            Converter { tolerance, line_metrics, properties: &properties, id: &f.id, features: &mut converted }
                .geometry(geometry);
        }
    }
    converted
}

struct Converter<'a> {
    tolerance: f64,
    line_metrics: bool,
    properties: &'a Arc<PropertyMap>,
    id: &'a Identifier,
    features: &'a mut Vec<Feature>,
}

impl Converter<'_> {
    fn geometry(&mut self, geometry: &GeoGeometry) {
        match geometry {
            GeoGeometry::Point(p) => self.push(Geometry::Points(single_part(vertex(p.0)))),
            GeoGeometry::MultiPoint(points) => {
                let mut out = Parts::new();
                for p in points {
                    out.push(vertex(p.0));
                }
                self.push(Geometry::Points(out));
            }
            GeoGeometry::Line(line) => self.push(Geometry::Lines(single_part(self.line(&[line.start, line.end])))),
            GeoGeometry::LineString(line) => self.push(Geometry::Lines(single_part(self.line(&line.0)))),
            GeoGeometry::MultiLineString(lines) if self.line_metrics => {
                for line in lines {
                    self.push(Geometry::Lines(single_part(self.line(&line.0))));
                }
            }
            GeoGeometry::MultiLineString(lines) => {
                let mut out = Parts::new();
                for line in lines {
                    out.push(self.line(&line.0));
                }
                self.push(Geometry::Lines(out));
            }
            GeoGeometry::Polygon(polygon) => self.push(Geometry::Polygons(single_part(self.polygon(polygon)))),
            GeoGeometry::MultiPolygon(polygons) => {
                let mut out = Parts::new();
                for p in polygons {
                    out.push(self.polygon(p));
                }
                self.push(Geometry::Polygons(out));
            }
            GeoGeometry::Rect(rect) => {
                let (min, max) = (rect.min(), rect.max());
                let ring = [
                    Coord { x: min.x, y: min.y },
                    Coord { x: min.x, y: max.y },
                    Coord { x: max.x, y: max.y },
                    Coord { x: max.x, y: min.y },
                    Coord { x: min.x, y: min.y },
                ];
                self.push(Geometry::Polygons(single_part(vec![self.ring(&ring)])));
            }
            GeoGeometry::Triangle(t) => {
                let ring = [t.v1(), t.v2(), t.v3(), t.v1()];
                self.push(Geometry::Polygons(single_part(vec![self.ring(&ring)])));
            }
            GeoGeometry::GeometryCollection(geometries) => {
                for geometry in geometries {
                    self.geometry(geometry);
                }
            }
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn push(&mut self, geometry: Geometry) {
        if let Some(feature) = Feature::new(geometry, Arc::clone(self.properties), self.id.clone()) {
            self.features.push(feature);
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn line(&self, coords: &[Coord]) -> Line {
        let mut points = to_vertices(coords);
        let mut length = 0.0;
        for w in points.windows(2) {
            length += (w[1].x - w[0].x).hypot(w[1].y - w[0].y);
        }
        simplify(&mut points, self.tolerance);
        Line { points, length, start: 0.0, end: length }
    }

    /// A ring of `coords`, closed if it isn't.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn ring(&self, coords: &[Coord]) -> Ring {
        let mut points = to_vertices(coords);
        if let (Some(&first), Some(&last)) = (points.first(), points.last())
            && !first.same_position(last)
        {
            points.push(first);
        }
        let mut area = 0.0;
        for w in points.windows(2) {
            area += w[0].x * w[1].y - w[1].x * w[0].y;
        }
        simplify(&mut points, self.tolerance);
        Ring { points, area: area.abs() / 2.0 }
    }

    fn polygon(&self, polygon: &geo_types::Polygon) -> Vec<Ring> {
        let mut rings = Vec::with_capacity(1 + polygon.interiors().len());
        rings.push(self.ring(&polygon.exterior().0));
        for interior in polygon.interiors() {
            rings.push(self.ring(&interior.0));
        }
        rings
    }
}

fn to_vertices(coords: &[Coord]) -> Vec<Vertex> {
    let mut points = Vec::with_capacity(coords.len());
    for &c in coords {
        points.push(vertex(c));
    }
    points
}

fn vertex(c: Coord) -> Vertex {
    Vertex::new(c.x, c.y, 0.0)
}
