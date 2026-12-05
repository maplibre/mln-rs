//! Doc comments: the model's docs as Dart's `///` Markdown, with each
//! intra-doc link as a reference to the Dart name it stands for, the
//! errors, the platforms and further notes. `# Threads` and `# Web` aren't
//! rendered: Dart never runs on the library's threads, and the binding
//! links the native library.

use mln_ffi_model::index::{Index as Model, Segment, Target};
use mln_ffi_model::schema::{Doc, ErrorDoc, Platform};

use super::status;
use crate::emit::text::{platform_list, reflow};

/// The longest line of a doc comment, with its indent and `/// `.
const WIDTH: usize = 80;

/// The Dart name that a link stands for, or none when the binding has no
/// such item, whose link becomes a code span of its text.
pub(crate) type Links<'l> = dyn Fn(&Target<'_>) -> Option<String> + 'l;

/// What a doc comment says besides its item's doc.
#[derive(Default)]
pub(crate) struct Extra<'a> {
    pub(crate) errors: Vec<ErrorDoc>,
    pub(crate) completion_errors: &'a [ErrorDoc],
    /// Paragraphs after the doc, such as what the result is.
    pub(crate) notes: Vec<String>,
    pub(crate) platforms: Option<&'a [Platform]>,
}

/// `text` with each intra-doc link as a reference to its Dart name, or a
/// code span of its label or id where the binding has no such item.
pub(crate) fn text(model: &Model<'_>, links: &Links<'_>, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for segment in model.segments(text) {
        match segment {
            Segment::Text(text) => out.push_str(&dart_spans(text)),
            Segment::Link { label: Some(text), .. } => out.push_str(text),
            Segment::Link { target: Some(target), label: None, id } => {
                if let Some(name) = links(&target) {
                    out.push('[');
                    out.push_str(&name);
                    out.push(']');
                } else {
                    out.push('`');
                    out.push_str(id);
                    out.push('`');
                }
            }
            Segment::Link { id, target: None, label: None } => {
                out.push('`');
                out.push_str(id);
                out.push('`');
            }
        }
    }
    out
}

/// `text` with each code span of a `snake_case` name, which names a
/// parameter or field, as its Dart name.
fn dart_spans(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut parts = text.split('`');
    out.push_str(parts.next().unwrap_or_default());
    for (index, part) in parts.enumerate() {
        out.push('`');
        let snake = part.contains('_')
            && part.starts_with(|c: char| c.is_ascii_lowercase())
            && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        // Even parts are the spans' insides.
        if index % 2 == 0 && snake {
            out.push_str(&super::names::member(part));
        } else {
            out.push_str(part);
        }
    }
    out
}

/// The lines of the doc comment of `doc` and `extra`, at `indent` spaces,
/// each with its `///`. An empty doc with nothing extra has none.
pub(crate) fn comment(model: &Model<'_>, links: &Links<'_>, doc: &Doc, extra: &Extra<'_>, indent: usize) -> String {
    let width = WIDTH - indent - 4;
    let mut paragraphs: Vec<Vec<String>> = Vec::new();
    for part in [&doc.summary, &doc.body] {
        paragraphs.extend(reflow(&text(model, links, part), width));
    }
    for note in &extra.notes {
        paragraphs.extend(reflow(note, width));
    }
    if let Some(platforms) = extra.platforms {
        paragraphs.extend(reflow(
            &format!(
                "Only on {}: elsewhere it fails with [{}].",
                platform_list(platforms),
                status::exception(mln_ffi_model::c::Status::Error(mln_ffi_model::schema::ErrorKind::Unsupported))
            ),
            width,
        ));
    }
    let bullets = |title: &str, errors: &[ErrorDoc], paragraphs: &mut Vec<Vec<String>>| {
        if errors.is_empty() {
            return;
        }
        paragraphs.push(vec![title.to_owned()]);
        let items: Vec<String> = errors
            .iter()
            .map(|error| {
                let name = status::exception(mln_ffi_model::c::Status::Error(error.kind));
                format!("- [{name}] {}", text(model, links, &error.doc))
            })
            .collect();
        paragraphs.extend(reflow(&items.join("\n"), width));
    };
    bullets("Throws:", &extra.errors, &mut paragraphs);
    bullets("The future fails with:", extra.completion_errors, &mut paragraphs);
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

#[cfg(test)]
mod tests {
    use super::dart_spans;

    #[test]
    fn a_code_span_of_a_snake_case_name_takes_its_dart_name() {
        let cases = [
            ("no `source_id` here", "no `sourceId` here"),
            ("`MLN_STATUS_OK` and `null`", "`MLN_STATUS_OK` and `null`"),
            ("a_b outside `x`", "a_b outside `x`"),
            ("`default_value` then `class_`", "`defaultValue` then `class_`"),
        ];
        for (text, expected) in cases {
            assert_eq!(dart_spans(text), expected, "{text}");
        }
    }
}
