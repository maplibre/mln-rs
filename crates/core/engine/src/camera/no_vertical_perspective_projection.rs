// Spherical vertical perspective projection in a build without the `globe`
// feature. All callers sit under `view.is_globe()` / `projection_transition() > 0.0`
// branches, which constant-fold to `false` so LLVM eliminates these stubs.

use glam::{DMat4, DVec3, DVec4};
use mln_style::geo::{LatLng, WrapMode};
use mln_style::geometry::Point;
use mln_style::size::Size;

use crate::camera::ApparentZoom;
use crate::camera::projection::{ProjectedTilePoint, ProjectionData};
use crate::camera::view::View;
use crate::geo::ScreenCoordinate;
use crate::tile::UnwrappedTileID;

/// The globe projection. Without the `globe` feature, views stay flat.
#[derive(Clone, Copy, Debug, Default)]
pub struct VerticalPerspectiveProjection;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CenterAndBearing {
    pub(crate) center: LatLng,
    pub(crate) bearing: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct TrackballHold;

#[derive(Clone, Copy, Debug)]
pub(crate) struct GlobeTurn {
    pub(crate) radians_per_pixel: f64,
}

#[expect(dead_code, reason = "same methods as with the globe feature; dead under is_globe() == false")]
impl VerticalPerspectiveProjection {
    pub const GLOBE_RADIUS_METERS: f64 = 6_371_008.8;

    #[inline]
    #[must_use]
    pub(crate) fn globe_radius_at(_apparent_zoom: ApparentZoom) -> f64 {
        1.0
    }

    #[inline]
    #[must_use]
    pub(crate) fn planet_scale(_center_latitude: f64) -> f64 {
        1.0
    }

    #[inline]
    #[must_use]
    pub fn tile_coordinates_to_sphere(_tile_point: &Point<f64>, _tile_id: &UnwrappedTileID) -> DVec3 {
        DVec3::ZERO
    }

    #[inline]
    pub(crate) fn near_z(view: &View) -> f64 {
        view.near_z()
    }

    #[inline]
    #[must_use]
    pub(crate) fn globe_view_projection_matrix(_view: &View, _radius: f64) -> DMat4 {
        DMat4::IDENTITY
    }

    #[inline]
    #[must_use]
    pub(crate) fn clipping_plane(_view: &View, _radius: f64) -> DVec4 {
        DVec4::ZERO
    }

    #[inline]
    #[must_use]
    pub(crate) fn camera_position(_view: &View, _radius: f64) -> DVec3 {
        DVec3::ZERO
    }

    #[inline]
    #[must_use]
    pub(crate) fn surface_vector(_lat_lng: &LatLng) -> DVec3 {
        DVec3::Z
    }

    #[inline]
    pub(crate) fn surface_vector_to_lat_lng(_surface: DVec3) -> Option<LatLng> {
        None
    }

    #[inline]
    pub(crate) fn sphere_point_to_world(_view: &View, _point: DVec3) -> Option<DVec3> {
        None
    }

    #[inline]
    pub(crate) fn screen_coordinate_to_surface(_view: &View, _point: &ScreenCoordinate, _height: f64) -> DVec3 {
        DVec3::Z
    }

    #[inline]
    #[must_use]
    pub(crate) fn screen_coordinate_hits_globe(_view: &View, _point: &ScreenCoordinate, _height: f64) -> bool {
        false
    }

    #[inline]
    #[must_use]
    pub(crate) fn conditioned_pivot_anchor(
        _view: &View,
        anchor: &ScreenCoordinate,
        _height: f64,
        _changes_pitch: bool,
    ) -> Option<ScreenCoordinate> {
        Some(*anchor)
    }

    #[inline]
    pub(crate) fn screen_coordinate_to_lat_lng(
        _view: &View,
        _point: &ScreenCoordinate,
        _height: f64,
        _wrap_mode: WrapMode,
    ) -> Option<LatLng> {
        None
    }

    #[inline]
    #[must_use]
    pub(crate) fn lat_lng_to_screen_coordinate(
        _view: &View,
        _lat_lng: &LatLng,
        _height: f64,
    ) -> (ScreenCoordinate, DVec4) {
        (ScreenCoordinate::new(0.0, 0.0), DVec4::ZERO)
    }

    #[inline]
    pub(crate) fn hides(_view: &View, _lat_lng: &LatLng, _height: f64) -> bool {
        false
    }

    #[inline]
    pub(crate) fn center_for_location_at_point(
        _view: &View,
        _lat_lng: &LatLng,
        _anchor: &ScreenCoordinate,
        _height: f64,
    ) -> Option<LatLng> {
        None
    }

    #[inline]
    pub(crate) fn zoom_around_point(
        _view: &View,
        _anchor: &ScreenCoordinate,
        _zoom_location: &LatLng,
        _height: f64,
        _zoom_delta: f64,
        _free_bearing: bool,
    ) -> Option<(LatLng, Option<f64>)> {
        None
    }

    #[inline]
    pub(crate) fn max_latitude(_size: Size, _apparent_zoom: ApparentZoom) -> f64 {
        mln_style::constants::LATITUDE_MAX
    }

    #[inline]
    #[must_use]
    pub(crate) fn pan_center(view: &View, _offset: &ScreenCoordinate) -> LatLng {
        view.center(WrapMode::Unwrapped)
    }

    #[inline]
    #[must_use]
    pub(crate) fn drag_camera(
        view: &View,
        _point: &ScreenCoordinate,
        _pan_delta: &ScreenCoordinate,
        _height: f64,
    ) -> CenterAndBearing {
        CenterAndBearing { center: view.center(WrapMode::Unwrapped), bearing: 0.0 }
    }

    #[inline]
    #[must_use]
    pub(crate) fn trackball_grab(_view: &View, _point: &ScreenCoordinate, _height: f64) -> TrackballHold {
        TrackballHold
    }

    #[inline]
    #[must_use]
    pub(crate) fn trackball_drag(
        _hold: &TrackballHold,
        _point: &ScreenCoordinate,
        _height: f64,
        _near: &LatLng,
    ) -> Option<CenterAndBearing> {
        None
    }

    #[inline]
    #[must_use]
    pub(crate) fn drag_turn(
        _view: &View,
        _point: Option<&ScreenCoordinate>,
        _direction: &ScreenCoordinate,
        _height: f64,
    ) -> Option<GlobeTurn> {
        None
    }

    #[inline]
    #[must_use]
    pub(crate) fn turn_camera(view: &View, _turn: &GlobeTurn, _angle: f64) -> CenterAndBearing {
        CenterAndBearing { center: view.center(WrapMode::Unwrapped), bearing: 0.0 }
    }

    #[inline]
    #[must_use]
    pub(crate) fn fling_camera(
        view: &View,
        _center: &ScreenCoordinate,
        _offset: &ScreenCoordinate,
    ) -> CenterAndBearing {
        CenterAndBearing { center: view.center(WrapMode::Unwrapped), bearing: 0.0 }
    }

    #[inline]
    #[must_use]
    pub(crate) fn interpolate_camera(from: &CenterAndBearing, _to: &CenterAndBearing, _t: f64) -> CenterAndBearing {
        *from
    }

    #[inline]
    #[must_use]
    pub(crate) fn drag_center(
        view: &View,
        _point: &ScreenCoordinate,
        _pan_delta: &ScreenCoordinate,
        _height: f64,
    ) -> LatLng {
        view.center(WrapMode::Unwrapped)
    }

    #[inline]
    #[must_use]
    pub(crate) fn drag_center_holding(
        _view: &View,
        _location: &LatLng,
        _point: &ScreenCoordinate,
        _height: f64,
    ) -> Option<LatLng> {
        None
    }

    #[inline]
    #[must_use]
    pub(crate) fn difference_of_angles_degrees(_from: f64, _to: f64) -> f64 {
        0.0
    }

    #[inline]
    #[must_use]
    pub(crate) fn surface_distance_pixels(_radius: f64, _a: &LatLng, _b: &LatLng) -> f64 {
        0.0
    }

    #[inline]
    #[must_use]
    pub(crate) fn interpolate_lat_lng(start: &LatLng, _delta_latitude: f64, _delta_longitude: f64, _t: f64) -> LatLng {
        *start
    }

    #[inline]
    pub(crate) fn tile_anchor(_view: &View, _tile_id: &UnwrappedTileID) -> Point<f64> {
        Point::new(0.0, 0.0)
    }

    #[inline]
    pub(crate) fn projection_data(
        _view: &View,
        _tile_id: &UnwrappedTileID,
        _mercator_matrix: &DMat4,
    ) -> ProjectionData {
        ProjectionData::default()
    }

    #[inline]
    pub(crate) fn project_tile_point(
        _data: &ProjectionData,
        _tile_id: &UnwrappedTileID,
        _point: &Point<f64>,
        _elevation: f64,
    ) -> ProjectedTilePoint {
        ProjectedTilePoint { point: Point::new(0.0, 0.0), signed_distance_from_camera: 0.0, occluded: false }
    }

    #[inline]
    pub(crate) fn drawn_tile_point(
        _data: &ProjectionData,
        _tile_id: &UnwrappedTileID,
        _point: &Point<f64>,
        _elevation: f64,
    ) -> ProjectedTilePoint {
        ProjectedTilePoint { point: Point::new(0.0, 0.0), signed_distance_from_camera: 0.0, occluded: false }
    }

    #[inline]
    pub(crate) fn map_aligned_scale(_view: &View) -> f64 {
        1.0
    }

    #[inline]
    pub(crate) fn pixel_scale(_view: &View) -> f64 {
        1.0
    }

    #[inline]
    pub(crate) fn line_scale_at(_view: &View, _point: &Point<f64>, _tile: &UnwrappedTileID) -> f64 {
        1.0
    }

    #[inline]
    pub(crate) fn map_aligned_scale_at(_view: &View, _tile_anchor: &Point<f64>, _tile_id: &UnwrappedTileID) -> f64 {
        1.0
    }
}
