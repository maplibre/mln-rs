//! The C emitter: from the model alone, the Rust exports in
//! `ffi/c/src/exports`, and a C header for each module of the model.
//!
//! - `names`: the C names of the model's items.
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

use std::collections::BTreeMap;
use std::path::PathBuf;

use mln_ffi_model::schema::{Api, ErrorKind, Function, TypeDef, TypeKind};

use crate::Output;

/// The directory of the exports, relative to the repository.
pub const EXPORTS_DIR: &str = "ffi/c/src/exports";

/// The exports of every module that has functions, and their `mod.rs`.
///
/// # Errors
///
/// When an item has no C form.
pub fn exports(api: &Api) -> Result<Vec<Output>, String> {
    let model = Model::new(api);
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
    let model = Model::new(api);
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

/// The model, with its items by id.
pub(crate) struct Model<'a> {
    pub(crate) api: &'a Api,
    types: BTreeMap<&'a str, &'a TypeDef>,
    functions: BTreeMap<&'a str, &'a Function>,
}

impl<'a> Model<'a> {
    pub(crate) fn new(api: &'a Api) -> Self {
        Self {
            api,
            types: api.types.iter().map(|def| (def.id.as_str(), def)).collect(),
            functions: api.functions.iter().map(|function| (function.id.as_str(), function)).collect(),
        }
    }

    /// The type `id`.
    pub(crate) fn ty(&self, id: &str) -> Result<&'a TypeDef, String> {
        self.types.get(id).copied().ok_or_else(|| format!("`{id}` isn't a type of the model"))
    }

    /// The C name that the intra-doc link `id` stands for: a function's
    /// with `()`, a type's, a constant's, or a field's as `type.field`.
    pub(crate) fn link(&self, id: &str) -> String {
        if let Some(function) = self.functions.get(id) {
            return format!("{}()", names::function(function));
        }
        if let Some(def) = self.types.get(id) {
            return match &def.kind {
                TypeKind::Flags { of, .. } => names::flags_type(of),
                _ => names::type_name(id),
            };
        }
        let Some((owner, member)) = id.rsplit_once('.') else { return id.to_owned() };
        match self.types.get(owner).map(|def| &def.kind) {
            Some(TypeKind::Enum { .. }) => names::constant(owner, member),
            Some(TypeKind::Flags { of, .. }) => names::flag_constant(of, member),
            Some(TypeKind::Union { .. }) => names::constant(&names::union_kind(owner), member),
            _ => format!("{}.{member}", names::type_name(owner)),
        }
    }

    /// `text` with each intra-doc link as the C name it stands for, or as
    /// its own text when it has some.
    pub(crate) fn text(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("[[") {
            let Some(end) = rest[start..].find("]]").map(|end| start + end) else { break };
            out.push_str(&rest[..start]);
            let link = &rest[start + 2..end];
            match link.split_once('|') {
                Some((_, label)) => out.push_str(label),
                None => out.push_str(&self.link(link)),
            }
            rest = &rest[end + 2..];
        }
        out.push_str(rest);
        out
    }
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

/// Splits `text` into paragraphs, and reflows each to lines of at most
/// `width` characters. A list item (`- `) starts a line, and continues
/// under its text; a fenced code block keeps its lines, and a code span
/// stays on one line.
pub(crate) fn reflow(text: &str, width: usize) -> Vec<Vec<String>> {
    let mut paragraphs = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut item = false;
    let mut fence = false;
    let flush = |current: &mut Vec<String>, words: &mut Vec<String>, item: bool| {
        if words.is_empty() {
            return;
        }
        let (first, rest) = if item { ("- ", "  ") } else { ("", "") };
        let mut line = first.to_owned();
        let mut empty = true;
        for word in words.drain(..) {
            if !empty && line.len() + 1 + word.len() > width {
                current.push(line);
                line = rest.to_owned();
                empty = true;
            }
            if !empty {
                line.push(' ');
            }
            line.push_str(&word);
            empty = false;
        }
        current.push(line);
    };
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            flush(&mut current, &mut words, item);
            fence = !fence;
            current.push(line.to_owned());
            continue;
        }
        if fence {
            current.push(line.to_owned());
            continue;
        }
        if line.trim().is_empty() {
            flush(&mut current, &mut words, item);
            if !current.is_empty() {
                paragraphs.push(core::mem::take(&mut current));
            }
            item = false;
            continue;
        }
        let rest = if let Some(rest) = line.trim_start().strip_prefix("- ") {
            flush(&mut current, &mut words, item);
            item = true;
            rest
        } else {
            line
        };
        for word in rest.split_whitespace() {
            // A word inside a code span joins the span's first word.
            match words.last_mut() {
                Some(last) if last.matches('`').count() % 2 == 1 => {
                    last.push(' ');
                    last.push_str(word);
                }
                _ => words.push(word.to_owned()),
            }
        }
    }
    flush(&mut current, &mut words, item);
    if !current.is_empty() {
        paragraphs.push(current);
    }
    paragraphs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_reflows_into_paragraphs_lists_and_code() {
        let text = "One two three four five six.\nSeven eight.\n\n- An item that wraps here\n- Another\n\n```c\nint  x;\n```\n\nA `code span` in `one\npiece`.";
        assert_eq!(
            reflow(text, 16),
            [
                vec!["One two three", "four five six.", "Seven eight."],
                vec!["- An item that", "  wraps here", "- Another"],
                vec!["```c", "int  x;", "```"],
                vec!["A `code span` in", "`one piece`."],
            ]
        );
    }
}
