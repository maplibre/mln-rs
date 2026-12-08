//! Unit tests of the plugin host's handle tables, call scopes and checks.

use core::ffi::{CStr, c_void};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use mln_plugin_abi::encode_wire;
use mln_plugin_abi::json::{
    AttributeDescJson, AttributeFormatJson, GlslSourceJson, MslSourceJson, ProgramDescJson, ProjectionModeJson,
    ShaderStagesJson, VariantsJson, WgslSourceJson,
};
use mln_plugin_abi::opcodes::HostOp;
use mln_plugin_abi::pod::decode_u64;
use mln_plugin_abi::raw::{
    BufferView, Diagnostic, PluginHost, ReplyWriter, STATUS_INVALID_ARGUMENT, STATUS_OK, Status,
};
use mln_plugin_abi::wire::NameReq;
use parking_lot::Mutex;

use crate::api::registry::{PluginEntryPointModule, PluginModule, RegistryBuilder};
use crate::vocab::NativePointer;

type EntryFn = unsafe extern "C" fn(*const PluginHost, *mut c_void, BufferView, *mut Diagnostic) -> Status;

struct ReplyBuffer {
    reply: Vec<u8>,
    payload: Vec<u8>,
}

unsafe extern "C" fn capture_reply(context: *mut c_void, reply: BufferView, payload: BufferView) -> Status {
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

/// Calls the host as a plugin does, returning the reply and payload or the
/// status and diagnostic.
fn host_call(
    host: &PluginHost,
    op: HostOp,
    handle: u64,
    req: &[u8],
    payload: &[u8],
) -> Result<(Vec<u8>, Vec<u8>), (Status, String)> {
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
        // SAFETY: the host NUL-terminates the diagnostic's message.
        let msg = unsafe { CStr::from_ptr(diag.message.as_ptr()) }.to_string_lossy().into_owned();
        Err((status, msg))
    }
}

/// A plugin module of `entry`, which gets `user_data`.
fn entry_module(entry: EntryFn, user_data: *mut c_void) -> PluginModule {
    PluginModule::EntryPoint(PluginEntryPointModule {
        entry: NativePointer::new(entry as *mut c_void).expect("a function's address"),
        user_data: NativePointer::new(user_data),
        config: Vec::new(),
    })
}

fn new_builder() -> RegistryBuilder {
    let builder = RegistryBuilder::create();
    builder.register_builtins().unwrap();
    builder
}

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

struct SendHost(PluginHost);

// SAFETY: `native_host_call` and its host context are thread-safe.
unsafe impl Send for SendHost {}

#[test]
fn nested_call_scope_cannot_access_outer_borrowed_handles_or_registration() {
    use crate::plugin_host::{BorrowedEntry, CallScope, StagedLoad, lookup_borrowed, with_registration};

    let builder = mln_engine::RegistryBuilder::new();
    let mut staged = StagedLoad::default();
    let reg_scope = CallScope::enter_registration(&builder, &mut staged);
    assert!(with_registration(|_, _| Ok(())).is_ok());

    let dummy: u8 = 0;
    let outer_handle = reg_scope.register(BorrowedEntry::View((&raw const dummy).cast()));
    assert!(lookup_borrowed(outer_handle).is_some());

    {
        let inner_scope = CallScope::enter();
        assert!(
            lookup_borrowed(outer_handle).is_none(),
            "nested call frame must not resolve outer frame's borrowed handle"
        );
        assert!(
            with_registration(|_, _| Ok(())).is_err(),
            "nested call frame must not access outer registration scope"
        );
        let inner_handle = inner_scope.register(BorrowedEntry::View((&raw const dummy).cast()));
        assert!(lookup_borrowed(inner_handle).is_some());
    }

    // Outer frame is restored once the nested frame exits.
    assert!(lookup_borrowed(outer_handle).is_some());
    assert!(with_registration(|_, _| Ok(())).is_ok());
    drop(reg_scope);
}

struct HandleOwnerCtx {
    shared_program: Arc<std::sync::atomic::AtomicU64>,
    saved_host: Arc<Mutex<Option<SendHost>>>,
}

unsafe extern "C" fn owner_a_entry(
    host: *const PluginHost,
    user_data: *mut c_void,
    _config: BufferView,
    _out_diagnostic: *mut Diagnostic,
) -> Status {
    // SAFETY: valid host and context pointers.
    let raw_host = unsafe { *host.cast::<PluginHost>() };
    let ctx = unsafe { &*user_data.cast::<HandleOwnerCtx>() };
    let prog_desc = ProgramDescJson {
        name: "test.owner-isolation-prog".into(),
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
        glsl_es: None,
    };
    let (reply, _) = host_call(&raw_host, HostOp::ProgramCreate, 0, &serde_json::to_vec(&prog_desc).unwrap(), &[])
        .expect("owner A creates program");
    let prog = decode_u64(&reply).expect("program handle");
    ctx.shared_program.store(prog, Ordering::SeqCst);
    *ctx.saved_host.lock() = Some(SendHost(raw_host));
    STATUS_OK
}

unsafe extern "C" fn owner_b_entry(
    host: *const PluginHost,
    user_data: *mut c_void,
    _config: BufferView,
    _out_diagnostic: *mut Diagnostic,
) -> Status {
    // SAFETY: valid host and context pointers.
    let raw_host = unsafe { &*host.cast::<PluginHost>() };
    let ctx = unsafe { &*user_data.cast::<HandleOwnerCtx>() };
    let foreign_prog = ctx.shared_program.load(Ordering::SeqCst);
    let name_req = encode_wire(&NameReq { name: "missing".into() }).expect("encode");
    let err = host_call(raw_host, HostOp::ProgramBufferId, foreign_prog, &name_req, &[])
        .expect_err("plugin B must not access plugin A's program handle");
    assert_eq!(err.0, STATUS_INVALID_ARGUMENT);
    let _ = host_call(raw_host, HostOp::ProgramRelease, foreign_prog, &[], &[]);
    STATUS_OK
}

#[test]
fn persistent_handles_are_isolated_per_plugin_instance() {
    let shared_program = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let saved_host = Arc::new(Mutex::new(None));
    let mut ctx = HandleOwnerCtx { shared_program: Arc::clone(&shared_program), saved_host: Arc::clone(&saved_host) };
    let builder = new_builder();
    builder.load_plugin(entry_module(owner_a_entry, (&raw mut ctx).cast())).unwrap();
    builder.load_plugin(entry_module(owner_b_entry, (&raw mut ctx).cast())).unwrap();
    drop(builder);

    let prog = shared_program.load(Ordering::SeqCst);
    assert_ne!(prog, 0);
    assert!(
        crate::plugin_host::GLOBAL_HANDLES.lock().programs.contains_key(prog),
        "plugin B's rejected release must leave plugin A's handle intact"
    );

    // Owner A can still release its own handle.
    let host_a = saved_host.lock().take().expect("owner A host");
    host_call(&host_a.0, HostOp::ProgramRelease, prog, &[], &[]).expect("owner A releases its own program");
    assert!(!crate::plugin_host::GLOBAL_HANDLES.lock().programs.contains_key(prog));
}

#[test]
fn wire_tile_id_and_color_validation_rejects_malformed_inputs() {
    use mln_plugin_abi::wire::{WireColor, WireTileId};

    let bad_overscaled = [
        WireTileId { overscaled_z: 33, wrap: 0, canonical_z: 33, canonical_x: 0, canonical_y: 0 },
        WireTileId { overscaled_z: 0, wrap: 0, canonical_z: 0, canonical_x: 1, canonical_y: 0 },
        WireTileId { overscaled_z: 2, wrap: 0, canonical_z: 2, canonical_x: 0, canonical_y: 4 },
        WireTileId { overscaled_z: 1, wrap: 0, canonical_z: 2, canonical_x: 0, canonical_y: 0 },
    ];
    for id in bad_overscaled {
        assert!(crate::plugin_host::overscaled_tile_id(id).is_err(), "expected error for {id:?}");
    }
    assert!(
        crate::plugin_host::overscaled_tile_id(WireTileId {
            overscaled_z: 32,
            wrap: 0,
            canonical_z: 32,
            canonical_x: u32::MAX,
            canonical_y: u32::MAX,
        })
        .is_ok()
    );

    let bad_unwrapped = [
        WireTileId { overscaled_z: 33, wrap: 0, canonical_z: 33, canonical_x: 0, canonical_y: 0 },
        WireTileId { overscaled_z: 1, wrap: 0, canonical_z: 1, canonical_x: 2, canonical_y: 0 },
    ];
    for id in bad_unwrapped {
        assert!(crate::plugin_host::unwrapped_tile_id(id).is_err(), "expected error for {id:?}");
    }

    let bad_colors = [
        WireColor { r: 1.0, g: 0.0, b: 0.0, a: -0.1 },
        WireColor { r: 1.0, g: 0.0, b: 0.0, a: 1.5 },
        WireColor { r: 1.0, g: 0.0, b: 0.0, a: f32::NAN },
        WireColor { r: f32::INFINITY, g: 0.0, b: 0.0, a: 1.0 },
    ];
    for c in bad_colors {
        assert!(crate::plugin_host::to_color(c).is_err(), "expected error for {c:?}");
    }
    assert!(crate::plugin_host::to_color(WireColor { r: 1.5, g: -0.2, b: 0.5, a: 1.0 }).is_ok());
    assert!(crate::plugin_host::to_color(WireColor { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }).is_ok());
}

struct OwnerDrainEntryCtx {
    host: Arc<Mutex<Option<SendHost>>>,
    program_handle: Arc<std::sync::atomic::AtomicU64>,
}

fn test_drain_program_desc() -> ProgramDescJson {
    ProgramDescJson {
        name: "test.drain-shader-prog".into(),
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
        glsl_es: None,
    }
}

unsafe extern "C" fn owner_drain_entry(
    host: *const PluginHost,
    user_data: *mut c_void,
    _config: BufferView,
    _out_diagnostic: *mut Diagnostic,
) -> Status {
    // SAFETY: valid host and entry context pointers.
    let raw_host = unsafe { *host.cast::<PluginHost>() };
    let ctx = unsafe { &*user_data.cast::<OwnerDrainEntryCtx>() };
    let desc_bytes = serde_json::to_vec(&test_drain_program_desc()).expect("json");
    let (reply, _) = host_call(&raw_host, HostOp::ProgramCreate, 0, &desc_bytes, &[]).expect("create program");
    ctx.program_handle.store(decode_u64(&reply).expect("program handle"), Ordering::SeqCst);
    *ctx.host.lock() = Some(SendHost(raw_host));
    STATUS_OK
}

#[test]
fn drain_owner_handles_reclaims_only_target_owner_handles() {
    let host_a = Arc::new(Mutex::new(None));
    let prog_a = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut ctx_a = OwnerDrainEntryCtx { host: Arc::clone(&host_a), program_handle: Arc::clone(&prog_a) };

    let host_b = Arc::new(Mutex::new(None));
    let prog_b = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut ctx_b = OwnerDrainEntryCtx { host: Arc::clone(&host_b), program_handle: Arc::clone(&prog_b) };

    let builder = new_builder();
    builder.load_plugin(entry_module(owner_drain_entry, (&raw mut ctx_a).cast())).unwrap();
    builder.load_plugin(entry_module(owner_drain_entry, (&raw mut ctx_b).cast())).unwrap();
    drop(builder);

    let ha = prog_a.load(Ordering::SeqCst);
    let hb = prog_b.load(Ordering::SeqCst);
    assert_ne!(ha, 0);
    assert_ne!(hb, 0);
    assert_ne!(ha, hb, "each instance must receive its own handle");

    let host_a = host_a.lock().take().expect("host A");
    let host_b = host_b.lock().take().expect("host B");
    let owner_a = crate::plugin_host::HandleOwner::Native(host_a.0.context.addr());

    let (gh_a_bytes, _) = host_call(&host_a.0, HostOp::GroundHeightsCreate, 0, &[], &[]).expect("gh A");
    let gh_a = decode_u64(&gh_a_bytes).expect("gh A handle");
    let (gh_b_bytes, _) = host_call(&host_b.0, HostOp::GroundHeightsCreate, 0, &[], &[]).expect("gh B");
    let gh_b = decode_u64(&gh_b_bytes).expect("gh B handle");

    crate::plugin_host::drain_owner_handles(owner_a);
    assert!(!crate::plugin_host::GLOBAL_HANDLES.lock().programs.contains_key(ha));
    assert!(crate::plugin_host::GLOBAL_HANDLES.lock().programs.contains_key(hb));
    assert!(!crate::plugin_host::with_render_handles(|t| t.ground_heights.contains_key(gh_a)));
    assert!(crate::plugin_host::with_render_handles(|t| t.ground_heights.contains_key(gh_b)));

    host_call(&host_b.0, HostOp::GroundHeightsRelease, gh_b, &[], &[]).expect("release gh B");
    host_call(&host_b.0, HostOp::ProgramRelease, hb, &[], &[]).expect("release B");
}

#[test]
fn render_pass_flags_read_back_as_passes_and_unknown_flags_are_rejected() {
    use mln_engine::draw::{Pass, Passes};

    use crate::plugin_host::{passes_from_flags, passes_to_flags};

    for passes in [Passes::EMPTY, Passes::only(Pass::Opaque), Passes::only(Pass::Translucent), Passes::ALL] {
        assert_eq!(passes_from_flags(passes_to_flags(passes)), Some(passes));
    }
    for flags in [1 << 2, u32::MAX] {
        assert_eq!(passes_from_flags(flags), None, "{flags:#x}");
    }
}
