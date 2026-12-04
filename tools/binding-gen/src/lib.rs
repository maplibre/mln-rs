//! The binding generator of mln-rs (`mise run generate:bindings`).
//!
//! [`extract()`] reads the binding surface, the annotated Rust sources in
//! `ffi/runtime/src/api`, into the model of `mln_ffi_model::schema`, which
//! [`generate`] writes as `ffi/runtime/api.json`, with the outputs of the
//! emitters ([`emit`]) that are committed: the C library's exports in
//! `ffi/c/src/exports`. Emitters read only that model, never the Rust
//! sources.

pub mod emit;
pub mod extract;

use std::path::{Path, PathBuf};

use mln_ffi_model::schema::Api;

/// The surface's sources, relative to the repository.
pub const API_DIR: &str = "ffi/runtime/src/api";
/// The committed model, relative to the repository.
pub const API_JSON: &str = "ffi/runtime/api.json";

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
    let mut outputs = vec![Output { path: PathBuf::from(API_JSON), contents: api_json(&api) }];
    outputs.extend(emit::c::exports(&api).map_err(|error| extract::Errors(vec![error]))?);
    Ok(outputs)
}

/// The generated files of the repository at `repo` that differ from what
/// the generator writes.
///
/// # Errors
///
/// The sources' errors, each with its file and line, or an emitter's.
pub fn stale(repo: &Path) -> Result<Vec<PathBuf>, extract::Errors> {
    Ok(generate(repo)?
        .into_iter()
        .filter(|output| std::fs::read_to_string(repo.join(&output.path)).ok().as_deref() != Some(&output.contents))
        .map(|output| output.path)
        .collect())
}
