//! Camera bounds fitting and visible-bounds queries for flat and globe views.

use glam::{DVec2, DVec3, DVec4};
use mln_style::error::Error;
use mln_style::geo::{LatLng, LatLngBounds, WrapMode};
use mln_style::geometry::Point;
use mln_style::size::Size;

use crate::camera::transform::Transform;
use crate::camera::transform::anchor::{FlatCameraFrame, sees_plane};
use crate::camera::view::{ScreenRect, ViewParams, max_mercator_horizon_angle};
use crate::camera::view_converter::lat_lng_for_pixel;
use crate::camera::{CameraOptions, Elevation, MercatorZoom, VerticalPerspectiveProjection, View};
use crate::geo::{EdgeInsets, ScreenCoordinate};
use crate::log_target;

/// The most steps a fit without a center takes toward drawing the area's
/// middle at the focal point. A view without perspective needs one.
const FIT_STEPS: usize = 16;

/// How near to the focal point, in pixels, the area's middle draws when a
/// fit without a center stops stepping.
const FIT_TOLERANCE: f64 = 1e-6;

/// The share of [`Drawn::reach`] that a fit stops short of it, so that
/// rounding leaves the sample that limits the fit on the side the view draws.
const REACH_MARGIN: f64 = 1e-9;

/// How far past an edge of the frame, in pixels, a sample may draw. Rounding
/// puts a sample that lies on an edge a hair to either side of it, as it does
/// the center itself where the focal point is on the frame's edge.
const EDGE_SLACK: f64 = 1e-7;

/// The bounds of the area `transform` shows; when `unwrapped` is true, corners
/// are unwrapped toward the center so bounds can cross the antimeridian.
pub(crate) fn lat_lng_bounds_for_transform(transform: &Transform, unwrapped: bool) -> Result<LatLngBounds, Error> {
    if transform.state().view().is_globe() {
        return globe_bounds(transform);
    }
    planar_bounds(transform, unwrapped)
}

/// The camera that fits `bounds` in `transform`'s view as
/// [`camera_for_lat_lngs`] fits locations: on the flat map, its samples in
/// the world square, grown by how far its edges curve between them; on the
/// globe, its corners and the middles of its edges, between which its edges
/// bulge.
pub(crate) fn camera_for_lat_lng_bounds(
    bounds: &LatLngBounds,
    transform: &Transform,
    margin: &EdgeInsets,
    center: Option<LatLng>,
    max_zoom: f64,
) -> Result<CameraOptions, Error> {
    let view = transform.view();
    if view.is_globe() {
        let (west, east, north, south) = (bounds.west(), bounds.east(), bounds.north(), bounds.south());
        let middle = bounds.center();
        let samples = [
            LatLng::new(north, west)?,
            LatLng::new(north, east)?,
            LatLng::new(south, west)?,
            LatLng::new(south, east)?,
            LatLng::new(middle.latitude(), east)?,
            LatLng::new(middle.latitude(), west)?,
            LatLng::new(north, middle.longitude())?,
            LatLng::new(south, middle.longitude())?,
        ];
        return camera_for_lat_lngs_on_globe(&samples, middle, transform, margin, center, max_zoom);
    }
    let samples = view.world().lng_lat_box_samples(bounds);
    camera_for_world_points(&samples.points, samples.bulge, transform, margin, center, max_zoom)
}

/// The center and zoom that fit `lat_lngs`, as `transform` shows them at its
/// focus, bearing and pitch, inside its visible area less `margin`: with
/// `center`, that location draws at the focal point, and otherwise the
/// middle of where they draw does, or as near it as [`fit`] steps. The zoom
/// is the highest that keeps them inside and where the view draws the
/// ground, no higher than `max_zoom`, within the transform's limits. Fails
/// as [`fit`] does.
pub(crate) fn camera_for_lat_lngs(
    lat_lngs: &[LatLng],
    transform: &Transform,
    margin: &EdgeInsets,
    center: Option<LatLng>,
    max_zoom: f64,
) -> Result<CameraOptions, Error> {
    if lat_lngs.is_empty() {
        return Ok(CameraOptions::default());
    }
    let view = transform.view();
    if view.is_globe() {
        // The middle of the box around the points on the unit sphere looks at
        // them from between the farthest apart, however they crowd and
        // wherever the antimeridian is. Where no side of the planet holds
        // them it is the planet's middle, and the fit starts from the view's
        // center.
        let (min, max) = lat_lngs
            .iter()
            .map(VerticalPerspectiveProjection::surface_vector)
            .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(min, max), point| (min.min(point), max.max(point)));
        let start = ((min + max) * 0.5)
            .try_normalize()
            .and_then(VerticalPerspectiveProjection::surface_vector_to_lat_lng)
            .unwrap_or_else(|| view.center(WrapMode::Unwrapped));
        return camera_for_lat_lngs_on_globe(lat_lngs, start, transform, margin, center, max_zoom);
    }
    let world = view.world();
    let points: Vec<Point<f64>> = lat_lngs.iter().map(|lat_lng| world.world_from_lat_lng(lat_lng)).collect();
    camera_for_world_points(&points, 0.0, transform, margin, center, max_zoom)
}

/// The camera that fits `points` of the flat map's world square, at sea
/// level, each grown by `bulge` world units on every side, as
/// [`camera_for_lat_lngs`] fits locations.
fn camera_for_world_points(
    points: &[Point<f64>],
    bulge: f64,
    transform: &Transform,
    margin: &EdgeInsets,
    center: Option<LatLng>,
    max_zoom: f64,
) -> Result<CameraOptions, Error> {
    let view = transform.view();
    // The fit steps from the middle of the points' box, which lies among
    // them, so a camera looking at it has some of them in front at any zoom.
    // From the map's center, a zoom that the limits raise can leave them all
    // behind a tilted camera.
    let (min, max) = points.iter().fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(min, max), point| {
        (min.min(DVec2::new(point.x, point.y)), max.max(DVec2::new(point.x, point.y)))
    });
    let middle = Point::new(f64::midpoint(min.x, max.x), f64::midpoint(min.y, max.y));
    let start = view.world().lat_lng_from_world(&middle).unwrap_or_else(|_| view.center(WrapMode::Unwrapped));
    fit(transform, margin, center, max_zoom, (start, view.zoom()), |view| {
        let (place, height) = (view.center_world(), view.center_altitude());
        let center = view.world_to_homogeneous_pixel(&place, height);
        let across = |dx, dy| view.world_to_homogeneous_pixel(&Point::new(place.x + dx, place.y + dy), height) - center;
        let bulge = [across(bulge, 0.0), across(0.0, bulge)];
        let samples: Vec<DVec4> = points.iter().map(|point| view.world_to_homogeneous_pixel(point, 0.0)).collect();
        // A homogeneous pixel's w is its depth from the camera, in pixels at
        // the zoom, which scaling the map about its center moves linearly
        // too. The view draws no ground past its far plane.
        let (far, deeper) = (view.far_z(), bulge[0].w.hypot(bulge[1].w));
        let reach = samples
            .iter()
            .map(|sample| {
                let approach = sample.w - center.w + deeper;
                if approach > 0.0 { (far - center.w) / approach } else { f64::INFINITY }
            })
            .fold(f64::INFINITY, f64::min);
        Drawn { center, samples, bulge, reach }
    })
}

/// The camera that fits `lat_lngs` on the globe as [`camera_for_lat_lngs`]
/// fits them, stepping without a center from `start`.
fn camera_for_lat_lngs_on_globe(
    lat_lngs: &[LatLng],
    start: LatLng,
    transform: &Transform,
    margin: &EdgeInsets,
    center: Option<LatLng>,
    max_zoom: f64,
) -> Result<CameraOptions, Error> {
    fit(transform, margin, center, max_zoom, (start, transform.view().zoom()), |view| {
        let homogeneous_pixel = |lat_lng: &LatLng, height: f64| {
            let (_, clip) = VerticalPerspectiveProjection::lat_lng_to_screen_coordinate(view, lat_lng, height);
            let Size { width, height } = view.size();
            DVec4::new(
                f64::midpoint(clip.w, clip.x) * f64::from(width),
                f64::midpoint(clip.w, -clip.y) * f64::from(height),
                clip.z,
                clip.w,
            )
        };
        // In unit-sphere space, scaling the map about its center by `s` keeps
        // the camera's offset from the center and scales a sample's. The
        // sample faces the camera while the camera is above its horizon:
        // while `(camera - center - s * (sample - center)) . sample` is
        // positive.
        let camera = view.globe_camera_position();
        let center = VerticalPerspectiveProjection::surface_vector(&view.center(WrapMode::Unwrapped))
            * (1.0 + view.center_altitude() / VerticalPerspectiveProjection::GLOBE_RADIUS_METERS);
        let reach = lat_lngs
            .iter()
            .map(|sample| {
                let up = VerticalPerspectiveProjection::surface_vector(sample);
                let (room, approach) = ((camera - center).dot(up), (up - center).dot(up));
                if approach > 0.0 { room / approach } else { f64::INFINITY }
            })
            .fold(f64::INFINITY, f64::min);
        Drawn {
            center: homogeneous_pixel(&view.center(WrapMode::Unwrapped), view.center_altitude()),
            samples: lat_lngs.iter().map(|sample| homogeneous_pixel(sample, 0.0)).collect(),
            bulge: [DVec4::ZERO; 2],
            reach,
        }
    })
}

/// Where an area that a camera fits draws in a view, in homogeneous pixels.
struct Drawn {
    /// The center's.
    center: DVec4,
    /// The samples of the area.
    samples: Vec<DVec4>,
    /// How far the area may stray from each sample in any direction in the
    /// world, as what two perpendicular displacements of that length add to a
    /// homogeneous pixel.
    bulge: [DVec4; 2],
    /// The most the map may scale about its center before a sample passes
    /// where the view stops drawing the ground, 0 or less where one is never
    /// drawn: on the globe the planet's horizon, and on the flat map the
    /// view's far plane, as far as it is at the view's zoom. At 1 or more,
    /// the view draws every sample.
    reach: f64,
}

impl Drawn {
    /// The middle of the pixels where the samples draw, or `None` unless the
    /// view draws every one of them: in front of the camera and within
    /// [`reach`](Self::reach).
    fn middle(&self) -> Option<ScreenCoordinate> {
        let drawn = self.reach >= 1.0 && self.samples.iter().all(|sample| sample.w > 0.0);
        if !drawn {
            return None;
        }
        let (mut min, mut max) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
        for sample in &self.samples {
            let pixel = sample.truncate().truncate() / sample.w;
            min = min.min(pixel);
            max = max.max(pixel);
        }
        let middle = (min + max) * 0.5;
        middle.is_finite().then(|| ScreenCoordinate::new(middle.x, middle.y))
    }
}

/// The camera at `transform`'s focus, bearing and pitch that fits the
/// samples `draw` gives for a view inside its visible area less `margin`,
/// at the highest zoom that keeps every sample inside and within
/// [`Drawn::reach`], no higher than `max_zoom`, within the transform's
/// limits.
///
/// With `center`, that location draws at the focal point, and the area needs
/// room only on the sides of it where it lies: a sample on a side of the
/// focal point with none gets the lowest zoom. Without, the middle of where
/// the samples draw goes at the focal point: the fit steps the center there
/// from `start`'s, taking a step only from a view that draws every sample
/// and keeping it only if it brings the middle nearer the focal point, and
/// returns the nearest camera it found, which needn't draw the middle
/// exactly there.
///
/// Fails with a center where the frame is empty or the focal point is
/// outside it, and without where the frame leaves no room around the focal
/// point.
fn fit(
    transform: &Transform,
    margin: &EdgeInsets,
    center: Option<LatLng>,
    max_zoom: f64,
    start: (LatLng, f64),
    draw: impl Fn(&View) -> Drawn,
) -> Result<CameraOptions, Error> {
    let state = transform.state();
    let base = state.view();
    let (frame, focal) = (base.visible_area().inset(margin), base.focal_point());
    let frame = match center {
        Some(_) => frame.contains(focal).then_some(frame).ok_or_else(|| {
            Error::invalid_argument("camera fit margin must leave the focal point inside the visible area")
        })?,
        // The area's middle goes at the focal point, so the frame's edge
        // nearer it limits each axis.
        None => frame.centered_on(focal).ok_or_else(|| {
            Error::invalid_argument("camera fit margin must leave room around the focal point in the visible area")
        })?,
    };
    let view_at = |center: LatLng, zoom: f64| {
        View::new(ViewParams { pose: state.pose_at(center, MercatorZoom::from_public(zoom)), ..base.params().clone() })
    };
    let fitted_zoom = |center: LatLng, from: f64| {
        // A fit on the globe uses the public zoom floor even where the globe
        // could pan to a higher latitude at a lower Mercator zoom.
        let latitude = if base.is_globe() { 0.0 } else { center.latitude() };
        let limits = state.domain().zoom(latitude, false);
        let scaled = |from: f64, scale: f64| limits.clamp_resting(f64::min(from + scale.log2(), max_zoom));
        // The zoom that fits the frame. Where the view there draws every
        // sample, it is the fit's.
        let Some(scale) = scale_into(&draw(&view_at(center, from)), &frame) else {
            tracing::error!(
                target: log_target::GENERAL,
                "Unable to calculate a zoom level that fits the area; keeping the zoom"
            );
            return from;
        };
        let zoom = scaled(from, scale);
        if draw(&view_at(center, zoom)).reach >= 1.0 {
            return zoom;
        }
        // Where it doesn't, the fit keeps the samples within reach of the
        // view at the lowest zoom, which holds at every zoom: the planet's
        // horizon is as near at each, and the far plane is nearest at the
        // lowest.
        let lowest = scaled(f64::NEG_INFINITY, 1.0);
        let drawn = draw(&view_at(center, lowest));
        let scale = scale_into(&drawn, &frame).unwrap_or(0.0).min(drawn.reach * (1.0 - REACH_MARGIN));
        scaled(lowest, scale.max(0.0))
    };
    let camera =
        |center: LatLng, zoom: f64| CameraOptions { center: Some(center), zoom: Some(zoom), ..Default::default() };

    let Some(center) = center else {
        // Moving the center under the middle draws the middle at the focal
        // point at once without perspective; with it, the nearer part of the
        // area grows, so the fit steps until the middle stays put.
        let (mut position, mut zoom) = (start.0, fitted_zoom(start.0, start.1));
        let mut best = (camera(position, zoom), f64::INFINITY);
        for _ in 0..FIT_STEPS {
            let view = view_at(position, zoom);
            let Some(middle) = draw(&view).middle() else { break };
            let off = (middle.x - focal.x).hypot(middle.y - focal.y);
            if off >= best.1 {
                break;
            }
            best = (camera(position, zoom), off);
            let height = view.center_altitude();
            if off <= FIT_TOLERANCE || !sees_plane(&view, &middle, height) {
                break;
            }
            let Ok(next) = view.screen_coordinate_to_lat_lng_at(&middle, height, WrapMode::Unwrapped) else { break };
            (position, zoom) = (next, fitted_zoom(next, zoom));
        }
        return Ok(best.0);
    };
    Ok(camera(center, fitted_zoom(center, start.1)))
}

/// How much to scale a view's map about its center for the area `drawn`
/// there to draw inside `frame`: infinity where nothing limits it, 0 where a
/// sample is never inside, and `None` where the center doesn't draw in front
/// of the camera. Scaling the map about its center moves a place's
/// homogeneous pixel along the line from the center's through its own, so
/// each edge of the frame limits the scale linearly.
fn scale_into(drawn: &Drawn, frame: &ScreenRect) -> Option<f64> {
    let Drawn { center, samples, bulge, .. } = drawn;
    if !(center.is_finite() && center.w > 0.0) {
        return None;
    }
    let mut scale = f64::INFINITY;
    // Each edge: the axis it crosses, where, and the side of it that is
    // inside, where `inside * (pixel - edge)` is positive.
    for (axis, edge, inside) in
        [(0, frame.left, 1.0), (0, frame.right, -1.0), (1, frame.top, 1.0), (1, frame.bottom, -1.0)]
    {
        let edge = edge - inside * EDGE_SLACK;
        let room = inside * (center[axis] - edge * center.w);
        // The farthest toward the edge that the area strays from a sample.
        let stray = (bulge[0][axis] - edge * bulge[0].w).hypot(bulge[1][axis] - edge * bulge[1].w);
        for sample in samples {
            // At scale `s` a place draws at `(center + s * along).xy / w`,
            // inside while `room - s * approach` is positive.
            let along = *sample - *center;
            let approach = stray - inside * (along[axis] - edge * along.w);
            if approach > 0.0 {
                scale = scale.min(room / approach);
            }
        }
    }
    Some(scale.max(0.0))
}

/// The bounds of the locations at the corners of `transform`'s view and the
/// middles of its edges, in a registered projection, where north needn't be
/// up, the view's north-west corner needn't be the area's, and a parallel
/// can curve past an edge's ends. A pole inside the view where the
/// projection's meridians meet widens them to the pole and every longitude.
/// In a world that wraps, longitudes stay continuous around the wrapped center
/// when `unwrapped` is true; otherwise they stay in `[-180, 180]`, widening to
/// `[-180, 180]` when the view crosses the antimeridian so visible locations
/// near the seam stay inside the bounds. Fails as
/// `Map::lat_lng_bounds_for_camera` does.
fn planar_bounds(transform: &Transform, unwrapped: bool) -> Result<LatLngBounds, Error> {
    let view = transform.state().view();
    let (width, height) = (f64::from(view.size().width), f64::from(view.size().height));
    let wraps = view.world().wraps();
    let shift = if wraps {
        let center = transform
            .screen_coordinate_to_lat_lng(&ScreenCoordinate::new(width / 2.0, height / 2.0), WrapMode::Unwrapped)?;
        (center.longitude() + 180.0).div_euclid(360.0) * 360.0
    } else {
        0.0
    };
    let at = |x: f64, y: f64| -> Result<LatLng, Error> {
        let lat_lng = transform.screen_coordinate_to_lat_lng(&ScreenCoordinate::new(x, y), WrapMode::Unwrapped)?;
        LatLng::with_mode(lat_lng.latitude(), lat_lng.longitude() - shift, WrapMode::Unwrapped)
    };
    let mut bounds = LatLngBounds::hull(at(0.0, 0.0)?, at(width, height)?);
    for (x, y) in [
        (width, 0.0),
        (0.0, height),
        (width / 2.0, 0.0),
        (width, height / 2.0),
        (width / 2.0, height),
        (0.0, height / 2.0),
    ] {
        bounds.extend(&at(x, y)?);
    }

    let world = view.world();
    for latitude in [90.0, -90.0] {
        // Where the meridians meet, the pole is one place whatever the
        // longitude; where they don't, as on a cylindrical projection, it is
        // an edge that the samples already follow. A pole that the
        // projection has no place for is NaN, and is neither.
        let pole = world.world_from_lat_lng(&LatLng::new(latitude, 0.0)?);
        let on_another_meridian = world.world_from_lat_lng(&LatLng::new(latitude, 90.0)?);
        let meridians_meet = (pole.x - on_another_meridian.x).hypot(pole.y - on_another_meridian.y) < 1e-9;
        if meridians_meet && world.has_lat_lng(&pole) && view.world_point_on_screen(&pole) {
            bounds.extend(&LatLng::new(latitude, -180.0)?);
            bounds.extend(&LatLng::new(latitude, 180.0)?);
        }
    }
    if wraps && !unwrapped && (bounds.west() < -180.0 || bounds.east() > 180.0) {
        bounds = LatLngBounds::hull(LatLng::new(bounds.south(), -180.0)?, LatLng::new(bounds.north(), 180.0)?);
    }
    Ok(bounds)
}

/// The bounds the globe shows: the farthest of eight edge points on each side
/// of the center, where points off the planet fall on its horizon, widened to
/// every longitude when a pole is on screen. Fails as
/// `Map::lat_lng_bounds_for_camera` does.
fn globe_bounds(transform: &Transform) -> Result<LatLngBounds, Error> {
    let width = f64::from(transform.state().view().size().width);
    let height = f64::from(transform.state().view().size().height);
    let center = transform.view().center(WrapMode::Wrapped);
    let mut west = 0.0;
    let mut east = 0.0;
    let mut south = 0.0;
    let mut north = 0.0;
    for point in [
        ScreenCoordinate::new(0.0, 0.0),
        ScreenCoordinate::new(width / 2.0, 0.0),
        ScreenCoordinate::new(width, 0.0),
        ScreenCoordinate::new(width, height / 2.0),
        ScreenCoordinate::new(width, height),
        ScreenCoordinate::new(width / 2.0, height),
        ScreenCoordinate::new(0.0, height),
        ScreenCoordinate::new(0.0, height / 2.0),
    ] {
        let lat_lng = transform.screen_coordinate_to_lat_lng(&point, WrapMode::Wrapped)?;
        let longitude =
            VerticalPerspectiveProjection::difference_of_angles_degrees(center.longitude(), lat_lng.longitude());
        let latitude =
            VerticalPerspectiveProjection::difference_of_angles_degrees(center.latitude(), lat_lng.latitude());
        west = f64::min(west, longitude);
        east = f64::max(east, longitude);
        south = f64::min(south, latitude);
        north = f64::max(north, latitude);
    }
    west += center.longitude();
    east += center.longitude();
    south += center.latitude();
    north += center.latitude();

    let on_screen = |pole: &LatLng| {
        // In front of the camera and inside its depth range.
        let (_, clip) =
            VerticalPerspectiveProjection::lat_lng_to_screen_coordinate(transform.state().view(), pole, 0.0);
        if clip[3] <= 0.0 || (clip[2] / clip[3]).abs() >= 1.0 {
            return false;
        }
        let point = transform.lat_lng_to_screen_coordinate(pole);
        !transform.state().view().is_location_occluded(pole)
            && point.x > 0.0
            && point.x < width
            && point.y > 0.0
            && point.y < height
    };
    if on_screen(&LatLng::new(90.0, 0.0)?) {
        north = 90.0;
        west = -180.0;
        east = 180.0;
    }
    if on_screen(&LatLng::new(-90.0, 0.0)?) {
        south = -90.0;
        west = -180.0;
        east = 180.0;
    }
    Ok(LatLngBounds::hull(LatLng::new(south, west)?, LatLng::new(north, east)?))
}

/// Maximum forward ground reach (in multiples of `camera_to_center_distance`)
/// included when clipping a tilted box-zoom rectangle against the horizon.
/// Unclipped everywhere at 0°–60° pitch; prevents extreme 75°–85° horizon boxes
/// from stretching tens of thousands of ground pixels.
const BOX_MAX_GROUND_REACH: f64 = 4.0;

/// Computes the target `(center, zoom)` that fits the screen-space box from
/// `a` to `b` (logical pixels, y down) into the visible area of `view`, its
/// middle at the focal point, at its current bearing, pitch, and roll, over
/// `ground` when terrain is drawn.
///
/// Returns `None` for degenerate boxes (< 1 px), boxes that cover no visible
/// ground (such as a box drawn entirely in the sky above the horizon or off
/// the globe), and a focal point with no room around it in the visible area.
#[must_use]
pub(crate) fn camera_for_box(
    view: &View,
    ground: Option<&dyn Elevation>,
    a: ScreenCoordinate,
    b: ScreenCoordinate,
) -> Option<(LatLng, f64)> {
    let size = view.size();
    if size.is_empty() || !a.x.is_finite() || !a.y.is_finite() || !b.x.is_finite() || !b.y.is_finite() {
        return None;
    }
    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
    let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
    if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
        return None;
    }

    // The box's middle goes at the focal point, so the visible area's edge
    // nearer it limits each axis.
    let room = view.visible_area().centered_on(view.focal_point())?;
    let half = (0.5 * room.width(), 0.5 * room.height());

    if view.is_globe() {
        return camera_for_box_globe(view, ground, [x0, x1, y0, y1], half);
    }

    let frame = FlatCameraFrame::from_view(view);
    let FlatCameraFrame { sin_p, cos_p, sin_psi, cos_psi, d, .. } = frame;
    if view.params().camera_projection.is_oblique() || sin_p.abs() < 1e-9 {
        let mid = ScreenCoordinate::new(f64::midpoint(x0, x1), f64::midpoint(y0, y1));
        if !view.has_lat_lng_at(&mid, view.center_altitude()) {
            return None;
        }
        let center = lat_lng_for_pixel(view, ground, &mid, WrapMode::Unwrapped).ok()?;
        let zoom_delta = (2.0 * half.0 / (x1 - x0)).min(2.0 * half.1 / (y1 - y0)).log2();
        return zoom_delta.is_finite().then_some((center, view.zoom() + zoom_delta));
    }

    // Clip the box polygon in unrolled screen space against the visible ground
    // below the horizon (and within `BOX_MAX_GROUND_REACH * d`).
    let v_far = d * (max_mercator_horizon_angle() - view.pitch().abs()).tan() * 0.95;
    let v_reach = d * (BOX_MAX_GROUND_REACH * cos_p) / (BOX_MAX_GROUND_REACH * sin_p + 1.0);
    let v_limit = v_far.min(v_reach);

    let screen_corners = [
        ScreenCoordinate::new(x0, y0),
        ScreenCoordinate::new(x1, y0),
        ScreenCoordinate::new(x1, y1),
        ScreenCoordinate::new(x0, y1),
    ];
    let unrolled_corners = screen_corners.map(|p| frame.to_unrolled(&p));
    let clipped = clip_polygon_v_le(&unrolled_corners, v_limit);

    let mut ground_points = Vec::with_capacity(5);
    if clipped.len() >= 3 {
        let (mut u_min, mut u_max) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut v_min, mut v_max) = (f64::INFINITY, f64::NEG_INFINITY);
        for &(u, v) in &clipped {
            u_min = u_min.min(u);
            u_max = u_max.max(u);
            v_min = v_min.min(v);
            v_max = v_max.max(v);
        }
        if u_max - u_min < 1.0 && v_max - v_min < 1.0 {
            return None;
        }
        let center_alt = view.center_altitude();
        for &(u, v) in &clipped {
            let pt = frame.to_screen(u, v);
            if let Some(hit) = ground.and_then(|g| view.ground_at_pixel(&pt, g)) {
                ground_points.push(hit.location(view.world(), WrapMode::Unwrapped));
            } else if view.has_lat_lng_at(&pt, center_alt)
                && let Ok(ll) = view.screen_coordinate_to_lat_lng_at(&pt, center_alt, WrapMode::Unwrapped)
            {
                ground_points.push(ll);
            }
        }
    } else if let Some(ground) = ground {
        // A box above the sea-level horizon may still cover a tall mountain peak.
        let samples = [
            screen_corners[0],
            screen_corners[1],
            screen_corners[2],
            screen_corners[3],
            ScreenCoordinate::new(f64::midpoint(x0, x1), f64::midpoint(y0, y1)),
        ];
        for pt in samples {
            if let Some(hit) = view.ground_at_pixel(&pt, ground) {
                ground_points.push(hit.location(view.world(), WrapMode::Unwrapped));
            }
        }
    }

    if ground_points.len() < 2 {
        return None;
    }

    // Project ground vertices into the camera's unrolled ground-pixel basis
    // (`gx` right along horizon, `gy` forward along the camera sight line).
    let scale = view.scale();
    let world = view.world();
    let center_world = world.project(&view.center(WrapMode::Unwrapped), scale);
    let (sin_b, cos_b) = view.upright_bearing_rad().sin_cos();
    let (mut gx_min, mut gx_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut gy_min, mut gy_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut ground_xy = Vec::with_capacity(ground_points.len());
    for ll in &ground_points {
        let p = world.project(ll, scale);
        let (wx, wy) = (p.x - center_world.x, p.y - center_world.y);
        let gx = wx * cos_b + wy * sin_b;
        let gy = wx * sin_b - wy * cos_b;
        ground_xy.push((gx, gy));
        gx_min = gx_min.min(gx);
        gx_max = gx_max.max(gx);
        gy_min = gy_min.min(gy);
        gy_max = gy_max.max(gy);
    }

    let gx_mid = f64::midpoint(gx_min, gx_max);
    let gy_mid = f64::midpoint(gy_min, gy_max);
    if !(gx_max > gx_min || gy_max > gy_min) {
        return None;
    }

    let wx_mid = gx_mid * cos_b + gy_mid * sin_b;
    let wy_mid = gx_mid * sin_b - gy_mid * cos_b;
    let target_center = world
        .unproject(&Point::new(center_world.x + wx_mid, center_world.y + wy_mid), scale, WrapMode::Unwrapped)
        .ok()?;

    let relative: Vec<(f64, f64, f64)> =
        ground_xy.into_iter().map(|(gx, gy)| (gx - gx_mid, gy - gy_mid, 0.0)).collect();
    let fit_scale = perspective_box_scale(&relative, half, d, (sin_p, cos_p), (sin_psi, cos_psi))?;
    Some((target_center, view.zoom() + fit_scale.log2()))
}

/// Clips a convex polygon in `(u, v)` coordinates against `v <= v_max`.
fn clip_polygon_v_le(polygon: &[(f64, f64)], v_max: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(polygon.len() + 1);
    let len = polygon.len();
    for i in 0..len {
        let a = polygon[i];
        let b = polygon[(i + 1) % len];
        let a_in = a.1 <= v_max;
        let b_in = b.1 <= v_max;
        if a_in {
            out.push(a);
        }
        if a_in != b_in {
            let t = (v_max - a.1) / (b.1 - a.1);
            out.push((a.0 + (b.0 - a.0) * t, v_max));
        }
    }
    out
}

/// Scale factor `s = 2^delta_zoom` that fits every 3D point `(gx, gy, gz)`
/// (relative to the target center in the unrolled camera ground basis, with
/// `gz = 0` on a flat plane and `gz <= 0` for spherical depth on a globe)
/// inside `|sx| <= half_w, |sy| <= half_h` of the focal point at focal
/// length `d`, pitch `(sin_p, cos_p)`, and roll `(sin_psi, cos_psi)`.
fn perspective_box_scale(
    points: &[(f64, f64, f64)],
    (half_w, half_h): (f64, f64),
    d: f64,
    (sin_p, cos_p): (f64, f64),
    (sin_psi, cos_psi): (f64, f64),
) -> Option<f64> {
    let mut s = f64::INFINITY;
    for &(gx, gy, gz) in points {
        // Screen offset `(sx, sy)` from the focal point is
        // `(ax * s / (d + b * s), ay * s / (d + b * s))`, so each viewport
        // edge constraint is linear in `s`.
        let y_pitched = gy * cos_p + gz * sin_p;
        let ax = d * (gx * cos_psi - y_pitched * sin_psi);
        let ay = d * (gx * sin_psi + y_pitched * cos_psi);
        let b = gy * sin_p - gz * cos_p;
        let denom_x = ax.abs() - half_w * b;
        if denom_x > 0.0 {
            s = s.min(d * half_w / denom_x);
        }
        let denom_y = ay.abs() - half_h * b;
        if denom_y > 0.0 {
            s = s.min(d * half_h / denom_y);
        }
    }
    (s.is_finite() && s > 0.0).then_some(s)
}

/// Globe path of [`camera_for_box`]: samples the box against the planet surface
/// (including the planet disk when contained inside the box, plus limb
/// intersections for edges straddling the horizon) and fits the resulting
/// surface patch into `half` of the focal point on each axis.
fn camera_for_box_globe(
    view: &View,
    ground: Option<&dyn Elevation>,
    [x0, x1, y0, y1]: [f64; 4],
    half: (f64, f64),
) -> Option<(LatLng, f64)> {
    let height = view.center_altitude();
    let sample_globe = |pt: ScreenCoordinate| -> Option<DVec3> {
        if let Some(hit) = ground.and_then(|g| view.ground_at_pixel(&pt, g)) {
            let ll = hit.location(view.world(), WrapMode::Unwrapped);
            return Some(VerticalPerspectiveProjection::surface_vector(&ll));
        }
        if !VerticalPerspectiveProjection::screen_coordinate_hits_globe(view, &pt, height) {
            return None;
        }
        let ll = VerticalPerspectiveProjection::screen_coordinate_to_lat_lng(view, &pt, height, WrapMode::Unwrapped)?;
        Some(VerticalPerspectiveProjection::surface_vector(&ll))
    };

    let bisect_limb = |mut in_pt: ScreenCoordinate, mut out_pt: ScreenCoordinate, mut last_hit: DVec3| -> DVec3 {
        for _ in 0..10 {
            let mid = ScreenCoordinate::new(f64::midpoint(in_pt.x, out_pt.x), f64::midpoint(in_pt.y, out_pt.y));
            if let Some(v) = sample_globe(mid) {
                in_pt = mid;
                last_hit = v;
            } else {
                out_pt = mid;
            }
        }
        last_hit
    };

    let corners = [
        ScreenCoordinate::new(x0, y0),
        ScreenCoordinate::new(x1, y0),
        ScreenCoordinate::new(x1, y1),
        ScreenCoordinate::new(x0, y1),
    ];
    let mids = [
        ScreenCoordinate::new(f64::midpoint(x0, x1), y0),
        ScreenCoordinate::new(x1, f64::midpoint(y0, y1)),
        ScreenCoordinate::new(f64::midpoint(x0, x1), y1),
        ScreenCoordinate::new(x0, f64::midpoint(y0, y1)),
        ScreenCoordinate::new(f64::midpoint(x0, x1), f64::midpoint(y0, y1)),
    ];

    let corner_hits = corners.map(sample_globe);
    let mut vectors: Vec<DVec3> = corner_hits.into_iter().flatten().collect();
    for mid in mids {
        if let Some(v) = sample_globe(mid) {
            vectors.push(v);
        }
    }
    // For edges straddling the globe limb, bisect to find the limb crossing.
    for i in 0..4 {
        let j = (i + 1) % 4;
        if let (Some(hit), None) = (corner_hits[i], corner_hits[j]) {
            vectors.push(bisect_limb(corners[i], corners[j], hit));
        } else if let (None, Some(hit)) = (corner_hits[i], corner_hits[j]) {
            vectors.push(bisect_limb(corners[j], corners[i], hit));
        }
    }
    // When any corner misses the globe (straddling or enclosing the planet
    // disk at low zoom), probe the point in the box closest to the sub-camera
    // disk center and cast to the four box edges.
    if corner_hits.iter().any(Option::is_none) {
        let sub_cam = view.globe_camera_position();
        if sub_cam.length_squared() > 1e-12
            && let Some(sub_ll) = VerticalPerspectiveProjection::surface_vector_to_lat_lng(sub_cam.normalize())
        {
            let (sub_screen, _) = VerticalPerspectiveProjection::lat_lng_to_screen_coordinate(view, &sub_ll, height);
            let closest = ScreenCoordinate::new(sub_screen.x.clamp(x0, x1), sub_screen.y.clamp(y0, y1));
            if let Some(hit) = sample_globe(closest) {
                vectors.push(hit);
                for edge_pt in [
                    ScreenCoordinate::new(x0, closest.y),
                    ScreenCoordinate::new(x1, closest.y),
                    ScreenCoordinate::new(closest.x, y0),
                    ScreenCoordinate::new(closest.x, y1),
                ] {
                    if let Some(v) = sample_globe(edge_pt) {
                        vectors.push(v);
                    } else {
                        let limb = bisect_limb(closest, edge_pt, hit);
                        vectors.push(limb);
                        // Keep the midpoint so the sphere's bulge between
                        // center and limb constrains the target zoom.
                        let mid = hit + limb;
                        if mid.length_squared() > 1e-12 {
                            vectors.push(mid.normalize());
                        }
                    }
                }
            }
        }
    }

    if vectors.len() < 2 {
        return None;
    }

    let size = view.size();
    let d = 0.5 * f64::from(size.height) / (view.perspective_fov() / 2.0).tan();
    let view_center = view.center(WrapMode::Unwrapped);
    let view_center_vec = VerticalPerspectiveProjection::surface_vector(&view_center);
    let radius_px = view.globe_radius();
    let max_arc = (BOX_MAX_GROUND_REACH * d / radius_px).min(std::f64::consts::FRAC_PI_2);

    // Pull horizon-grazing points at high zoom inside `BOX_MAX_GROUND_REACH * d`.
    for v in &mut vectors {
        let angle = view_center_vec.cross(*v).length().atan2(view_center_vec.dot(*v));
        if angle > max_arc && angle > 1e-9 {
            let t = max_arc / angle;
            let sin_a = angle.sin();
            *v = (view_center_vec * (((1.0 - t) * angle).sin() / sin_a) + *v * ((t * angle).sin() / sin_a)).normalize();
        }
    }

    let sum = vectors.iter().copied().fold(DVec3::ZERO, |acc, v| acc + v);
    if sum.length_squared() < 1e-12 {
        return None;
    }
    let mean_ll = VerticalPerspectiveProjection::surface_vector_to_lat_lng(sum.normalize())?;
    let (sin_b, cos_b) = view.bearing_rad().sin_cos();

    // Center on the geodesic bounding-box midpoint in `mean`'s camera-aligned
    // frame (using `atan2` on the tangent projection so large whole-planet
    // spans don't fold past 90° and zoom 24+ spans stay numerically exact).
    let (mean_right, mean_forward, mean_up) = globe_camera_basis(&mean_ll, (-sin_b, cos_b));
    let (mut mx_min, mut mx_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut my_min, mut my_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for &v in &vectors {
        let delta = v - mean_up;
        let (dx, dy) = (delta.dot(mean_right), delta.dot(mean_forward));
        let r_sin = dx.hypot(dy);
        let scale = if r_sin > 0.0 { r_sin.atan2(mean_up.dot(v)) / r_sin } else { 1.0 };
        let (x, y) = (dx * scale, dy * scale);
        mx_min = mx_min.min(x);
        mx_max = mx_max.max(x);
        my_min = my_min.min(y);
        my_max = my_max.max(y);
    }
    if !(mx_max > mx_min || my_max > my_min) {
        return None;
    }

    let (mx, my) = (f64::midpoint(mx_min, mx_max), f64::midpoint(my_min, my_max));
    let m = mx.hypot(my);
    let target_vec = if m > 0.0 {
        let dir = mean_right * (mx / m) + mean_forward * (my / m);
        (mean_up * m.cos() + dir * m.sin()).normalize()
    } else {
        mean_up
    };
    let target_center = VerticalPerspectiveProjection::surface_vector_to_lat_lng(target_vec)?;

    // Express the 3D sphere vectors in the target center's local frame (matching
    // `VerticalPerspectiveProjection::globe_view_projection_matrix`). For unit
    // vectors, `v · up - 1 = -0.5 * |v - up|²`, exact at all zoom levels.
    let (target_right, target_forward, target_up) = globe_camera_basis(&target_center, (-sin_b, cos_b));
    let radius_scale = radius_px * (1.0 + height / VerticalPerspectiveProjection::GLOBE_RADIUS_METERS);
    let relative: Vec<(f64, f64, f64)> = vectors
        .iter()
        .map(|&v| {
            let delta = v - target_up;
            (
                delta.dot(target_right) * radius_scale,
                delta.dot(target_forward) * radius_scale,
                -0.5 * delta.length_squared() * radius_scale,
            )
        })
        .collect();

    let (sin_p, cos_p) = view.pitch().sin_cos();
    let (sin_psi, cos_psi) = (view.roll() - view.north_orientation_angle()).sin_cos();
    let fit_scale = perspective_box_scale(&relative, half, d, (sin_p, cos_p), (sin_psi, cos_psi))?;
    let zoom = view
        .params()
        .projection
        .zoom_for_apparent(view.apparent_zoom() + fit_scale.log2(), target_center.latitude())
        .as_f64();
    Some((view.lat_lng_near_center(&target_center), zoom))
}

/// Camera-aligned `(right, forward, up)` orthonormal basis on the unit sphere
/// at `center`, matching `VerticalPerspectiveProjection::globe_view_projection_matrix`.
fn globe_camera_basis(center: &LatLng, (sin_a, cos_a): (f64, f64)) -> (DVec3, DVec3, DVec3) {
    let lat = mln_style::math::deg2rad(center.latitude());
    let lng = mln_style::math::deg2rad(center.longitude());
    let east = DVec3::new(lng.cos(), 0.0, -lng.sin());
    let north = DVec3::new(-lng.sin() * lat.sin(), lat.cos(), -lng.cos() * lat.sin());
    let up = VerticalPerspectiveProjection::surface_vector(center);
    (east * cos_a + north * sin_a, north * cos_a - east * sin_a, up)
}
