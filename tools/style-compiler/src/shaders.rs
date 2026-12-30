//! Shader variant extraction, pre-specialization, dead-branch stripping
//! (`mln_fog` / `mln_light` + unused helper pruning), WGSL/GLSL minification,
//! and exact-variant Vulkan SPIR-V compilation.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::process::Command;

use mln_engine::Registry;
use mln_gfx::gpu::{Caps, ClipDepthRange, FramebufferOrigin, SampleCounts, ShaderKey, StencilClearMethod};
use mln_gfx::precompiled::{SPIRV_STYLE_PACK_MAGIC, encode_spirv_style_payload, variant_hash};
use mln_gfx::shaders::program::Stage;
use mln_glsl::{compiler, vulkan};
use mln_style::Style;

use crate::analyze::StyleProfile;

/// Target GPU backend for shader pre-specialization / precompilation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    WebGpu,
    WebGl,
    Metal,
    Vulkan,
}

impl Backend {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "webgpu" => Some(Self::WebGpu),
            "webgl" | "gl" => Some(Self::WebGl),
            "metal" | "mtl" => Some(Self::Metal),
            "vulkan" | "vk" => Some(Self::Vulkan),
            _ => None,
        }
    }

    #[must_use]
    pub fn caps(self) -> Caps {
        match self {
            Backend::WebGpu => Caps {
                buffer_offset_alignment: 256,
                max_texture_size: 8192,
                half_float_render_targets: true,
                clip_depth: ClipDepthRange::ZeroToOne,
                framebuffer_origin: FramebufferOrigin::TopLeft,
                stencil_clear: StencilClearMethod::Draw,
                cpu_rasterizer: false,
                max_line_width: 1.0,
                binds_vertex_buffers: true,
                shader_tile_clip: true,
                sample_counts: SampleCounts::ONE.with(4),
            },
            Backend::WebGl => Caps {
                buffer_offset_alignment: 256,
                max_texture_size: 4096,
                half_float_render_targets: false,
                clip_depth: ClipDepthRange::NegativeOneToOne,
                framebuffer_origin: FramebufferOrigin::BottomLeft,
                stencil_clear: StencilClearMethod::Command,
                cpu_rasterizer: false,
                max_line_width: 1.0,
                binds_vertex_buffers: false,
                shader_tile_clip: false,
                sample_counts: SampleCounts::ONE.with(4),
            },
            Backend::Metal => Caps {
                buffer_offset_alignment: 256,
                max_texture_size: 16384,
                half_float_render_targets: true,
                clip_depth: ClipDepthRange::ZeroToOne,
                framebuffer_origin: FramebufferOrigin::TopLeft,
                stencil_clear: StencilClearMethod::NewPass,
                cpu_rasterizer: false,
                max_line_width: 1.0,
                binds_vertex_buffers: true,
                shader_tile_clip: false,
                sample_counts: SampleCounts::ONE.with(4),
            },
            Backend::Vulkan => Caps {
                buffer_offset_alignment: 256,
                max_texture_size: 16384,
                half_float_render_targets: true,
                clip_depth: ClipDepthRange::ZeroToOne,
                framebuffer_origin: FramebufferOrigin::TopLeft,
                stencil_clear: StencilClearMethod::Command,
                cpu_rasterizer: false,
                max_line_width: 1.0,
                binds_vertex_buffers: true,
                shader_tile_clip: false,
                sample_counts: SampleCounts::ONE.with(4),
            },
        }
    }
}

/// Collects all exact `ShaderKey`s reachable for `style` under `backend`.
/// Also sweeps `binds_vertex_buffers = false` on WebGPU if desired? No: WebGPU
/// always supports storage buffers, while WebGL2 always uses texture rows.
#[must_use]
pub fn collect_shader_keys(style: &Style, registry: &Registry, profile: &StyleProfile, backend: Backend) -> Vec<ShaderKey> {
    let mut keys = mln_engine::shaders::collect_style_shader_keys(
        style,
        registry,
        backend.caps(),
        &profile.zoom_stops,
        profile.needs_globe,
        profile.needs_terrain,
        profile.needs_shadows,
    );
    // On WebGPU/Metal/Vulkan, also include the non-shader-tile-clip variant if
    // a style has globe or stencil clipping; and include non-buffer fallback on
    // WebGPU if a device lacks `binds_vertex_buffers`.
    if backend == Backend::WebGpu {
        let mut alt_caps = backend.caps();
        alt_caps.binds_vertex_buffers = false;
        let alt = mln_engine::shaders::collect_style_shader_keys(
            style,
            registry,
            alt_caps,
            &profile.zoom_stops,
            profile.needs_globe,
            profile.needs_terrain,
            profile.needs_shadows,
        );
        let mut seen: std::collections::HashSet<u128> = keys.iter().map(variant_hash).collect();
        for k in alt {
            if seen.insert(variant_hash(&k)) {
                keys.push(k);
            }
        }
    }
    keys
}

/// Replaces the body of a top-level function `fn <sig_prefix>(` in WGSL or
/// `<ret> <fn_name>(` in GLSL with `{ return color; }`, safely eliminating
/// style-wide dead runtime branches (`mln_fog`, `mln_light`).
fn replace_fn_body(source: &str, signature_needle: &str, replacement_body: &str) -> String {
    let Some(start) = source.find(signature_needle) else {
        return source.to_owned();
    };
    let rest = &source[start..];
    let Some(open_rel) = rest.find('{') else {
        return source.to_owned();
    };
    let open = start + open_rel;
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    let mut close = None;
    for (i, &b) in bytes[open..].iter().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return source.to_owned();
    };
    let mut out = String::with_capacity(source.len());
    out.push_str(&source[..open]);
    out.push_str(replacement_body);
    out.push_str(&source[close + 1..]);
    out
}

/// Strips `mln_fog` / `mln_light` runtime shader code when the style disables them.
fn strip_dead_wgsl_branches(mut src: String, strip_fog: bool, strip_light: bool) -> String {
    if strip_fog {
        src = replace_fn_body(&src, "fn mln_fog_at(", "{ return color; }");
        src = replace_fn_body(&src, "fn mln_fog(", "{ return color; }");
    }
    if strip_light {
        src = replace_fn_body(&src, "fn mln_light(", "{ return color; }");
        src = replace_fn_body(&src, "fn mln_globe_ndotl(", "{ return 1.0; }");
    }
    src
}

fn strip_dead_glsl_branches(mut src: String, strip_fog: bool, strip_light: bool) -> String {
    if strip_fog {
        src = replace_fn_body(&src, "vec4 mln_fog(", "{ return color; }");
    }
    if strip_light {
        src = replace_fn_body(&src, "vec4 mln_light(", "{ return color; }");
        src = replace_fn_body(&src, "float mln_globe_ndotl(", "{ return 1.0; }");
    }
    src
}

/// Strips WGSL/GLSL line comments, blank lines, and leading indentation.
#[must_use]
pub fn minify_shader(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        // Strip trailing `// ...` comments (safe: WGSL/GLSL has no string literals).
        let code = match trimmed.find("//") {
            Some(idx) => trimmed[..idx].trim_end(),
            None => trimmed,
        };
        if code.is_empty() {
            continue;
        }
        out.push_str(code);
        out.push('\n');
    }
    out
}

/// Prunes unreferenced top-level helper `fn <name>(` definitions from a
/// specialized WGSL stage (iterating until fixpoint so transitively dead
/// prelude helpers like `unpack_mix_*` / `projectTileWithPoles` disappear too).
#[must_use]
pub fn prune_unused_wgsl_fns(mut src: String) -> String {
    loop {
        let mut removed_any = false;
        let mut scan = 0usize;
        let mut next = String::with_capacity(src.len());
        let bytes = src.as_bytes();
        while scan < src.len() {
            let line_end = src[scan..].find('\n').map_or(src.len(), |i| scan + i + 1);
            let line = src[scan..line_end].trim_start();
            if let Some(after_fn) = line.strip_prefix("fn ")
                && let Some(paren) = after_fn.find('(')
            {
                let name = after_fn[..paren].trim();
                // Keep entry points (preceded by @vertex / @fragment) or `main`.
                let prev_trimmed = next.trim_end();
                let is_entry = prev_trimmed.ends_with("@vertex")
                    || prev_trimmed.ends_with("@fragment")
                    || name == "main"
                    || name.ends_with("_main");
                if !is_entry && !name.is_empty() {
                    // Find matching closing brace of this fn.
                    if let Some(open_rel) = src[scan..].find('{') {
                        let open = scan + open_rel;
                        let mut depth = 0usize;
                        let mut close = None;
                        for (i, &b) in bytes[open..].iter().enumerate() {
                            match b {
                                b'{' => depth += 1,
                                b'}' => {
                                    depth -= 1;
                                    if depth == 0 {
                                        close = Some(open + i + 1);
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                        if let Some(close) = close {
                            // Count identifier occurrences outside this fn body.
                            let before_uses = count_ident(&src[..scan], name);
                            let after_uses = count_ident(&src[close..], name);
                            if before_uses + after_uses == 0 {
                                scan = close;
                                if src[scan..].starts_with('\n') {
                                    scan += 1;
                                }
                                removed_any = true;
                                continue;
                            }
                        }
                    }
                }
            }
            next.push_str(&src[scan..line_end]);
            scan = line_end;
        }
        src = next;
        if !removed_any {
            break;
        }
    }
    src
}

fn count_ident(haystack: &str, ident: &str) -> usize {
    let bytes = haystack.as_bytes();
    let mut count = 0;
    let mut pos = 0;
    while let Some(found) = haystack[pos..].find(ident) {
        let start = pos + found;
        let end = start + ident.len();
        let before_ok = start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        let after_ok = end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if before_ok && after_ok {
            count += 1;
        }
        pos = end;
    }
    count
}

/// One pre-specialized WGSL shader variant ready to embed in `src/shaders.rs`.
pub struct CompiledWgslVariant {
    pub id: u128,
    pub label: String,
    pub vertex: String,
    pub fragment: String,
    pub raw_bytes: usize,
    pub opt_bytes: usize,
}

/// Pre-specializes every `ShaderKey` into stripped, pruned, minified WGSL.
pub fn compile_wgsl_variants(
    keys: &[ShaderKey],
    strip_fog: bool,
    strip_light: bool,
) -> Result<Vec<CompiledWgslVariant>, String> {
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let program = key.program();
        let source = program.sources.wgsl.ok_or_else(|| format!("{} has no WGSL source", program.name))?;
        let specialized = mln_gfx::webgpu::specialize(key, source, false)
            .map_err(|e| format!("{}: {e}", program.name))?;
        let raw_bytes = specialized.vertex.len() + specialized.fragment.len();
        let vertex = minify_shader(&prune_unused_wgsl_fns(specialized.vertex));
        let fragment = minify_shader(&prune_unused_wgsl_fns(strip_dead_wgsl_branches(
            specialized.fragment,
            strip_fog,
            strip_light,
        )));
        let opt_bytes = vertex.len() + fragment.len();
        let defines: Vec<String> = key
            .define_values()
            .into_iter()
            .map(|(k, v)| if v.is_empty() { k.into_owned() } else { format!("{k}={v}") })
            .collect();
        let label = format!("{} [{}]", program.name, defines.join(", "));
        out.push(CompiledWgslVariant { id: variant_hash(key), label, vertex, fragment, raw_bytes, opt_bytes });
    }
    Ok(out)
}

/// Compiles ONLY the style's exact `ShaderKey` variants into a single
/// Brotli-compressed `MLNS` Vulkan SPIR-V pack (with `HAS_UNIFORM_u_*` baked as
/// compile-time `#define`s and optional `mln_fog`/`mln_light` stripping!).
pub struct CompiledSpirvPack {
    pub pack_bytes: Vec<u8>,
    pub raw_spirv_bytes: usize,
    pub variant_count: usize,
    pub unique_stages: usize,
}

pub fn compile_vulkan_spirv_pack(
    keys: &[ShaderKey],
    strip_fog: bool,
    strip_light: bool,
) -> Result<CompiledSpirvPack, String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut stage_dedup: BTreeMap<Vec<u8>, usize> = BTreeMap::new();
    let mut entries: Vec<(u128, Vec<u8>, Vec<u8>)> = Vec::with_capacity(keys.len());

    for (idx, key) in keys.iter().enumerate() {
        let program = key.program();
        let source = program.sources.glsl.ok_or_else(|| format!("{} has no GLSL source", program.name))?;
        let mut defines = String::new();
        for (name, value) in key.define_values() {
            if value.is_empty() {
                defines.push_str(&format!("#define {name}\n"));
            } else {
                defines.push_str(&format!("#define {name} {value}\n"));
            }
        }
        let mut compiled_stages = Vec::with_capacity(2);
        for stage in [Stage::Vertex, Stage::Fragment] {
            let mut glsl = vulkan::compose(source, program, stage, &defines)?;
            if stage == Stage::Fragment {
                glsl = strip_dead_glsl_branches(glsl, strip_fog, strip_light);
            }
            let ext = match stage {
                Stage::Vertex => "vert",
                Stage::Fragment => "frag",
            };
            let src_path = temp.path().join(format!("s{idx}.{ext}"));
            let spv_path = temp.path().join(format!("s{idx}.{ext}.spv"));
            let opt_path = temp.path().join(format!("s{idx}.{ext}.opt.spv"));
            std::fs::write(&src_path, &glsl).map_err(|e| e.to_string())?;

            let status = Command::new(compiler::tool("glslc"))
                .args(["--target-env=vulkan1.0", "-O"])
                .arg(&src_path)
                .arg("-o")
                .arg(&spv_path)
                .output()
                .map_err(|e| format!("failed to run glslc: {e}"))?;
            if !status.status.success() {
                return Err(format!(
                    "glslc failed for {} ({ext}): {}",
                    program.name,
                    String::from_utf8_lossy(&status.stderr)
                ));
            }
            let opt_status = Command::new(compiler::tool("spirv-opt"))
                .args(["--canonicalize-ids", "-O"])
                .arg(&spv_path)
                .arg("-o")
                .arg(&opt_path)
                .output()
                .map_err(|e| format!("failed to run spirv-opt: {e}"))?;
            let final_path = if opt_status.status.success() { &opt_path } else { &spv_path };
            let val_status = Command::new(compiler::tool("spirv-val"))
                .args(["--target-env", "vulkan1.0"])
                .arg(final_path)
                .output()
                .map_err(|e| format!("failed to run spirv-val: {e}"))?;
            if !val_status.status.success() {
                return Err(format!(
                    "spirv-val failed for {} ({ext}): {}",
                    program.name,
                    String::from_utf8_lossy(&val_status.stderr)
                ));
            }
            let bytes = std::fs::read(final_path).map_err(|e| e.to_string())?;
            let n = stage_dedup.len();
            stage_dedup.entry(bytes.clone()).or_insert(n);
            compiled_stages.push(bytes);
        }
        entries.push((variant_hash(key), compiled_stages.remove(0), compiled_stages.remove(0)));
    }

    let borrowed: Vec<(u128, &[u8], &[u8])> =
        entries.iter().map(|(id, v, f)| (*id, v.as_slice(), f.as_slice())).collect();
    let raw_payload = encode_spirv_style_payload(&borrowed).map_err(|e| e.to_string())?;
    let mut pack_bytes = SPIRV_STYLE_PACK_MAGIC.to_vec();
    {
        let mut writer = brotli::CompressorWriter::new(&mut pack_bytes, 65536, 9, 22);
        writer.write_all(&raw_payload).map_err(|e| e.to_string())?;
    }
    Ok(CompiledSpirvPack {
        pack_bytes,
        raw_spirv_bytes: raw_payload.len(),
        variant_count: entries.len(),
        unique_stages: stage_dedup.len(),
    })
}
