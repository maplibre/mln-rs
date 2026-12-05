//! Doc comments: the model's docs as Go doc comments, which start with the
//! name of what they document, link each intra-doc link as the Go name it
//! stands for, `[Name]` or `[Type.Method]`, and list the errors. `# Threads`
//! and `# Web` aren't rendered: the binding's own notes say what a Go
//! caller needs, and it links the native library.

use std::collections::BTreeMap;

use mln_ffi_model::c::Status;
use mln_ffi_model::index::{Index as Model, Segment, Target};
use mln_ffi_model::schema::{Doc, ErrorDoc, ErrorKind, Platform};

use super::names;
use crate::emit::text::{platform_list, reflow};

/// The longest line of a doc comment, with its indent and `// `.
const WIDTH: usize = 80;

/// The Go names that links stand for, by the model's ids.
#[derive(Default)]
pub(crate) struct Links {
    /// Each function's: `Func`, or `Type.Method`.
    pub(crate) functions: BTreeMap<String, String>,
    /// Each union variant's type, by `union.variant`.
    pub(crate) variants: BTreeMap<String, String>,
    /// The function that returns each stream callback's stream, which has
    /// no Go type of its own, by the callback's id.
    pub(crate) streams: BTreeMap<String, String>,
}

/// What a doc comment says besides its item's doc.
#[derive(Default)]
pub(crate) struct Extra<'a> {
    pub(crate) errors: &'a [ErrorDoc],
    pub(crate) completion_errors: &'a [ErrorDoc],
    /// Paragraphs after the sections, such as how long a result lives.
    pub(crate) notes: Vec<String>,
    pub(crate) platforms: Option<&'a [Platform]>,
    /// The function's parameters, by the model's name and the Go name that a
    /// code span of the model's name becomes.
    pub(crate) params: Vec<(String, String)>,
    /// Whether the item is a function, whose summary that starts with a
    /// verb in the third person reads as the function's: "Resize resizes".
    pub(crate) function: bool,
}

/// The Go name of a failure of `kind`, as `errors_gen.go` declares it.
pub(crate) fn error_name(kind: ErrorKind) -> String {
    format!("Err{}", Status::Error(kind).name())
}

/// The Go name that a link to `target` stands for.
fn link(links: &Links, target: Target<'_>) -> String {
    match target {
        Target::Type(def) => links.streams.get(&def.id).cloned().unwrap_or_else(|| names::pascal(&def.id)),
        Target::Function(function) => {
            links.functions.get(&function.id).cloned().unwrap_or_else(|| names::pascal(&function.name))
        }
        Target::Constant(constant) => names::pascal(&constant.id),
        Target::Field { owner, field } => format!("{}.{}", names::pascal(&owner.id), names::pascal(&field.name)),
        Target::EnumValue { owner, value } => format!("{}{}", names::pascal(&owner.id), names::pascal(&value.name)),
        Target::FlagConstant { owner, constant } => {
            format!("{}{}", names::pascal(&owner.id), names::pascal(&constant.name))
        }
        Target::FlagBit { owner, bit } => format!("{}{}", names::pascal(&owner.id), names::pascal(&bit.name)),
        Target::Variant { owner, variant } => links
            .variants
            .get(&format!("{}.{}", owner.id, variant.name))
            .cloned()
            .unwrap_or_else(|| names::pascal(&owner.id)),
    }
}

/// `text` with each intra-doc link as the Go doc link of the name that it
/// stands for, or as its own text when it has some.
pub(crate) fn text(model: &Model<'_>, links: &Links, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for segment in model.segments(text) {
        match segment {
            Segment::Text(text) | Segment::Link { label: Some(text), .. } => out.push_str(text),
            Segment::Link { target: Some(target), label: None, .. } => {
                out.push('[');
                out.push_str(&link(links, target));
                out.push(']');
            }
            Segment::Link { id, target: None, label: None } => out.push_str(id),
        }
    }
    out
}

/// The words after which the first word of a summary of a type, field or
/// value is a verb: "Grows with each change", not "Headers to add".
const OBJECTS: &[&str] = &[
    "a",
    "all",
    "an",
    "any",
    "as",
    "continually",
    "each",
    "every",
    "how",
    "its",
    "no",
    "one",
    "some",
    "that",
    "the",
    "their",
    "these",
    "this",
    "what",
    "whether",
    "which",
    "with",
];

/// `summary` as the first sentence of the doc comment of `name`: "Name
/// reads ..." for a verb, "Name is a ..." for an article, and the summary
/// as it is otherwise. Only a function's summary reads as a verb whatever
/// follows it.
fn lead(name: &str, summary: &str, function: bool) -> String {
    let mut words = summary.splitn(2, ' ');
    let first = words.next().unwrap_or_default();
    let rest = words.next().unwrap_or_default();
    let lower = |word: &str| {
        let mut chars = word.chars();
        let mut out: String = chars.next().map(|c| c.to_ascii_lowercase()).into_iter().collect();
        out.push_str(chars.as_str());
        out
    };
    if summary.is_empty() {
        return String::new();
    }
    if matches!(first, "A" | "An" | "The") {
        return format!("{name} is {} {rest}", lower(first));
    }
    let word = first.trim_end_matches(['.', ',', ':', ';']);
    let verb = word.len() > 2
        && word.ends_with('s')
        && !word.ends_with("ss")
        && word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && word.chars().skip(1).all(|c| c.is_ascii_lowercase())
        && (function || rest.is_empty() || rest.split(' ').next().is_some_and(|next| OBJECTS.contains(&next)));
    if verb { format!("{name} {} {rest}", lower(first)).trim_end().to_owned() } else { summary.to_owned() }
}

/// The lines of the doc comment of `doc` and `extra`, for the item named
/// `name` when its summary may start with it, at `indent` tabs, each with
/// its `//`. An empty doc with nothing extra has none.
pub(crate) fn comment(
    model: &Model<'_>,
    links: &Links,
    name: Option<&str>,
    doc: &Doc,
    extra: &Extra<'_>,
    indent: usize,
) -> String {
    let width = WIDTH - indent * 4 - 3;
    let mut paragraphs: Vec<Vec<String>> = Vec::new();
    let mut definitions: Vec<String> = Vec::new();
    let mut prose = |raw: &str| prose(&text(model, links, raw), &extra.params, &mut definitions);
    let summary = prose(&doc.summary);
    let summary = match name {
        Some(name) => lead(name, &summary, extra.function),
        None => summary,
    };
    for part in [&summary, &prose(&doc.body)] {
        paragraphs.extend(reflow(part, width).into_iter().map(listed));
    }
    let mut bullets = |title: &str, errors: &[ErrorDoc], paragraphs: &mut Vec<Vec<String>>| {
        if errors.is_empty() {
            return;
        }
        let items: Vec<String> =
            errors.iter().map(|error| format!("- [{}] {}", error_name(error.kind), prose(&error.doc))).collect();
        let mut lines = vec![format!("{title}:")];
        for paragraph in reflow(&items.join("\n"), width - 2) {
            lines.extend(listed(paragraph));
        }
        paragraphs.push(lines);
    };
    bullets("Errors", extra.errors, &mut paragraphs);
    bullets("Errors of the work that it starts", extra.completion_errors, &mut paragraphs);
    if let Some(platforms) = extra.platforms {
        paragraphs.extend(reflow(
            &format!("Only on {}: elsewhere it fails with [ErrUnsupported].", platform_list(platforms)),
            width,
        ));
    }
    for note in &extra.notes {
        paragraphs.extend(reflow(note, width).into_iter().map(listed));
    }
    if !definitions.is_empty() {
        paragraphs.push(definitions);
    }
    let pad = "\t".repeat(indent);
    let mut out = String::new();
    for (index, paragraph) in paragraphs.iter().enumerate() {
        if index > 0 {
            out.push_str(&pad);
            out.push_str("//\n");
        }
        for line in paragraph {
            out.push_str(&pad);
            if line.is_empty() {
                out.push_str("//\n");
            } else {
                out.push_str("// ");
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// `text` as Go's doc comments write it: a code span of a parameter's name
/// is the parameter's Go name, and a Markdown link `[label](url)` is the doc
/// link `[label]`, whose definition, `[label]: url`, joins `definitions`.
fn prose(text: &str, params: &[(String, String)], definitions: &mut Vec<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(['`', '[']) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        if let Some(span) = rest.strip_prefix('`')
            && let Some(end) = span.find('`')
            && let Some((_, go)) = params.iter().find(|(name, _)| *name == span[..end])
        {
            out.push_str(go);
            rest = &span[end + 1..];
            continue;
        }
        if let Some(label) = rest.strip_prefix('[')
            && let Some(close) = label.find(']')
            && let Some(target) = label[close + 1..].strip_prefix('(')
            && let Some(end) = target.find(')')
            && !target[..end].contains(char::is_whitespace)
        {
            let (label, url) = (&label[..close], &target[..end]);
            out.push('[');
            out.push_str(label);
            out.push(']');
            let definition = format!("[{label}]: {url}");
            if !definitions.contains(&definition) {
                definitions.push(definition);
            }
            rest = &target[end + 1..];
            continue;
        }
        out.push_str(&rest[..1]);
        rest = &rest[1..];
    }
    out.push_str(rest);
    out
}

/// A paragraph's lines as gofmt writes a list's: `  - item`, continued at
/// four spaces, and a code fence's lines indented as a code block.
fn listed(paragraph: Vec<String>) -> Vec<String> {
    let mut fence = false;
    paragraph
        .into_iter()
        .filter_map(|line| {
            if line.trim_start().starts_with("```") {
                fence = !fence;
                return None;
            }
            Some(if fence {
                format!("\t{line}")
            } else if let Some(item) = line.strip_prefix("- ") {
                format!("  - {item}")
            } else if line.starts_with("  ") {
                format!("    {}", line.trim_start())
            } else {
                line
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_starts_with_its_items_name() {
        let cases = [
            ("Map", "A map that draws.", false, "Map is a map that draws."),
            ("Resize", "Resizes the map.", true, "Resize resizes the map."),
            ("Wrap", "Wraps your device.", true, "Wrap wraps your device."),
            ("Process", "Process a thing.", true, "Process a thing."),
            ("Options", "How a camera change animates.", false, "How a camera change animates."),
            ("Pass", "Passes.", false, "Pass passes."),
            ("Rule", "Headers to add.", false, "Headers to add."),
            ("Generation", "Grows with each change.", false, "Generation grows with each change."),
        ];
        for (name, summary, function, expected) in cases {
            assert_eq!(lead(name, summary, function), expected);
        }
    }

    #[test]
    fn parameters_take_their_go_names_and_links_their_definitions() {
        let params = [("source_id".to_owned(), "sourceID".to_owned())];
        let mut definitions = Vec::new();
        let text = prose(
            "Parses an [expression](https://example.com/e) of `source_id`, not `other` or [Map].",
            &params,
            &mut definitions,
        );
        assert_eq!(text, "Parses an [expression] of sourceID, not `other` or [Map].");
        assert_eq!(definitions, ["[expression]: https://example.com/e"]);
    }

    #[test]
    fn lists_and_code_take_gofmts_form() {
        let lines = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            listed(lines(&["- one", "  more", "```c", "int x;", "```"])),
            lines(&["  - one", "    more", "\tint x;"])
        );
    }
}
