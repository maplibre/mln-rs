//! Doc comments: the model's docs as Swift's Markdown, with each intra-doc
//! link as a `DocC` link to the Swift symbol that it stands for, the errors
//! as a `Throws:` callout, and the platforms. `# Threads` isn't rendered,
//! as the binding hides the library's threads, nor `# Web`: the binding
//! links the native library.

use mln_ffi_model::c::Status;
use mln_ffi_model::index::{Segment, Target};
use mln_ffi_model::schema::{Doc, ErrorDoc, ErrorKind, Platform};

use super::{Symbols, names};
use crate::emit::text::{platform_list, reflow};

/// The longest line of a doc comment, with its indent and `/// `.
const WIDTH: usize = 100;

/// What a doc comment says besides its item's doc.
#[derive(Default)]
pub(crate) struct Extra<'a> {
    /// The errors that the call throws.
    pub(crate) errors: Vec<ErrorDoc>,
    /// The errors of the work that the call starts, which its result's
    /// `value` throws, or with `merged`, the call itself.
    pub(crate) completion_errors: &'a [ErrorDoc],
    /// Whether the call awaits its work, so that its errors are the
    /// call's.
    pub(crate) merged: bool,
    /// Paragraphs after the doc, such as what a call consumes.
    pub(crate) notes: Vec<String>,
    pub(crate) platforms: Option<&'a [Platform]>,
    /// The parameters' docs, by their Swift names.
    pub(crate) params: Vec<(String, String)>,
    /// The parameters' names, by their model's names, which code spans of
    /// the doc name.
    pub(crate) renames: Vec<(String, String)>,
}

/// The `DocC` link of an error kind.
pub(crate) fn kind_link(kind: &str) -> String {
    format!("``MapLibreError/Kind/{kind}``")
}

/// The Swift case of the error of `kind`, as `MapLibreError.Kind` names it.
pub(crate) fn kind_case(kind: ErrorKind) -> String {
    names::plain(&mln_ffi_model::naming::snake(Status::Error(kind).name()))
}

/// `text` with each intra-doc link as the Swift symbol that it stands for,
/// and each code span that names a parameter by its model's name in the
/// parameter's Swift name.
pub(crate) fn text(symbols: &Symbols<'_, '_>, text: &str, renames: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    for segment in symbols.model.segments(text) {
        match segment {
            Segment::Text(text) => {
                let mut text = text.to_owned();
                for (from, to) in renames {
                    text = text.replace(&format!("`{from}`"), &format!("`{to}`"));
                }
                out.push_str(&text);
            }
            Segment::Link { label: Some(label), .. } => out.push_str(label),
            Segment::Link { target: Some(target), label: None, .. } => out.push_str(&link(symbols, target)),
            Segment::Link { id, target: None, label: None } => out.push_str(id),
        }
    }
    out
}

/// The `DocC` link to `target`, or its name as code where the binding has no
/// symbol of its own for it.
fn link(symbols: &Symbols<'_, '_>, target: Target<'_>) -> String {
    let path = match target {
        Target::Type(def) => symbols.type_path(&def.id),
        Target::Function(function) => symbols.functions.get(&function.id).cloned(),
        Target::Constant(constant) => Some(names::plain(&constant.id)),
        Target::Field { owner, field } => symbols.member_path(&owner.id, &field.name),
        Target::EnumValue { owner, value } => symbols.member_path(&owner.id, &value.name),
        Target::FlagConstant { owner, constant } => symbols.member_path(&owner.id, &constant.name),
        Target::FlagBit { owner, bit } => symbols.member_path(&owner.id, &bit.name),
        Target::Variant { owner, variant } => symbols.member_path(&owner.id, &variant.name),
    };
    if let Some(path) = path {
        format!("``{path}``")
    } else {
        let name = match target {
            Target::Type(def) => names::upper_camel(&def.id),
            Target::Function(function) => names::plain(&function.name),
            Target::Constant(constant) => names::plain(&constant.id),
            Target::Field { field, .. } => names::plain(&field.name),
            Target::EnumValue { value, .. } => names::plain(&value.name),
            Target::FlagConstant { constant, .. } => names::plain(&constant.name),
            Target::FlagBit { bit, .. } => names::plain(&bit.name),
            Target::Variant { variant, .. } => names::plain(&variant.name),
        };
        format!("`{name}`")
    }
}

/// The lines of the doc comment of `doc` and `extra`, at `indent` spaces,
/// each with its `///`. An empty doc with nothing extra has none.
pub(crate) fn comment(symbols: &Symbols<'_, '_>, doc: &Doc, extra: &Extra<'_>, indent: usize) -> String {
    let width = WIDTH - indent - 4;
    let renames = &extra.renames;
    let mut paragraphs: Vec<Vec<String>> = Vec::new();
    for part in [&doc.summary, &doc.body] {
        paragraphs.extend(reflow(&text(symbols, part, renames), width));
    }
    if let Some(platforms) = extra.platforms {
        paragraphs.extend(reflow(
            &format!(
                "Only on {}: elsewhere the library fails with {}.",
                platform_list(platforms),
                kind_link("unsupported")
            ),
            width,
        ));
    }
    for note in &extra.notes {
        paragraphs.extend(reflow(&text(symbols, note, renames), width));
    }
    let bullets = |errors: &[ErrorDoc]| -> Vec<String> {
        errors
            .iter()
            .map(|error| format!("{} {}", kind_link(&kind_case(error.kind)), text(symbols, &error.doc, renames)))
            .collect()
    };
    let mut callouts: Vec<String> = Vec::new();
    for (name, doc) in &extra.params {
        callouts.push(format!("- Parameter {name}: {}", text(symbols, doc, renames)));
    }
    let mut thrown = bullets(&extra.errors);
    if extra.merged {
        thrown.extend(bullets(extra.completion_errors));
    }
    if !thrown.is_empty() {
        let mut callout = String::from("- Throws: ``MapLibreError`` of kind:");
        for bullet in thrown {
            callout.push_str("\n  - ");
            callout.push_str(&bullet);
        }
        callouts.push(callout);
    }
    if !extra.merged && !extra.completion_errors.is_empty() {
        let mut paragraph = String::from("The work fails with ``MapLibreError`` of kind:");
        for bullet in bullets(extra.completion_errors) {
            paragraph.push_str("\n- ");
            paragraph.push_str(&bullet);
        }
        paragraphs.extend(reflow(&paragraph, width));
    }
    for callout in callouts {
        paragraphs.push(callout_lines(&callout, width));
    }
    let pad = " ".repeat(indent);
    let mut out = String::new();
    for (index, paragraph) in paragraphs.iter().enumerate() {
        if index > 0 {
            out.push_str(&pad);
            out.push_str("///\n");
        }
        for line in paragraph {
            out.push_str(&pad);
            if line.is_empty() {
                out.push_str("///\n");
            } else {
                out.push_str("/// ");
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// A callout, `- Name: text` and its nested bullets, reflowed so that each
/// bullet's lines continue under its text.
fn callout_lines(callout: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for (index, item) in callout.split("\n  - ").enumerate() {
        let (first, rest) = if index == 0 { ("", "  ") } else { ("  - ", "    ") };
        let item = if index == 0 { item.strip_prefix("- ").unwrap_or(item) } else { item };
        let prefix = if index == 0 { "- " } else { first };
        let mut line = prefix.to_owned();
        let mut empty = true;
        for word in words(item) {
            if !empty && line.len() + 1 + word.len() > width {
                lines.push(line);
                line = rest.to_owned();
                empty = true;
            }
            if !empty {
                line.push(' ');
            }
            line.push_str(&word);
            empty = false;
        }
        lines.push(line);
    }
    lines
}

/// The words of `text`, with a code span's words joined into one.
fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match words.last_mut() {
            Some(last) if last.matches('`').count() % 2 == 1 => {
                last.push(' ');
                last.push_str(word);
            }
            _ => words.push(word.to_owned()),
        }
    }
    words
}
