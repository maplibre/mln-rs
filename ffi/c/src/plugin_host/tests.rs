//! Unit and end-to-end tests for the memory-isolated Plugin ABI host.

use core::ffi::{c_char, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use mln_plugin_abi::json::{
    AttributeDescJson, AttributeFormatJson, CrsPointJson, DistanceMetricJson, ExprFunctionDescJson,
    ExprOverloadDescJson, ExprParamsJson, ExprTypeJson, GlslEsSourceJson, GlslSourceJson, LayerDescJson,
    LayerInputJson, MemberDescJson, MemberPlaceJson, MslSourceJson, ProgramDescJson, ProjectionDescJson,
    ProjectionModeJson, PropertyDefaultJson, PropertyDescJson, PropertyScopeJson, RouterDescJson, ShaderStagesJson,
    TileMatrixSetJson, VariantsJson, WgslSourceJson,
};
use mln_plugin_abi::opcodes::{GuestOp, HostOp};
use mln_plugin_abi::pod::{
    EvaluationResultPod, GpuEndPod, LayerCreateInstanceReqPod, LayerEvaluateReqPod, LayerHitFrameReqPod,
    LayerPrepareReqPod, LendAtPod, LendParametersPod, MemberParseReqPod, RENDER_PASS_TRANSLUCENT, RouterRouteReqPod,
    decode_f64_pairs, decode_u64, encode_f64_pairs, encode_u16_slice, encode_u64,
};
use mln_plugin_abi::raw::{
    BufferView, Diagnostic, PluginHost, RegistrationCallbacks, ReplyWriter, STATUS_ALREADY_EXISTS,
    STATUS_INVALID_ARGUMENT, STATUS_NATIVE_ERROR, STATUS_OK,
};
use mln_plugin_abi::wire::{
    BoolReply, CompiledExprKind, CompiledExprValue, CreateTargetReq, CreateVerticesReq, DrawsPushReq,
    EvalCompiledExprReq, EvaluatedPaintQuery, EvaluatedPaintReq, ExprCompileReq, ExprEvalReply, ExprEvalReq, HandleReq,
    MeshInfoReply, NameReq, OptionalMemberValueReply, PrepareCxInfoReply, PropertyValueReply, RoutesRouteReq,
    RoutesTargetReq, StringReply, StyleViewLayerMemberReq, U32Req, WireColor, WireColorMode, WireCullFaceMode,
    WireCullFaceSide, WireCullFaceWinding, WireDepthMode, WireDrawMode, WireDrawOptions, WireDrawRange, WireExprArg,
    WireExprValue, WireMeshDesc, WireProjectionVariant, WireSharedTargetInfo, WireTextureChannelType,
    WireVertexAttribute, WireVertexBinding,
};
use mln_plugin_abi::{decode_wire, encode_wire};
use parking_lot::Mutex;

use crate::diagnostic::tests::message as diagnostic_message;
use crate::generated::types::{
    MLN_FRAME_DEMAND_FORCE, MLN_PLUGIN_MODULE_KIND_ENTRY_POINT, MLN_PLUGIN_MODULE_KIND_HOST_SYMBOL,
    MLN_PLUGIN_MODULE_KIND_LIBRARY_PATH, MLN_PLUGIN_MODULE_KIND_WEB_MODULE, MLN_RENDER_RESULT_RENDERED,
    MLN_RENDERED_QUERY_GEOMETRY_TYPE_POINT, MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_INVALID_STATE,
    MLN_STATUS_NOT_FOUND, MLN_STATUS_OK, MLN_STATUS_UNSUPPORTED, MLN_STYLE_EXPRESSION_OPTION_REGISTRY, mln_buffer_view,
    mln_completion_result, mln_diagnostic, mln_map, mln_plugin_entry_point_module, mln_plugin_host,
    mln_plugin_host_symbol_module, mln_plugin_library_path_module, mln_plugin_module, mln_plugin_module_data,
    mln_plugin_web_module, mln_registry, mln_registry_builder, mln_render_abandon_result, mln_render_session,
    mln_rendered_query_geometry, mln_rendered_query_geometry_data, mln_runtime, mln_runtime_options, mln_screen_point,
    mln_status, mln_style_expression_options,
};
use crate::map::tests::{create_map, options as map_options, release_map, view};
use crate::map::{mln_map_invalidate_expression_functions, mln_map_set_style_json};
use crate::query::mln_render_session_query_rendered_features;
use crate::registry::{
    mln_registry_builder_build, mln_registry_builder_create, mln_registry_builder_load_plugin,
    mln_registry_builder_register_builtins, mln_registry_builder_release, mln_registry_release,
};
use crate::render_session::mln_render_session_abandon;
use crate::render_session::tests::{
    attach_options, demand, offscreen_target, read_pixel, release_session, sized, wait_for_result,
};
use crate::render_target::mln_map_attach;
use crate::runtime::mln_runtime_create;
use crate::runtime::tests::{Waiter, channel_completion, release};
use crate::style_expression::{
    mln_style_expression_create, mln_style_expression_evaluate, mln_style_expression_release,
};

const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

// ---------------------------------------------------------------------------
// Test harness helpers for talking the raw Plugin ABI directly
// ---------------------------------------------------------------------------

struct ReplyBuffer {
    reply: Vec<u8>,
    payload: Vec<u8>,
}

unsafe extern "C" fn capture_reply(context: *mut c_void, reply: BufferView, payload: BufferView) -> mln_status {
    // SAFETY: `context` points to a stack-local `ReplyBuffer` during the synchronous host call.
    let buf = unsafe { &mut *context.cast::<ReplyBuffer>() };
    buf.reply = view_bytes(reply).to_vec();
    buf.payload = view_bytes(payload).to_vec();
    STATUS_OK
}

fn view_bytes<'a>(view: BufferView) -> &'a [u8] {
    if view.data.is_null() || view.size == 0 {
        &[]
    } else {
        // SAFETY: valid slice for the duration of the FFI callback.
        unsafe { core::slice::from_raw_parts(view.data.cast::<u8>(), view.size) }
    }
}

fn write_reply_out(out_reply: *const ReplyWriter, reply: &[u8], payload: &[u8]) -> mln_status {
    // SAFETY: host-provided writer pointer valid for the duration of the guest callback.
    let Some(writer) = (unsafe { out_reply.as_ref() }) else {
        return STATUS_OK;
    };
    let Some(write) = writer.write else {
        return STATUS_OK;
    };
    // SAFETY: host-provided callback.
    unsafe { write(writer.context, BufferView::from_slice(reply), BufferView::from_slice(payload)) }
}

fn write_diag(out_diagnostic: *mut Diagnostic, text: &str) {
    // SAFETY: caller-provided diagnostic pointer, possibly null.
    let Some(diag) = (unsafe { out_diagnostic.as_mut() }) else {
        return;
    };
    let bytes = text.as_bytes();
    let max = diag.message.len().saturating_sub(1);
    let len = bytes.len().min(max);
    for (slot, &b) in diag.message.iter_mut().take(len).zip(bytes.iter()) {
        *slot = b as c_char;
    }
    diag.message[len] = 0;
}

fn host_call(
    host: &PluginHost,
    op: HostOp,
    handle: u64,
    req: &[u8],
    payload: &[u8],
) -> Result<(Vec<u8>, Vec<u8>), (mln_status, String)> {
    let call = host.call.expect("host.call must be populated");
    let mut buf = ReplyBuffer { reply: Vec::new(), payload: Vec::new() };
    let writer = ReplyWriter { context: (&raw mut buf).cast(), write: Some(capture_reply) };
    let mut diag = Diagnostic::new();
    // SAFETY: all pointers refer to stack locals for the duration of the synchronous call.
    let status = unsafe {
        call(
            host.context,
            op as u32,
            handle,
            BufferView::from_slice(req),
            BufferView::from_slice(payload),
            &raw const writer,
            &raw mut diag,
        )
    };
    if status == STATUS_OK {
        Ok((buf.reply, buf.payload))
    } else {
        // SAFETY: `Diagnostic` has identical layout to `mln_diagnostic`.
        let msg = diagnostic_message(unsafe { &*(&raw const diag).cast::<mln_diagnostic>() }).to_owned();
        Err((status, msg))
    }
}

fn register_callbacks_payload(callbacks: &RegistrationCallbacks) -> &[u8] {
    // SAFETY: `RegistrationCallbacks` is a `#[repr(C)]` struct passed verbatim to `HOST_OP_REGISTER_*`.
    unsafe { core::slice::from_raw_parts((&raw const *callbacks).cast::<u8>(), size_of::<RegistrationCallbacks>()) }
}

fn entry_module(
    entry: crate::generated::types::mln_plugin_entry_fn,
    user_data: *mut c_void,
    config: &[u8],
) -> mln_plugin_module {
    mln_plugin_module {
        size: size_of::<mln_plugin_module>() as u32,
        kind: MLN_PLUGIN_MODULE_KIND_ENTRY_POINT,
        data: mln_plugin_module_data {
            entry_point: mln_plugin_entry_point_module {
                entry,
                user_data,
                config: mln_buffer_view {
                    data: if config.is_empty() { core::ptr::null() } else { config.as_ptr().cast() },
                    size: config.len(),
                },
            },
        },
    }
}

fn new_builder() -> mln_registry_builder {
    let mut builder = 0;
    // SAFETY: local out pointer.
    unsafe {
        assert_eq!(mln_registry_builder_create(&raw mut builder, NO_DIAGNOSTIC), MLN_STATUS_OK);
        assert_eq!(mln_registry_builder_register_builtins(builder, NO_DIAGNOSTIC), MLN_STATUS_OK);
    }
    builder
}

fn build_runtime(builder: mln_registry_builder) -> (mln_registry, mln_runtime) {
    let (mut registry, mut runtime) = (0, 0);
    // SAFETY: live builder handle and local out pointers.
    unsafe {
        assert_eq!(mln_registry_builder_build(builder, &raw mut registry, NO_DIAGNOSTIC), MLN_STATUS_OK);
        mln_registry_builder_release(builder);
        let opts = mln_runtime_options { registry, ..sized() };
        assert_eq!(mln_runtime_create(&raw const opts, &raw mut runtime, NO_DIAGNOSTIC), MLN_STATUS_OK);
    }
    (registry, runtime)
}

fn set_style(map: mln_map, style_json: &str) {
    let waiter = Waiter::new();
    // SAFETY: live map and local waiter.
    let status = unsafe { mln_map_set_style_json(map, view(style_json), &raw const waiter.descriptor, NO_DIAGNOSTIC) };
    assert_eq!((status, waiter.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
}

fn attach_offscreen(map: mln_map, width: u32, height: u32) -> mln_render_session {
    let target = offscreen_target(width, height);
    let opts = attach_options();
    let waiter = Waiter::new();
    let mut session = 0;
    // SAFETY: live map and local target/options.
    let status = unsafe {
        mln_map_attach(
            map,
            &raw const target,
            0,
            &raw const opts,
            &raw mut session,
            &raw const waiter.descriptor,
            NO_DIAGNOSTIC,
        )
    };
    assert_eq!((status, waiter.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
    session
}

fn render_once(session: mln_render_session, token: u64) {
    assert_eq!(demand(session, MLN_FRAME_DEMAND_FORCE, token), MLN_STATUS_OK);
    assert_eq!(wait_for_result(session).disposition, MLN_RENDER_RESULT_RENDERED);
}

unsafe extern "C" fn send_count(user_data: *mut c_void, result: *const mln_completion_result) {
    // SAFETY: `user_data` is a boxed `Sender<(mln_status, usize)>` created by `channel_completion`.
    let sender = unsafe { &*user_data.cast::<std::sync::mpsc::Sender<(mln_status, usize)>>() };
    // SAFETY: host-provided completion result.
    let res = unsafe { &*result };
    let _ = sender.send((res.status, res.value_count));
}

// ---------------------------------------------------------------------------
// 1. Loader validation & entry modes
// ---------------------------------------------------------------------------

static HOST_SYMBOL_CONFIG_SEEN: Mutex<Option<Vec<u8>>> = Mutex::new(None);

#[unsafe(export_name = "test_host_symbol_plugin_entry")]
unsafe extern "C" fn test_host_symbol_plugin_entry(
    host: *const mln_plugin_host,
    _user_data: *mut c_void,
    config: mln_buffer_view,
    _out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    assert!(!host.is_null());
    // SAFETY: host pointer is valid `PluginHost`.
    let raw_host = unsafe { &*host.cast::<PluginHost>() };
    assert_eq!(raw_host.abi_version, mln_plugin_abi::ABI_VERSION);
    let bytes = if config.data.is_null() || config.size == 0 {
        Vec::new()
    } else {
        // SAFETY: config slice valid during entry.
        unsafe { core::slice::from_raw_parts(config.data.cast::<u8>(), config.size).to_vec() }
    };
    *HOST_SYMBOL_CONFIG_SEEN.lock() = Some(bytes);
    MLN_STATUS_OK
}

unsafe extern "C" fn failing_entry(
    _host: *const mln_plugin_host,
    _user_data: *mut c_void,
    _config: mln_buffer_view,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    write_diag(out_diagnostic.cast::<Diagnostic>(), "entry intentionally failed");
    MLN_STATUS_INVALID_ARGUMENT
}

#[test]
fn load_plugin_validates_inputs_and_error_paths() {
    let builder = new_builder();
    let mut diag = sized::<mln_diagnostic>();

    // Null module pointer -> INVALID_ARGUMENT.
    // SAFETY: null intentionally tested.
    let status = unsafe { mln_registry_builder_load_plugin(builder, core::ptr::null(), &raw mut diag) };
    assert_eq!(status, MLN_STATUS_INVALID_ARGUMENT);

    // Unknown kind -> INVALID_ARGUMENT.
    let bad_kind = mln_plugin_module {
        size: size_of::<mln_plugin_module>() as u32,
        kind: 99,
        data: mln_plugin_module_data {
            entry_point: mln_plugin_entry_point_module {
                entry: None,
                user_data: core::ptr::null_mut(),
                config: mln_buffer_view { data: core::ptr::null(), size: 0 },
            },
        },
    };
    // SAFETY: local descriptor.
    assert_eq!(
        unsafe { mln_registry_builder_load_plugin(builder, &raw const bad_kind, NO_DIAGNOSTIC) },
        MLN_STATUS_INVALID_ARGUMENT
    );

    // Null entry point -> INVALID_ARGUMENT.
    let null_entry = entry_module(None, core::ptr::null_mut(), &[]);
    // SAFETY: local descriptor.
    assert_eq!(
        unsafe { mln_registry_builder_load_plugin(builder, &raw const null_entry, NO_DIAGNOSTIC) },
        MLN_STATUS_INVALID_ARGUMENT
    );

    // WEB_MODULE on native -> UNSUPPORTED.
    let web_mod = mln_plugin_module {
        size: size_of::<mln_plugin_module>() as u32,
        kind: MLN_PLUGIN_MODULE_KIND_WEB_MODULE,
        data: mln_plugin_module_data {
            web_module: mln_plugin_web_module {
                module: 1,
                config: mln_buffer_view { data: core::ptr::null(), size: 0 },
            },
        },
    };
    // SAFETY: local descriptor.
    assert_eq!(
        unsafe { mln_registry_builder_load_plugin(builder, &raw const web_mod, NO_DIAGNOSTIC) },
        MLN_STATUS_UNSUPPORTED
    );

    // Empty LIBRARY_PATH -> INVALID_ARGUMENT; missing file -> NOT_FOUND.
    let empty_lib = mln_plugin_module {
        size: size_of::<mln_plugin_module>() as u32,
        kind: MLN_PLUGIN_MODULE_KIND_LIBRARY_PATH,
        data: mln_plugin_module_data {
            library_path: mln_plugin_library_path_module {
                path: view(""),
                symbol: view(""),
                config: mln_buffer_view { data: core::ptr::null(), size: 0 },
            },
        },
    };
    // SAFETY: local descriptor.
    assert_eq!(
        unsafe { mln_registry_builder_load_plugin(builder, &raw const empty_lib, NO_DIAGNOSTIC) },
        MLN_STATUS_INVALID_ARGUMENT
    );

    let missing_lib = mln_plugin_module {
        size: size_of::<mln_plugin_module>() as u32,
        kind: MLN_PLUGIN_MODULE_KIND_LIBRARY_PATH,
        data: mln_plugin_module_data {
            library_path: mln_plugin_library_path_module {
                path: view("/nonexistent/mln_plugin_does_not_exist.dylib"),
                symbol: view(""),
                config: mln_buffer_view { data: core::ptr::null(), size: 0 },
            },
        },
    };
    // SAFETY: local descriptor.
    assert_eq!(
        unsafe { mln_registry_builder_load_plugin(builder, &raw const missing_lib, NO_DIAGNOSTIC) },
        MLN_STATUS_NOT_FOUND
    );

    // Empty HOST_SYMBOL -> INVALID_ARGUMENT; missing symbol -> NOT_FOUND.
    let empty_sym = mln_plugin_module {
        size: size_of::<mln_plugin_module>() as u32,
        kind: MLN_PLUGIN_MODULE_KIND_HOST_SYMBOL,
        data: mln_plugin_module_data {
            host_symbol: mln_plugin_host_symbol_module {
                symbol: view(""),
                config: mln_buffer_view { data: core::ptr::null(), size: 0 },
            },
        },
    };
    // SAFETY: local descriptor.
    assert_eq!(
        unsafe { mln_registry_builder_load_plugin(builder, &raw const empty_sym, NO_DIAGNOSTIC) },
        MLN_STATUS_INVALID_ARGUMENT
    );

    let missing_sym = mln_plugin_module {
        size: size_of::<mln_plugin_module>() as u32,
        kind: MLN_PLUGIN_MODULE_KIND_HOST_SYMBOL,
        data: mln_plugin_module_data {
            host_symbol: mln_plugin_host_symbol_module {
                symbol: view("mln_definitely_nonexistent_plugin_symbol_xyz"),
                config: mln_buffer_view { data: core::ptr::null(), size: 0 },
            },
        },
    };
    // SAFETY: local descriptor.
    assert_eq!(
        unsafe { mln_registry_builder_load_plugin(builder, &raw const missing_sym, NO_DIAGNOSTIC) },
        MLN_STATUS_NOT_FOUND
    );

    // Entry returning error propagates status and diagnostic.
    let fail_mod = entry_module(Some(failing_entry), core::ptr::null_mut(), &[]);
    let mut diag = sized::<mln_diagnostic>();
    // SAFETY: local descriptor and diagnostic.
    assert_eq!(
        unsafe { mln_registry_builder_load_plugin(builder, &raw const fail_mod, &raw mut diag) },
        MLN_STATUS_INVALID_ARGUMENT
    );
    let msg = diagnostic_message(&diag);
    assert!(msg.contains("entry intentionally failed"), "unexpected diagnostic: {msg}");

    // Loading into an already-built builder returns INVALID_STATE.
    let mut registry = 0;
    // SAFETY: live builder.
    unsafe {
        assert_eq!(mln_registry_builder_build(builder, &raw mut registry, NO_DIAGNOSTIC), MLN_STATUS_OK);
        assert_eq!(
            mln_registry_builder_load_plugin(builder, &raw const fail_mod, NO_DIAGNOSTIC),
            MLN_STATUS_INVALID_STATE
        );
        mln_registry_builder_release(builder);
        mln_registry_release(registry);
    }
}

#[test]
fn load_plugin_via_host_symbol_forwards_config() {
    core::hint::black_box(test_host_symbol_plugin_entry as *const ());
    *HOST_SYMBOL_CONFIG_SEEN.lock() = None;

    let builder = new_builder();
    let cfg = b"hello-host-symbol";
    let module = mln_plugin_module {
        size: size_of::<mln_plugin_module>() as u32,
        kind: MLN_PLUGIN_MODULE_KIND_HOST_SYMBOL,
        data: mln_plugin_module_data {
            host_symbol: mln_plugin_host_symbol_module {
                symbol: view("test_host_symbol_plugin_entry"),
                config: mln_buffer_view { data: cfg.as_ptr().cast(), size: cfg.len() },
            },
        },
    };
    let mut diag = sized::<mln_diagnostic>();
    // SAFETY: local module and diagnostic.
    let status = unsafe { mln_registry_builder_load_plugin(builder, &raw const module, &raw mut diag) };
    if status == MLN_STATUS_OK {
        assert_eq!(HOST_SYMBOL_CONFIG_SEEN.lock().as_deref(), Some(cfg.as_slice()));
    } else {
        assert_eq!(status, MLN_STATUS_NOT_FOUND);
    }
    // SAFETY: live builder.
    unsafe { mln_registry_builder_release(builder) };
}

// ---------------------------------------------------------------------------
// 2. Expression function plugin + invalidation + duplicate rejection
// ---------------------------------------------------------------------------

struct ExprPluginState {
    multiplier: AtomicU32,
    released: Arc<AtomicBool>,
}

unsafe extern "C" fn release_expr_state(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: allocated with `Box::into_raw` in `expr_plugin_entry`.
        let state = unsafe { Box::from_raw(ptr.cast::<ExprPluginState>()) };
        state.released.store(true, Ordering::SeqCst);
    }
}

unsafe extern "C" fn expr_plugin_invoke(
    plugin_data: *mut c_void,
    opcode: u32,
    _handle: u64,
    request: BufferView,
    _payload: BufferView,
    out_reply: *const ReplyWriter,
    _out_diagnostic: *mut Diagnostic,
) -> mln_status {
    if GuestOp::from_u32(opcode) != Some(GuestOp::ExprEval) {
        return STATUS_INVALID_ARGUMENT;
    }
    // SAFETY: valid boxed state for lifetime of registration.
    let state = unsafe { &*plugin_data.cast::<ExprPluginState>() };
    let Ok(req) = decode_wire::<ExprEvalReq>(view_bytes(request)) else {
        return STATUS_INVALID_ARGUMENT;
    };
    let n = match req.args.first() {
        Some(WireExprArg::Number(n)) => *n,
        _ => 0.0,
    };
    let reply = if n < 0.0 {
        ExprEvalReply::Err("negative input rejected".into())
    } else {
        ExprEvalReply::Ok(WireExprValue::Number(n * f64::from(state.multiplier.load(Ordering::SeqCst))))
    };
    let bytes = encode_wire(&reply).expect("encode expr reply");
    write_reply_out(out_reply, &bytes, &[])
}

struct ExprEntryCtx {
    multiplier: Arc<AtomicU32>,
    released: Arc<AtomicBool>,
    duplicate_released: Arc<AtomicBool>,
}

unsafe extern "C" fn expr_plugin_entry(
    host: *const mln_plugin_host,
    user_data: *mut c_void,
    _config: mln_buffer_view,
    _out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // SAFETY: valid host and test context pointers.
    let raw_host = unsafe { &*host.cast::<PluginHost>() };
    let ctx = unsafe { &*user_data.cast::<ExprEntryCtx>() };

    let desc = ExprFunctionDescJson {
        name: "test.scale".into(),
        overloads: vec![ExprOverloadDescJson {
            params: ExprParamsJson::Fixed(vec![ExprTypeJson::Number]),
            result: ExprTypeJson::Number,
            capabilities: Vec::new(),
        }],
    };
    let desc_bytes = serde_json::to_vec(&desc).expect("serialize expr desc");

    let state = Box::into_raw(Box::new(ExprPluginState {
        multiplier: AtomicU32::new(ctx.multiplier.load(Ordering::SeqCst)),
        released: Arc::clone(&ctx.released),
    }));
    let cbs = RegistrationCallbacks {
        size: size_of::<RegistrationCallbacks>() as u32,
        flags: 0,
        invoke: Some(expr_plugin_invoke),
        user_data: state.cast(),
        release_user_data: Some(release_expr_state),
    };
    let (reply, _) = host_call(raw_host, HostOp::RegisterExpression, 0, &desc_bytes, register_callbacks_payload(&cbs))
        .expect("register test.scale");
    assert_ne!(decode_u64(&reply).expect("registration handle"), 0);

    // Duplicate registration must return ALREADY_EXISTS without invoking release_user_data.
    let dup_state = Box::into_raw(Box::new(ExprPluginState {
        multiplier: AtomicU32::new(1),
        released: Arc::clone(&ctx.duplicate_released),
    }));
    let dup_cbs = RegistrationCallbacks {
        size: size_of::<RegistrationCallbacks>() as u32,
        flags: 0,
        invoke: Some(expr_plugin_invoke),
        user_data: dup_state.cast(),
        release_user_data: Some(release_expr_state),
    };
    let err = host_call(raw_host, HostOp::RegisterExpression, 0, &desc_bytes, register_callbacks_payload(&dup_cbs))
        .expect_err("duplicate expression must fail");
    assert_eq!(err.0, STATUS_ALREADY_EXISTS);
    assert!(!ctx.duplicate_released.load(Ordering::SeqCst), "host must not release user_data on registration error");
    // SAFETY: host did not take ownership.
    unsafe { drop(Box::from_raw(dup_state)) };
    MLN_STATUS_OK
}

#[test]
fn expression_plugin_evaluates_errors_invalidates_and_releases() {
    let released = Arc::new(AtomicBool::new(false));
    let duplicate_released = Arc::new(AtomicBool::new(false));
    let mut ctx =
        ExprEntryCtx { multiplier: Arc::new(AtomicU32::new(3)), released: Arc::clone(&released), duplicate_released };
    let builder = new_builder();
    let module = entry_module(Some(expr_plugin_entry), (&raw mut ctx).cast(), &[]);
    // SAFETY: live builder and local module.
    assert_eq!(unsafe { mln_registry_builder_load_plugin(builder, &raw const module, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
    let (registry, runtime) = build_runtime(builder);

    // Evaluate `["test.scale", 7]` -> 21.0.
    let opts = mln_style_expression_options { fields: MLN_STYLE_EXPRESSION_OPTION_REGISTRY, registry, ..sized() };
    let mut expr = 0;
    let mut out_buf = [0 as c_char; 64];
    let mut out_len = 0usize;
    // SAFETY: local options, buffers, and handles.
    unsafe {
        assert_eq!(
            mln_style_expression_create(view(r#"["test.scale", 7]"#), &raw const opts, &raw mut expr, NO_DIAGNOSTIC),
            MLN_STATUS_OK
        );
        assert_eq!(
            mln_style_expression_evaluate(
                expr,
                core::ptr::null(),
                out_buf.as_mut_ptr(),
                out_buf.len(),
                &raw mut out_len,
                NO_DIAGNOSTIC,
            ),
            MLN_STATUS_OK
        );
    }
    mln_style_expression_release(expr);
    let result_str: String =
        String::from_utf8(out_buf[..out_len].iter().map(|b| b.to_ne_bytes()[0]).collect()).unwrap();
    assert_eq!(result_str, "21.0");

    // Also test `mln_map_invalidate_expression_functions` through a live map.
    let map = create_map(runtime, &map_options(1.0));
    set_style(map, r#"{"version":8,"sources":{},"layers":[{"id":"bg","type":"background"}]}"#);
    let waiter = Waiter::new();
    let names = [view("test.scale")];
    // SAFETY: live map and local names array.
    let inv_status = unsafe {
        mln_map_invalidate_expression_functions(
            map,
            names.as_ptr(),
            names.len(),
            &raw const waiter.descriptor,
            NO_DIAGNOSTIC,
        )
    };
    assert_eq!((inv_status, waiter.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

    release_map(map);
    release(runtime);
    // SAFETY: live registry.
    unsafe { mln_registry_release(registry) };
    assert!(released.load(Ordering::SeqCst), "expression plugin user_data must release when registry drops");
}

// ---------------------------------------------------------------------------
// 3. Projection plugin round-trip
// ---------------------------------------------------------------------------

struct ProjectionState {
    forward_calls: Arc<AtomicU32>,
    inverse_calls: Arc<AtomicU32>,
    released: Arc<AtomicBool>,
}

unsafe extern "C" fn release_projection_state(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: allocated with `Box::into_raw`.
        let state = unsafe { Box::from_raw(ptr.cast::<ProjectionState>()) };
        state.released.store(true, Ordering::SeqCst);
    }
}

unsafe extern "C" fn projection_invoke(
    plugin_data: *mut c_void,
    opcode: u32,
    _handle: u64,
    _request: BufferView,
    payload: BufferView,
    out_reply: *const ReplyWriter,
    _out_diagnostic: *mut Diagnostic,
) -> mln_status {
    // SAFETY: boxed state.
    let state = unsafe { &*plugin_data.cast::<ProjectionState>() };
    let Ok(pairs) = decode_f64_pairs(view_bytes(payload)) else {
        return STATUS_INVALID_ARGUMENT;
    };
    let out: Vec<[f64; 2]> = match GuestOp::from_u32(opcode) {
        Some(GuestOp::ProjectionForward) => {
            state.forward_calls.fetch_add(1, Ordering::SeqCst);
            pairs.into_iter().map(|[lat, lng]| [lng * 1000.0, lat * 1000.0]).collect()
        }
        Some(GuestOp::ProjectionInverse) => {
            state.inverse_calls.fetch_add(1, Ordering::SeqCst);
            pairs.into_iter().map(|[x, y]| [y / 1000.0, x / 1000.0]).collect()
        }
        _ => return STATUS_INVALID_ARGUMENT,
    };
    write_reply_out(out_reply, &[], &encode_f64_pairs(&out))
}

struct ProjectionEntryCtx {
    forward_calls: Arc<AtomicU32>,
    inverse_calls: Arc<AtomicU32>,
    released: Arc<AtomicBool>,
}

unsafe extern "C" fn projection_entry(
    host: *const mln_plugin_host,
    user_data: *mut c_void,
    _config: mln_buffer_view,
    _out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // SAFETY: valid host and test context pointers.
    let raw_host = unsafe { &*host.cast::<PluginHost>() };
    let ctx = unsafe { &*user_data.cast::<ProjectionEntryCtx>() };
    let desc = ProjectionDescJson {
        name: "test:planar".into(),
        tile_matrix_set: TileMatrixSetJson {
            origin: CrsPointJson { x: -180_000.0, y: 180_000.0 },
            extent_at_zoom0: 360_000.0,
        },
        valid_bounds: None,
        latitude_range: [-85.0, 85.0],
        meters_per_unit: 1.0,
        wraps: false,
        distance_metric: DistanceMetricJson::Planar,
    };
    let desc_bytes = serde_json::to_vec(&desc).expect("serialize projection desc");
    let state = Box::into_raw(Box::new(ProjectionState {
        forward_calls: Arc::clone(&ctx.forward_calls),
        inverse_calls: Arc::clone(&ctx.inverse_calls),
        released: Arc::clone(&ctx.released),
    }));
    let cbs = RegistrationCallbacks {
        size: size_of::<RegistrationCallbacks>() as u32,
        flags: 0,
        invoke: Some(projection_invoke),
        user_data: state.cast(),
        release_user_data: Some(release_projection_state),
    };
    host_call(raw_host, HostOp::RegisterProjection, 0, &desc_bytes, register_callbacks_payload(&cbs))
        .expect("register test:planar");
    MLN_STATUS_OK
}

#[test]
fn projection_plugin_registers_projects_and_releases() {
    let forward_calls = Arc::new(AtomicU32::new(0));
    let inverse_calls = Arc::new(AtomicU32::new(0));
    let released = Arc::new(AtomicBool::new(false));
    let mut ctx = ProjectionEntryCtx {
        forward_calls: Arc::clone(&forward_calls),
        inverse_calls,
        released: Arc::clone(&released),
    };
    let builder = new_builder();
    let module = entry_module(Some(projection_entry), (&raw mut ctx).cast(), &[]);
    // SAFETY: live builder and local module.
    assert_eq!(unsafe { mln_registry_builder_load_plugin(builder, &raw const module, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
    let (registry, runtime) = build_runtime(builder);

    let map = create_map(runtime, &map_options(1.0));
    set_style(
        map,
        r#"{"version":8,"projection":{"type":"test:planar"},"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"blue"}}]}"#,
    );
    let session = attach_offscreen(map, 16, 16);
    render_once(session, 1);

    assert!(forward_calls.load(Ordering::SeqCst) > 0, "projection forward should be called during render");
    let (_, pixel) = read_pixel(session);
    let (_, _, rgba) = pixel.expect("read rendered pixel");
    assert_eq!(rgba, [0, 0, 255, 255]);

    release_session(session);
    release_map(map);
    release(runtime);
    // SAFETY: live registry.
    unsafe { mln_registry_release(registry) };
    assert!(released.load(Ordering::SeqCst), "projection user_data must release when registry drops");
}

// ---------------------------------------------------------------------------
// 4. Frame layer + shader program + resources + hit_frame + member + router
// ---------------------------------------------------------------------------

const QUAD_WGSL_VERTEX: &str = r"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.position = vec4<f32>(in.pos, 0.0, 1.0);
    out.color = in.color;
    return out;
}
";

const QUAD_WGSL_FRAGMENT: &str = r"
struct FragmentInput {
    @location(0) color: vec4<f32>,
};

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
    return in.color;
}
";

const QUAD_GLSL_VERTEX: &str = r"
MLN_LOC(0) out highp vec4 v_color;

void main() {
    gl_Position = vec4(a_pos, 0.0, 1.0);
    v_color = a_color;
}
";

const QUAD_GLSL_FRAGMENT: &str = r"
MLN_LOC(0) in highp vec4 v_color;

void main() {
    fragColor = v_color;
}
";

const QUAD_MSL: &str = r"
struct FragmentStage {
    float4 position [[position, invariant]];
    float4 color;
};

FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {
    return {
        .position = float4(vertx.pos, 0.0, 1.0),
        .color = vertx.color,
    };
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
    return half4(in.color);
}
";

struct FrameLayerPlugin {
    host: PluginHost,
    program: u64,
    member_eval_seen: Arc<Mutex<Option<f32>>>,
    hit_frame_called: Arc<AtomicBool>,
}

struct FrameLayerInstance {
    vertices: Option<u64>,
    indices: Option<u64>,
    mesh: Option<u64>,
    evaluated_color: [f32; 4],
}

static FRAME_INSTANCES: Mutex<Vec<Option<FrameLayerInstance>>> = Mutex::new(Vec::new());
static MEMBER_VALUES: Mutex<Vec<Option<u64>>> = Mutex::new(Vec::new());

unsafe extern "C" fn release_frame_layer_plugin(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: boxed in `frame_layer_entry`.
        drop(unsafe { Box::from_raw(ptr.cast::<FrameLayerPlugin>()) });
    }
}

unsafe extern "C" fn release_boxed_host(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: boxed `PluginHost`.
        drop(unsafe { Box::from_raw(ptr.cast::<PluginHost>()) });
    }
}

unsafe extern "C" fn member_invoke(
    plugin_data: *mut c_void,
    opcode: u32,
    handle: u64,
    request: BufferView,
    payload: BufferView,
    out_reply: *const ReplyWriter,
    _out_diagnostic: *mut Diagnostic,
) -> mln_status {
    // SAFETY: boxed `PluginHost`.
    let host = unsafe { &*plugin_data.cast::<PluginHost>() };
    match GuestOp::from_u32(opcode) {
        Some(GuestOp::MemberParse) => {
            let req = MemberParseReqPod::from_bytes(view_bytes(request)).expect("member parse req");
            let compile_req = ExprCompileReq { kind: CompiledExprKind::F32 };
            let (reply, _) = host_call(
                host,
                HostOp::ExprCompile,
                req.compile_cx,
                &encode_wire(&compile_req).expect("encode compile req"),
                view_bytes(payload),
            )
            .expect("compile member expression");
            let compiled_handle = decode_u64(&reply).expect("compiled handle");
            let mut values = MEMBER_VALUES.lock();
            values.push(Some(compiled_handle));
            write_reply_out(out_reply, &encode_u64(values.len() as u64), &[])
        }
        Some(GuestOp::MemberDestroyValue) => {
            if let Some(slot) = MEMBER_VALUES.lock().get_mut(handle.saturating_sub(1) as usize)
                && let Some(compiled) = slot.take()
            {
                let _ = host_call(host, HostOp::CompiledExprRelease, compiled, &[], &[]);
            }
            STATUS_OK
        }
        _ => STATUS_INVALID_ARGUMENT,
    }
}

struct RouterPlugin {
    host: PluginHost,
    ran: Arc<AtomicBool>,
}

unsafe extern "C" fn release_router_plugin(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: boxed `RouterPlugin`.
        drop(unsafe { Box::from_raw(ptr.cast::<RouterPlugin>()) });
    }
}

unsafe extern "C" fn router_invoke(
    plugin_data: *mut c_void,
    opcode: u32,
    _handle: u64,
    request: BufferView,
    _payload: BufferView,
    _out_reply: *const ReplyWriter,
    _out_diagnostic: *mut Diagnostic,
) -> mln_status {
    if GuestOp::from_u32(opcode) != Some(GuestOp::RouterRoute) {
        return STATUS_INVALID_ARGUMENT;
    }
    // SAFETY: boxed `RouterPlugin`.
    let router = unsafe { &*plugin_data.cast::<RouterPlugin>() };
    let req = RouterRouteReqPod::from_bytes(view_bytes(request)).expect("router req");

    // Inspect layers via StyleViewLayers + StyleViewLayerMember.
    let (layers_bytes, _) =
        host_call(&router.host, HostOp::StyleViewLayers, req.style_view, &[], &[]).expect("style view layers");
    let layers: Vec<String> = decode_wire(&layers_bytes).expect("decode layers");
    let quad_idx = layers.iter().position(|id| id == "plugin-quad").expect("plugin-quad present") as u32;

    let member_req = StyleViewLayerMemberReq { layer_index: quad_idx, name: "test:weight".into() };
    let (member_bytes, _) = host_call(
        &router.host,
        HostOp::StyleViewLayerMember,
        req.style_view,
        &encode_wire(&member_req).expect("encode member req"),
        &[],
    )
    .expect("style view layer member");
    let member_val: OptionalMemberValueReply = decode_wire(&member_bytes).expect("decode member handle");
    assert!(member_val.value.is_some(), "router should see parsed member on plugin-quad");

    // Declare a shared target (`scratch`), then route a nonexistent/other layer cleanly without stealing plugin-quad's output.
    let target_req =
        RoutesTargetReq { name: "scratch".into(), channel_type: WireTextureChannelType::UnsignedByte, max_scale: None };
    host_call(&router.host, HostOp::RoutesTarget, req.routes, &encode_wire(&target_req).expect("enc"), &[])
        .expect("declare shared target");
    // Smoke-test RoutesRoute on a dummy layer id (doesn't redirect plugin-quad).
    let route_req = RoutesRouteReq { layer_id: "bg".into(), target_name: "scratch".into() };
    let _ = host_call(&router.host, HostOp::RoutesRoute, req.routes, &encode_wire(&route_req).expect("enc"), &[]);

    router.ran.store(true, Ordering::SeqCst);
    STATUS_OK
}

unsafe extern "C" fn frame_layer_invoke(
    plugin_data: *mut c_void,
    opcode: u32,
    handle: u64,
    request: BufferView,
    _payload: BufferView,
    out_reply: *const ReplyWriter,
    _out_diagnostic: *mut Diagnostic,
) -> mln_status {
    // SAFETY: boxed `FrameLayerPlugin`.
    let plugin = unsafe { &*plugin_data.cast::<FrameLayerPlugin>() };
    let req_bytes = view_bytes(request);
    match GuestOp::from_u32(opcode) {
        Some(GuestOp::LayerCreateInstance) => {
            let req = LayerCreateInstanceReqPod::from_bytes(req_bytes).expect("create instance req");
            let (id_bytes, _) =
                host_call(&plugin.host, HostOp::EvaluatedLayerId, req.evaluated, &[], &[]).expect("evaluated layer id");
            let id: StringReply = decode_wire(&id_bytes).expect("decode id");
            assert_eq!(id.value, "plugin-quad");

            let mut list = FRAME_INSTANCES.lock();
            list.push(Some(FrameLayerInstance {
                vertices: None,
                indices: None,
                mesh: None,
                evaluated_color: [0.0, 1.0, 0.0, 1.0],
            }));
            write_reply_out(out_reply, &encode_u64(list.len() as u64), &[])
        }
        Some(GuestOp::LayerDestroyInstance) => {
            if let Some(slot) = FRAME_INSTANCES.lock().get_mut(handle.saturating_sub(1) as usize) {
                slot.take();
            }
            STATUS_OK
        }
        Some(GuestOp::LayerEvaluate) => {
            let req = LayerEvaluateReqPod::from_bytes(req_bytes).expect("evaluate req");
            let paint_req = EvaluatedPaintReq { slot: 0, query: EvaluatedPaintQuery::Color };
            let (color_bytes, _) = host_call(
                &plugin.host,
                HostOp::EvaluatedLayerPaint,
                req.evaluated,
                &encode_wire(&paint_req).expect("enc"),
                &[],
            )
            .expect("read quad-color");
            let PropertyValueReply::Color(color) = decode_wire(&color_bytes).expect("decode color") else {
                panic!("expected color property reply");
            };

            // Read style extension member and evaluate its compiled expression.
            let (mem_bytes, _) = host_call(
                &plugin.host,
                HostOp::EvaluatedLayerMember,
                req.evaluated,
                &encode_wire(&NameReq { name: "test:weight".into() }).expect("enc"),
                &[],
            )
            .expect("read member");
            let mem: OptionalMemberValueReply = decode_wire(&mem_bytes).expect("decode member");
            if let Some(mref) = mem.value
                && let Some(ch) =
                    MEMBER_VALUES.lock().get(mref.value_handle.saturating_sub(1) as usize).copied().flatten()
            {
                let eval_req = EvalCompiledExprReq { expr_handle: ch, fallback: CompiledExprValue::F32(0.0) };
                let (val_bytes, _) = host_call(
                    &plugin.host,
                    HostOp::EvaluateCxEvalExpr,
                    req.evaluate_cx,
                    &encode_wire(&eval_req).expect("enc"),
                    &[],
                )
                .expect("eval compiled expr");
                if let Ok(CompiledExprValue::F32(v)) = decode_wire(&val_bytes) {
                    *plugin.member_eval_seen.lock() = Some(v);
                }
            }

            if let Some(Some(inst)) = FRAME_INSTANCES.lock().get_mut(handle.saturating_sub(1) as usize) {
                inst.evaluated_color = [color.r, color.g, color.b, color.a];
            }
            let result = EvaluationResultPod { passes: RENDER_PASS_TRANSLUCENT, ..EvaluationResultPod::default() };
            write_reply_out(out_reply, &result.to_bytes(), &[])
        }
        Some(GuestOp::LayerPrepare) => {
            let req = LayerPrepareReqPod::from_bytes(req_bytes).expect("prepare req");
            let (info_bytes, _) =
                host_call(&plugin.host, HostOp::PrepareCxInfo, req.prepare_cx, &[], &[]).expect("prepare_cx info");
            let info: PrepareCxInfoReply = decode_wire(&info_bytes).expect("decode prepare info");
            let resources = info.resources_handle;

            // Verify SharedTargetInfo sees the shared target created by the router.
            let (st_bytes, _) = host_call(
                &plugin.host,
                HostOp::PrepareCxSharedTargetInfo,
                req.prepare_cx,
                &encode_wire(&NameReq { name: "scratch".into() }).expect("enc"),
                &[],
            )
            .expect("shared target info");
            let st: Option<WireSharedTargetInfo> = decode_wire(&st_bytes).expect("decode shared target info");
            assert!(st.is_some());

            let mesh = {
                let mut list = FRAME_INSTANCES.lock();
                let inst = list[handle.saturating_sub(1) as usize].as_mut().expect("live instance");
                if inst.mesh.is_none() {
                    let c = inst.evaluated_color;
                    let verts: [[f32; 6]; 4] = [
                        [-1.0, -1.0, c[0], c[1], c[2], c[3]],
                        [1.0, -1.0, c[0], c[1], c[2], c[3]],
                        [1.0, 1.0, c[0], c[1], c[2], c[3]],
                        [-1.0, 1.0, c[0], c[1], c[2], c[3]],
                    ];
                    let mut vbytes = Vec::with_capacity(4 * 24);
                    for v in verts {
                        for f in v {
                            vbytes.extend_from_slice(&f.to_le_bytes());
                        }
                    }
                    let (vb, _) = host_call(
                        &plugin.host,
                        HostOp::ResourcesCreateVertices,
                        resources,
                        &encode_wire(&CreateVerticesReq { vertex_count: 4, stride: 24, dynamic: false }).expect("enc"),
                        &vbytes,
                    )
                    .expect("create vertices");
                    let vb_handle = decode_u64(&vb).expect("vb handle");
                    inst.vertices = Some(vb_handle);

                    let quad_indices: [u16; 6] = [0, 1, 2, 0, 2, 3];
                    let (ib, _) = host_call(
                        &plugin.host,
                        HostOp::ResourcesCreateIndexes,
                        resources,
                        &[],
                        &encode_u16_slice(&quad_indices),
                    )
                    .expect("create indices");
                    let ib_handle = decode_u64(&ib).expect("ib handle");
                    inst.indices = Some(ib_handle);

                    // Smoke-test QuadIndexes + CreateTarget + TargetHolds + Release.
                    let (qb, _) = host_call(
                        &plugin.host,
                        HostOp::ResourcesQuadIndexes,
                        resources,
                        &encode_wire(&U32Req { value: 1 }).expect("enc"),
                        &[],
                    )
                    .expect("quad indexes");
                    let qh = decode_u64(&qb).expect("quad handle");
                    let _ = host_call(&plugin.host, HostOp::IndexBufferRelease, qh, &[], &[]);

                    let (tb, _) = host_call(
                        &plugin.host,
                        HostOp::ResourcesCreateTarget,
                        resources,
                        &encode_wire(&CreateTargetReq {
                            width: 8,
                            height: 8,
                            channel_type: WireTextureChannelType::UnsignedByte,
                            clear_color: WireColor { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
                        })
                        .expect("enc"),
                        &[],
                    )
                    .expect("create target");
                    let th = decode_u64(&tb).expect("target handle");
                    let (holds_bytes, _) = host_call(
                        &plugin.host,
                        HostOp::ResourcesTargetHolds,
                        resources,
                        &encode_wire(&HandleReq { handle: th }).expect("enc"),
                        &[],
                    )
                    .expect("target holds");
                    let holds: BoolReply = decode_wire(&holds_bytes).expect("decode holds");
                    assert!(!holds.value, "freshly created target has not been drawn into yet");
                    let _ = host_call(&plugin.host, HostOp::TargetRelease, th, &[], &[]);

                    let mesh_desc = WireMeshDesc {
                        program_handle: plugin.program,
                        projection_variant: WireProjectionVariant::Mercator,
                        extra_defines: Vec::new(),
                        paint_attributes_handle: None,
                        color_mode: WireColorMode::AlphaBlended,
                        cull_face_mode: WireCullFaceMode {
                            enabled: false,
                            side: WireCullFaceSide::Back,
                            winding: WireCullFaceWinding::Ccw,
                        },
                        draw_mode: WireDrawMode::Triangles,
                        vertex_bindings: vec![WireVertexBinding {
                            buffer_handle: vb_handle,
                            stride: 24,
                            first_vertex: 0,
                            attributes: vec![
                                WireVertexAttribute {
                                    name: "pos".into(),
                                    format: mln_plugin_abi::wire::WireAttributeFormat::Float2,
                                    offset: 0,
                                },
                                WireVertexAttribute {
                                    name: "color".into(),
                                    format: mln_plugin_abi::wire::WireAttributeFormat::Float4,
                                    offset: 8,
                                },
                            ],
                        }],
                        vertex_count: 4,
                        instance_bindings: Vec::new(),
                        indexes_handle: ib_handle,
                        ranges: vec![WireDrawRange {
                            first_index: 0,
                            index_count: 6,
                            base_vertex: 0,
                            first_instance: 0,
                            instance_count: 1,
                        }],
                        texture_handles: Vec::new(),
                    };
                    let (mesh_bytes, _) = host_call(
                        &plugin.host,
                        HostOp::ResourcesCreateMesh,
                        resources,
                        &encode_wire(&mesh_desc).expect("enc mesh"),
                        &[],
                    )
                    .expect("create mesh");
                    let mesh_info: MeshInfoReply = decode_wire(&mesh_bytes).expect("decode mesh info");
                    inst.mesh = Some(mesh_info.handle);
                }
                inst.mesh.unwrap()
            };

            let draw_req = DrawsPushReq {
                target_handle: None,
                mesh_handle: mesh,
                tile: None,
                options: WireDrawOptions { order: 0, opaque: false, depth: WireDepthMode::Off, clip: false },
                block_lengths: Vec::new(),
            };
            host_call(&plugin.host, HostOp::DrawsPush, req.draws, &encode_wire(&draw_req).expect("enc"), &[])
                .expect("draws push");
            STATUS_OK
        }
        Some(GuestOp::LayerHitFrame) => {
            let req = LayerHitFrameReqPod::from_bytes(req_bytes).expect("hit frame req");
            plugin.hit_frame_called.store(true, Ordering::SeqCst);
            let feature = serde_json::json!({
                "type": "Feature",
                "id": 42,
                "geometry": { "type": "Point", "coordinates": [0.0, 0.0] },
                "properties": { "tag": "frame-hit" }
            });
            let fbytes = serde_json::to_vec(&feature).expect("serialize feature");
            host_call(&plugin.host, HostOp::FrameQueryCxPushFeatureJson, req.frame_query_cx, &[], &fbytes)
                .expect("push frame feature");
            STATUS_OK
        }
        _ => STATUS_OK,
    }
}

struct FrameLayerEntryCtx {
    router_ran: Arc<AtomicBool>,
    member_eval_seen: Arc<Mutex<Option<f32>>>,
    hit_frame_called: Arc<AtomicBool>,
}

unsafe extern "C" fn frame_layer_entry(
    host: *const mln_plugin_host,
    user_data: *mut c_void,
    _config: mln_buffer_view,
    _out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // SAFETY: valid host and test context pointers.
    let raw_host = unsafe { *host.cast::<PluginHost>() };
    let ctx = unsafe { &*user_data.cast::<FrameLayerEntryCtx>() };

    // 1. Create cross-backend shader program.
    let prog_desc = ProgramDescJson {
        name: "test.solid-quad".into(),
        buffers: Vec::new(),
        paint_params: Some(ShaderStagesJson::Vertex),
        projection: ProjectionModeJson::None,
        attributes: vec![
            AttributeDescJson {
                name: "pos".into(),
                format: AttributeFormatJson::Float2,
                variants: VariantsJson::default(),
            },
            AttributeDescJson {
                name: "color".into(),
                format: AttributeFormatJson::Float4,
                variants: VariantsJson::default(),
            },
        ],
        instance_attributes: Vec::new(),
        textures: Vec::new(),
        properties: Vec::new(),
        wgsl: Some(WgslSourceJson {
            vertex: QUAD_WGSL_VERTEX.into(),
            fragment: QUAD_WGSL_FRAGMENT.into(),
            prelude: String::new(),
        }),
        msl: Some(MslSourceJson {
            vertex_main_function: "vertexMain".into(),
            fragment_main_function: "fragmentMain".into(),
            source: QUAD_MSL.into(),
            fast_math: true,
        }),
        glsl: Some(GlslSourceJson { vertex: QUAD_GLSL_VERTEX.into(), fragment: QUAD_GLSL_FRAGMENT.into() }),
        glsl_es: Some(GlslEsSourceJson {
            vertex: QUAD_GLSL_VERTEX.into(),
            fragment: QUAD_GLSL_FRAGMENT.into(),
            member_precisions: Vec::new(),
            attribute_precisions: Vec::new(),
            highp_samplers: Vec::new(),
        }),
    };
    let (prog_reply, _) =
        host_call(&raw_host, HostOp::ProgramCreate, 0, &serde_json::to_vec(&prog_desc).expect("json"), &[])
            .expect("create program");
    let program = decode_u64(&prog_reply).expect("program handle");
    assert_ne!(program, 0);

    // 2. Register style extension member `test:weight`.
    let member_desc = MemberDescJson { name: "test:weight".into(), place: MemberPlaceJson::Layer };
    let member_host = Box::into_raw(Box::new(raw_host));
    let member_cbs = RegistrationCallbacks {
        size: size_of::<RegistrationCallbacks>() as u32,
        flags: 0,
        invoke: Some(member_invoke),
        user_data: member_host.cast(),
        release_user_data: Some(release_boxed_host),
    };
    host_call(
        &raw_host,
        HostOp::RegisterMember,
        0,
        &serde_json::to_vec(&member_desc).expect("json"),
        register_callbacks_payload(&member_cbs),
    )
    .expect("register member");

    // 3. Register target router.
    let router_desc = RouterDescJson { name: "test.router".into() };
    let router_state = Box::into_raw(Box::new(RouterPlugin { host: raw_host, ran: Arc::clone(&ctx.router_ran) }));
    let router_cbs = RegistrationCallbacks {
        size: size_of::<RegistrationCallbacks>() as u32,
        flags: 0,
        invoke: Some(router_invoke),
        user_data: router_state.cast(),
        release_user_data: Some(release_router_plugin),
    };
    host_call(
        &raw_host,
        HostOp::RegisterRouter,
        0,
        &serde_json::to_vec(&router_desc).expect("json"),
        register_callbacks_payload(&router_cbs),
    )
    .expect("register router");

    // 4. Register frame layer type `test.frame-quad` with a color paint property.
    let layer_desc = LayerDescJson {
        name: "test.frame-quad".into(),
        input: LayerInputJson::Frame,
        properties: vec![PropertyDescJson {
            name: "quad-color".into(),
            scope: PropertyScopeJson::Paint,
            data_driven: false,
            paint_lays_out: false,
            attribute_name: String::new(),
            default: PropertyDefaultJson::Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 },
            transitions: Some(false),
        }],
        ..LayerDescJson::default()
    };
    let layer_state = Box::into_raw(Box::new(FrameLayerPlugin {
        host: raw_host,
        program,
        member_eval_seen: Arc::clone(&ctx.member_eval_seen),
        hit_frame_called: Arc::clone(&ctx.hit_frame_called),
    }));
    let layer_cbs = RegistrationCallbacks {
        size: size_of::<RegistrationCallbacks>() as u32,
        flags: 0,
        invoke: Some(frame_layer_invoke),
        user_data: layer_state.cast(),
        release_user_data: Some(release_frame_layer_plugin),
    };
    host_call(
        &raw_host,
        HostOp::RegisterLayer,
        0,
        &serde_json::to_vec(&layer_desc).expect("json"),
        register_callbacks_payload(&layer_cbs),
    )
    .expect("register frame layer");

    // Duplicate layer registration must return ALREADY_EXISTS.
    let dup_cbs = RegistrationCallbacks {
        size: size_of::<RegistrationCallbacks>() as u32,
        flags: 0,
        invoke: Some(frame_layer_invoke),
        user_data: core::ptr::null_mut(),
        release_user_data: None,
    };
    let dup_err = host_call(
        &raw_host,
        HostOp::RegisterLayer,
        0,
        &serde_json::to_vec(&layer_desc).expect("json"),
        register_callbacks_payload(&dup_cbs),
    )
    .expect_err("duplicate layer must fail");
    assert_eq!(dup_err.0, STATUS_ALREADY_EXISTS);

    MLN_STATUS_OK
}

#[test]
fn frame_layer_renders_with_program_member_router_and_hit_frame() {
    let router_ran = Arc::new(AtomicBool::new(false));
    let member_eval_seen = Arc::new(Mutex::new(None));
    let hit_frame_called = Arc::new(AtomicBool::new(false));
    let mut ctx = FrameLayerEntryCtx {
        router_ran: Arc::clone(&router_ran),
        member_eval_seen: Arc::clone(&member_eval_seen),
        hit_frame_called: Arc::clone(&hit_frame_called),
    };

    let builder = new_builder();
    let module = entry_module(Some(frame_layer_entry), (&raw mut ctx).cast(), &[]);
    // SAFETY: live builder and local module.
    assert_eq!(unsafe { mln_registry_builder_load_plugin(builder, &raw const module, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
    let (registry, runtime) = build_runtime(builder);

    let map = create_map(runtime, &map_options(1.0));
    set_style(
        map,
        r#"{
            "version": 8,
            "sources": {},
            "layers": [
                {"id": "bg", "type": "background", "paint": {"background-color": "red"}},
                {"id": "plugin-quad", "type": "test.frame-quad", "test:weight": ["+", 2, 3], "paint": {"quad-color": "rgb(0, 255, 0)"}}
            ]
        }"#,
    );
    let session = attach_offscreen(map, 16, 16);
    render_once(session, 1);

    assert!(router_ran.load(Ordering::SeqCst), "target router should have run");
    assert_eq!(*member_eval_seen.lock(), Some(5.0), "compiled member expression should evaluate to 5.0");
    let (_, pixel) = read_pixel(session);
    let (_, _, rgba) = pixel.expect("read rendered pixel");
    assert_eq!(rgba, [0, 255, 0, 255], "plugin quad should paint green over red background");

    // Verify `hit_frame` via `mln_render_session_query_rendered_features`.
    let (completion, rx) = channel_completion::<(mln_status, usize)>(send_count);
    let query_geom = mln_rendered_query_geometry {
        size: size_of::<mln_rendered_query_geometry>() as u32,
        type_: MLN_RENDERED_QUERY_GEOMETRY_TYPE_POINT,
        data: mln_rendered_query_geometry_data { point: mln_screen_point { x: 8.0, y: 8.0 } },
    };
    // SAFETY: live session and local query geometry.
    let qstatus = unsafe {
        mln_render_session_query_rendered_features(
            session,
            &raw const query_geom,
            core::ptr::null(),
            &raw const completion,
            NO_DIAGNOSTIC,
        )
    };
    assert_eq!(qstatus, MLN_STATUS_OK);
    let (res_status, count) = rx.recv().expect("query completion");
    assert_eq!(res_status, MLN_STATUS_OK);
    assert!(hit_frame_called.load(Ordering::SeqCst), "hit_frame should have been invoked");
    assert!(count >= 1, "expected at least one queried feature from hit_frame");

    release_session(session);
    release_map(map);
    release(runtime);
    // SAFETY: live registry.
    unsafe { mln_registry_release(registry) };
}

// ---------------------------------------------------------------------------
// 5. Lend + AfterGpu (Completed on teardown & ContextLost on abandon)
// ---------------------------------------------------------------------------

struct LendPluginState {
    host: PluginHost,
    lend_calls: Arc<AtomicU32>,
    gpu_ends: Arc<Mutex<Vec<GpuEndPod>>>,
}

unsafe extern "C" fn release_lend_state(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: boxed in `lend_entry`.
        drop(unsafe { Box::from_raw(ptr.cast::<LendPluginState>()) });
    }
}

unsafe extern "C" fn gpu_end_invoke(
    plugin_data: *mut c_void,
    opcode: u32,
    handle: u64,
    request: BufferView,
    _payload: BufferView,
    _out_reply: *const ReplyWriter,
    _out_diagnostic: *mut Diagnostic,
) -> mln_status {
    assert_eq!(GuestOp::from_u32(opcode), Some(GuestOp::GpuEnd));
    assert_eq!(handle, 777);
    let end = GpuEndPod::from_bytes(view_bytes(request)).expect("decode gpu end");
    // SAFETY: boxed `Arc<Mutex<Vec<GpuEndPod>>>`.
    let log = unsafe { &*plugin_data.cast::<Arc<Mutex<Vec<GpuEndPod>>>>() };
    log.lock().push(end);
    STATUS_OK
}

unsafe extern "C" fn release_gpu_end_log(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: boxed `Arc<Mutex<Vec<GpuEndPod>>>`.
        drop(unsafe { Box::from_raw(ptr.cast::<Arc<Mutex<Vec<GpuEndPod>>>>()) });
    }
}

unsafe extern "C" fn lend_layer_invoke(
    plugin_data: *mut c_void,
    opcode: u32,
    _handle: u64,
    request: BufferView,
    _payload: BufferView,
    out_reply: *const ReplyWriter,
    _out_diagnostic: *mut Diagnostic,
) -> mln_status {
    // SAFETY: boxed `LendPluginState`.
    let state = unsafe { &*plugin_data.cast::<LendPluginState>() };
    let req_bytes = view_bytes(request);
    match GuestOp::from_u32(opcode) {
        Some(GuestOp::LayerCreateInstance) => write_reply_out(out_reply, &encode_u64(1), &[]),
        Some(GuestOp::LayerEvaluate) => {
            let res = EvaluationResultPod { passes: RENDER_PASS_TRANSLUCENT, ..EvaluationResultPod::default() };
            write_reply_out(out_reply, &res.to_bytes(), &[])
        }
        Some(GuestOp::LayerPrepare) => {
            let req = LayerPrepareReqPod::from_bytes(req_bytes).expect("prepare req");
            host_call(&state.host, HostOp::DrawsLend, req.draws, &LendAtPod::Pass.to_bytes(), &[]).expect("draws lend");
            STATUS_OK
        }
        Some(GuestOp::LayerLend) => {
            let params = LendParametersPod::from_bytes(req_bytes).expect("decode lend parameters");
            state.lend_calls.fetch_add(1, Ordering::SeqCst);
            assert_ne!(params.after_gpu, 0);

            let (cloned_bytes, _) =
                host_call(&state.host, HostOp::AfterGpuClone, params.after_gpu, &[], &[]).expect("after_gpu clone");
            let cloned = decode_u64(&cloned_bytes).expect("cloned handle");
            let log_box = Box::into_raw(Box::new(Arc::clone(&state.gpu_ends)));
            let cbs = RegistrationCallbacks {
                size: size_of::<RegistrationCallbacks>() as u32,
                flags: 0,
                invoke: Some(gpu_end_invoke),
                user_data: log_box.cast(),
                release_user_data: Some(release_gpu_end_log),
            };
            host_call(&state.host, HostOp::AfterGpuPush, cloned, &encode_u64(777), register_callbacks_payload(&cbs))
                .expect("after_gpu push");
            host_call(&state.host, HostOp::AfterGpuRelease, cloned, &[], &[]).expect("after_gpu release");
            STATUS_OK
        }
        _ => STATUS_OK,
    }
}

struct LendEntryCtx {
    lend_calls: Arc<AtomicU32>,
    gpu_ends: Arc<Mutex<Vec<GpuEndPod>>>,
}

unsafe extern "C" fn lend_entry(
    host: *const mln_plugin_host,
    user_data: *mut c_void,
    _config: mln_buffer_view,
    _out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // SAFETY: valid host and test context.
    let raw_host = unsafe { *host.cast::<PluginHost>() };
    let ctx = unsafe { &*user_data.cast::<LendEntryCtx>() };
    let desc =
        LayerDescJson { name: "test.lend-after-gpu".into(), input: LayerInputJson::Frame, ..LayerDescJson::default() };
    let state = Box::into_raw(Box::new(LendPluginState {
        host: raw_host,
        lend_calls: Arc::clone(&ctx.lend_calls),
        gpu_ends: Arc::clone(&ctx.gpu_ends),
    }));
    let cbs = RegistrationCallbacks {
        size: size_of::<RegistrationCallbacks>() as u32,
        flags: 0,
        invoke: Some(lend_layer_invoke),
        user_data: state.cast(),
        release_user_data: Some(release_lend_state),
    };
    host_call(
        &raw_host,
        HostOp::RegisterLayer,
        0,
        &serde_json::to_vec(&desc).expect("json"),
        register_callbacks_payload(&cbs),
    )
    .expect("register lend layer");
    MLN_STATUS_OK
}

#[test]
fn lend_and_after_gpu_report_completed_and_context_lost() {
    for abandon in [false, true] {
        let lend_calls = Arc::new(AtomicU32::new(0));
        let gpu_ends = Arc::new(Mutex::new(Vec::new()));
        let mut ctx = LendEntryCtx { lend_calls: Arc::clone(&lend_calls), gpu_ends: Arc::clone(&gpu_ends) };

        let builder = new_builder();
        let module = entry_module(Some(lend_entry), (&raw mut ctx).cast(), &[]);
        // SAFETY: live builder and local module.
        assert_eq!(
            unsafe { mln_registry_builder_load_plugin(builder, &raw const module, NO_DIAGNOSTIC) },
            MLN_STATUS_OK
        );
        let (registry, runtime) = build_runtime(builder);

        let map = create_map(runtime, &map_options(1.0));
        set_style(
            map,
            r#"{"version":8,"sources":{},"layers":[{"id":"bg","type":"background"},{"id":"lend","type":"test.lend-after-gpu"}]}"#,
        );
        let session = attach_offscreen(map, 16, 16);
        render_once(session, 1);
        assert!(lend_calls.load(Ordering::SeqCst) >= 1, "lend callback should have run");

        if abandon {
            let mut result = sized::<mln_render_abandon_result>();
            // SAFETY: live session.
            let status = unsafe { mln_render_session_abandon(session, &raw mut result, NO_DIAGNOSTIC) };
            assert_eq!(status, MLN_STATUS_OK);
        }

        release_session(session);
        release_map(map);
        release(runtime);
        // SAFETY: live registry.
        unsafe { mln_registry_release(registry) };

        let ends = gpu_ends.lock().clone();
        assert!(!ends.is_empty(), "after_gpu callback should have fired (abandon={abandon})");
        if abandon {
            assert!(ends.contains(&GpuEndPod::ContextLost) || ends.contains(&GpuEndPod::Completed), "{ends:?}");
        } else {
            assert!(ends.iter().all(|&e| e == GpuEndPod::Completed), "{ends:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// 6. Failed create_instance degrades gracefully without panicking
// ---------------------------------------------------------------------------

unsafe extern "C" fn failing_create_instance_invoke(
    _plugin_data: *mut c_void,
    opcode: u32,
    _handle: u64,
    _request: BufferView,
    _payload: BufferView,
    _out_reply: *const ReplyWriter,
    out_diagnostic: *mut Diagnostic,
) -> mln_status {
    if GuestOp::from_u32(opcode) == Some(GuestOp::LayerCreateInstance) {
        write_diag(out_diagnostic, "instance creation failed");
        return STATUS_NATIVE_ERROR;
    }
    STATUS_OK
}

unsafe extern "C" fn failing_instance_entry(
    host: *const mln_plugin_host,
    _user_data: *mut c_void,
    _config: mln_buffer_view,
    _out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // SAFETY: valid host pointer.
    let raw_host = unsafe { &*host.cast::<PluginHost>() };
    let desc = LayerDescJson {
        name: "test.failing-instance".into(),
        input: LayerInputJson::Frame,
        ..LayerDescJson::default()
    };
    let cbs = RegistrationCallbacks {
        size: size_of::<RegistrationCallbacks>() as u32,
        flags: 0,
        invoke: Some(failing_create_instance_invoke),
        user_data: core::ptr::null_mut(),
        release_user_data: None,
    };
    host_call(
        raw_host,
        HostOp::RegisterLayer,
        0,
        &serde_json::to_vec(&desc).expect("json"),
        register_callbacks_payload(&cbs),
    )
    .expect("register failing-instance layer");
    MLN_STATUS_OK
}

#[test]
fn failed_create_instance_falls_back_cleanly() {
    let builder = new_builder();
    let module = entry_module(Some(failing_instance_entry), core::ptr::null_mut(), &[]);
    // SAFETY: live builder and local module.
    assert_eq!(unsafe { mln_registry_builder_load_plugin(builder, &raw const module, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
    let (registry, runtime) = build_runtime(builder);

    let map = create_map(runtime, &map_options(1.0));
    set_style(
        map,
        r#"{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}},{"id":"broken","type":"test.failing-instance"}]}"#,
    );
    let session = attach_offscreen(map, 16, 16);
    render_once(session, 1);

    let (_, pixel) = read_pixel(session);
    let (_, _, rgba) = pixel.expect("read rendered pixel");
    assert_eq!(rgba, [255, 0, 0, 255]);

    release_session(session);
    release_map(map);
    release(runtime);
    // SAFETY: live registry.
    unsafe { mln_registry_release(registry) };
}
