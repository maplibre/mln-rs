//! Maps, the types that describe their camera and view, and offline regions.

use mln_style::error::Error;

use crate::ffi;

/// A size in logical pixels, which the map's scale factor turns into pixels.
#[ffi::remote(mln_style::size::Size)]
pub struct LogicalSize {
    pub width: u32,
    pub height: u32,
}

/// A geographic coordinate, in degrees.
#[ffi::record(c_receiver = "coordinate")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LatLng {
    pub latitude: f64,
    pub longitude: f64,
}

/// The coordinate, checked to have a finite latitude from -90 to 90 and a
/// finite longitude. The longitude keeps the copy of the world that it names.
impl TryFrom<LatLng> for mln_style::geo::LatLng {
    type Error = Error;

    fn try_from(coordinate: LatLng) -> Result<Self, Error> {
        let LatLng { latitude, longitude } = coordinate;
        if !(-90.0..=90.0).contains(&latitude) || !longitude.is_finite() {
            return Err(Error::invalid_argument(
                "latitude must be finite and within [-90, 90], and longitude must be finite",
            ));
        }
        Self::new(latitude, longitude)
    }
}

impl From<mln_style::geo::LatLng> for LatLng {
    fn from(coordinate: mln_style::geo::LatLng) -> Self {
        Self { latitude: coordinate.latitude(), longitude: coordinate.longitude() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_must_be_on_the_globe() {
        let inside = mln_style::geo::LatLng::try_from(LatLng { latitude: 90.0, longitude: 540.0 }).unwrap();
        assert_eq!(LatLng::from(inside), LatLng { latitude: 90.0, longitude: 540.0 });
        for (latitude, longitude) in [(90.5, 0.0), (f64::NAN, 0.0), (0.0, f64::INFINITY)] {
            let error = mln_style::geo::LatLng::try_from(LatLng { latitude, longitude }).unwrap_err();
            assert!(error.message.contains("within [-90, 90]"), "{error}");
        }
    }
}
