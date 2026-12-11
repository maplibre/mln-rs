//! `map.h`: maps' lifecycle, snapshots, settings, size, styles by URL or
//! JSON, and feature state.

use std::sync::Arc;

use ::mln_engine::map::{MapMode, MapSnapshot, TerrainOptions, TerrainSkirtLength};
use ::mln_runtime::{Applied, EventMask, FeatureState, FeatureStateSelector, MapOptions, MapSettings};
use mln_style::constants::DEFAULT_STYLE_TRANSITION_EASE;
use mln_style::feature::{Identifier, Value};
use mln_style::geo::LatLngBounds;
use mln_style::size::Size;
use parking_lot::Mutex;

use crate::buffer::LentText;
use crate::completion::{self, CompletionValue, Generations, PendingCompletion};
use crate::error::Error;
use crate::generated::abi::{
    KNOWN_FEATURE_STATE_SELECTOR_FIELDS, KNOWN_MAP_CREATE_OPTION_FIELDS, KNOWN_MAP_OPTION_FIELDS,
};
use crate::generated::types::{
    MLN_FEATURE_ID_TYPE_DOUBLE, MLN_FEATURE_ID_TYPE_INT, MLN_FEATURE_ID_TYPE_STRING, MLN_FEATURE_ID_TYPE_UINT,
    MLN_FEATURE_STATE_SELECTOR_FEATURE_ID, MLN_JSON_DOCUMENT_KIND_TEXT, MLN_JSON_DOCUMENT_KIND_URL,
    MLN_MAP_CREATE_OPTION_EVENT_MASK, MLN_MAP_CREATE_OPTION_LOCAL_IDEOGRAPHS_ENABLED,
    MLN_MAP_CREATE_OPTION_SYSTEM_FONTS_ENABLED, MLN_MAP_CREATE_OPTION_TERRAIN_DRAPE_MEMORY_LIMIT,
    MLN_MAP_CREATE_OPTION_TERRAIN_SKIRT_LENGTH, MLN_MAP_CREATE_OPTION_TILE_CACHE_ENABLED, MLN_MAP_MODE_CONTINUOUS,
    MLN_MAP_MODE_STATIC, MLN_MAP_MODE_TILE, MLN_MAP_OPTION_ENABLE_PLACEMENT_TRANSITIONS, MLN_MAP_OPTION_EVENT_MASK,
    MLN_MAP_OPTION_TRANSITION_EASING, MLN_TERRAIN_SKIRT_LENGTH_AUTO, MLN_TERRAIN_SKIRT_LENGTH_NONE, mln_buffer_view,
    mln_camera_bounds, mln_completion, mln_diagnostic, mln_feature_state_selector, mln_free_camera, mln_json_document,
    mln_lat_lng_bounds, mln_logical_extent, mln_map, mln_map_create_options, mln_map_options, mln_map_snapshot,
    mln_map_tile_settings, mln_map_transition_settings, mln_quaternion, mln_runtime, mln_runtime_event_flags,
    mln_status, mln_unit_bezier, mln_vec3,
};
use crate::handles::{self, HandleKind, HandleTable};
use crate::runtime::{self, MapHandles};
use crate::{abi, buffer, camera, geo, parse_thread, view_converter};

pub(crate) struct MapObject {
    pub(crate) map: ::mln_runtime::Map,
    /// The handles of the runtime's maps, which this map's entry leaves once
    /// it is released.
    handles: Arc<MapHandles>,
    /// Keeps the runtime's registry callback registrations alive while this map
    /// lives.
    pub(crate) keep_alive: crate::registry::KeepAlive,
    /// The scale factor as the caller created the map with, which the map's
    /// views report rather than its single-precision pixel ratio.
    pub(crate) scale_factor: f64,
    /// The queued wakes of the map's current or most recent attached render
    /// target, if any.
    pub(crate) wakes: Mutex<Option<crate::render_session::TargetWakes>>,
}

impl MapObject {
    /// Returns the queued wakes of the attached render target, or
    /// `InvalidState` when none has been attached yet.
    pub(crate) fn wakes(&self) -> Result<crate::render_session::TargetWakes, Error> {
        self.wakes.lock().clone().ok_or_else(|| Error::invalid_state("the map has no attached render target"))
    }
}

/// The scale factor that the caller gave for one that the runtime reports:
/// the map's first, `initial`, which the runtime keeps at single precision,
/// or one that a resize gave the runtime as it is.
pub(crate) fn exact_scale_factor(initial: f64, reported: f64) -> f64 {
    if reported == f64::from(initial as f32) { initial } else { reported }
}

static MAPS: HandleTable<MapObject> = HandleTable::new(HandleKind::Map);

/// The map that `map` names.
pub(crate) fn resolve(map: mln_map) -> Result<Arc<MapObject>, Error> {
    MAPS.get(map)
}

/// The map that `map` names, or `None` when it was retired.
pub(crate) fn find(map: mln_map) -> Result<Option<Arc<MapObject>>, Error> {
    MAPS.find(map)
}

/// The generations of the map's latest snapshot, which a query or a failed
/// command reports, as do the failure's events.
pub(crate) fn snapshot_generations(map: &::mln_runtime::Map) -> Generations {
    map.snapshot().map_or(Generations::default(), |snapshot| Generations {
        snapshot: snapshot.generation,
        render_update: snapshot.update_generation,
    })
}

/// The generations that a command's completion reports: those it applied
/// at, or for a failure, those of the map's latest snapshot.
pub(crate) fn generations(map: &::mln_runtime::Map, result: &Result<Applied, mln_style::error::Error>) -> Generations {
    match result {
        Ok(applied) => Generations { snapshot: applied.generation, render_update: applied.render_update_generation },
        Err(_) => snapshot_generations(map),
    }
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
        let _discarded = send(&object.map.discarding_results(|error| completion::log_discarded(&error.into())))?;
        return Ok(());
    };
    let sent = send(&object.map)?;
    let map = object.map.clone();
    completion::forward(sent, Some(pending.accept()), move |result| {
        let generations = generations(&map, &result);
        (result.map(drop).map_err(Error::from), generations)
    });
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
    let sent = send(&object.map)?;
    let map = object.map.clone();
    completion::forward(sent, Some(pending.accept()), move |result| {
        let generations = snapshot_generations(&map);
        (result.map(value).map_err(Error::from), generations)
    });
    Ok(())
}

/// The runtime layer's options for a caller's `mln_map_create_options`, and the
/// scale factor they give.
///
/// # Safety
///
/// `options` is null or points to a readable `mln_map_create_options` of the size it
/// declares, whose views are valid.
unsafe fn map_options(options: *const mln_map_create_options) -> Result<(MapOptions, f64), Error> {
    // SAFETY: the caller's contract.
    let options = unsafe { abi::read_sized(options) }?;
    let fields = abi::Fields::new(options.fields, KNOWN_MAP_CREATE_OPTION_FIELDS, "mln_map_create_options.fields")?;
    let event_mask = match fields.get(MLN_MAP_CREATE_OPTION_EVENT_MASK, options.event_mask) {
        None => EventMask::ALL,
        Some(bits) => EventMask::from_bits(bits)
            .ok_or_else(|| Error::invalid_argument("mln_map_create_options.event_mask contains unknown bits"))?,
    };
    let extent = options.initial_extent;
    if extent.width == 0 || extent.height == 0 || !extent.scale_factor.is_finite() || extent.scale_factor <= 0.0 {
        return Err(Error::invalid_argument("initial extent dimensions and scale factor must be positive"));
    }
    let mode = match abi::enum_value(options.map_mode, MLN_MAP_MODE_CONTINUOUS..=MLN_MAP_MODE_TILE, "map_mode")? {
        MLN_MAP_MODE_STATIC => MapMode::Static,
        MLN_MAP_MODE_TILE => MapMode::Tile,
        _ => MapMode::Continuous,
    };
    let mut terrain = TerrainOptions::default();
    if let Some(length) = fields.get(MLN_MAP_CREATE_OPTION_TERRAIN_SKIRT_LENGTH, options.terrain_skirt_length) {
        let range = MLN_TERRAIN_SKIRT_LENGTH_AUTO..=MLN_TERRAIN_SKIRT_LENGTH_NONE;
        terrain.skirt_length = match abi::enum_value(length, range, "terrain_skirt_length")? {
            MLN_TERRAIN_SKIRT_LENGTH_NONE => TerrainSkirtLength::None,
            _ => TerrainSkirtLength::Auto,
        };
    }
    terrain.drape_memory_limit =
        fields.get(MLN_MAP_CREATE_OPTION_TERRAIN_DRAPE_MEMORY_LIMIT, options.terrain_drape_memory_limit);
    // SAFETY: the caller's contract.
    let faces = unsafe { buffer::text(options.fallback_font_faces, "mln_map_create_options.fallback_font_faces") }?;
    let fallback_font_faces = if faces.is_empty() {
        None
    } else {
        // Checked here, so that the call fails rather than the map's
        // creation, and on the parse thread, which has the stack for it.
        let json = faces.to_owned();
        let parsed = parse_thread::run(move || mln_style::parse_fallback_font_faces(&json).map(drop))?;
        parsed.map_err(|error| {
            Error::invalid_argument(format!("mln_map_create_options.fallback_font_faces is invalid: {}", error.message))
        })?;
        Some(faces.to_owned())
    };
    // SAFETY: the caller's contract.
    let language = unsafe { buffer::text(options.text_language, "mln_map_create_options.text_language") }?;
    if !language.is_empty() && !is_language_tag(language) {
        return Err(Error::invalid_argument(format!(
            "mln_map_create_options.text_language {language:?} isn't a BCP 47 language tag"
        )));
    }
    let options = MapOptions {
        map: ::mln_engine::map::MapOptions {
            map_mode: mode,
            size: Size::new(extent.width, extent.height),
            pixel_ratio: extent.scale_factor as f32,
            terrain,
            ..Default::default()
        },
        event_mask,
        fallback_font_faces,
        system_fonts: fields
            .get(MLN_MAP_CREATE_OPTION_SYSTEM_FONTS_ENABLED, options.system_fonts_enabled)
            .unwrap_or(true),
        local_ideographs: fields
            .get(MLN_MAP_CREATE_OPTION_LOCAL_IDEOGRAPHS_ENABLED, options.local_ideographs_enabled)
            .unwrap_or(true),
        text_language: (!language.is_empty()).then(|| language.to_owned()),
        tile_cache_enabled: fields
            .get(MLN_MAP_CREATE_OPTION_TILE_CACHE_ENABLED, options.tile_cache_enabled)
            .unwrap_or(true),
    };
    Ok((options, extent.scale_factor))
}

/// Whether `tag` is spelled as a BCP 47 language tag: subtags of one to
/// eight ASCII letters and digits, joined by hyphens. A POSIX locale, such
/// as `en_US.UTF-8`, isn't.
fn is_language_tag(tag: &str) -> bool {
    tag.split('-').all(|subtag| (1..=8).contains(&subtag.len()) && subtag.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// `mln_runtime_create_map()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_runtime_create_map(
    runtime: mln_runtime,
    options: *const mln_map_create_options,
    out_map: *mut mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let (options, scale_factor) = unsafe { map_options(options) }?;
        // SAFETY: the caller's contract.
        let out_map = unsafe { handles::out_handle(out_map, "out_map") }?;
        let runtime = runtime::resolve(runtime)?;
        // SAFETY: the caller's contract.
        let pending = unsafe { PendingCompletion::new(completion) }?;
        let (handle, created) = {
            // The runtime's events find the map's handle once this lock goes,
            // including the events of its creation.
            let mut handles = runtime.maps.lock();
            let (map, created) = runtime.runtime.create_map(options)?;
            let id = map.id();
            let handle = MAPS.insert(Arc::new(MapObject {
                map,
                handles: Arc::clone(&runtime.maps),
                keep_alive: Arc::clone(&runtime.keep_alive),
                scale_factor,
                wakes: Mutex::new(None),
            }))?;
            handles.insert(id, handle);
            (handle, created)
        };
        // The completion may run before this call returns, and the caller may
        // read the handle there.
        *out_map = handle;
        completion::forward(created, Some(pending.accept()), |result| {
            let generations = match &result {
                Ok(applied) => {
                    Generations { snapshot: applied.generation, render_update: applied.render_update_generation }
                }
                Err(_) => Generations::default(),
            };
            (result.map(drop).map_err(Error::from), generations)
        });
        Ok(())
    })
}

/// `mln_map_release()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_release(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let pending = unsafe { PendingCompletion::new(completion) }?;
        let object = resolve(map)?;
        let id = object.map.id();
        let handles = Arc::clone(&object.handles);
        let keep_alive = Arc::clone(&object.keep_alive);
        let retiring_id = Arc::new(Mutex::new(None));
        let retiring_cb = Arc::clone(&retiring_id);
        object.map.release_then(
            |target_id| {
                if let Some(target_id) = target_id {
                    *retiring_id.lock() = Some(target_id);
                    crate::render_session::mark_retiring(map, target_id);
                } else if let Some(wakes) = object.wakes.lock().as_ref() {
                    crate::render_session::mark_retiring_if_servicing(map, wakes.id);
                }
                let _ = MAPS.remove(map);
            },
            move |result| {
                let target_id = retiring_cb.lock().take();
                if let Some(target_id) = target_id {
                    crate::render_session::clear_retiring(map, target_id);
                }
                handles.lock().remove(&id);
                drop(keep_alive);
                pending.accept().complete(result.map_err(Error::from), Generations::default());
            },
        )?;
        Ok(())
    })
}

/// Releases `map` whatever its state, without waiting, as
/// `mln_handle_dispose()` does. A map that was released or disposed already
/// leaves nothing to do. With `keep_graphics`, any attached target keeps its
/// graphics objects until process exit, for host GC finalizers.
pub(crate) fn dispose(map: mln_map, keep_graphics: bool) -> Result<(), Error> {
    let Some(object) = MAPS.retire(map)? else { return Ok(()) };
    let id = object.map.id();
    let handles = Arc::clone(&object.handles);
    let keep_alive = Arc::clone(&object.keep_alive);
    let retiring_id = Arc::new(Mutex::new(None));
    let retiring_cb = Arc::clone(&retiring_id);
    object.map.dispose_then(
        keep_graphics,
        |target_id| {
            let previous = object.wakes.lock().take();
            if let Some(target_id) = target_id {
                *retiring_id.lock() = Some(target_id);
                crate::render_session::mark_retiring(map, target_id);
            } else if let Some(wakes) = previous {
                crate::render_session::mark_retiring_if_servicing(map, wakes.id);
            }
            let _ = MAPS.remove(map);
        },
        move |_| {
            let target_id = retiring_cb.lock().take();
            if let Some(target_id) = target_id {
                crate::render_session::clear_retiring(map, target_id);
            }
            handles.lock().remove(&id);
            drop(keep_alive);
        },
    )?;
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
            lod_zoom_tolerance: tile.lod_zoom_tolerance,
            lod_zoom_shift: tile.lod_zoom_shift,
        },
        bounds: mln_camera_bounds {
            bounds: mln_lat_lng_bounds {
                southwest: geo::from_lat_lng(area.southwest()),
                northeast: geo::from_lat_lng(area.northeast()),
            },
            unbounded: bounds.bounds.is_none(),
            constrain_mode: camera::from_constrain_mode(bounds.constrain_mode),
            min_zoom: bounds.min_zoom,
            max_zoom: bounds.max_zoom,
            min_pitch: bounds.min_pitch,
            max_pitch: camera::from_pitch_limit(bounds.max_pitch),
            bearing: camera::from_bearing_limit(bounds.bearing),
            globe_pan_mode: camera::from_globe_pan_mode(bounds.globe_pan_mode),
            elasticity: camera::from_camera_elasticity(bounds.elasticity),
        },
        free_camera: mln_free_camera {
            position: mln_vec3 { x, y, z },
            orientation: mln_quaternion { x: qx, y: qy, z: qz, w: qw },
        },
        view: view_converter::from_map_view(&snapshot.view),
        globe_rendering: snapshot.globe_rendering,
        transitions: mln_map_transition_settings {
            easing: {
                let [x1, y1, x2, y2] =
                    snapshot.host_transition.easing.map_or(DEFAULT_STYLE_TRANSITION_EASE, Into::into);
                mln_unit_bezier { x1, y1, x2, y2 }
            },
            enable_placement_transitions: snapshot.host_transition.placement_transitions,
        },
        north_direction: view_converter::from_north_direction(snapshot.north_direction),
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
        let (snapshot, event_mask) = object.map.snapshot_and_event_mask()?;
        let mut snapshot = from_snapshot(&snapshot, event_mask.bits());
        snapshot.view.extent.scale_factor = exact_scale_factor(object.scale_factor, object.map.scale_factor());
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
        let object = resolve(map)?;
        let logical = ::mln_runtime::LogicalExtent::new(Size::new(extent.width, extent.height), extent.scale_factor);
        if let Some(snapshot) = object.map.render_snapshot()?
            && !matches!(
                snapshot.state,
                ::mln_runtime::RenderSessionState::Detached | ::mln_runtime::RenderSessionState::Abandoned
            )
        {
            crate::render_target::physical_size(extent)?;
            // SAFETY: the caller's contract.
            let pending = unsafe { PendingCompletion::optional(completion) }?;
            let map_handle = object.map.clone();
            return crate::render_session::send_then(
                &object.map,
                move |m| m.resize(logical),
                pending,
                move |result| {
                    let generations = generations(&map_handle, &result);
                    (result.map(drop).map_err(Error::from), generations)
                },
            );
        }
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, |m| m.resize(logical)) }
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

/// The settings that a caller's map options change.
///
/// # Safety
///
/// `options` is null or points to a readable struct of the size it declares,
/// whose members that `fields` marks are initialized.
unsafe fn map_settings(options: *const mln_map_options) -> Result<MapSettings, Error> {
    // SAFETY: the caller's contract.
    let raw = unsafe { abi::read_sized_uninit(options) }?;
    let options = raw.as_ptr();
    // SAFETY: `size` and `fields` are initialized in every caller's struct,
    // and each member below is read only when its bit marks it initialized.
    unsafe {
        let fields =
            abi::Fields::new((&raw const (*options).fields).read(), KNOWN_MAP_OPTION_FIELDS, "mln_map_options.fields")?;
        let event_mask = fields
            .read(MLN_MAP_OPTION_EVENT_MASK, &raw const (*options).event_mask)
            .map(|mask| {
                EventMask::from_bits(mask).ok_or_else(|| Error::invalid_argument("event mask contains unknown bits"))
            })
            .transpose()?;
        let transition_easing = fields
            .read(MLN_MAP_OPTION_TRANSITION_EASING, &raw const (*options).transition_easing)
            .map(|easing| abi::unit_bezier(easing, "transition_easing"))
            .transpose()?;
        Ok(MapSettings {
            viewport: camera::viewport_options(fields, options)?,
            tiles: camera::tile_options(fields, options)?,
            bounds: camera::bound_options(fields, options)?,
            event_mask,
            transition_easing,
            placement_transitions: fields
                .read(MLN_MAP_OPTION_ENABLE_PLACEMENT_TRANSITIONS, &raw const (*options).enable_placement_transitions),
        })
    }
}

/// `mln_map_set_options()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_set_options(
    map: mln_map,
    options: *const mln_map_options,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let settings = unsafe { map_settings(options) }?;
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, |map| map.set_settings(&settings)) }
    })
}

/// A caller's JSON document, as `mln_json_document` gives it.
pub(crate) enum JsonDocument {
    /// A URL that holds at least one byte.
    Url(String),
    /// The caller's view of JSON text of at least one byte, which the caller
    /// of [`json_document`] decodes as its function's header says.
    Text(mln_buffer_view),
}

/// The document at `document`, which `name` names.
///
/// # Safety
///
/// `document` is null or points to a readable struct of the size it
/// declares, whose views are valid for [`buffer::text`].
pub(crate) unsafe fn json_document(document: *const mln_json_document, name: &str) -> Result<JsonDocument, Error> {
    if document.is_null() {
        return Err(Error::invalid_argument(format!("{name} must not be null")));
    }
    // SAFETY: the caller's contract.
    let document = unsafe { abi::read_sized(document) }?;
    // SAFETY: each arm reads the member that `kind` names.
    let (view, url) = unsafe {
        match document.kind {
            MLN_JSON_DOCUMENT_KIND_URL => (document.data.url, true),
            MLN_JSON_DOCUMENT_KIND_TEXT => (document.data.text, false),
            _ => return Err(Error::invalid_argument(format!("{name} kind is invalid"))),
        }
    };
    if view.size == 0 {
        let what = if url { "URL" } else { "text" };
        return Err(Error::invalid_argument(format!("{name} {what} must not be empty")));
    }
    if !url {
        return Ok(JsonDocument::Text(view));
    }
    // SAFETY: the caller's contract.
    unsafe { buffer::text(view, name) }.map(|url| JsonDocument::Url(url.to_owned()))
}

/// `mln_map_set_style()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_set_style(
    map: mln_map,
    style: *const mln_json_document,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        match unsafe { json_document(style, "style") }? {
            // SAFETY: the caller's contract.
            JsonDocument::Url(url) => unsafe { command(map, completion, |map| map.set_style_url(url)) },
            JsonDocument::Text(text) => {
                // SAFETY: the caller's contract, for the view and the completion.
                unsafe {
                    let json = buffer::text(text, "style")?;
                    command(map, completion, |map| map.set_style_json(json))
                }
            }
        }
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

/// The state that the JSON object `json` holds, parsed on the parse thread.
fn feature_state(json: &str) -> Result<FeatureState, Error> {
    if json.is_empty() {
        return Err(Error::invalid_argument("feature state must not be empty"));
    }
    let json = json.to_owned();
    parse_thread::run(move || match serde_json::from_str(&json) {
        Ok(serde_json::Value::Object(members)) => Ok(members
            .iter()
            .map(|(key, member)| (key.clone(), mln_style::conversion::json_to_value(member)))
            .collect()),
        Ok(_) => Err(Error::invalid_argument("feature state must be a JSON object")),
        Err(error) => Err(Error::invalid_argument(format!("feature state isn't valid JSON: {error}"))),
    })?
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
        let state = feature_state(unsafe { buffer::text(state, "feature state") }?)?;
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

/// `mln_map_invalidate_expression_functions()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_invalidate_expression_functions(
    map: mln_map,
    function_names: *const mln_buffer_view,
    function_count: usize,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let names = if function_count == 0 {
            Vec::new()
        } else if function_names.is_null() {
            return Err(Error::invalid_argument("function_names must not be null when function_count is nonzero"));
        } else {
            // SAFETY: non-null with `function_count > 0`, and caller's contract.
            let views = unsafe { core::slice::from_raw_parts(function_names, function_count) };
            let mut names = Vec::with_capacity(views.len());
            for view in views {
                // SAFETY: caller's contract.
                let name = unsafe { buffer::text(*view, "function_names") }?;
                if name.is_empty() {
                    return Err(Error::invalid_argument("function_names must not contain an empty name"));
                }
                names.push(name.to_owned());
            }
            names
        };
        // SAFETY: the caller's contract.
        unsafe { command(map, completion, move |map| map.invalidate_expression_functions(names)) }
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::generated::types::{
        MLN_CAMERA_PROJECTION_KIND_OBLIQUE, MLN_MAP_OPTION_CAMERA_PROJECTION, MLN_MAP_OPTION_NORTH_ORIENTATION,
        MLN_MAP_OPTION_PREFETCH_ZOOM_DELTA, MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_OK, mln_camera_projection,
        mln_camera_projection_data, mln_json_document_data, mln_oblique_projection, mln_screen_point,
    };
    use crate::runtime::tests::Waiter;

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    pub(crate) fn options(scale_factor: f64) -> mln_map_create_options {
        // SAFETY: zeros are valid options, which the fields below complete.
        let mut options: mln_map_create_options = unsafe { core::mem::zeroed() };
        options.size = size_of::<mln_map_create_options>() as u32;
        options.initial_extent = mln_logical_extent { width: 64, height: 32, scale_factor };
        options
    }

    pub(crate) fn create_map(runtime: mln_runtime, options: &mln_map_create_options) -> mln_map {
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

    /// A style document of `json`, for `mln_map_set_style()`.
    pub(crate) fn style_text(json: &str) -> mln_json_document {
        mln_json_document {
            size: size_of::<mln_json_document>() as u32,
            kind: MLN_JSON_DOCUMENT_KIND_TEXT,
            data: mln_json_document_data { text: view(json) },
        }
    }

    /// Each terrain option is read only with its bit, and otherwise takes
    /// the map's default.
    #[test]
    fn terrain_options_take_the_defaults_without_their_bits() {
        let read = |options: mln_map_create_options| {
            // SAFETY: local options without views.
            let (options, _) = unsafe { map_options(&raw const options) }.unwrap();
            options.map.terrain
        };
        let garbage = mln_map_create_options { terrain_skirt_length: 9, terrain_drape_memory_limit: 1, ..options(1.0) };
        assert_eq!(read(garbage), TerrainOptions::default());
        let set = mln_map_create_options {
            fields: MLN_MAP_CREATE_OPTION_TERRAIN_SKIRT_LENGTH | MLN_MAP_CREATE_OPTION_TERRAIN_DRAPE_MEMORY_LIMIT,
            terrain_skirt_length: MLN_TERRAIN_SKIRT_LENGTH_NONE,
            terrain_drape_memory_limit: 1 << 20,
            ..options(1.0)
        };
        let expected = TerrainOptions { skirt_length: TerrainSkirtLength::None, drape_memory_limit: Some(1 << 20) };
        assert_eq!(read(set), expected);
    }

    /// The text language is a BCP 47 tag, or none when it's empty.
    #[test]
    fn the_text_language_is_a_language_tag() {
        let read = |language: &str| {
            let options = mln_map_create_options { text_language: view(language), ..options(1.0) };
            // SAFETY: `language` outlives the call.
            unsafe { map_options(&raw const options) }.map(|(options, _)| options.text_language)
        };
        for (language, expected) in
            [("", Some(None)), ("sr", Some(Some("sr"))), ("zh-Hant-TW", Some(Some("zh-Hant-TW")))]
        {
            assert_eq!(read(language).ok(), expected.map(|tag| tag.map(str::to_owned)), "{language:?}");
        }
        for language in ["en_US.UTF-8", "sr-", "-sr", "sr Latn", "toolongsubtag"] {
            let error = read(language).expect_err(language);
            assert_eq!(error.status(), MLN_STATUS_INVALID_ARGUMENT, "{language:?}");
        }
    }

    /// System fonts and local ideographs are on unless their bit is set
    /// with the setting off.
    #[test]
    fn font_settings_are_on_unless_the_options_turn_them_off() {
        type Setting = (u32, fn(&mut mln_map_create_options), fn(&MapOptions) -> bool);
        let settings: [Setting; 2] = [
            (
                MLN_MAP_CREATE_OPTION_SYSTEM_FONTS_ENABLED,
                |options| options.system_fonts_enabled = true,
                |options| options.system_fonts,
            ),
            (
                MLN_MAP_CREATE_OPTION_LOCAL_IDEOGRAPHS_ENABLED,
                |options| options.local_ideographs_enabled = true,
                |options| options.local_ideographs,
            ),
        ];
        let read = |options: mln_map_create_options, setting: fn(&MapOptions) -> bool| {
            // SAFETY: local options without views.
            let (options, _) = unsafe { map_options(&raw const options) }.unwrap();
            setting(&options)
        };
        for (bit, enable, setting) in settings {
            assert!(read(options(1.0), setting), "{bit:#x}");
            let mut off = mln_map_create_options { fields: bit, ..options(1.0) };
            assert!(!read(off, setting), "{bit:#x}");
            enable(&mut off);
            assert!(read(off, setting), "{bit:#x}");
        }
    }

    fn settings_options(fields: u32) -> mln_map_options {
        // SAFETY: zeros are valid map options.
        mln_map_options { size: size_of::<mln_map_options>() as u32, fields, ..unsafe { core::mem::zeroed() } }
    }

    #[test]
    fn map_options_check_only_the_settings_they_set() {
        let mut unread = settings_options(0);
        unread.event_mask = u64::MAX;
        unread.transition_easing.x1 = 2.0;
        unread.camera_projection = mln_camera_projection {
            kind: MLN_CAMERA_PROJECTION_KIND_OBLIQUE,
            data: mln_camera_projection_data {
                oblique: mln_oblique_projection { height_offset: mln_screen_point { x: f64::NAN, y: 0.0 } },
            },
        };
        // SAFETY: a local struct whose members are all initialized.
        assert_eq!(unsafe { map_settings(&raw const unread) }.unwrap(), MapSettings::default());

        let cases: [(_, fn(&mut mln_map_options), _); 6] = [
            (MLN_MAP_OPTION_EVENT_MASK, |o| o.event_mask = 1 << 31, "event mask contains unknown bits"),
            (MLN_MAP_OPTION_TRANSITION_EASING, |o| o.transition_easing.x2 = 1.5, "transition_easing"),
            (
                MLN_MAP_OPTION_CAMERA_PROJECTION,
                |o| {
                    o.camera_projection = mln_camera_projection {
                        kind: MLN_CAMERA_PROJECTION_KIND_OBLIQUE,
                        data: mln_camera_projection_data {
                            oblique: mln_oblique_projection { height_offset: mln_screen_point { x: f64::NAN, y: 0.0 } },
                        },
                    };
                },
                "height_offset must be finite",
            ),
            (MLN_MAP_OPTION_PREFETCH_ZOOM_DELTA, |o| o.prefetch_zoom_delta = 256, "at most 255"),
            (MLN_MAP_OPTION_NORTH_ORIENTATION, |o| o.north_orientation = 9, "is invalid"),
            (1 << 31, |_| {}, "unknown bits"),
        ];
        for (fields, edit, expected) in cases {
            let mut options = settings_options(fields);
            edit(&mut options);
            // SAFETY: a local struct whose members are all initialized.
            let message = unsafe { map_settings(&raw const options) }.unwrap_err().message().to_owned();
            assert!(message.contains(expected), "{message}");
        }

        let mut transitions =
            settings_options(MLN_MAP_OPTION_TRANSITION_EASING | MLN_MAP_OPTION_ENABLE_PLACEMENT_TRANSITIONS);
        transitions.transition_easing = mln_unit_bezier { x1: 0.0, y1: 0.0, x2: 0.25, y2: 1.0 };
        // SAFETY: a local struct whose members are all initialized.
        let settings = unsafe { map_settings(&raw const transitions) }.unwrap();
        assert_eq!(settings.transition_easing.map(<[f64; 4]>::from), Some([0.0, 0.0, 0.25, 1.0]));
        assert_eq!(settings.placement_transitions, Some(false));
    }
}
