// Polygon fixup runs on `i_overlay` natively and on a compact planar
// even-odd arrangement on wasm32. Ring classification and the conversions to
// and from longitude/latitude are in `mln_style::feature`, where expressions
// reach them.

#[cfg(not(target_family = "wasm"))]
use i_overlay::core::fill_rule::FillRule;
#[cfg(not(target_family = "wasm"))]
use i_overlay::core::overlay::{Overlay, ShapeType};
#[cfg(not(target_family = "wasm"))]
use i_overlay::core::overlay_rule::OverlayRule;
#[cfg(not(target_family = "wasm"))]
use i_overlay::i_float::int::point::IntPoint;
use mln_style::crs::WorldMapping;
#[cfg(not(target_family = "wasm"))]
use mln_style::feature::GeometryCoordinates;
use mln_style::feature::{Feature, GeometryCollection, GeometryTileFeature, convert_geometry, signed_area};
#[cfg(not(target_family = "wasm"))]
use mln_style::geometry::Point;
use mln_style::tile_id::CanonicalTileID;

use crate::tile::TileError;

/// Repairs the rings of a polygon from a version 1 vector tile, whose spec
/// doesn't require them to be wound or simple: unions them with an even-odd
/// fill. Gives each polygon's outer ring, wound clockwise with y down as
/// version 2 wants, followed by its holes, wound the other way; every ring
/// is closed.
#[must_use]
pub(crate) fn fixup_polygons(rings: &GeometryCollection) -> GeometryCollection {
    #[cfg(not(target_family = "wasm"))]
    {
        let mut overlay = Overlay::new(rings.iter().map(Vec::len).sum());
        for ring in rings.iter() {
            overlay
                .add_path_iter(ring.iter().map(|p| IntPoint::new(i32::from(p.x), i32::from(p.y))), ShapeType::Subject);
        }

        let mut result = GeometryCollection::new();
        for shape in overlay.overlay(OverlayRule::Subject, FillRule::EvenOdd) {
            for contour in shape {
                // The union's vertices lie within the input's bounding box, so
                // they fit an i16.
                let mut ring: GeometryCoordinates =
                    contour.iter().map(|p| Point::new(p.x as i16, p.y as i16)).collect();
                if let Some(&first) = ring.first() {
                    ring.push(first);
                }
                result.push(ring);
            }
        }
        result
    }
    #[cfg(target_family = "wasm")]
    {
        compact_fixup::fixup_polygons_compact(rings)
    }
}

/// Compact planar-arrangement even-odd polygon union for wasm32 (avoids
/// linking the ~110 KiB `i_overlay` crate solely for MVT v1 polygons).
#[cfg(any(target_family = "wasm", test))]
mod compact_fixup {
    use mln_style::feature::{GeometryCollection, GeometryCoordinates, signed_area};
    use mln_style::geometry::Point;

    #[derive(Clone, Copy)]
    struct Seg {
        a: [f64; 2],
        b: [f64; 2],
    }

    fn cross(o: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    }

    fn point_in_rings(p: [f64; 2], rings: &[Vec<[f64; 2]>]) -> bool {
        let mut inside = false;
        for ring in rings {
            inside ^= point_in_ring(p, ring);
        }
        inside
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn point_in_ring(p: [f64; 2], ring: &[[f64; 2]]) -> bool {
        let mut inside = false;
        let n = ring.len();
        for i in 0..n {
            let a = ring[i];
            let b = ring[(i + 1) % n];
            if (a[1] > p[1]) != (b[1] > p[1]) {
                let x_int = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
                if p[0] < x_int {
                    inside = !inside;
                }
            }
        }
        inside
    }

    fn ring_area_f64(ring: &[[f64; 2]]) -> f64 {
        let mut sum = 0.0;
        let n = ring.len();
        for i in 0..n {
            let a = ring[i];
            let b = ring[(i + 1) % n];
            sum += a[0] * b[1] - b[0] * a[1];
        }
        sum * 0.5
    }

    /// Returns a point slightly to the LEFT of the longest directed edge of
    /// `ring`. In y-down coordinates, the left side of a CW cycle (`area > 0`)
    /// is its interior, and the left side of a CCW cycle (`area < 0`) is its
    /// exterior.
    #[cfg_attr(target_family = "wasm", inline(never))]
    fn sample_left_point(ring: &[[f64; 2]], want_inside: bool) -> [f64; 2] {
        let n = ring.len();
        let mut best_len2 = -1.0;
        let mut best_mid = ring[0];
        let mut best_dir = [1.0, 0.0];
        for i in 0..n {
            let a = ring[i];
            let b = ring[(i + 1) % n];
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let len2 = dx * dx + dy * dy;
            if len2 > best_len2 {
                best_len2 = len2;
                best_mid = [f64::midpoint(a[0], b[0]), f64::midpoint(a[1], b[1])];
                best_dir = [dx, dy];
            }
        }
        let len = best_len2.sqrt().max(1e-9);
        let nx = -best_dir[1] / len;
        let ny = best_dir[0] / len;
        for eps in [1e-3, 1e-4, 1e-5, 1e-6] {
            let candidate = [best_mid[0] + nx * eps, best_mid[1] + ny * eps];
            if point_in_ring(candidate, ring) == want_inside {
                return candidate;
            }
        }
        [best_mid[0] + nx * 1e-6, best_mid[1] + ny * 1e-6]
    }

    fn push_collinear_splits(dst: &mut Vec<f64>, origin: [f64; 2], dx: f64, dy: f64, len_sq: f64, pts: [[f64; 2]; 2]) {
        for pt in pts {
            let t = ((pt[0] - origin[0]) * dx + (pt[1] - origin[1]) * dy) / len_sq;
            if t > 1e-7 && t < 1.0 - 1e-7 {
                dst.push(t);
            }
        }
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn intern_vert(p: [f64; 2], verts: &mut Vec<[f64; 2]>) -> usize {
        let q = [(p[0] * 64.0).round() / 64.0, (p[1] * 64.0).round() / 64.0];
        if let Some(idx) = verts.iter().position(|&v| v == q) {
            idx
        } else {
            let idx = verts.len();
            verts.push(q);
            idx
        }
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn to_ring(pts: &[[f64; 2]], want_positive: bool) -> Option<GeometryCoordinates> {
        let mut ring: GeometryCoordinates = Vec::with_capacity(pts.len() + 1);
        for p in pts {
            let q = Point::new(p[0].round() as i16, p[1].round() as i16);
            if ring.last() != Some(&q) {
                ring.push(q);
            }
        }
        while ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        if ring.len() < 3 {
            return None;
        }
        let first = ring[0];
        ring.push(first);
        let area = signed_area(&ring);
        if area == 0.0 {
            return None;
        }
        if (area > 0.0) != want_positive {
            ring.reverse();
        }
        Some(ring)
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    pub(super) fn fixup_polygons_compact(rings: &GeometryCollection) -> GeometryCollection {
        // Normalize input rings to closed f64 polylines.
        let mut orig_rings: Vec<Vec<[f64; 2]>> = Vec::with_capacity(rings.len());
        let mut segs: Vec<Seg> = Vec::new();
        for ring in rings.iter() {
            if ring.len() < 3 {
                continue;
            }
            let mut pts: Vec<[f64; 2]> = Vec::with_capacity(ring.len() + 1);
            for p in ring {
                pts.push([f64::from(p.x), f64::from(p.y)]);
            }
            if pts.first() != pts.last() {
                pts.push(pts[0]);
            }
            for pair in pts.windows(2) {
                if pair[0] != pair[1] {
                    segs.push(Seg { a: pair[0], b: pair[1] });
                }
            }
            orig_rings.push(pts);
        }
        if segs.is_empty() {
            return GeometryCollection::new();
        }

        // Quantize vertices to a fine grid (1/64 tile unit) and collect
        // undirected atomic edges by splitting each segment against all others.
        let mut verts: Vec<[f64; 2]> = Vec::new();
        let mut edges: Vec<(usize, usize)> = Vec::new();
        let mut ts: Vec<f64> = Vec::new();
        for (i, &s1) in segs.iter().enumerate() {
            ts.clear();
            let (min_x1, max_x1) = (s1.a[0].min(s1.b[0]), s1.a[0].max(s1.b[0]));
            let (min_y1, max_y1) = (s1.a[1].min(s1.b[1]), s1.a[1].max(s1.b[1]));
            let dx1 = s1.b[0] - s1.a[0];
            let dy1 = s1.b[1] - s1.a[1];
            let len1_sq = dx1 * dx1 + dy1 * dy1;
            for (j, &s2) in segs.iter().enumerate() {
                if i == j
                    || s2.a[0].max(s2.b[0]) < min_x1 - 1e-7
                    || s2.a[0].min(s2.b[0]) > max_x1 + 1e-7
                    || s2.a[1].max(s2.b[1]) < min_y1 - 1e-7
                    || s2.a[1].min(s2.b[1]) > max_y1 + 1e-7
                {
                    continue;
                }
                let dx2 = s2.b[0] - s2.a[0];
                let dy2 = s2.b[1] - s2.a[1];
                let denom = dx1 * dy2 - dy1 * dx2;
                if denom.abs() > 1e-9 {
                    let rx = s2.a[0] - s1.a[0];
                    let ry = s2.a[1] - s1.a[1];
                    let t = (rx * dy2 - ry * dx2) / denom;
                    let u = (rx * dy1 - ry * dx1) / denom;
                    if (-1e-7..=1.0 + 1e-7).contains(&u) && t > 1e-7 && t < 1.0 - 1e-7 {
                        ts.push(t);
                    }
                } else if cross(s1.a, s1.b, s2.a).abs() < 1e-6 * len1_sq.sqrt() {
                    push_collinear_splits(&mut ts, s1.a, dx1, dy1, len1_sq, [s2.a, s2.b]);
                }
            }
            mln_style::sort::sort_by(&mut ts, f64::total_cmp);
            let mut prev = intern_vert(s1.a, &mut verts);
            for &t in &ts {
                let next = intern_vert([s1.a[0] + t * dx1, s1.a[1] + t * dy1], &mut verts);
                if next != prev {
                    edges.push(if prev < next { (prev, next) } else { (next, prev) });
                    prev = next;
                }
            }
            let end = intern_vert(s1.b, &mut verts);
            if end != prev {
                edges.push(if prev < end { (prev, end) } else { (end, prev) });
            }
        }

        // Cancel pairs of identical undirected edges in place (even-odd symmetric diff).
        mln_style::sort::sort(&mut edges);
        let (mut r, mut w) = (0, 0);
        while r < edges.len() {
            if r + 1 < edges.len() && edges[r] == edges[r + 1] {
                r += 2;
            } else {
                edges[w] = edges[r];
                w += 1;
                r += 1;
            }
        }
        edges.truncate(w);
        if edges.is_empty() {
            return GeometryCollection::new();
        }

        // Half-edges: 2*k = u->v, 2*k+1 = v->u. Sort by (origin, outgoing angle).
        let num_he = edges.len() * 2;
        let he_endpoints = |he: usize| {
            let (u, v) = edges[he >> 1];
            if he & 1 == 0 { (u, v) } else { (v, u) }
        };
        let mut order: Vec<usize> = (0..num_he).collect();
        mln_style::sort::sort_by(&mut order, |&a, &b| {
            let (ua, va) = he_endpoints(a);
            let (ub, vb) = he_endpoints(b);
            ua.cmp(&ub).then_with(|| {
                let ang = |u: usize, v: usize| (verts[v][1] - verts[u][1]).atan2(verts[v][0] - verts[u][0]);
                ang(ua, va).total_cmp(&ang(ub, vb))
            })
        });

        // For each half-edge `e` arriving at `v`, the next half-edge along the
        // minimal face to its LEFT (in y-down, CW interior) is the outgoing
        // half-edge immediately BEFORE `twin(e)` in angle order at `v`.
        let mut next_he = vec![0usize; num_he];
        let mut start_idx = 0;
        while start_idx < num_he {
            let u = he_endpoints(order[start_idx]).0;
            let mut end_idx = start_idx + 1;
            while end_idx < num_he && he_endpoints(order[end_idx]).0 == u {
                end_idx += 1;
            }
            let group = &order[start_idx..end_idx];
            let deg = group.len();
            for pos in 0..deg {
                let incoming = group[pos] ^ 1;
                let prev_pos = if pos == 0 { deg - 1 } else { pos - 1 };
                next_he[incoming] = group[prev_pos];
            }
            start_idx = end_idx;
        }

        // Trace all face cycles, marking visited edges with `usize::MAX`.
        let mut outers: Vec<Vec<[f64; 2]>> = Vec::new();
        let mut outer_areas: Vec<f64> = Vec::new();
        let mut holes: Vec<Vec<[f64; 2]>> = Vec::new();
        for start in 0..num_he {
            if next_he[start] == usize::MAX {
                continue;
            }
            let mut cur = start;
            let mut cycle: Vec<[f64; 2]> = Vec::new();
            while next_he[cur] != usize::MAX {
                let nxt = next_he[cur];
                next_he[cur] = usize::MAX;
                cycle.push(verts[he_endpoints(cur).0]);
                cur = nxt;
            }
            if cycle.len() < 3 {
                continue;
            }
            let area = ring_area_f64(&cycle);
            if area.abs() < 1e-3 {
                continue;
            }
            if area > 0.0 {
                if point_in_rings(sample_left_point(&cycle, true), &orig_rings) {
                    outers.push(cycle);
                    outer_areas.push(area);
                }
            } else if point_in_rings(sample_left_point(&cycle, false), &orig_rings) {
                holes.push(cycle);
            }
        }

        // Assign each hole to the smallest enclosing outer ring.
        let mut hole_owner = vec![usize::MAX; holes.len()];
        for (h, hole) in holes.iter().enumerate() {
            let probe = hole[0];
            let mut best_area = f64::INFINITY;
            for (i, outer) in outers.iter().enumerate() {
                if outer_areas[i] < best_area && point_in_ring(probe, outer) {
                    best_area = outer_areas[i];
                    hole_owner[h] = i;
                }
            }
        }

        let mut result = GeometryCollection::new();
        for (i, outer) in outers.iter().enumerate() {
            if let Some(outer_ring) = to_ring(outer, true) {
                result.push(outer_ring);
                for (h, hole) in holes.iter().enumerate() {
                    if hole_owner[h] == i
                        && let Some(hole_ring) = to_ring(hole, false)
                    {
                        result.push(hole_ring);
                    }
                }
            }
        }
        result
    }
}

/// Truncates `polygon` to its `max_holes` largest inner rings by absolute
/// area. The order of the kept rings is unspecified, and so is which of
/// several rings tied at the cut is kept.
pub fn limit_holes(polygon: &mut GeometryCollection, max_holes: u32) {
    let max_holes = max_holes as usize;
    if polygon.len() > 1 + max_holes {
        mln_style::sort::sort_by(&mut polygon[1..], |a, b| signed_area(b).abs().total_cmp(&signed_area(a).abs()));
        polygon.truncate(1 + max_holes);
    }
}

/// Converts a feature of `tile_id` whose geometry is `geometries` to a
/// `Feature` in longitude/latitude, with its properties and id: through
/// `world`, the mapping of the map whose tile it is, from that map's world
/// square. Fails as [`convert_geometry`] does.
pub(crate) fn convert_feature(
    feature: &dyn GeometryTileFeature,
    geometries: &GeometryCollection,
    tile_id: &CanonicalTileID,
    world: &WorldMapping,
) -> Result<Feature<f64>, TileError> {
    let geometry = convert_geometry(feature.feature_type(), geometries, tile_id, world)?;
    let mut converted = Feature::new(geometry);
    converted.properties = feature.properties().into_owned();
    converted.id = feature.id();
    Ok(converted)
}

#[cfg(test)]
mod tests {
    use mln_style::feature::classify_rings;

    use super::*;

    fn ring(points: &[(i16, i16)]) -> GeometryCoordinates {
        points.iter().map(|&(x, y)| Point::new(x, y)).collect()
    }

    fn collection(rings: &[&[(i16, i16)]]) -> GeometryCollection {
        GeometryCollection::from(rings.iter().map(|r| ring(r)).collect::<Vec<_>>())
    }

    fn test_signed_area(ring: &GeometryCoordinates) -> f64 {
        signed_area(ring)
    }

    /// The (outer ring, hole count) of each polygon, with every ring
    /// closed and wound as `fixup_polygons` promises.
    fn fixed_polygons(rings: &[&[(i16, i16)]]) -> Vec<(GeometryCoordinates, usize)> {
        let fixed = fixup_polygons(&collection(rings));
        let polygons = classify_rings(&fixed);
        for polygon in &polygons {
            for (i, ring) in polygon.iter().enumerate() {
                assert_eq!(ring.first(), ring.last(), "{ring:?}");
                assert_eq!(signed_area(ring) > 0.0, i == 0, "{ring:?}");
            }
        }
        polygons.iter().map(|polygon| (polygon[0].clone(), polygon.len() - 1)).collect()
    }

    fn fixed_polygons_compact(rings: &[&[(i16, i16)]]) -> Vec<(GeometryCoordinates, usize)> {
        let fixed = compact_fixup::fixup_polygons_compact(&collection(rings));
        let polygons = classify_rings(&fixed);
        for polygon in &polygons {
            for (i, ring) in polygon.iter().enumerate() {
                assert_eq!(ring.first(), ring.last(), "{ring:?}");
                assert_eq!(signed_area(ring) > 0.0, i == 0, "{ring:?}");
            }
        }
        polygons.iter().map(|polygon| (polygon[0].clone(), polygon.len() - 1)).collect()
    }

    #[test]
    fn fixup_polygons_rewinds_rings() {
        // Two outer rings wound opposite ways, and a hole wound as its
        // outer ring is.
        let input: &[&[(i16, i16)]] = &[
            &[(0, 0), (0, 40), (40, 40), (40, 0), (0, 0)],
            &[(10, 10), (10, 20), (20, 20), (20, 10), (10, 10)],
            &[(50, 0), (90, 0), (90, 40), (50, 40), (50, 0)],
        ];
        for polygons in [fixed_polygons(input), fixed_polygons_compact(input)] {
            assert_eq!(polygons.len(), 2);
            let mut holes: Vec<usize> = polygons.iter().map(|(_, holes)| *holes).collect();
            holes.sort_unstable();
            assert_eq!(holes, [0, 1]);
        }
    }

    #[test]
    fn fixup_polygons_splits_a_self_intersecting_ring() {
        let input: &[&[(i16, i16)]] = &[&[(0, 0), (20, 20), (20, 0), (0, 20), (0, 0)]];
        for polygons in [fixed_polygons(input), fixed_polygons_compact(input)] {
            assert_eq!(polygons.len(), 2);
            for (outer, holes) in &polygons {
                assert_eq!(*holes, 0);
                assert_eq!(outer.len(), 4, "a closed triangle: {outer:?}");
                // Twice the triangle's area.
                assert_eq!(signed_area(outer), 200.0);
            }
        }
    }

    #[test]
    fn limit_holes_keeps_the_largest_holes_in_any_order() {
        let outer: &[(i16, i16)] = &[(0, 0), (0, 40), (40, 40), (40, 0), (0, 0)];
        let small: &[(i16, i16)] = &[(30, 30), (32, 30), (32, 32), (30, 30)];
        let large: &[(i16, i16)] = &[(10, 10), (20, 10), (20, 20), (10, 10)];
        for rings in [[outer, small, large], [outer, large, small]] {
            let mut polygon = collection(&rings);
            limit_holes(&mut polygon, 1);
            assert_eq!(polygon.len(), 2);
            assert_eq!((polygon[0][0].x, polygon[1][0].x), (0, 10));
        }
    }

    #[test]
    fn limit_holes_compares_the_areas_of_holes_wound_either_way() {
        let mut polygon = collection(&[
            &[
                (7336, -248),
                (7304, -248),
                (7272, -168),
                (7176, -200),
                (7080, -136),
                (7048, -56),
                (7128, -8),
                (7176, -56),
                (7288, -56),
                (7316, 0),
                (6918, 0),
                (6904, -40),
                (6984, -72),
                (6952, -88),
                (6952, -168),
                (6888, -88),
                (6856, -88),
                (6856, -8),
                (6872, 0),
                (6170, 0),
                (6184, -40),
                (6136, -72),
                (6104, -56),
                (6132, 0),
                (6028, 0),
                (6104, -152),
                (6184, -200),
                (6206, -256),
                (6272, -256),
                (6264, -248),
                (6248, -120),
                (6280, -136),
                (6280, -232),
                (6288, -256),
                (6790, -256),
                (6792, -248),
                (6800, -256),
                (7058, -256),
                (7064, -248),
                (7096, -256),
                (7338, -256),
                (7336, -248),
            ],
            &[(6344, -104), (6264, -8), (6392, -72), (6360, -200), (6344, -104)],
            &[(6744, -24), (6760, -72), (6728, -104), (6744, -24)],
            &[(6616, -104), (6648, -88), (6632, -72), (6664, -56), (6664, -120), (6616, -104)],
        ]);

        let original = polygon.clone();

        assert_eq!(polygon.len(), 4);
        assert_eq!(test_signed_area(&polygon[0]), 515_360.0);
        assert_eq!(test_signed_area(&polygon[1]), -12288.0);
        assert_eq!(test_signed_area(&polygon[2]), -2048.0);
        assert_eq!(test_signed_area(&polygon[3]), -3072.0);

        limit_holes(&mut polygon, 2);

        assert_eq!(polygon.len(), 3);
        assert_eq!(original[0], polygon[0]);
        assert!(polygon[1..].contains(&original[1]));
        assert!(polygon[1..].contains(&original[3]));
    }
}
