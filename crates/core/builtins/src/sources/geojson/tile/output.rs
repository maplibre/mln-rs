//! Writes features in a tile's coordinates.

use std::sync::Arc;

use geo_types::{Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};
use mln_engine::tile::WholePolygon;
use mln_style::feature::{Feature as TileFeature, Heights, LineDistances, PropertyMap, Value};

use super::TileId;
use super::geometry::{Feature, Geometry as VtGeometry, Line, Parts, Polygon as VtPolygon, Ring, Vertex, Whole};
use crate::sources::geojson::TileFeatures;

/// A tile's features.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Tile {
    pub(super) features: TileFeatures,
    pub(super) heights: Vec<Arc<Heights>>,
    pub(super) line_distances: Vec<Option<LineDistances>>,
    /// The polygons that the tile holds a part of, whole
    /// ([`FeatureParts::whole_polygons`](mln_engine::tile::FeatureParts::whole_polygons)).
    pub(super) whole_polygons: Vec<WholePolygon>,
    /// The points of the features it was written from.
    pub(super) num_points: u32,
}

impl Tile {
    /// Writes `features` in the coordinates of tile `id`, `extent` units
    /// wide, leaving out what simplifying with `tolerance` (in the unit
    /// square) drops. A polygon that the tile holds a part of, and that is
    /// less than `whole_under` across (in the unit square), is written whole
    /// as well.
    pub(super) fn new(
        features: &[Feature],
        id: TileId,
        extent: u16,
        tolerance: f64,
        whole_under: f64,
        line_metrics: bool,
    ) -> Self {
        let writer = Writer {
            zoom: id.z,
            z2: 2f64.powi(i32::from(id.z)),
            x: f64::from(id.x),
            y: f64::from(id.y),
            extent: f64::from(extent),
            tolerance,
            sq_tolerance: tolerance * tolerance,
            whole_under,
            line_metrics,
        };
        let mut tile = Tile { features: Vec::with_capacity(features.len()), ..Tile::default() };
        for feature in features {
            tile.num_points += feature.num_points;
            writer.write(feature, &mut tile);
        }
        tile
    }
}

struct Writer {
    zoom: u8,
    z2: f64,
    x: f64,
    y: f64,
    extent: f64,
    tolerance: f64,
    sq_tolerance: f64,
    whole_under: f64,
    line_metrics: bool,
}

impl Writer {
    fn write(&self, feature: &Feature, out: &mut Tile) {
        let mut properties = Arc::clone(&feature.properties);
        let mut heights = feature.height_mode.map(|mode| Heights { mode, meters: Vec::new() });
        let geometry = match &feature.geometry {
            VtGeometry::Points(points) => match points[..] {
                [] => return,
                [p] => Geometry::Point(Point(self.transform(p, &mut heights))),
                _ => Geometry::MultiPoint(MultiPoint(
                    points.iter().map(|&p| Point(self.transform(p, &mut heights))).collect(),
                )),
            },
            VtGeometry::Lines(lines) => {
                let mut kept: Parts<(&Line, LineString<i16>)> = lines
                    .iter()
                    .filter(|line| line.length > self.tolerance)
                    .map(|line| (line, LineString(self.kept(&line.points, &mut heights))))
                    .collect();
                match kept.len() {
                    0 => return,
                    1 => {
                        let (line, coords) = kept.swap_remove(0);
                        if self.line_metrics {
                            properties = Arc::new(with_clip_range(&feature.properties, line));
                            // Preserve the source distances before rounding and
                            // simplification change the length of this piece.
                            if line.start > 0.0 || line.end < line.length {
                                let scale = self.z2 * self.extent;
                                out.line_distances.resize(out.features.len(), None);
                                out.line_distances.push(Some(LineDistances {
                                    start: line.start * scale,
                                    end: line.end * scale,
                                    offset: line.offset,
                                }));
                            }
                        }
                        Geometry::LineString(coords)
                    }
                    _ => Geometry::MultiLineString(MultiLineString(kept.into_iter().map(|(_, l)| l).collect())),
                }
            }
            VtGeometry::Polygons(polygons) => {
                let mut parts: Parts<Polygon<i16>> = Parts::new();
                for polygon in polygons {
                    let Some(part) = self.polygon(&polygon.rings, &mut heights) else { continue };
                    // The polygon again, as it was before it was cut.
                    if let Some(polygon) = self.whole(polygon).and_then(|rings| self.polygon(rings, &mut None)) {
                        let (feature, part) = (out.features.len() as u32, parts.len() as u32);
                        out.whole_polygons.push(WholePolygon { feature, part, polygon });
                    }
                    parts.push(part);
                }
                match parts.len() {
                    0 => return,
                    1 => Geometry::Polygon(parts.swap_remove(0)),
                    _ => Geometry::MultiPolygon(MultiPolygon(parts.into_vec())),
                }
            }
        };
        if let Some(heights) = heights {
            out.heights.push(Arc::new(heights));
        }
        out.features.push(TileFeature { geometry: Some(geometry), properties, id: feature.id.clone() });
    }

    /// The rings of `polygon` before it was cut, if it was and the tile has
    /// it whole.
    fn whole<'a>(&self, polygon: &'a VtPolygon) -> Option<&'a [Ring]> {
        let whole = polygon.whole.as_ref().filter(|whole| Whole::is_under(whole.bbox, self.whole_under))?;
        Some(&whole.rings)
    }

    fn transform(&self, p: Vertex, heights: &mut Option<Heights>) -> Coord<i16> {
        if let Some(heights) = heights {
            heights.meters.push(p.meters);
        }
        Coord {
            x: ((p.x * self.z2 - self.x) * self.extent).round() as i16,
            y: ((p.y * self.z2 - self.y) * self.extent).round() as i16,
        }
    }

    /// Positions retained by simplification at this zoom.
    fn kept(&self, points: &[Vertex], heights: &mut Option<Heights>) -> Vec<Coord<i16>> {
        points.iter().filter(|p| p.min_zoom <= self.zoom).map(|&p| self.transform(p, heights)).collect()
    }

    /// The polygon of the rings larger than the tolerance, if any is.
    fn polygon(&self, rings: &[Ring], heights: &mut Option<Heights>) -> Option<Polygon<i16>> {
        let mut kept = rings.iter().enumerate().filter(|(_, ring)| ring.area > self.sq_tolerance).map(|(i, ring)| {
            let mut coords = self.kept(&ring.points, heights);
            if rewind(&mut coords, i == 0)
                && let Some(heights) = heights
            {
                let start = heights.meters.len() - coords.len();
                heights.meters[start..].reverse();
            }
            LineString(coords)
        });
        let exterior = kept.next()?;
        Some(Polygon::new(exterior, kept.collect()))
    }
}

/// `properties` with where along its whole line `line` starts and ends, as a
/// fraction of the line's length, in `mapbox_clip_start` and
/// `mapbox_clip_end`, unless they're there already. A line gradient reads
/// them.
fn with_clip_range(properties: &PropertyMap, line: &Line) -> PropertyMap {
    let mut properties = properties.clone();
    properties.entry("mapbox_clip_start".to_owned()).or_insert(Value::Double(line.start / line.length));
    properties.entry("mapbox_clip_end".to_owned()).or_insert(Value::Double(line.end / line.length));
    properties
}

/// Winds an outer ring clockwise and a hole counterclockwise, with y down,
/// as the vector tile spec wants, so that a fill layer can tell a polygon's
/// rings apart by their winding. This works on the rounded coordinates, so
/// that the winding holds for the coordinates the tile carries.
fn rewind(ring: &mut [Coord<i16>], outer: bool) -> bool {
    let mut area = 0i64;
    let mut j = ring.len().wrapping_sub(1);
    for (i, p) in ring.iter().enumerate() {
        let q = ring[j];
        area += (i64::from(p.x) - i64::from(q.x)) * (i64::from(p.y) + i64::from(q.y));
        j = i;
    }
    if (area > 0) == outer {
        ring.reverse();
        return true;
    }
    false
}
