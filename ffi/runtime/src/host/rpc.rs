//! The application entry points. Platform bridges only see the call's
//! receiver, wire message, and optional bulk payload.

use mln_engine::storage::network_status::Status;
use mln_rpc::api::gestures::{GestureOptions, GestureResult, GestureSettings, HandleGesture};
use mln_rpc::api::view::{
    HeadingQuery, LocationInfo, LocationQuery, MapView, ProjectCoordinates, ProjectedPoint, UnprojectPixels,
    UnprojectWorld, WorldPoint,
};
use mln_rpc::api::{
    self, Capabilities, CreateExpression, ExpressionInfo, ExpressionInputs, NetworkMode, NetworkState, NetworkStatus,
    Service,
};
use mln_rpc::types::WireLatLng;
use mln_rpc::{AbiError, Call};

use crate::host::base;
use crate::host::error::Error;
use crate::host::types::{mln_reply, mln_reply_buffer};
use crate::{NetworkController, NetworkMode as Mode};

impl From<AbiError> for Error {
    fn from(error: AbiError) -> Self {
        if matches!(error, AbiError::Unsupported(_)) {
            return Self::new(mln_style::error::ErrorKind::Unsupported, error.to_string());
        }
        Self::invalid_argument(error.to_string())
    }
}

/// Typed service for adapters that call the runtime from Rust.
pub struct Application;

impl Service for Application {
    type Error = Error;

    fn capabilities(_: u64, (): ()) -> Result<Capabilities, Error> {
        Ok(Capabilities {
            render_backends: crate::host::gpu_device::supported_backend_mask(),
            open_gl_context_providers: base::open_gl_context_providers(),
        })
    }

    fn network_state(_: u64, (): ()) -> Result<NetworkState, Error> {
        let (mode, status) = NetworkController::global().mode_and_status();
        Ok(NetworkState {
            mode: match mode {
                Mode::Automatic => NetworkMode::Automatic,
                Mode::Online => NetworkMode::Online,
                Mode::Offline => NetworkMode::Offline,
            },
            status: match status {
                Status::Online => NetworkStatus::Online,
                Status::Offline => NetworkStatus::Offline,
            },
        })
    }

    fn set_network_mode(_: u64, mode: NetworkMode) -> Result<(), Error> {
        NetworkController::global().set_mode(match mode {
            NetworkMode::Automatic => Mode::Automatic,
            NetworkMode::Online => Mode::Online,
            NetworkMode::Offline => Mode::Offline,
        });
        Ok(())
    }

    fn answer_tile(handle: u64, answer: api::tiles::TileAnswer, bytes: &[u8]) -> Result<(), Error> {
        crate::host::plugin_source::answer(handle, answer, bytes)
    }

    fn answer_resource(handle: u64, answer: api::resources::ResourceAnswer, bytes: &[u8]) -> Result<(), Error> {
        crate::host::resources::answer(handle, answer, bytes)
    }

    fn resource_cancelled(handle: u64, (): ()) -> Result<bool, Error> {
        crate::host::resources::cancelled(handle)
    }

    fn answer_transform(handle: u64, answer: api::resources::TransformAnswer) -> Result<(), Error> {
        crate::host::transforms::answer(handle, answer)
    }

    fn cancel(handle: u64, correlation: u64) -> Result<(), Error> {
        crate::host::mailbox::cancel(handle, correlation)
    }

    fn create_runtime(_: u64, input: api::CreateRuntime) -> Result<u64, Error> {
        crate::host::runtime::create(input)
    }

    fn create_registry_builder(_: u64, include_builtins: bool) -> Result<u64, Error> {
        crate::host::registry::create_builder(include_builtins)
    }

    fn enable_experimental_style(handle: u64, (): ()) -> Result<(), Error> {
        crate::host::registry::enable_experimental_style(handle)
    }

    fn build_registry(handle: u64, (): ()) -> Result<u64, Error> {
        crate::host::registry::build(handle)
    }

    fn load_plugin(handle: u64, input: api::LoadPlugin) -> Result<(), Error> {
        #[cfg(feature = "plugins")]
        {
            crate::host::plugin_host::loader::load_plugin(handle, input)
        }
        #[cfg(not(feature = "plugins"))]
        {
            let _ = (handle, input);
            Err(crate::host::registry::plugins_disabled())
        }
    }

    fn drain_frame_results(handle: u64, (): ()) -> Result<Vec<api::render::FrameResult>, Error> {
        crate::host::render_session::drain_frame_results(handle)
    }

    fn abandon_target(handle: u64, mode: api::render::AbandonMode) -> Result<u32, Error> {
        let map = &crate::host::map::resolve(handle)?.map;
        Ok(match mode {
            api::render::AbandonMode::KeepGraphics => map.abandon_target_keeping_graphics()?,
            api::render::AbandonMode::ReleaseIfSafe => map.abandon_target()?,
        })
    }

    fn producer_sync(handle: u64, (): ()) -> Result<api::render::GpuSync, Error> {
        crate::host::acquired_frame::producer_sync(handle)
    }

    fn release_frame(handle: u64, completion: api::render::ConsumerCompletion) -> Result<(), Error> {
        crate::host::acquired_frame::release_frame(handle, completion)
    }

    fn acquire_frame(handle: u64, (): ()) -> Result<Option<api::render::FrameLease>, Error> {
        crate::host::acquired_frame::acquire(handle)
    }

    fn acquired_frame_info(handle: u64, (): ()) -> Result<api::render::FrameInfo, Error> {
        crate::host::acquired_frame::frame_info(handle)
    }

    fn acquired_frame_result(handle: u64, (): ()) -> Result<api::render::FrameResult, Error> {
        crate::host::acquired_frame::result(handle)
    }

    fn render_capabilities(handle: u64, (): ()) -> Result<api::render::RenderCapabilities, Error> {
        crate::host::render_session::capabilities(handle)
    }

    fn render_snapshot(handle: u64, (): ()) -> Result<api::render::RenderSnapshot, Error> {
        crate::host::render_session::snapshot(handle)
    }

    fn gpu_device_capabilities(handle: u64, (): ()) -> Result<api::render::GpuDeviceCapabilities, Error> {
        crate::host::gpu_device::capabilities(handle)
    }

    fn create_gpu_texture(handle: u64, options: api::render::CreateGpuTexture) -> Result<u64, Error> {
        crate::host::texture::create(handle, options)
    }

    fn set_frame_pacing(handle: u64, pacing: api::render::FramePacing) -> Result<(), Error> {
        crate::host::render_session::set_pacing(handle, pacing)
    }

    fn demand_frame(handle: u64, demand: api::render::FrameDemand) -> Result<(), Error> {
        crate::host::render_session::demand_frame(handle, demand)
    }

    fn service_driver_work(handle: u64, (): ()) -> Result<(), Error> {
        crate::host::render_session::service_driver_work(handle)
    }

    fn map_snapshot(handle: u64, (): ()) -> Result<api::Encoded<api::settings::MapSnapshot>, Error> {
        crate::host::map::resolve(handle)?.snapshot()
    }

    fn map_view(handle: u64, (): ()) -> Result<MapView, Error> {
        crate::host::view::map_view(handle)
    }

    fn pixels_for_lat_lngs(handle: u64, input: ProjectCoordinates) -> Result<Vec<ProjectedPoint>, Error> {
        crate::host::view::pixels_for_lat_lngs(handle, input)
    }

    fn lat_lngs_for_pixels(handle: u64, input: UnprojectPixels) -> Result<Vec<WireLatLng>, Error> {
        crate::host::view::lat_lngs_for_pixels(handle, input)
    }

    fn world_points_for_lat_lngs(handle: u64, input: ProjectCoordinates) -> Result<Vec<WorldPoint>, Error> {
        crate::host::view::world_points_for_lat_lngs(handle, input)
    }

    fn lat_lngs_for_world_points(handle: u64, input: UnprojectWorld) -> Result<Vec<WireLatLng>, Error> {
        crate::host::view::lat_lngs_for_world_points(handle, input)
    }

    fn location_info(handle: u64, input: LocationQuery) -> Result<LocationInfo, Error> {
        crate::host::view::location_info(handle, input)
    }

    fn bearing_for_heading(handle: u64, input: HeadingQuery) -> Result<Option<f64>, Error> {
        crate::host::view::bearing_for_heading(handle, input)
    }

    fn create_gesture_recognizer(handle: u64, input: GestureOptions) -> Result<u64, Error> {
        crate::host::gesture::create(handle, &input)
    }

    fn set_gesture_options(handle: u64, input: GestureOptions) -> Result<(), Error> {
        crate::host::gesture::set_options(handle, &input)
    }

    fn resolve_gesture_options(_: u64, input: GestureOptions) -> Result<GestureSettings, Error> {
        crate::host::gesture::resolve_options(&input)
    }

    fn handle_gesture(handle: u64, input: HandleGesture) -> Result<GestureResult, Error> {
        crate::host::gesture::handle(handle, input)
    }

    fn create_expression(_: u64, input: CreateExpression) -> Result<u64, Error> {
        crate::host::style_expression::create(input)
    }

    fn expression_info(handle: u64, (): ()) -> Result<ExpressionInfo, Error> {
        crate::host::style_expression::info(handle)
    }

    fn evaluate_expression(handle: u64, input: ExpressionInputs) -> Result<String, Error> {
        crate::host::style_expression::run(handle, input)
    }
}

impl mln_reply_buffer {
    const EMPTY: Self = Self { data: core::ptr::null(), length: 0, capacity: 0 };

    /// # Safety
    /// This is zero or the unmodified output of `put`, exclusively owned by this caller.
    pub(crate) unsafe fn take(&mut self) -> Vec<u8> {
        let old = core::mem::replace(self, Self::EMPTY);
        if old.capacity == 0 {
            return Vec::new();
        }
        // SAFETY: the allocation came from Vec::into_raw_parts in put.
        unsafe { Vec::from_raw_parts(old.data.cast_mut(), old.length, old.capacity) }
    }

    pub(crate) fn put(&mut self, bytes: Vec<u8>) {
        if bytes.capacity() != 0 {
            let (data, length, capacity) = bytes.into_raw_parts();
            *self = Self { data, length, capacity };
        }
    }
}

/// Dispatches an application call, reusing the caller's reply storage.
///
/// # Safety
/// The reply is null or exclusively owned, zeroed or returned by a previous call.
#[cfg_attr(not(target_family = "wasm"), inline)]
pub unsafe fn dispatch(call: Call<'_>, reply: *mut mln_reply) -> Result<(), Error> {
    // SAFETY: the transport owns the reply and both allocations.
    let reply = unsafe { reply.as_mut() }.ok_or_else(|| Error::invalid_argument("reply must not be null"))?;
    let message = unsafe { reply.message.take() };
    drop(unsafe { reply.payload.take() });
    reply.message.put(api::dispatch::<Application>(call, message)?);
    Ok(())
}

/// # Safety
/// As for the reply of `mln_call_sync`, or null.
pub unsafe fn mln_reply_free(reply: *mut mln_reply) {
    crate::host::export::catch_and_log(|| {
        // SAFETY: the caller owns both buffers, if present.
        if let Some(reply) = unsafe { reply.as_mut() } {
            drop(unsafe { reply.message.take() });
            drop(unsafe { reply.payload.take() });
        }
    });
}
