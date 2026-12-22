//! Where a query's lines of sight meet the extrusions: against the roofs and
//! walls projected into the view.

use glam::Vec2;
use mln_engine::camera::TileCoordinate;
use mln_engine::geo::intersection_tests::{polygons_intersect, ring_contains, rings_cross};
use mln_engine::layer::{Hit, QueryRegion};
use mln_style::feature::{GeometryCollection, GeometryCoordinate, classify_rings, classify_rings_if};
use mln_style::geometry::Point;
use mln_style::types::FillExtrusionRoofShapeType;
use smallvec::SmallVec;

use crate::layers::fill_extrusion::bucket::{RoofStyle, polygon_centroid};
use crate::layers::fill_extrusion::rings::is_boundary_edge;
use crate::layers::shown::{Shown, distance_to_face};
use crate::layers::tessellator::Tessellator;

/// How a feature's extrusions stand.
pub(crate) struct Extrusion<'a> {
    /// The heights of the base and of the roof's top, in meters.
    pub(crate) base: f64,
    pub(crate) height: f64,
    pub(crate) roof: RoofStyle<'a>,
    /// The roof's height in meters, or one below 0 (`NO_NUMBER`) for a roof
    /// as high as its shape's pitch makes it.
    pub(crate) roof_height: f64,
    /// How far the layer moves them, in tile units.
    pub(crate) offset: Vec2,
}

/// The part of the tile a point's line of sight passes through between
/// the base and the roof. On a globe the line isn't straight in tile space,
/// and over terrain each polygon stands at a different elevation.
fn point_bounds(region: &QueryRegion<'_>, extrusion: &Extrusion<'_>) -> Option<(Vec2, Vec2)> {
    let [point] = region.screen else { return None };
    if region.ground.is_some() || extrusion.roof.shape != FillExtrusionRoofShapeType::Flat {
        return None;
    }
    let (near, far) = region.view.line_of_sight(point)?;
    if !(near.z > extrusion.height && far.z < extrusion.base) {
        return None;
    }
    let at = |z| {
        let p = near.lerp(far, (z - near.z) / (far.z - near.z));
        let p = TileCoordinate::to_geometry_coordinate(region.projector.tile_id(), &Point::new(p.x, p.y));
        if [p.x, p.y].iter().any(|&v| v == i16::MIN || v == i16::MAX) {
            return None;
        }
        Some(Vec2::new(f32::from(p.x), f32::from(p.y)) - extrusion.offset)
    };
    let a = at(extrusion.base)?;
    let b = at(extrusion.height)?;
    // Allow for truncation to tile units at both ends and rounding to
    // screen pixels in the hit test.
    let pad = Vec2::splat(2.0);
    Some((a.min(b) - pad, a.max(b) + pad))
}

/// Where `region`'s query meets the extrusions of the polygons of
/// `geometry`, which stand as `extrusion` says: at the distance from the
/// camera of the nearest roof or wall it meets ([`distance_to_face`]). Over
/// terrain, each polygon stands on the ground under its centroid, as the layer
/// draws it, its base 10 m lower where it is at the ground. Like the layer, it
/// has no walls along the lines the tile was clipped at.
pub(crate) fn hit(region: &QueryRegion<'_>, geometry: &GeometryCollection, extrusion: &Extrusion<'_>) -> Hit {
    // A single feature may group buildings across the entire tile. Only
    // project the roofs and walls of footprints the ray can reach.
    let polygons = if let Some((min, max)) = point_bounds(region, extrusion) {
        classify_rings_if(geometry, |ring| {
            let mut lo = Vec2::splat(f32::INFINITY);
            let mut hi = Vec2::splat(f32::NEG_INFINITY);
            for p in ring {
                let v = Vec2::new(f32::from(p.x), f32::from(p.y));
                lo = lo.min(v);
                hi = hi.max(v);
            }
            lo.cmple(max).all() && hi.cmpge(min).all()
        })
    } else {
        classify_rings(geometry)
    };
    if polygons.is_empty() {
        return Hit::Miss;
    }
    let Extrusion { base, height, offset, .. } = *extrusion;
    let size = region.view.size();
    // A point or the five corners of a closed box fit inline.
    let query: SmallVec<[Vec2; 5]> =
        region.screen.iter().map(|p| Vec2::new(p.x as f32, size.height as f32 - p.y as f32)).collect();
    let show = |p: &GeometryCoordinate, elevation: f64| {
        let point = Point::new(f64::from(p.x) + f64::from(offset.x), f64::from(p.y) + f64::from(offset.y));
        let projected = region.projector.project(&point, elevation);
        let at = Vec2::new(
            (projected.point.x as f32 + 1.0) * size.width as f32 * 0.5,
            (projected.point.y as f32 + 1.0) * size.height as f32 * 0.5,
        );
        Shown { at, distance: projected.signed_distance_from_camera }
    };
    let positions = |ring: &[Shown]| ring.iter().map(|p| p.at).collect::<Vec<_>>();

    let mut nearest = f64::INFINITY;
    for polygon in polygons {
        let [x, y] = polygon_centroid(&polygon);
        let ground = region.ground_height(GeometryCoordinate::new(x, y));
        let base = if region.ground.is_some() && base == 0.0 { -10.0 } else { base };
        // A roof that isn't flat: the triangles of its surface, and the
        // walls that rise to it.
        let pitched = Tessellator::with_shared(|tessellator| {
            let laid_out = extrusion.roof.lay_out(&polygon, &region.tile_id.canonical, [x, y], tessellator)?;
            let roof_height = if extrusion.roof_height < 0.0 { laid_out.pitch_height() } else { extrusion.roof_height };
            let roof_height = roof_height.min((height - extrusion.base).max(0.0));
            if roof_height == 0.0 && !laid_out.roof.downward.is_empty() {
                return None;
            }
            let top = |p: &GeometryCoordinate, fraction: f32| {
                show(p, ground + height - roof_height * (1.0 - f64::from(fraction)))
            };
            let roof = laid_out.roof;
            let mut nearest = f64::INFINITY;
            for triangle in &roof.triangles {
                let face = triangle.map(|i| {
                    let vertex = roof.vertices[i as usize];
                    top(&vertex.at, vertex.fraction)
                });
                if polygons_intersect(&query, &face.map(|p| p.at)) {
                    nearest = nearest.min(distance_to_face(&query, &face));
                }
            }
            for (ring, rises) in roof.rings() {
                for (edge, rise) in ring.windows(2).zip(rises.windows(2)) {
                    let (a, b) = (edge[0], edge[1]);
                    if a == b || is_boundary_edge(a, b) {
                        continue;
                    }
                    let face = [top(&a, rise[0]), top(&b, rise[1]), show(&b, ground + base), show(&a, ground + base)];
                    if polygons_intersect(&query, &face.map(|p| p.at)) {
                        nearest = nearest.min(distance_to_face(&query, &face));
                    }
                }
            }
            Some(nearest)
        });
        if let Some(pitched) = pitched {
            nearest = nearest.min(pitched);
            continue;
        }
        let rings: SmallVec<[(Vec<Shown>, Vec<Shown>); 1]> = polygon
            .iter()
            .map(|ring| {
                let shown = |elevation| ring.iter().map(|p| show(p, ground + elevation)).collect::<Vec<_>>();
                (shown(base), shown(height))
            })
            .collect();

        let roof: SmallVec<[Vec<Vec2>; 1]> = rings.iter().map(|(_, top)| positions(top)).collect();
        if meets_roof(&query, &roof)
            && let Some((_, outer)) = rings.first()
        {
            nearest = nearest.min(distance_to_face(&query, outer));
        }
        for (ring, (bottom, top)) in polygon.iter().zip(&rings) {
            for i in 0..top.len() {
                let j = (i + 1) % top.len();
                if ring[i] == ring[j] || is_boundary_edge(ring[i], ring[j]) {
                    continue;
                }
                let face = [top[i], top[j], bottom[j], bottom[i]];
                if polygons_intersect(&query, &face.map(|p| p.at)) {
                    nearest = nearest.min(distance_to_face(&query, &face));
                }
            }
        }
    }
    if nearest.is_finite() { Hit::At(nearest) } else { Hit::Miss }
}

/// Whether `query` meets the roof of `rings`, an outer ring and its holes,
/// as the view shows them: it meets the outer ring and doesn't lie inside a
/// hole.
fn meets_roof(query: &[Vec2], rings: &[Vec<Vec2>]) -> bool {
    let Some((outer, holes)) = rings.split_first() else {
        return false;
    };
    polygons_intersect(query, outer)
        && !holes.iter().any(|hole| query.iter().all(|&p| ring_contains(hole, p)) && !rings_cross(query, hole))
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::meets_roof;

    #[test]
    fn a_query_in_a_courtyard_misses_the_roof() {
        let square = |min: f32, max: f32| {
            vec![Vec2::new(min, min), Vec2::new(max, min), Vec2::new(max, max), Vec2::new(min, max)]
        };
        let roof = [square(0.0, 10.0), square(3.0, 7.0)];
        assert!(!meets_roof(&[Vec2::splat(5.0)], &roof));
        assert!(!meets_roof(&square(4.0, 6.0), &roof));
        assert!(meets_roof(&[Vec2::splat(1.0)], &roof));
        assert!(meets_roof(&square(2.0, 6.0), &roof));
        assert!(meets_roof(&square(-1.0, 11.0), &roof));
    }
}
