//! A ground stencil cannot clip a roof or ribbon projected away from
//! its footprint. Test the untranslated tile coordinates of each fragment
//! against the same uncovered part in color, depth and shadow passes.

use glam::DVec2;
use mln_style::constants::EXTENT;
use mln_style::tile_id::CanonicalTileID;
use smallvec::SmallVec;

/// Origin and scale taking a relative sub-tile into [0, EXTENT) on both axes.
pub(super) fn tile_part(part: &CanonicalTileID) -> [f32; 4] {
    let scale = (1u64 << part.z) as f32;
    let size = EXTENT as f32 / scale;
    [part.x as f32 * size, part.y as f32 * size, scale, scale]
}

pub(super) struct Bounds {
    pub(super) min: DVec2,
    pub(super) max: DVec2,
}

impl Bounds {
    pub(super) const TILE: Self = Self { min: DVec2::ZERO, max: DVec2::splat(EXTENT as f64) };

    pub(super) fn part(part: &CanonicalTileID) -> Self {
        let side = f64::from(EXTENT) / (1u64 << part.z) as f64;
        let min = DVec2::new(f64::from(part.x), f64::from(part.y)) * side;
        Self { min, max: min + DVec2::splat(side) }
    }

    pub(super) fn contains(&self, p: DVec2) -> bool {
        let p = p + DVec2::splat(1e-8);
        p.cmpge(self.min).all() && p.cmplt(self.max).all()
    }

    pub(super) fn clip<V: Copy>(
        &self,
        polygon: &mut SmallVec<[V; 8]>,
        at: impl Fn(V) -> DVec2,
        lerp: impl Fn(V, V, f64) -> V + Copy,
    ) {
        for axis in 0..2 {
            if self.min[axis].is_finite() {
                clip(polygon, |v| at(v)[axis] - self.min[axis], lerp);
            }
            if self.max[axis].is_finite() {
                if polygon.iter().all(|&v| at(v)[axis] >= self.max[axis]) {
                    polygon.clear();
                    return;
                }
                clip(polygon, |v| self.max[axis] - at(v)[axis], lerp);
            }
        }
    }
}

/// Clip a projected face before the perspective divide.
pub(super) fn clip<V: Copy>(polygon: &mut SmallVec<[V; 8]>, side: impl Fn(V) -> f64, lerp: impl Fn(V, V, f64) -> V) {
    let Some(mut a) = polygon.last().copied() else { return };
    if polygon.iter().all(|&v| side(v) >= 0.0) {
        return;
    }
    let mut result = SmallVec::new();
    for &b in &*polygon {
        let (from, to) = (side(a), side(b));
        if (from >= 0.0) != (to >= 0.0) {
            let t = from / (from - to);
            result.push(lerp(a, b, t));
        }
        if to >= 0.0 {
            result.push(b);
        }
        a = b;
    }
    *polygon = result;
}

// Shift both edges by 0.01 pixel to break ties at seams.
macro_rules! clip_wgsl {
    () => {
        r"
    let tile_at = in.v_tile_at + fwidth(in.v_tile_at) * 0.01;
    if (any(tile_at < vec2<f32>(0.0)) || any(tile_at >= vec2<f32>(8192.0))) {
        discard;
    }
"
    };
}
pub(super) use clip_wgsl;

macro_rules! clip_glsl {
    () => {
        r"
    highp vec2 tile_at = v_tile_at + fwidth(v_tile_at) * 0.01;
    if (any(lessThan(tile_at, vec2(0.0))) || any(greaterThanEqual(tile_at, vec2(8192.0)))) {
        discard;
    }
"
    };
}
pub(super) use clip_glsl;

macro_rules! clip_msl {
    () => {
        r"
    const float2 tile_at = in.tile_at + fwidth(in.tile_at) * 0.01;
    if (any(tile_at < 0.0) || any(tile_at >= 8192.0)) {
        discard_fragment();
    }
"
    };
}
pub(super) use clip_msl;

macro_rules! clip_hlsl {
    () => {
        r"
    float2 tile_at = input.tile_at + fwidth(input.tile_at) * 0.01;
    if (any(tile_at < 0.0) || any(tile_at >= 8192.0)) {
        discard;
    }
"
    };
}
pub(super) use clip_hlsl;
