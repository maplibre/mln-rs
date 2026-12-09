//! Spike: a program's HLSL ([`HlslSource`]) for the Vulkan and D3D12
//! backends without naga.
//!
//! A program's variants are constants of the source, not preprocessor
//! defines ([`constants`]): SPIR-V specialization constants on Vulkan, and on
//! D3D12 either literals of a source compiled per variant or values read
//! from root constants by one precompiled DXIL per program ([`Variant`]). The
//! declarations of what the program reads come from the [`Program`]
//! ([`compose`]), at the bindings of `mln_glsl::layout`, and so do the
//! bindings a variant uses ([`bindings`]): no backend reflects on a shader.
//!
//! The crate is empty on Apple platforms other than macOS and in the
//! browser build.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(not(any(all(target_vendor = "apple", not(target_os = "macos")), target_family = "wasm")))]

mod declarations;
mod prelude;

use std::fmt::Write as _;

use mln_gfx::gpu::ShaderKey;
pub use mln_gfx::shaders::program::Stage;
use mln_gfx::shaders::program::{GLOBE_DEFINE, Program, TERRAIN_DEFINE};
use mln_gfx::shaders::source::HlslSource;

/// The space of D3D12's root constants, after the descriptor sets'.
pub const ROOT_CONSTANT_SPACE: u32 = 4;
/// The register in [`ROOT_CONSTANT_SPACE`] of the root constants that
/// follow the draw's index: the first vertex and instance and one more, then
/// a [`Variant::Dynamic`] stage's variant ([`dynamic_values`]).
pub const SPECIAL_CONSTANTS_REGISTER: u32 = 1;
/// The space of D3D12's sampler heap.
pub const SAMPLER_HEAP_SPACE: u32 = ROOT_CONSTANT_SPACE + 1;
/// The register in the image set's space of the buffer of a draw's sampler
/// indices into the heap.
pub const SAMPLER_INDEX_REGISTER: u32 = mln_glsl::layout::IMAGE_TEXTURE_COUNT as u32;
/// The samplers of D3D12's sampler heap.
pub const SAMPLER_HEAP_SIZE: u32 = 2048;

/// How a stage reads its variant.
#[derive(Clone, Copy, Debug)]
pub enum Variant<'a> {
    /// From SPIR-V specialization constants, which a pipeline sets
    /// ([`specialization`]).
    Specialized,
    /// From D3D12 root constants ([`dynamic_values`]), at run time: one DXIL
    /// for every variant.
    Dynamic,
    /// As literals of the source, for the variant of this key.
    Static(&'a ShaderKey),
}

/// What compiles a stage: Vulkan's SPIR-V or D3D12's DXIL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Spirv,
    Dxil,
}

/// The type of a [`Constant`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstantKind {
    Bool,
    Float,
}

/// A value of a program's variant that its source reads by `name`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Constant {
    /// Its specialization constant id, and its index in
    /// [`specialization`]'s values.
    pub id: u32,
    pub name: String,
    pub kind: ConstantKind,
}

/// The device pixel ratio's constant, whose value a key's
/// `DEVICE_PIXEL_RATIO=<ratio>` define gives.
const PIXEL_RATIO: &str = "DEVICE_PIXEL_RATIO";
/// The define that every key of a program with
/// [`clip_layer_depth`](Program::clip_layer_depth) has: a literal, not a
/// variant.
const CLIP_LAYER_DEPTH: &str = "CLIP_LAYER_DEPTH";

/// The constants of `program`'s variants: the pixel ratio, the globe, the
/// terrain, a `HAS_UNIFORM_u_<name>` for each property and each variant
/// define, in that order and numbered from 0.
#[must_use]
pub fn constants(program: &Program) -> Vec<Constant> {
    let mut names = vec![(PIXEL_RATIO.to_owned(), ConstantKind::Float)];
    names.push((GLOBE_DEFINE.to_owned(), ConstantKind::Bool));
    names.push((TERRAIN_DEFINE.to_owned(), ConstantKind::Bool));
    for property in program.properties {
        names.push((format!("HAS_UNIFORM_u_{}", property.name), ConstantKind::Bool));
    }
    for define in program.variant_defines() {
        names.push((define.to_owned(), ConstantKind::Bool));
    }
    names.into_iter().enumerate().map(|(id, (name, kind))| Constant { id: id as u32, name, kind }).collect()
}

/// The value of each of `key`'s program's [`constants`], as 32-bit words:
/// a bool as 0 or 1, a float as its bits. Fails for a define the program
/// has no constant for.
pub fn specialization(key: &ShaderKey) -> Result<Vec<u32>, String> {
    let constants = constants(key.program());
    let mut values: Vec<u32> = constants
        .iter()
        .map(|constant| match constant.kind {
            ConstantKind::Bool => 0,
            ConstantKind::Float => 1.0f32.to_bits(),
        })
        .collect();
    for (name, value) in key.define_values() {
        if name == CLIP_LAYER_DEPTH && key.program().clip_layer_depth {
            continue;
        }
        let constant = constants
            .iter()
            .find(|constant| constant.name == name)
            .ok_or_else(|| format!("{}: no constant for the define {name}", key.program().name))?;
        values[constant.id as usize] = match constant.kind {
            ConstantKind::Bool => 1,
            ConstantKind::Float => value
                .parse::<f32>()
                .map_err(|error| format!("{}: {name}={value}: {error}", key.program().name))?
                .to_bits(),
        };
    }
    Ok(values)
}

/// The root constants of a [`Variant::Dynamic`] stage: a bit per bool
/// constant, bit `id - 1`, and the pixel ratio's bits.
pub fn dynamic_values(key: &ShaderKey) -> Result<[u32; 2], String> {
    let values = specialization(key)?;
    let mut bits = 0u32;
    for (constant, value) in constants(key.program()).iter().zip(&values) {
        if constant.kind == ConstantKind::Bool && *value != 0 {
            let bit = constant.id.checked_sub(1).filter(|bit| *bit < 32).ok_or("too many constants")?;
            bits |= 1 << bit;
        }
    }
    Ok([bits, values[0]])
}

/// A buffer, texture or sampler that a variant binds, at `binding` of
/// descriptor set `set` of `mln_glsl::layout`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub set: u32,
    pub binding: u32,
    /// The bytes it reads of a buffer: a uniform block's size, or the
    /// stride of a storage buffer's elements. 0 for a texture or a sampler.
    pub size: u64,
}

/// What the variant of `key` binds, by its program's declarations rather
/// than by what its stages use: each buffer and texture of the variant's.
pub fn bindings(key: &ShaderKey) -> Result<Vec<Binding>, String> {
    declarations::bindings(key)
}

/// The source of `stage` of `program`: the variant's constants, the
/// declarations of what the program reads, the engine's helpers, and the
/// program's own source.
pub fn compose(
    source: &HlslSource,
    program: &Program,
    stage: Stage,
    target: Target,
    variant: Variant<'_>,
) -> Result<String, String> {
    let mut out = String::new();
    let _ = writeln!(out, "// {} {stage:?} for {target:?}, generated by mln_hlsl.", program.name);
    out.push_str(match target {
        Target::Spirv => "#define MLN_SPIRV 1\n",
        Target::Dxil => "#define MLN_DXIL 1\n",
    });
    write_constants(&mut out, program, target, variant)?;
    declarations::write(&mut out, program, stage, target)?;
    out.push_str(prelude::COMMON);
    if stage == Stage::Vertex {
        out.push_str(prelude::VERTEX);
    }
    out.push_str(source.shared);
    out.push_str(match stage {
        Stage::Vertex => source.vertex,
        Stage::Fragment => source.fragment,
    });
    Ok(out)
}

/// The arguments DXC compiles a [`compose`]d stage with, but the input.
#[must_use]
pub fn dxc_arguments(stage: Stage, target: Target) -> Vec<&'static str> {
    let profile = match stage {
        Stage::Vertex => "vs_6_0",
        Stage::Fragment => "ps_6_0",
    };
    let mut arguments = vec!["-E", "main", "-T", profile, "-HV", "2021", "-O3", "-Zpc"];
    if target == Target::Spirv {
        // SPIR-V 1.0 for Vulkan 1.0, whose clip space is y-down where the
        // source's is y-up, as D3D's is.
        arguments.extend(["-spirv", "-fspv-target-env=vulkan1.0"]);
        if stage == Stage::Vertex {
            arguments.push("-fvk-invert-y");
        }
    }
    arguments
}

fn write_constants(out: &mut String, program: &Program, target: Target, variant: Variant<'_>) -> Result<(), String> {
    let _ = writeln!(out, "static const bool {CLIP_LAYER_DEPTH} = {};", program.clip_layer_depth);
    let constants = constants(program);
    match variant {
        Variant::Specialized => {
            if target != Target::Spirv {
                return Err("specialization constants are SPIR-V's".to_owned());
            }
            for constant in &constants {
                let (ty, default) = match constant.kind {
                    ConstantKind::Bool => ("bool", "false"),
                    ConstantKind::Float => ("float", "1.0"),
                };
                let _ = writeln!(out, "[[vk::constant_id({})]] const {ty} {} = {default};", constant.id, constant.name);
            }
        }
        Variant::Dynamic => {
            let _ = writeln!(
                out,
                "cbuffer MlnVariant : register(b{SPECIAL_CONSTANTS_REGISTER}, space{ROOT_CONSTANT_SPACE}) {{\n    int mln_first_vertex;\n    int mln_first_instance;\n    uint mln_other;\n    uint mln_variant_bits;\n    float mln_variant_{PIXEL_RATIO};\n}};"
            );
            for constant in &constants {
                match constant.kind {
                    ConstantKind::Bool => {
                        let _ = writeln!(
                            out,
                            "#define {} ((mln_variant_bits & {}u) != 0u)",
                            constant.name,
                            1u32 << (constant.id - 1)
                        );
                    }
                    ConstantKind::Float => {
                        let _ = writeln!(out, "#define {0} mln_variant_{0}", constant.name);
                    }
                }
            }
        }
        Variant::Static(key) => {
            for (constant, value) in constants.iter().zip(specialization(key)?) {
                match constant.kind {
                    ConstantKind::Bool => {
                        let _ = writeln!(out, "static const bool {} = {};", constant.name, value != 0);
                    }
                    ConstantKind::Float => {
                        let _ = writeln!(out, "static const float {} = {:?};", constant.name, f32::from_bits(value));
                    }
                }
            }
        }
    }
    Ok(())
}
