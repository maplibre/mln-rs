//! `plugin_source.h`'s tile requests: the handles through which a plugin
//! source answers the tile fetches it gets.

use mln_ffi_runtime::api::plugin_source::TileRequest;

use crate::error::Error;
use crate::handles::{self, CObject, HandleKind, HandleTable};

static REQUESTS: HandleTable<TileRequest> = HandleTable::new(HandleKind::TileRequest);

impl CObject for TileRequest {
    type Entry = Self;

    fn table() -> &'static HandleTable<Self> {
        &REQUESTS
    }

    fn object(entry: &Self) -> Self {
        entry.clone()
    }

    fn adopt(request: Self) -> Self {
        request
    }
}

/// Ends `handle`, which fails its tile load if no answer came first.
pub(crate) fn release(handle: u64) -> Result<(), Error> {
    handles::remove::<TileRequest>(handle).map(drop)
}

#[cfg(test)]
mod tests {
    use core::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use parking_lot::{Condvar, Mutex};

    use crate::delivery::{mln_delivery_queue_create, mln_delivery_queue_dispatch, mln_delivery_queue_release};
    use crate::exports::map::mln_map_set_style_json;
    use crate::exports::plugin_source::{
        mln_map_clear_source_tiles, mln_map_invalidate_source_region, mln_map_invalidate_source_tile,
        mln_registry_builder_register_source_type, mln_tile_request_deliver, mln_tile_request_release,
    };
    use crate::exports::registry::{
        mln_registry_builder_build, mln_registry_builder_create, mln_registry_builder_register_builtins,
        mln_registry_builder_release, mln_registry_release,
    };
    use crate::exports::render_session::mln_map_attach;
    use crate::exports::runtime::mln_runtime_create;
    use crate::generated::types::{
        MLN_FRAME_DEMAND_FLAG_FORCE, MLN_FRAME_DEMAND_FLAG_WAIT_FOR_UPDATE, MLN_PLUGIN_SOURCE_KIND_GEOMETRY,
        MLN_PLUGIN_SOURCE_KIND_RASTER, MLN_PLUGIN_SOURCE_TYPE_OPTION_TILE_SIZE, MLN_PLUGIN_TILE_RESPONSE_KIND_EMPTY,
        MLN_PLUGIN_TILE_RESPONSE_KIND_ENCODED_IMAGE, MLN_PLUGIN_TILE_RESPONSE_KIND_ERROR,
        MLN_PLUGIN_TILE_RESPONSE_KIND_GEO_JSON, MLN_PLUGIN_TILE_RESPONSE_KIND_MISSING,
        MLN_PLUGIN_TILE_RESPONSE_KIND_MLT, MLN_PLUGIN_TILE_RESPONSE_KIND_MVT, MLN_PLUGIN_TILE_TIMES_EXPIRES_UNIX_MS,
        MLN_PLUGIN_TILE_TIMES_MODIFIED_UNIX_MS, MLN_RENDER_RESULT_RENDERED, MLN_STATUS_INVALID_STATE, MLN_STATUS_OK,
        mln_buffer_view, mln_canonical_tile_id, mln_delivery_queue_options, mln_diagnostic, mln_lat_lng,
        mln_lat_lng_bounds, mln_map, mln_plugin_source_handler, mln_plugin_source_kind, mln_plugin_source_kind_options,
        mln_plugin_source_type_options, mln_plugin_tile_bytes, mln_plugin_tile_error, mln_plugin_tile_fetch_info,
        mln_plugin_tile_json, mln_plugin_tile_response, mln_plugin_tile_response_data, mln_plugin_tile_times,
        mln_registry, mln_render_session, mln_runtime, mln_runtime_options, mln_status, mln_tile_request,
    };
    use crate::handles;
    use crate::map::tests::{create_map, options as map_options, release_map};
    use crate::render_session::tests::{
        attach_options, demand, offscreen_target, read_pixel, release_session, wait_for_result,
    };
    use crate::runtime::tests::{Waiter, release as release_runtime};

    const NO_DIAG: *mut mln_diagnostic = core::ptr::null_mut();

    fn bv(s: &str) -> mln_buffer_view {
        mln_buffer_view { data: s.as_ptr().cast(), size: s.len() }
    }

    fn zeroed<T>() -> T {
        // SAFETY: all plugin C descriptor structs are plain-old-data.
        unsafe { core::mem::zeroed() }
    }

    /// A source kind without kind-specific defaults.
    fn source_kind(kind: mln_plugin_source_kind) -> mln_plugin_source_kind_options {
        mln_plugin_source_kind_options { kind, data: zeroed() }
    }

    unsafe fn deliver_response(request: mln_tile_request, response: mln_plugin_tile_response) -> mln_status {
        // SAFETY: caller upholds handle validity.
        unsafe { mln_tile_request_deliver(request, &raw const response, NO_DIAG) }
    }

    fn tile_response_geojson(json: &str, times: mln_plugin_tile_times) -> mln_plugin_tile_response {
        mln_plugin_tile_response {
            size: size_of::<mln_plugin_tile_response>() as u32,
            kind: MLN_PLUGIN_TILE_RESPONSE_KIND_GEO_JSON,
            data: mln_plugin_tile_response_data { geo_json: mln_plugin_tile_json { json: bv(json), times } },
        }
    }

    fn tile_response_mvt(bytes: &[u8], times: mln_plugin_tile_times) -> mln_plugin_tile_response {
        mln_plugin_tile_response {
            size: size_of::<mln_plugin_tile_response>() as u32,
            kind: MLN_PLUGIN_TILE_RESPONSE_KIND_MVT,
            data: mln_plugin_tile_response_data {
                mvt: mln_plugin_tile_bytes { bytes: bytes.as_ptr(), bytes_size: bytes.len(), times },
            },
        }
    }

    fn tile_response_mlt(bytes: &[u8], times: mln_plugin_tile_times) -> mln_plugin_tile_response {
        mln_plugin_tile_response {
            size: size_of::<mln_plugin_tile_response>() as u32,
            kind: MLN_PLUGIN_TILE_RESPONSE_KIND_MLT,
            data: mln_plugin_tile_response_data {
                mlt: mln_plugin_tile_bytes { bytes: bytes.as_ptr(), bytes_size: bytes.len(), times },
            },
        }
    }

    fn tile_response_encoded_image(bytes: &[u8], times: mln_plugin_tile_times) -> mln_plugin_tile_response {
        mln_plugin_tile_response {
            size: size_of::<mln_plugin_tile_response>() as u32,
            kind: MLN_PLUGIN_TILE_RESPONSE_KIND_ENCODED_IMAGE,
            data: mln_plugin_tile_response_data {
                encoded_image: mln_plugin_tile_bytes { bytes: bytes.as_ptr(), bytes_size: bytes.len(), times },
            },
        }
    }

    fn tile_response_empty(times: mln_plugin_tile_times) -> mln_plugin_tile_response {
        mln_plugin_tile_response {
            size: size_of::<mln_plugin_tile_response>() as u32,
            kind: MLN_PLUGIN_TILE_RESPONSE_KIND_EMPTY,
            data: mln_plugin_tile_response_data { empty: times },
        }
    }

    fn tile_response_missing() -> mln_plugin_tile_response {
        mln_plugin_tile_response {
            size: size_of::<mln_plugin_tile_response>() as u32,
            kind: MLN_PLUGIN_TILE_RESPONSE_KIND_MISSING,
            data: zeroed(),
        }
    }

    fn tile_response_error(message: &str, retrying: bool) -> mln_plugin_tile_response {
        mln_plugin_tile_response {
            size: size_of::<mln_plugin_tile_response>() as u32,
            kind: MLN_PLUGIN_TILE_RESPONSE_KIND_ERROR,
            data: mln_plugin_tile_response_data { error: mln_plugin_tile_error { message: bv(message), retrying } },
        }
    }

    /// Renders the map's updates until the first pixel of the session's
    /// `size`-pixel-wide texture is `color`, however many frames that takes: while
    /// a style's transitions run, each frame is an update of its own, whether or
    /// not a tile's answer has arrived.
    fn render_until_pixel(session: mln_render_session, token: &mut u64, size: u32, color: [u8; 4]) {
        while read_pixel(session) != (MLN_STATUS_OK, Some((size, size, color))) {
            *token += 1;
            assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_WAIT_FOR_UPDATE, *token), MLN_STATUS_OK);
            let _ = wait_for_result(session);
        }
    }

    /// Counts a source type's `release_user_data` calls. Without a delivery
    /// queue, a library thread makes the call once the last work of the type's
    /// sources ends, which can be after the call that released the type's last
    /// owner returns, so a test waits for it.
    #[derive(Default)]
    struct Releases {
        count: Mutex<usize>,
        changed: Condvar,
    }

    impl Releases {
        fn add(&self) {
            *self.count.lock() += 1;
            self.changed.notify_all();
        }

        /// Waits for the first release and returns how many there were.
        fn wait(&self) -> usize {
            let mut count = self.count.lock();
            self.changed.wait_while(&mut count, |count| *count == 0);
            *count
        }
    }

    fn create_runtime_with_registry(registry: mln_registry) -> mln_runtime {
        let opts = mln_runtime_options { size: size_of::<mln_runtime_options>() as u32, registry, ..zeroed() };
        let mut runtime = handles::NULL;
        // SAFETY: local options and out-handle.
        assert_eq!(unsafe { mln_runtime_create(&raw const opts, &raw mut runtime, NO_DIAG) }, MLN_STATUS_OK);
        runtime
    }

    fn attach_offscreen(map: mln_map, width: u32, height: u32) -> mln_render_session {
        let target = offscreen_target(width, height);
        let opts = attach_options();
        let mut session = handles::NULL;
        let attached = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe {
            mln_map_attach(
                map,
                &raw const target,
                0,
                &raw const opts,
                &raw mut session,
                &raw const attached.descriptor,
                NO_DIAG,
            )
        };
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
        session
    }

    unsafe extern "C" fn dummy_source_fetch(
        _ud: *mut c_void,
        _info: *const mln_plugin_tile_fetch_info,
        request: mln_tile_request,
    ) {
        mln_tile_request_release(request);
    }

    unsafe extern "C" fn count_release_user_data(ud: *mut c_void) {
        // SAFETY: caller passes `&AtomicUsize`.
        unsafe {
            (*ud.cast::<AtomicUsize>()).fetch_add(1, Ordering::SeqCst);
        }
    }

    // ---------------------------------------------------------------------------
    // 6. Delivery queue + MVT/empty/missing/fail + invalidation commands
    // ---------------------------------------------------------------------------

    // One MVT tile holding layer "points" with one point feature at the center.
    const MVT_POINT_TILE: &[u8] = &[
        0x1a, 0x1a, 0x78, 0x02, 0x0a, 0x06, b'p', b'o', b'i', b'n', b't', b's', 0x12, 0x0b, 0x08, 0x01, 0x18, 0x01,
        0x22, 0x05, 0x09, 0x80, 0x20, 0x80, 0x20, 0x28, 0x80, 0x20,
    ];

    struct QueuedSourceState {
        pending: Mutex<Vec<(mln_canonical_tile_id, mln_tile_request)>>,
        releases: AtomicUsize,
    }

    unsafe extern "C" fn queued_fetch(
        ud: *mut c_void,
        info: *const mln_plugin_tile_fetch_info,
        request: mln_tile_request,
    ) {
        // SAFETY: `ud` is `&QueuedSourceState`, `info` is valid for this call.
        unsafe {
            let state = &*ud.cast::<QueuedSourceState>();
            state.pending.lock().push(((*info).tile_id, request));
        }
    }

    unsafe extern "C" fn queued_release(ud: *mut c_void) {
        // SAFETY: `ud` is `&QueuedSourceState`.
        unsafe {
            (*ud.cast::<QueuedSourceState>()).releases.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn plugin_source_delivery_queue_formats_and_invalidation() {
        let state: &'static QueuedSourceState =
            Box::leak(Box::new(QueuedSourceState { pending: Mutex::new(Vec::new()), releases: AtomicUsize::new(0) }));

        let mut queue = handles::NULL;
        let queue_opts =
            mln_delivery_queue_options { size: size_of::<mln_delivery_queue_options>() as u32, ..zeroed() };
        let (mut builder, mut reg) = (handles::NULL, handles::NULL);
        // SAFETY: local handles and descriptors.
        unsafe {
            assert_eq!(mln_delivery_queue_create(&raw const queue_opts, &raw mut queue, NO_DIAG), MLN_STATUS_OK);
            assert_eq!(mln_registry_builder_create(&raw mut builder, NO_DIAG), MLN_STATUS_OK);
            assert_eq!(mln_registry_builder_register_builtins(builder, NO_DIAG), MLN_STATUS_OK);
            let opts = mln_plugin_source_type_options {
                size: size_of::<mln_plugin_source_type_options>() as u32,
                name: bv("test.queued-source"),
                kind: source_kind(MLN_PLUGIN_SOURCE_KIND_GEOMETRY),
                ..zeroed()
            };
            let handler = mln_plugin_source_handler {
                size: size_of::<mln_plugin_source_handler>() as u32,
                callback: Some(queued_fetch),
                user_data: core::ptr::from_ref(state).cast_mut().cast(),
                release_user_data: Some(queued_release),
                queue,
            };
            assert_eq!(
                mln_registry_builder_register_source_type(builder, &raw const opts, &raw const handler, NO_DIAG),
                MLN_STATUS_OK
            );
            assert_eq!(mln_registry_builder_build(builder, &raw mut reg, NO_DIAG), MLN_STATUS_OK);
            mln_registry_builder_release(builder);
        }

        let runtime = create_runtime_with_registry(reg);
        let map = create_map(runtime, &map_options(1.0));
        let style = r#"{
            "version": 8,
            "sources": { "qs": { "type": "test.queued-source" } },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "black" } },
                { "id": "dots", "type": "circle", "source": "qs", "source-layer": "points", "paint": { "circle-radius": 32, "circle-color": "rgb(0, 255, 0)" } }
            ]
        }"#;
        let styled = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe { mln_map_set_style_json(map, bv(style), &raw const styled.descriptor, NO_DIAG) };
        assert_eq!((status, styled.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

        let session = attach_offscreen(map, 32, 32);
        let mut token = 1u64;
        assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, token), MLN_STATUS_OK);
        assert_eq!(wait_for_result(session).disposition, MLN_RENDER_RESULT_RENDERED);

        // Fetch callback must NOT have run before dispatching the delivery queue!
        assert!(state.pending.lock().is_empty(), "queued fetch must wait for dispatch");
        while state.pending.lock().is_empty() {
            // SAFETY: live queue handle.
            assert_eq!(unsafe { mln_delivery_queue_dispatch(queue, NO_DIAG) }, MLN_STATUS_OK);
            if state.pending.lock().is_empty() {
                std::thread::yield_now();
            }
        }

        // 1. Answer first request with error, then invalidate tile to trigger refetch.
        let (tile_id, req1) = state.pending.lock().remove(0);
        // SAFETY: live request handle.
        assert_eq!(unsafe { deliver_response(req1, tile_response_error("temporary", false)) }, MLN_STATUS_OK);
        // Consumes=always: calling again returns INVALID_STATE.
        // SAFETY: consumed handle.
        assert_eq!(unsafe { deliver_response(req1, tile_response_missing()) }, MLN_STATUS_INVALID_STATE);

        let inv = Waiter::new();
        // SAFETY: local arguments.
        let status =
            unsafe { mln_map_invalidate_source_tile(map, bv("qs"), tile_id, &raw const inv.descriptor, NO_DIAG) };
        assert_eq!((status, inv.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

        // Pump frame & dispatch until refetch arrives.
        token += 1;
        assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, token), MLN_STATUS_OK);
        let _ = wait_for_result(session);
        while state.pending.lock().is_empty() {
            // SAFETY: live queue handle.
            assert_eq!(unsafe { mln_delivery_queue_dispatch(queue, NO_DIAG) }, MLN_STATUS_OK);
            if state.pending.lock().is_empty() {
                std::thread::yield_now();
            }
        }

        // 2. Answer with empty, then invalidate region to trigger refetch.
        let (_, req2) = state.pending.lock().remove(0);
        // SAFETY: live request handle.
        assert_eq!(unsafe { deliver_response(req2, tile_response_empty(zeroed())) }, MLN_STATUS_OK);

        let region = mln_lat_lng_bounds {
            southwest: mln_lat_lng { latitude: -10.0, longitude: -10.0 },
            northeast: mln_lat_lng { latitude: 10.0, longitude: 10.0 },
        };
        let inv_region = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe {
            mln_map_invalidate_source_region(map, bv("qs"), region, &raw const inv_region.descriptor, NO_DIAG)
        };
        assert_eq!((status, inv_region.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

        token += 1;
        assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, token), MLN_STATUS_OK);
        let _ = wait_for_result(session);
        while state.pending.lock().is_empty() {
            // SAFETY: live queue handle.
            assert_eq!(unsafe { mln_delivery_queue_dispatch(queue, NO_DIAG) }, MLN_STATUS_OK);
            if state.pending.lock().is_empty() {
                std::thread::yield_now();
            }
        }

        // 3. Answer with MVT point tile + tile times; verify circle renders green.
        let (_, req3) = state.pending.lock().remove(0);
        let times = mln_plugin_tile_times {
            fields: MLN_PLUGIN_TILE_TIMES_MODIFIED_UNIX_MS | MLN_PLUGIN_TILE_TIMES_EXPIRES_UNIX_MS,
            modified_unix_ms: 1_700_000_000_000,
            expires_unix_ms: 1_800_000_000_000,
        };
        // SAFETY: live request handle and static MVT bytes.
        assert_eq!(unsafe { deliver_response(req3, tile_response_mvt(MVT_POINT_TILE, times)) }, MLN_STATUS_OK);

        render_until_pixel(session, &mut token, 32, [0, 255, 0, 255]);

        // 4. Clear source tiles -> refetches again; exercise MLT delivery with empty bytes.
        let cleared = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe { mln_map_clear_source_tiles(map, bv("qs"), &raw const cleared.descriptor, NO_DIAG) };
        assert_eq!((status, cleared.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

        token += 1;
        assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, token), MLN_STATUS_OK);
        let _ = wait_for_result(session);
        while state.pending.lock().is_empty() {
            // SAFETY: live queue handle.
            assert_eq!(unsafe { mln_delivery_queue_dispatch(queue, NO_DIAG) }, MLN_STATUS_OK);
            if state.pending.lock().is_empty() {
                std::thread::yield_now();
            }
        }
        let (_, req4) = state.pending.lock().remove(0);
        // SAFETY: live request handle.
        assert_eq!(unsafe { deliver_response(req4, tile_response_mlt(b"", zeroed())) }, MLN_STATUS_OK);

        // Tear down everything and dispatch the queue to observe `release_user_data`.
        for (_, leftover) in state.pending.lock().drain(..) {
            mln_tile_request_release(leftover);
        }
        release_session(session);
        release_map(map);
        release_runtime(runtime);
        // SAFETY: live handle.
        mln_registry_release(reg);
        // Drain the queued release_user_data.
        while state.releases.load(Ordering::SeqCst) == 0 {
            // SAFETY: live queue handle.
            assert_eq!(unsafe { mln_delivery_queue_dispatch(queue, NO_DIAG) }, MLN_STATUS_OK);
            if state.releases.load(Ordering::SeqCst) == 0 {
                std::thread::yield_now();
            }
        }
        assert_eq!(state.releases.load(Ordering::SeqCst), 1, "release_user_data must run once on the delivery queue");
        mln_delivery_queue_release(queue);
    }

    // ---------------------------------------------------------------------------
    // 7. Raster plugin source delivering an encoded PNG image
    // ---------------------------------------------------------------------------

    // Valid 1x1 opaque green RGBA PNG (0, 255, 0, 255).
    const GREEN_PNG_1X1: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 31, 21,
        196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 96, 248, 207, 240, 31, 0, 4, 1, 1, 255, 113, 235, 71, 229,
        0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    struct RasterSourceState {
        fetches: AtomicUsize,
        releases: Releases,
    }

    unsafe extern "C" fn raster_source_fetch(
        ud: *mut c_void,
        _info: *const mln_plugin_tile_fetch_info,
        request: mln_tile_request,
    ) {
        // SAFETY: `ud` is `&RasterSourceState`.
        unsafe {
            (*ud.cast::<RasterSourceState>()).fetches.fetch_add(1, Ordering::SeqCst);
            let _ = deliver_response(request, tile_response_encoded_image(GREEN_PNG_1X1, zeroed()));
        }
    }

    unsafe extern "C" fn raster_source_release(ud: *mut c_void) {
        // SAFETY: `ud` is `&RasterSourceState`.
        unsafe {
            (*ud.cast::<RasterSourceState>()).releases.add();
        }
    }

    #[test]
    fn plugin_source_raster_delivers_encoded_image() {
        let state: &'static RasterSourceState =
            Box::leak(Box::new(RasterSourceState { fetches: AtomicUsize::new(0), releases: Releases::default() }));

        let (mut builder, mut reg) = (handles::NULL, handles::NULL);
        // SAFETY: local handles and descriptors.
        unsafe {
            assert_eq!(mln_registry_builder_create(&raw mut builder, NO_DIAG), MLN_STATUS_OK);
            assert_eq!(mln_registry_builder_register_builtins(builder, NO_DIAG), MLN_STATUS_OK);
            let opts = mln_plugin_source_type_options {
                size: size_of::<mln_plugin_source_type_options>() as u32,
                fields: MLN_PLUGIN_SOURCE_TYPE_OPTION_TILE_SIZE,
                name: bv("test.raster-plugin"),
                kind: source_kind(MLN_PLUGIN_SOURCE_KIND_RASTER),
                tile_size: 256,
                ..zeroed()
            };
            let handler = mln_plugin_source_handler {
                size: size_of::<mln_plugin_source_handler>() as u32,
                callback: Some(raster_source_fetch),
                user_data: core::ptr::from_ref(state).cast_mut().cast(),
                release_user_data: Some(raster_source_release),
                queue: handles::NULL,
            };
            assert_eq!(
                mln_registry_builder_register_source_type(builder, &raw const opts, &raw const handler, NO_DIAG),
                MLN_STATUS_OK
            );
            assert_eq!(mln_registry_builder_build(builder, &raw mut reg, NO_DIAG), MLN_STATUS_OK);
            mln_registry_builder_release(builder);
        }

        let runtime = create_runtime_with_registry(reg);
        let map = create_map(runtime, &map_options(1.0));
        let style = r#"{
            "version": 8,
            "sources": { "rs": { "type": "test.raster-plugin" } },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "red" } },
                { "id": "ras", "type": "raster", "source": "rs" }
            ]
        }"#;
        let styled = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe { mln_map_set_style_json(map, bv(style), &raw const styled.descriptor, NO_DIAG) };
        assert_eq!((status, styled.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

        let session = attach_offscreen(map, 16, 16);
        let mut token = 1u64;
        assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, token), MLN_STATUS_OK);
        assert_eq!(wait_for_result(session).disposition, MLN_RENDER_RESULT_RENDERED);

        render_until_pixel(session, &mut token, 16, [0, 255, 0, 255]);
        assert!(state.fetches.load(Ordering::SeqCst) >= 1);

        release_session(session);
        release_map(map);
        release_runtime(runtime);
        // SAFETY: live handle.
        mln_registry_release(reg);
        assert_eq!(state.releases.wait(), 1);
    }

    // ---------------------------------------------------------------------------
    // 8. Restyling a plugin source with changed custom JSON properties
    // ---------------------------------------------------------------------------

    unsafe extern "C" fn custom_json_fetch(
        _ud: *mut c_void,
        info: *const mln_plugin_tile_fetch_info,
        request: mln_tile_request,
    ) {
        // SAFETY: `info` is valid for this call.
        unsafe {
            let info = &*info;
            let opts = if !info.options_json.data.is_null() && info.options_json.size > 0 {
                core::str::from_utf8(core::slice::from_raw_parts(
                    info.options_json.data.cast::<u8>(),
                    info.options_json.size,
                ))
                .unwrap_or("")
            } else {
                ""
            };
            let color = if opts.contains("\"green\"") { "green" } else { "blue" };
            let geojson = format!(
                r#"{{"type":"FeatureCollection","features":[{{"type":"Feature","geometry":{{"type":"Point","coordinates":[0,0]}},"properties":{{"color":"{color}"}}}}]}}"#
            );
            let _ = deliver_response(request, tile_response_geojson(&geojson, zeroed()));
        }
    }

    #[test]
    fn plugin_source_restyle_with_changed_custom_json_clears_tiles_and_updates_options() {
        let (mut builder, mut reg) = (handles::NULL, handles::NULL);
        // SAFETY: local handles and descriptors.
        unsafe {
            assert_eq!(mln_registry_builder_create(&raw mut builder, NO_DIAG), MLN_STATUS_OK);
            assert_eq!(mln_registry_builder_register_builtins(builder, NO_DIAG), MLN_STATUS_OK);
            let opts = mln_plugin_source_type_options {
                size: size_of::<mln_plugin_source_type_options>() as u32,
                name: bv("test.custom-json-source"),
                kind: source_kind(MLN_PLUGIN_SOURCE_KIND_GEOMETRY),
                ..zeroed()
            };
            let handler = mln_plugin_source_handler {
                size: size_of::<mln_plugin_source_handler>() as u32,
                callback: Some(custom_json_fetch),
                ..zeroed()
            };
            assert_eq!(
                mln_registry_builder_register_source_type(builder, &raw const opts, &raw const handler, NO_DIAG),
                MLN_STATUS_OK
            );
            assert_eq!(mln_registry_builder_build(builder, &raw mut reg, NO_DIAG), MLN_STATUS_OK);
            mln_registry_builder_release(builder);
        }

        let runtime = create_runtime_with_registry(reg);
        let map = create_map(runtime, &map_options(1.0));
        let style_for = |tag: &str| {
            format!(
                r#"{{
                    "version": 8,
                    "sources": {{ "s": {{ "type": "test.custom-json-source", "color_tag": "{tag}" }} }},
                    "layers": [
                        {{ "id": "bg", "type": "background", "paint": {{ "background-color": "black" }} }},
                        {{
                            "id": "dots",
                            "type": "circle",
                            "source": "s",
                            "paint": {{
                                "circle-radius": 32,
                                "circle-color": ["match", ["get", "color"], "green", "rgb(0, 255, 0)", "rgb(0, 0, 255)"]
                            }}
                        }}
                    ]
                }}"#
            )
        };

        let styled1 = Waiter::new();
        let s1 = style_for("blue");
        // SAFETY: local arguments.
        let status = unsafe { mln_map_set_style_json(map, bv(&s1), &raw const styled1.descriptor, NO_DIAG) };
        assert_eq!((status, styled1.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

        let session = attach_offscreen(map, 16, 16);
        let mut token = 1u64;
        assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, token), MLN_STATUS_OK);
        assert_eq!(wait_for_result(session).disposition, MLN_RENDER_RESULT_RENDERED);
        render_until_pixel(session, &mut token, 16, [0, 0, 255, 255]);

        // Restyle with the exact same source ID and standard options, changing ONLY
        // the custom JSON field `"color_tag"`.
        let styled2 = Waiter::new();
        let s2 = style_for("green");
        // SAFETY: local arguments.
        let status = unsafe { mln_map_set_style_json(map, bv(&s2), &raw const styled2.descriptor, NO_DIAG) };
        assert_eq!((status, styled2.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

        token += 1;
        assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, token), MLN_STATUS_OK);
        let _ = wait_for_result(session);
        render_until_pixel(session, &mut token, 16, [0, 255, 0, 255]);

        release_session(session);
        release_map(map);
        release_runtime(runtime);
        // SAFETY: live handle.
        mln_registry_release(reg);
    }

    #[test]
    fn extract_registry_retains_source_callbacks_after_handle_release() {
        let releases = AtomicUsize::new(0);
        let (mut builder, mut reg) = (handles::NULL, handles::NULL);
        // SAFETY: local handles and descriptors.
        unsafe {
            assert_eq!(mln_registry_builder_create(&raw mut builder, NO_DIAG), MLN_STATUS_OK);
            let opts = mln_plugin_source_type_options {
                size: size_of::<mln_plugin_source_type_options>() as u32,
                name: bv("test.extracted-source"),
                kind: source_kind(MLN_PLUGIN_SOURCE_KIND_GEOMETRY),
                ..zeroed()
            };
            let handler = mln_plugin_source_handler {
                size: size_of::<mln_plugin_source_handler>() as u32,
                callback: Some(dummy_source_fetch),
                user_data: (&raw const releases).cast_mut().cast(),
                release_user_data: Some(count_release_user_data),
                queue: handles::NULL,
            };
            assert_eq!(
                mln_registry_builder_register_source_type(builder, &raw const opts, &raw const handler, NO_DIAG),
                MLN_STATUS_OK
            );
            assert_eq!(mln_registry_builder_build(builder, &raw mut reg, NO_DIAG), MLN_STATUS_OK);
            mln_registry_builder_release(builder);
        }

        let extracted = crate::extract_registry(reg).expect("extract live registry");
        // SAFETY: live handle.
        mln_registry_release(reg);
        assert_eq!(
            releases.load(Ordering::SeqCst),
            0,
            "source callbacks must remain alive while ExtractedRegistry is held"
        );
        let _arc = extracted.registry();
        drop(extracted);
        assert_eq!(
            releases.load(Ordering::SeqCst),
            1,
            "source callbacks must release once ExtractedRegistry is dropped"
        );
    }
}
