//! `map.h`: maps' lifecycle, snapshots, size, command groups, styles by URL
//! or JSON, event masks and feature state.

use ::mln_engine::map::MapSnapshot;
use ::mln_runtime::{Applied, FeatureStateSelector};
use mln_ffi_runtime::api::map::Map;
use mln_style::feature::{Identifier, Value};
use mln_style::geo::LatLngBounds;
use mln_style::size::Size;

use crate::buffer::LentText;
use crate::completion::{self, CompletionValue, PendingCompletion, Plain};
use crate::error::Error;
use crate::generated::abi::KNOWN_FEATURE_STATE_SELECTOR_FIELDS;
use crate::generated::types::{
    MLN_FEATURE_ID_TYPE_DOUBLE, MLN_FEATURE_ID_TYPE_INT, MLN_FEATURE_ID_TYPE_STRING, MLN_FEATURE_ID_TYPE_UINT,
    MLN_FEATURE_STATE_SELECTOR_FEATURE_ID, MLN_TILE_LOD_MODE_DEFAULT, MLN_TILE_LOD_MODE_DISTANCE, mln_buffer_view,
    mln_camera_bounds, mln_completion, mln_diagnostic, mln_feature_state_selector, mln_free_camera, mln_lat_lng_bounds,
    mln_logical_extent, mln_map, mln_map_snapshot, mln_map_tile_settings, mln_map_update, mln_quaternion,
    mln_runtime_event_flags, mln_status, mln_vec3,
};
use crate::handles::{self, CObject, HandleKind, HandleTable};
use crate::{abi, buffer, events, geo, projection};

/// The scale factor that the caller gave for one that the runtime reports:
/// the map's first, `initial`, which the runtime keeps at single precision,
/// or one that a session's resize gave the runtime as it is.
pub(crate) fn exact_scale_factor(initial: f64, reported: f64) -> f64 {
    if reported == f64::from(initial as f32) { initial } else { reported }
}

static MAPS: HandleTable<Map> = HandleTable::new(HandleKind::Map);

impl CObject for Map {
    type Entry = Map;

    fn table() -> &'static HandleTable<Map> {
        &MAPS
    }

    fn object(entry: &Map) -> Self {
        entry.clone()
    }

    fn adopt(map: Self) -> Result<Map, Error> {
        Ok(map)
    }
}

/// The map that `map` names.
pub(crate) fn resolve(map: mln_map) -> Result<Map, Error> {
    handles::resolve(map)
}

/// What a map command changed, the value of its completion: the first
/// generations of the map's snapshot and render updates that include it.
pub(crate) fn update(applied: Applied) -> Plain<mln_map_update> {
    Plain(mln_map_update { generation: applied.generation, render_update_generation: applied.render_update_generation })
}

/// The update of a command that the map applied once its latest snapshot
/// was taken: that snapshot's generations.
pub(crate) fn snapshot_update(map: &::mln_runtime::Map) -> Plain<mln_map_update> {
    let (generation, render_update_generation) =
        map.snapshot().map_or((0, 0), |snapshot| (snapshot.generation, snapshot.update_generation));
    Plain(mln_map_update { generation, render_update_generation })
}

/// Sends a map command, which takes an optional completion.
///
/// # Safety
///
/// `completion` is null or valid for the header's use of it.
pub(crate) unsafe fn command(
    map: mln_map,
    completion: *const mln_completion,
    send: impl FnOnce(&::mln_runtime::Map) -> Result<::mln_runtime::Completion<Applied>, mln_style::error::Error>,
) -> Result<(), Error> {
    let object = resolve(map)?;
    // SAFETY: the caller's contract.
    let pending = unsafe { PendingCompletion::optional(completion) }?;
    let Some(pending) = pending else {
        let _discarded = send(&object.inner().discarding_results(|error| completion::log_discarded(&error.into())))?;
        return Ok(());
    };
    let sent = send(object.inner())?;
    completion::forward(sent, Some(pending.accept()), |result| result.map(update).map_err(Error::from));
    Ok(())
}

/// Sends a map query, which needs a completion for its result.
///
/// # Safety
///
/// `completion` is null or valid for the header's use of it.
pub(crate) unsafe fn query<T: Send + 'static, V: CompletionValue>(
    map: mln_map,
    completion: *const mln_completion,
    send: impl FnOnce(&::mln_runtime::Map) -> Result<::mln_runtime::Completion<T>, mln_style::error::Error>,
    value: impl FnOnce(T) -> V + Send + 'static,
) -> Result<(), Error> {
    let object = resolve(map)?;
    // SAFETY: the caller's contract.
    let pending = unsafe { PendingCompletion::new(completion) }?;
    let sent = send(object.inner())?;
    completion::forward(sent, Some(pending.accept()), move |result| result.map(value).map_err(Error::from));
    Ok(())
}

/// Releases `map` whatever its state, without waiting, as
/// `mln_map_dispose()` does.
pub(crate) fn dispose(map: mln_map) -> Result<(), Error> {
    if let Some(object) = handles::retire::<Map>(map)? {
        object.dispose()?;
    }
    Ok(())
}

fn from_snapshot(snapshot: &MapSnapshot, event_mask: mln_runtime_event_flags) -> mln_map_snapshot {
    let tile = &snapshot.tile;
    let bounds = &snapshot.bounds;
    let area = bounds.bounds.unwrap_or_else(LatLngBounds::world);
    let [x, y, z] = snapshot.free_camera.position.to_array();
    let [qx, qy, qz, qw] = snapshot.free_camera.orientation.to_array();
    mln_map_snapshot {
        size: size_of::<mln_map_snapshot>() as u32,
        generation: snapshot.generation,
        fully_loaded: snapshot.fully_loaded,
        gesture_in_progress: snapshot.gesture_in_progress,
        transition_in_progress: snapshot.transition_in_progress,
        event_mask,
        latest_render_update_generation: snapshot.update_generation,
        tile: mln_map_tile_settings {
            prefetch_zoom_delta: u32::from(tile.prefetch_zoom_delta),
            lod_min_radius: tile.lod_min_radius,
            lod_scale: tile.lod_scale,
            lod_pitch_threshold: tile.lod_pitch_threshold,
            lod_zoom_shift: tile.lod_zoom_shift,
            lod_mode: match tile.lod_mode {
                ::mln_engine::tile_store::TileLodMode::Default => MLN_TILE_LOD_MODE_DEFAULT,
                ::mln_engine::tile_store::TileLodMode::Distance => MLN_TILE_LOD_MODE_DISTANCE,
            },
        },
        bounds: mln_camera_bounds {
            bounds: mln_lat_lng_bounds {
                southwest: geo::from_lat_lng(area.southwest()),
                northeast: geo::from_lat_lng(area.northeast()),
            },
            unbounded: bounds.bounds.is_none(),
            min_zoom: bounds.min_zoom,
            max_zoom: bounds.max_zoom,
            min_pitch: bounds.min_pitch,
            max_pitch: bounds.max_pitch,
        },
        free_camera: mln_free_camera {
            position: mln_vec3 { x, y, z },
            orientation: mln_quaternion { x: qx, y: qy, z: qz, w: qw },
        },
        view: projection::from_map_view(&snapshot.view),
        globe_rendering: snapshot.globe_rendering,
    }
}

/// `mln_map_get_snapshot()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_get_snapshot(
    map: mln_map,
    out_snapshot: *mut mln_map_snapshot,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, non_null(out_snapshot), {
        let object = resolve(map)?;
        let snapshot = object.inner().snapshot()?;
        let mut snapshot = from_snapshot(&snapshot, events::event_flags(object.inner().event_mask()));
        snapshot.view.extent.scale_factor =
            exact_scale_factor(object.initial_scale_factor(), object.inner().scale_factor());
        // SAFETY: the caller's contract.
        unsafe { abi::write_sized(out_snapshot, &snapshot) }
    })
}

/// `mln_map_resize()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_resize(
    map: mln_map,
    extent: mln_logical_extent,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let extent = ::mln_runtime::LogicalExtent::new(Size::new(extent.width, extent.height), extent.scale_factor);
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, |map| map.resize(extent)) }
    })
}

/// `mln_map_request_repaint()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_request_repaint(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, ::mln_runtime::Map::request_repaint) }
    })
}

/// `mln_map_begin_command_group()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_begin_command_group(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, ::mln_runtime::Map::begin_command_group) }
    })
}

/// `mln_map_end_command_group()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_end_command_group(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, ::mln_runtime::Map::end_command_group) }
    })
}

/// `mln_map_set_event_mask()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_set_event_mask(
    map: mln_map,
    mask: mln_runtime_event_flags,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let mask =
            events::event_mask(mask).ok_or_else(|| Error::invalid_argument("event mask contains unknown bits"))?;
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, |map| map.set_event_mask(mask)) }
    })
}

/// `mln_map_set_style_url()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_set_style_url(
    map: mln_map,
    url: mln_buffer_view,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let url = unsafe { buffer::text(url, "style URL") }?;
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, |map| map.set_style_url(url)) }
    })
}

/// `mln_map_set_style_json()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_set_style_json(
    map: mln_map,
    json: mln_buffer_view,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let json = unsafe { buffer::text(json, "style JSON") }?;
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, |map| map.set_style_json(json)) }
    })
}

/// `mln_map_get_loaded_style_json()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_get_loaded_style_json(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe { query(map, completion, ::mln_runtime::Map::loaded_style_json, |json| LentText::new(&json)) }
    })
}

/// `mln_map_get_style_url()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_get_style_url(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe {
            query(map, completion, ::mln_runtime::Map::style_url, |url| {
                LentText::new(url.as_deref().unwrap_or_default())
            })
        }
    })
}

/// `mln_map_request_still_image()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_request_still_image(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe { query(map, completion, ::mln_runtime::Map::request_still_image, |()| ()) }
    })
}

// MARK: - Feature state

/// The text of a caller's view, which may be empty but never null with a
/// size.
///
/// # Safety
///
/// As for [`buffer::text`].
unsafe fn selector_text(view: mln_buffer_view, name: &str) -> Result<String, Error> {
    if view.data.is_null() && view.size != 0 {
        return Err(Error::invalid_argument(format!("{name} must not be null")));
    }
    // SAFETY: the caller's contract.
    unsafe { buffer::text(view, name) }.map(str::to_owned)
}

/// The runtime layer's selector for a caller's `mln_feature_state_selector`.
///
/// # Safety
///
/// `selector` is null or points to a readable selector of the size it
/// declares, whose views are valid.
unsafe fn selector(selector: *const mln_feature_state_selector) -> Result<FeatureStateSelector, Error> {
    if selector.is_null() {
        return Err(Error::invalid_argument("feature state selector must not be null"));
    }
    // SAFETY: the caller's contract.
    let selector = unsafe { abi::read_sized(selector) }?;
    if selector.fields & !KNOWN_FEATURE_STATE_SELECTOR_FIELDS != 0 {
        return Err(Error::invalid_argument("feature state selector has unknown fields"));
    }
    // SAFETY: the caller's contract, for each view.
    let (source_id, source_layer_id, state_key) = unsafe {
        (
            selector_text(selector.source_id, "feature state source_id")?,
            selector_text(selector.source_layer_id, "feature state source_layer_id")?,
            selector_text(selector.state_key, "feature state state_key")?,
        )
    };
    let feature_id = if selector.fields & MLN_FEATURE_STATE_SELECTOR_FEATURE_ID == 0 {
        None
    } else {
        let id = selector.feature_id;
        // SAFETY: each arm reads the member that `type_` names.
        Some(unsafe {
            match id.type_ {
                MLN_FEATURE_ID_TYPE_STRING => {
                    Identifier::String(selector_text(id.data.string_value, "feature_id string_value")?)
                }
                MLN_FEATURE_ID_TYPE_UINT => Identifier::Uint(id.data.uint_value),
                MLN_FEATURE_ID_TYPE_INT => Identifier::Int(id.data.int_value),
                MLN_FEATURE_ID_TYPE_DOUBLE => Identifier::Double(id.data.double_value),
                _ => return Err(Error::invalid_argument("feature_id has an unknown type")),
            }
        })
    };
    Ok(FeatureStateSelector {
        source_id,
        source_layer_id: Some(source_layer_id).filter(|id| !id.is_empty()),
        feature_id,
        state_key: Some(state_key).filter(|key| !key.is_empty()),
    })
}

/// `mln_map_set_feature_state()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_set_feature_state(
    map: mln_map,
    selector: *const mln_feature_state_selector,
    state: mln_buffer_view,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let selector = unsafe { self::selector(selector) }?;
        // SAFETY: the caller's contract.
        let state = mln_ffi_runtime::map::feature_state(unsafe { buffer::text(state, "feature state") }?)?;
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, |map| map.set_feature_state(&selector, state)) }
    })
}

/// `mln_map_get_feature_state()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_get_feature_state(
    map: mln_map,
    selector: *const mln_feature_state_selector,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let selector = unsafe { self::selector(selector) }?;
        // SAFETY: the caller's contract.
        unsafe {
            query(
                map,
                completion,
                |map| map.feature_state(&selector),
                |state| {
                    let json = mln_style::conversion::value_to_json(&Value::Object(state));
                    LentText::new(&json.to_string())
                },
            )
        }
    })
}

/// `mln_map_remove_feature_state()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_remove_feature_state(
    map: mln_map,
    selector: *const mln_feature_state_selector,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let selector = unsafe { self::selector(selector) }?;
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, |map| map.remove_feature_state(&selector)) }
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::exports::map::{mln_map_release, mln_runtime_create_map};
    use crate::generated::types::{MLN_STATUS_OK, mln_map_options, mln_runtime};
    use crate::runtime::tests::Waiter;

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    pub(crate) fn options(scale_factor: f64) -> mln_map_options {
        // SAFETY: zeros are valid options, which the fields below complete.
        let mut options: mln_map_options = unsafe { core::mem::zeroed() };
        options.size = size_of::<mln_map_options>() as u32;
        options.initial_extent = mln_logical_extent { width: 64, height: 32, scale_factor };
        options
    }

    pub(crate) fn create_map(runtime: mln_runtime, options: &mln_map_options) -> mln_map {
        let waiter = Waiter::new();
        let mut map = 0;
        // SAFETY: local arguments.
        let status = unsafe {
            mln_runtime_create_map(runtime, options, &raw mut map, &raw const waiter.descriptor, NO_DIAGNOSTIC)
        };
        assert_eq!(status, MLN_STATUS_OK);
        assert_eq!(waiter.status(), MLN_STATUS_OK);
        map
    }

    pub(crate) fn release_map(map: mln_map) {
        let waiter = Waiter::new();
        // SAFETY: a local completion.
        assert_eq!(unsafe { mln_map_release(map, &raw const waiter.descriptor, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        assert_eq!(waiter.status(), MLN_STATUS_OK);
    }

    pub(crate) fn view(text: &str) -> mln_buffer_view {
        mln_buffer_view { data: text.as_ptr().cast(), size: text.len() }
    }
}
