//! The C emitter: from the model alone, the Rust exports in
//! `ffi/c/src/exports`, and a C header for each module of the model.
//!
//! Every C name comes from the model's C projection (`mln_ffi_model::c`):
//! the emitter derives none.
//!
//! Every C form comes from `super::c_abi`, which the bindings that call the
//! C library directly share.
//!
//! - `header`: a module's header.
//! - `rust`: a module's exports, which decode their C arguments, call the
//!   binding surface and encode its results, over ffi/c's handwritten
//!   primitives.
//! - `types`: the Rust form of the headers' types, which the exports and
//!   ffi/c's handwritten modules name.
//!
//! Every rule applies to every item alike: nothing here names an item of the
//! surface.

pub(crate) mod header;
pub(crate) mod rust;
pub(crate) mod types;

use std::collections::BTreeMap;
use std::path::PathBuf;

pub use header::{Handwritten, MARKER};
use mln_ffi_model::index::{Index, Segment, Target};
use mln_ffi_model::schema::Api;

use crate::Output;
use crate::emit::c_abi;

/// The directory of the exports, relative to the repository.
pub const EXPORTS_DIR: &str = "ffi/c/src/exports";

/// The exports of every module that has functions, the types of every
/// module's header (`types.rs`), and their `mod.rs`.
///
/// # Errors
///
/// When an item has no C form.
pub fn exports(api: &Api) -> Result<Vec<Output>, String> {
    let model = Index::new(api);
    let mut outputs = Vec::new();
    let mut modules = Vec::new();
    for module in &api.modules {
        if let Some(contents) = rust::module(&model, module)? {
            outputs.push(Output { path: PathBuf::from(EXPORTS_DIR).join(format!("{}.rs", module.name)), contents });
            modules.push(module.name.as_str());
        }
    }
    let mut items = Vec::new();
    for module in &api.modules {
        items.extend(header::module(&model, module, None)?.rust);
    }
    outputs.push(Output { path: PathBuf::from(EXPORTS_DIR).join("types.rs"), contents: types::file(&items)? });
    outputs.push(Output { path: PathBuf::from(EXPORTS_DIR).join("mod.rs"), contents: rust::mod_rs(&modules) });
    Ok(outputs)
}

/// The directory of the headers, relative to the repository.
pub const INCLUDE_DIR: &str = "ffi/c/include";

/// The directory of the handwritten fragments of generated headers,
/// relative to the repository: `<module>.h` holds what the module's header
/// declares that the model doesn't hold yet.
pub const HANDWRITTEN_DIR: &str = "ffi/c/handwritten";

/// A header for each module of the model, at
/// `maplibre_native_c/<module>.h` under the directory that the outputs'
/// paths are relative to, which ends with the declarations of the module's
/// fragment in `handwritten`, by module name.
///
/// # Errors
///
/// When an item has no C form, or a fragment's module is none of the
/// model's.
pub fn headers(api: &Api, handwritten: &BTreeMap<String, Handwritten>) -> Result<Vec<Output>, String> {
    if let Some(name) = handwritten.keys().find(|name| !api.modules.iter().any(|module| module.name == **name)) {
        return Err(format!("{HANDWRITTEN_DIR}/{name}.h is the fragment of no module of the binding model"));
    }
    let model = Index::new(api);
    c_abi::check_embedding(&model)?;
    api.modules
        .iter()
        .map(|module| {
            Ok(Output {
                path: PathBuf::from("maplibre_native_c").join(format!("{}.h", module.name)),
                contents: header::module(&model, module, handwritten.get(&module.name))?.header,
            })
        })
        .collect()
}

/// The C name that a link to `target` stands for: a function's with `()`, a
/// type's, a constant's, or a field's as `type.field`.
fn link(target: Target<'_>) -> String {
    match target {
        Target::Function(function) => format!("{}()", function.c),
        Target::Type(def) => def.c.name.clone(),
        Target::Constant(constant) => constant.c.clone(),
        Target::Field { owner, field } => format!("{}.{}", owner.c.name, field.name),
        Target::EnumValue { value, .. } => value.c.clone(),
        Target::FlagConstant { constant, .. } => constant.c.clone(),
        Target::FlagBit { owner, bit } => {
            owner.c.bits.as_ref().and_then(|bits| bits.get(&bit.name)).map_or_else(|| bit.name.clone(), str::to_owned)
        }
        Target::Variant { variant, .. } => variant.c.clone(),
    }
}

/// `text` with each intra-doc link as the C name it stands for, or as its
/// own text when it has some.
pub(crate) fn text(model: &Index<'_>, text: &str) -> String {
    linked(model, text, false)
}

/// `text` as [`text`] has it, for a Rust doc: each C name as code.
pub(crate) fn rust_text(model: &Index<'_>, text: &str) -> String {
    linked(model, text, true)
}

fn linked(model: &Index<'_>, text: &str, code: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for segment in model.segments(text) {
        match segment {
            Segment::Text(text) | Segment::Link { label: Some(text), .. } => out.push_str(text),
            Segment::Link { target: Some(target), label: None, .. } if code => {
                out.push('`');
                out.push_str(&link(target));
                out.push('`');
            }
            Segment::Link { target: Some(target), label: None, .. } => out.push_str(&link(target)),
            Segment::Link { id, target: None, label: None } => out.push_str(id),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::snapshot;

    /// What the emitter writes for every kind of item, as the snapshot in
    /// tests/fixtures/surface/c has it: the headers under `include/` and the
    /// exports under `exports/`.
    #[test]
    #[cfg_attr(
        any(target_os = "android", target_env = "ohos"),
        ignore = "reads the fixtures, which the device's copy of this package lacks"
    )]
    fn the_fixture_surface_emits_its_snapshot() {
        let api = snapshot::surface();
        let mut outputs: Vec<(PathBuf, String)> = headers(&api, &BTreeMap::new())
            .unwrap()
            .into_iter()
            .map(|output| (Path::new("include").join(output.path), output.contents))
            .collect();
        outputs.extend(exports(&api).unwrap().into_iter().map(|output| {
            let name = output.path.strip_prefix(EXPORTS_DIR).unwrap().to_owned();
            (Path::new("exports").join(name), output.contents)
        }));
        snapshot::check_dir(&snapshot::fixtures().join("surface/c"), &outputs);
    }
}
