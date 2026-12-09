//! The D3D12 shaders: `mln_glsl`'s GLSL, which naga writes as HLSL for the
//! root signature (`hlsl`) and DXC compiles to DXIL (`dxc`), when a program
//! is first used.

mod dxc;
pub(crate) mod hlsl;

use std::fmt::Write as _;
use std::sync::Arc;

use mln_gfx::disk_cache::DiskCache;
use mln_gfx::gpu::{GpuError, ShaderKey};
use mln_gfx::shaders::program::Program;
use mln_gfx::shaders::source::{GlslSource, HlslSource};
use mln_gfx::util_hash::HashMap;
use mln_glsl::{Module, ResourceUse, Stage};
use mln_hlsl::{Target, Variant};
use parking_lot::Mutex;

use self::dxc::Dxc;
use crate::log_target;

/// Compiles programs to DXIL, which it keeps in the disk cache
/// (`mln_gfx::disk_cache`) for the next process.
pub struct ShaderCompiler {
    dxc: Dxc,
    cache: Option<DiskCache>,
}

/// A program compiled to DXIL.
#[derive(Debug)]
pub struct CompiledProgram {
    pub name: &'static str,
    /// The program it is compiled from.
    pub program: &'static Program,
    pub vertex: Vec<u8>,
    pub fragment: Vec<u8>,
    /// The resources the stages use, each once.
    pub resources: Vec<ResourceUse>,
    /// Whether the vertex stage reads the vertex or instance index, which
    /// include the base vertex and the first instance in naga's special
    /// constants.
    pub reads_draw_offsets: bool,
    /// Spike: the variant, for DXIL that reads it from the special
    /// constants at run time (`mln_hlsl::dynamic_values`).
    pub variant_constants: Option<[u32; 2]>,
    /// Spike: whether its vertex stage has an input for each of the
    /// program's attributes in every variant, as one compiled from HLSL does.
    pub every_attribute: bool,
}

/// Spike: how a program with HLSL compiles, as `MLN_SPIKE_HLSL` says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HlslMode {
    /// From its GLSL through naga (`0`).
    Naga,
    /// By DXC, per variant, with the variant's constants as literals
    /// (`static`): option (a).
    Static,
    /// From the DXIL compiled ahead of time, which reads the variant from
    /// root constants (`dynamic`): option (b).
    Dynamic,
}

/// The mode of `program`: by default, the dashed lines compile per variant
/// and the plain lines read their variant at run time, so that one run of
/// the tests covers both.
fn hlsl_mode(program: &Program) -> HlslMode {
    match std::env::var("MLN_SPIKE_HLSL").as_deref() {
        Ok("0") => HlslMode::Naga,
        Ok("static") => HlslMode::Static,
        Ok("dynamic") => HlslMode::Dynamic,
        _ if program.name == "LineSDFShader" => HlslMode::Static,
        _ => HlslMode::Dynamic,
    }
}

impl ShaderCompiler {
    /// Loads DXC. Without `dxcompiler.dll` beside the executable or DLL that
    /// holds this crate or on the DLL search path, it fails with
    /// `GpuError::Unsupported`.
    pub fn new() -> Result<ShaderCompiler, GpuError> {
        let dxc = Dxc::load().map_err(|error| GpuError::Unsupported(format!("DXC: {error}")))?;
        Ok(ShaderCompiler { dxc, cache: DiskCache::open("d3d12") })
    }

    /// The program of `key` with its defines, compiled from `source` once a
    /// process: it doesn't depend on the device, and every renderer compiles
    /// the same.
    pub fn compile(&self, key: &ShaderKey) -> Result<Arc<CompiledProgram>, GpuError> {
        static PROGRAMS: Mutex<Option<HashMap<ShaderKey, Arc<CompiledProgram>>>> = Mutex::new(None);
        if let Some(program) = PROGRAMS.lock().get_or_insert_default().get(key) {
            return Ok(Arc::clone(program));
        }
        let declared = key.program();
        let program = match declared.sources.hlsl {
            Some(hlsl) if hlsl_mode(declared) != HlslMode::Naga => self
                .compile_spike(key, hlsl)
                .map_err(|error| GpuError::Invalid(format!("{}: {error}", declared.name)))?,
            _ => {
                let source = declared
                    .sources
                    .glsl
                    .ok_or_else(|| GpuError::Unsupported(format!("{} has no GLSL", declared.name)))?;
                self.compile_uncached(key, source)?
            }
        };
        let program = Arc::new(program);
        PROGRAMS.lock().get_or_insert_default().insert(key.clone(), Arc::clone(&program));
        Ok(program)
    }

    /// Spike: compiles the program of `key` from its HLSL without naga, as
    /// [`hlsl_mode`] says, with the bindings its program declares.
    fn compile_spike(&self, key: &ShaderKey, source: &'static HlslSource) -> Result<CompiledProgram, String> {
        let program = key.program();
        let resources = mln_hlsl::bindings(key)?
            .into_iter()
            .map(|mln_hlsl::Binding { set, binding, size }| ResourceUse { set, binding, size })
            .collect();
        let (vertex, fragment, variant_constants) = if hlsl_mode(program) == HlslMode::Dynamic
            && let Some(dxil) = &source.dxil
        {
            let _span = tracing::trace_span!(target: log_target::RENDER, "dxil_load").entered();
            (dxil.vertex.to_vec(), dxil.fragment.to_vec(), Some(mln_hlsl::dynamic_values(key)?))
        } else {
            let compile = |stage| -> Result<Vec<u8>, String> {
                let text = mln_hlsl::compose(source, program, stage, Target::Dxil, Variant::Static(key))?;
                let hlsl = hlsl::Hlsl { source: text, entry_point: "main".to_owned(), hlsl_2021: true };
                self.dxc.compile(stage, &hlsl, self.cache.as_ref()).map_err(|error| format!("{stage:?}: {error}"))
            };
            (compile(Stage::Vertex)?, compile(Stage::Fragment)?, None)
        };
        Ok(CompiledProgram {
            name: program.name,
            program,
            vertex,
            fragment,
            resources,
            reads_draw_offsets: false,
            variant_constants,
            every_attribute: true,
        })
    }

    fn compile_uncached(&self, key: &ShaderKey, source: &'static GlslSource) -> Result<CompiledProgram, GpuError> {
        let program = key.program();
        let mut defines = String::new();
        for (name, value) in key.define_values() {
            let _ = writeln!(defines, "#define {name} {value}");
        }
        self.compile_source(program, source, &defines)
            .map_err(|error| GpuError::Invalid(format!("{}: {error}", program.name)))
    }

    /// Compiles the HLSL `source` of a `stage`, whose entry point is
    /// `entry_point`, to DXIL for shader model 6.0: a host's own shaders, such
    /// as an overlay's, which bind through a root signature of the host's.
    pub fn compile_hlsl(&self, stage: Stage, source: &str, entry_point: &str) -> Result<Vec<u8>, GpuError> {
        let hlsl = hlsl::Hlsl { source: source.to_owned(), entry_point: entry_point.to_owned(), hlsl_2021: false };
        self.dxc.compile(stage, &hlsl, self.cache.as_ref()).map_err(GpuError::Invalid)
    }

    /// Compiles `program` from `source` with `defines` (`#define` lines).
    pub(crate) fn compile_source(
        &self,
        program: &'static Program,
        source: &'static GlslSource,
        defines: &str,
    ) -> Result<CompiledProgram, String> {
        let mut resources: Vec<ResourceUse> = Vec::new();
        let mut reads_draw_offsets = false;
        let mut compile = |stage| -> Result<Vec<u8>, String> {
            let module = Module::parse(stage, &mln_glsl::compose(source, program, stage, defines)?)?;
            reads_draw_offsets |= module.module.entry_points.iter().any(|entry_point| {
                entry_point.function.arguments.iter().any(|argument| {
                    matches!(
                        argument.binding,
                        Some(naga::Binding::BuiltIn(naga::BuiltIn::VertexIndex | naga::BuiltIn::InstanceIndex))
                    )
                })
            });
            for resource in module.resources()? {
                if !resources.contains(&resource) {
                    resources.push(resource);
                }
            }
            let hlsl = hlsl::write(stage, &module)?;
            self.dxc.compile(stage, &hlsl, self.cache.as_ref()).map_err(|error| format!("{stage:?}: {error}"))
        };
        let vertex = compile(Stage::Vertex)?;
        let fragment = compile(Stage::Fragment)?;
        Ok(CompiledProgram {
            name: program.name,
            program,
            vertex,
            fragment,
            resources,
            reads_draw_offsets,
            variant_constants: None,
            every_attribute: false,
        })
    }
}
