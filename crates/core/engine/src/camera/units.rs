//! Camera poses use radians. Public camera and gesture options use degrees.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub(crate) struct Degrees(f64);

#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub(crate) struct Radians(f64);

macro_rules! impl_angle {
    ($unit:ty, $half_turn:expr) => {
        impl $unit {
            pub(crate) const ZERO: Self = Self(0.0);

            pub(crate) const fn new(value: f64) -> Self {
                Self(value)
            }

            pub(crate) const fn as_f64(self) -> f64 {
                self.0
            }

            /// The signed angle within one turn. A half turn wraps to the negative endpoint.
            pub(crate) fn wrap_signed(self) -> Self {
                Self(mln_style::math::wrap(self.0, -$half_turn, $half_turn))
            }

            pub(crate) fn abs(self) -> Self {
                Self(self.0.abs())
            }

            pub(crate) fn min(self, other: Self) -> Self {
                Self(self.0.min(other.0))
            }

            pub(crate) fn max(self, other: Self) -> Self {
                Self(self.0.max(other.0))
            }

            pub(crate) fn clamp(self, min: Self, max: Self) -> Self {
                self.max(min).min(max)
            }

            pub(crate) fn is_finite(self) -> bool {
                self.0.is_finite()
            }
        }

        impl Add for $unit {
            type Output = Self;
            fn add(self, rhs: Self) -> Self {
                Self(self.0 + rhs.0)
            }
        }

        impl Sub for $unit {
            type Output = Self;
            fn sub(self, rhs: Self) -> Self {
                Self(self.0 - rhs.0)
            }
        }

        impl Neg for $unit {
            type Output = Self;
            fn neg(self) -> Self {
                Self(-self.0)
            }
        }

        impl Mul<f64> for $unit {
            type Output = Self;
            fn mul(self, rhs: f64) -> Self {
                Self(self.0 * rhs)
            }
        }

        impl Div<f64> for $unit {
            type Output = Self;
            fn div(self, rhs: f64) -> Self {
                Self(self.0 / rhs)
            }
        }

        impl AddAssign for $unit {
            fn add_assign(&mut self, rhs: Self) {
                self.0 += rhs.0;
            }
        }

        impl SubAssign for $unit {
            fn sub_assign(&mut self, rhs: Self) {
                self.0 -= rhs.0;
            }
        }
    };
}

impl_angle!(Degrees, 180.0);
impl_angle!(Radians, std::f64::consts::PI);

impl Degrees {
    pub(crate) const fn from_rad(angle: Radians) -> Self {
        angle.to_deg()
    }

    pub(crate) const fn to_rad(self) -> Radians {
        Radians(self.0 * (std::f64::consts::PI / 180.0))
    }
}

impl Radians {
    pub(crate) const PI: Self = Self(std::f64::consts::PI);
    pub(crate) const FRAC_PI_2: Self = Self(std::f64::consts::FRAC_PI_2);

    pub(crate) const fn from_deg(angle: Degrees) -> Self {
        angle.to_rad()
    }

    pub(crate) const fn to_deg(self) -> Degrees {
        Degrees(mln_style::math::rad2deg(self.0))
    }

    pub(crate) fn sin(self) -> f64 {
        self.0.sin()
    }

    pub(crate) fn cos(self) -> f64 {
        self.0.cos()
    }

    pub(crate) fn tan(self) -> f64 {
        self.0.tan()
    }

    pub(crate) fn sin_cos(self) -> (f64, f64) {
        self.0.sin_cos()
    }
}

impl Div for Radians {
    type Output = f64;

    fn div(self, other: Self) -> f64 {
        self.0 / other.0
    }
}

impl mln_style::interpolate::Interpolate for Radians {
    fn interpolate(&self, to: &Self, t: f64) -> Self {
        Self(self.0.interpolate(&to.0, t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_degree_to_rad_does_not_overflow_intermediately() {
        let rad = Degrees::new(1e308).to_rad();
        assert!(rad.is_finite());
        assert_eq!(rad.as_f64(), 1e308_f64.to_radians());
    }
}
