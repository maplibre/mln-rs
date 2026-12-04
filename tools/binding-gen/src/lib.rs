//! The binding generator of mln-rs (`mise run generate:bindings`).
//!
//! [`extract()`] reads the binding surface, the annotated Rust sources in
//! `ffi/runtime/src/api`, into the model of `mln_ffi_model::schema`, which
//! [`generate`] writes as `ffi/runtime/api.json`, with the outputs of the
//! emitters ([`emit`]) that are committed: the C library's exports in
//! `ffi/c/src/exports`, the Python binding's extension module in
//! `bindings/python/src/generated`, and the Python and Zig bindings' public
//! API dumps. Emitters read only that model, never the Rust sources.

pub mod emit;
pub mod extract;
#[cfg(test)]
mod snapshot;

use std::path::{Path, PathBuf};

use mln_ffi_model::schema::Api;

/// The surface's sources, relative to the repository.
pub const API_DIR: &str = "ffi/runtime/src/api";
/// The committed model, relative to the repository.
pub const API_JSON: &str = "ffi/runtime/api.json";

/// The directories whose every file the generator writes, relative to the
/// repository.
const OWNED_DIRS: &[&str] = &[emit::c::EXPORTS_DIR, emit::python::ADAPTER_DIR];

/// A file that the generator writes.
#[derive(Debug)]
pub struct Output {
    /// The file's path, relative to the repository.
    pub path: PathBuf,
    pub contents: String,
}

/// The model of the binding surface of the repository at `repo`.
///
/// # Errors
///
/// The sources' errors, each with its file and line.
pub fn extract(repo: &Path) -> Result<Api, extract::Errors> {
    extract::extract(&repo.join(API_DIR), repo)
}

/// api.json's text: pretty-printed JSON with a trailing newline.
#[must_use]
pub fn api_json(api: &Api) -> String {
    // A model of plain data always serializes.
    let mut json = serde_json::to_string_pretty(api).unwrap_or_default();
    json.push('\n');
    json
}

/// Every file that the generator writes for the repository at `repo`.
///
/// # Errors
///
/// The sources' errors, each with its file and line, or an emitter's.
pub fn generate(repo: &Path) -> Result<Vec<Output>, extract::Errors> {
    let api = extract(repo)?;
    let support = std::fs::read_to_string(repo.join(emit::zig::SUPPORT))
        .map_err(|error| extract::Errors(vec![format!("{}: {error}", emit::zig::SUPPORT)]))?;
    let mut outputs = vec![Output { path: PathBuf::from(API_JSON), contents: api_json(&api) }];
    let emitted = || -> Result<Vec<Output>, String> {
        let mut outputs = emit::c::exports(&api)?;
        outputs.extend(emit::python::adapter(&api)?);
        outputs.push(emit::python::api_dump(&api)?);
        outputs.push(emit::zig::api_dump(&api, &support)?);
        Ok(outputs)
    };
    outputs.extend(emitted().map_err(|error| extract::Errors(vec![error]))?);
    Ok(outputs)
}

/// The files in the generator's own directories of the repository at
/// `repo`, such as `ffi/c/src/exports`, that `outputs` leave out.
#[must_use]
pub fn orphans(repo: &Path, outputs: &[Output]) -> Vec<PathBuf> {
    OWNED_DIRS
        .iter()
        .flat_map(|dir| {
            std::fs::read_dir(repo.join(dir))
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| Path::new(dir).join(entry.file_name()))
        })
        .filter(|path| !outputs.iter().any(|output| &output.path == path))
        .collect()
}

/// The generated files of the repository at `repo` that differ from what
/// the generator writes, and the [`orphans`] that it no longer writes.
///
/// # Errors
///
/// The sources' errors, each with its file and line, or an emitter's.
pub fn stale(repo: &Path) -> Result<Vec<PathBuf>, extract::Errors> {
    let outputs = generate(repo)?;
    let orphans = orphans(repo, &outputs);
    Ok(outputs
        .into_iter()
        .filter(|output| std::fs::read_to_string(repo.join(&output.path)).ok().as_deref() != Some(&output.contents))
        .map(|output| output.path)
        .chain(orphans)
        .collect())
}
