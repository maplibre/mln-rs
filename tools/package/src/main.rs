//! `mln-rs-package [<target>] [--profile <name>] [--out <dir>]`: builds the C
//! library (ffi/c) for a target, checks that it makes exactly the C API
//! visible, and lays it out with its headers, licenses and a manifest in a
//! per-target archive (`layout.rs`).

mod archive;
mod cargo;
mod layout;
mod linker;
mod static_lib;
mod symbols;
mod target;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::target::{Format, TARGETS, Target};

const USAGE: &str = "usage: mln-rs-package [<target>] [--profile <name>] [--out <dir>]
       mln-rs-package --list

Builds the C library for <target>, a Rust target triple or an archive's
platform name (by default this host's), checks that it makes exactly the C
API's functions visible, and writes <dir>/maplibre-native-c-<version>-<platform>.tar.gz.

  --profile <name>  Cargo's profile (default: release)
  --out <dir>       where to write the archive (default: <target dir>/package)
  --list            print the targets and their platform names";

fn main() -> ExitCode {
    let mut args = std::env::args_os();
    let _program = args.next();
    if let Some(triple) = std::env::var_os(linker::TARGET_ENV) {
        return linker::run(&triple.to_string_lossy(), &args.collect::<Vec<_>>());
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("mln-rs-package: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut target = None;
    let mut profile = "release".to_owned();
    let mut out = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--profile" => profile = args.next().ok_or(USAGE)?,
            "--out" => out = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            "--list" => {
                for target in TARGETS {
                    println!("{:28} {}", target.triple, target.platform);
                }
                return Ok(());
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ if target.is_none() && !arg.starts_with('-') => target = Some(arg),
            _ => return Err(USAGE.into()),
        }
    }
    let name = match target {
        Some(name) => name,
        None => cargo::rustc_print("host-tuple")?,
    };
    let target = Target::find(&name).ok_or_else(|| format!("no archive for {name}; `--list` lists the targets"))?;
    package(target, &profile, out)
}

fn package(target: Target, profile: &str, out: Option<PathBuf>) -> Result<(), String> {
    let metadata = cargo::Metadata::read(target)?;
    let version = metadata.version()?.to_owned();
    let include = metadata.workspace_root.join("ffi/c/include");
    let declared = symbols::declared(&include)?;

    // The build's files outside Cargo's, at the same path in every run: rustc
    // reports the static library's dependencies only when it builds it, and
    // Apple's ld records the paths of the objects it merges.
    let work = metadata.target_directory.join("package").join(target.triple).join(profile);
    std::fs::create_dir_all(&work).map_err(|e| format!("couldn't create {}: {e}", work.display()))?;
    let built = cargo::build(target, profile, &work)?;
    symbols::check(target.shared_library(), &declared, &symbols::exported(&built.shared, target.format)?)?;
    let static_lib = work.join(target.static_library());
    static_lib::merge(target, &built.static_lib, &static_lib, &work)?;
    if target.format != Format::Coff {
        symbols::check(target.static_library(), &declared, &symbols::global(&static_lib, target.format)?)?;
    }

    let headers = symbols::headers(&include)?
        .into_iter()
        .map(|path| {
            let relative = path.strip_prefix(&include).map_err(|e| e.to_string())?;
            let parts: Vec<_> = relative.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            Ok((parts.join("/"), path))
        })
        .collect::<Result<_, String>>()?;
    let inputs = layout::Inputs {
        target,
        commit: commit(&metadata.workspace_root),
        api_epoch: api_epoch(&include.join("maplibre_native_c/base.h"))?,
        android_api: std::env::var("MLN_ANDROID_API").ok(),
        shared: built.shared,
        static_lib,
        import_lib: built.import_lib,
        native_static_libs: built.native_static_libs,
        headers,
        license: metadata.workspace_root.join("LICENSE.md"),
        dependencies: metadata.dependencies(target)?,
        version,
    };
    let entries = layout::entries(&inputs)?;

    let out = out.unwrap_or_else(|| metadata.target_directory.join("package"));
    std::fs::create_dir_all(&out).map_err(|e| format!("couldn't create {}: {e}", out.display()))?;
    let root = layout::root(target, &inputs.version);
    let path = out.join(format!("{root}.tar.gz"));
    archive::write(&path, &root, &entries)?;
    println!("{}", path.display());
    Ok(())
}

/// The commit that the workspace is checked out at, if it's a Git checkout.
fn commit(root: &Path) -> Option<String> {
    let output = Command::new("git").arg("-C").arg(root).args(["rev-parse", "HEAD"]).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The API's epoch, `MLN_C_VERSION`, that `base.h` defines.
fn api_epoch(base: &Path) -> Result<u32, String> {
    let text = std::fs::read_to_string(base).map_err(|e| format!("couldn't read {}: {e}", base.display()))?;
    text.lines()
        .find_map(|line| line.strip_prefix("#define MLN_C_VERSION "))
        .and_then(|value| value.trim().trim_end_matches('u').parse().ok())
        .ok_or_else(|| format!("{} defines no MLN_C_VERSION", base.display()))
}
