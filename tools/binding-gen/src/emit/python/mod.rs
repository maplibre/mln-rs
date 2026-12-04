//! The Python emitter: from the model alone, the `mln` package's Python
//! modules and stubs, which a build generates ([`emit`]), and its extension
//! module's Rust adapter over the FFI runtime, which is committed
//! ([`adapter`]), with the stubs as the binding's public API dump
//! ([`api_dump`]).
//!
//! - `plan`: the surface in Python's shapes, which both follow.
//! - `names`: Python's names for the model's.
//! - `docs`: docstrings, as reStructuredText with Sphinx cross-references.
//! - `py`: the Python modules and stubs.
//! - `rust`: the pyo3 adapter.
//!
//! Every rule applies to every item alike: nothing here names an item of the
//! surface.

mod docs;
mod names;
mod plan;
mod py;
mod rust;

#[cfg(test)]
mod tests;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use mln_ffi_model::index::Index;
use mln_ffi_model::schema::Api;

use crate::Output;

/// The directory of the adapter's generated Rust, relative to the
/// repository.
pub const ADAPTER_DIR: &str = "bindings/python/src/generated";

/// The package that [`emit`] writes, under the directory that holds it.
pub const PACKAGE: &str = docs::PACKAGE;

/// The binding's public API dump, relative to the repository: its stubs.
pub const API_DUMP: &str = "bindings/python/api.pyi";

/// The package's Python files, relative to the directory that holds the
/// package: a `.py` and a `.pyi` for each module, `errors`, `__init__` and
/// `py.typed`.
///
/// # Errors
///
/// When the surface has a form that the emitter doesn't generate yet.
pub fn emit(api: &Api) -> Result<Vec<Output>, String> {
    let index = Index::new(api);
    let plan = plan::Plan::new(&index)?;
    let package = Path::new(docs::PACKAGE);
    let mut outputs = Vec::new();
    for module in &api.modules {
        for (stub, extension) in [(false, "py"), (true, "pyi")] {
            outputs.push(Output {
                path: package.join(format!("{}.{extension}", names::module(&module.name))),
                contents: py::module(&plan, module, stub)?,
            });
        }
    }
    for (stub, extension) in [(false, "py"), (true, "pyi")] {
        outputs.push(Output { path: package.join(format!("__init__.{extension}")), contents: py::init(&plan, stub) });
        outputs.push(Output {
            path: package.join(format!("errors.{extension}")),
            contents: py::errors(stub, plan.error_kind.0 || plan.error_kind.1),
        });
    }
    outputs.push(Output { path: package.join("py.typed"), contents: String::new() });
    Ok(outputs)
}

/// The extension module's generated Rust, under [`ADAPTER_DIR`].
///
/// # Errors
///
/// When the surface has a form that the emitter doesn't generate yet.
pub fn adapter(api: &Api) -> Result<Vec<Output>, String> {
    let index = Index::new(api);
    let plan = plan::Plan::new(&index)?;
    let dir = PathBuf::from(ADAPTER_DIR);
    let mut outputs = vec![Output { path: dir.join("errors.rs"), contents: rust::errors_rs(plan.error_kind) }];
    let mut modules = Vec::new();
    for module in &api.modules {
        if let Some((contents, registers)) = rust::module(&plan, &module.name)? {
            outputs.push(Output { path: dir.join(format!("{}.rs", module.name)), contents });
            modules.push((module.name.clone(), registers));
        }
    }
    outputs.push(Output { path: dir.join("mod.rs"), contents: rust::mod_rs(&modules) });
    Ok(outputs)
}

/// The binding's public API dump, [`API_DUMP`]: each module's stub, under a
/// line that names it.
///
/// # Errors
///
/// When the surface has a form that the emitter doesn't generate yet.
pub fn api_dump(api: &Api) -> Result<Output, String> {
    let mut stubs: Vec<Output> = emit(api)?
        .into_iter()
        .filter(|output| output.path.extension().is_some_and(|extension| extension == "pyi"))
        .collect();
    stubs.sort_by(|a, b| a.path.cmp(&b.path));
    let mut contents = String::from(
        "# The public API of mln-rs's Python binding: the stubs of the `mln` package, which tools/binding-gen\n\
         # generates from ffi/runtime/api.json (`mise run generate:bindings`). Do not edit.\n",
    );
    for stub in stubs {
        let name = stub.path.with_extension("").to_string_lossy().replace(['/', '\\'], ".");
        let _ = write!(contents, "\n# ---- {name} ----\n\n");
        contents.push_str(stub.contents.strip_prefix(py::BANNER).unwrap_or(&stub.contents).trim_start());
    }
    Ok(Output { path: PathBuf::from(API_DUMP), contents })
}
