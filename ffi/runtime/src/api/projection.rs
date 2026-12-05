//! Convert between coordinates, screen points, and projected meters.

use std::sync::Arc;

use mln_engine::geo::projection::Projection;
use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;
use mln_style::geo::WrapMode;
use parking_lot::Mutex;

use crate::api::map::{Camera, CameraOptions, LatLng, Map, MapView, ScreenPoint};
use crate::{camera, ffi, projection};

/// A point in the Web Mercator projection, in meters.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProjectedMeters {
    pub northing: f64,
    pub easting: f64,
}

/// A point in a coordinate reference system's planar coordinates.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CrsPoint {
    pub x: f64,
    pub y: f64,
}

/// An axis-aligned rectangle in a coordinate reference system's planar
/// coordinates, from its least `x` and `y` to its greatest, with `y` growing
/// north.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CrsBounds {
    pub min: CrsPoint,
    pub max: CrsPoint,
}

/// Converts coordinates as a map does, for one view of it.
///
/// Over terrain, coordinates convert on the ground that the map drew. The
/// projection doesn't follow the map, so create a new one after the map's
/// view or terrain changes.
#[ffi::object]
#[derive(Clone)]
pub struct MapProjection(Arc<Mutex<mln_engine::camera::MapProjection>>);

#[ffi::export]
impl MapProjection {
    /// Creates a projection for a view of a map, such as a frame's, or for
    /// the map's current view without one.
    ///
    /// A view doesn't record a registered projection, so a projection of a
    /// view converts in the view's [projection](MapView::projection),
    /// Mercator or a globe, unless the map draws in a registered projection
    /// now, which it converts in instead.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a part of the view is out of
    ///   range.
    /// - [`ErrorKind::InvalidState`] until the map is ready, or when it was
    ///   released.
    pub fn create(for_map: &Map, view: Option<MapView>) -> Result<Self, Error> {
        let projection = projection::create(for_map, view)?;
        Ok(Self(Arc::new(Mutex::new(projection))))
    }

    /// Reads the projection's camera.
    #[must_use]
    pub fn get_camera(&self) -> Camera {
        self.0.lock().camera().into()
    }

    /// Moves the projection's camera, without changing the map.
    ///
    /// Camera fields that the options leave out keep their values. The
    /// style's projection stays as the view had it, even at another zoom.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a part of the camera is out of
    ///   range.
    pub fn set_camera(&self, options: CameraOptions) -> Result<(), Error> {
        let camera = options.try_into()?;
        self.0.lock().set_camera(&camera);
        Ok(())
    }

    /// Finds the screen point of a coordinate.
    ///
    /// The point is in the copy of the world nearest the camera's center. On
    /// a globe, a coordinate on the far side also gets a point;
    /// [`Self::is_location_occluded`] says whether the
    /// globe hides it.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the coordinate isn't on the
    ///   globe.
    pub fn pixel_for_lat_lng(&self, coordinate: LatLng) -> Result<ScreenPoint, Error> {
        let coordinate = coordinate.try_into()?;
        Ok(self.0.lock().pixel_for_lat_lng(&coordinate).into())
    }

    /// Reports whether the globe hides a coordinate from the camera.
    ///
    /// Mercator hides nothing, so this reports false unless the view's
    /// style projection draws a globe.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the coordinate isn't on the
    ///   globe.
    #[ffi(c_result = "occluded")]
    pub fn is_location_occluded(&self, coordinate: LatLng) -> Result<bool, Error> {
        let coordinate = coordinate.try_into()?;
        Ok(self.0.lock().is_location_occluded(&coordinate))
    }

    /// Finds the coordinate at a screen point.
    ///
    /// The longitude stays between -180 and 180.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the point isn't finite.
    pub fn lat_lng_for_pixel(&self, point: ScreenPoint) -> Result<LatLng, Error> {
        let point = camera::screen_point(point, "the screen point")?;
        Ok(self.0.lock().lat_lng_for_pixel(&point, WrapMode::Wrapped)?.into())
    }

    /// Finds the coordinate at a screen point, without wrapping its
    /// longitude.
    ///
    /// The longitude can fall outside -180 to 180, to show which copy of the
    /// world the point is in.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the point isn't finite.
    pub fn lat_lng_for_pixel_unwrapped(&self, point: ScreenPoint) -> Result<LatLng, Error> {
        let point = camera::screen_point(point, "the screen point")?;
        Ok(self.0.lock().lat_lng_for_pixel(&point, WrapMode::Unwrapped)?.into())
    }

    /// Finds the screen points of several coordinates, as
    /// [`pixel_for_lat_lng`](Self::pixel_for_lat_lng) does.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a coordinate isn't on the globe.
    #[ffi(result_len = coordinates)]
    pub fn pixels_for_lat_lngs(&self, coordinates: &[LatLng]) -> Result<Vec<ScreenPoint>, Error> {
        let coordinates: Vec<mln_style::geo::LatLng> =
            coordinates.iter().map(|coordinate| (*coordinate).try_into()).collect::<Result<_, _>>()?;
        let projection = self.0.lock();
        Ok(coordinates.iter().map(|coordinate| projection.pixel_for_lat_lng(coordinate).into()).collect())
    }

    /// Finds the coordinates at several screen points, as
    /// [`lat_lng_for_pixel`](Self::lat_lng_for_pixel) does.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a point isn't finite.
    #[ffi(result_len = points)]
    pub fn lat_lngs_for_pixels(&self, points: &[ScreenPoint]) -> Result<Vec<LatLng>, Error> {
        self.lat_lngs(points, WrapMode::Wrapped)
    }

    /// Finds the coordinates at several screen points, as
    /// [`Self::lat_lng_for_pixel_unwrapped`]
    /// does.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a point isn't finite.
    #[ffi(result_len = points)]
    pub fn lat_lngs_for_pixels_unwrapped(&self, points: &[ScreenPoint]) -> Result<Vec<LatLng>, Error> {
        self.lat_lngs(points, WrapMode::Unwrapped)
    }

    /// Reads the height of the terrain that the map drew at a coordinate, in
    /// meters above sea level with the terrain's exaggeration, or none where
    /// the map drew no terrain.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the coordinate isn't on the
    ///   globe.
    #[ffi(c_result = "elevation")]
    pub fn get_terrain_elevation(&self, coordinate: LatLng) -> Result<Option<f64>, Error> {
        let coordinate = coordinate.try_into()?;
        Ok(self.0.lock().elevation(&coordinate))
    }

    /// Computes how many meters one screen pixel covers at `latitude`, at the
    /// projection's zoom.
    ///
    /// The result ignores the camera's pitch.
    ///
    /// When the map's style projection is a registered one, such as
    /// `identity`, a pixel can cover more meters in one direction than in
    /// another. The result is then the meters that a pixel covers from left
    /// to right on the screen, at `latitude` on the longitude of the camera's
    /// center, which a scale bar or an accuracy circle there measures with.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the latitude isn't from -90 to
    ///   90.
    #[ffi(c_result = "meters_per_pixel")]
    pub fn meters_per_pixel_at_latitude(&self, latitude: f64) -> Result<f64, Error> {
        if !(-90.0..=90.0).contains(&latitude) {
            return Err(Error::invalid_argument("latitude must be finite and within [-90, 90]"));
        }
        Ok(self.0.lock().meters_per_pixel_at_latitude(latitude))
    }
}

impl MapProjection {
    /// The coordinates at `points`, all converted before any is returned.
    fn lat_lngs(&self, points: &[ScreenPoint], wrap_mode: WrapMode) -> Result<Vec<LatLng>, Error> {
        let points: Vec<_> =
            points.iter().map(|point| camera::screen_point(*point, "a screen point")).collect::<Result<_, _>>()?;
        let projection = self.0.lock();
        points.iter().map(|point| projection.lat_lng_for_pixel(point, wrap_mode).map(LatLng::from)).collect()
    }
}

impl std::fmt::Debug for MapProjection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapProjection").finish_non_exhaustive()
    }
}

/// Converts a coordinate to meters in the Web Mercator projection.
///
/// # Errors
///
/// - [`ErrorKind::InvalidArgument`] when the coordinate isn't on the globe.
#[ffi::export]
#[ffi(c_name = "projected_meters_for_lat_lng")]
pub fn projected_meters_for_lat_lng(coordinate: LatLng) -> Result<ProjectedMeters, Error> {
    let meters = Projection::projected_meters_for_lat_lng(&coordinate.try_into()?);
    Ok(ProjectedMeters { northing: meters.northing(), easting: meters.easting() })
}

/// Converts meters in the Web Mercator projection to a coordinate.
///
/// # Errors
///
/// - [`ErrorKind::InvalidArgument`] when the meters aren't finite.
#[ffi::export]
#[ffi(c_name = "lat_lng_for_projected_meters")]
pub fn lat_lng_for_projected_meters(meters: ProjectedMeters) -> Result<LatLng, Error> {
    if !meters.northing.is_finite() || !meters.easting.is_finite() {
        return Err(Error::invalid_argument("projected meters must be finite"));
    }
    let meters = mln_engine::geo::projection::ProjectedMeters::new(meters.northing, meters.easting)?;
    Ok(Projection::lat_lng_for_projected_meters(&meters).into())
}
