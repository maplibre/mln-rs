//! `mln-stylec`: Prototype ahead-of-time MapLibre style compiler for `mln-rs`.
//!
//! Usage:
//!   mln-stylec analyze <style.json> [--backend webgpu|webgl|metal|vulkan]
//!   mln-stylec compile <style.json> --out <dir> [--backend webgpu|vulkan]
//!              [--target wasm|native] [--name <pkg>]
//!              [--no-engine-gates] [--no-shaders] [--no-fog-strip]
//!              [--no-wire] [--no-aot-exprs]

#![allow(unreachable_pub)]

mod analyze;
mod codegen;
mod expr_aot;
mod shaders;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use mln_style::Style;

use crate::analyze::analyze_style;
use crate::codegen::{CompileOptions, emit_crate};
use crate::expr_aot::compile_style_expressions;
use crate::shaders::{Backend, collect_shader_keys, compile_vulkan_spirv_pack, compile_wgsl_variants};

fn main() {
    if let Err(err) = run() {
        eprintln!("mln-stylec error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        return Err("usage: mln-stylec <analyze|compile> <style.json> [options]".to_owned());
    };
    let Some(style_path) = args.get(1) else {
        return Err("missing <style.json> path".to_owned());
    };

    let mut backend = Backend::WebGpu;
    let mut out_dir: Option<PathBuf> = None;
    let mut package_name = "mln-compiled-style".to_owned();
    let mut target_wasm = true;
    let mut engine_gates = true;
    let mut precompile_shaders = true;
    let mut strip_fog_light = true;
    let mut wire_style = true;
    let mut aot_exprs = true;

    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--backend" => {
                i += 1;
                let val = args.get(i).ok_or("--backend requires a value")?;
                backend = Backend::parse(val).ok_or_else(|| format!("unknown backend: {val}"))?;
            }
            "--out" => {
                i += 1;
                out_dir = Some(PathBuf::from(args.get(i).ok_or("--out requires a path")?));
            }
            "--name" => {
                i += 1;
                package_name = args.get(i).ok_or("--name requires a value")?.clone();
            }
            "--target" => {
                i += 1;
                let val = args.get(i).ok_or("--target requires wasm|native")?;
                target_wasm = match val.as_str() {
                    "wasm" => true,
                    "native" => false,
                    other => return Err(format!("unknown target: {other}")),
                };
            }
            "--no-engine-gates" => engine_gates = false,
            "--no-shaders" => precompile_shaders = false,
            "--no-fog-strip" => strip_fog_light = false,
            "--no-wire" => wire_style = false,
            "--no-aot-exprs" => aot_exprs = false,
            other => return Err(format!("unknown flag: {other}")),
        }
        i += 1;
    }

    let style_json = fs::read_to_string(style_path).map_err(|e| format!("read {style_path}: {e}"))?;
    let registry = mln_builtins::registry();
    let style = Style::from_json(registry.style(), &style_json).map_err(|e| format!("parse style: {e}"))?;
    let profile = analyze_style(&style);
    let keys = collect_shader_keys(&style, &registry, &profile, backend);

    match cmd {
        "analyze" => {
            println!("=== StyleProfile: {} ({style_path}) ===", profile.name);
            println!("JSON size:       {:.1} KiB ({} bytes)", style_json.len() as f64 / 1024.0, style_json.len());
            println!("Layers ({:3}):    {:?}", profile.layer_count, profile.layer_types);
            println!("Sources ({:2}):    {:?}", profile.source_count, profile.source_types);
            println!(
                "Subsystems:      text={} mvt={} mlt={} layout={} pmtiles={} video={}",
                profile.needs_text,
                profile.needs_mvt,
                profile.needs_mlt,
                profile.needs_vector_layout,
                profile.needs_pmtiles,
                profile.needs_video
            );
            println!(
                "3D / Env:        terrain={} globe={} sky={} fog={} shadows={} light3d={} fe_roofs={}",
                profile.needs_terrain,
                profile.needs_globe,
                profile.needs_sky,
                profile.needs_fog,
                profile.needs_shadows,
                profile.needs_3d_light,
                profile.fill_extrusion_roofs
            );
            println!(
                "Expressions:     {} unique | spatial={} locale={} | {} special forms | {} builtin fns",
                profile.expr_count,
                profile.needs_spatial_exprs,
                profile.needs_locale_exprs,
                profile.special_forms.len(),
                profile.builtin_functions.len()
            );
            println!("  Special forms: {:?}", profile.special_forms);
            println!("  Builtin fns:   {:?}", profile.builtin_functions);
            println!("Exact shaders ({backend:?}): {} variants", keys.len());
            for k in &keys {
                let defs: Vec<String> = k
                    .define_values()
                    .into_iter()
                    .map(|(a, b)| if b.is_empty() { a.into_owned() } else { format!("{a}={b}") })
                    .collect();
                println!("  - {:<36} [{}]", k.program().name, defs.join(", "));
            }
            let aot = compile_style_expressions(&style)?;
            println!(
                "AOT Exprs:       {}/{} compiled ({:.1}%), generated {:.1} KiB Rust, wire {:.1} KiB (vs {:.1} KiB JSON)",
                aot.compiled_count,
                aot.total_unique,
                if aot.total_unique == 0 {
                    100.0
                } else {
                    100.0 * aot.compiled_count as f64 / aot.total_unique as f64
                },
                aot.rust_source.len() as f64 / 1024.0,
                aot.wire_bytes.len() as f64 / 1024.0,
                style_json.len() as f64 / 1024.0
            );
            if !aot.fallback_ops.is_empty() {
                println!("  Fallbacks ({}): {:?}", aot.fallback_ops.len(), aot.fallback_ops);
            }
            if backend == Backend::WebGpu {
                let variants = compile_wgsl_variants(&keys, !profile.needs_fog, !profile.needs_3d_light)?;
                let raw: usize = variants.iter().map(|v| v.raw_bytes).sum();
                let opt: usize = variants.iter().map(|v| v.opt_bytes).sum();
                println!(
                    "WGSL shaders:    {} variants, raw={:.1} KiB -> stripped+pruned+minified={:.1} KiB ({:+.1}%)",
                    variants.len(),
                    raw as f64 / 1024.0,
                    opt as f64 / 1024.0,
                    if raw == 0 { 0.0 } else { (opt as f64 - raw as f64) / raw as f64 * 100.0 }
                );
            } else if backend == Backend::Vulkan {
                let pack = compile_vulkan_spirv_pack(&keys, !profile.needs_fog, !profile.needs_3d_light)?;
                println!(
                    "Vulkan SPIR-V:   {} variants ({} unique stages), raw={:.1} KiB -> MLNS brotli pack={:.1} KiB (vs ~1,250 KiB full)",
                    pack.variant_count,
                    pack.unique_stages,
                    pack.raw_spirv_bytes as f64 / 1024.0,
                    pack.pack_bytes.len() as f64 / 1024.0
                );
            }
        }
        "compile" => {
            let out_dir = out_dir.ok_or("compile requires --out <dir>")?;
            let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let opts = CompileOptions {
                backend,
                engine_gates,
                precompile_shaders,
                strip_fog_light,
                wire_style,
                aot_exprs,
                package_name,
                target_wasm,
            };

            let strip_fog = strip_fog_light && !profile.needs_fog;
            let strip_light = strip_fog_light && !profile.needs_3d_light;

            let wgsl = if precompile_shaders && backend == Backend::WebGpu {
                Some(compile_wgsl_variants(&keys, strip_fog, strip_light)?)
            } else {
                None
            };
            let spirv = if precompile_shaders && backend == Backend::Vulkan {
                Some(compile_vulkan_spirv_pack(&keys, strip_fog, strip_light)?)
            } else {
                None
            };
            let aot = if aot_exprs { Some(compile_style_expressions(&style)?) } else { None };
            let plain_wire = if wire_style && aot.is_none() {
                Some(style.to_wire().map_err(|e| format!("style.to_wire: {e}"))?)
            } else {
                None
            };

            let report = emit_crate(
                &out_dir,
                &repo_root,
                &style_json,
                &profile,
                &opts,
                wgsl.as_deref(),
                spirv.as_ref(),
                aot.as_ref(),
                plain_wire.as_deref(),
            )?;

            println!("Compiled `{}` -> {}", profile.name, out_dir.display());
            println!(
                "  Style:   JSON {:.1} KiB -> wire {:.1} KiB",
                report.style_json_bytes as f64 / 1024.0,
                report.style_wire_bytes as f64 / 1024.0
            );
            println!(
                "  Exprs:   {}/{} AOT ({} fallbacks), {:.1} KiB generated Rust",
                report.expr_compiled,
                report.expr_total,
                report.expr_fallbacks,
                report.expr_rust_bytes as f64 / 1024.0
            );
            println!(
                "  Shaders: {} variants, {:.1} KiB -> {:.1} KiB",
                report.shader_variants,
                report.shader_raw_bytes as f64 / 1024.0,
                report.shader_opt_bytes as f64 / 1024.0
            );
        }
        other => return Err(format!("unknown subcommand: {other}")),
    }
    Ok(())
}
