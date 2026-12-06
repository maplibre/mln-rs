//! The binding generator of mln-rs (`mise run generate:bindings`).
//!
//! [`extract()`] reads the binding surface, the annotated Rust sources in
//! `ffi/runtime/src/api`, into the model of `mln_ffi_model::schema`, which
//! [`generate`] writes as `ffi/runtime/api.json`, with the outputs of the
//! emitters ([`emit`]) that are committed: the C library's headers of the
//! model's modules in `ffi/c/include` and its exports in
//! `ffi/c/src/exports`; the Rust adapters of the `GObject` binding
//! (`bindings/gobject/src/generated`), the Kotlin binding's JNI library
//! (`bindings/kotlin/android/src/generated`), the Python binding
//! (`bindings/python/src/generated`) and the TypeScript binding
//! (`bindings/typescript/src/generated`); and the `GObject`, Kotlin, Python,
//! TypeScript, Zig, C++, Go, Swift, .NET and Dart bindings' public API dumps.
//! Emitters read only that model, never the Rust sources. The generated Rust
//! is formatted with the nightly rustfmt that dprint runs ([`rustfmt`]), and
//! the generated C++, TypeScript and the `GObject` binding's header with
//! dprint ([`cppfmt`]).

pub mod cppfmt;
pub mod emit;
pub mod extract;
pub mod rustfmt;
#[cfg(test)]
mod snapshot;

use std::path::{Path, PathBuf};

use mln_ffi_model::schema::Api;

/// The surface's sources, relative to the repository.
pub const API_DIR: &str = "ffi/runtime/src/api";
/// The committed model, relative to the repository.
pub const API_JSON: &str = "ffi/runtime/api.json";

/// The directories whose files the generator writes, relative to the
/// repository, each with the extension of the files that it owns there, or
/// `None` for every file. The TypeScript binding's generated directory also
/// holds the modules that its build writes.
const OWNED_DIRS: &[(&str, Option<&str>)] = &[
    (emit::c::EXPORTS_DIR, None),
    (emit::gobject::ADAPTER_DIR, None),
    (emit::kotlin::ADAPTER_DIR, None),
    (emit::python::ADAPTER_DIR, None),
    (emit::typescript::ADAPTER_DIR, Some("rs")),
];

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

/// Every file that the generator writes for the repository at `repo`, its
/// Rust formatted as [`rustfmt::format`] does, its TypeScript as
/// [`cppfmt::format_typescript`] does, and the `GObject` binding's header as
/// [`cppfmt::format_where`] does.
///
/// # Errors
///
/// The sources' errors, each with its file and line, an emitter's, or
/// rustfmt's or dprint's, such as that the pinned rustfmt isn't installed.
pub fn generate(repo: &Path) -> Result<Vec<Output>, extract::Errors> {
    let mut outputs = emit_all(repo)?;
    rustfmt::format(repo, &mut outputs).map_err(|error| extract::Errors(vec![error.to_string()]))?;
    cppfmt::format_typescript(repo, &mut outputs).map_err(|error| extract::Errors(vec![error.to_string()]))?;
    cppfmt::format_where(repo, &mut outputs, formatted_header, "C")
        .map_err(|error| extract::Errors(vec![error.to_string()]))?;
    Ok(outputs)
}

/// Whether `path` is a generated C header that dprint formats: the `GObject`
/// binding's API dump, which is the header that its build formats.
fn formatted_header(path: &Path) -> bool {
    path == Path::new(emit::gobject::API_DUMP)
}

/// Every file that the generator writes for the repository at `repo`, its
/// Rust as the emitters write it, before rustfmt.
fn emit_all(repo: &Path) -> Result<Vec<Output>, extract::Errors> {
    let api = extract(repo)?;
    let read = |path: &str| {
        std::fs::read_to_string(repo.join(path)).map_err(|error| extract::Errors(vec![format!("{path}: {error}")]))
    };
    let support = read(emit::zig::SUPPORT)?;
    let cpp_support = read(emit::cpp::SUPPORT)?;
    let go_runtime = go_runtime(repo).map_err(|error| extract::Errors(vec![error]))?;
    let dotnet = emit::dotnet::read_runtime(repo).map_err(|error| extract::Errors(vec![error]))?;
    let dart_runtime = read(emit::dart::PUBLIC_RUNTIME)?;
    let kotlin = emit::kotlin::read_runtime(repo).map_err(|error| extract::Errors(vec![error]))?;
    let typescript = emit::typescript::read_sources(repo).map_err(|error| extract::Errors(vec![error]))?;
    let mut outputs = vec![Output { path: PathBuf::from(API_JSON), contents: api_json(&api) }];
    let emitted = || -> Result<Vec<Output>, String> {
        let mut outputs: Vec<Output> = emit::c::headers(&api)?
            .into_iter()
            .map(|output| Output { path: Path::new(emit::c::INCLUDE_DIR).join(output.path), contents: output.contents })
            .collect();
        outputs.extend(emit::c::exports(&api)?);
        outputs.extend(emit::gobject::adapter(&api)?);
        outputs.push(emit::gobject::api_dump(&api)?);
        outputs.extend(emit::kotlin::adapter(&api)?);
        outputs.extend(emit::python::adapter(&api)?);
        outputs.push(emit::python::api_dump(&api)?);
        outputs.push(emit::zig::api_dump(&api, &support)?);
        outputs.push(emit::cpp::api_dump(&api, &cpp_support)?);
        outputs.push(emit::go::api_dump(&api, &go_runtime)?);
        outputs.push(emit::swift::api_dump(&api, &emit::swift::runtime_sources(repo)?)?);
        outputs.push(emit::dotnet::api_dump(&api, &dotnet)?);
        outputs.push(emit::dart::api_dump(&api, &dart_runtime)?);
        outputs.extend(emit::typescript::adapter(&api)?);
        outputs.push(emit::typescript::api_dump(&api, &typescript)?);
        outputs.push(emit::kotlin::api_dump(&api, &kotlin)?);
        Ok(outputs)
    };
    outputs.extend(emitted().map_err(|error| extract::Errors(vec![error]))?);
    Ok(outputs)
}

/// The Go binding's handwritten runtime in the repository at `repo`: each
/// Go file of [`emit::go::RUNTIME_DIR`] but the generated ones and tests,
/// by name, with its text, in order of name.
///
/// # Errors
///
/// When a file can't be read.
pub fn go_runtime(repo: &Path) -> Result<Vec<(String, String)>, String> {
    let dir = repo.join(emit::go::RUNTIME_DIR);
    let entries = std::fs::read_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let go = Path::new(&name).extension().is_some_and(|extension| extension.eq_ignore_ascii_case("go"));
        if !go || name.ends_with("_gen.go") || name.ends_with("_test.go") {
            continue;
        }
        let text = std::fs::read_to_string(entry.path()).map_err(|error| format!("{name}: {error}"))?;
        files.push((name, text));
    }
    files.sort();
    Ok(files)
}

/// The files in the generator's own directories of the repository at
/// `repo`, such as `ffi/c/src/exports`, and the generated headers among the
/// handwritten ones, that `outputs` leave out.
#[must_use]
pub fn orphans(repo: &Path, outputs: &[Output]) -> Vec<PathBuf> {
    let files = |&(dir, extension): &(&'static str, Option<&'static str>)| {
        std::fs::read_dir(repo.join(dir))
            .into_iter()
            .flatten()
            .flatten()
            .map(move |entry| Path::new(dir).join(entry.file_name()))
            .filter(move |path| extension.is_none_or(|extension| path.extension().is_some_and(|own| own == extension)))
    };
    let headers = Path::new(emit::c::INCLUDE_DIR).join("maplibre_native_c");
    let generated_headers = std::fs::read_dir(repo.join(&headers))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| headers.join(entry.file_name()))
        .filter(|path| std::fs::read_to_string(repo.join(path)).is_ok_and(|text| text.starts_with(emit::c::MARKER)));
    OWNED_DIRS
        .iter()
        .flat_map(files)
        .chain(generated_headers)
        .filter(|path| !outputs.iter().any(|output| &output.path == path))
        .collect()
}

/// The generated files of the repository at `repo` that differ from what
/// the generator writes, and the [`orphans`] that it no longer writes.
///
/// Without the pinned rustfmt, a Rust file is compared as syn parses it and
/// prettyplease prints it, which leaves out its formatting and comments:
/// CI, which has the pinned rustfmt, compares them exactly.
///
/// # Errors
///
/// The sources' errors, each with its file and line, an emitter's, or
/// rustfmt's when it rejects a file.
pub fn stale(repo: &Path) -> Result<Vec<PathBuf>, extract::Errors> {
    let mut outputs = emit_all(repo)?;
    let exact = match rustfmt::format(repo, &mut outputs) {
        Ok(()) => true,
        Err(rustfmt::Error::Missing(_)) => false,
        Err(error @ rustfmt::Error::Failed(_)) => return Err(extract::Errors(vec![error.to_string()])),
    };
    let exact_dprint = match cppfmt::format_typescript(repo, &mut outputs)
        .and_then(|()| cppfmt::format_where(repo, &mut outputs, formatted_header, "C"))
    {
        Ok(()) => true,
        Err(cppfmt::Error::Missing(_)) => false,
        Err(error @ cppfmt::Error::Failed(_)) => return Err(extract::Errors(vec![error.to_string()])),
    };
    let orphans = orphans(repo, &outputs);
    Ok(outputs
        .into_iter()
        .filter(|output| {
            let committed = std::fs::read_to_string(repo.join(&output.path)).ok();
            let rust = output.path.extension().is_some_and(|extension| extension == "rs");
            let typescript = output.path.extension().is_some_and(|extension| extension == "ts");
            match committed {
                Some(committed) if rust && !exact => rustfmt::normalized(&committed)
                    .is_none_or(|committed| Some(committed) != rustfmt::normalized(&output.contents)),
                Some(committed) if (typescript || formatted_header(&output.path)) && !exact_dprint => {
                    cppfmt::normalized(&committed) != cppfmt::normalized(&output.contents)
                }
                committed => committed.as_deref() != Some(&output.contents),
            }
        })
        .map(|output| output.path)
        .chain(orphans)
        .collect())
}
