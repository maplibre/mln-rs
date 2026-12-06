//! The linker that the C library's shared library links through: it narrows
//! the export list that rustc hands the real linker to the C API's `mln_*`
//! functions, then runs the real linker.
//!
//! rustc exports every `#[no_mangle]` item of every crate in a cdylib, such as
//! the class statics of objc2's `define_class!` on Apple platforms. The
//! library's own code reaches them, and the Objective-C runtime finds classes
//! by name, so nothing outside the library needs them, and a program that
//! links two libraries with the same symbols would get one of them.
//!
//! rustc writes the list to a file, an `-exported_symbols_list` for Apple's
//! ld and a `--version-script` for ELF linkers, and passes its path among the
//! arguments; this rewrites the file in place.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

/// The environment variable that runs the tool as a linker, naming the Rust
/// target whose `CARGO_TARGET_<TRIPLE>_LINKER` is the real linker.
pub(crate) const TARGET_ENV: &str = "MLN_RS_PACKAGE_LINKER_TARGET";

/// The C API's symbol prefix, as C names it.
pub(crate) const PREFIX: &str = "mln_";

/// Runs as rustc's linker for `triple`, with rustc's arguments.
pub(crate) fn run(triple: &str, args: &[OsString]) -> ExitCode {
    let linker = std::env::var_os(linker_env(triple)).unwrap_or_else(|| "cc".into());
    if let Err(message) = narrow(args) {
        eprintln!("mln-rs-package (linker): {message}");
        return ExitCode::FAILURE;
    }
    match Command::new(&linker).args(args).status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => ExitCode::from(status.code().map_or(1, |code| code as u8)),
        Err(error) => {
            eprintln!("mln-rs-package (linker): couldn't run {}: {error}", linker.to_string_lossy());
            ExitCode::FAILURE
        }
    }
}

/// The variable through which Cargo, cargo-zigbuild and the mise environments
/// name a target's linker.
pub(crate) fn linker_env(triple: &str) -> String {
    format!("CARGO_TARGET_{}_LINKER", triple.to_uppercase().replace('-', "_"))
}

fn narrow(args: &[OsString]) -> Result<(), String> {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
    let list = export_list(&args).ok_or("rustc passed no export list")?;
    let text =
        std::fs::read_to_string(&list.path).map_err(|e| format!("couldn't read {}: {e}", list.path.display()))?;
    let narrowed = match list.kind {
        ListKind::Apple => narrow_apple_list(&text),
        ListKind::VersionScript => narrow_version_script(&text),
    };
    if !narrowed.contains(PREFIX) {
        return Err(format!("{} names no {PREFIX} symbol", list.path.display()));
    }
    std::fs::write(&list.path, narrowed).map_err(|e| format!("couldn't write {}: {e}", list.path.display()))
}

#[derive(Debug, PartialEq, Eq)]
enum ListKind {
    Apple,
    VersionScript,
}

#[derive(Debug, PartialEq, Eq)]
struct ExportList {
    kind: ListKind,
    path: PathBuf,
}

/// The export list among a C compiler driver's arguments, whose `-Wl,`
/// arguments pass one or more comma-separated arguments to the linker.
fn export_list(args: &[String]) -> Option<ExportList> {
    let linker_args = args.iter().flat_map(|arg| match arg.strip_prefix("-Wl,") {
        Some(passed) => passed.split(',').collect::<Vec<_>>(),
        None => vec![arg.as_str()],
    });
    let mut previous = "";
    for arg in linker_args {
        if previous == "-exported_symbols_list" {
            return Some(ExportList { kind: ListKind::Apple, path: arg.into() });
        }
        if previous == "--version-script" {
            return Some(ExportList { kind: ListKind::VersionScript, path: arg.into() });
        }
        if let Some(path) = arg.strip_prefix("--version-script=") {
            return Some(ExportList { kind: ListKind::VersionScript, path: path.into() });
        }
        previous = arg;
    }
    None
}

/// An `-exported_symbols_list`, one symbol a line, with Mach-O's leading `_`.
fn narrow_apple_list(text: &str) -> String {
    let prefix = format!("_{PREFIX}");
    let mut out = String::new();
    for line in text.lines().filter(|line| line.trim().starts_with(&prefix)) {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// A version script, whose `global:` section rustc fills with one `symbol;` a
/// line, and whose `local:` section hides the rest.
fn narrow_version_script(text: &str) -> String {
    let mut global = false;
    let mut out = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.ends_with(':') {
            global = trimmed == "global:";
        } else if global && trimmed.ends_with(';') && !trimmed.starts_with(PREFIX) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(args: &[&str]) -> Vec<String> {
        args.iter().map(|&arg| arg.to_owned()).collect()
    }

    #[test]
    fn export_list_is_found_in_each_form_rustc_passes() {
        let apple = |path: &str| Some(ExportList { kind: ListKind::Apple, path: path.into() });
        let script = |path: &str| Some(ExportList { kind: ListKind::VersionScript, path: path.into() });
        for (input, expected) in [
            (args(&["-arch", "arm64", "-Wl,-exported_symbols_list,/t/list", "-o", "lib.dylib"]), apple("/t/list")),
            (args(&["-Wl,-exported_symbols_list", "-Wl,/t/list"]), apple("/t/list")),
            (args(&["-Wl,--as-needed,--version-script=/t/list.map"]), script("/t/list.map")),
            (args(&["-Wl,--version-script", "-Wl,/t/list.map"]), script("/t/list.map")),
            (args(&["-o", "build_script_build", "main.o"]), None),
        ] {
            assert_eq!(export_list(&input), expected, "{input:?}");
        }
    }

    #[test]
    fn apple_list_keeps_only_the_c_api() {
        let list = "_mln_map_create\n___CLASS_RawWindowMetalLayer\n_mln_c_version\n_rust_eh_personality\n";
        assert_eq!(narrow_apple_list(list), "_mln_map_create\n_mln_c_version\n");
    }

    #[test]
    fn version_script_keeps_only_the_c_api_and_hides_the_rest() {
        let script = "{\n  global:\n    mln_map_create;\n    ring_core_0_17_gcm_init;\n    mln_c_version;\n\n  local:\n    *;\n};\n";
        assert_eq!(
            narrow_version_script(script),
            "{\n  global:\n    mln_map_create;\n    mln_c_version;\n\n  local:\n    *;\n};\n"
        );
    }

    #[test]
    fn linker_env_follows_cargo() {
        assert_eq!(linker_env("aarch64-apple-ios-sim"), "CARGO_TARGET_AARCH64_APPLE_IOS_SIM_LINKER");
    }
}
