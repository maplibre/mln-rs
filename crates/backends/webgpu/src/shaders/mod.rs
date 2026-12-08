//! The WebGPU shaders: the engine's WGSL prelude and the preprocessor, the
//! declarations written from the programs, and the programs compiled from
//! their WGSL.

pub(crate) mod declaration;
pub(crate) mod prelude;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod shader_program;
pub(crate) mod wgsl_preprocessor;

use mln_gfx::gpu::{GpuError, ShaderKey};
use mln_gfx::shaders::source::WgslSource;

use self::declaration::{BindingInfo, Declaration};
use self::prelude::PRELUDE;
use self::wgsl_preprocessor::{is_space, preprocess_wgsl_chunks};

/// The pipeline-overridable constant that holds the program's pixel ratio.
/// WGSL reads no define's value, so a stage that needs the ratio declares
/// it as `override DEVICE_PIXEL_RATIO: f32`.
#[cfg(not(target_family = "wasm"))]
pub(crate) const PIXEL_RATIO_OVERRIDE: &str = "DEVICE_PIXEL_RATIO";

pub(crate) fn is_blank(value: &str) -> bool {
    value.bytes().all(is_space)
}

pub(crate) fn has_pixel_ratio_override(source: &str) -> bool {
    const NEEDLE: &[u8] = b"override DEVICE_PIXEL_RATIO:";
    source.as_bytes().windows(NEEDLE.len()).any(|w| w == NEEDLE)
}

/// Parses a positive decimal number such as `"1"`, `"2.0"`, or `"1.5"` without
/// pulling `core::num::dec2flt` into `wasm32` binaries.
pub(crate) fn parse_pixel_ratio(text: &str) -> Option<f32> {
    let bytes = text.trim_ascii().as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0.0f64;
    let mut frac = 0.0f64;
    let mut seen_digit = false;
    for &b in bytes {
        match b {
            b'0'..=b'9' => {
                seen_digit = true;
                let digit = f64::from(b - b'0');
                if frac == 0.0 {
                    value = value * 10.0 + digit;
                } else {
                    value += digit * frac;
                    frac *= 0.1;
                }
            }
            b'.' if frac == 0.0 => frac = 0.1,
            _ => return None,
        }
    }
    seen_digit.then_some(value as f32)
}

/// Preprocessed WGSL sources and metadata for a program variant.
pub(crate) struct PreprocessedShader {
    #[cfg(not(target_family = "wasm"))]
    pub(crate) declaration: Declaration,
    #[cfg(target_family = "wasm")]
    pub(crate) bindings: Vec<BindingInfo>,
    #[cfg(target_family = "wasm")]
    pub(crate) index_group: Option<u32>,
    pub(crate) vertex_source: String,
    pub(crate) fragment_source: String,
    pub(crate) pixel_ratio: f32,
}

/// Builds the preprocessed vertex and fragment WGSL for `key` and `source`.
#[inline(never)]
pub(crate) fn preprocess_shader(key: &ShaderKey, source: &'static WgslSource) -> Result<PreprocessedShader, GpuError> {
    let declaration = Declaration::new(key)?;
    // The common prelude goes through the preprocessor with the program, so
    // its `#ifdef`s see the defines.
    let shader_prelude = source.prelude.unwrap_or("");
    let declarations = &declaration.declarations;
    let vertex_input = &declaration.vertex_input;
    let mut defines: Vec<&[u8]> = Vec::new();
    let mut pixel_ratio = 1.0f32;
    for (name, value) in key.define_values() {
        defines.push(name.as_bytes());
        if name == "DEVICE_PIXEL_RATIO"
            && let Some(parsed) = parse_pixel_ratio(value)
        {
            pixel_ratio = parsed;
        }
    }
    let vertex_source = preprocess_wgsl_chunks(
        &[PRELUDE, declarations, vertex_input, shader_prelude, source.vertex.unwrap_or("")],
        &defines,
        b"VERTEX",
    );
    let fragment_source = preprocess_wgsl_chunks(
        &[PRELUDE, declarations, shader_prelude, source.fragment.unwrap_or("")],
        &defines,
        b"FRAGMENT",
    );
    #[cfg(target_family = "wasm")]
    {
        Ok(PreprocessedShader {
            bindings: declaration.bindings,
            index_group: declaration.index_group,
            vertex_source,
            fragment_source,
            pixel_ratio,
        })
    }
    #[cfg(not(target_family = "wasm"))]
    {
        Ok(PreprocessedShader { declaration, vertex_source, fragment_source, pixel_ratio })
    }
}

/// Groups `binding_infos` by bind group index (ascending group, ascending
/// binding), inserting an empty entry for `index_group` if present.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn group_bindings(
    mut binding_infos: Vec<BindingInfo>,
    index_group: Option<u32>,
) -> Vec<(u32, Vec<BindingInfo>)> {
    for i in 1..binding_infos.len() {
        let mut j = i;
        while j > 0
            && (binding_infos[j - 1].group, binding_infos[j - 1].binding)
                > (binding_infos[j].group, binding_infos[j].binding)
        {
            binding_infos.swap(j - 1, j);
            j -= 1;
        }
    }
    let mut grouped: Vec<(u32, Vec<BindingInfo>)> = Vec::new();
    for info in binding_infos {
        match grouped.last_mut() {
            Some((group, infos)) if *group == info.group => infos.push(info),
            _ => grouped.push((info.group, vec![info])),
        }
    }
    if let Some(group) = index_group
        && let Err(at) = grouped.binary_search_by_key(&group, |&(group, _)| group)
    {
        grouped.insert(at, (group, Vec::new()));
    }
    grouped
}
