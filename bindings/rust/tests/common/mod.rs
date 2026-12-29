//! Shared host-side C API harness for end-to-end Plugin ABI validation tests.
//!
//! Uses the public C entry point for linked modules and the generated
//! application protocol for shared libraries.

#![allow(dead_code, unreachable_pub, reason = "shared test module included by multiple integration test binaries")]
#![expect(unsafe_code, reason = "C ABI host harness for end-to-end validation")]

extern crate maplibre_native_c as _;

use core::ffi::c_void;
use std::sync::mpsc;

use mln_plugin::backend::TileRequestBackend;
use mln_plugin::{
    CanonicalTileId, CrsBounds, CrsPoint, Error, ExpressionPlugin, LatLngBounds, LayerPlugin, ProjectionPlugin,
    RasterEncoding, Result, SourceKindOptions, SourcePlugin, Status, StyleMember, TileCancelInfo, TileFetchInfo,
    TileNecessity, TileRequest, TileResponse, TileScheme, TileTimes,
};
use mln_plugin_guest::PluginRegistrar;
use mln_plugin_guest::abi::raw::{
    BufferView, Diagnostic, PluginEntryFn, STATUS_ALREADY_EXISTS, STATUS_BUSY, STATUS_CANCELLED,
    STATUS_INVALID_ARGUMENT, STATUS_INVALID_STATE, STATUS_NOT_FOUND, STATUS_OK, STATUS_TARGET_LOST, STATUS_UNSUPPORTED,
    STATUS_WRONG_THREAD, Status as RawStatus,
};
use mln_rpc::api::tiles as wire;

// ---------------------------------------------------------------------------
// Minimal C API host bindings matching `ffi/c/include/maplibre_native_c/*.h`
// ---------------------------------------------------------------------------

#[expect(
    non_camel_case_types,
    unreachable_pub,
    reason = "matches the C API's headers inside private test helper module"
)]
mod c_abi {
    pub use mln_rpc::raw::Reply as mln_reply;

    use super::*;

    pub type mln_runtime = u64;
    pub type mln_map = u64;
    pub type mln_delivery_queue = u64;
    pub type mln_registry_builder = u64;
    pub type mln_registry = u64;
    pub type mln_web_object = u32;

    pub const MLN_HANDLE_NULL: u64 = 0;
    pub const MLN_RENDER_TARGET_KIND_OFFSCREEN: u32 = 1;
    pub const MLN_RENDER_DRIVER_CORE_WORKER: u32 = 1;

    pub type mln_user_data_release = Option<unsafe extern "C" fn(user_data: *mut c_void)>;
    pub type mln_wake_callback = Option<unsafe extern "C" fn(user_data: *mut c_void)>;
    #[repr(C)]
    pub struct mln_render_input {
        pub target: *const mln_render_target_offscreen,
        pub options: *const mln_render_attach_options_padded,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct mln_wake {
        pub callback: mln_wake_callback,
        pub user_data: *mut c_void,
        pub release_user_data: mln_user_data_release,
        pub queue: mln_delivery_queue,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct mln_plugin_entry_point_module {
        pub entry: PluginEntryFn,
        pub user_data: *mut c_void,
        pub config: BufferView,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct mln_logical_size {
        pub width: u32,
        pub height: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct mln_render_target_offscreen {
        pub size: u32,
        pub kind: u32,
        pub logical_size: mln_logical_size,
        pub _pad: [u64; 32],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct mln_render_attach_options_padded {
        pub size: u32,
        pub driver: u32,
        pub _pad: [u64; 32],
    }

    unsafe extern "C" {
        pub fn mln_mailbox_create(wake: *const mln_wake, mailbox: *mut u64, diagnostic: *mut Diagnostic) -> RawStatus;
        pub fn mln_mailbox_drain(mailbox: u64, reply: *mut mln_reply, diagnostic: *mut Diagnostic) -> RawStatus;
        pub fn mln_call_sync(
            opcode: u32,
            handle: u64,
            request: BufferView,
            payload: BufferView,
            reply: *mut mln_reply,
            diagnostic: *mut Diagnostic,
        ) -> RawStatus;
        pub fn mln_call_async(
            opcode: u32,
            handle: u64,
            request: BufferView,
            payload: BufferView,
            graphics: *const mln_render_input,
            mailbox: u64,
            correlation: u64,
            out_handle: *mut u64,
            diagnostic: *mut Diagnostic,
        ) -> RawStatus;
        pub fn mln_reply_free(reply: *mut mln_reply);
        pub fn mln_handle_dispose(handle: u64, out_diagnostic: *mut Diagnostic) -> RawStatus;
        pub fn mln_registry_load_entry(
            builder: mln_registry_builder,
            plugin: *const mln_plugin_entry_point_module,
            out_diagnostic: *mut Diagnostic,
        ) -> RawStatus;
    }
}

fn new_diag() -> Diagnostic {
    Diagnostic::new()
}

fn diag_str(diag: &Diagnostic) -> String {
    unsafe { core::ffi::CStr::from_ptr(diag.message.as_ptr()) }.to_string_lossy().into_owned()
}

fn view_empty() -> BufferView {
    BufferView::EMPTY
}

fn status_from_raw(raw: RawStatus) -> Status {
    match raw {
        STATUS_INVALID_ARGUMENT => Status::InvalidArgument,
        STATUS_INVALID_STATE => Status::InvalidState,
        STATUS_WRONG_THREAD => Status::WrongThread,
        STATUS_UNSUPPORTED => Status::Unsupported,
        STATUS_CANCELLED => Status::Cancelled,
        STATUS_BUSY => Status::Busy,
        STATUS_TARGET_LOST => Status::TargetLost,
        STATUS_NOT_FOUND => Status::NotFound,
        STATUS_ALREADY_EXISTS => Status::AlreadyExists,
        _ => Status::NativeError,
    }
}

fn check_status(raw: RawStatus, diag: &Diagnostic) -> Result<()> {
    if raw == STATUS_OK { Ok(()) } else { Err(Error::new(status_from_raw(raw), diag_str(diag))) }
}

fn sync<T: mln_wire::Wire>(handle: u64, operation: &str, input: &impl mln_wire::Wire) -> Result<T> {
    sync_bytes(handle, operation, input, &[])
}

fn sync_bytes<T: mln_wire::Wire>(
    handle: u64,
    operation: &str,
    input: &impl mln_wire::Wire,
    payload: &[u8],
) -> Result<T> {
    let opcode = mln_rpc::api::METHODS.iter().find(|m| m.name == operation).unwrap().opcode;
    let bytes = mln_rpc::encode_wire(input).unwrap();
    let mut reply = c_abi::mln_reply::default();
    let mut diag = new_diag();
    // SAFETY: the request lives through the call and the result is decoded before freeing the reply.
    unsafe {
        let status = c_abi::mln_call_sync(
            opcode,
            handle,
            BufferView::from_slice(&bytes),
            BufferView::from_slice(payload),
            &raw mut reply,
            &raw mut diag,
        );
        if let Err(error) = check_status(status, &diag) {
            c_abi::mln_reply_free(&raw mut reply);
            return Err(error);
        }
        let message = if reply.message.length == 0 {
            &[]
        } else {
            core::slice::from_raw_parts(reply.message.data, reply.message.length)
        };
        let result = mln_rpc::decode_wire(message);
        c_abi::mln_reply_free(&raw mut reply);
        Ok(result.unwrap())
    }
}

// ---------------------------------------------------------------------------
// Host-side RegistryBuilder & Registry RAII wrappers
// ---------------------------------------------------------------------------

/// RAII wrapper around `mln_registry_builder` for integration tests.
#[derive(Debug)]
pub struct RegistryBuilder {
    raw: c_abi::mln_registry_builder,
}

/// RAII wrapper around `mln_registry` for integration tests.
#[derive(Debug)]
pub struct Registry {
    raw: c_abi::mln_registry,
}

impl Registry {
    pub const fn raw(&self) -> c_abi::mln_registry {
        self.raw
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        if self.raw != c_abi::MLN_HANDLE_NULL {
            unsafe { c_abi::mln_handle_dispose(self.raw, core::ptr::null_mut()) };
        }
    }
}

impl RegistryBuilder {
    /// A builder that starts with the style spec's built-ins.
    pub fn with_builtins() -> Result<Self> {
        Self::create(true)
    }

    /// A builder that starts empty.
    pub fn new() -> Result<Self> {
        Self::create(false)
    }

    fn create(include_builtins: bool) -> Result<Self> {
        Ok(Self { raw: sync(0, "create_registry_builder", &include_builtins)? })
    }

    pub fn enable_experimental_style(&mut self) -> Result<()> {
        sync(self.raw, "enable_experimental_style", &())
    }

    pub const fn raw(&self) -> c_abi::mln_registry_builder {
        self.raw
    }

    /// Loads an in-process Rust registration closure via
    /// `mln_registry_load_entry`.
    pub fn load_plugin<F>(&mut self, register: F) -> Result<&mut Self>
    where
        F: FnOnce(&mut PluginRegistrar<'_>) -> Result<()>,
    {
        self.load_plugin_with_config(&[], register)
    }

    /// Loads an in-process Rust registration closure with opaque `config` bytes
    /// via `mln_registry_load_entry`.
    pub fn load_plugin_with_config<F>(&mut self, config: &[u8], register: F) -> Result<&mut Self>
    where
        F: FnOnce(&mut PluginRegistrar<'_>) -> Result<()>,
    {
        let mut slot = Some(register);
        let module = c_abi::mln_plugin_entry_point_module {
            entry: Some(mln_plugin_guest::__private::entry_point_closure_trampoline::<F>),
            user_data: (&raw mut slot).cast::<c_void>(),
            config: BufferView::from_slice(config),
        };
        let mut diag = new_diag();
        let st = unsafe { c_abi::mln_registry_load_entry(self.raw, &raw const module, &raw mut diag) };
        check_status(st, &diag)?;
        Ok(self)
    }

    /// Loads a native shared-library plugin from disk.
    pub fn load_library_path(&mut self, path: &str, symbol: Option<&str>, config: &[u8]) -> Result<&mut Self> {
        let input = mln_rpc::api::LoadPlugin {
            module: mln_rpc::api::PluginModule::Library(mln_rpc::api::PluginLibrary {
                path: path.into(),
                symbol: symbol.map(str::to_owned),
            }),
            config: config.to_vec(),
        };
        sync::<()>(self.raw, "load_plugin", &input)?;
        Ok(self)
    }

    pub fn register_layer<P: LayerPlugin>(&mut self, plugin: P) -> Result<&mut Self> {
        self.load_plugin(move |reg| {
            reg.register_layer(plugin)?;
            Ok(())
        })
    }

    pub fn register_expression<P: ExpressionPlugin>(&mut self, plugin: P) -> Result<&mut Self> {
        self.load_plugin(move |reg| {
            reg.register_expression(plugin)?;
            Ok(())
        })
    }

    pub fn register_projection<P: ProjectionPlugin>(&mut self, plugin: P) -> Result<&mut Self> {
        self.load_plugin(move |reg| {
            reg.register_projection(plugin)?;
            Ok(())
        })
    }

    pub fn register_member<M: StyleMember>(&mut self, member: M) -> Result<&mut Self> {
        self.load_plugin(move |reg| {
            reg.register_member(member)?;
            Ok(())
        })
    }

    pub fn register_source<S: SourcePlugin>(&mut self, plugin: S) -> Result<&mut Self> {
        let mut mailbox = self.register_tile_source(plugin)?;
        std::thread::spawn(move || {
            while mailbox.plugin.is_some() {
                mailbox.wake_rx.recv().expect("tile mailbox wake");
                mailbox.dispatch();
            }
        });
        Ok(self)
    }

    pub fn register_tile_source<S: SourcePlugin>(&mut self, plugin: S) -> Result<TileMailbox> {
        let opts = plugin.options();
        let kind = match opts.kind {
            SourceKindOptions::Geometry(g) => wire::TileSourceKind::Geometry(wire::GeometryOptions {
                buffer: g.buffer,
                tolerance: g.tolerance,
                clip: g.clip,
                wrap: g.wrap,
            }),
            SourceKindOptions::Raster => wire::TileSourceKind::Raster,
            SourceKindOptions::RasterDem(d) => {
                wire::TileSourceKind::RasterDem(match d.encoding.unwrap_or(RasterEncoding::Mapbox) {
                    RasterEncoding::Mapbox => wire::DemEncoding::Mapbox,
                    RasterEncoding::Terrarium => wire::DemEncoding::Terrarium,
                })
            }
        };
        let input = wire::TileSource {
            subscription: 1,
            name: opts.name.to_owned(),
            kind,
            min_zoom: opts.min_zoom,
            max_zoom: opts.max_zoom,
            tile_size: opts.tile_size,
            scheme: opts.scheme.map(|scheme| match scheme {
                TileScheme::Xyz => wire::TileScheme::Xyz,
                TileScheme::Tms => wire::TileScheme::Tms,
            }),
            bounds: opts.bounds.map(|b| mln_rpc::api::GeoBounds {
                southwest: mln_rpc::types::WireLatLng {
                    latitude: b.southwest.latitude,
                    longitude: b.southwest.longitude,
                },
                northeast: mln_rpc::types::WireLatLng {
                    latitude: b.northeast.latitude,
                    longitude: b.northeast.longitude,
                },
            }),
            attribution: opts.attribution.map(str::to_owned),
            fetches_optional: opts.fetches_optional,
        };
        let mailbox = TileMailbox::new(Box::new(plugin));
        let opcode = mln_rpc::api::ASYNC_METHODS.iter().find(|m| m.name == "register_tile_source").unwrap().opcode;
        let bytes = mln_rpc::encode_wire(&input).unwrap();
        let mut diag = new_diag();
        // SAFETY: the message is borrowed only for this call and the mailbox lives through dispatch.
        let status = unsafe {
            c_abi::mln_call_async(
                opcode,
                self.raw,
                BufferView::from_slice(&bytes),
                view_empty(),
                core::ptr::null(),
                mailbox.raw,
                1,
                core::ptr::null_mut(),
                &raw mut diag,
            )
        };
        check_status(status, &diag)?;
        mailbox.wake_rx.recv().unwrap();
        let replies = mailbox.drain();
        assert_eq!(replies.len(), 1);
        assert_eq!((replies[0].correlation, replies[0].status), (1, STATUS_OK));
        Ok(mailbox)
    }

    pub fn build(self) -> Result<Registry> {
        Ok(Registry { raw: sync(self.raw, "build_registry", &())? })
    }
}

impl Drop for RegistryBuilder {
    fn drop(&mut self) {
        if self.raw != c_abi::MLN_HANDLE_NULL {
            unsafe { c_abi::mln_handle_dispose(self.raw, core::ptr::null_mut()) };
        }
    }
}

// ---------------------------------------------------------------------------
// Tile requests from the host mailbox
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct CTileRequestBackend {
    raw: u64,
}

impl TileRequestBackend for CTileRequestBackend {
    fn deliver(mut self: Box<Self>, response: TileResponse<'_>) -> Result<()> {
        use wire::TileOutcome as Outcome;
        let (outcome, times, bytes): (Outcome, TileTimes, &[u8]) = match response {
            TileResponse::GeoJson { json, times } => (Outcome::GeoJson, times, json.as_bytes()),
            TileResponse::Mvt { bytes, times } => (Outcome::Mvt, times, bytes),
            TileResponse::Mlt { bytes, times } => (Outcome::Mlt, times, bytes),
            TileResponse::EncodedImage { bytes, times } => (Outcome::EncodedImage, times, bytes),
            TileResponse::Empty { times } => (Outcome::Empty, times, &[]),
            TileResponse::Missing => (Outcome::Missing, TileTimes::default(), &[]),
            TileResponse::Error { message, retrying } => {
                (Outcome::Fail(wire::TileError { message: message.to_owned(), retrying }), TileTimes::default(), &[])
            }
        };
        let answer = wire::TileAnswer {
            outcome,
            modified_unix_ms: times.modified_unix_ms,
            expires_unix_ms: times.expires_unix_ms,
        };
        sync_bytes(core::mem::take(&mut self.raw), "answer_tile", &answer, bytes)
    }
}

impl Drop for CTileRequestBackend {
    fn drop(&mut self) {
        if self.raw != c_abi::MLN_HANDLE_NULL {
            unsafe { c_abi::mln_handle_dispose(self.raw, core::ptr::null_mut()) };
        }
    }
}

// ---------------------------------------------------------------------------
// Offscreen host

#[derive(Debug)]
pub struct ReadbackImage {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub rgba: Vec<u8>,
}

impl ReadbackImage {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let offset = (y * self.stride + x * 4) as usize;
        [self.rgba[offset], self.rgba[offset + 1], self.rgba[offset + 2], self.rgba[offset + 3]]
    }
}

/// One source subscription. The owner can service it on the calling thread
/// or move it to a dedicated worker.
pub struct TileMailbox {
    raw: u64,
    plugin: Option<Box<dyn SourcePlugin>>,
    wake_tx: mpsc::Sender<()>,
    wake_rx: mpsc::Receiver<()>,
}

struct WakeSignals {
    ready: mpsc::Sender<()>,
    pump: Option<mpsc::Sender<()>>,
}

unsafe extern "C" fn on_queue_wake(user_data: *mut c_void) {
    let signals = unsafe { &*user_data.cast::<WakeSignals>() };
    let _ = signals.ready.send(());
    if let Some(pump) = &signals.pump {
        let _ = pump.send(());
    }
}

unsafe extern "C" fn release_wake(user_data: *mut c_void) {
    drop(unsafe { Box::from_raw(user_data.cast::<WakeSignals>()) });
}

fn wake(ready: mpsc::Sender<()>, pump: Option<mpsc::Sender<()>>) -> c_abi::mln_wake {
    c_abi::mln_wake {
        callback: Some(on_queue_wake),
        user_data: Box::into_raw(Box::new(WakeSignals { ready, pump })).cast(),
        release_user_data: Some(release_wake),
        queue: c_abi::MLN_HANDLE_NULL,
    }
}

impl TileMailbox {
    fn new(plugin: Box<dyn SourcePlugin>) -> Self {
        let (wake_tx, wake_rx) = mpsc::channel();
        let wake = wake(wake_tx.clone(), None);
        let mut raw = 0;
        let mut diag = new_diag();
        // SAFETY: mailbox creation takes ownership of the sender.
        let status = unsafe { c_abi::mln_mailbox_create(&raw const wake, &raw mut raw, &raw mut diag) };
        assert_eq!(status, STATUS_OK, "{}", diag_str(&diag));
        Self { raw, wake_tx, wake_rx, plugin: Some(plugin) }
    }

    fn drain(&self) -> Vec<mln_rpc::api::Envelope> {
        let mut reply = c_abi::mln_reply::default();
        // SAFETY: one consumer, and the owned messages are decoded before release.
        unsafe {
            assert_eq!(c_abi::mln_mailbox_drain(self.raw, &raw mut reply, core::ptr::null_mut()), STATUS_OK);
            let data = core::slice::from_raw_parts(reply.message.data, reply.message.length);
            let messages = mln_rpc::decode_wire(data);
            c_abi::mln_reply_free(&raw mut reply);
            messages.unwrap()
        }
    }

    pub fn dispatch(&mut self) {
        use mln_rpc::api::events::Notice;
        for envelope in self.drain() {
            assert_eq!(envelope.correlation, 0);
            match mln_rpc::decode_wire(&envelope.message).unwrap() {
                Notice::TileRequest(request) => {
                    let req = TileRequest::from_backend(Box::new(CTileRequestBackend { raw: request.request.0 }));
                    let fetch = request.input;
                    let tile = fetch.tile;
                    let id = tile.tile_id;
                    let bounds = fetch.tile_bounds;
                    let info = TileFetchInfo {
                        source_id: &tile.source_id,
                        options_json: &tile.options_json,
                        tile_id: CanonicalTileId::new(id.z, id.x, id.y),
                        necessity: match fetch.necessity {
                            wire::TileNecessity::Required => TileNecessity::Required,
                            wire::TileNecessity::Optional => TileNecessity::Optional,
                        },
                        projection_name: &fetch.projection_name,
                        tile_bounds: CrsBounds::new(
                            CrsPoint::new(bounds.min.x, bounds.min.y),
                            CrsPoint::new(bounds.max.x, bounds.max.y),
                        ),
                    };
                    self.plugin.as_ref().unwrap().fetch_tile(info, req);
                }
                Notice::TileReleased(release) => {
                    let tile = release.tile;
                    let id = tile.tile_id;
                    self.plugin.as_ref().unwrap().cancel_tile(TileCancelInfo {
                        source_id: &tile.source_id,
                        options_json: &tile.options_json,
                        tile_id: CanonicalTileId::new(id.z, id.x, id.y),
                    });
                }
                Notice::TileSourceReleased(1) => {
                    self.plugin.take();
                }
                other => panic!("unexpected notice {other:?}"),
            }
        }
    }

    pub fn wait_and_dispatch_until(&mut self, mut done: impl FnMut() -> bool) {
        loop {
            self.dispatch();
            if done() {
                return;
            }
            self.wake_rx.recv().expect("tile mailbox wake");
        }
    }
}

impl Drop for TileMailbox {
    fn drop(&mut self) {
        if self.raw != c_abi::MLN_HANDLE_NULL {
            unsafe { c_abi::mln_handle_dispose(self.raw, core::ptr::null_mut()) };
        }
    }
}

/// Safe RAII wrapper driving a static offscreen map 100% through `libmaplibre_native_c`.
pub struct CMapHost {
    runtime: c_abi::mln_runtime,
    map: c_abi::mln_map,
}

impl CMapHost {
    pub fn new(registry: &Registry, width: u32, height: u32) -> Self {
        Self::with_asset_path(registry, width, height, "")
    }

    /// A host whose `asset://` URLs name the files under `asset_path`.
    pub fn with_asset_path(registry: &Registry, width: u32, height: u32, asset_path: &str) -> Self {
        let runtime = sync(
            0,
            "create_runtime",
            &mln_rpc::api::CreateRuntime {
                asset_path: Some(asset_path.to_owned()),
                registry: Some(mln_rpc::api::RegistryHandle(registry.raw())),
                ..Default::default()
            },
        )
        .unwrap();

        let map_opts = mln_rpc::api::CreateMap {
            initial_extent: mln_rpc::api::LogicalExtent { width, height, scale_factor: 1.0 },
            map_mode: mln_rpc::types::WireMapMode::Static,
            ..Default::default()
        };
        let (map, ()) = Self::call_on(runtime, "create_map", &map_opts, &[]);

        let target = c_abi::mln_render_target_offscreen {
            size: size_of::<c_abi::mln_render_target_offscreen>() as u32,
            kind: c_abi::MLN_RENDER_TARGET_KIND_OFFSCREEN,
            logical_size: c_abi::mln_logical_size { width, height },
            _pad: [0; 32],
        };
        let attach_opts = c_abi::mln_render_attach_options_padded {
            size: size_of::<c_abi::mln_render_attach_options_padded>() as u32,
            driver: c_abi::MLN_RENDER_DRIVER_CORE_WORKER,
            _pad: [0; 32],
        };
        let graphics = c_abi::mln_render_input { target: &raw const target, options: &raw const attach_opts };
        let (_, reply, _) = Self::submit_on(map, "attach_target", &0_u64, &[], None, Some(&graphics));
        assert_eq!(reply.status, STATUS_OK, "attach failed: {}", reply.diagnostic);

        Self { runtime, map }
    }

    pub const fn raw_map(&self) -> c_abi::mln_map {
        self.map
    }

    pub fn set_style_json(&self, style_json: &str) {
        self.command_bytes("set_style_json", &(), style_json.as_bytes());
    }

    pub fn dynamic_icon(&self, id: &str, pixel: Option<[u8; 4]>) {
        if let Some(pixel) = pixel {
            let frame = mln_rpc::api::ImageFrame { id: id.into(), width: 1, height: 1, stride: 4 };
            self.command_bytes("update_style_image", &frame, &pixel);
        } else {
            let image = mln_rpc::api::DynamicStyleImage {
                id: id.into(),
                width: 1,
                height: 1,
                options: mln_rpc::api::ImageOptions::default(),
            };
            self.command("set_dynamic_style_image", &image);
        }
    }

    pub fn set_style_image(&self, image_id: &str, width: u32, height: u32, pixels: &[u8], pixel_ratio: f32, sdf: bool) {
        let frame = mln_rpc::api::ImageFrame { id: image_id.into(), width, height, stride: width * 4 };
        let options = mln_rpc::api::ImageOptions { pixel_ratio: Some(pixel_ratio), sdf, ..Default::default() };
        self.command_bytes("set_style_image", &mln_rpc::api::SetStyleImage { frame, options }, pixels);
    }

    fn command(&self, operation: &str, input: &impl mln_wire::Wire) {
        self.command_bytes(operation, input, &[]);
    }

    fn command_bytes(&self, operation: &str, input: &impl mln_wire::Wire, payload: &[u8]) {
        self.call::<()>(operation, input, payload);
    }

    fn call<T: mln_wire::Wire>(&self, operation: &str, input: &impl mln_wire::Wire, payload: &[u8]) -> T {
        Self::call_on(self.map, operation, input, payload).1
    }

    fn call_on<T: mln_wire::Wire>(
        handle: u64,
        operation: &str,
        input: &impl mln_wire::Wire,
        payload: &[u8],
    ) -> (u64, T) {
        let (created, reply, _) = Self::submit_on(handle, operation, input, payload, None, None);
        assert_eq!(reply.status, STATUS_OK, "{operation}: {}", reply.diagnostic);
        (created, mln_rpc::decode_wire(&reply.message).unwrap())
    }

    fn submit_on(
        handle: u64,
        operation: &str,
        input: &impl mln_wire::Wire,
        payload: &[u8],
        queue: Option<&mut TileMailbox>,
        graphics: Option<&c_abi::mln_render_input>,
    ) -> (u64, mln_rpc::api::Envelope, Vec<u8>) {
        let mut created = 0;
        let method = mln_rpc::api::ASYNC_METHODS.iter().find(|m| m.name == operation).unwrap();
        let bytes = mln_rpc::encode_wire(input).unwrap();
        let (tx, rx) = mpsc::channel::<()>();
        // A mailbox wakes directly. Signal the host loop too when it is
        // dispatching a plugin's requests while awaiting this reply.
        let wake = wake(tx, queue.as_ref().map(|q| q.wake_tx.clone()));
        let mut diag = new_diag();
        let mut mailbox = 0;
        let mut reply = c_abi::mln_reply::default();
        // SAFETY: each input lives through submission. The mailbox owns
        // the wake sender, and the drain lends its bytes until reply_free.
        let (result, bulk) = unsafe {
            assert_eq!(c_abi::mln_mailbox_create(&raw const wake, &raw mut mailbox, &raw mut diag), STATUS_OK);
            let status = c_abi::mln_call_async(
                method.opcode,
                handle,
                BufferView::from_slice(&bytes),
                BufferView::from_slice(payload),
                graphics.map_or(core::ptr::null(), core::ptr::from_ref),
                mailbox,
                1,
                if method.immediate.is_some() { &raw mut created } else { core::ptr::null_mut() },
                &raw mut diag,
            );
            assert_eq!(status, STATUS_OK, "{operation}: {}", diag_str(&diag));
            if let Some(queue) = queue {
                queue.wait_and_dispatch_until(|| rx.try_recv().is_ok());
            } else {
                rx.recv().unwrap();
            }
            assert_eq!(c_abi::mln_mailbox_drain(mailbox, &raw mut reply, &raw mut diag), STATUS_OK);
            let message = core::slice::from_raw_parts(reply.message.data, reply.message.length);
            let result = mln_rpc::decode_wire::<Vec<mln_rpc::api::Envelope>>(message);
            let bulk = if reply.payload.length == 0 {
                Vec::new()
            } else {
                core::slice::from_raw_parts(reply.payload.data, reply.payload.length).to_vec()
            };
            c_abi::mln_reply_free(&raw mut reply);
            assert_eq!(c_abi::mln_handle_dispose(mailbox, &raw mut diag), STATUS_OK);
            (result.unwrap(), bulk)
        };
        assert_eq!(result.len(), 1);
        assert_eq!((result[0].correlation, result[0].opcode), (1, method.opcode));
        assert_eq!(result[0].payload_size, bulk.len() as u64);
        (created, result.into_iter().next().unwrap(), bulk)
    }

    pub fn remove_style_layer(&self, layer_id: &str) {
        self.command("remove_style_layer", &layer_id.to_owned());
    }

    pub fn try_render_still(&self) -> (RawStatus, String) {
        let (_, reply, _) = Self::submit_on(self.map, "request_still_image", &(), &[], None, None);
        (reply.status, reply.diagnostic)
    }

    pub fn render_still(&self) {
        let (cst, cmsg) = self.try_render_still();
        assert_eq!(cst, STATUS_OK, "request_still_image completed with error: {cmsg}");
    }

    /// Requests a still image while pumping `queue` whenever it wakes until
    /// rendering completes on `queue`.
    pub fn render_still_pumping(&self, queue: &mut TileMailbox) {
        let (_, reply, _) = Self::submit_on(self.map, "request_still_image", &(), &[], Some(queue), None);
        assert_eq!(reply.status, STATUS_OK, "request_still_image completed with error: {}", reply.diagnostic);
    }

    pub fn invalidate_source_tile(&self, source_id: &str, tile: CanonicalTileId) {
        let tile = mln_rpc::types::WireCanonicalTileId { z: tile.z, x: tile.x, y: tile.y };
        self.invalidate_source_tiles(source_id, mln_rpc::api::TileSelection::Tile(tile));
    }

    pub fn invalidate_source_region(&self, source_id: &str, bounds: LatLngBounds) {
        let region = mln_rpc::api::GeoBounds {
            southwest: mln_rpc::types::WireLatLng {
                latitude: bounds.southwest.latitude,
                longitude: bounds.southwest.longitude,
            },
            northeast: mln_rpc::types::WireLatLng {
                latitude: bounds.northeast.latitude,
                longitude: bounds.northeast.longitude,
            },
        };
        self.invalidate_source_tiles(source_id, mln_rpc::api::TileSelection::Region(region));
    }

    pub fn clear_source_tiles(&self, source_id: &str) {
        self.invalidate_source_tiles(source_id, mln_rpc::api::TileSelection::All);
    }

    fn invalidate_source_tiles(&self, source_id: &str, tiles: mln_rpc::api::TileSelection) {
        self.command(
            "invalidate_source_tiles",
            &mln_rpc::api::InvalidateSourceTiles { source_id: source_id.to_owned(), tiles },
        );
    }

    pub fn invalidate_expression_functions(&self, names: &[&str]) {
        let names: Vec<_> = names.iter().map(|name| (*name).to_owned()).collect();
        self.command("invalidate_expression_functions", &names);
    }

    pub fn read_image(&self) -> ReadbackImage {
        let (_, reply, rgba) = Self::submit_on(self.map, "read_texture", &(), &[], None, None);
        assert_eq!(reply.status, STATUS_OK, "read_texture: {}", reply.diagnostic);
        let mln_rpc::api::PixelLayout { width, height, stride } = mln_rpc::decode_wire(&reply.message).unwrap();
        assert_eq!(rgba.len(), height as usize * stride as usize);
        ReadbackImage { width, height, stride, rgba }
    }

    pub fn query_point(&self, x: f64, y: f64, filter_json: Option<&str>) -> Vec<mln_rpc::api::RenderedFeature> {
        let input = mln_rpc::api::RenderedQuery {
            geometry: mln_rpc::api::QueryGeometry::Point(mln_rpc::types::WireScreenPoint { x, y }),
            options: mln_rpc::api::QueryOptions { layer_ids: None, filter: filter_json.map(Into::into) },
        };
        self.call("query_rendered_features", &input, &[])
    }
}

impl Drop for CMapHost {
    fn drop(&mut self) {
        let mut diag = new_diag();
        if self.map != c_abi::MLN_HANDLE_NULL {
            if std::thread::panicking() {
                // SAFETY: the host owns this map and is unwinding.
                unsafe {
                    c_abi::mln_handle_dispose(self.map, &raw mut diag);
                }
            } else {
                Self::call_on::<()>(self.map, "release_map", &(), &[]);
            }
        }
        if self.runtime != c_abi::MLN_HANDLE_NULL {
            if std::thread::panicking() {
                // SAFETY: the host owns this runtime and is unwinding.
                unsafe {
                    c_abi::mln_handle_dispose(self.runtime, &raw mut diag);
                }
            } else {
                Self::call_on::<()>(self.runtime, "release_runtime", &(), &[]);
            }
        }
    }
}
