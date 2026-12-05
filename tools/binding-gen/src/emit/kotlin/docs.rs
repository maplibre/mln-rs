//! `KDoc`: the model's docs in Kotlin's terms, with each intra-doc link as a
//! `KDoc` link (`[LatLng]`) of the Kotlin name it stands for, each code span
//! that names a parameter in the parameter's Kotlin name, the errors as
//! `@throws` of their exceptions and the platforms. `# Threads` and `# Web`
//! aren't rendered: the binding delivers on threads of its own, and the web
//! is another package's.

use std::fmt::Write as _;

use mln_ffi_model::index::{Index as Model, Segment, Target};
use mln_ffi_model::schema::{Doc, ErrorDoc, ErrorKind, Platform};

use super::names;
use crate::emit::text::{platform_list, reflow};

/// The longest line of a doc comment, with its indent and ` * `.
const WIDTH: usize = 100;

/// The Kotlin names of what links name.
pub(crate) trait Links {
    /// The `KDoc` link target of what `target` names, such as
    /// `Runtime.getInfo`, or `None` when the binding has no declaration of
    /// it to link to.
    fn link(&self, target: Target<'_>) -> Option<String>;
}

/// What a doc comment says besides its item's doc.
#[derive(Default)]
pub(crate) struct Extra<'a> {
    pub(crate) errors: &'a [ErrorDoc],
    pub(crate) completion_errors: &'a [ErrorDoc],
    /// Paragraphs after the doc's own, in Markdown, such as what a call
    /// takes from its caller.
    pub(crate) notes: Vec<String>,
    pub(crate) platforms: Option<&'a [Platform]>,
    /// The item's parameters by their model names, which a code span names
    /// in their Kotlin names.
    pub(crate) params: Vec<&'a str>,
    /// `@param` docs, by the parameter's model name.
    pub(crate) param_docs: Vec<(String, &'a Doc)>,
    /// `@property` docs of a class's constructor properties, by the
    /// property's model name.
    pub(crate) property_docs: Vec<(String, &'a Doc)>,
}

/// The exception class of an error kind, as `Errors.kt` declares it.
pub(crate) fn exception(kind: ErrorKind) -> String {
    let name = ErrorKind::ALL.iter().find(|(_, of)| *of == kind).map_or("Failed", |(name, _)| name);
    format!("{name}Exception")
}

/// Markdown `text` with its links as `KDoc` links, and its code spans that
/// name `params` in their Kotlin names.
pub(crate) fn inline(model: &Model<'_>, links: &dyn Links, params: &[&str], text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for segment in model.segments(text) {
        match segment {
            Segment::Text(text) => out.push_str(&spans(text, params)),
            Segment::Link { id, target, label } => match (target.and_then(|target| links.link(target)), label) {
                (Some(link), None) => {
                    let _ = write!(out, "[{link}]");
                }
                (Some(link), Some(label)) => {
                    let _ = write!(out, "[{}][{link}]", escape(label));
                }
                (None, Some(label)) => out.push_str(&escape(label)),
                (None, None) => {
                    let _ = write!(out, "`{id}`");
                }
            },
        }
    }
    out
}

/// `text` with each code span that names a parameter of `params` in the
/// parameter's Kotlin name.
fn spans(text: &str, params: &[&str]) -> String {
    let parts: Vec<&str> = text.split('`').collect();
    let mut out = String::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push('`');
        }
        let span = index % 2 == 1 && index + 1 < parts.len();
        if span && params.contains(part) {
            out.push_str(names::camel(part).trim_matches('`'));
        } else if span {
            out.push_str(part);
        } else {
            out.push_str(&escape(part));
        }
    }
    out
}

/// `text` without what `KDoc` would read as markup: brackets, which link.
fn escape(text: &str) -> String {
    text.replace('[', "\\[").replace(']', "\\]")
}

/// `text` with its first letter upper case, as a sentence starts.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// The doc comment of `doc` and `extra`, at `indent` spaces, as `/** .. */`
/// lines. An empty doc with nothing extra has none.
pub(crate) fn comment(model: &Model<'_>, links: &dyn Links, doc: &Doc, extra: &Extra<'_>, indent: usize) -> String {
    let width = WIDTH - indent - 3;
    let params = extra.params.as_slice();
    let render = |text: &str| inline(model, links, params, text);
    // Each paragraph's lines, which a blank line separates.
    let mut paragraphs: Vec<Vec<String>> = Vec::new();
    let mut markdown = |text: &str| {
        for paragraph in reflow(&capitalized(&render(text)), width) {
            paragraphs.push(paragraph);
        }
    };
    markdown(&doc.summary);
    markdown(&doc.body);
    if let Some(release) = &doc.sections.release {
        markdown(release);
    }
    if let Some(platforms) = extra.platforms {
        markdown(&format!(
            "Only on {}: elsewhere it throws [{}].",
            platform_list(platforms),
            exception(ErrorKind::Unsupported)
        ));
    }
    for note in &extra.notes {
        markdown(note);
    }
    // The block tags, each a paragraph of its own whose lines continue
    // under its text.
    let mut tags: Vec<String> = Vec::new();
    let mut tag = |head: String, text: &str| {
        let text = capitalized(&render(text));
        let mut lines = reflow(&format!("{head} {text}"), width).into_iter().flatten();
        if let Some(first) = lines.next() {
            tags.push(first);
        }
        tags.extend(lines.map(|line| format!("  {line}")));
    };
    for (name, doc) in &extra.property_docs {
        let text = [doc.summary.as_str(), doc.body.as_str()].join(" ");
        if !text.trim().is_empty() {
            tag(format!("@property {}", names::camel(name).trim_matches('`')), text.trim());
        }
    }
    for (name, doc) in &extra.param_docs {
        let text = [doc.summary.as_str(), doc.body.as_str()].join(" ");
        if !text.trim().is_empty() {
            tag(format!("@param {}", names::camel(name).trim_matches('`')), text.trim());
        }
    }
    for error in extra.errors.iter().chain(extra.completion_errors) {
        tag(format!("@throws {}", exception(error.kind)), &error.doc);
    }
    if !tags.is_empty() {
        paragraphs.push(tags);
    }
    if paragraphs.is_empty() {
        return String::new();
    }
    let pad = " ".repeat(indent);
    let mut out = format!("{pad}/**\n");
    for (index, paragraph) in paragraphs.iter().enumerate() {
        if index > 0 {
            let _ = writeln!(out, "{pad} *");
        }
        for line in paragraph {
            // Kotlin nests block comments, so a `/*` in the text would open one.
            let line = line.replace("/*", "/\u{200B}*").replace("*/", "*\u{200B}/");
            let _ = writeln!(out, "{pad} * {line}");
        }
    }
    let _ = writeln!(out, "{pad} */");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_spans_name_parameters_in_their_kotlin_names() {
        let cases = [
            ("when `source_id` is empty", "when `sourceId` is empty"),
            ("a `null` and `a b`", "a `null` and `a b`"),
            ("an [array] of `open", "an \\[array\\] of `open"),
        ];
        for (text, expected) in cases {
            assert_eq!(spans(text, &["source_id"]), expected, "{text}");
        }
    }
}
