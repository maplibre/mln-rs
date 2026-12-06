//! Closed-form particle timing, dual-octave volume lattice, and camera-relative
//! clip-space basis math.

use mln_plugin::{Frame, LatLng, TILE_EXTENT, TileId};

#[cfg(test)]
use crate::schema::CLOCK_WRAP_SECS;
use crate::schema::{MAX_VOLUME_COUNT, ParticleSpace};

const EXTENT: f64 = TILE_EXTENT as f64;
const TILE_SIZE: f64 = 512.0;

/// Number of particle instances required to cover the smooth prefix ramp for
/// `count` slots (capped at `max_count`).
#[must_use]
pub(crate) fn prefix_ranks(count: f32, max_count: f32) -> u32 {
    let c = count.clamp(0.0, max_count);
    if c <= 0.0 {
        return 0;
    }
    let ramp_half = (0.0625 * c).max(0.5);
    let ranks = (c - 0.5 + ramp_half).ceil().max(1.0);
    ranks.min(max_count) as u32
}

/// Number of GPU instances to draw for a dual-octave `org.maplibre.particle-volume`
/// layer with `count` slots per octave.
#[must_use]
pub(crate) fn volume_instance_count(count: f32) -> u32 {
    2 * prefix_ranks(count, MAX_VOLUME_COUNT)
}

/// Smooth linear prefix weight in `[0, 1]` for slot `rank` when `target` of
/// `count` slots should show. Matches `particle_prefix` in the shaders.
#[cfg(test)]
#[must_use]
pub(crate) fn particle_prefix(target: f32, rank: f32, count: f32) -> f32 {
    let ramp = (0.125 * count).max(1.0);
    (((target - rank - 0.5) / ramp + 0.5).clamp(0.0, 1.0)) * ((2.0 * target / ramp).clamp(0.0, 1.0))
}

/// Snaps the emission cycle period to the nearest exact divisor of
/// [`CLOCK_WRAP_SECS`] that still fits `life_max`, preventing pops at the wrap.
/// Returns `(cycles, period_secs)`.
#[cfg(test)]
#[must_use]
pub(crate) fn snapped_period(life_min: f32, life_max: f32, burst_interval_s: f32) -> (f32, f32) {
    let w = CLOCK_WRAP_SECS as f32;
    let hi = life_min.max(life_max).clamp(0.05, 600.0);
    let interval = if burst_interval_s < hi { hi } else { burst_interval_s.clamp(0.05, 600.0) };
    let cycles = (w / interval + 0.5).floor().min((w * 1.00001 / hi).floor()).max(1.0);
    (cycles, w / cycles)
}

/// Analytical exponential air-drag integrals `(F1, F2)` at age `tau` for drag
/// coefficient `k` (1/s), using a Taylor series below `k * tau = 0.05` to avoid
/// catastrophic cancellation. Matches `particle_drag` in the shaders.
#[cfg(test)]
#[must_use]
pub(crate) fn drag_integrals(k: f32, tau: f32) -> (f32, f32) {
    let x = k * tau;
    if x < 0.05 {
        let f1 = tau * (1.0 + x * (-0.5 + x * (1.0 / 6.0 + x * (-1.0 / 24.0 + x * (1.0 / 120.0)))));
        let f2 = tau * tau * (0.5 + x * (-1.0 / 6.0 + x * (1.0 / 24.0 + x * (-1.0 / 120.0 + x * (1.0 / 720.0)))));
        (f1, f2)
    } else {
        let f1 = (1.0 - (-x).exp()) / k;
        (f1, (tau - f1) / k)
    }
}

/// Camera view forward unit vector in local `(east, north, up)` coordinates.
#[must_use]
pub(crate) fn camera_forward_enu(angle_rad: f64, pitch_rad: f64) -> [f32; 3] {
    let bearing = -angle_rad;
    let (sb, cb) = bearing.sin_cos();
    let (sp, cp) = pitch_rad.sin_cos();
    [(sb * sp) as f32, (cb * sp) as f32, (-cp) as f32]
}

/// Roll-aware screen-up clip vector per ground-space unit (`scale` logical px
/// upward at `camera_to_center_distance`).
#[must_use]
pub(crate) fn screen_up_clip(pixels_to_gl_units: [f32; 2], cam_dist: f32, roll_rad: f64, scale: f32) -> [f32; 4] {
    let (sr, cr) = roll_rad.sin_cos();
    let s = cam_dist * scale;
    [sr as f32 * pixels_to_gl_units[0] * s, -(cr as f32) * pixels_to_gl_units[1] * s, 0.0, 0.0]
}

/// Dual-octave world-locked volume lattice parameters computed in `f64`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VolumeLattice {
    /// Camera forward direction `(east, north, up)` and unscaled box size in space units.
    pub(crate) eye: [f32; 4],
    /// Pool 0 `(phase_east, phase_north, phase_up, scale0)`.
    pub(crate) pool0: [f32; 4],
    /// Pool 1 `(phase_east, phase_north, phase_up, scale1)`.
    pub(crate) pool1: [f32; 4],
    /// `(weight0, weight1, eye_alt_unscaled, ground_floor_unscaled)`.
    pub(crate) weights: [f32; 4],
}

/// Computes the world-locked dual-octave volume lattice from camera state.
///
/// Even and odd pools anchor at alternating integer zooms (`z0`, `z1`) and
/// crossfade smoothly across zoom so neither pool ever pops at an integer zoom
/// boundary.
#[must_use]
pub(crate) fn volume_lattice(
    space: ParticleSpace,
    zoom: f64,
    eye_world: [f64; 3],
    meters_per_world_unit: f64,
    box_px: f64,
    view_angles_rad: [f64; 2],
    ground_floor_m: f64,
) -> VolumeLattice {
    if space == ParticleSpace::Screen {
        return VolumeLattice {
            eye: [0.0, 0.0, -1.0, box_px as f32],
            pool0: [0.0, 0.0, 0.0, 1.0],
            pool1: [0.0, 0.0, 0.0, 1.0],
            weights: [1.0, 0.0, 0.0, 0.0],
        };
    }

    let zf = zoom.floor();
    let frac = (zoom - zf).clamp(0.0, 1.0);
    let is_even = (zf as i64).rem_euclid(2) == 0;
    let (z0, w0, z1, w1) = if is_even { (zf, 1.0 - frac, zf + 1.0, frac) } else { (zf + 1.0, frac, zf, 1.0 - frac) };

    let m_per_world = meters_per_world_unit.max(1e-6);
    let pool = |z_anchor: f64| -> [f32; 4] {
        let world_size_k = TILE_SIZE * 2f64.powf(z_anchor);
        let box_world = (box_px / world_size_k).max(1e-12);
        let box_meters = (box_world * m_per_world).max(1e-6);
        let pe = (eye_world[0] / box_world).rem_euclid(1.0);
        let pn = (-eye_world[1] / box_world).rem_euclid(1.0);
        let pu = (eye_world[2] / box_meters).rem_euclid(1.0);
        let scale = 2f64.powf(zoom - z_anchor);
        [pe as f32, pn as f32, pu as f32, scale as f32]
    };

    let world_size_now = TILE_SIZE * 2f64.powf(zoom);
    let meters_per_px = (m_per_world / world_size_now).max(1e-9);
    let (box_units, eye_alt_units, ground_floor_units) = match space {
        ParticleSpace::World => (box_px * meters_per_px, eye_world[2], ground_floor_m),
        ParticleSpace::Ground | ParticleSpace::Screen => {
            (box_px, eye_world[2] / meters_per_px, ground_floor_m / meters_per_px)
        }
    };
    let fwd = camera_forward_enu(view_angles_rad[0], view_angles_rad[1]);

    VolumeLattice {
        eye: [fwd[0], fwd[1], fwd[2], box_units as f32],
        pool0: pool(z0),
        pool1: pool(z1),
        weights: [w0 as f32, w1 as f32, eye_alt_units as f32, ground_floor_units as f32],
    }
}

/// Precomputed clip-space frame vectors `(C, X, Y, Z)` and view/anchor scalars
/// for a `org.maplibre.particle-volume` draw call.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VolumeFrameBasis {
    pub(crate) c: [f32; 4],
    pub(crate) x: [f32; 4],
    pub(crate) y: [f32; 4],
    pub(crate) z: [f32; 4],
    pub(crate) size_unit: f32,
    pub(crate) perspective: f32,
    pub(crate) anchor_geo: [f32; 4],
    pub(crate) anchor_scale: [f32; 4],
}

fn col(m: &[f32; 16], c: usize) -> [f32; 4] {
    let i = c * 4;
    [m[i], m[i + 1], m[i + 2], m[i + 3]]
}

fn scale4(v: [f32; 4], s: f32) -> [f32; 4] {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

/// Computes the clip-space basis and dual-octave lattice for
/// `org.maplibre.particle-volume`.
#[must_use]
pub(crate) fn volume_frame_basis(
    frame: Frame<'_>,
    space: ParticleSpace,
    scale: f32,
) -> (TileId, VolumeFrameBasis, VolumeLattice) {
    let view = frame.view();
    let vinfo = view.info();
    let finfo = frame.info();
    let px_to_gl = finfo.pixels_to_gl_units;
    let zoom = u32::from(vinfo.integer_zoom);
    let tiles = f64::from(1u32 << zoom);
    let (center_wx, center_wy) = view.world_from_lat_lng(vinfo.center.wrapped()).unwrap_or((0.5, 0.5));
    let last = tiles as u32 - 1;
    let cx = ((center_wx * tiles).max(0.0) as u32).min(last);
    let cy = ((center_wy * tiles).max(0.0) as u32).min(last);
    let center_tile = TileId::unwrapped(0, zoom, cx, cy);

    if space == ParticleSpace::Screen {
        let viewport_w = f64::from(finfo.width) / f64::from(finfo.pixel_ratio.max(1e-6));
        let viewport_h = f64::from(finfo.height) / f64::from(finfo.pixel_ratio.max(1e-6));
        let box_px = viewport_w.max(viewport_h).max(64.0);
        let lattice = volume_lattice(space, vinfo.zoom, [0.0; 3], 1.0, box_px, [0.0, 0.0], 0.0);
        let basis = VolumeFrameBasis {
            c: [0.0, 0.0, 0.0, 1.0],
            x: [scale * px_to_gl[0], 0.0, 0.0, 0.0],
            y: [0.0, 0.0, 0.0, 0.0],
            z: [0.0, -scale * px_to_gl[1], 0.0, 0.0],
            size_unit: scale,
            perspective: 0.0,
            anchor_geo: [0.0; 4],
            anchor_scale: [0.0; 4],
        };
        return (center_tile, basis, lattice);
    }

    let eye = view.eye_world();
    let world_size = TILE_SIZE * 2f64.powf(vinfo.zoom);
    let m_per_world = view.ground_meters_per_world_unit_at(vinfo.center).max(1e-6);
    let meters_per_px = m_per_world / world_size;

    let center_pt = [(center_wx * tiles - f64::from(cx)) * EXTENT, (center_wy * tiles - f64::from(cy)) * EXTENT];
    let center_ground_m = if finfo.has_ground {
        f64::from(frame.ground_height(center_tile, center_pt[0] as f32, center_pt[1] as f32))
    } else {
        0.0
    };
    let ground_floor_m = if finfo.has_ground { center_ground_m.min(0.0) } else { 0.0 };

    let box_px = vinfo.camera_to_center_distance.max(f64::from(vinfo.width).max(f64::from(vinfo.height))).max(256.0);
    let lattice =
        volume_lattice(space, vinfo.zoom, eye, m_per_world, box_px, [vinfo.angle_rad, vinfo.pitch_rad], ground_floor_m);

    let m = frame.camera_relative_projection(eye, false);
    // Eye position in `center_tile` coordinates (used when PROJECTION_GLOBE is active).
    let eye_wrapped_x = eye[0] - eye[0].floor();
    let eye_tile_x = (eye_wrapped_x * tiles - f64::from(cx)) * EXTENT;
    let eye_tile_y = (eye[1] * tiles - f64::from(cy)) * EXTENT;

    let (x_scale, z_scale, size_unit, tu_per_unit, m_per_unit) = match space {
        ParticleSpace::World => {
            let world_per_m = (f64::from(scale) / m_per_world) as f32;
            let px_per_m = (world_size / m_per_world * f64::from(scale)) as f32;
            let tu_per_m = (tiles * EXTENT / m_per_world * f64::from(scale)) as f32;
            (world_per_m, scale, px_per_m, tu_per_m, scale)
        }
        ParticleSpace::Ground | ParticleSpace::Screen => {
            let inv_world = (f64::from(scale) / world_size) as f32;
            let m_per_u = (meters_per_px * f64::from(scale)) as f32;
            let base_ptu = EXTENT / (TILE_SIZE * 2f64.powf(vinfo.zoom - f64::from(zoom)));
            let tu_per_u = (base_ptu * f64::from(scale)) as f32;
            (inv_world, m_per_u, scale, tu_per_u, m_per_u)
        }
    };

    let basis = VolumeFrameBasis {
        c: col(&m, 3),
        x: scale4(col(&m, 0), x_scale),
        y: scale4(col(&m, 1), -x_scale),
        z: scale4(col(&m, 2), z_scale),
        size_unit,
        perspective: 1.0,
        anchor_geo: [eye_tile_x as f32, eye_tile_y as f32, eye[2] as f32, tu_per_unit],
        anchor_scale: [m_per_unit, f32::from(u8::from(vinfo.is_globe)), 0.0, 0.0],
    };
    (center_tile, basis, lattice)
}

/// Computes tile-level Mercator and ground-meter scaling factors for
/// `org.maplibre.particles`.
#[must_use]
pub(crate) fn tile_geo_scales(
    tile_id: TileId,
    zoom: f64,
    world_wraps: bool,
    is_globe: bool,
    ground_meters_at: impl Fn(LatLng) -> f64,
    center: LatLng,
) -> ([f32; 4], [f32; 4]) {
    let ptu = tile_id.pixels_to_tile_units(1.0, zoom as f32);
    let tiles = f64::from(1u32 << tile_id.canonical_z);
    let world_size = TILE_SIZE * 2f64.powf(zoom);
    let use_cos_lat = world_wraps || is_globe;
    let ref_m_per_world = if use_cos_lat {
        ground_meters_at(LatLng::new(0.0, 0.0)).max(1e-6)
    } else {
        ground_meters_at(center).max(1e-6)
    };
    let eq_tu_per_meter = (tiles * EXTENT / ref_m_per_world) as f32;
    let eq_px_per_meter = (world_size / ref_m_per_world) as f32;
    let tile_y_origin = (f64::from(tile_id.canonical_y) / tiles) as f32;
    let tile_y_step = (1.0 / (tiles * EXTENT)) as f32;

    ([ptu, ptu, eq_tu_per_meter, eq_px_per_meter], [tile_y_origin, tile_y_step, f32::from(u8::from(use_cos_lat)), 0.0])
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;

    use super::*;

    #[test]
    fn snapped_period_divides_wrap_window_and_holds_lifetime() {
        for (lmin, lmax, burst) in
            [(1.0, 2.0, 0.0), (0.8, 1.6, 0.0), (1.0, 2.0, 5.0), (6.0, 10.0, 0.0), (300.0, 600.0, 0.0)]
        {
            let (cycles, period) = snapped_period(lmin, lmax, burst);
            assert!(cycles >= 1.0);
            assert_abs_diff_eq!(cycles * period, CLOCK_WRAP_SECS as f32, epsilon = 1e-2);
            assert!(period >= lmax * 0.9999, "period {period} < lmax {lmax}");
        }
    }

    #[test]
    fn drag_integrals_are_continuous_across_series_threshold() {
        let tau = 1.0_f32;
        let (f1_lo, f2_lo) = drag_integrals(0.04999, tau);
        let (f1_hi, f2_hi) = drag_integrals(0.05001, tau);
        assert_abs_diff_eq!(f1_lo, f1_hi, epsilon = 1e-4);
        assert_abs_diff_eq!(f2_lo, f2_hi, epsilon = 1e-4);

        let (f1_zero, f2_zero) = drag_integrals(0.0, 3.0);
        assert_abs_diff_eq!(f1_zero, 3.0, epsilon = 1e-6);
        assert_abs_diff_eq!(f2_zero, 4.5, epsilon = 1e-6);
    }

    #[test]
    fn prefix_ranks_covers_smooth_ramp_and_sums_to_count() {
        assert_eq!(prefix_ranks(0.0, MAX_VOLUME_COUNT), 0);
        assert_eq!(prefix_ranks(1.0, MAX_VOLUME_COUNT), 1);
        for count in [16.0_f32, 256.0, 1000.0, 7000.0] {
            let ranks = prefix_ranks(count, MAX_VOLUME_COUNT);
            let sum: f32 = (0..ranks).map(|i| particle_prefix(count, i as f32, count)).sum();
            assert_abs_diff_eq!(sum, count, epsilon = 1.0);
            // Rank past the returned count contributes zero.
            assert_eq!(particle_prefix(count, ranks as f32, count), 0.0);
        }
    }

    #[test]
    fn volume_lattice_crossfades_without_jumps_at_integer_zooms() {
        let eye = [0.5, 0.5, 500.0];
        let m_per_world = 40_075_016.0;
        let box_px = 1024.0;
        for space in [ParticleSpace::Ground, ParticleSpace::World] {
            for z_int in [10.0_f64, 11.0, 14.0, 15.0] {
                let before = volume_lattice(space, z_int - 1e-5, eye, m_per_world, box_px, [0.0, 0.5], 0.0);
                let after = volume_lattice(space, z_int + 1e-5, eye, m_per_world, box_px, [0.0, 0.5], 0.0);
                assert_abs_diff_eq!(before.weights[0] + before.weights[1], 1.0, epsilon = 1e-5);
                assert_abs_diff_eq!(after.weights[0] + after.weights[1], 1.0, epsilon = 1e-5);
                if before.weights[0] > 0.9 {
                    assert!(after.weights[0] > 0.9);
                    for k in 0..4 {
                        assert_abs_diff_eq!(before.pool0[k], after.pool0[k], epsilon = 1e-3);
                    }
                } else {
                    assert!(after.weights[1] > 0.9);
                    for k in 0..4 {
                        assert_abs_diff_eq!(before.pool1[k], after.pool1[k], epsilon = 1e-3);
                    }
                }
            }
        }
    }

    #[test]
    fn volume_lattice_phase_advances_proportionally_to_pan() {
        let m_per_world = 40_075_016.0;
        let box_px = 1024.0;
        let z = 12.0;
        let box_world = box_px / (TILE_SIZE * 2f64.powf(z));
        let a = volume_lattice(ParticleSpace::Ground, z, [0.5, 0.5, 100.0], m_per_world, box_px, [0.0, 0.0], 0.0);
        let b = volume_lattice(
            ParticleSpace::Ground,
            z,
            [0.5 + 0.25 * box_world, 0.5, 100.0],
            m_per_world,
            box_px,
            [0.0, 0.0],
            0.0,
        );
        let delta = (b.pool0[0] - a.pool0[0]).rem_euclid(1.0);
        assert_abs_diff_eq!(delta, 0.25, epsilon = 1e-5);
    }

    #[test]
    fn tile_geo_scales_produces_consistent_meter_conversions() {
        let eq_circumference = 40_075_016.685_578_49;
        let tile = TileId::from_canonical(14, 8192, 8192);
        let (scale, geo) = tile_geo_scales(tile, 14.0, true, false, |_| eq_circumference, LatLng::new(0.0, 0.0));
        // At z=14, 1 px = 16 tile units; tile_y_origin = 0.5 (equator).
        assert_abs_diff_eq!(scale[0], 16.0, epsilon = 1e-5);
        assert_abs_diff_eq!(scale[2] / scale[3], 16.0, epsilon = 1e-4);
        assert_abs_diff_eq!(geo[0], 0.5, epsilon = 1e-6);
        assert_eq!(geo[2], 1.0);
    }
}
