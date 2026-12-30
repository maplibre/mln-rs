//! Emits a complete, buildable specialized Rust crate for a compiled style.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use crate::analyze::StyleProfile;
use crate::expr_aot::AotBundle;
use crate::shaders::{Backend, CompiledSpirvPack, CompiledWgslVariant};

/// Compilation options controlling which optimization stages are enabled.
/// Used both for full compilation and for waterfall benchmarking!
#[derive(Clone, Debug)]
pub struct CompileOptions {
    pub backend: Backend,
    pub engine_gates: bool,
    pub precompile_shaders: bool,
    pub strip_fog_light: bool,
    pub wire_style: bool,
    pub aot_exprs: bool,
    pub package_name: String,
    pub target_wasm: bool,
}

/// Summary metrics emitted during compilation.
#[derive(Clone, Debug)]
pub struct CompileReport {
    pub style_json_bytes: usize,
    pub style_wire_bytes: usize,
    pub shader_variants: usize,
    pub shader_raw_bytes: usize,
    pub shader_opt_bytes: usize,
    pub expr_total: usize,
    pub expr_compiled: usize,
    pub expr_fallbacks: usize,
    pub expr_rust_bytes: usize,
}

pub fn emit_crate(
    out_dir: &Path,
    repo_root: &Path,
    style_json: &str,
    profile: &StyleProfile,
    opts: &CompileOptions,
    wgsl: Option<&[CompiledWgslVariant]>,
    spirv: Option<&CompiledSpirvPack>,
    aot: Option<&AotBundle>,
    plain_wire: Option<&[u8]>,
) -> Result<CompileReport, String> {
    let src_dir = out_dir.join("src");
    fs::create_dir_all(&src_dir).map_err(|e| e.to_string())?;

    let repo = repo_root.canonicalize().map_err(|e| e.to_string())?;
    let repo_s = repo.display();

    // 1. Determine exact Cargo features for `mln_builtins`, `mln_engine`, `mln_style`.
    let mut builtin_feats: Vec<String> = Vec::new();
    for lt in &profile.layer_types {
        builtin_feats.push(format!("layer-{lt}"));
    }
    if profile.layer_types.contains("fill-extrusion") && (profile.fill_extrusion_roofs || !opts.engine_gates) {
        builtin_feats.push("fill-extrusion-roof".to_owned());
    }
    if profile.needs_video {
        builtin_feats.push("video".to_owned());
    }

    let mut engine_feats: Vec<String> = Vec::new();
    match opts.backend {
        Backend::WebGpu => engine_feats.push("webgpu".to_owned()),
        Backend::WebGl => engine_feats.push("gl".to_owned()),
        Backend::Metal => engine_feats.push("metal".to_owned()),
        Backend::Vulkan => engine_feats.push("vulkan".to_owned()),
    }
    if opts.target_wasm {
        engine_feats.push("web-exports".to_owned());
    }
    if !opts.precompile_shaders {
        engine_feats.push("builtin-shaders".to_owned());
    }

    let all_exprs_aot = aot.is_some_and(|b| b.fallback_ops.is_empty());

    if opts.engine_gates {
        if profile.needs_pmtiles {
            engine_feats.push("pmtiles".to_owned());
        }
        if profile.needs_mvt {
            engine_feats.push("mvt".to_owned());
        }
        if profile.needs_mlt {
            engine_feats.push("mlt".to_owned());
        }
        if profile.needs_vector_layout {
            engine_feats.push("vector-layout".to_owned());
        }
        if profile.needs_text {
            engine_feats.push("text".to_owned());
        }
        if profile.needs_terrain {
            engine_feats.push("terrain".to_owned());
        }
        if profile.needs_globe {
            engine_feats.push("globe".to_owned());
        }
        if profile.needs_sky {
            engine_feats.push("sky".to_owned());
        }
        if profile.needs_shadows {
            engine_feats.push("shadows".to_owned());
        }
        if !opts.wire_style {
            engine_feats.push("style-json".to_owned());
        }
        if !opts.wire_style || !(opts.aot_exprs && all_exprs_aot) {
            if !all_exprs_aot || !opts.aot_exprs {
                engine_feats.push("expr-interpreter".to_owned());
            }
            if profile.needs_spatial_exprs {
                engine_feats.push("spatial-expressions".to_owned());
            }
            if profile.needs_locale_exprs {
                engine_feats.push("locale".to_owned());
            }
        }
    } else {
        engine_feats.push("full-subsystems".to_owned());
        if profile.needs_mlt {
            engine_feats.push("mlt".to_owned());
        }
    }

    let fmt_feats = |fs: &[String]| -> String {
        fs.iter().map(|f| format!("{f:?}")).collect::<Vec<_>>().join(", ")
    };

    let backend_dep = match opts.backend {
        Backend::WebGpu if opts.target_wasm => format!(
            "mln_webgpu = {{ package = \"mln-rs-webgpu\", path = \"{repo_s}/crates/backends/webgpu\", default-features = false{} }}\n",
            if opts.precompile_shaders { "" } else { ", features = [\"builtin-shaders\"]" }
        ),
        Backend::WebGl => format!(
            "mln_gl = {{ package = \"mln-rs-gl\", path = \"{repo_s}/crates/backends/gl\", default-features = false{} }}\n",
            if opts.precompile_shaders { "" } else { ", features = [\"builtin-shaders\"]" }
        ),
        Backend::Metal => format!(
            "mln_mtl = {{ package = \"mln-rs-mtl\", path = \"{repo_s}/crates/backends/metal\", default-features = false{} }}\n",
            if opts.precompile_shaders { "" } else { ", features = [\"builtin-shaders\"]" }
        ),
        Backend::Vulkan => format!(
            "mln_vulkan = {{ package = \"mln-rs-vulkan\", path = \"{repo_s}/crates/backends/vulkan\", default-features = false{} }}\n",
            if opts.precompile_shaders { "" } else { ", features = [\"builtin-shaders\"]" }
        ),
        Backend::WebGpu => format!(
            "mln_wgpu = {{ package = \"mln-rs-wgpu\", path = \"{repo_s}/crates/backends/wgpu\", default-features = false{} }}\n",
            if opts.precompile_shaders { "" } else { ", features = [\"builtin-shaders\"]" }
        ),
    };

    let crate_type = if opts.target_wasm { "[\"cdylib\"]" } else { "[\"rlib\"]" };
    let wasm_deps = if opts.target_wasm {
        "js-sys = \"0.3.108\"\nwasm-bindgen = \"=0.2.131\"\nwasm-bindgen-futures = \"0.4.81\"\n"
    } else {
        ""
    };

    let cargo_toml = format!(
        r#"[package]
name = "{pkg}"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = {crate_type}

[dependencies]
{wasm_deps}mln_builtins = {{ package = "mln-rs-builtins", path = "{repo_s}/crates/core/builtins", default-features = false, features = [{b_feats}] }}
mln_engine = {{ package = "mln-rs-engine", path = "{repo_s}/crates/core/engine", default-features = false, features = [{e_feats}] }}
mln_gfx = {{ package = "mln-rs-gfx", path = "{repo_s}/crates/core/gfx", default-features = false }}
mln_style = {{ package = "mln-rs-style", path = "{repo_s}/crates/core/style", default-features = false }}
{backend_dep}
[profile.release]
lto = "fat"
codegen-units = 1
panic = "abort"
opt-level = "s"

[profile.release.package.earcut]
opt-level = 3
[profile.release.package.fast-mvt]
opt-level = 3
[profile.release.package.zlib-rs]
opt-level = 3

[patch.crates-io]
fsst-rs = {{ path = "{repo_s}/patches/fsst-rs" }}
"#,
        pkg = opts.package_name,
        b_feats = fmt_feats(&builtin_feats),
        e_feats = fmt_feats(&engine_feats),
    );
    fs::write(out_dir.join("Cargo.toml"), cargo_toml).map_err(|e| e.to_string())?;
    let lock = repo.join("Cargo.lock");
    if lock.exists() {
        let _ = fs::copy(&lock, out_dir.join("Cargo.lock"));
    }

    // 2. Write style payload (`style.mlnwire` or `style.json`).
    let style_wire_bytes = if let Some(aot_bundle) = aot {
        fs::write(src_dir.join("style.mlnwire"), &aot_bundle.wire_bytes).map_err(|e| e.to_string())?;
        fs::write(src_dir.join("compiled_exprs.rs"), &aot_bundle.rust_source).map_err(|e| e.to_string())?;
        aot_bundle.wire_bytes.len()
    } else if let Some(wire) = plain_wire {
        fs::write(src_dir.join("style.mlnwire"), wire).map_err(|e| e.to_string())?;
        wire.len()
    } else {
        fs::write(src_dir.join("style.json"), style_json).map_err(|e| e.to_string())?;
        0
    };

    // 3. Write precompiled shaders module (`src/shaders.rs` + optional `src/shaders.spv.br`).
    let (shader_variants, shader_raw_bytes, shader_opt_bytes) = if let Some(variants) = wgsl {
        let mut s = String::from(
            "// Generated by mln-stylec. Pre-specialized WGSL shaders.\n\
             use mln_gfx::precompiled::PrecompiledWgsl;\n\n\
             pub static WGSL_SHADERS: &[PrecompiledWgsl] = &[\n",
        );
        let mut raw_total = 0;
        let mut opt_total = 0;
        for v in variants {
            raw_total += v.raw_bytes;
            opt_total += v.opt_bytes;
            let _ = writeln!(s, "    // {}", v.label);
            let _ = writeln!(
                s,
                "    PrecompiledWgsl {{ id: {:#034x}_u128, vertex: {:?}, fragment: {:?} }},",
                v.id, v.vertex, v.fragment
            );
        }
        s.push_str("];\n");
        fs::write(src_dir.join("shaders.rs"), s).map_err(|e| e.to_string())?;
        (variants.len(), raw_total, opt_total)
    } else if let Some(pack) = spirv {
        fs::write(src_dir.join("shaders.spv.br"), &pack.pack_bytes).map_err(|e| e.to_string())?;
        fs::write(
            src_dir.join("shaders.rs"),
            "// Generated by mln-stylec. Precompiled Vulkan SPIR-V style pack.\n\
             pub static SPIRV_PACK: &[u8] = include_bytes!(\"shaders.spv.br\");\n",
        )
        .map_err(|e| e.to_string())?;
        (pack.variant_count, pack.raw_spirv_bytes, pack.pack_bytes.len())
    } else {
        (0, 0, 0)
    };

    // 4. Generate `src/lib.rs`.
    let mut lib = String::new();
    if opts.target_wasm {
        lib.push_str("#![cfg(target_arch = \"wasm32\")]\n");
    }
    lib.push_str("#![allow(clippy::all, clippy::pedantic)]\n\n");
    if aot.is_some() {
        lib.push_str("pub mod compiled_exprs;\n");
    }
    if wgsl.is_some() || spirv.is_some() {
        lib.push_str("pub mod shaders;\n");
    }

    lib.push_str(
        "\nuse std::sync::Arc;\n\
         use mln_engine::{Registry, RegistryBuilder};\n",
    );

    // Registration function.
    lib.push_str("\npub fn install_compiled_assets() {\n");
    if aot.is_some() {
        lib.push_str("    mln_style::expression::compiled::register(compiled_exprs::COMPILED_EXPRS);\n");
    }
    if wgsl.is_some() {
        lib.push_str("    mln_gfx::precompiled::register_wgsl(shaders::WGSL_SHADERS);\n");
    }
    if spirv.is_some() {
        lib.push_str("    mln_gfx::precompiled::register_spirv_pack(shaders::SPIRV_PACK);\n");
    }
    lib.push_str("}\n");

    lib.push_str("\npub fn build_registry() -> Arc<Registry> {\n    install_compiled_assets();\n    let mut builder = RegistryBuilder::new();\n");

    // Register ONLY needed builtin functions (or none if all expressions are AOT!).
    if !(opts.aot_exprs && all_exprs_aot) && !profile.builtin_functions.is_empty() {
        if opts.engine_gates {
            let pats: Vec<String> = profile.builtin_functions.iter().map(|s| format!("{s:?}")).collect();
            let _ = writeln!(
                lib,
                "    let _ = mln_style::expression::functions::register_builtin_functions_where(builder.functions_mut(), |name| matches!(name, {}));",
                pats.join(" | ")
            );
        } else {
            lib.push_str("    let _ = mln_style::expression::functions::register_builtin_functions(builder.functions_mut());\n");
        }
    }

    lib.push_str("    let _ = mln_engine::register_builtin_projections(&mut builder);\n");

    for lt in &profile.layer_types {
        let mod_name = lt.replace('-', "_");
        let _ = writeln!(lib, "    let _ = mln_builtins::layers::{mod_name}::register(&mut builder);");
    }
    for st in &profile.source_types {
        let ty_name = match st.as_str() {
            "vector" => "VectorSource",
            "raster" => "RasterSource",
            "raster-dem" => "RasterDemSource",
            "geojson" => "GeoJsonSource",
            "image" => "ImageSource",
            "video" => "VideoSource",
            _ => continue,
        };
        let _ = writeln!(lib, "    let _ = builder.add_source_type::<mln_builtins::sources::{ty_name}>();");
    }
    lib.push_str("    builder.build()\n}\n");

    if opts.wire_style || aot.is_some() {
        lib.push_str("\npub static STYLE_WIRE: &[u8] = include_bytes!(\"style.mlnwire\");\n");
        lib.push_str(
            "\npub fn load_compiled_style(map: &mut mln_engine::Map) -> Result<(), mln_style::StyleLoadError> {\n\
             \x20   install_compiled_assets();\n\
             \x20   map.load_style_wire(STYLE_WIRE)\n\
             }\n",
        );
    } else {
        lib.push_str("\npub static STYLE_JSON: &str = include_str!(\"style.json\");\n");
        lib.push_str(
            "\npub fn load_compiled_style(map: &mut mln_engine::Map) -> Result<(), mln_style::StyleLoadError> {\n\
             \x20   install_compiled_assets();\n\
             \x20   map.set_style_json(STYLE_JSON)\n\
             }\n",
        );
    }

    if opts.target_wasm {
        lib.push_str(
            r#"
use mln_engine::camera::CameraOptions;
use mln_engine::target::{DemandMode, FrameDisposition, Surface};
use mln_engine::{Context, ContextOptions, Map, MapOptions, MapTarget};
use mln_style::geo::LatLng;
use mln_style::size::Size;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_name = mlnWebServeTileWorker)]
pub fn serve_tile_worker(session: u32, data_cache_bytes: Option<u32>) {
    mln_engine::web::tile_worker::serve_with_cache_bytes(session, build_registry(), None, data_cache_bytes);
}

#[wasm_bindgen]
pub struct CompiledMap {
    map: Map,
    _context: Context,
}

#[wasm_bindgen]
impl CompiledMap {
    pub async fn create(canvas: JsValue, width: u32, height: u32, pixel_ratio: f64) -> Result<CompiledMap, JsValue> {
        let context = Context::with_registry(&ContextOptions::default(), build_registry())
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        let size = Size::new(width.max(1), height.max(1));
        let options = MapOptions { size, scale_factor: pixel_ratio, ..Default::default() };
        let mut map = context.create_map(options).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let surface = Surface::web_canvas(canvas, None).map_err(|e| JsValue::from_str(&e.to_string()))?;
        map.set_target_async(MapTarget::Surface { size, surface, device: None })
            .await
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        load_compiled_style(&mut map).map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(CompiledMap { map, _context: context })
    }

    pub fn frame(&mut self) -> bool {
        matches!(self.map.render(DemandMode::Force), Ok(r) if r.disposition == FrameDisposition::Rendered)
    }

    pub fn jump_to(&mut self, lng: f64, lat: f64, zoom: f64) {
        self.map.jump_to(&CameraOptions {
            center: LatLng::new(lat, lng).ok(),
            zoom: Some(zoom),
            ..Default::default()
        });
    }
}
"#,
        );
    }

    fs::write(src_dir.join("lib.rs"), lib).map_err(|e| e.to_string())?;

    Ok(CompileReport {
        style_json_bytes: style_json.len(),
        style_wire_bytes,
        shader_variants,
        shader_raw_bytes,
        shader_opt_bytes,
        expr_total: aot.map_or(profile.expr_count, |b| b.total_unique),
        expr_compiled: aot.map_or(0, |b| b.compiled_count),
        expr_fallbacks: aot.map_or(0, |b| b.fallback_ops.len()),
        expr_rust_bytes: aot.map_or(0, |b| b.rust_source.len()),
    })
}
