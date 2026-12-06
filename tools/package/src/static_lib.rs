//! The archive's static library: Cargo's, merged into one object whose only
//! global symbols are the C API's.
//!
//! A Rust static library defines the symbols of the standard library and of
//! every crate and C library it's built from as globals. A program that links
//! another Rust library, or its own copy of a C library such as SQLite, would
//! then link two definitions of one name. Merged into a relocatable object with
//! the rest made local, the library's code still reaches its own copies, and
//! the program sees only `mln_*`.
//!
//! The merge also leaves out the LLVM bitcode sections of the standard
//! library's prebuilt objects, which rustc leaves out of link-time
//! optimization: a C linker never reads them, and Go refuses an archive that
//! has them.
//!
//! The tools come from the Rust toolchain (rust-lld, and llvm-objcopy and
//! llvm-ar from its `llvm-tools` component), which read every target's
//! objects, except on Apple platforms, where Apple's `ld` and `libtool`
//! merge.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cargo::rustc_print;
use crate::target::{Format, MinOs, Target};

/// Writes the merged static library for `target` from Cargo's `input` to
/// `output`, using `work` for intermediate files.
pub(crate) fn merge(target: Target, input: &Path, output: &Path, work: &Path) -> Result<(), String> {
    let object = work.join("maplibre_native_c.o");
    // An archiver adds to an archive that's already there.
    match std::fs::remove_file(output) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("couldn't remove {}: {e}", output.display()));
        }
        _ => {}
    }
    match target.format {
        Format::Elf => {
            let tools = rust_tools()?;
            run(Command::new(tools.join("rust-lld"))
                .args(["-flavor", "gnu", "-r", "-o"])
                .arg(&object)
                .arg("--whole-archive")
                .arg(input))?;
            run(Command::new(tools.join("llvm-objcopy"))
                .args([
                    "--wildcard",
                    "--keep-global-symbol=mln_*",
                    // The final link keeps one COMDAT group of each name and
                    // discards the rest, which would drop code that the now
                    // local symbols still use.
                    "--remove-section=.group",
                    "--remove-section=.llvmbc",
                    "--remove-section=.llvmcmd",
                ])
                .arg(&object))?;
            run(Command::new(tools.join("llvm-ar")).args(["--format=gnu", "rcs"]).arg(output).arg(&object))
        }
        Format::MachO => {
            let Some(MinOs::Apple { version, ld_platform, .. }) = target.min_os else {
                return Err(format!("{} has no Apple deployment target", target.triple));
            };
            let stripped = work.join("stripped.a");
            run(Command::new(rust_tools()?.join("llvm-objcopy"))
                .args(["--remove-section=__LLVM,__bitcode", "--remove-section=__LLVM,__cmdline"])
                .arg(input)
                .arg(&stripped))?;
            // Apple's ld turns the globals that -exported_symbol doesn't name
            // into private externs, and those into locals.
            run(Command::new("xcrun")
                .args(["ld", "-r", "-arch", target.apple_arch(), "-platform_version", ld_platform, version, "0.0"])
                .args(["-exported_symbol", "_mln_*", "-o"])
                .arg(&object)
                .arg("-all_load")
                .arg(&stripped))?;
            // Without the time of this run, so that the archive is the same
            // from one packaging of a build to the next.
            run(Command::new("xcrun")
                .args(["libtool", "-static", "-o"])
                .arg(output)
                .arg(&object)
                .env("ZERO_AR_DATE", "1"))
        }
        // No linker merges COFF objects into one, so their symbols can't be
        // made local: Windows programs link the static library as Cargo
        // wrote it.
        Format::Coff => std::fs::copy(input, output)
            .map(drop)
            .map_err(|e| format!("couldn't copy {} to {}: {e}", input.display(), output.display())),
    }
}

/// The directory of the Rust toolchain's own binaries for this host.
fn rust_tools() -> Result<PathBuf, String> {
    let dir = Path::new(&rustc_print("sysroot")?).join("lib/rustlib").join(rustc_print("host-tuple")?).join("bin");
    if !dir.join(format!("llvm-objcopy{}", std::env::consts::EXE_SUFFIX)).is_file() {
        return Err("the Rust toolchain has no llvm-objcopy: run `rustup component add llvm-tools`".into());
    }
    Ok(dir)
}

fn run(command: &mut Command) -> Result<(), String> {
    let status = command.status().map_err(|e| format!("couldn't run {}: {e}", command.get_program().display()))?;
    if status.success() { Ok(()) } else { Err(format!("{command:?} failed with {status}")) }
}
