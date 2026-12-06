//! The binding surface's camera values as the core's: each checked as it
//! enters, so that a binding's call fails with the error that names what is
//! wrong rather than a later command.

use std::time::Duration;

use glam::{DQuat, DVec3};
use mln_engine::camera as engine;
use mln_engine::camera::constants::{MAX_ZOOM, MIN_ZOOM};
use mln_engine::geo::projection::Projection;
use mln_engine::geo::{EdgeInsets as CoreEdgeInsets, NorthOrientation as CoreNorthOrientation, ScreenCoordinate};
use mln_runtime::{CameraFitArea, TileOptions, ViewportOptions};
use mln_style::constants::{TILE_SIZE_D, TILE_SIZE_I};
use mln_style::error::Error;
use mln_style::geo::WrapMode;
use mln_style::geometry::for_each_point;
use mln_style::size::Size;

use crate::api::camera::{
    AnimationOptions, BoundOptions, CameraDelta, CameraFitOptions, FreeCameraOptions, MapTileOptions,
    MapViewportOptions, ProjectionModeOptions,
};
use crate::api::map::{
    Camera, CameraOptions, EdgeInsets, LatLng, LatLngBounds, NorthOrientation, Quaternion, ScreenPoint, UnitBezier,
    Vec3,
};
use crate::api::style::CanonicalTileId;
use crate::vocab::Json;

/// Fails with "`name` must be finite" unless every value of `values` is.
fn finite(values: &[f64], name: &str) -> Result<(), Error> {
    if values.iter().all(|value| value.is_finite()) {
        Ok(())
    } else {
        Err(Error::invalid_argument(format!("{name} must be finite")))
    }
}

/// `milliseconds` as a duration of whole nanoseconds: finite, not negative,
/// and below `u64::MAX` nanoseconds. `name` names it in the error.
pub(crate) fn duration_ms(milliseconds: f64, name: &str) -> Result<Duration, Error> {
    let nanos = milliseconds * 1e6;
    if milliseconds.is_finite() && milliseconds >= 0.0 && nanos < u64::MAX as f64 {
        Ok(Duration::from_nanos(nanos.round() as u64))
    } else {
        Err(Error::invalid_argument(format!("{name} must be finite, not negative, and fit the native duration range")))
    }
}

/// The point, checked to be finite. `name` names it in the error.
pub(crate) fn screen_point(point: ScreenPoint, name: &str) -> Result<ScreenCoordinate, Error> {
    finite(&[point.x, point.y], name)?;
    Ok(ScreenCoordinate::new(point.x, point.y))
}

impl From<ScreenCoordinate> for ScreenPoint {
    fn from(point: ScreenCoordinate) -> Self {
        Self { x: point.x, y: point.y }
    }
}

/// The insets, checked to be finite and at least 0. `name` names them in the
/// error.
pub(crate) fn edge_insets(insets: EdgeInsets, name: &str) -> Result<CoreEdgeInsets, Error> {
    let EdgeInsets { top, left, bottom, right } = insets;
    if ![top, left, bottom, right].iter().all(|value| value.is_finite() && *value >= 0.0) {
        return Err(Error::invalid_argument(format!("{name} must be finite and at least 0")));
    }
    Ok(CoreEdgeInsets { top, left, bottom, right })
}

impl From<CoreEdgeInsets> for EdgeInsets {
    fn from(insets: CoreEdgeInsets) -> Self {
        let CoreEdgeInsets { top, left, bottom, right } = insets;
        Self { top, left, bottom, right }
    }
}

/// The bounds, checked to have corners on the globe, with the southwest one
/// south and west of the northeast one.
impl TryFrom<LatLngBounds> for mln_style::geo::LatLngBounds {
    type Error = Error;

    fn try_from(bounds: LatLngBounds) -> Result<Self, Error> {
        let southwest = mln_style::geo::LatLng::try_from(bounds.southwest)?;
        let northeast = mln_style::geo::LatLng::try_from(bounds.northeast)?;
        if southwest.latitude() > northeast.latitude() || southwest.longitude() > northeast.longitude() {
            return Err(Error::invalid_argument("bounds' southwest must be south and west of their northeast"));
        }
        Ok(Self::hull(southwest, northeast))
    }
}

impl From<mln_style::geo::LatLngBounds> for LatLngBounds {
    fn from(bounds: mln_style::geo::LatLngBounds) -> Self {
        Self { southwest: bounds.southwest().into(), northeast: bounds.northeast().into() }
    }
}

/// The control points of `curve`, checked to be finite with `x1` and `x2`
/// within 0 to 1. `name` names the curve in the error.
pub(crate) fn unit_bezier_points(curve: UnitBezier, name: &str) -> Result<[f64; 4], Error> {
    let UnitBezier { x1, y1, x2, y2 } = curve;
    if ![x1, y1, x2, y2].iter().all(|value| value.is_finite())
        || !(0.0..=1.0).contains(&x1)
        || !(0.0..=1.0).contains(&x2)
    {
        return Err(Error::invalid_argument(format!("{name} must have x1 and x2 within [0, 1], and finite points")));
    }
    Ok([x1, y1, x2, y2])
}

/// The curve, checked to have finite control points with `x1` and `x2`
/// within 0 to 1.
impl TryFrom<UnitBezier> for mln_style::unitbezier::UnitBezier {
    type Error = Error;

    fn try_from(curve: UnitBezier) -> Result<Self, Error> {
        let [x1, y1, x2, y2] = unit_bezier_points(curve, "a timing curve")?;
        Ok(Self::new(x1, y1, x2, y2))
    }
}

impl From<NorthOrientation> for CoreNorthOrientation {
    fn from(orientation: NorthOrientation) -> Self {
        match orientation {
            NorthOrientation::Up => Self::Upwards,
            NorthOrientation::Right => Self::Rightwards,
            NorthOrientation::Down => Self::Downwards,
            NorthOrientation::Left => Self::Leftwards,
        }
    }
}

impl From<CoreNorthOrientation> for NorthOrientation {
    fn from(orientation: CoreNorthOrientation) -> Self {
        match orientation {
            CoreNorthOrientation::Upwards => Self::Up,
            CoreNorthOrientation::Rightwards => Self::Right,
            CoreNorthOrientation::Downwards => Self::Down,
            CoreNorthOrientation::Leftwards => Self::Left,
        }
    }
}

impl From<engine::Camera> for Camera {
    fn from(camera: engine::Camera) -> Self {
        Self {
            center: camera.center.into(),
            center_altitude: camera.center_altitude,
            padding: camera.padding.into(),
            zoom: camera.zoom,
            bearing: camera.bearing,
            pitch: camera.pitch,
            roll: camera.roll,
            field_of_view: camera.fov,
        }
    }
}

/// The camera, with a center on the globe and padding that is finite and at
/// least 0. A view checks the rest as a whole.
impl TryFrom<Camera> for engine::Camera {
    type Error = Error;

    fn try_from(camera: Camera) -> Result<Self, Error> {
        Ok(Self {
            center: camera.center.try_into()?,
            center_altitude: camera.center_altitude,
            padding: edge_insets(camera.padding, "the camera's padding")?,
            zoom: camera.zoom,
            bearing: camera.bearing,
            pitch: camera.pitch,
            roll: camera.roll,
            fov: camera.field_of_view,
        })
    }
}

/// The options, with each part that they set checked: a center on the globe,
/// finite numbers and anchor, and padding that is finite and at least 0.
impl TryFrom<CameraOptions> for engine::CameraOptions {
    type Error = Error;

    fn try_from(camera: CameraOptions) -> Result<Self, Error> {
        let CameraOptions { center, center_altitude, padding, anchor, zoom, bearing, pitch, roll, field_of_view } =
            camera;
        let numbers = [center_altitude, zoom, bearing, pitch, roll, field_of_view];
        finite(&numbers.into_iter().flatten().collect::<Vec<_>>(), "the camera's numbers")?;
        Ok(Self {
            center: center.map(TryInto::try_into).transpose()?,
            center_altitude,
            padding: padding.map(|padding| edge_insets(padding, "the camera's padding")).transpose()?,
            anchor: anchor.map(|anchor| screen_point(anchor, "the camera's anchor")).transpose()?,
            zoom,
            bearing,
            pitch,
            roll,
            fov: field_of_view,
        })
    }
}

impl From<engine::CameraOptions> for CameraOptions {
    fn from(camera: engine::CameraOptions) -> Self {
        Self {
            center: camera.center.map(Into::into),
            center_altitude: camera.center_altitude,
            padding: camera.padding.map(Into::into),
            anchor: camera.anchor.map(Into::into),
            zoom: camera.zoom,
            bearing: camera.bearing,
            pitch: camera.pitch,
            roll: camera.roll,
            field_of_view: camera.fov,
        }
    }
}

/// The options, with each part that they set checked: finite durations
/// that aren't negative, a positive, finite velocity, a finite zoom, and a
/// timing curve.
impl TryFrom<AnimationOptions> for engine::AnimationOptions {
    type Error = Error;

    fn try_from(animation: AnimationOptions) -> Result<Self, Error> {
        let AnimationOptions { duration_ms, velocity, min_zoom, max_duration_ms, easing, transition_id } = animation;
        if velocity.is_some_and(|velocity| !velocity.is_finite() || velocity <= 0.0) {
            return Err(Error::invalid_argument("an animation's velocity must be finite and positive"));
        }
        if min_zoom.is_some_and(|min_zoom| !min_zoom.is_finite()) {
            return Err(Error::invalid_argument("an animation's minimum zoom must be finite"));
        }
        Ok(Self {
            duration: duration_ms.map(|ms| self::duration_ms(ms, "an animation's duration")).transpose()?,
            max_duration: max_duration_ms
                .map(|ms| self::duration_ms(ms, "an animation's maximum duration"))
                .transpose()?,
            velocity,
            min_zoom,
            easing: easing.map(TryInto::try_into).transpose()?,
            transition_id,
        })
    }
}

/// The delta, with each part that it sets checked, and the animation that
/// moves the camera by it.
pub(crate) fn camera_delta(delta: CameraDelta, animation: AnimationOptions) -> Result<engine::CameraDelta, Error> {
    let CameraDelta { offset, scale, bearing, pitch, anchor } = delta;
    let delta = engine::CameraDelta {
        offset: offset.map(|offset| screen_point(offset, "the delta's offset")).transpose()?,
        scale,
        bearing,
        pitch,
        anchor: anchor.map(|anchor| ScreenCoordinate::new(anchor.x, anchor.y)),
        momentum: None,
        animation: animation.try_into()?,
        phase: engine::GesturePhase::None,
    };
    delta.validate().map_err(|error| Error::invalid_argument(error.to_string()))?;
    Ok(delta)
}

/// The options, with each part that they set checked: margin and padding
/// that are finite and at least 0, and finite numbers.
impl TryFrom<CameraFitOptions> for engine::CameraFitOptions {
    type Error = Error;

    fn try_from(fit: CameraFitOptions) -> Result<Self, Error> {
        let CameraFitOptions { margin, padding, bearing, pitch, max_zoom } = fit;
        finite(&[bearing, pitch, max_zoom].into_iter().flatten().collect::<Vec<_>>(), "the fit's numbers")?;
        Ok(Self {
            margin: margin.map(|margin| edge_insets(margin, "the fit's margin")).transpose()?.unwrap_or_default(),
            padding: padding.map(|padding| edge_insets(padding, "the fit's padding")).transpose()?,
            bearing,
            pitch,
            max_zoom,
        })
    }
}

/// An area of at least one coordinate.
pub(crate) fn coordinates_area(coordinates: &[LatLng]) -> Result<CameraFitArea, Error> {
    if coordinates.is_empty() {
        return Err(Error::invalid_argument("the coordinates must not be empty"));
    }
    let coordinates = coordinates.iter().map(|coordinate| (*coordinate).try_into()).collect::<Result<_, _>>()?;
    Ok(CameraFitArea::Coordinates(coordinates))
}

/// The area of a GeoJSON geometry object with at least one coordinate.
pub(crate) fn geometry_area(Json(geometry): Json) -> Result<CameraFitArea, Error> {
    let geometry = crate::geometry::parse(&geometry, "geometry")?;
    let mut empty = true;
    for_each_point(&geometry, &mut |_| empty = false);
    if empty {
        return Err(Error::invalid_argument("geometry must contain at least one coordinate"));
    }
    Ok(CameraFitArea::Geometry(geometry))
}

/// The limits, checked: finite numbers, minimums no greater than their
/// maximums, and bounds or none, not both.
impl TryFrom<BoundOptions> for engine::BoundOptions {
    type Error = Error;

    fn try_from(options: BoundOptions) -> Result<Self, Error> {
        let BoundOptions { bounds, min_zoom, max_zoom, min_pitch, max_pitch, unbounded } = options;
        let unbounded = unbounded == Some(true);
        if bounds.is_some() && unbounded {
            return Err(Error::invalid_argument("bounds can't be set and removed at once"));
        }
        let bounds = match bounds {
            Some(bounds) => Some(bounds.try_into()?),
            None => unbounded.then(mln_style::geo::LatLngBounds::infinite),
        };
        finite(&[min_zoom, max_zoom, min_pitch, max_pitch].into_iter().flatten().collect::<Vec<_>>(), "the limits")?;
        if let (Some(min), Some(max)) = (min_zoom, max_zoom)
            && min > max
        {
            return Err(Error::invalid_argument("the minimum zoom must be no greater than the maximum zoom"));
        }
        if let (Some(min), Some(max)) = (min_pitch, max_pitch)
            && min > max
        {
            return Err(Error::invalid_argument("the minimum pitch must be no greater than the maximum pitch"));
        }
        Ok(Self { bounds, max_zoom, min_zoom, max_pitch, min_pitch })
    }
}

/// The options, checked: a finite position, and a finite orientation of some
/// length.
impl TryFrom<FreeCameraOptions> for engine::FreeCameraOptions {
    type Error = Error;

    fn try_from(options: FreeCameraOptions) -> Result<Self, Error> {
        let FreeCameraOptions { position, orientation } = options;
        let position = position.map(|Vec3 { x, y, z }| DVec3::new(x, y, z));
        if position.is_some_and(|position| !position.is_finite()) {
            return Err(Error::invalid_argument("the free camera's position must be finite"));
        }
        let orientation = orientation.map(|Quaternion { x, y, z, w }| DQuat::from_xyzw(x, y, z, w));
        if orientation.is_some_and(|orientation| !orientation.is_finite() || orientation.length_squared() == 0.0) {
            return Err(Error::invalid_argument("the free camera's orientation must be finite and not zero"));
        }
        Ok(Self { position, orientation })
    }
}

/// The mode, checked to have finite skews.
impl TryFrom<ProjectionModeOptions> for engine::ProjectionMode {
    type Error = Error;

    fn try_from(options: ProjectionModeOptions) -> Result<Self, Error> {
        let ProjectionModeOptions { axonometric, x_skew, y_skew } = options;
        finite(&[x_skew, y_skew].into_iter().flatten().collect::<Vec<_>>(), "the skews")?;
        Ok(Self { axonometric: axonometric.map(Into::into), x_skew, y_skew })
    }
}

/// The settings, checked: a frustum offset that is finite and at least 0.
impl TryFrom<MapViewportOptions> for ViewportOptions {
    type Error = Error;

    fn try_from(options: MapViewportOptions) -> Result<Self, Error> {
        let MapViewportOptions {
            north_orientation,
            constrain_mode,
            frustum_offset,
            center_clamped_to_ground,
            globe_free_bearing,
        } = options;
        Ok(Self {
            north_orientation: north_orientation.map(Into::into),
            constrain_mode,
            frustum_offset: frustum_offset.map(|offset| edge_insets(offset, "the frustum offset")).transpose()?,
            center_clamped_to_ground,
            globe_free_bearing,
        })
    }
}

/// The settings, checked: a prefetch delta of at most 255 and finite
/// numbers.
impl TryFrom<MapTileOptions> for TileOptions {
    type Error = Error;

    fn try_from(options: MapTileOptions) -> Result<Self, Error> {
        let MapTileOptions {
            prefetch_zoom_delta,
            lod_min_radius,
            lod_scale,
            lod_pitch_threshold,
            lod_zoom_shift,
            lod_mode,
        } = options;
        let prefetch_zoom_delta = prefetch_zoom_delta
            .map(|delta| {
                u8::try_from(delta).map_err(|_| Error::invalid_argument("the prefetch zoom delta must be at most 255"))
            })
            .transpose()?;
        let numbers = [lod_min_radius, lod_scale, lod_pitch_threshold, lod_zoom_shift];
        finite(&numbers.into_iter().flatten().collect::<Vec<_>>(), "the level of detail's numbers")?;
        Ok(Self { prefetch_zoom_delta, lod_min_radius, lod_scale, lod_pitch_threshold, lod_zoom_shift, lod_mode })
    }
}

/// A tile map shows a tile that touches the view's edge within rounding as
/// well, so the camera zooms in by a sliver, which moves the tile's edges by
/// under 0.02 logical pixels, to keep the neighbors out.
const TILE_EDGE_MARGIN_ZOOM: f64 = 1e-4;

/// The camera that fills a `logical_size` map with `tile`: centered on it,
/// straight down with north up, and with no padding.
pub(crate) fn camera_for_tile(tile: CanonicalTileId, logical_size: Size) -> Result<CameraOptions, Error> {
    // A vector source's tiles are TILE_SIZE logical pixels wide at their own
    // zoom, so a wider map would show more than one.
    let side = logical_size.width;
    if side == 0 || side != logical_size.height || side > u32::from(TILE_SIZE_I) {
        return Err(Error::invalid_argument(format!("logical_size must be square, from 1 to {TILE_SIZE_I} wide")));
    }
    // A narrower map shows the tile at a zoom offset by the ratio of the
    // widths.
    let fit_zoom = f64::from(tile.z) + (f64::from(side) / TILE_SIZE_D).log2();
    let zoom = fit_zoom + TILE_EDGE_MARGIN_ZOOM;
    if fit_zoom < MIN_ZOOM || zoom > MAX_ZOOM {
        return Err(Error::invalid_argument(format!(
            "a map of logical_size can't show a tile at zoom tile.z from zoom {MIN_ZOOM} to {MAX_ZOOM}"
        )));
    }
    // The zoom check bounds tile.z well below 32.
    let tiles = 1u64 << tile.z;
    if u64::from(tile.x) >= tiles || u64::from(tile.y) >= tiles {
        return Err(Error::invalid_argument("tile.x and tile.y must be less than 2^tile.z"));
    }
    // The tile's center, in world pixels at a scale of 2^z.
    let center =
        ScreenCoordinate::new((f64::from(tile.x) + 0.5) * TILE_SIZE_D, (f64::from(tile.y) + 0.5) * TILE_SIZE_D);
    let center = Projection::unproject(&center, tiles as f64, WrapMode::Unwrapped)?;
    Ok(CameraOptions {
        center: Some(center.into()),
        center_altitude: Some(0.0),
        padding: Some(EdgeInsets::default()),
        anchor: None,
        zoom: Some(zoom),
        bearing: Some(0.0),
        pitch: Some(0.0),
        roll: Some(0.0),
        field_of_view: None,
    })
}
