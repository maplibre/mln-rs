//! `map.h`: the handles of maps, and the helpers of the exports that send a
//! map's commands and queries by hand. The binding surface's exports
//! (`exports::map`, `exports::camera`) implement the rest.

use ::mln_runtime::Applied;
use mln_ffi_runtime::api::map::{Camera, LatLng, Map, MapView};

use crate::completion::{self, CompletionValue, PendingCompletion, Plain};
use crate::error::Error;
use crate::generated::types::{
    mln_camera, mln_completion, mln_edge_insets, mln_lat_lng, mln_logical_extent, mln_map, mln_map_update,
    mln_map_view, mln_map_viewport, mln_projection_definition, mln_projection_mode,
};
use crate::handles::{self, CObject, HandleKind, HandleTable};

/// The scale factor that the caller gave for one that the runtime reports:
/// the map's first, `initial`, which the runtime keeps at single precision,
/// or one that a session's resize gave the runtime as it is.
pub(crate) fn exact_scale_factor(initial: f64, reported: f64) -> f64 {
    mln_ffi_runtime::map::exact_scale_factor(initial, reported)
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

/// The `mln_map_view` of a map's view, for the exports that report one by
/// hand.
pub(crate) fn from_map_view(view: &::mln_engine::camera::MapView) -> mln_map_view {
    let view = MapView::from(view);
    let Camera {
        center: LatLng { latitude, longitude },
        center_altitude,
        padding,
        zoom,
        bearing,
        pitch,
        roll,
        field_of_view,
    } = view.camera;
    let insets = |insets: mln_ffi_runtime::api::map::EdgeInsets| mln_edge_insets {
        top: insets.top,
        left: insets.left,
        bottom: insets.bottom,
        right: insets.right,
    };
    mln_map_view {
        size: size_of::<mln_map_view>() as u32,
        camera: mln_camera {
            center: mln_lat_lng { latitude, longitude },
            center_altitude,
            padding: insets(padding),
            zoom,
            bearing,
            pitch,
            roll,
            field_of_view,
        },
        extent: mln_logical_extent {
            width: view.extent.width,
            height: view.extent.height,
            scale_factor: view.extent.scale_factor,
        },
        projection_mode: mln_projection_mode {
            axonometric: view.projection_mode.axonometric,
            x_skew: view.projection_mode.x_skew,
            y_skew: view.projection_mode.y_skew,
        },
        viewport: mln_map_viewport {
            north_orientation: enumeration(view.viewport.north_orientation),
            constrain_mode: enumeration(view.viewport.constrain_mode),
            frustum_offset: insets(view.viewport.frustum_offset),
            center_clamped_to_ground: view.viewport.center_clamped_to_ground,
            globe_free_bearing: view.viewport.globe_free_bearing,
        },
        projection: mln_projection_definition {
            from: enumeration(view.projection.from),
            to: enumeration(view.projection.to),
            transition: view.projection.transition,
        },
    }
}

/// The C value of an enumeration of the binding surface.
fn enumeration<T: mln_ffi_runtime::vocab::Enumeration>(value: T) -> u32 {
    value.value()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::exports::map::{mln_map_release, mln_runtime_create_map};
    use crate::generated::types::{MLN_STATUS_OK, mln_buffer_view, mln_diagnostic, mln_map_options, mln_runtime};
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
