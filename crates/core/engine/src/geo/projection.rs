use mln_style::constants::{LATITUDE_MAX, TILE_SIZE_D};
use mln_style::crs::WorldMapping;
use mln_style::error::Error;
use mln_style::geo::{LatLng, WrapMode};
use mln_style::geometry::Point;
use mln_style::math::{clamp_f64, deg2rad};

use crate::camera::constants::{MAX_ZOOM, MIN_ZOOM};
use crate::geo::constants::{EARTH_RADIUS_M, M2PI};

/// Spherical Mercator projection
/// <https://github.com/openlayers/docs/blob/c7ab69156e17bedc1059d64d7a864b7868e354c1/library/spherical_mercator.rst>:
/// its points and locations are Mercator's [`WorldMapping`]'s, which holds
/// its formulas.
pub struct Projection;

impl Projection {
    /// Map pixel width at given scale.
    #[must_use]
    pub(crate) fn world_size(scale: f64) -> f64 {
        scale * TILE_SIZE_D
    }

    #[must_use]
    pub fn meters_per_pixel_at_latitude(lat: f64, zoom: f64) -> f64 {
        let constrained_zoom = clamp_f64(zoom, MIN_ZOOM, MAX_ZOOM);
        let constrained_scale = 2.0f64.powf(constrained_zoom);
        let constrained_latitude = clamp_f64(lat, -LATITUDE_MAX, LATITUDE_MAX);
        deg2rad(constrained_latitude).cos() * M2PI * EARTH_RADIUS_M / Self::world_size(constrained_scale)
    }

    /// The point of `lat_lng` in a world `scale` times the tile size wide,
    /// as Mercator's [`WorldMapping::project`] puts it.
    #[must_use]
    pub fn project(lat_lng: &LatLng, scale: f64) -> Point<f64> {
        WorldMapping::default().project(lat_lng, scale)
    }

    /// The point of `lat_lng` on a world `2^zoom` tiles wide.
    #[must_use]
    pub(crate) fn project_zoom(lat_lng: &LatLng, zoom: i32) -> Point<f64> {
        Self::project(lat_lng, 2f64.powi(zoom) / TILE_SIZE_D)
    }

    /// The location of a point in a world `scale` times the tile size wide,
    /// as Mercator's [`WorldMapping::unproject`] finds it. Fails with the
    /// [`LatLng::new`] error for a NaN or infinite result.
    pub fn unproject(p: &Point<f64>, scale: f64, wrap_mode: WrapMode) -> Result<LatLng, Error> {
        WorldMapping::default().unproject(p, scale, wrap_mode)
    }
}

#[cfg(test)]
#[path = "projection_test.rs"]
mod projection_test;
