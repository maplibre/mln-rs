//! The headers' coordinates, for the handwritten exports that take or report
//! them, checked as they enter and converted to the core's types.

use mln_ffi_runtime::api;
use mln_style::geo::LatLng;

use crate::error::Error;
use crate::generated::types::mln_lat_lng;

/// A coordinate, checked as the binding surface's `LatLng` converts.
pub(crate) fn lat_lng(coordinate: mln_lat_lng) -> Result<LatLng, Error> {
    let mln_lat_lng { latitude, longitude } = coordinate;
    Ok(api::map::LatLng { latitude, longitude }.try_into()?)
}

pub(crate) fn from_lat_lng(coordinate: LatLng) -> mln_lat_lng {
    let api::map::LatLng { latitude, longitude } = coordinate.into();
    mln_lat_lng { latitude, longitude }
}
