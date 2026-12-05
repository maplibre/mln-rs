//! The `GObject` emitter: from the model alone, the binding's public C
//! header, `maplibre-gobject.h`, whose gtk-doc comments carry the
//! introspection annotations that g-ir-scanner reads ([`emit`]), and the
//! Rust adapter that implements it over the FFI runtime ([`adapter`]).
//!
//! - `plan`: the surface in `GObject`'s shapes, which both follow.
//! - `names`: `GObject`'s names for the model's.
//! - `docs`: gtk-doc comment blocks, with gi-docgen's links.
//! - `header`: the header.
//! - `rust`: the adapter.
//!
//! Every rule applies to every item alike: nothing here names an item of the
//! surface.

mod docs;
mod header;
mod names;
mod plan;
mod rust;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

use mln_ffi_model::index::Index;
use mln_ffi_model::schema::Api;

use crate::Output;

/// The directory of the adapter's generated Rust, relative to the
/// repository.
pub const ADAPTER_DIR: &str = "bindings/gobject/src/generated";

/// The header that [`emit`] writes.
pub const HEADER: &str = "maplibre-gobject.h";

/// The binding's API dump, relative to the repository: the header's text.
pub const API_DUMP: &str = "bindings/gobject/api.h";

/// The introspection namespace and its version, as g-ir-scanner takes them.
pub const NAMESPACE: (&str, &str) = (names::NAMESPACE, names::VERSION);

/// The binding's public header, [`HEADER`], which is also its API dump.
///
/// # Errors
///
/// When the surface has a form that the emitter doesn't generate.
pub fn emit(api: &Api) -> Result<Vec<Output>, String> {
    let index = Index::new(api);
    let plan = plan::Plan::new(&index)?;
    Ok(vec![Output { path: PathBuf::from(HEADER), contents: header::header(&plan)? }])
}

/// The binding's API dump, [`API_DUMP`]: the header that [`emit`] writes,
/// which `generate` formats as it does the header.
///
/// # Errors
///
/// When the surface has a form that the emitter doesn't generate.
pub fn api_dump(api: &Api) -> Result<Output, String> {
    let index = Index::new(api);
    let plan = plan::Plan::new(&index)?;
    Ok(Output { path: PathBuf::from(API_DUMP), contents: header::header(&plan)? })
}

/// The adapter's generated Rust, under [`ADAPTER_DIR`].
///
/// # Errors
///
/// When the surface has a form that the emitter doesn't generate.
pub fn adapter(api: &Api) -> Result<Vec<Output>, String> {
    let index = Index::new(api);
    let plan = plan::Plan::new(&index)?;
    let dir = PathBuf::from(ADAPTER_DIR);
    let mut outputs = vec![Output { path: dir.join("errors.rs"), contents: rust::errors_rs(plan.decodes_error_kind) }];
    let mut modules = Vec::new();
    for module in &api.modules {
        if let Some(contents) = rust::module(&plan, &module.name)? {
            outputs.push(Output { path: dir.join(format!("{}.rs", module.name)), contents });
            modules.push(module.name.clone());
        }
    }
    outputs.push(Output { path: dir.join("mod.rs"), contents: rust::mod_rs(&modules) });
    Ok(outputs)
}
