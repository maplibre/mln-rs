//! Takes GeoJSON features in the world square apart into the tiler's
//! geometry, and ranks their lines' points for simplification.

use std::sync::Arc;

use geo_types::{Coord, Geometry as GeoGeometry};
use mln_style::crs::{MERCATOR, WorldMapping};
use mln_style::feature::{Heights, Identifier, PropertyMap};
use mln_style::geometry::Point;
use mln_style::types::HeightMode;
use smallvec::smallvec;

use super::geometry::{Feature, Geometry, Line, Polygon, Ring, Vertex};
use super::simplify::simplify;

/// The features of `features`, whose positions are in the world square,
/// simplified with squared `tolerances` in world units. A feature without
/// geometry or points has none. A geometry collection becomes a feature for
/// each of its geometries, and, with `line_metrics`, a multi line string one
/// for each line, so that each line has its own metrics.
pub(super) fn convert(
    features: &[mln_style::feature::Feature<f64>],
    heights: Option<(&[Heights], &WorldMapping)>,
    tolerances: &[f64],
    line_metrics: bool,
) -> Vec<Feature> {
    let mut converted = Vec::with_capacity(features.len());
    for (i, f) in features.iter().enumerate() {
        if let Some(geometry) = &f.geometry {
            let properties = Arc::new(f.properties.clone());
            let z = heights.and_then(|(heights, world)| heights.get(i).map(|h| (h, world)));
            Converter {
                tolerances,
                line_metrics,
                properties: &properties,
                id: &f.id,
                features: &mut converted,
                heights: z.map_or([].iter(), |(h, _)| h.meters.iter()),
                elevation: z.map(|(h, world)| (h.mode, world)),
            }
            .geometry(geometry);
        }
    }
    converted
}

struct Converter<'a> {
    tolerances: &'a [f64],
    heights: std::slice::Iter<'a, f32>,
    elevation: Option<(HeightMode, &'a WorldMapping)>,
    line_metrics: bool,
    properties: &'a Arc<PropertyMap>,
    id: &'a Identifier,
    features: &'a mut Vec<Feature>,
}

impl Converter<'_> {
    fn geometry(&mut self, geometry: &GeoGeometry) {
        let geometry = match geometry {
            GeoGeometry::Point(p) => Geometry::Points(smallvec![self.vertex(p.0)]),
            GeoGeometry::MultiPoint(points) => Geometry::Points(points.iter().map(|p| self.vertex(p.0)).collect()),
            GeoGeometry::Line(line) => Geometry::Lines(smallvec![self.line(&[line.start, line.end])]),
            GeoGeometry::LineString(line) => Geometry::Lines(smallvec![self.line(&line.0)]),
            GeoGeometry::MultiLineString(lines) if self.line_metrics => {
                for line in lines {
                    let line = self.line(&line.0);
                    self.push(Geometry::Lines(smallvec![line]));
                }
                return;
            }
            GeoGeometry::MultiLineString(lines) => {
                Geometry::Lines(lines.iter().map(|line| self.line(&line.0)).collect())
            }
            GeoGeometry::Polygon(polygon) => Geometry::Polygons(smallvec![self.polygon(polygon)]),
            GeoGeometry::MultiPolygon(polygons) => {
                Geometry::Polygons(polygons.iter().map(|p| self.polygon(p)).collect())
            }
            GeoGeometry::Rect(rect) => Geometry::Polygons(smallvec![self.polygon(&rect.to_polygon())]),
            GeoGeometry::Triangle(triangle) => Geometry::Polygons(smallvec![self.polygon(&triangle.to_polygon())]),
            GeoGeometry::GeometryCollection(geometries) => {
                for geometry in geometries {
                    self.geometry(geometry);
                }
                return;
            }
        };
        self.push(geometry);
    }

    fn vertex(&mut self, c: Coord) -> Vertex {
        Vertex::new(c.x, c.y, self.heights.next().copied().unwrap_or_default())
    }

    /// Use one scale along a path so that cutting it preserves distances.
    /// On Mercator take the scale at its first point.
    fn height_scale(&self, coords: &[Coord]) -> f64 {
        let Some((_, world)) = self.elevation else { return 0.0 };
        if *world == MERCATOR
            && let Some(first) = coords.first()
            && let Ok(position) = world.lat_lng_from_world(&Point::new(first.x, first.y))
        {
            return world.height_meters_per_world_unit(&position).recip();
        }
        world.world_extent_meters().recip()
    }

    fn push(&mut self, geometry: Geometry) {
        if let Some(feature) =
            Feature::new(geometry, Arc::clone(self.properties), self.id.clone(), self.elevation.map(|(mode, _)| mode))
        {
            self.features.push(feature);
        }
    }

    fn line(&mut self, coords: &[Coord]) -> Line {
        let height_scale = self.height_scale(coords);
        let mut points: Vec<Vertex> = coords.iter().map(|&c| self.vertex(c)).collect();
        let length = points.windows(2).map(|w| w[0].distance(w[1], height_scale)).sum();
        simplify(&mut points, self.tolerances, height_scale);
        Line { points: points.into(), height_scale, length, start: 0.0, end: length, offset: 0.0 }
    }

    /// A ring of `coords`, closed if it isn't.
    fn ring(&mut self, coords: &[Coord]) -> Ring {
        let height_scale = self.height_scale(coords);
        let mut points: Vec<Vertex> = coords.iter().map(|&c| self.vertex(c)).collect();
        if let (Some(&first), Some(&last)) = (points.first(), points.last())
            && !first.same_position(last)
        {
            points.push(first);
        }
        let area = points.windows(2).map(|w| w[0].x * w[1].y - w[1].x * w[0].y).sum::<f64>().abs() / 2.0;
        simplify(&mut points, self.tolerances, height_scale);
        Ring { points, area }
    }

    fn polygon(&mut self, polygon: &geo_types::Polygon) -> Polygon {
        Polygon::new(
            std::iter::once(polygon.exterior()).chain(polygon.interiors()).map(|ring| self.ring(&ring.0)).collect(),
        )
    }
}
