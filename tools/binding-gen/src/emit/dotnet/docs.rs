//! XML doc comments: the model's docs in .NET's terms, with each intra-doc
//! link as a `<see cref>` of the .NET name it stands for, each code span
//! that names a parameter as a `<paramref>`, the errors as `<exception>`s
//! and the platforms. `# Threads` and `# Web` aren't rendered: the binding
//! delivers on threads of its own and links the native library.

use std::fmt::Write as _;

use mln_ffi_model::index::{Index as Model, Segment, Target};
use mln_ffi_model::schema::{Doc, ErrorDoc, ErrorKind, Platform};

use super::names;
use crate::emit::text::platform_list;

/// The longest line of a doc comment, with its indent and `/// `.
const WIDTH: usize = 100;

/// Stands for a space inside an XML tag while text wraps, so that no tag
/// breaks across lines.
const TAG_SPACE: char = '\u{1}';

/// The .NET names of what links name.
pub(crate) trait Links {
    /// The `cref` of what `target` names, or `None` when the binding has no
    /// declaration of it to link to.
    fn cref(&self, target: Target<'_>) -> Option<String>;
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
    /// as a `<paramref>`.
    pub(crate) params: Vec<&'a str>,
    /// `<param>` docs, by the parameter's .NET name, such as a positional
    /// record's properties.
    pub(crate) param_docs: Vec<(String, &'a Doc)>,
}

/// The exception class of an error kind, as `Errors.cs` declares it.
pub(crate) fn exception(kind: ErrorKind) -> String {
    let name = ErrorKind::ALL.iter().find(|(_, of)| *of == kind).map_or("Failed", |(name, _)| name);
    format!("{name}Exception")
}

/// The XML of Markdown `text`: its links as `<see cref>`s, its code spans
/// as `<paramref>`s of `params` or `<c>`s, and the rest escaped, with
/// [`TAG_SPACE`] for the spaces inside tags.
fn inline(model: &Model<'_>, links: &dyn Links, params: &[&str], text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for segment in model.segments(text) {
        match segment {
            Segment::Text(text) => out.push_str(&spans(text, params)),
            Segment::Link { id, target, label } => match (target.and_then(|target| links.cref(target)), label) {
                (Some(cref), None) => {
                    let _ = write!(out, "<see{TAG_SPACE}cref=\"{cref}\"/>");
                }
                (Some(cref), Some(label)) => {
                    let _ = write!(out, "<see{TAG_SPACE}cref=\"{cref}\">{}</see>", escape(label));
                }
                (None, Some(label)) => out.push_str(&escape(label)),
                (None, None) => {
                    let _ = write!(out, "<c>{}</c>", escape(id));
                }
            },
        }
    }
    out
}

/// The XML of Markdown `text` on one line, as an internal summary holds
/// it: its links as `<see cref>`s, and its code spans as `<c>`s.
pub(crate) fn line(model: &Model<'_>, links: &dyn Links, text: &str) -> String {
    inline(model, links, &[], text).replace(TAG_SPACE, " ")
}

/// `text` escaped, with each code span as a `<paramref>` of the parameter
/// of `params` that it names, or a `<c>`. A backtick that no other closes
/// stays as it is.
fn spans(text: &str, params: &[&str]) -> String {
    let parts: Vec<&str> = text.split('`').collect();
    let mut out = String::new();
    for (index, part) in parts.iter().enumerate() {
        let span = index % 2 == 1 && index + 1 < parts.len();
        if span && params.contains(part) {
            let name = names::camel(part);
            let _ = write!(out, "<paramref{TAG_SPACE}name=\"{}\"/>", name.trim_start_matches('@'));
        } else if span {
            let _ = write!(out, "<c>{}</c>", escape(part).replace(' ', &TAG_SPACE.to_string()));
        } else {
            if index % 2 == 1 {
                out.push('`');
            }
            out.push_str(&escape(part));
        }
    }
    out
}

/// `text` with XML's special characters escaped.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A block of Markdown.
enum Block {
    Paragraph(String),
    List(Vec<String>),
    Code(Vec<String>),
}

/// The blocks of Markdown `text`: paragraphs, lists of `- ` items and
/// fenced code.
fn blocks(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("```") {
            let mut code = Vec::new();
            for line in lines.by_ref() {
                if line.trim_start().starts_with("```") {
                    break;
                }
                code.push(line.to_owned());
            }
            blocks.push(Block::Code(code));
        } else if let Some(item) = trimmed.strip_prefix("- ") {
            let mut items = vec![item.to_owned()];
            while let Some(next) = lines.peek() {
                let next = next.trim();
                if next.is_empty() || next.starts_with("```") {
                    break;
                }
                if let Some(item) = next.strip_prefix("- ") {
                    items.push(item.to_owned());
                } else if let Some(last) = items.last_mut() {
                    last.push(' ');
                    last.push_str(next);
                }
                lines.next();
            }
            blocks.push(Block::List(items));
        } else {
            let mut paragraph = trimmed.to_owned();
            while let Some(next) = lines.peek() {
                let next = next.trim();
                if next.is_empty() || next.starts_with("```") || next.starts_with("- ") {
                    break;
                }
                paragraph.push(' ');
                paragraph.push_str(next);
                lines.next();
            }
            blocks.push(Block::Paragraph(paragraph));
        }
    }
    blocks
}

/// `xml` wrapped to lines of at most `width` characters, at its spaces.
fn wrap(xml: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in xml.split(' ').filter(|word| !word.is_empty()) {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            lines.push(core::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines.into_iter().map(|line| line.replace(TAG_SPACE, " ")).collect()
}

/// The XML lines of `block`.
fn render(model: &Model<'_>, links: &dyn Links, params: &[&str], block: &Block, width: usize) -> Vec<String> {
    match block {
        Block::Paragraph(text) => wrap(&capitalized(&inline(model, links, params, text)), width),
        Block::List(items) => {
            let mut out = vec!["<list type=\"bullet\">".to_owned()];
            for item in items {
                let xml = format!(
                    "<item><description>{}</description></item>",
                    capitalized(&inline(model, links, params, item))
                );
                out.extend(wrap(&xml, width));
            }
            out.push("</list>".to_owned());
            out
        }
        Block::Code(lines) => {
            let mut out = vec!["<code>".to_owned()];
            out.extend(lines.iter().map(|line| escape(line)));
            out.push("</code>".to_owned());
            out
        }
    }
}

/// `text` with its first letter upper case, as a sentence starts.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// The doc comment of `doc` and `extra`, at `indent` spaces, each line with
/// its `///`. An empty doc with nothing extra has none.
pub(crate) fn comment(model: &Model<'_>, links: &dyn Links, doc: &Doc, extra: &Extra<'_>, indent: usize) -> String {
    let width = WIDTH - indent - 4;
    let params = extra.params.as_slice();
    let mut lines: Vec<String> = Vec::new();
    if !doc.summary.is_empty() {
        let mut summary = Vec::new();
        for block in blocks(&doc.summary) {
            summary.extend(render(model, links, params, &block, width));
        }
        // A short summary fits on the line of its tags.
        match summary.as_slice() {
            [line] if line.chars().count() + "<summary></summary>".len() <= width => {
                lines.push(format!("<summary>{line}</summary>"));
            }
            _ => {
                lines.push("<summary>".to_owned());
                lines.extend(summary);
                lines.push("</summary>".to_owned());
            }
        }
    }
    // Each remark's lines, as XML: a paragraph, a list or code.
    let mut remarks: Vec<(bool, Vec<String>)> = Vec::new();
    let markdown = |remarks: &mut Vec<(bool, Vec<String>)>, text: &str| {
        for block in blocks(text) {
            let paragraph = matches!(block, Block::Paragraph(_));
            remarks.push((paragraph, render(model, links, params, &block, width)));
        }
    };
    markdown(&mut remarks, &doc.body);
    if let Some(platforms) = extra.platforms {
        let text = escape(&format!("Only on {}: elsewhere it fails with", platform_list(platforms)));
        let xml = format!("{text} <see{TAG_SPACE}cref=\"UnsupportedException\"/>.");
        remarks.push((true, wrap(&xml, width)));
    }
    for note in &extra.notes {
        markdown(&mut remarks, note);
    }
    if !remarks.is_empty() {
        lines.push("<remarks>".to_owned());
        let paras = remarks.len() > 1;
        for (paragraph, remark) in remarks {
            if paras && paragraph {
                lines.push("<para>".to_owned());
                lines.extend(remark);
                lines.push("</para>".to_owned());
            } else {
                lines.extend(remark);
            }
        }
        lines.push("</remarks>".to_owned());
    }
    for (name, doc) in &extra.param_docs {
        let text: Vec<&str> =
            [doc.summary.as_str(), doc.body.as_str()].into_iter().filter(|part| !part.is_empty()).collect();
        if text.is_empty() {
            continue;
        }
        let xml = capitalized(&inline(model, links, params, &text.join(" ")));
        lines.extend(wrap(&format!("<param{TAG_SPACE}name=\"{name}\">{xml}</param>"), width));
    }
    for error in extra.errors.iter().chain(extra.completion_errors) {
        let xml = capitalized(&inline(model, links, params, &error.doc));
        lines
            .extend(wrap(&format!("<exception{TAG_SPACE}cref=\"{}\">{xml}</exception>", exception(error.kind)), width));
    }
    let pad = " ".repeat(indent);
    lines.iter().fold(String::new(), |mut out, line| {
        let _ = writeln!(out, "{pad}/// {line}");
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_splits_into_paragraphs_lists_and_code() {
        let blocks = blocks("One\ntwo.\n\n- An item\n  that wraps\n- Another\n\n```c\nint x;\n```");
        let kinds: Vec<String> = blocks
            .iter()
            .map(|block| match block {
                Block::Paragraph(text) => format!("p:{text}"),
                Block::List(items) => format!("l:{}", items.join("|")),
                Block::Code(lines) => format!("c:{}", lines.join("|")),
            })
            .collect();
        assert_eq!(kinds, ["p:One two.", "l:An item that wraps|Another", "c:int x;"]);
    }

    #[test]
    fn code_spans_name_parameters_or_code() {
        let cases = [
            ("when `source_id` is empty", "when <paramref\u{1}name=\"sourceId\"/> is empty"),
            ("a `null` & `a b`", "a <c>null</c> &amp; <c>a\u{1}b</c>"),
            ("an `open span", "an `open span"),
        ];
        for (text, expected) in cases {
            assert_eq!(spans(text, &["source_id"]), expected, "{text}");
        }
    }

    #[test]
    fn xml_wraps_between_tags() {
        assert_eq!(wrap("A <see\u{1}cref=\"LatLng\"/> wraps here", 18), ["A", "<see cref=\"LatLng\"/>", "wraps here"]);
    }
}
