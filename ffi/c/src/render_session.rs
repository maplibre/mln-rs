//! `render_session.h`: the life of a render session, its frame demands and
//! results, and the work it runs on its driver.

use ::mln_runtime::{ClipDepthRange, FrameProjection, FrameResult};
use mln_ffi_runtime::api::render_session::{RenderFrameResult, RenderSession as Session};
use mln_ffi_runtime::vocab::Enumeration as _;

use crate::error::Error;
use crate::generated::types::{
    MLN_CLIP_DEPTH_RANGE_NEGATIVE_ONE_TO_ONE, MLN_CLIP_DEPTH_RANGE_ZERO_TO_ONE,
    MLN_RENDER_FRAME_RESULT_FRAME_PROJECTION, MLN_RENDER_FRAME_RESULT_VIEW, mln_frame_projection, mln_map_view,
    mln_mat4, mln_render_abandon_result, mln_render_frame_result, mln_render_session, mln_vec4,
};
use crate::handles::{self, CObject, HandleKind, HandleTable};
use crate::{events, map};

static SESSIONS: HandleTable<Session> = HandleTable::new(HandleKind::RenderSession);

impl CObject for Session {
    type Entry = Session;

    fn table() -> &'static HandleTable<Session> {
        &SESSIONS
    }

    fn object(entry: &Session) -> Self {
        entry.clone()
    }

    fn adopt(session: Self) -> Session {
        session
    }
}

/// The session that `session` names.
pub(crate) fn resolve(session: mln_render_session) -> Result<Session, Error> {
    handles::resolve(session)
}

// MARK: - Frames

/// The `mln_render_frame_result` of `result`, whose view reports the map's
/// first scale factor, `initial_scale_factor`, as its caller gave it.
pub(crate) fn frame_result(result: &FrameResult, initial_scale_factor: f64) -> mln_render_frame_result {
    let surface = RenderFrameResult::new(result, initial_scale_factor);
    let mut fields = 0;
    let view = match &surface.view {
        Some(view) => {
            fields |= MLN_RENDER_FRAME_RESULT_VIEW;
            map::c_map_view(view)
        }
        // SAFETY: zeros are a valid `mln_map_view`, of no size, as a result
        // that rendered nothing has.
        None => unsafe { core::mem::zeroed::<mln_map_view>() },
    };
    let frame_projection = match &result.projection {
        Some(projection) => {
            fields |= MLN_RENDER_FRAME_RESULT_FRAME_PROJECTION;
            frame_projection(projection)
        }
        // SAFETY: zeros are a valid `mln_frame_projection`, as a result that
        // rendered nothing has.
        None => unsafe { core::mem::zeroed::<mln_frame_projection>() },
    };
    mln_render_frame_result {
        size: size_of::<mln_render_frame_result>() as u32,
        fields,
        disposition: surface.disposition.value(),
        token: surface.token,
        map_update_generation: surface.map_update_generation,
        generation: surface.generation,
        frame_generation: surface.frame_generation,
        needs_repaint: surface.needs_repaint,
        view,
        frame_projection,
        mode: events::render_mode(surface.mode),
    }
}

/// The `mln_frame_projection` of where a frame drew the map, which frame
/// results and custom layers report.
pub(crate) fn frame_projection(projection: &FrameProjection) -> mln_frame_projection {
    let column = |index: usize| {
        let [x, y, z, w] = projection.matrix.col(index).to_array();
        mln_vec4 { x, y, z, w }
    };
    mln_frame_projection {
        matrix: mln_mat4 { x: column(0), y: column(1), z: column(2), w: column(3) },
        clip_depth_range: match projection.clip_depth_range {
            ClipDepthRange::ZeroToOne => MLN_CLIP_DEPTH_RANGE_ZERO_TO_ONE,
            ClipDepthRange::NegativeOneToOne => MLN_CLIP_DEPTH_RANGE_NEGATIVE_ONE_TO_ONE,
        },
        near_distance: projection.near_distance,
        far_distance: projection.far_distance,
        far_depth: projection.far_depth,
        globe: projection.globe,
    }
}

// MARK: - Lifecycle

/// What an abandon reports when it kept `kept` graphics objects until the
/// process exits, for the abandons of `binding_support.h`.
pub(crate) fn abandon_result(kept: u32) -> mln_render_abandon_result {
    let result = mln_ffi_runtime::api::render_session::RenderAbandonResult::kept(kept);
    mln_render_abandon_result {
        size: size_of::<mln_render_abandon_result>() as u32,
        disposition: mln_ffi_runtime::vocab::Enumeration::value(result.disposition),
        quarantined_resource_count: result.quarantined_resource_count,
    }
}

/// Abandons `session` without graphics calls, keeping its graphics objects
/// until the process exits, and returns how many it keeps.
pub(crate) fn abandon_keeping_graphics(session: mln_render_session) -> Result<u32, Error> {
    Ok(resolve(session)?.inner().abandon_keeping_graphics()?)
}

/// Releases `session` in any state without graphics calls past the one in
/// progress, keeping its graphics objects until the process exits.
pub(crate) fn dispose_keeping_graphics(session: mln_render_session) -> Result<(), Error> {
    Ok(handles::remove::<Session>(session)?.inner().dispose_keeping_graphics()?)
}

#[cfg(test)]
mod pacing_tests;

#[cfg(test)]
pub(crate) mod tests {
    use core::ffi::c_void;
    use std::sync::mpsc;

    use parking_lot::{Condvar, Mutex};

    use super::*;
    use crate::abi;
    use crate::diagnostic::tests::{diagnostic, message};
    use crate::exports::map::{mln_map_dispose, mln_map_get_snapshot, mln_map_release, mln_map_set_style_json};
    use crate::exports::render_session::{
        mln_map_attach, mln_render_session_demand_frame, mln_render_session_drain_frame_results,
        mln_render_session_get_capabilities, mln_render_session_get_snapshot, mln_render_session_release,
        mln_render_session_service_driver_work,
    };
    use crate::exports::runtime::mln_runtime_release;
    use crate::exports::texture::mln_render_session_read_texture;
    use crate::generated::types::{
        MLN_FRAME_DEMAND_FLAG_FORCE, MLN_FRAME_DEMAND_FLAG_WAIT_FOR_UPDATE,
        MLN_RENDER_DRIVER_KIND_CALLER_GRAPHICS_THREAD, MLN_RENDER_DRIVER_KIND_CORE_WORKER, MLN_RENDER_RESULT_RENDERED,
        MLN_RENDER_RESULT_SUPERSEDED, MLN_RENDER_SESSION_CAPABILITY_FLAG_READBACK, MLN_RENDER_SESSION_STATE_ATTACHED,
        MLN_RENDER_TARGET_KIND_OFFSCREEN, MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_INVALID_STATE, MLN_STATUS_OK,
        MLN_STATUS_UNSUPPORTED, mln_completion_result, mln_diagnostic, mln_frame_demand, mln_logical_size, mln_map,
        mln_map_snapshot, mln_offscreen_target, mln_premultiplied_rgba8_image, mln_render_frame_result_list,
        mln_render_session_attach_options, mln_render_session_capabilities, mln_render_session_snapshot,
        mln_render_target, mln_render_target_data, mln_runtime, mln_status, mln_wake,
    };
    use crate::map::tests::{create_map, options, release_map, view};
    use crate::runtime::tests::{Waiter, channel_completion, create, release};

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    /// A header struct of zeros but its `size`.
    pub(crate) fn sized<T: abi::Versioned>() -> T {
        // SAFETY: zeros are a valid `T` (the trait's contract).
        let mut value: T = unsafe { core::mem::zeroed() };
        // SAFETY: `size` is the first field (the trait's contract).
        unsafe { (&raw mut value).cast::<u32>().write(size_of::<T>() as u32) };
        value
    }

    /// How many times the frame wakes of the sessions that `attach_options`
    /// made have run. Each session's wake counts here: one of another
    /// session costs a waiter only a drain that finds nothing.
    static FRAME_WAKES: Mutex<u64> = Mutex::new(0);
    static FRAME_WOKEN: Condvar = Condvar::new();

    unsafe extern "C" fn count_frame_wake(_user_data: *mut c_void) {
        *FRAME_WAKES.lock() += 1;
        FRAME_WOKEN.notify_all();
    }

    /// The frame wakes so far, for [`wait_for_frame_wake`].
    pub(crate) fn frame_wakes() -> u64 {
        *FRAME_WAKES.lock()
    }

    /// Waits until a frame wake runs after the `seen`th.
    pub(crate) fn wait_for_frame_wake(seen: u64) {
        let mut wakes = FRAME_WAKES.lock();
        while *wakes == seen {
            FRAME_WOKEN.wait(&mut wakes);
        }
    }

    /// The options of a session on a core worker, whose frame wake
    /// [`wait_for_frame_wake`] waits for.
    pub(crate) fn attach_options() -> mln_render_session_attach_options {
        let frame_wake = mln_wake {
            callback: Some(count_frame_wake),
            user_data: core::ptr::null_mut(),
            release_user_data: None,
            queue: 0,
        };
        mln_render_session_attach_options { driver: MLN_RENDER_DRIVER_KIND_CORE_WORKER, frame_wake, ..sized() }
    }

    pub(crate) fn snapshot(session: mln_render_session) -> Result<mln_render_session_snapshot, mln_status> {
        let mut snapshot = sized::<mln_render_session_snapshot>();
        // SAFETY: a local snapshot.
        match unsafe { mln_render_session_get_snapshot(session, &raw mut snapshot, NO_DIAGNOSTIC) } {
            MLN_STATUS_OK => Ok(snapshot),
            status => Err(status),
        }
    }

    /// Drains until a result arrives, waiting for the frame wake between
    /// drains.
    pub(crate) fn wait_for_result(session: mln_render_session) -> mln_render_frame_result {
        loop {
            let seen = frame_wakes();
            let mut list = sized::<mln_render_frame_result_list>();
            // SAFETY: a local list.
            let status = unsafe { mln_render_session_drain_frame_results(session, &raw mut list, NO_DIAGNOSTIC) };
            assert_eq!(status, MLN_STATUS_OK);
            if list.count != 0 {
                assert_eq!((list.count, list.item_size as usize), (1, size_of::<mln_render_frame_result>()));
                // SAFETY: the list's one result, which the session lends until
                // the next drain.
                return unsafe { *list.items };
            }
            wait_for_frame_wake(seen);
        }
    }

    pub(crate) type Pixel = (mln_status, Option<(u32, u32, [u8; 4])>);

    unsafe extern "C" fn send_pixel(user_data: *mut c_void, result: *const mln_completion_result) {
        // SAFETY: the sender that `channel_completion` boxed, and the
        // library's result, with one readback when it succeeded.
        unsafe {
            let sender = &*user_data.cast::<mpsc::Sender<Pixel>>();
            let result = &*result;
            let pixel = (result.status == MLN_STATUS_OK).then(|| {
                let image = *result.value.cast::<mln_premultiplied_rgba8_image>();
                let data = core::slice::from_raw_parts(image.pixels, 4);
                (image.width, image.height, [data[0], data[1], data[2], data[3]])
            });
            let _ = sender.send((result.status, pixel));
        }
    }

    /// The status of a readback, and the size and first pixel that it read.
    pub(crate) fn read_pixel(session: mln_render_session) -> Pixel {
        let (completion, receiver) = channel_completion::<Pixel>(send_pixel);
        // SAFETY: local arguments, and a completion whose sender the library
        // releases after its call.
        assert_eq!(
            unsafe { mln_render_session_read_texture(session, &raw const completion, NO_DIAGNOSTIC) },
            MLN_STATUS_OK
        );
        receiver.recv().unwrap()
    }

    pub(crate) fn demand(session: mln_render_session, flags: u32, token: u64) -> mln_status {
        let demand = mln_frame_demand { flags, token, ..sized() };
        // SAFETY: a local demand.
        unsafe { mln_render_session_demand_frame(session, &raw const demand, NO_DIAGNOSTIC) }
    }

    /// An offscreen target of `width` by `height` logical pixels.
    pub(crate) fn offscreen_target(width: u32, height: u32) -> mln_render_target {
        mln_render_target {
            kind: MLN_RENDER_TARGET_KIND_OFFSCREEN,
            data: mln_render_target_data {
                offscreen: mln_offscreen_target { logical_size: mln_logical_size { width, height } },
            },
            ..sized()
        }
    }

    /// A runtime, a map, and an offscreen session that rendered a frame of it.
    pub(crate) fn rendered_session() -> (mln_runtime, mln_map, mln_render_session) {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let target = offscreen_target(16, 16);
        let mut session = 0;
        let attached = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe {
            let options = attach_options();
            mln_map_attach(
                map,
                &raw const target,
                0,
                &raw const options,
                &raw mut session,
                &raw const attached.descriptor,
                NO_DIAGNOSTIC,
            )
        };
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
        assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, 1), MLN_STATUS_OK);
        assert_eq!(wait_for_result(session).disposition, MLN_RENDER_RESULT_RENDERED);
        (runtime, map, session)
    }

    /// Releases `session`, and waits until it let go of its map.
    pub(crate) fn release_session(session: mln_render_session) {
        let released = Waiter::new();
        // SAFETY: a local completion.
        assert_eq!(
            unsafe { mln_render_session_release(session, &raw const released.descriptor, NO_DIAGNOSTIC) },
            MLN_STATUS_OK
        );
        assert_eq!(released.status(), MLN_STATUS_OK);
    }

    #[test]
    fn an_offscreen_session_renders_reads_back_and_releases() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let styled = Waiter::new();
        let style = r#"{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}"#;
        // SAFETY: local arguments.
        let status = unsafe { mln_map_set_style_json(map, view(style), &raw const styled.descriptor, NO_DIAGNOSTIC) };
        assert_eq!((status, styled.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

        let target = offscreen_target(64, 32);
        let mut session = 0;
        let attached = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe {
            let options = attach_options();
            mln_map_attach(
                map,
                &raw const target,
                0,
                &raw const options,
                &raw mut session,
                &raw const attached.descriptor,
                NO_DIAGNOSTIC,
            )
        };
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
        let attached = snapshot(session).unwrap();
        assert_eq!(attached.state, MLN_RENDER_SESSION_STATE_ATTACHED);
        assert_eq!((attached.extent.width, attached.extent.height, attached.failure), (64, 32, MLN_STATUS_OK));
        assert!(attached.has_target);
        let mut capabilities = sized::<mln_render_session_capabilities>();
        // SAFETY: local capabilities.
        let status = unsafe { mln_render_session_get_capabilities(session, &raw mut capabilities, NO_DIAGNOSTIC) };
        assert_eq!((status, capabilities.flags), (MLN_STATUS_OK, MLN_RENDER_SESSION_CAPABILITY_FLAG_READBACK));

        assert_eq!(read_pixel(session).0, MLN_STATUS_INVALID_STATE);
        let both = MLN_FRAME_DEMAND_FLAG_FORCE | MLN_FRAME_DEMAND_FLAG_WAIT_FOR_UPDATE;
        assert_eq!(demand(session, both, 1), MLN_STATUS_INVALID_ARGUMENT);
        assert_eq!(demand(session, 0, u64::MAX), MLN_STATUS_INVALID_ARGUMENT);
        assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, 7), MLN_STATUS_OK);
        let result = wait_for_result(session);
        assert_eq!((result.token, result.disposition), (7, MLN_RENDER_RESULT_RENDERED));
        assert_eq!((result.view.extent.width, result.view.extent.scale_factor), (64, 1.0));
        assert_eq!(read_pixel(session), (MLN_STATUS_OK, Some((64, 32, [255, 0, 0, 255]))));
        let mut out = diagnostic();
        // SAFETY: a local diagnostic.
        let serviced = unsafe { mln_render_session_service_driver_work(session, &raw mut *out) };
        assert_eq!(serviced, MLN_STATUS_INVALID_STATE);
        assert!(message(&out).contains("core worker"), "{}", message(&out));

        let released = Waiter::new();
        // SAFETY: a local completion.
        assert_eq!(
            unsafe { mln_render_session_release(session, &raw const released.descriptor, NO_DIAGNOSTIC) },
            MLN_STATUS_OK
        );
        assert_eq!(released.status(), MLN_STATUS_OK);
        assert_eq!(snapshot(session).unwrap_err(), MLN_STATUS_INVALID_STATE);
        release_map(map);
        release(runtime);
    }

    #[test]
    fn an_attached_session_holds_its_map_until_it_ends() {
        let (runtime, map, session) = rendered_session();
        let map_snapshot = |map| {
            // SAFETY: zeros are a valid snapshot to overwrite.
            let mut snapshot: mln_map_snapshot = unsafe { core::mem::zeroed() };
            snapshot.size = size_of::<mln_map_snapshot>() as u32;
            // SAFETY: a local snapshot.
            unsafe { mln_map_get_snapshot(map, &raw mut snapshot, NO_DIAGNOSTIC) }
        };

        let refused = Waiter::new();
        let mut out = diagnostic();
        // SAFETY: local arguments.
        let status = unsafe { mln_map_release(map, &raw const refused.descriptor, &raw mut *out) };
        assert_eq!(status, MLN_STATUS_INVALID_STATE);
        assert!(message(&out).contains("map still has an attached render session"), "{}", message(&out));
        refused.unused();
        assert_eq!(map_snapshot(map), MLN_STATUS_OK);

        // A disposed map stays with its session, which keeps rendering it,
        // and with its runtime, until the session ends.
        // SAFETY: a null diagnostic.
        assert_eq!(unsafe { mln_map_dispose(map, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        assert_eq!(map_snapshot(map), MLN_STATUS_INVALID_STATE);
        assert_eq!(demand(session, MLN_FRAME_DEMAND_FLAG_FORCE, 2), MLN_STATUS_OK);
        let result = wait_for_result(session);
        assert_eq!((result.token, result.disposition), (2, MLN_RENDER_RESULT_RENDERED));
        let refused = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe { mln_runtime_release(runtime, &raw const refused.descriptor, NO_DIAGNOSTIC) };
        assert_eq!(status, MLN_STATUS_INVALID_STATE);
        refused.unused();

        release_session(session);
        release(runtime);
    }

    /// The status of an attach of an offscreen session to a new map, with
    /// `attach`'s options, or null for the defaults.
    fn attach_offscreen(attach: Option<&mln_render_session_attach_options>) -> mln_status {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let target = offscreen_target(16, 16);
        let (mut session, attached) = (0, Waiter::new());
        let attach = attach.map_or(core::ptr::null(), core::ptr::from_ref);
        // SAFETY: local arguments.
        let status = unsafe {
            mln_map_attach(
                map,
                &raw const target,
                0,
                attach,
                &raw mut session,
                &raw const attached.descriptor,
                NO_DIAGNOSTIC,
            )
        };
        if status == MLN_STATUS_OK {
            assert_eq!(attached.status(), MLN_STATUS_OK);
            release_session(session);
        } else {
            attached.unused();
        }
        release_map(map);
        release(runtime);
        status
    }

    #[test]
    fn an_attach_checks_its_options_and_takes_null_for_the_defaults() {
        let queued = mln_wake { callback: None, user_data: core::ptr::null_mut(), release_user_data: None, queue: 5 };
        let cases = [
            (None, MLN_STATUS_OK),
            (Some(attach_options()), MLN_STATUS_OK),
            (Some(mln_render_session_attach_options { driver: 9, ..attach_options() }), MLN_STATUS_INVALID_ARGUMENT),
            (Some(mln_render_session_attach_options { driver: 0, ..attach_options() }), MLN_STATUS_INVALID_ARGUMENT),
            (
                Some(mln_render_session_attach_options { producer_sync_kinds: 1 << 20, ..attach_options() }),
                MLN_STATUS_INVALID_ARGUMENT,
            ),
            (
                Some(mln_render_session_attach_options { frame_wake: queued, ..attach_options() }),
                MLN_STATUS_INVALID_ARGUMENT,
            ),
            (
                Some(mln_render_session_attach_options {
                    driver: MLN_RENDER_DRIVER_KIND_CALLER_GRAPHICS_THREAD,
                    ..attach_options()
                }),
                MLN_STATUS_UNSUPPORTED,
            ),
            (Some(mln_render_session_attach_options { keep_depth: true, ..attach_options() }), MLN_STATUS_UNSUPPORTED),
        ];
        for (index, (attach, status)) in cases.into_iter().enumerate() {
            assert_eq!(attach_offscreen(attach.as_ref()), status, "case {index}");
        }
    }

    #[test]
    fn a_result_that_rendered_nothing_has_no_view() {
        let result = FrameResult {
            disposition: ::mln_runtime::FrameDisposition::Superseded,
            token: Some(3),
            map_update_generation: 4,
            generation: 0,
            frame_generation: 0,
            needs_repaint: false,
            view: None,
            mode: ::mln_engine::RenderMode::Partial,
            projection: None,
        };
        let converted = frame_result(&result, 2.0);
        let fields = (converted.disposition, converted.token, converted.map_update_generation);
        assert_eq!(fields, (MLN_RENDER_RESULT_SUPERSEDED, 3, 4));
        assert_eq!(converted.fields, 0);
        assert_eq!(converted.frame_projection.clip_depth_range, 0);
    }
}
