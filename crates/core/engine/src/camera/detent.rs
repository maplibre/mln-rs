//! Magnetic resistance along the camera's scalar axes.

use std::f64::consts::PI;

use super::constraints::PeriodicGrid;

/// Magnetic wells for an immediate camera delta. Each axis moves through
/// its wells from the live pose. A release scales its glide speed by the
/// gain at that pose.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraDetents {
    pub zoom: Option<Detent>,
    pub bearing: Option<Detent>,
    pub pitch: Option<Detent>,
}

/// Magnetic resistance around values every `spacing` from `offset`, in the
/// axis's unit, while a continuous gesture actively moves the axis. Bearing
/// detents lie within one turn from `offset`, as snaps and notches do.
///
/// Inside `±width` of each target, movement gain dips smoothly to
/// `1 - strength` at the target (`0.0` = pass-through, `1.0` = zero slope at
/// the target) via a strictly monotonic, invertible Hann well with no jump on
/// entry or exit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detent {
    /// Positive distance between detent targets, in the axis's unit.
    pub spacing: f64,
    /// Origin of the detent grid, in the axis's unit.
    pub offset: f64,
    /// Half-width of the magnetic well on each side of a target, in the axis's
    /// unit. Non-negative; clamped to at most half the cell spacing when
    /// applied. Setting `width` or `strength` to `0.0` disables the detent.
    pub width: f64,
    /// Resistance at the center of the well, in `[0.0, 1.0]`.
    pub strength: f64,
}

impl Detent {
    /// Gentle detent at whole zoom levels: `±0.15` level well at `0.5` strength.
    pub const ZOOM: Detent = Detent { spacing: 1.0, offset: 0.0, width: 0.15, strength: 0.5 };
    /// Gentle magnetic north detent: `±12°` well around `0°` at `0.5` strength.
    pub const BEARING: Detent = Detent { spacing: 360.0, offset: 0.0, width: 12.0, strength: 0.5 };
    /// Gentle flat-pitch detent: `±10°` well around `0°` at `0.5` strength.
    pub const PITCH: Detent = Detent { spacing: 90.0, offset: 0.0, width: 10.0, strength: 0.5 };

    /// Whether this detent applies any resistance.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.is_valid() && self.width > 0.0 && self.strength > 0.0
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.spacing.is_finite()
            && self.spacing > 0.0
            && self.offset.is_finite()
            && self.width.is_finite()
            && self.width >= 0.0
            && self.strength.is_finite()
            && (0.0..=1.0).contains(&self.strength)
    }

    /// Returns `(grid, displayed_w, raw_w, debt)` for an enabled detent, or
    /// `None` if degenerate.
    fn well(&self, circular: bool) -> Option<(PeriodicGrid, f64, f64, f64)> {
        if !self.is_enabled() {
            return None;
        }
        let grid = PeriodicGrid::new(self.spacing, self.offset, circular)?;
        let displayed_w = if circular {
            let (spacing, _, last_gap) = grid.circular_layout();
            self.width.min(0.5 * spacing).min(0.5 * last_gap)
        } else {
            self.width.min(0.5 * self.spacing)
        };
        if displayed_w <= 0.0 {
            return None;
        }
        let raw_w = displayed_w / (1.0 - 0.5 * self.strength);
        let debt = raw_w - displayed_w;
        raw_w.is_finite().then_some((grid, displayed_w, raw_w, debt))
    }

    pub(crate) fn displacement(&self, current: f64, raw: f64, circular: bool) -> f64 {
        self.step(current, raw, circular) - current
    }

    /// Maps a continuous raw input `delta` from `current` through the detent
    /// well, returning the new displayed axis value.
    #[must_use]
    fn step(&self, current: f64, delta: f64, circular: bool) -> f64 {
        let Some((grid, _, raw_w, debt)) = self.well(circular) else {
            return current + delta;
        };
        if delta == 0.0 || !current.is_finite() || !delta.is_finite() {
            return current + delta;
        }
        let s = self.strength;
        let result = if circular {
            let (spacing, n, _) = grid.circular_layout();
            let raw_step = spacing + 2.0 * debt;
            let raw_turn = 360.0 + 2.0 * n * debt;
            if !raw_turn.is_finite() || raw_turn <= 0.0 {
                return current + delta;
            }
            let target_at = |x: f64, step: f64, period: f64| {
                PeriodicGrid::circular_target(x, step, period, n)
                    .map_or((360.0, raw_turn), |idx| (idx * spacing, idx * raw_step))
            };
            let rel = current - self.offset;
            let turn = (rel / 360.0).floor();
            let u = rel - turn * 360.0;
            let (target_u, target_r) = target_at(u, spacing, 360.0);
            let r_next = target_r + inv_well(u - target_u, raw_w, s) + delta;
            let turn_shift = (r_next / raw_turn).floor();
            let r_in_turn = r_next - turn_shift * raw_turn;
            let (next_u, next_r) = target_at(r_in_turn, raw_step, raw_turn);
            self.offset + (turn + turn_shift) * 360.0 + next_u + eval_well(r_in_turn - next_r, raw_w, s)
        } else {
            let raw_cell = self.spacing + 2.0 * debt;
            if !raw_cell.is_finite() || raw_cell <= 0.0 {
                return current + delta;
            }
            let target = self.offset + ((current - self.offset) / self.spacing).round() * self.spacing;
            let r_next = inv_well(current - target, raw_w, s) + delta;
            let shift = (r_next / raw_cell).round();
            target + shift * self.spacing + eval_well(r_next - shift * raw_cell, raw_w, s)
        };
        if result.is_finite() { result } else { current + delta }
    }

    /// Instantaneous movement gain `dy / dr ∈ [1 - strength, 1]` at displayed
    /// value `current`.
    #[must_use]
    pub(crate) fn gain(&self, current: f64, circular: bool) -> f64 {
        let Some((grid, displayed_w, raw_w, _)) = self.well(circular) else {
            return 1.0;
        };
        if !current.is_finite() {
            return 1.0;
        }
        let y = -grid.nearest_delta(current);
        if !y.is_finite() || y.abs() >= displayed_w {
            return 1.0;
        }
        let r = inv_well(y, raw_w, self.strength);
        let gain = 1.0 - 0.5 * self.strength * (1.0 + (PI * r / raw_w).cos());
        if gain.is_finite() { gain } else { 1.0 }
    }
}

/// Forward Hann-integral magnetic well: `C^2`-smooth everywhere, strictly
/// increasing on `(-∞, +∞)` for all `s ∈ [0, 1]`, with gain `1 - s` at `r = 0`
/// and `1` for `|r| >= w`.
fn eval_well(r: f64, w: f64, s: f64) -> f64 {
    let debt = 0.5 * s * w;
    if r >= w {
        r - debt
    } else if r <= -w {
        r + debt
    } else {
        (1.0 - 0.5 * s) * r - (debt / PI) * (PI * r / w).sin()
    }
}

/// Exact inverse of [`eval_well`] via closed form outside the well and
/// bracketed Newton/bisection inside `[-w, w]`.
fn inv_well(y: f64, w: f64, s: f64) -> f64 {
    let debt = 0.5 * s * w;
    let y_w = w - debt;
    if y >= y_w {
        return y + debt;
    }
    if y <= -y_w {
        return y - debt;
    }
    let sign = y.signum();
    let target = y.abs();
    let mut lo = 0.0;
    let mut hi = w;
    let mut r = if y_w > 0.0 { target * (w / y_w) } else { 0.0 };
    let tol = 1e-13 * w.max(1.0);
    for _ in 0..56 {
        let f = eval_well(r, w, s) - target;
        if f == 0.0 || hi - lo <= tol {
            break;
        }
        if f < 0.0 {
            lo = r;
        } else {
            hi = r;
        }
        let df = 1.0 - 0.5 * s * (1.0 + (PI * r / w).cos());
        let step = if df > 0.0 { f / df } else { f64::NAN };
        let newton = r - step;
        if newton > lo && newton < hi {
            r = newton;
            if step.abs() <= tol {
                break;
            }
        } else {
            r = f64::midpoint(lo, hi);
        }
    }
    sign * r
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;
    use rstest::rstest;

    use super::*;
    use crate::gestures::{GestureOptions, InvalidGestureOptions};

    #[rstest]
    #[case::zero_width(Detent { width: 0.0, ..Detent::BEARING })]
    #[case::zero_strength(Detent { strength: 0.0, ..Detent::BEARING })]
    fn detent_zero_width_or_strength_is_identity(#[case] detent: Detent) {
        assert!(!detent.is_enabled());
        assert!(detent.is_valid());
        assert_abs_diff_eq!(detent.displacement(-5.0, 10.0, true), 10.0, epsilon = 1e-12);
    }

    #[rstest]
    fn detent_is_step_size_invariant_and_invertible(#[values(0.25, 0.5, 0.9, 1.0)] strength: f64) {
        let detent = Detent { strength, ..Detent::BEARING };
        let start = -20.0;
        let total = 65.0;
        let one_step = detent.step(start, total, true);
        let mut many_steps = start;
        for _ in 0..150 {
            let next = detent.step(many_steps, total / 150.0, true);
            assert!(next > many_steps, "must stay strictly monotonic at strength {strength}");
            many_steps = next;
        }
        assert_abs_diff_eq!(many_steps, one_step, epsilon = 1e-9);
        // Total absorbed debt crossing the full displayed `±width` well once
        // is `2 * (raw_w - width) = s * width / (1 - s / 2)`.
        let total_debt = strength * detent.width / (1.0 - 0.5 * strength);
        assert_abs_diff_eq!(one_step, start + total - total_debt, epsilon = 1e-9);
        // Reversing returns to the exact starting point.
        assert_abs_diff_eq!(detent.step(one_step, -total, true), start, epsilon = 1e-9);
    }

    #[test]
    fn detent_gain_dips_at_center_and_matches_displayed_width() {
        let detent = Detent::BEARING;
        let eps = 1e-4;
        let gain_at = |x: f64| (detent.step(x, eps, true) - x) / eps;
        assert_abs_diff_eq!(gain_at(0.0), 1.0 - detent.strength, epsilon = 1e-4);

        // Strictly below 1.0 inside the configured displayed ±12° well, including
        // past ±9° (where a raw-space well would have ended early).
        for deg in [-11.0, -10.0, -9.0, 9.0, 10.0, 11.0] {
            let gain = gain_at(deg);
            assert!(gain > 1.0 - detent.strength && gain < 1.0 - 1e-3, "gain at {deg}° was {gain}");
            assert_abs_diff_eq!(detent.gain(deg, true), gain, epsilon = 1e-3);
        }
        // Smoothly reaches 1.0 at and beyond the ±12° displayed edge.
        for deg in [-20.0, -12.0, 12.0, 20.0] {
            assert_abs_diff_eq!(gain_at(deg), 1.0, epsilon = 1e-4);
            assert_abs_diff_eq!(detent.gain(deg, true), 1.0, epsilon = 1e-9);
        }
    }

    #[test]
    fn circular_detent_with_non_divisor_spacing_matches_modulo_360() {
        let detent = Detent { spacing: 200.0, offset: 0.0, width: 10.0, strength: 0.5 };
        // Starting at -1° and 359° must advance by the exact same displayed delta.
        let a = detent.step(-1.0, 20.0, true) - (-1.0);
        let b = detent.step(359.0, 20.0, true) - 359.0;
        assert_abs_diff_eq!(a, b, epsilon = 1e-9);
        // Step-size invariance across the 360° seam.
        let one = detent.step(185.0, 200.0, true);
        let mut many = 185.0;
        for _ in 0..200 {
            many = detent.step(many, 1.0, true);
        }
        assert_abs_diff_eq!(many, one, epsilon = 1e-9);
    }

    #[rstest]
    #[case::zero_spacing(Detent { spacing: 0.0, ..Detent::BEARING })]
    #[case::negative_spacing(Detent { spacing: -10.0, ..Detent::BEARING })]
    #[case::nan_offset(Detent { offset: f64::NAN, ..Detent::BEARING })]
    #[case::negative_width(Detent { width: -1.0, ..Detent::BEARING })]
    #[case::negative_strength(Detent { strength: -0.1, ..Detent::BEARING })]
    #[case::excess_strength(Detent { strength: 1.1, ..Detent::BEARING })]
    #[case::infinite_strength(Detent { strength: f64::INFINITY, ..Detent::BEARING })]
    fn detent_validation_rejects_out_of_range_fields(#[case] bad: Detent) {
        let mut options = GestureOptions::default();
        options.axes.bearing.detent = Some(bad);
        assert_eq!(options.validate(), Err(InvalidGestureOptions::Detent("bearing")));
    }

    #[test]
    fn tiny_spacing_keeps_the_displacement_and_gain_finite() {
        let tiny = Detent { spacing: f64::MIN_POSITIVE, offset: 0.0, width: 0.15, strength: 0.5 };
        assert_abs_diff_eq!(tiny.step(12.0, 0.5, false), 12.5, epsilon = 1e-12);
        assert_abs_diff_eq!(tiny.gain(12.0, false), 1.0, epsilon = 1e-12);
    }
}
