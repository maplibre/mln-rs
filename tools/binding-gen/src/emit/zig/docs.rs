//! Doc comments: the model's docs in Zig's terms, with each intra-doc link
//! as the Zig name it stands for, the `# Threads` section, the errors, the
//! platforms and the C symbol.

use mln_ffi_model::index::{Index as Model, Segment, Target};
use mln_ffi_model::schema::{Doc, ErrorDoc, ErrorKind, Platform};

use super::names;
use crate::emit::c::reflow;

/// The longest line of a doc comment, with its indent and `/// `.
const WIDTH: usize = 80;

/// What a doc comment says besides its item's doc.
#[derive(Default)]
pub(crate) struct Extra<'a> {
    pub(crate) errors: &'a [ErrorDoc],
    pub(crate) completion_errors: &'a [ErrorDoc],
    /// Paragraphs after the sections, such as how long a callback's
    /// parameters live.
    pub(crate) notes: Vec<String>,
    pub(crate) platforms: Option<&'a [Platform]>,
    /// The C declaration that the item wraps.
    pub(crate) c: Option<&'a str>,
}

/// The Zig name that a link to `target` stands for: a type's, a function's
/// with `()`, a constant's, or a member's as `Type.member`.
fn link(target: Target<'_>) -> String {
    match target {
        Target::Type(def) => names::ty(&def.id),
        Target::Function(function) => {
            let scope = function.owner.as_deref().map_or_else(|| function.module.clone(), names::ty);
            format!("{scope}.{}()", names::function(&function.name))
        }
        Target::Constant(constant) => names::ident(&constant.id),
        Target::Field { owner, field } => format!("{}.{}", names::ty(&owner.id), names::ident(&field.name)),
        Target::EnumValue { owner, value } => format!("{}.{}", names::ty(&owner.id), names::ident(&value.name)),
        Target::FlagConstant { owner, constant } => {
            format!("{}.{}", names::ty(&owner.id), names::ident(&constant.name))
        }
        Target::Variant { owner, variant } => format!("{}.{}", names::ty(&owner.id), names::ident(&variant.name)),
    }
}

/// `text` with each intra-doc link as the Zig name it stands for, in a code
/// span, or as its own text when it has some.
pub(crate) fn text(model: &Model<'_>, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for segment in model.segments(text) {
        match segment {
            Segment::Text(text) | Segment::Link { label: Some(text), .. } => out.push_str(text),
            Segment::Link { target: Some(target), label: None, .. } => {
                out.push('`');
                out.push_str(&link(target));
                out.push('`');
            }
            Segment::Link { id, target: None, label: None } => out.push_str(id),
        }
    }
    out
}

/// The Zig error of an error kind, by the kind's Rust name.
pub(crate) fn error_name(kind: ErrorKind) -> &'static str {
    ErrorKind::ALL.iter().find(|(_, known)| *known == kind).map_or("Failed", |(name, _)| name)
}

fn platform_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Android => "Android",
        Platform::Freebsd => "FreeBSD",
        Platform::Ios => "iOS",
        Platform::Linux => "Linux",
        Platform::Macos => "macOS",
        Platform::Ohos => "OpenHarmony",
        Platform::Tvos => "tvOS",
        Platform::Visionos => "visionOS",
        Platform::Web => "the web",
        Platform::Windows => "Windows",
    }
}

/// `platforms` as prose: `iOS, macOS and tvOS`.
fn platform_list(platforms: &[Platform]) -> String {
    let names: Vec<&str> = platforms.iter().map(|platform| platform_name(*platform)).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// The lines of the doc comment of `doc` and `extra`, at `indent` spaces,
/// each with its `///`. An empty doc with nothing extra has none.
pub(crate) fn comment(model: &Model<'_>, doc: &Doc, extra: &Extra<'_>, indent: usize) -> String {
    let width = WIDTH - indent - 4;
    let mut paragraphs: Vec<Vec<String>> = Vec::new();
    for part in [&doc.summary, &doc.body] {
        paragraphs.extend(reflow(&text(model, part), width));
    }
    let mut section = |title: &str, content: &str| {
        let mut lines = vec![format!("{title}:")];
        for (index, paragraph) in reflow(content, width).into_iter().enumerate() {
            if index > 0 {
                lines.push(String::new());
            }
            lines.extend(paragraph);
        }
        paragraphs.push(lines);
    };
    if let Some(threads) = &doc.sections.threads {
        section("Threads", &text(model, threads));
    }
    let bullets = |errors: &[ErrorDoc]| {
        let lines: Vec<String> = errors
            .iter()
            .map(|error| format!("- `error.{}` {}", error_name(error.kind), text(model, &error.doc)))
            .collect();
        lines.join("\n")
    };
    if !extra.errors.is_empty() {
        section("Errors", &bullets(extra.errors));
    }
    if !extra.completion_errors.is_empty() {
        section("Completion errors", &bullets(extra.completion_errors));
    }
    if let Some(platforms) = extra.platforms {
        paragraphs.extend(reflow(
            &format!("Only on {}: elsewhere the library fails with `error.Unsupported`.", platform_list(platforms)),
            width,
        ));
    }
    for note in &extra.notes {
        paragraphs.extend(reflow(note, width));
    }
    if let Some(c) = extra.c {
        paragraphs.push(vec![format!("C: `{c}`")]);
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
