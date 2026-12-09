//! `camera.h`: the camera's commands, queries and fits, and the viewport,
//! tile, limit and projection-mode settings of `mln_map_options`.

use core::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ::mln_engine::camera::{
    AnimationOptions, AxonometricMode, BoundOptions, Camera, CameraDelta, CameraOptions, CameraUpdate,
    CameraUpdateMode, ConstrainMode, FreeCameraOptions, GesturePhase, NorthOrientation, ProjectionMode, TransitionEnd,
    TransitionOutcome,
};
use ::mln_engine::tile_store::TileLodMode;
use mln_engine::geo::{EdgeInsets, ScreenCoordinate};
use mln_runtime::{Applied, CameraFitArea, CameraFitOptions, CameraFitUpdate, TileOptions, ViewportOptions};
use mln_style::geo::LatLngBounds;
use mln_style::geometry::for_each_point;
use mln_style::unitbezier::UnitBezier;
use parking_lot::Mutex;

use crate::abi::{self, Fields};
use crate::callback::Registration;
use crate::completion::Plain;
use crate::error::Error;
use crate::generated::abi::{
    KNOWN_ANIMATION_OPTION_FIELDS, KNOWN_CAMERA_DELTA_FIELDS, KNOWN_CAMERA_FIT_OPTION_FIELDS,
    KNOWN_CAMERA_OPTION_FIELDS, KNOWN_FREE_CAMERA_OPTION_FIELDS,
};
use crate::generated::types::{
    MLN_ANIMATION_OPTION_DURATION, MLN_ANIMATION_OPTION_EASING, MLN_ANIMATION_OPTION_MAX_DURATION,
    MLN_ANIMATION_OPTION_MIN_ZOOM, MLN_ANIMATION_OPTION_TRANSITION_ID, MLN_ANIMATION_OPTION_VELOCITY,
    MLN_CAMERA_DELTA_ANCHOR, MLN_CAMERA_DELTA_BEARING, MLN_CAMERA_DELTA_OFFSET, MLN_CAMERA_DELTA_PITCH,
    MLN_CAMERA_DELTA_SCALE, MLN_CAMERA_FIT_AREA_KIND_BOUNDS, MLN_CAMERA_FIT_AREA_KIND_COORDINATES,
    MLN_CAMERA_FIT_AREA_KIND_GEOMETRY_JSON, MLN_CAMERA_FIT_OPTION_BEARING, MLN_CAMERA_FIT_OPTION_MARGIN,
    MLN_CAMERA_FIT_OPTION_MAX_ZOOM, MLN_CAMERA_FIT_OPTION_PADDING, MLN_CAMERA_FIT_OPTION_PITCH,
    MLN_CAMERA_OPTION_ANCHOR, MLN_CAMERA_OPTION_BEARING, MLN_CAMERA_OPTION_CENTER, MLN_CAMERA_OPTION_CENTER_ALTITUDE,
    MLN_CAMERA_OPTION_FOV, MLN_CAMERA_OPTION_PADDING, MLN_CAMERA_OPTION_PITCH, MLN_CAMERA_OPTION_ROLL,
    MLN_CAMERA_OPTION_ZOOM, MLN_CAMERA_TRANSITION_OUTCOME_CANCELLED, MLN_CAMERA_TRANSITION_OUTCOME_CLOSED,
    MLN_CAMERA_TRANSITION_OUTCOME_COMPLETED, MLN_CAMERA_TRANSITION_OUTCOME_REPLACED, MLN_CAMERA_UPDATE_MODE_EASE,
    MLN_CAMERA_UPDATE_MODE_FLY, MLN_CAMERA_UPDATE_MODE_JUMP, MLN_CONSTRAIN_MODE_HEIGHT_ONLY, MLN_CONSTRAIN_MODE_NONE,
    MLN_CONSTRAIN_MODE_SCREEN, MLN_CONSTRAIN_MODE_WIDTH_AND_HEIGHT, MLN_FREE_CAMERA_OPTION_ORIENTATION,
    MLN_FREE_CAMERA_OPTION_POSITION, MLN_MAP_OPTION_AXONOMETRIC, MLN_MAP_OPTION_BOUNDS,
    MLN_MAP_OPTION_CENTER_CLAMPED_TO_GROUND, MLN_MAP_OPTION_CONSTRAIN_MODE, MLN_MAP_OPTION_FRUSTUM_OFFSET,
    MLN_MAP_OPTION_GLOBE_FREE_BEARING, MLN_MAP_OPTION_LOD_MIN_RADIUS, MLN_MAP_OPTION_LOD_MODE,
    MLN_MAP_OPTION_LOD_PITCH_THRESHOLD, MLN_MAP_OPTION_LOD_SCALE, MLN_MAP_OPTION_LOD_ZOOM_SHIFT,
    MLN_MAP_OPTION_MAX_PITCH, MLN_MAP_OPTION_MAX_ZOOM, MLN_MAP_OPTION_MIN_PITCH, MLN_MAP_OPTION_MIN_ZOOM,
    MLN_MAP_OPTION_NORTH_ORIENTATION, MLN_MAP_OPTION_PREFETCH_ZOOM_DELTA, MLN_MAP_OPTION_UNBOUNDED,
    MLN_MAP_OPTION_X_SKEW, MLN_MAP_OPTION_Y_SKEW, MLN_NORTH_ORIENTATION_DOWN, MLN_NORTH_ORIENTATION_LEFT,
    MLN_NORTH_ORIENTATION_RIGHT, MLN_NORTH_ORIENTATION_UP, MLN_TILE_LOD_MODE_DEFAULT, MLN_TILE_LOD_MODE_DISTANCE,
    mln_animation_options, mln_camera, mln_camera_delta, mln_camera_fit_area, mln_camera_fit_options,
    mln_camera_fit_update, mln_camera_options, mln_camera_query_result, mln_camera_transition_end,
    mln_camera_transition_handler, mln_camera_update, mln_completion, mln_diagnostic, mln_edge_insets,
    mln_free_camera_options, mln_lat_lng, mln_map, mln_map_options, mln_status,
};
use crate::map::{command, query};
use crate::{buffer, geo, handles};

/// The change that a caller's camera options make, with each member that
/// `fields` sets checked.
pub(crate) fn camera_options(camera: &mln_camera_options) -> Result<CameraOptions, Error> {
    let fields = Fields::new(camera.fields, KNOWN_CAMERA_OPTION_FIELDS, "mln_camera_options.fields")?;
    let number = |bit, value: f64| match fields.get(bit, value) {
        Some(value) if !value.is_finite() => {
            Err(Error::invalid_argument("enabled camera numeric fields must be finite"))
        }
        value => Ok(value),
    };
    Ok(CameraOptions {
        center: fields.get(MLN_CAMERA_OPTION_CENTER, camera.center).map(geo::lat_lng).transpose()?,
        center_altitude: number(MLN_CAMERA_OPTION_CENTER_ALTITUDE, camera.center_altitude)?,
        zoom: number(MLN_CAMERA_OPTION_ZOOM, camera.zoom)?,
        bearing: number(MLN_CAMERA_OPTION_BEARING, camera.bearing)?,
        pitch: number(MLN_CAMERA_OPTION_PITCH, camera.pitch)?,
        roll: number(MLN_CAMERA_OPTION_ROLL, camera.roll)?,
        fov: number(MLN_CAMERA_OPTION_FOV, camera.field_of_view)?,
        padding: fields
            .get(MLN_CAMERA_OPTION_PADDING, camera.padding)
            .map(|padding| geo::edge_insets(padding, "padding"))
            .transpose()?,
        anchor: fields.get(MLN_CAMERA_OPTION_ANCHOR, camera.anchor).map(geo::screen_point).transpose()?,
    })
}

/// [`camera_options`] for a caller's pointer.
///
/// # Safety
///
/// As for [`abi::read_sized`].
pub(crate) unsafe fn read_camera_options(camera: *const mln_camera_options) -> Result<CameraOptions, Error> {
    // SAFETY: the caller's contract.
    camera_options(&unsafe { abi::read_sized(camera) }?)
}

/// Camera options with the members that `camera` sets.
fn from_camera_options(camera: &CameraOptions) -> mln_camera_options {
    let presence = [
        (MLN_CAMERA_OPTION_CENTER, camera.center.is_some()),
        (MLN_CAMERA_OPTION_CENTER_ALTITUDE, camera.center_altitude.is_some()),
        (MLN_CAMERA_OPTION_PADDING, camera.padding.is_some()),
        (MLN_CAMERA_OPTION_ANCHOR, camera.anchor.is_some()),
        (MLN_CAMERA_OPTION_ZOOM, camera.zoom.is_some()),
        (MLN_CAMERA_OPTION_BEARING, camera.bearing.is_some()),
        (MLN_CAMERA_OPTION_PITCH, camera.pitch.is_some()),
        (MLN_CAMERA_OPTION_ROLL, camera.roll.is_some()),
        (MLN_CAMERA_OPTION_FOV, camera.fov.is_some()),
    ];
    mln_camera_options {
        size: size_of::<mln_camera_options>() as u32,
        fields: presence.iter().filter(|(_, set)| *set).fold(0, |fields, (bit, _)| fields | bit),
        center: camera.center.map_or(mln_lat_lng { latitude: 0.0, longitude: 0.0 }, geo::from_lat_lng),
        center_altitude: camera.center_altitude.unwrap_or_default(),
        padding: geo::from_edge_insets(camera.padding.unwrap_or_default()),
        anchor: geo::from_screen_point(camera.anchor.unwrap_or_default()),
        zoom: camera.zoom.unwrap_or_default(),
        bearing: camera.bearing.unwrap_or_default(),
        pitch: camera.pitch.unwrap_or_default(),
        roll: camera.roll.unwrap_or_default(),
        field_of_view: camera.fov.unwrap_or_default(),
    }
}

/// A camera with every member set.
pub(crate) fn from_camera(camera: Camera) -> mln_camera {
    mln_camera {
        center: geo::from_lat_lng(camera.center),
        center_altitude: camera.center_altitude,
        padding: geo::from_edge_insets(camera.padding),
        zoom: camera.zoom,
        bearing: camera.bearing,
        pitch: camera.pitch,
        roll: camera.roll,
        field_of_view: camera.fov,
    }
}

/// Copies a caller's struct as [`abi::read_sized`] does, failing with
/// `message` when it is null or smaller than the headers' struct.
///
/// # Safety
///
/// As for [`abi::read_sized`].
unsafe fn read_struct<T: abi::Versioned>(pointer: *const T, message: &'static str) -> Result<T, Error> {
    // SAFETY: the caller's contract.
    unsafe { abi::read_sized(pointer) }.map_err(|_| Error::invalid_argument(message))
}

// MARK: - Animations

type EndCallback = unsafe extern "C" fn(*mut c_void, *const mln_camera_transition_end);

/// A camera command's `mln_camera_transition_handler`, which receives the end
/// of the command's camera change once and then releases its user data.
///
/// The command accepts it as it sends, and gives it back to the caller when
/// the send fails. An accepted handler whose command drops without ending
/// its change, as when its map is gone, reports the change as cancelled.
struct EndHandler {
    callback: EndCallback,
    registration: Mutex<Option<Registration>>,
    accepted: AtomicBool,
}

impl EndHandler {
    /// Checks a caller's handler: none when it has neither a callback nor a
    /// queue.
    fn new(handler: &mln_camera_transition_handler) -> Result<Option<Self>, Error> {
        if handler.callback.is_none() {
            if handler.queue != handles::NULL {
                return Err(Error::invalid_argument("camera transition handler requires a callback"));
            }
            if handler.release_user_data.is_some() {
                return Err(Error::invalid_argument("a disabled camera transition handler must not retain user data"));
            }
            return Ok(None);
        }
        let (callback, registration) = Registration::new(
            "camera transition handler",
            handler.callback,
            handler.user_data,
            handler.release_user_data,
            handler.queue,
        )?;
        Ok(Some(Self { callback, registration: Mutex::new(Some(registration)), accepted: AtomicBool::new(false) }))
    }

    fn set_accepted(&self, accepted: bool) {
        self.accepted.store(accepted, Ordering::Release);
        if let Some(registration) = &*self.registration.lock() {
            if accepted {
                registration.accept();
            } else {
                registration.revoke();
            }
        }
    }

    fn end(&self, end: &TransitionEnd) {
        let Some(registration) = self.registration.lock().take() else { return };
        let callback = self.callback;
        let end = from_transition_end(end);
        // SAFETY: the host's end callback with its user data, and an end that
        // stays valid until it returns.
        registration.deliver(move |user_data| unsafe { callback(user_data.get(), &raw const end) });
        // The accepted registration drops here, which releases the user data
        // after the call.
    }
}

impl Drop for EndHandler {
    fn drop(&mut self) {
        if *self.accepted.get_mut() {
            self.end(&TransitionEnd { outcome: TransitionOutcome::Cancelled, ..TransitionEnd::default() });
        }
    }
}

fn from_transition_end(end: &TransitionEnd) -> mln_camera_transition_end {
    mln_camera_transition_end {
        size: size_of::<mln_camera_transition_end>() as u32,
        outcome: match end.outcome {
            TransitionOutcome::Completed => MLN_CAMERA_TRANSITION_OUTCOME_COMPLETED,
            TransitionOutcome::Cancelled => MLN_CAMERA_TRANSITION_OUTCOME_CANCELLED,
            TransitionOutcome::Replaced => MLN_CAMERA_TRANSITION_OUTCOME_REPLACED,
            TransitionOutcome::Closed => MLN_CAMERA_TRANSITION_OUTCOME_CLOSED,
        },
        generation: end.generation,
    }
}

/// A caller's animation options, checked, and the end handler that they
/// register.
struct Animation {
    options: AnimationOptions,
    handler: Option<EndHandler>,
}

impl Animation {
    fn new(animation: &mln_animation_options) -> Result<Self, Error> {
        let fields = Fields::new(animation.fields, KNOWN_ANIMATION_OPTION_FIELDS, "mln_animation_options.fields")?;
        let duration = fields
            .get(MLN_ANIMATION_OPTION_DURATION, animation.duration_ms)
            .map(|ms| abi::duration_ms(ms, "animation duration_ms"))
            .transpose()?;
        let max_duration = fields
            .get(MLN_ANIMATION_OPTION_MAX_DURATION, animation.max_duration_ms)
            .map(|ms| abi::duration_ms(ms, "animation max_duration_ms"))
            .transpose()?;
        let velocity = fields.get(MLN_ANIMATION_OPTION_VELOCITY, animation.velocity);
        if velocity.is_some_and(|velocity| !velocity.is_finite() || velocity <= 0.0) {
            return Err(Error::invalid_argument("animation velocity must be positive and finite"));
        }
        let min_zoom = fields.get(MLN_ANIMATION_OPTION_MIN_ZOOM, animation.min_zoom);
        if min_zoom.is_some_and(|min_zoom| !min_zoom.is_finite()) {
            return Err(Error::invalid_argument("animation min_zoom must be finite"));
        }
        let easing = fields
            .get(MLN_ANIMATION_OPTION_EASING, animation.easing)
            .map(|easing| abi::unit_bezier(easing, "animation easing"))
            .transpose()?
            .map(|easing| {
                let [x1, y1, x2, y2] = easing.into();
                UnitBezier::new(x1, y1, x2, y2)
            });
        let handler = EndHandler::new(&animation.end_handler)?;
        Ok(Self {
            options: AnimationOptions {
                duration,
                max_duration,
                velocity,
                min_zoom,
                easing,
                transition_id: fields.get(MLN_ANIMATION_OPTION_TRANSITION_ID, animation.transition_id),
            },
            handler,
        })
    }
}

/// Sends a camera command, which takes `handler`'s user data from the caller
/// once it is on its way and gives the handler the command's end on the
/// runtime's thread. `send` sends the command with the end callback it is
/// given. A send that fails gives the user data back to the caller.
fn send_with(
    handler: Option<EndHandler>,
    send: impl FnOnce(EndCallbackFn) -> Result<mln_runtime::Completion<Applied>, mln_style::error::Error>,
) -> Result<mln_runtime::Completion<Applied>, mln_style::error::Error> {
    let handler = handler.map(Arc::new);
    if let Some(handler) = &handler {
        handler.set_accepted(true);
    }
    let ended = handler.clone();
    // A command that drops without an end drops the accepted handler, which
    // reports the change as cancelled.
    let sent = send(Box::new(move |end| {
        if let (Ok(end), Some(handler)) = (end, ended) {
            handler.end(&end);
        }
    }));
    if let (Err(_), Some(handler)) = (&sent, &handler) {
        handler.set_accepted(false);
    }
    sent
}

/// What [`send_with`] gives the command to call with its end.
type EndCallbackFn = Box<dyn FnOnce(Result<TransitionEnd, mln_style::error::Error>) + Send>;

fn update_mode(mode: u32) -> Option<CameraUpdateMode> {
    match mode {
        MLN_CAMERA_UPDATE_MODE_JUMP => Some(CameraUpdateMode::Jump),
        MLN_CAMERA_UPDATE_MODE_EASE => Some(CameraUpdateMode::Ease),
        MLN_CAMERA_UPDATE_MODE_FLY => Some(CameraUpdateMode::Fly),
        _ => None,
    }
}

// MARK: - Settings

/// A frustum offset with members that are finite and at least 0.
fn frustum_offset(offset: mln_edge_insets) -> Result<EdgeInsets, Error> {
    let mln_edge_insets { top, left, bottom, right } = offset;
    let members = [top, left, bottom, right];
    if !members.iter().all(|value| value.is_finite()) {
        return Err(Error::invalid_argument("frustum offset values must be finite"));
    }
    if members.iter().any(|value| *value < 0.0) {
        return Err(Error::invalid_argument("frustum offset values must be greater than or equal to 0"));
    }
    Ok(EdgeInsets { top, left, bottom, right })
}

/// The viewport settings of a caller's map options.
///
/// # Safety
///
/// `options` points to a readable `mln_map_options` whose members that
/// `fields` marks are initialized.
pub(crate) unsafe fn viewport_options(
    fields: Fields,
    options: *const mln_map_options,
) -> Result<ViewportOptions, Error> {
    // SAFETY: the caller's contract; each member is read only when its bit is
    // set.
    let (north_orientation, constrain_mode, frustum_offset, center_clamped_to_ground, globe_free_bearing) = unsafe {
        (
            fields.read(MLN_MAP_OPTION_NORTH_ORIENTATION, &raw const (*options).north_orientation),
            fields.read(MLN_MAP_OPTION_CONSTRAIN_MODE, &raw const (*options).constrain_mode),
            fields.read(MLN_MAP_OPTION_FRUSTUM_OFFSET, &raw const (*options).frustum_offset),
            fields.read(MLN_MAP_OPTION_CENTER_CLAMPED_TO_GROUND, &raw const (*options).center_clamped_to_ground),
            fields.read(MLN_MAP_OPTION_GLOBE_FREE_BEARING, &raw const (*options).globe_free_bearing),
        )
    };
    let invalid = |name: &str| Error::invalid_argument(format!("{name} is invalid"));
    let north_orientation = match north_orientation {
        None => None,
        Some(MLN_NORTH_ORIENTATION_UP) => Some(NorthOrientation::Upwards),
        Some(MLN_NORTH_ORIENTATION_RIGHT) => Some(NorthOrientation::Rightwards),
        Some(MLN_NORTH_ORIENTATION_DOWN) => Some(NorthOrientation::Downwards),
        Some(MLN_NORTH_ORIENTATION_LEFT) => Some(NorthOrientation::Leftwards),
        Some(_) => return Err(invalid("north_orientation")),
    };
    let constrain_mode = match constrain_mode {
        None => None,
        Some(MLN_CONSTRAIN_MODE_NONE) => Some(ConstrainMode::None),
        Some(MLN_CONSTRAIN_MODE_HEIGHT_ONLY) => Some(ConstrainMode::HeightOnly),
        Some(MLN_CONSTRAIN_MODE_WIDTH_AND_HEIGHT) => Some(ConstrainMode::WidthAndHeight),
        Some(MLN_CONSTRAIN_MODE_SCREEN) => Some(ConstrainMode::Screen),
        Some(_) => return Err(invalid("constrain_mode")),
    };
    let frustum_offset = frustum_offset.map(self::frustum_offset).transpose()?;
    Ok(ViewportOptions {
        north_orientation,
        constrain_mode,
        frustum_offset,
        center_clamped_to_ground,
        globe_free_bearing,
    })
}

/// The tile settings of a caller's map options.
///
/// # Safety
///
/// As [`viewport_options`].
pub(crate) unsafe fn tile_options(fields: Fields, options: *const mln_map_options) -> Result<TileOptions, Error> {
    // SAFETY: the caller's contract; each member is read only when its bit is
    // set.
    let (prefetch_zoom_delta, lod_min_radius, lod_scale, lod_pitch_threshold, lod_zoom_shift, lod_mode) = unsafe {
        (
            fields.read(MLN_MAP_OPTION_PREFETCH_ZOOM_DELTA, &raw const (*options).prefetch_zoom_delta),
            fields.read(MLN_MAP_OPTION_LOD_MIN_RADIUS, &raw const (*options).lod_min_radius),
            fields.read(MLN_MAP_OPTION_LOD_SCALE, &raw const (*options).lod_scale),
            fields.read(MLN_MAP_OPTION_LOD_PITCH_THRESHOLD, &raw const (*options).lod_pitch_threshold),
            fields.read(MLN_MAP_OPTION_LOD_ZOOM_SHIFT, &raw const (*options).lod_zoom_shift),
            fields.read(MLN_MAP_OPTION_LOD_MODE, &raw const (*options).lod_mode),
        )
    };
    let prefetch_zoom_delta = prefetch_zoom_delta
        .map(|delta| {
            u8::try_from(delta).map_err(|_| Error::invalid_argument("prefetch_zoom_delta must be at most 255"))
        })
        .transpose()?;
    let number = |value: Option<f64>| match value {
        Some(value) if !value.is_finite() => Err(Error::invalid_argument("tile LOD values must be finite")),
        value => Ok(value),
    };
    let lod_min_radius = number(lod_min_radius)?;
    let lod_scale = number(lod_scale)?;
    let lod_pitch_threshold = number(lod_pitch_threshold)?;
    let lod_zoom_shift = number(lod_zoom_shift)?;
    let lod_mode = match lod_mode {
        None => None,
        Some(MLN_TILE_LOD_MODE_DEFAULT) => Some(TileLodMode::Default),
        Some(MLN_TILE_LOD_MODE_DISTANCE) => Some(TileLodMode::Distance),
        Some(_) => return Err(Error::invalid_argument("lod_mode is invalid")),
    };
    Ok(TileOptions { prefetch_zoom_delta, lod_min_radius, lod_scale, lod_pitch_threshold, lod_zoom_shift, lod_mode })
}

/// The limits on the camera of a caller's map options.
///
/// # Safety
///
/// As [`viewport_options`].
pub(crate) unsafe fn bound_options(fields: Fields, options: *const mln_map_options) -> Result<BoundOptions, Error> {
    // SAFETY: the caller's contract; each member is read only when its bit is
    // set.
    let (bounds, min_zoom, max_zoom, min_pitch, max_pitch) = unsafe {
        (
            fields.read(MLN_MAP_OPTION_BOUNDS, &raw const (*options).bounds),
            fields.read(MLN_MAP_OPTION_MIN_ZOOM, &raw const (*options).min_zoom),
            fields.read(MLN_MAP_OPTION_MAX_ZOOM, &raw const (*options).max_zoom),
            fields.read(MLN_MAP_OPTION_MIN_PITCH, &raw const (*options).min_pitch),
            fields.read(MLN_MAP_OPTION_MAX_PITCH, &raw const (*options).max_pitch),
        )
    };
    let unbounded = fields.get(MLN_MAP_OPTION_UNBOUNDED, LatLngBounds::infinite());
    if bounds.is_some() && unbounded.is_some() {
        return Err(Error::invalid_argument(
            "MLN_MAP_OPTION_BOUNDS and MLN_MAP_OPTION_UNBOUNDED are mutually exclusive",
        ));
    }
    let bounds = bounds.map(geo::lat_lng_bounds).transpose()?.or(unbounded);
    if ![min_zoom, max_zoom, min_pitch, max_pitch].iter().all(|value| value.is_none_or(f64::is_finite)) {
        return Err(Error::invalid_argument("bound numeric fields must be finite"));
    }
    if let (Some(min), Some(max)) = (min_zoom, max_zoom)
        && min > max
    {
        return Err(Error::invalid_argument("min_zoom must be less than or equal to max_zoom"));
    }
    if let (Some(min), Some(max)) = (min_pitch, max_pitch)
        && min > max
    {
        return Err(Error::invalid_argument("min_pitch must be less than or equal to max_pitch"));
    }
    Ok(BoundOptions { bounds, max_zoom, min_zoom, max_pitch, min_pitch })
}

/// The projection mode of a caller's map options.
///
/// # Safety
///
/// As [`viewport_options`].
pub(crate) unsafe fn projection_mode(fields: Fields, options: *const mln_map_options) -> Result<ProjectionMode, Error> {
    // SAFETY: the caller's contract; each member is read only when its bit is
    // set.
    let (axonometric, x_skew, y_skew) = unsafe {
        (
            fields.read(MLN_MAP_OPTION_AXONOMETRIC, &raw const (*options).axonometric),
            fields.read(MLN_MAP_OPTION_X_SKEW, &raw const (*options).x_skew),
            fields.read(MLN_MAP_OPTION_Y_SKEW, &raw const (*options).y_skew),
        )
    };
    if !x_skew.is_none_or(f64::is_finite) || !y_skew.is_none_or(f64::is_finite) {
        return Err(Error::invalid_argument("projection skew values must be finite"));
    }
    Ok(ProjectionMode { axonometric: axonometric.map(AxonometricMode::from), x_skew, y_skew })
}

// MARK: - Camera commands

/// `mln_map_update_camera()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_update_camera(
    map: mln_map,
    update: *const mln_camera_update,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let update = unsafe { read_struct(update, "camera update must have a valid size") }?;
        let Some(mode) = update_mode(update.mode) else {
            return Err(Error::invalid_argument("camera update mode is invalid"));
        };
        // The update versions the camera that it holds.
        let camera = camera_options(&update.camera)?;
        let Animation { options: animation, handler } = Animation::new(&update.animation)?;
        let update = CameraUpdate { mode, camera, animation, phase: GesturePhase::None };
        // SAFETY: the caller's contract.
        unsafe {
            command(map, completion, move |map| send_with(handler, |on_end| map.update_camera_then(update, on_end)))
        }
    })
}

/// `mln_map_apply_camera_delta()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_apply_camera_delta(
    map: mln_map,
    delta: *const mln_camera_delta,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let delta = unsafe { read_struct(delta, "camera delta must have a valid size") }?;
        let fields = Fields::new(delta.fields, KNOWN_CAMERA_DELTA_FIELDS, "mln_camera_delta.fields")?;
        let offset = fields.get(MLN_CAMERA_DELTA_OFFSET, delta.offset).map(geo::screen_point).transpose()?;
        let anchor = fields.get(MLN_CAMERA_DELTA_ANCHOR, delta.anchor);
        let Animation { options: animation, handler } = Animation::new(&delta.animation)?;
        let delta = CameraDelta {
            offset,
            scale: fields.get(MLN_CAMERA_DELTA_SCALE, delta.scale),
            bearing: fields.get(MLN_CAMERA_DELTA_BEARING, delta.bearing),
            pitch: fields.get(MLN_CAMERA_DELTA_PITCH, delta.pitch),
            anchor: anchor.map(|anchor| ScreenCoordinate::new(anchor.x, anchor.y)),
            momentum: None,
            animation,
            phase: GesturePhase::None,
        };
        delta.validate().map_err(|error| Error::invalid_argument(error.to_string()))?;
        // SAFETY: the caller's contract.
        unsafe {
            command(map, completion, move |map| send_with(handler, |on_end| map.apply_camera_delta_then(delta, on_end)))
        }
    })
}

/// `mln_map_cancel_camera_transitions()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_cancel_camera_transitions(
    map: mln_map,
    transition_id: *const u64,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract: null, or a readable ID.
        let transition_id = unsafe { transition_id.as_ref() }.copied();
        // SAFETY: the caller's contract.
        unsafe {
            command(map, completion, move |map| match transition_id {
                Some(id) => map.cancel_camera_transitions_with_id(id),
                None => map.cancel_camera_transitions(),
            })
        }
    })
}

/// `mln_map_get_camera()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_get_camera(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe {
            query(map, completion, ::mln_runtime::Map::camera, |queried| {
                Plain(mln_camera_query_result { generation: queried.generation, camera: from_camera(queried.camera) })
            })
        }
    })
}

/// `mln_map_lat_lng_bounds_for_camera()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_lat_lng_bounds_for_camera(
    map: mln_map,
    camera: *const mln_camera_options,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let camera = unsafe { read_camera_options(camera) }?;
        // SAFETY: the caller's contract.
        unsafe {
            query(
                map,
                completion,
                |map| map.lat_lng_bounds_for_camera(camera),
                |bounds| Plain(geo::from_lat_lng_bounds(bounds)),
            )
        }
    })
}

// MARK: - Fits

/// The members of fit options, whose size the struct that holds them
/// versions.
fn fit_fields(fit: &mln_camera_fit_options) -> Result<CameraFitOptions, Error> {
    let fields = Fields::new(fit.fields, KNOWN_CAMERA_FIT_OPTION_FIELDS, "mln_camera_fit_options.fields")?;
    let margin = fields
        .get(MLN_CAMERA_FIT_OPTION_MARGIN, fit.margin)
        .map(|margin| geo::edge_insets(margin, "margin"))
        .transpose()?
        .unwrap_or_default();
    let padding = fields
        .get(MLN_CAMERA_FIT_OPTION_PADDING, fit.padding)
        .map(|padding| geo::edge_insets(padding, "padding"))
        .transpose()?;
    let bearing = fields.get(MLN_CAMERA_FIT_OPTION_BEARING, fit.bearing);
    let pitch = fields.get(MLN_CAMERA_FIT_OPTION_PITCH, fit.pitch);
    let max_zoom = fields.get(MLN_CAMERA_FIT_OPTION_MAX_ZOOM, fit.max_zoom);
    if ![bearing, pitch, max_zoom].into_iter().all(|value| value.is_none_or(f64::is_finite)) {
        return Err(Error::invalid_argument("camera fit bearing, pitch and max_zoom must be finite"));
    }
    Ok(CameraFitOptions { margin, padding, bearing, pitch, max_zoom })
}

/// A caller's fit options, which may be null for the defaults.
///
/// # Safety
///
/// As for [`abi::read_sized`].
unsafe fn fit_options(options: *const mln_camera_fit_options) -> Result<CameraFitOptions, Error> {
    if options.is_null() {
        return Ok(CameraFitOptions::default());
    }
    // SAFETY: the caller's contract.
    fit_fields(&unsafe { abi::read_sized(options) }?)
}

/// The area of a caller's `mln_camera_fit_area`.
///
/// # Safety
///
/// `area` is null or points to a readable area of the size it declares, whose
/// member for its kind is initialized and whose pointers are valid.
unsafe fn fit_area(area: *const mln_camera_fit_area) -> Result<CameraFitArea, Error> {
    // SAFETY: the caller's contract.
    let area = unsafe { read_struct(area, "camera fit area must have a valid size") }?;
    match area.kind {
        MLN_CAMERA_FIT_AREA_KIND_BOUNDS => {
            // SAFETY: the kind names this member, which the caller's contract
            // initializes.
            geo::lat_lng_bounds(unsafe { area.data.bounds }).map(CameraFitArea::Bounds)
        }
        MLN_CAMERA_FIT_AREA_KIND_COORDINATES => {
            // SAFETY: as above.
            let coordinates = unsafe { area.data.coordinates };
            if coordinates.coordinate_count == 0 {
                return Err(Error::invalid_argument("coordinate_count must be greater than 0"));
            }
            // SAFETY: the caller's contract.
            unsafe { geo::lat_lngs(coordinates.coordinates, coordinates.coordinate_count) }
                .map(CameraFitArea::Coordinates)
        }
        MLN_CAMERA_FIT_AREA_KIND_GEOMETRY_JSON => {
            // SAFETY: as above, and the caller's contract makes the view valid.
            let json = unsafe { buffer::text(area.data.geometry_json, "geometry") }?;
            let geometry = geo::geometry(json, "geometry")?;
            let mut empty = true;
            for_each_point(&geometry, &mut |_| empty = false);
            if empty {
                return Err(Error::invalid_argument("geometry must contain at least one coordinate"));
            }
            Ok(CameraFitArea::Geometry(geometry))
        }
        kind => Err(Error::invalid_argument(format!("camera fit area kind {kind} is invalid"))),
    }
}

/// `mln_map_camera_for_area()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_camera_for_area(
    map: mln_map,
    area: *const mln_camera_fit_area,
    fit_options: *const mln_camera_fit_options,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let area = unsafe { fit_area(area) }?;
        // SAFETY: the caller's contract.
        let options = unsafe { self::fit_options(fit_options) }?;
        // SAFETY: the caller's contract.
        unsafe {
            query(map, completion, |map| map.camera_for(area, options), |camera| Plain(from_camera_options(&camera)))
        }
    })
}

/// `mln_map_fit_camera()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_fit_camera(
    map: mln_map,
    area: *const mln_camera_fit_area,
    update: *const mln_camera_fit_update,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let area = unsafe { fit_area(area) }?;
        // SAFETY: the caller's contract.
        let update = unsafe { read_struct(update, "camera fit update must have a valid size") }?;
        let mode =
            update_mode(update.mode).ok_or_else(|| Error::invalid_argument("camera fit update mode is invalid"))?;
        // The update versions the fit options that it holds.
        let fit = fit_fields(&update.fit)?;
        let Animation { options: animation, handler } = Animation::new(&update.animation)?;
        let update = CameraFitUpdate { mode, fit, animation };
        // SAFETY: the caller's contract.
        unsafe {
            command(map, completion, move |map| send_with(handler, |on_end| map.fit_camera_then(area, &update, on_end)))
        }
    })
}

// MARK: - Limits and placement

fn free_camera_options(options: &mln_free_camera_options) -> Result<FreeCameraOptions, Error> {
    let fields = Fields::new(options.fields, KNOWN_FREE_CAMERA_OPTION_FIELDS, "mln_free_camera_options.fields")?;
    let position = fields
        .get(MLN_FREE_CAMERA_OPTION_POSITION, options.position)
        .map(|position| glam::DVec3::new(position.x, position.y, position.z));
    if position.is_some_and(|position| !position.is_finite()) {
        return Err(Error::invalid_argument("free camera position values must be finite"));
    }
    let orientation = fields
        .get(MLN_FREE_CAMERA_OPTION_ORIENTATION, options.orientation)
        .map(|orientation| glam::DQuat::from_xyzw(orientation.x, orientation.y, orientation.z, orientation.w));
    if let Some(orientation) = orientation {
        if !orientation.is_finite() {
            return Err(Error::invalid_argument("free camera orientation values must be finite"));
        }
        if orientation.length_squared() == 0.0 {
            return Err(Error::invalid_argument("free camera orientation must not be zero length"));
        }
    }
    Ok(FreeCameraOptions { position, orientation })
}

/// `mln_map_set_free_camera_options()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_set_free_camera_options(
    map: mln_map,
    options: *const mln_free_camera_options,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let options = free_camera_options(&unsafe { abi::read_sized(options) }?)?;
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, |map| map.set_free_camera_options(options)) }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::types::{mln_buffer_view, mln_screen_point};

    fn options(fields: u32) -> mln_camera_options {
        mln_camera_options {
            size: size_of::<mln_camera_options>() as u32,
            fields,
            center: mln_lat_lng { latitude: 10.0, longitude: 20.0 },
            center_altitude: 0.0,
            padding: mln_edge_insets { top: 1.0, left: 0.0, bottom: 0.0, right: 0.0 },
            anchor: mln_screen_point { x: 0.0, y: 0.0 },
            zoom: 3.0,
            bearing: 0.0,
            pitch: 0.0,
            roll: 0.0,
            field_of_view: f64::NAN,
        }
    }

    #[test]
    fn camera_options_set_only_their_fields() {
        let camera = camera_options(&options(MLN_CAMERA_OPTION_CENTER | MLN_CAMERA_OPTION_ZOOM)).unwrap();
        assert_eq!(camera.center.map(|center| center.longitude()), Some(20.0));
        assert_eq!(camera.zoom, Some(3.0));
        assert_eq!((camera.padding, camera.fov), (None, None));

        let error = camera_options(&options(MLN_CAMERA_OPTION_FOV)).unwrap_err();
        assert_eq!(error.message(), "enabled camera numeric fields must be finite");
        assert!(camera_options(&options(1 << 9)).unwrap_err().message().contains("unknown bits"));
        let mut past_the_pole = options(MLN_CAMERA_OPTION_CENTER);
        past_the_pole.center.latitude = 91.0;
        assert!(camera_options(&past_the_pole).is_err());
    }

    #[test]
    fn camera_options_round_trip_their_fields() {
        let sent = options(MLN_CAMERA_OPTION_CENTER | MLN_CAMERA_OPTION_ZOOM | MLN_CAMERA_OPTION_PADDING);
        let returned = from_camera_options(&camera_options(&sent).unwrap());
        assert_eq!(returned.fields, sent.fields);
        assert_eq!((returned.center.longitude, returned.zoom, returned.padding.top), (20.0, 3.0, 1.0));
        assert_eq!(from_camera_options(&CameraOptions::default()).fields, 0);
    }

    fn animation(fields: u32) -> mln_animation_options {
        // SAFETY: zeros are valid animation options: no handler.
        let mut animation: mln_animation_options = unsafe { core::mem::zeroed() };
        animation.fields = fields;
        animation
    }

    #[test]
    fn animations_check_the_members_they_set() {
        let mut unread = animation(0);
        unread.duration_ms = f64::NAN;
        unread.velocity = -1.0;
        assert!(Animation::new(&unread).is_ok());
        let cases: [(_, fn(&mut mln_animation_options), _); 6] = [
            (MLN_ANIMATION_OPTION_DURATION, |a| a.duration_ms = 1e300, "native duration range"),
            (MLN_ANIMATION_OPTION_MAX_DURATION, |a| a.max_duration_ms = -1.0, "native duration range"),
            (MLN_ANIMATION_OPTION_VELOCITY, |a| a.velocity = 0.0, "positive and finite"),
            (MLN_ANIMATION_OPTION_MIN_ZOOM, |a| a.min_zoom = f64::INFINITY, "min_zoom must be finite"),
            (MLN_ANIMATION_OPTION_EASING, |a| a.easing.x1 = 1.5, "within [0, 1]"),
            (1 << 31, |_| {}, "unknown bits"),
        ];
        for (fields, edit, expected) in cases {
            let mut options = animation(fields);
            edit(&mut options);
            let message = Animation::new(&options).err().unwrap().message().to_owned();
            assert!(message.contains(expected), "{message}");
        }
        let mut retaining = animation(0);
        retaining.end_handler.release_user_data = Some(crate::delivery::tests::Log::release);
        assert!(Animation::new(&retaining).err().unwrap().message().contains("must not retain user data"));
    }

    #[test]
    fn an_end_handler_ends_once_and_cancels_an_unended_command() {
        use crate::delivery::tests::Log;

        unsafe extern "C" fn record(user_data: *mut c_void, end: *const mln_camera_transition_end) {
            // SAFETY: the log's pointer, and the end that the handler lends.
            let outcome = unsafe { (*end).outcome };
            Log::record(crate::callback::UserData::new(user_data), char::from(b'0' + outcome as u8));
        }
        let log = Log::new();
        let handler = |token| mln_camera_transition_handler {
            callback: Some(record),
            user_data: log.pointer(token),
            release_user_data: Some(Log::release),
            queue: handles::NULL,
        };

        let ended = EndHandler::new(&handler('e')).unwrap().unwrap();
        ended.set_accepted(true);
        ended.end(&TransitionEnd { outcome: TransitionOutcome::Replaced, ..TransitionEnd::default() });
        ended.end(&TransitionEnd::default());
        drop(ended);
        assert_eq!(log.take(), "e3er");

        let dropped = EndHandler::new(&handler('d')).unwrap().unwrap();
        dropped.set_accepted(true);
        drop(dropped);
        assert_eq!(log.take(), "d1dr");

        let refused = EndHandler::new(&handler('x')).unwrap().unwrap();
        refused.set_accepted(true);
        refused.set_accepted(false);
        drop(refused);
        assert_eq!(log.take(), "");
    }

    #[test]
    fn a_fit_area_needs_a_known_kind_and_a_coordinate() {
        // SAFETY: zeros are a valid area of no kind.
        let area = |kind| mln_camera_fit_area {
            size: size_of::<mln_camera_fit_area>() as u32,
            kind,
            ..unsafe { core::mem::zeroed() }
        };
        let empty_geometry = br#"{"type":"MultiPoint","coordinates":[]}"#;
        let mut geometry = area(MLN_CAMERA_FIT_AREA_KIND_GEOMETRY_JSON);
        geometry.data.geometry_json =
            mln_buffer_view { data: empty_geometry.as_ptr().cast(), size: empty_geometry.len() };
        for (area, expected) in [
            (area(0), "kind 0 is invalid"),
            (area(MLN_CAMERA_FIT_AREA_KIND_COORDINATES), "coordinate_count must be greater than 0"),
            (geometry, "at least one coordinate"),
        ] {
            // SAFETY: a local area whose views name static bytes.
            let message = unsafe { fit_area(&raw const area) }.unwrap_err().message().to_owned();
            assert!(message.contains(expected), "{message}");
        }
    }

    #[test]
    fn bounds_options_keep_unbounded_apart_from_bounds() {
        // SAFETY: zeros are valid map options.
        let mut options: mln_map_options = unsafe { core::mem::zeroed() };
        let bounds = |options: &mln_map_options| {
            // SAFETY: a local struct whose members are all initialized.
            unsafe { bound_options(Fields::new(options.fields, u32::MAX, "fields").unwrap(), options) }
        };
        options.fields = MLN_MAP_OPTION_UNBOUNDED;
        assert_eq!(bounds(&options).unwrap().bounds, Some(LatLngBounds::infinite()));
        options.fields |= MLN_MAP_OPTION_BOUNDS;
        assert!(bounds(&options).unwrap_err().message().contains("mutually exclusive"));
        options.fields = MLN_MAP_OPTION_MIN_PITCH | MLN_MAP_OPTION_MAX_PITCH;
        options.min_pitch = 30.0;
        assert!(bounds(&options).unwrap_err().message().starts_with("min_pitch"));
    }
}
