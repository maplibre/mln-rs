//! Where a map's camera may go: its bounds, constrain mode, zoom, pitch,
//! bearing, and globe pan mode.

use mln_style::constants::DEFAULT_MAX_ZOOM;
use mln_style::error::Error;
use mln_style::expression::CubicBezierInterpolator;
use mln_style::geo::LatLngBounds;

use crate::camera::constants::{DEFAULT_PITCH_MAX, MAX_ZOOM, MIN_ZOOM, PITCH_MAX, PITCH_MIN};
use crate::camera::mode::{ConstrainMode, GlobePanMode};

/// The narrowest field of view a camera may take, in radians.
pub const MIN_FIELD_OF_VIEW: f64 = 0.1 * std::f64::consts::PI / 180.0;
/// The widest field of view a camera may take, in radians.
pub const MAX_FIELD_OF_VIEW: f64 = 150.0 * std::f64::consts::PI / 180.0;

/// Maximum pitch ceiling for a map's camera: either fixed across all zoom
/// levels or smoothly interpolated between `low_zoom` and `high_zoom` along a
/// cubic Bézier curve.
///
/// Stored in degrees in [`BoundOptions`](crate::camera::BoundOptions) and
/// [`CameraBounds`](crate::map::CameraBounds), and in radians inside
/// [`CameraLimits`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PitchLimit {
    /// Constant pitch ceiling at every zoom level.
    Fixed(f64),
    /// Holds `low_pitch` at `low_zoom` and below, `high_pitch` at `high_zoom`
    /// and above, and interpolates between them along `curve`.
    Curve { low_zoom: f64, high_zoom: f64, low_pitch: f64, high_pitch: f64, curve: CubicBezierInterpolator },
}

impl PitchLimit {
    /// Default zoom-curved pitch ceiling in degrees: flat (`0°`) at orbital
    /// zoom (`≤ 3`), rising smoothly along ease-in-out to `60°` by street zoom
    /// (`≥ 16`).
    pub const DEFAULT: Self = Self::Curve {
        low_zoom: 3.0,
        high_zoom: 16.0,
        low_pitch: 0.0,
        high_pitch: 60.0,
        curve: CubicBezierInterpolator::EASE_IN_OUT,
    };

    /// [`DEFAULT`](Self::DEFAULT) in radians, for [`CameraLimits::default`].
    pub(crate) const DEFAULT_RAD: Self = Self::Curve {
        low_zoom: 3.0,
        high_zoom: 16.0,
        low_pitch: 0.0,
        high_pitch: DEFAULT_PITCH_MAX,
        curve: CubicBezierInterpolator::EASE_IN_OUT,
    };

    /// Constant pitch ceiling across all zoom levels.
    #[must_use]
    pub const fn fixed(pitch: f64) -> Self {
        Self::Fixed(pitch)
    }

    /// Default zoom-curved pitch ceiling scaled to `high_pitch` degrees at
    /// street zoom (`≥ 16`), keeping `0°` at orbital zoom (`≤ 3`).
    #[must_use]
    pub const fn default_with_max(high_pitch: f64) -> Self {
        Self::Curve {
            low_zoom: 3.0,
            high_zoom: 16.0,
            low_pitch: 0.0,
            high_pitch,
            curve: CubicBezierInterpolator::EASE_IN_OUT,
        }
    }

    /// Highest pitch ceiling across all zoom levels.
    #[must_use]
    pub const fn max(self) -> f64 {
        match self {
            Self::Fixed(pitch) => pitch,
            Self::Curve { high_pitch, .. } => high_pitch,
        }
    }

    /// Lowest pitch ceiling across all zoom levels.
    #[must_use]
    pub const fn min(self) -> f64 {
        match self {
            Self::Fixed(pitch) => pitch,
            Self::Curve { low_pitch, .. } => low_pitch,
        }
    }

    /// Evaluates the pitch ceiling at `apparent_zoom` (in the same unit as the
    /// stored pitch values).
    #[must_use]
    pub fn at(self, apparent_zoom: f64) -> f64 {
        match self {
            Self::Fixed(pitch) => pitch,
            Self::Curve { low_zoom, high_zoom, low_pitch, high_pitch, curve } => {
                if !apparent_zoom.is_finite() || apparent_zoom >= high_zoom {
                    return high_pitch;
                }
                if apparent_zoom <= low_zoom {
                    return low_pitch;
                }
                let span = high_zoom - low_zoom;
                if span <= 0.0 || !span.is_finite() {
                    return high_pitch;
                }
                let t = ((apparent_zoom - low_zoom) / span).clamp(0.0, 1.0);
                let s = curve.solve(t).clamp(0.0, 1.0);
                low_pitch + (high_pitch - low_pitch) * s
            }
        }
    }

    /// Maps the pitch values (for example converting between degrees and
    /// radians, or clamping to the engine's pitch range) while keeping any
    /// zoom curve.
    #[must_use]
    pub fn map(self, mut f: impl FnMut(f64) -> f64) -> Self {
        match self {
            Self::Fixed(pitch) => Self::Fixed(f(pitch)),
            Self::Curve { low_zoom, high_zoom, low_pitch, high_pitch, curve } => {
                Self::Curve { low_zoom, high_zoom, low_pitch: f(low_pitch), high_pitch: f(high_pitch), curve }
            }
        }
    }

    /// Converts pitch values from degrees to radians.
    #[must_use]
    pub fn to_radians(self) -> Self {
        self.map(mln_style::math::deg2rad)
    }

    /// Converts pitch values from radians to degrees.
    #[must_use]
    pub fn to_degrees(self) -> Self {
        self.map(mln_style::math::rad2deg)
    }

    /// Validates that all zoom and pitch values are finite and ordered
    /// (`low_zoom < high_zoom` and `low_pitch <= high_pitch` for curves).
    pub(crate) fn validate(self) -> Result<(), Error> {
        match self {
            Self::Fixed(pitch) => {
                if !pitch.is_finite() {
                    return Err(Error::invalid_argument("camera max_pitch must be finite"));
                }
                Ok(())
            }
            Self::Curve { low_zoom, high_zoom, low_pitch, high_pitch, .. } => {
                if ![low_zoom, high_zoom, low_pitch, high_pitch].iter().all(|v| v.is_finite()) {
                    return Err(Error::invalid_argument("camera max_pitch curve values must be finite"));
                }
                if low_zoom >= high_zoom {
                    return Err(Error::invalid_argument("camera max_pitch curve low_zoom must be less than high_zoom"));
                }
                if low_pitch > high_pitch {
                    return Err(Error::invalid_argument("camera max_pitch curve low_pitch must be at most high_pitch"));
                }
                Ok(())
            }
        }
    }
}

impl Default for PitchLimit {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl From<f64> for PitchLimit {
    fn from(pitch: f64) -> Self {
        Self::Fixed(pitch)
    }
}

/// How a map constrains camera bearing, in degrees clockwise from north.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BearingLimit {
    /// Bearing is unconstrained at every zoom level.
    Free,
    /// Bearing is locked to `bearing` degrees at every zoom level.
    Locked { bearing: f64 },
    /// Bearing is free at high zoom and locks to `bearing` degrees below
    /// `min_zoom` (evaluated in apparent zoom).
    LockedBelow { min_zoom: f64, bearing: f64 },
}

impl BearingLimit {
    /// Default apparent zoom threshold below which bearing locks to north.
    pub const DEFAULT_LOCKED_BELOW_ZOOM: f64 = 5.5;

    /// Always locked to north (`0°`).
    pub const NORTH_UP: Self = Self::Locked { bearing: 0.0 };

    /// Default bearing limit: free at high zoom, north-up below zoom `5.5`.
    pub const DEFAULT: Self = Self::LockedBelow { min_zoom: Self::DEFAULT_LOCKED_BELOW_ZOOM, bearing: 0.0 };

    /// Normalizes a finite bearing in degrees into `(-180, 180]`, canonicalizing
    /// `-0.0` to `0.0`.
    fn normalize_bearing(bearing: f64) -> f64 {
        let wrapped = mln_style::math::wrap(bearing, -180.0, 180.0);
        if wrapped == 0.0 { 0.0 } else { wrapped }
    }

    /// Validates that zoom and bearing parameters are finite, normalizing the
    /// bearing into `(-180, 180]`.
    pub(crate) fn validated(self) -> Result<Self, Error> {
        match self {
            Self::Free => Ok(Self::Free),
            Self::Locked { bearing } => {
                if !bearing.is_finite() {
                    return Err(Error::invalid_argument("camera bearing limit must be finite"));
                }
                Ok(Self::Locked { bearing: Self::normalize_bearing(bearing) })
            }
            Self::LockedBelow { min_zoom, bearing } => {
                if !min_zoom.is_finite() || !bearing.is_finite() {
                    return Err(Error::invalid_argument("camera bearing limit must be finite"));
                }
                Ok(Self::LockedBelow { min_zoom, bearing: Self::normalize_bearing(bearing) })
            }
        }
    }

    /// The locked bearing in degrees at `apparent_zoom`, or `None` when
    /// bearing is free there.
    #[must_use]
    pub fn locked_bearing_at(self, apparent_zoom: f64) -> Option<f64> {
        match self {
            Self::Free => None,
            Self::Locked { bearing } => Some(bearing),
            Self::LockedBelow { min_zoom, bearing } => {
                (apparent_zoom.is_finite() && apparent_zoom < min_zoom).then_some(bearing)
            }
        }
    }

    /// The locked bearing as a transform angle (`-bearing` in radians) at
    /// `apparent_zoom`, or `None` when bearing is free there.
    #[must_use]
    pub(crate) fn locked_angle_at(self, apparent_zoom: f64) -> Option<f64> {
        self.locked_bearing_at(apparent_zoom).map(|bearing| mln_style::math::deg2rad(-bearing))
    }

    /// Target bearing when locked, if this limit ever locks bearing.
    #[must_use]
    pub const fn locked_bearing(self) -> Option<f64> {
        match self {
            Self::Free => None,
            Self::Locked { bearing } | Self::LockedBelow { bearing, .. } => Some(bearing),
        }
    }
}

impl Default for BearingLimit {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The limits a map's camera rests within.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraLimits {
    /// The area the center stays within, or `None` when no area limits it.
    pub bounds: Option<LatLngBounds>,
    /// How the map constrains the camera to the world or `bounds`.
    pub constrain_mode: ConstrainMode,
    pub min_zoom: f64,
    pub max_zoom: f64,
    /// The least pitch, in radians.
    pub min_pitch: f64,
    /// The pitch ceiling, in radians (fixed or zoom-curved).
    pub max_pitch: PitchLimit,
    /// Bearing constraint (in degrees).
    pub bearing: BearingLimit,
    /// How pan, fling, and anchored zoom move the camera on a globe.
    pub globe_pan_mode: GlobePanMode,
}

impl Default for CameraLimits {
    fn default() -> Self {
        CameraLimits {
            bounds: None,
            constrain_mode: ConstrainMode::default(),
            min_zoom: MIN_ZOOM,
            max_zoom: f64::from(DEFAULT_MAX_ZOOM),
            min_pitch: PITCH_MIN,
            max_pitch: PitchLimit::DEFAULT_RAD,
            bearing: BearingLimit::DEFAULT,
            globe_pan_mode: GlobePanMode::default(),
        }
    }
}

impl CameraLimits {
    /// The widest limits that any map allows (no spatial bounds, no constrain
    /// mode, full zoom and pitch range, free bearing).
    #[must_use]
    pub(crate) fn widest() -> Self {
        CameraLimits {
            bounds: None,
            constrain_mode: ConstrainMode::None,
            min_zoom: MIN_ZOOM,
            max_zoom: MAX_ZOOM,
            min_pitch: PITCH_MIN,
            max_pitch: PitchLimit::Fixed(PITCH_MAX),
            bearing: BearingLimit::Free,
            globe_pan_mode: GlobePanMode::Turntable,
        }
    }

    /// Fixed-limit defaults (`max_pitch: Fixed(60°)`, `bearing: Free`), for
    /// callers or tests that want unconstrained pitch/bearing behavior.
    #[must_use]
    pub fn fixed() -> Self {
        CameraLimits { max_pitch: PitchLimit::Fixed(DEFAULT_PITCH_MAX), bearing: BearingLimit::Free, ..Self::default() }
    }

    /// The resting maximum pitch at `apparent_zoom`, in radians (never below
    /// `min_pitch`).
    #[must_use]
    pub fn max_pitch_at(&self, apparent_zoom: f64) -> f64 {
        self.max_pitch.at(apparent_zoom).max(self.min_pitch)
    }

    /// These limits with each zoom and pitch clamped to the range that any
    /// map allows, or `Err` for limits that leave the camera nowhere to go:
    /// a number that isn't finite, a minimum above its maximum, an invalid
    /// pitch curve or bearing limit, or invalid bounds. Infinite bounds become
    /// `None`.
    pub(crate) fn validated(self) -> Result<Self, Error> {
        if ![self.min_zoom, self.max_zoom, self.min_pitch].iter().all(|value| value.is_finite()) {
            return Err(Error::invalid_argument("camera limits must be finite"));
        }
        self.max_pitch.validate()?;
        let bearing = self.bearing.validated()?;
        if self.bounds.is_some_and(|bounds| !bounds.valid()) {
            return Err(Error::invalid_argument("camera bounds are invalid"));
        }
        if self.min_zoom > self.max_zoom {
            return Err(Error::invalid_argument("the minimum zoom must be at most the maximum zoom"));
        }
        if self.min_pitch > self.max_pitch.max() {
            return Err(Error::invalid_argument("the minimum pitch must be at most the maximum pitch"));
        }
        Ok(CameraLimits {
            bounds: self.bounds.filter(|bounds| *bounds != LatLngBounds::infinite()),
            constrain_mode: self.constrain_mode,
            min_zoom: self.min_zoom.clamp(MIN_ZOOM, MAX_ZOOM),
            max_zoom: self.max_zoom.clamp(MIN_ZOOM, MAX_ZOOM),
            min_pitch: self.min_pitch.clamp(PITCH_MIN, PITCH_MAX),
            max_pitch: self.max_pitch.map(|pitch| pitch.clamp(PITCH_MIN, PITCH_MAX)),
            bearing,
            globe_pan_mode: self.globe_pan_mode,
        })
    }
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;

    use super::*;

    #[test]
    fn pitch_limit_evaluates_fixed_and_curved_ceilings() {
        let fixed = PitchLimit::Fixed(45.0);
        assert_eq!(fixed.at(-2.0), 45.0);
        assert_eq!(fixed.at(10.0), 45.0);
        assert_eq!(fixed.at(25.0), 45.0);

        let linear = PitchLimit::Curve {
            low_zoom: 4.0,
            high_zoom: 12.0,
            low_pitch: 0.0,
            high_pitch: 60.0,
            curve: CubicBezierInterpolator::LINEAR,
        };
        assert_eq!(linear.at(2.0), 0.0);
        assert_eq!(linear.at(4.0), 0.0);
        assert_abs_diff_eq!(linear.at(8.0), 30.0, epsilon = 1e-6);
        assert_eq!(linear.at(12.0), 60.0);
        assert_eq!(linear.at(18.0), 60.0);
        assert_eq!(linear.at(f64::NAN), 60.0);

        // Default ease-in-out curve is strictly monotonic between endpoints.
        let default = PitchLimit::DEFAULT;
        assert_eq!(default.at(3.0), 0.0);
        assert_eq!(default.at(16.0), 60.0);
        let mut prev = 0.0;
        for step in 1..=13 {
            let z = 3.0 + f64::from(step);
            let value = default.at(z);
            assert!(value > prev, "expected monotonic increase at z={z}: {value} <= {prev}");
            prev = value;
        }
    }

    #[test]
    fn pitch_limit_validation_rejects_invalid_curves() {
        assert!(PitchLimit::Fixed(f64::NAN).validate().is_err());
        assert!(PitchLimit::Fixed(f64::INFINITY).validate().is_err());
        assert!(
            PitchLimit::Curve {
                low_zoom: 10.0,
                high_zoom: 10.0,
                low_pitch: 0.0,
                high_pitch: 60.0,
                curve: CubicBezierInterpolator::LINEAR,
            }
            .validate()
            .is_err()
        );
        assert!(
            PitchLimit::Curve {
                low_zoom: 12.0,
                high_zoom: 4.0,
                low_pitch: 0.0,
                high_pitch: 60.0,
                curve: CubicBezierInterpolator::LINEAR,
            }
            .validate()
            .is_err()
        );
        assert!(
            PitchLimit::Curve {
                low_zoom: 4.0,
                high_zoom: 12.0,
                low_pitch: 40.0,
                high_pitch: 20.0,
                curve: CubicBezierInterpolator::LINEAR,
            }
            .validate()
            .is_err()
        );
        assert!(PitchLimit::DEFAULT.validate().is_ok());
    }

    #[test]
    fn bearing_limit_normalizes_and_gates_by_zoom() {
        assert_eq!(BearingLimit::Free.locked_bearing_at(0.0), None);
        assert_eq!(BearingLimit::Locked { bearing: 90.0 }.locked_bearing_at(20.0), Some(90.0));
        assert_eq!(BearingLimit::DEFAULT.locked_bearing_at(5.49), Some(0.0));
        assert_eq!(BearingLimit::DEFAULT.locked_bearing_at(5.5), None);

        let wrapped = BearingLimit::Locked { bearing: 270.0 }.validated().unwrap();
        assert_eq!(wrapped, BearingLimit::Locked { bearing: -90.0 });

        let neg_zero = BearingLimit::Locked { bearing: -0.0 }.validated().unwrap();
        assert_eq!(neg_zero, BearingLimit::Locked { bearing: 0.0 });
        assert!(matches!(neg_zero, BearingLimit::Locked { bearing } if bearing.is_sign_positive()));

        assert!(BearingLimit::Locked { bearing: f64::NAN }.validated().is_err());
        assert!(BearingLimit::LockedBelow { min_zoom: f64::INFINITY, bearing: 0.0 }.validated().is_err());
    }

    #[test]
    fn camera_limits_validation_clamps_curve_pitches_and_checks_min_pitch() {
        let wide = CameraLimits {
            max_pitch: PitchLimit::Curve {
                low_zoom: 2.0,
                high_zoom: 10.0,
                low_pitch: -1.0,
                high_pitch: 4.0,
                curve: CubicBezierInterpolator::LINEAR,
            },
            ..CameraLimits::default()
        }
        .validated()
        .unwrap();
        assert_eq!(wide.max_pitch.min(), PITCH_MIN);
        assert_eq!(wide.max_pitch.max(), PITCH_MAX);

        let inverted = CameraLimits { min_pitch: 1.0, max_pitch: PitchLimit::Fixed(0.5), ..CameraLimits::default() };
        assert!(inverted.validated().is_err());
    }
}
