//! Splits a relocation-preserving browser Wasm module at lazy seams before
//! `wasm-bindgen`, writing the rewritten primary module, the split chunks, and
//! their JavaScript loader (`__wasm_split.js`), and printing each split chunk's
//! path on stdout so `tools/web-build.sh` can run `wasm-opt` on it.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use wasmparser::{Parser, Payload};

const MARKER_SECTION: &str = "__wasm_split_unstable";

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("wasm-split: {message}");
            ExitCode::FAILURE
        }
    }
}

fn has_split_marker(bytes: &[u8]) -> Result<bool, String> {
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::CustomSection(section) = payload.map_err(|e| e.to_string())?
            && section.name() == MARKER_SECTION
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))
}

fn run() -> Result<ExitCode, String> {
    let mut check: Option<PathBuf> = None;
    let mut input: Option<PathBuf> = None;
    let mut main_out: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut main_module: Option<String> = None;
    let mut link_name = String::from("./__wasm_split.js");
    let mut verbose = false;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--check" => check = Some(PathBuf::from(next_arg(&mut args, "--check")?)),
            "--input" => input = Some(PathBuf::from(next_arg(&mut args, "--input")?)),
            "--main-out" => main_out = Some(PathBuf::from(next_arg(&mut args, "--main-out")?)),
            "--out-dir" => out_dir = Some(PathBuf::from(next_arg(&mut args, "--out-dir")?)),
            "--main-module" => main_module = Some(next_arg(&mut args, "--main-module")?),
            "--link-name" => link_name = next_arg(&mut args, "--link-name")?,
            "--verbose" => verbose = true,
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    if let Some(path) = check {
        let bytes = read_bytes(&path)?;
        return Ok(if has_split_marker(&bytes)? { ExitCode::SUCCESS } else { ExitCode::from(2) });
    }

    let input = input.ok_or("missing --input")?;
    let main_out = main_out.ok_or("missing --main-out")?;
    let out_dir = out_dir.ok_or("missing --out-dir")?;
    let main_module = main_module.ok_or("missing --main-module")?;

    fs::create_dir_all(&out_dir).map_err(|e| format!("create {}: {e}", out_dir.display()))?;
    if let Some(parent) = main_out.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }

    let bytes = read_bytes(&input)?;
    let mut opts = wasm_split_cli_support::Options::new(&bytes);
    opts.output_dir = &out_dir;
    opts.main_out_path = &main_out;
    opts.main_module = &main_module;
    opts.link_name = &link_name;
    opts.verbose = verbose;

    let split = wasm_split_cli_support::transform(opts).map_err(|e| format!("{e:#}"))?;
    for path in split.split_modules {
        println!("{}", path.display());
    }
    Ok(ExitCode::SUCCESS)
}

fn next_arg(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next().ok_or_else(|| format!("missing value for {flag}"))
}
