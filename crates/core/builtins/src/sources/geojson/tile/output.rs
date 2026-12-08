//! Writes features in a tile's coordinates.

use std::sync::Arc;

use geo_types::{Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};
use mln_style::feature::{Feature as TileFeature, PropertyMap, Value};

use super::TileId;
use super::geometry::{Feature, Geometry as VtGeometry, Line, Parts, Ring, Vertex, parts_into_vec};
use crate::sources::geojson::TileFeatures;

/// A tile's features.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Tile {
    pub(super) features: TileFeatures,
    /// The points of the features it was written from.
    pub(super) num_points: u32,
}

impl Tile {
    /// Writes `features` in the coordinates of tile `id`, `extent` units
    /// wide, leaving out what simplifying with `tolerance` (in the unit
    /// square) drops.
    pub(super) fn new(features: &[Feature], id: TileId, extent: u16, tolerance: f64, line_metrics: bool) -> Self {
        let writer = Writer {
            z2: 2f64.powi(i32::from(id.z)),
            x: f64::from(id.x),
            y: f64::from(id.y),
            extent: f64::from(extent),
            tolerance,
            sq_tolerance: tolerance * tolerance,
            line_metrics,
        };
        let mut tile = Tile { features: Vec::with_capacity(features.len()), num_points: 0 };
        for feature in features {
            tile.num_points += feature.num_points;
            writer.write(feature, &mut tile.features);
        }
        tile
    }
}

struct Writer {
    z2: f64,
    x: f64,
    y: f64,
    extent: f64,
    tolerance: f64,
    sq_tolerance: f64,
    line_metrics: bool,
}

impl Writer {
    fn write(&self, feature: &Feature, out: &mut TileFeatures) {
        let mut properties = Arc::clone(&feature.properties);
        let geometry = match &feature.geometry {
            VtGeometry::Points(points) => match points[..] {
                [] => return,
                [p] => Geometry::Point(Point(self.transform(p))),
                _ => {
                    let mut out_pts = Vec::with_capacity(points.len());
                    for &p in points {
                        out_pts.push(Point(self.transform(p)));
                    }
                    Geometry::MultiPoint(MultiPoint(out_pts))
                }
            },
            VtGeometry::Lines(lines) => {
                let mut kept: Parts<LineString<i16>> = Parts::new();
                let mut first_line = None;
                for line in lines {
                    if line.length > self.tolerance {
                        if first_line.is_none() {
                            first_line = Some(line);
                        }
                        kept.push(self.line(line));
                    }
                }
                match kept.len() {
                    0 => return,
                    1 => {
                        let Some(coords) = kept.pop() else { return };
                        if self.line_metrics
                            && let Some(line) = first_line
                        {
                            properties = Arc::new(with_clip_range(&feature.properties, line));
                        }
                        Geometry::LineString(coords)
                    }
                    _ => Geometry::MultiLineString(MultiLineString(parts_into_vec(kept))),
                }
            }
            VtGeometry::Polygons(polygons) => {
                let mut kept: Parts<Polygon<i16>> = Parts::new();
                for rings in polygons {
                    if let Some(poly) = self.polygon(rings) {
                        kept.push(poly);
                    }
                }
                match kept.len() {
                    0 => return,
                    1 => {
                        let Some(poly) = kept.pop() else { return };
                        Geometry::Polygon(poly)
                    }
                    _ => Geometry::MultiPolygon(MultiPolygon(parts_into_vec(kept))),
                }
            }
        };
        out.push(TileFeature { geometry: Some(geometry), properties, id: feature.id.clone() });
    }

    fn transform(&self, p: Vertex) -> Coord<i16> {
        Coord {
            x: ((p.x * self.z2 - self.x) * self.extent).round() as i16,
            y: ((p.y * self.z2 - self.y) * self.extent).round() as i16,
        }
    }

    /// The points of `points` that matter more than the tolerance.
    fn kept(&self, points: &[Vertex]) -> Vec<Coord<i16>> {
        let mut out = Vec::new();
        for &p in points {
            if p.importance > self.sq_tolerance {
                out.push(self.transform(p));
            }
        }
        out
    }

    fn line(&self, line: &Line) -> LineString<i16> {
        LineString(self.kept(&line.points))
    }

    /// The polygon of the rings larger than the tolerance, if any is.
    fn polygon(&self, rings: &[Ring]) -> Option<Polygon<i16>> {
        let mut exterior = None;
        let mut interiors = Vec::new();
        for (i, ring) in rings.iter().enumerate() {
            if ring.area <= self.sq_tolerance {
                continue;
            }
            let mut coords = self.kept(&ring.points);
            rewind(&mut coords, i == 0);
            let line = LineString(coords);
            if exterior.is_none() {
                exterior = Some(line);
            } else {
                interiors.push(line);
            }
        }
        Some(Polygon::new(exterior?, interiors))
    }
}

/// `properties` with where along its whole line `line` starts and ends, as a
/// fraction of the line's length, in `mapbox_clip_start` and
/// `mapbox_clip_end`, unless they're there already. A line gradient reads
/// them.
fn with_clip_range(properties: &PropertyMap, line: &Line) -> PropertyMap {
    let mut properties = properties.clone();
    for (key, value) in [("mapbox_clip_start", line.start / line.length), ("mapbox_clip_end", line.end / line.length)] {
        if !properties.contains_key(key) {
            properties.insert(key.to_owned(), Value::Double(value));
        }
    }
    properties
}

/// Winds an outer ring clockwise and a hole counterclockwise, with y down,
/// as the vector tile spec wants, so that a fill layer can tell a polygon's
/// rings apart by their winding. This works on the rounded coordinates, so
/// that the winding holds for the coordinates the tile carries.
fn rewind(ring: &mut [Coord<i16>], outer: bool) {
    let mut area = 0i64;
    let mut j = ring.len().wrapping_sub(1);
    for (i, p) in ring.iter().enumerate() {
        let q = ring[j];
        area += (i64::from(p.x) - i64::from(q.x)) * (i64::from(p.y) + i64::from(q.y));
        j = i;
    }
    if (area > 0) == outer {
        ring.reverse();
    }
}
