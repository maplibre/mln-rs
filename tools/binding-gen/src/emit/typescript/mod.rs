//! The TypeScript emitter: from the model alone, the `@maplibre/native`
//! package's host-neutral TypeScript, which a build generates ([`emit`]),
//! its native module's Rust adapter over the FFI runtime, which is
//! committed ([`adapter`]), and its declarations, with those of its
//! handwritten entries, as the binding's public API dump ([`api_dump`]).
//!
//! - `plan`: the surface in TypeScript's shapes, which all three follow.
//! - `names`: TypeScript's names for the model's.
//! - `docs`: `TSDoc`.
//! - `ts`: the TypeScript modules and their declarations.
//! - `dump`: the declarations of the package's handwritten TypeScript.
//! - `rust`: the adapter, written against the runtime's host-neutral `Cx`
//!   and `Value`, which each host's backend implements.
//!
//! Every rule applies to every item alike: nothing here names an item of the
//! surface.

mod docs;
mod dump;
pub(crate) mod names;
pub(crate) mod plan;
mod rust;
mod ts;

#[cfg(test)]
mod tests;

use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::index::Index;
use mln_ffi_model::schema::Api;

pub use self::dump::{SOURCES, read_sources};
use crate::Output;

/// The directory of the adapter's generated Rust, relative to the
/// repository.
pub const ADAPTER_DIR: &str = "bindings/typescript/src/generated";

/// The binding's public API dump, relative to the repository: its
/// declarations.
pub const API_DUMP: &str = "bindings/typescript/api.d.ts";

/// The package's generated TypeScript, relative to the directory that holds
/// it (`src/generated`): a `.ts` for each module, `errors.ts`, `native.ts`
/// and `index.ts`.
///
/// # Errors
///
/// When the surface has a form that the emitter doesn't generate yet.
pub fn emit(api: &Api) -> Result<Vec<Output>, String> {
    let index = Index::new(api);
    let plan = plan::Plan::new(&index)?;
    let mut outputs = Vec::new();
    for module in &api.modules {
        outputs.push(Output {
            path: PathBuf::from(format!("{}.ts", names::file(&module.name))),
            contents: ts::module(&plan, &module.name, false),
        });
    }
    outputs.push(Output { path: PathBuf::from("errors.ts"), contents: ts::errors(false) });
    outputs.push(Output { path: PathBuf::from("native.ts"), contents: ts::native(&plan) });
    outputs.push(Output { path: PathBuf::from("index.ts"), contents: ts::index(&plan) });
    Ok(outputs)
}

/// The native module's generated Rust, under [`ADAPTER_DIR`].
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
        if let Some(contents) = rust::module(&plan, &module.name)? {
            outputs.push(Output { path: dir.join(format!("{}.rs", module.name)), contents });
            modules.push(module.name.clone());
        }
    }
    outputs.push(Output { path: dir.join("mod.rs"), contents: rust::mod_rs(&modules) });
    Ok(outputs)
}

/// The binding's public API dump, [`API_DUMP`]: the declarations of the
/// errors, of each module, and of what the package's handwritten entries
/// export, from `sources` ([`read_sources`]), each under a line that names
/// it, and the functions that have no TypeScript form yet.
///
/// # Errors
///
/// When the surface has a form that the emitter doesn't generate yet, or an
/// entry re-exports a declaration that `sources` lack.
pub fn api_dump(api: &Api, sources: &[(String, String)]) -> Result<Output, String> {
    let index = Index::new(api);
    let plan = plan::Plan::new(&index)?;
    let mut contents = String::from(
        "// The public API of mln-rs's TypeScript binding: the declarations of the `@maplibre/native` package, which\n\
         // tools/binding-gen generates from ffi/runtime/api.json and the package's handwritten entries\n\
         // (`mise run generate:bindings`). Do not edit.\n",
    );
    let mut sections = vec![("errors".to_owned(), ts::errors(true))];
    let mut modules: Vec<&str> = api.modules.iter().map(|module| module.name.as_str()).collect();
    modules.sort_unstable();
    for module in modules {
        sections.push((names::file(module), ts::module(&plan, module, true)));
    }
    for (section, entry) in dump::ENTRIES {
        sections.push(((*section).to_owned(), format!("{}\n", dump::entry(sources, entry)?)));
    }
    for (name, section) in sections {
        let _ = write!(contents, "\n// ---- {name} ----\n\n");
        contents.push_str(section.strip_prefix(ts::BANNER).unwrap_or(&section).trim_start());
    }
    if !plan.skipped.is_empty() {
        contents.push_str("\n// ---- left out ----\n//\n// The functions that have no TypeScript form yet:\n//\n");
        for (id, reason) in &plan.skipped {
            let _ = writeln!(contents, "// - `{id}`: {reason}");
        }
    }
    Ok(Output { path: PathBuf::from(API_DUMP), contents })
}
