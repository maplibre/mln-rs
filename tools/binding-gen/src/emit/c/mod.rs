//! The C emitter: from the model alone, the Rust exports in
//! `ffi/c/src/exports`, and a C header for each module of the model.
//!
//! Every C name comes from the model's C projection (`mln_ffi_model::c`):
//! the emitter derives none.
//!
//! - `names`: the names that the emitter makes of the model's C names.
//! - `lower`: the model's types as C types, and functions as C parameter
//!   lists.
//! - `header`: a module's header.
//! - `rust`: a module's exports, which decode their C arguments, call the
//!   binding surface and encode its results, over ffi/c's handwritten
//!   primitives.
//!
//! Every rule applies to every item alike: nothing here names an item of the
//! surface.

pub(crate) mod header;
pub(crate) mod lower;
pub(crate) mod names;
pub(crate) mod rust;

use std::path::PathBuf;

use mln_ffi_model::index::{Index, Segment, Target};
use mln_ffi_model::schema::{Api, ErrorKind, TypeDef};

use crate::Output;

/// The directory of the exports, relative to the repository.
pub const EXPORTS_DIR: &str = "ffi/c/src/exports";

/// The exports of every module that has functions, and their `mod.rs`.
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
    outputs.push(Output { path: PathBuf::from(EXPORTS_DIR).join("mod.rs"), contents: rust::mod_rs(&modules) });
    Ok(outputs)
}

/// A header for each module of the model, at
/// `maplibre_native_c/<module>.h` under the directory that the outputs'
/// paths are relative to.
///
/// # Errors
///
/// When an item has no C form.
pub fn headers(api: &Api) -> Result<Vec<Output>, String> {
    let model = Index::new(api);
    api.modules
        .iter()
        .map(|module| {
            Ok(Output {
                path: PathBuf::from("maplibre_native_c").join(format!("{}.h", module.name)),
                contents: header::module(&model, module)?,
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
        Target::Variant { variant, .. } => variant.c.clone(),
    }
}

/// `text` with each intra-doc link as the C name it stands for, or as its
/// own text when it has some.
pub(crate) fn text(model: &Index<'_>, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for segment in model.segments(text) {
        match segment {
            Segment::Text(text) | Segment::Link { label: Some(text), .. } => out.push_str(text),
            Segment::Link { target: Some(target), label: None, .. } => out.push_str(&link(target)),
            Segment::Link { id, target: None, label: None } => out.push_str(id),
        }
    }
    out
}

/// The word that names a value of `def` in C: an object's receiver, and the
/// parameter of a struct.
pub(crate) fn receiver(def: &TypeDef) -> Result<&str, String> {
    def.c.receiver.as_deref().ok_or_else(|| format!("`{}` has no C receiver", def.id))
}

/// The status that a C function returns for an error of `kind`.
pub(crate) fn status(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::InvalidArgument => "MLN_STATUS_INVALID_ARGUMENT",
        ErrorKind::InvalidState => "MLN_STATUS_INVALID_STATE",
        ErrorKind::Unsupported => "MLN_STATUS_UNSUPPORTED",
        ErrorKind::Failed => "MLN_STATUS_NATIVE_ERROR",
        ErrorKind::Cancelled => "MLN_STATUS_CANCELLED",
        ErrorKind::Busy => "MLN_STATUS_BUSY",
        ErrorKind::TargetLost => "MLN_STATUS_TARGET_LOST",
        ErrorKind::NotFound => "MLN_STATUS_NOT_FOUND",
        ErrorKind::AlreadyExists => "MLN_STATUS_ALREADY_EXISTS",
    }
}
