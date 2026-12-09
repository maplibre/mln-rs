use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use mln_builtins::shaders::every_program;
use mln_gfx::shaders::program::Program;
use mln_gfx::shaders::source::HlslSource;
use mln_hlsl::{Stage, Target, Variant, compose, dxc_arguments};
use sha2::{Digest, Sha256};

/// The directory each program's compiled stages are in, relative to the
/// workspace.
fn directory(program: &Program) -> Result<&'static str, String> {
    match program.name {
        "LineShader" | "LineSDFShader" => Ok("crates/core/builtins/src/layers/line/hlsl"),
        name => Err(format!("{name}: no directory for its compiled stages")),
    }
}

fn workspace() -> PathBuf {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").map_or_else(|| PathBuf::from("tools/hlsl"), PathBuf::from);
    manifest.join("../..")
}

/// What a program compiles: each stage for each target, its file
/// extension, and its composed source.
fn units(program: &Program, source: &HlslSource) -> Result<Vec<(String, Stage, Target, String)>, String> {
    let mut units = Vec::new();
    for (target, variant, extension) in
        [(Target::Spirv, Variant::Specialized, "spv"), (Target::Dxil, Variant::Dynamic, "dxil")]
    {
        for (stage, name) in [(Stage::Vertex, "vert"), (Stage::Fragment, "frag")] {
            let text = compose(source, program, stage, target, variant)?;
            units.push((format!("{}.{name}.{extension}", program.name), stage, target, text));
        }
    }
    Ok(units)
}

/// The stamp of what a program's stages compile from: the hash of each
/// stage's composed source and DXC's arguments, then DXC's version.
fn stamp(units: &[(String, Stage, Target, String)], version: &str) -> String {
    let mut out = String::new();
    for (file, stage, target, text) in units {
        let mut hash = Sha256::new();
        hash.update(text.as_bytes());
        for argument in dxc_arguments(*stage, *target) {
            hash.update(argument.as_bytes());
            hash.update([0]);
        }
        let _ = write!(out, "{file} ");
        for byte in hash.finalize() {
            let _ = write!(out, "{byte:02x}");
        }
        out.push('\n');
    }
    let _ = writeln!(out, "dxc {version}");
    out
}

fn programs() -> impl Iterator<Item = (&'static Program, &'static HlslSource)> {
    every_program().filter_map(|program| Some((program, program.sources.hlsl?)))
}

/// spirv-opt, from `$SPIRV_OPT`, or `spirv-opt` on the path.
fn spirv_opt() -> PathBuf {
    std::env::var_os("SPIRV_OPT").map_or_else(|| PathBuf::from("spirv-opt"), PathBuf::from)
}

pub(crate) fn dxc() -> PathBuf {
    std::env::var_os("DXC").map_or_else(|| PathBuf::from("dxc"), PathBuf::from)
}

pub(crate) fn generate() -> Result<(), String> {
    let dxc = dxc();
    let version =
        Command::new(&dxc).arg("--version").output().map_err(|error| format!("{}: {error}", dxc.display()))?;
    let version = String::from_utf8_lossy(&version.stdout).trim().to_owned();
    let optimizer =
        Command::new(spirv_opt()).arg("--version").output().map_err(|error| format!("spirv-opt: {error}"))?;
    let optimizer =
        String::from_utf8_lossy(if optimizer.stdout.is_empty() { &optimizer.stderr } else { &optimizer.stdout });
    let version = format!("{version}; {}", optimizer.lines().next().unwrap_or_default());
    let scratch = tempfile::tempdir().map_err(|error| error.to_string())?;
    for (program, source) in programs() {
        let directory = workspace().join(directory(program)?);
        let units = units(program, source)?;
        for (file, stage, target, text) in &units {
            let input = scratch.path().join(format!("{file}.hlsl"));
            std::fs::write(&input, text).map_err(|error| error.to_string())?;
            let output = directory.join(file);
            let result = Command::new(&dxc)
                .args(dxc_arguments(*stage, *target))
                .arg("-Fo")
                .arg(&output)
                .arg(&input)
                .output()
                .map_err(|error| error.to_string())?;
            if !result.status.success() {
                return Err(format!("{file}:\n{}\n{text}", String::from_utf8_lossy(&result.stderr)));
            }
            // spirv-opt's optimizations after DXC's: the Maleoon 910's Vulkan
            // driver (B236) draws nothing from DXC's SPIR-V where it reuses an
            // access chain to a storage buffer's element across blocks, which
            // these combine.
            if *target == Target::Spirv {
                let result = Command::new(spirv_opt())
                    .args(["-O", "--target-env=vulkan1.0"])
                    .arg(&output)
                    .arg("-o")
                    .arg(&output)
                    .output()
                    .map_err(|error| format!("spirv-opt: {error}"))?;
                if !result.status.success() {
                    return Err(format!("{file}: spirv-opt:\n{}", String::from_utf8_lossy(&result.stderr)));
                }
            }
            eprintln!("{}", output.display());
        }
        std::fs::write(directory.join(format!("{}.stamp", program.name)), stamp(&units, &version))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The stamp at `path`, and DXC's version from its last line.
fn read_stamp(path: &Path) -> Result<(String, String), String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let version = text.lines().last().and_then(|line| line.strip_prefix("dxc ")).unwrap_or_default().to_owned();
    Ok((text, version))
}

pub(crate) fn check() -> Result<(), String> {
    let mut stale = Vec::new();
    for (program, source) in programs() {
        let path = workspace().join(directory(program)?).join(format!("{}.stamp", program.name));
        let (text, version) = read_stamp(&path)?;
        if stamp(&units(program, source)?, &version) != text {
            stale.push(program.name);
        }
    }
    if stale.is_empty() {
        Ok(())
    } else {
        Err(format!("stale SPIR-V and DXIL of {stale:?}: run `mise run generate:hlsl`"))
    }
}

/// Compiles every variant of each program as D3D12 compiles it on the
/// device, with the variant's constants as literals: each property per
/// vertex, all as uniforms and each alone as a uniform, in each projection.
pub(crate) fn compile_static_variants(dxc: &Path) -> Result<usize, String> {
    use mln_builtins::shaders::projection_variants;
    use mln_gfx::shaders::program_parameters::ProgramParameters;

    let scratch = tempfile::tempdir().map_err(|error| error.to_string())?;
    let parameters = ProgramParameters::new(2.0);
    let mut compiled = 0;
    for (program, source) in programs() {
        let mut uniform_sets: Vec<Vec<_>> = vec![Vec::new(), program.properties.iter().collect()];
        uniform_sets.extend(program.properties.iter().map(|property| vec![property]));
        for &projection in projection_variants(program) {
            for uniforms in &uniform_sets {
                let key = program.variant_key(&parameters, uniforms.iter().copied(), projection);
                for stage in [Stage::Vertex, Stage::Fragment] {
                    let text = compose(source, program, stage, Target::Dxil, Variant::Static(&key))?;
                    let input = scratch.path().join("stage.hlsl");
                    std::fs::write(&input, &text).map_err(|error| error.to_string())?;
                    let result = Command::new(dxc)
                        .args(dxc_arguments(stage, Target::Dxil))
                        .arg("-Fo")
                        .arg(scratch.path().join("stage.dxil"))
                        .arg(&input)
                        .output()
                        .map_err(|error| error.to_string())?;
                    if !result.status.success() {
                        return Err(format!("{key:?} {stage:?}:\n{}", String::from_utf8_lossy(&result.stderr)));
                    }
                    compiled += 1;
                }
            }
        }
    }
    Ok(compiled)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_checked_in_spirv_and_dxil_are_compiled_from_the_current_hlsl() {
        if let Err(error) = super::check() {
            panic!("{error}");
        }
    }

    // Where `DXC` names a compiler, every variant compiles as D3D12
    // compiles it on the device.
    #[test]
    fn every_variant_compiles_with_its_constants_as_literals() {
        let Some(dxc) = std::env::var_os("DXC") else { return };
        match super::compile_static_variants(std::path::Path::new(&dxc)) {
            Ok(count) => assert!(count > 0),
            Err(error) => panic!("{error}"),
        }
    }
}
