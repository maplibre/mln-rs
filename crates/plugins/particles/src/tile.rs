//! Tile-worker geometry layout for `org.maplibre.particles`.
//!
//! Each emitted particle slot is one GPU instance ([`ParticleInstance`]) rather
//! than four duplicated quad vertices, cutting tile memory and paint-binder
//! rows by 4× and removing 16-bit index chunking limits.

use mln_plugin::{
    DrawRange, FeatureId, FeatureType, MapMode, PointI16, Result, TILE_EXTENT, TileBuildCx, TileGeometryBuilder, TileId,
};

/// Maximum particle slots emitted per point feature.
pub(crate) const POINT_SLOTS: u32 = 256;

/// Target spacing between line particle slots in tile units (`32` = 2 px at canonical zoom).
pub(crate) const LINE_SLOT_SPACING: f32 = 32.0;

/// Grid cell size for polygon interior sampling in tile units (`128` = 8 px at canonical zoom).
pub(crate) const POLYGON_CELL: i32 = 128;

/// Cap on particle instances emitted per tile.
pub(crate) const MAX_PARTICLES_PER_TILE: usize = 65_536;

/// Per-instance vertex layout for `org.maplibre.particles` (24 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ParticleInstance {
    /// `[anchor_x, anchor_y, extent_tile_units, line_azimuth_rad]`.
    pub(crate) emit_pos: [f32; 4],
    /// `[slot * 4 + kind, feature_seed_24bit]`.
    /// `kind`: `0` point, `1` line, `2` polygon.
    pub(crate) emit_meta: [f32; 2],
}

/// Decodes the parallel `[i16; 2]` ground-sample anchors stored in tile metadata.
#[must_use]
pub(crate) fn decode_anchors(metadata: &[u8]) -> Vec<PointI16> {
    metadata
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| PointI16::new(i16::from_ne_bytes([chunk[0], chunk[1]]), i16::from_ne_bytes([chunk[2], chunk[3]])))
        .collect()
}

/// FNV-1a mix for deterministic 64-bit tile + feature seeding.
fn mix_u64(mut h: u64, v: u64) -> u64 {
    h ^= v;
    h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^ (h >> 30)
}

/// Computes a deterministic 24-bit feature seed from `tile_id`, optional
/// `FeatureId`, and a fallback geometry anchor.
#[must_use]
pub(crate) fn feature_seed_24(
    tile_id: TileId,
    id: Option<&FeatureId>,
    fallback_anchor: [i32; 2],
    feature_idx: usize,
) -> u32 {
    let mut h = 0x517C_C1B7_2722_0A95_u64;
    h = mix_u64(h, u64::from(tile_id.canonical_z));
    h = mix_u64(h, u64::from(tile_id.canonical_x));
    h = mix_u64(h, u64::from(tile_id.canonical_y));
    match id {
        Some(FeatureId::U64(v)) => {
            h = mix_u64(h, 1);
            h = mix_u64(h, *v);
        }
        Some(FeatureId::I64(v)) => {
            h = mix_u64(h, 2);
            h = mix_u64(h, *v as u64);
        }
        Some(FeatureId::String(s)) => {
            h = mix_u64(h, 3);
            for &b in s.as_bytes() {
                h = mix_u64(h, u64::from(b));
            }
        }
        None => {
            h = mix_u64(h, 4);
            h = mix_u64(h, fallback_anchor[0] as u64);
            h = mix_u64(h, fallback_anchor[1] as u64);
            h = mix_u64(h, feature_idx as u64);
        }
    }
    ((h >> 40) as u32) & 0x00FF_FFFF
}

/// Clips a line segment `(a, b)` to `[0, TILE_EXTENT] × [0, TILE_EXTENT]` using
/// Liang-Barsky. Returns clipped endpoints `(p0, p1)` if a non-empty portion
/// lies inside the tile.
#[must_use]
pub(crate) fn clip_segment_to_tile(a: [f32; 2], b: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let extent = TILE_EXTENT as f32;
    let mut t0 = 0.0_f32;
    let mut t1 = 1.0_f32;

    let checks = [(-dx, a[0]), (dx, extent - a[0]), (-dy, a[1]), (dy, extent - a[1])];
    for (p, q) in checks {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    if t1 < t0 {
        return None;
    }
    Some(([a[0] + dx * t0, a[1] + dy * t0], [a[0] + dx * t1, a[1] + dy * t1]))
}

/// Point-in-polygon even-odd test across all rings of a polygon feature.
#[must_use]
pub(crate) fn point_in_rings(rings: &[&[PointI16]], px: f32, py: f32) -> bool {
    let mut inside = false;
    for ring in rings {
        if ring.len() < 3 {
            continue;
        }
        let mut j = ring.len() - 1;
        for (i, &pi) in ring.iter().enumerate() {
            let pj = ring[j];
            let iy = f32::from(pi.y);
            let jy = f32::from(pj.y);
            if (iy > py) != (jy > py) {
                let ix = f32::from(pi.x);
                let jx = f32::from(pj.x);
                let x_cross = (jx - ix) * (py - iy) / (jy - iy) + ix;
                if px < x_cross {
                    inside = !inside;
                }
            }
            j = i;
        }
    }
    inside
}

/// Thinning budgets when a tile's raw slot count exceeds `cap`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ThinningPlan {
    /// Maximum point slot rank kept (`0..max_point_slots`).
    pub(crate) max_point_slots: u32,
    /// Probability in `[0, 1]` of keeping each line/polygon slot.
    pub(crate) area_keep_ratio: f64,
}

/// Computes a fair thinning plan sharing `cap` between point features and
/// line/polygon slots so neither class starves the other in mixed tiles.
#[must_use]
pub(crate) fn compute_thinning_plan(point_features: usize, line_poly_slots: usize, cap: usize) -> ThinningPlan {
    let full_point_slots = point_features.saturating_mul(POINT_SLOTS as usize);
    if full_point_slots.saturating_add(line_poly_slots) <= cap {
        return ThinningPlan { max_point_slots: POINT_SLOTS, area_keep_ratio: 1.0 };
    }
    if point_features == 0 {
        let ratio = if line_poly_slots == 0 { 1.0 } else { (cap as f64 / line_poly_slots as f64).clamp(0.0, 1.0) };
        return ThinningPlan { max_point_slots: POINT_SLOTS, area_keep_ratio: ratio };
    }
    let point_budget = (cap / 2).max(cap.saturating_sub(line_poly_slots));
    let max_point_slots = (point_budget / point_features).clamp(1, POINT_SLOTS as usize) as u32;
    let used_point_slots = point_features.saturating_mul(max_point_slots as usize);
    let remaining = cap.saturating_sub(used_point_slots);
    let area_keep_ratio =
        if line_poly_slots == 0 { 1.0 } else { (remaining as f64 / line_poly_slots as f64).clamp(0.0, 1.0) };
    ThinningPlan { max_point_slots, area_keep_ratio }
}

fn in_half_open_tile(x: f32, y: f32) -> bool {
    (0.0..TILE_EXTENT as f32).contains(&x) && (0.0..TILE_EXTENT as f32).contains(&y)
}

fn clamp_anchor_i16(x: f32, y: f32) -> [i16; 2] {
    [
        x.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16,
        y.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16,
    ]
}

struct SlotSink {
    plan: ThinningPlan,
    cap: usize,
    area_cursor: f64,
    instances: Vec<ParticleInstance>,
    anchors: Vec<[i16; 2]>,
}

impl SlotSink {
    fn new(plan: ThinningPlan, cap: usize, capacity: usize) -> Self {
        Self {
            plan,
            cap,
            area_cursor: 0.0,
            instances: Vec::with_capacity(capacity),
            anchors: Vec::with_capacity(capacity),
        }
    }

    fn push(&mut self, instance: ParticleInstance, anchor: [i16; 2]) -> bool {
        if self.instances.len() >= self.cap {
            return false;
        }
        self.instances.push(instance);
        self.anchors.push(anchor);
        true
    }

    fn accept_area_slot(&mut self) -> bool {
        self.area_cursor += self.plan.area_keep_ratio;
        if self.area_cursor < 1.0 {
            return false;
        }
        self.area_cursor -= 1.0;
        true
    }
}

fn emit_feature_slots(
    feature_type: FeatureType,
    rings: &[&[PointI16]],
    all_points: bool,
    seed: u32,
    sink: &mut SlotSink,
) {
    let seed_f = seed as f32;
    match feature_type {
        FeatureType::Point => {
            for ring in rings {
                for &p in *ring {
                    let px = f32::from(p.x);
                    let py = f32::from(p.y);
                    if !all_points && !in_half_open_tile(px, py) {
                        continue;
                    }
                    let anchor = [p.x, p.y];
                    for slot in 0..sink.plan.max_point_slots {
                        let instance =
                            ParticleInstance { emit_pos: [px, py, 0.0, 0.0], emit_meta: [(slot * 4) as f32, seed_f] };
                        if !sink.push(instance, anchor) {
                            return;
                        }
                    }
                }
            }
        }
        FeatureType::LineString => {
            if sink.plan.area_keep_ratio <= 0.0 {
                return;
            }
            let mut slot_idx = 0u32;
            for ring in rings {
                if ring.len() < 2 {
                    continue;
                }
                let mut carry = 0.0_f32;
                for pair in ring.windows(2) {
                    let a = [f32::from(pair[0].x), f32::from(pair[0].y)];
                    let b = [f32::from(pair[1].x), f32::from(pair[1].y)];
                    let seg_dx = b[0] - a[0];
                    let seg_dy = b[1] - a[1];
                    let seg_len = seg_dx.hypot(seg_dy);
                    if seg_len < 1e-4 {
                        continue;
                    }
                    // Azimuth clockwise from north (tile -y is north, +x is east).
                    let azimuth = seg_dx.atan2(-seg_dy);
                    let clipped = if all_points { Some((a, b)) } else { clip_segment_to_tile(a, b) };
                    let Some((p0, p1)) = clipped else {
                        carry = (carry + seg_len) % LINE_SLOT_SPACING;
                        continue;
                    };
                    let clip_len = (p1[0] - p0[0]).hypot(p1[1] - p0[1]);
                    if clip_len < 1e-4 {
                        continue;
                    }
                    let total = carry + clip_len;
                    let n = (total / LINE_SLOT_SPACING).floor() as u32;
                    carry = total - n as f32 * LINE_SLOT_SPACING;
                    if n == 0 {
                        continue;
                    }
                    let mx = f32::midpoint(p0[0], p1[0]);
                    let my = f32::midpoint(p0[1], p1[1]);
                    if !all_points && !in_half_open_tile(mx, my) {
                        continue;
                    }
                    let half_len = 0.5 * clip_len;
                    let anchor = clamp_anchor_i16(mx, my);
                    for _ in 0..n {
                        if !sink.accept_area_slot() {
                            slot_idx = slot_idx.wrapping_add(1);
                            continue;
                        }
                        let instance = ParticleInstance {
                            emit_pos: [mx, my, half_len, azimuth],
                            emit_meta: [(slot_idx * 4 + 1) as f32, seed_f],
                        };
                        if !sink.push(instance, anchor) {
                            return;
                        }
                        slot_idx = slot_idx.wrapping_add(1);
                    }
                }
            }
        }
        FeatureType::Polygon => {
            if sink.plan.area_keep_ratio <= 0.0 || rings.is_empty() {
                return;
            }
            let mut min_x = i32::MAX;
            let mut max_x = i32::MIN;
            let mut min_y = i32::MAX;
            let mut max_y = i32::MIN;
            for ring in rings {
                for &p in *ring {
                    let x = i32::from(p.x);
                    let y = i32::from(p.y);
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
            let min_cx = (min_x.max(0) / POLYGON_CELL).max(0);
            let max_cx = ((max_x.min(TILE_EXTENT - 1)) / POLYGON_CELL).min(TILE_EXTENT / POLYGON_CELL - 1);
            let min_cy = (min_y.max(0) / POLYGON_CELL).max(0);
            let max_cy = ((max_y.min(TILE_EXTENT - 1)) / POLYGON_CELL).min(TILE_EXTENT / POLYGON_CELL - 1);
            if min_cx > max_cx || min_cy > max_cy {
                return;
            }
            let half_cell = POLYGON_CELL as f32 * 0.5;
            let mut slot_idx = 0u32;
            for cy in min_cy..=max_cy {
                let py = cy as f32 * POLYGON_CELL as f32 + half_cell;
                for cx in min_cx..=max_cx {
                    let px = cx as f32 * POLYGON_CELL as f32 + half_cell;
                    if !point_in_rings(rings, px, py) {
                        continue;
                    }
                    if !sink.accept_area_slot() {
                        slot_idx = slot_idx.wrapping_add(1);
                        continue;
                    }
                    let instance = ParticleInstance {
                        emit_pos: [px, py, half_cell, 0.0],
                        emit_meta: [(slot_idx * 4 + 2) as f32, seed_f],
                    };
                    if !sink.push(instance, clamp_anchor_i16(px, py)) {
                        return;
                    }
                    slot_idx = slot_idx.wrapping_add(1);
                }
            }
        }
        FeatureType::Unknown => {}
    }
}

/// Counts how many raw point anchors and line/polygon slots a tile contains
/// without allocating geometry.
fn count_feature_slots(feature_type: FeatureType, rings: &[&[PointI16]], all_points: bool) -> (usize, usize) {
    match feature_type {
        FeatureType::Point => {
            let mut pts = 0usize;
            for ring in rings {
                for &p in *ring {
                    if all_points || in_half_open_tile(f32::from(p.x), f32::from(p.y)) {
                        pts += 1;
                    }
                }
            }
            (pts, 0)
        }
        FeatureType::LineString => {
            let mut slots = 0usize;
            for ring in rings {
                if ring.len() < 2 {
                    continue;
                }
                let mut carry = 0.0_f32;
                for pair in ring.windows(2) {
                    let a = [f32::from(pair[0].x), f32::from(pair[0].y)];
                    let b = [f32::from(pair[1].x), f32::from(pair[1].y)];
                    let seg_len = (b[0] - a[0]).hypot(b[1] - a[1]);
                    if seg_len < 1e-4 {
                        continue;
                    }
                    let clipped = if all_points { Some((a, b)) } else { clip_segment_to_tile(a, b) };
                    let Some((p0, p1)) = clipped else {
                        carry = (carry + seg_len) % LINE_SLOT_SPACING;
                        continue;
                    };
                    let clip_len = (p1[0] - p0[0]).hypot(p1[1] - p0[1]);
                    if clip_len < 1e-4 {
                        continue;
                    }
                    let total = carry + clip_len;
                    let n = (total / LINE_SLOT_SPACING).floor() as usize;
                    carry = total - n as f32 * LINE_SLOT_SPACING;
                    slots += n;
                }
            }
            (0, slots)
        }
        FeatureType::Polygon => {
            let mut min_x = i32::MAX;
            let mut max_x = i32::MIN;
            let mut min_y = i32::MAX;
            let mut max_y = i32::MIN;
            for ring in rings {
                for &p in *ring {
                    min_x = min_x.min(i32::from(p.x));
                    max_x = max_x.max(i32::from(p.x));
                    min_y = min_y.min(i32::from(p.y));
                    max_y = max_y.max(i32::from(p.y));
                }
            }
            let min_cx = (min_x.max(0) / POLYGON_CELL).max(0);
            let max_cx = ((max_x.min(TILE_EXTENT - 1)) / POLYGON_CELL).min(TILE_EXTENT / POLYGON_CELL - 1);
            let min_cy = (min_y.max(0) / POLYGON_CELL).max(0);
            let max_cy = ((max_y.min(TILE_EXTENT - 1)) / POLYGON_CELL).min(TILE_EXTENT / POLYGON_CELL - 1);
            if min_cx > max_cx || min_cy > max_cy {
                return (0, 0);
            }
            let half_cell = POLYGON_CELL as f32 * 0.5;
            let mut slots = 0usize;
            for cy in min_cy..=max_cy {
                let py = cy as f32 * POLYGON_CELL as f32 + half_cell;
                for cx in min_cx..=max_cx {
                    let px = cx as f32 * POLYGON_CELL as f32 + half_cell;
                    if point_in_rings(rings, px, py) {
                        slots += 1;
                    }
                }
            }
            (0, slots)
        }
        FeatureType::Unknown => (0, 0),
    }
}

/// Builds the per-instance particle buffer and ground-height anchor metadata
/// for one geometry tile.
pub(crate) fn build_tile_geometry(cx: &mut TileBuildCx<'_>, out: &mut TileGeometryBuilder<'_>) -> Result<()> {
    let tile_id = cx.tile_id();
    let all_points = cx.mode() == MapMode::Tile;
    let feature_count = cx.feature_count();
    if feature_count == 0 {
        return Ok(());
    }

    // Pre-scan slot counts so dense tiles thin fairly before populating binders.
    let mut total_points = 0usize;
    let mut total_area_slots = 0usize;
    for i in 0..feature_count {
        let info = cx.load_feature(i)?;
        let owned_rings: Vec<Vec<PointI16>> =
            (0..info.ring_count).filter_map(|r| cx.feature_ring(r).map(std::borrow::Cow::into_owned)).collect();
        let ring_slices: Vec<&[PointI16]> = owned_rings.iter().map(Vec::as_slice).collect();
        let (pts, area) = count_feature_slots(info.feature_type, &ring_slices, all_points);
        total_points += pts;
        total_area_slots += area;
    }

    let plan = compute_thinning_plan(total_points, total_area_slots, MAX_PARTICLES_PER_TILE);
    let estimated = total_points
        .saturating_mul(plan.max_point_slots as usize)
        .saturating_add(total_area_slots)
        .min(MAX_PARTICLES_PER_TILE);
    let mut sink = SlotSink::new(plan, MAX_PARTICLES_PER_TILE, estimated);

    for i in 0..feature_count {
        let info = cx.load_feature(i)?;
        let owned_rings: Vec<Vec<PointI16>> =
            (0..info.ring_count).filter_map(|r| cx.feature_ring(r).map(std::borrow::Cow::into_owned)).collect();
        let ring_slices: Vec<&[PointI16]> = owned_rings.iter().map(Vec::as_slice).collect();
        let fallback_anchor =
            ring_slices.first().and_then(|r| r.first()).map_or([0, 0], |p| [i32::from(p.x), i32::from(p.y)]);
        let seed = feature_seed_24(tile_id, info.id.as_ref(), fallback_anchor, info.feature_index);
        let prev_len = sink.instances.len();
        emit_feature_slots(info.feature_type, &ring_slices, all_points, seed, &mut sink);
        if sink.instances.len() > prev_len {
            cx.populate_binders(sink.instances.len())?;
        }
    }

    if sink.instances.is_empty() {
        return Ok(());
    }

    out.add_vertices(
        bytemuck::cast_slice(&sink.instances),
        sink.instances.len(),
        size_of::<ParticleInstance>() as u32,
    )?;
    out.add_draw_range(DrawRange {
        first_index: 0,
        index_count: 6,
        base_vertex: 0,
        first_instance: 0,
        instance_count: sink.instances.len() as u32,
    })?;
    out.set_metadata(bytemuck::cast_slice(&sink.anchors))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use core::f32::consts::FRAC_PI_2;

    use approx::assert_abs_diff_eq;

    use super::*;

    #[test]
    fn points_emit_full_slot_cap_and_respect_half_open_tile_seams() {
        let pts = [
            PointI16::new(0, 0),
            PointI16::new(4096, 4096),
            PointI16::new(TILE_EXTENT as i16, 100), // on east seam -> owned by neighbor tile
            PointI16::new(-1, 100),                 // outside west seam
        ];
        let plan = ThinningPlan { max_point_slots: POINT_SLOTS, area_keep_ratio: 1.0 };
        let mut sink = SlotSink::new(plan, MAX_PARTICLES_PER_TILE, 0);
        emit_feature_slots(FeatureType::Point, &[&pts], false, 42, &mut sink);
        assert_eq!(sink.instances.len(), 2 * POINT_SLOTS as usize);
        assert_eq!(sink.anchors.len(), sink.instances.len());
    }

    #[test]
    fn line_emits_uniform_spacing_regardless_of_vertex_density() {
        let plan = ThinningPlan { max_point_slots: POINT_SLOTS, area_keep_ratio: 1.0 };
        let straight = [PointI16::new(1000, 2000), PointI16::new(2600, 2000)];
        let subdivided: Vec<PointI16> = (0..=160).map(|k| PointI16::new(1000 + k * 10, 2000)).collect();

        let mut sink_a = SlotSink::new(plan, MAX_PARTICLES_PER_TILE, 0);
        emit_feature_slots(FeatureType::LineString, &[&straight], false, 1, &mut sink_a);
        let mut sink_b = SlotSink::new(plan, MAX_PARTICLES_PER_TILE, 0);
        emit_feature_slots(FeatureType::LineString, &[&subdivided], false, 1, &mut sink_b);
        // 1600 tile units / 32 spacing = 50 slots either way.
        assert_eq!(sink_a.instances.len(), 50);
        assert_eq!(sink_b.instances.len(), 50);
        // Straight segment stores its midpoint (1800, 2000) and half-length (800).
        assert_abs_diff_eq!(sink_a.instances[0].emit_pos[0], 1800.0, epsilon = 1e-4);
        assert_abs_diff_eq!(sink_a.instances[0].emit_pos[2], 800.0, epsilon = 1e-4);
        // Eastward line has azimuth = +PI/2 (clockwise from north).
        assert_abs_diff_eq!(sink_a.instances[0].emit_pos[3], FRAC_PI_2, epsilon = 1e-4);
    }

    #[test]
    fn polygon_with_hole_excludes_interior_hole_cells() {
        let outer = [
            PointI16::new(0, 0),
            PointI16::new(1024, 0),
            PointI16::new(1024, 1024),
            PointI16::new(0, 1024),
            PointI16::new(0, 0),
        ];
        let hole = [
            PointI16::new(256, 256),
            PointI16::new(768, 256),
            PointI16::new(768, 768),
            PointI16::new(256, 768),
            PointI16::new(256, 256),
        ];
        let plan = ThinningPlan { max_point_slots: POINT_SLOTS, area_keep_ratio: 1.0 };
        let mut sink = SlotSink::new(plan, MAX_PARTICLES_PER_TILE, 0);
        emit_feature_slots(FeatureType::Polygon, &[&outer, &hole], false, 7, &mut sink);
        // 8x8 outer grid (64 cells) minus 4x4 hole (16 cells) = 48 cells.
        assert_eq!(sink.instances.len(), 48);
        for item in &sink.instances {
            let in_hole = (256.0..768.0).contains(&item.emit_pos[0]) && (256.0..768.0).contains(&item.emit_pos[1]);
            assert!(!in_hole, "emitted polygon particle inside hole: {:?}", item.emit_pos);
        }
    }

    #[test]
    fn thinning_shares_budget_fairly_between_points_and_area_slots() {
        let under = compute_thinning_plan(10, 1000, MAX_PARTICLES_PER_TILE);
        assert_eq!(under.max_point_slots, POINT_SLOTS);
        assert_eq!(under.area_keep_ratio, 1.0);

        let mixed = compute_thinning_plan(1000, 100_000, MAX_PARTICLES_PER_TILE);
        assert_eq!(mixed.max_point_slots, 32);
        let expected_ratio = (MAX_PARTICLES_PER_TILE - 32_000) as f64 / 100_000.0;
        assert_abs_diff_eq!(mixed.area_keep_ratio, expected_ratio, epsilon = 1e-9);

        let huge_points = compute_thinning_plan(20_000, 5_000, MAX_PARTICLES_PER_TILE);
        assert_eq!(huge_points.max_point_slots, 3);
        assert_eq!(huge_points.area_keep_ratio, 1.0);
    }

    #[test]
    fn feature_seed_varies_by_tile_and_feature_id() {
        let t0 = TileId::from_canonical(14, 100, 200);
        let t1 = TileId::from_canonical(14, 101, 200);
        let s_a = feature_seed_24(t0, Some(&FeatureId::U64(1)), [0, 0], 0);
        let s_b = feature_seed_24(t0, Some(&FeatureId::U64(2)), [0, 0], 0);
        let s_c = feature_seed_24(t1, Some(&FeatureId::U64(1)), [0, 0], 0);
        assert_ne!(s_a, s_b);
        assert_ne!(s_a, s_c);
        assert!(s_a < (1 << 24));
    }
}
