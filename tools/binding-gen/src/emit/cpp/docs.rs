//! Doc comments: the model's docs in C++'s terms, with each intra-doc link
//! as the C++ name it stands for, the `# Threads` section, the errors, the
//! platforms and the C symbol. `# Web` isn't rendered: the binding links the
//! native library.

use std::collections::BTreeSet;

use mln_ffi_model::c::Status;
use mln_ffi_model::index::{Index as Model, Segment, Target};
use mln_ffi_model::schema::{Doc, ErrorDoc, ErrorKind, Platform};

use super::names;
use crate::emit::text::{platform_list, reflow};

/// The longest line, as clang-format keeps them.
pub(crate) const WIDTH: usize = 80;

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

/// How links name the items of the model.
pub(crate) struct Docs<'m, 'a> {
    pub(crate) model: &'m Model<'a>,
    /// The functions that are their object's C++ constructor.
    pub(crate) constructors: &'m BTreeSet<String>,
}

/// The `Errc` of an error kind, by its status's name: `InvalidArgument` is
/// `invalid_argument`.
pub(crate) fn errc(status: Status) -> String {
    snake(status.name())
}

/// The `Errc` of `kind`.
pub(crate) fn errc_of(kind: ErrorKind) -> String {
    errc(Status::Error(kind))
}

/// `PascalCase` in `snake_case`.
pub(crate) fn snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (index, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if index > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

impl Docs<'_, '_> {
    /// The C++ name that a link to `target` stands for: a type's, a
    /// function's with `()`, a constant's, or a member's as `Type::member`.
    fn link(&self, target: Target<'_>) -> String {
        match target {
            Target::Type(def) => names::ty(&def.id),
            Target::Function(function) => match function.owner.as_deref() {
                Some(owner) if self.constructors.contains(&function.id) => {
                    format!("{0}::{0}()", names::ty(owner))
                }
                Some(owner) => format!("{}::{}()", names::ty(owner), names::ident(&function.name)),
                None => format!("{}::{}()", function.module, names::ident(&function.name)),
            },
            Target::Constant(constant) => names::ident(&constant.id),
            Target::Field { owner, field } => format!("{}::{}", names::ty(&owner.id), names::ident(&field.name)),
            Target::EnumValue { owner, value } => format!("{}::{}", names::ty(&owner.id), names::ident(&value.name)),
            Target::FlagConstant { owner, constant } => {
                format!("{}::{}", names::ty(&owner.id), names::ident(&constant.name))
            }
            Target::FlagBit { owner, bit } => format!("{}::{}", names::ty(&owner.id), names::ident(&bit.name)),
            Target::Variant { owner, variant } => format!("{}::{}", names::ty(&owner.id), names::ty(&variant.name)),
        }
    }

    /// `text` with each intra-doc link as the C++ name it stands for, in a
    /// code span, or as its own text when it has some.
    pub(crate) fn text(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for segment in self.model.segments(text) {
            match segment {
                Segment::Text(text) | Segment::Link { label: Some(text), .. } => out.push_str(text),
                Segment::Link { target: Some(target), label: None, .. } => {
                    out.push('`');
                    out.push_str(&self.link(target));
                    out.push('`');
                }
                Segment::Link { id, target: None, label: None } => out.push_str(id),
            }
        }
        out
    }

    /// The lines of the doc comment of `doc` and `extra`, at `indent`
    /// spaces, each with its `///`. An empty doc with nothing extra has none.
    pub(crate) fn comment(&self, doc: &Doc, extra: &Extra<'_>, indent: usize) -> String {
        let width = WIDTH - indent - 4;
        let mut paragraphs: Vec<Vec<String>> = Vec::new();
        for part in [&doc.summary, &doc.body] {
            paragraphs.extend(reflow(&self.text(part), width));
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
            section("Threads", &self.text(threads));
        }
        let bullets = |errors: &[ErrorDoc]| {
            let lines: Vec<String> = errors
                .iter()
                .map(|error| format!("- `Errc::{}` {}", errc_of(error.kind), self.text(&error.doc)))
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
                &format!("Only on {}: elsewhere the library fails with `Errc::unsupported`.", platform_list(platforms)),
                width,
            ));
        }
        for note in &extra.notes {
            paragraphs.extend(reflow(note, width));
        }
        if let Some(c) = extra.c {
            paragraphs.push(vec![format!("C: `{c}`")]);
        }
        lines(&paragraphs, indent)
    }
}

/// `paragraphs` as `///` lines at `indent` spaces, with an empty `///`
/// between them.
pub(crate) fn lines(paragraphs: &[Vec<String>], indent: usize) -> String {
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

/// A doc comment of `text`, reflowed, at `indent` spaces.
pub(crate) fn plain(text: &str, indent: usize) -> String {
    lines(&reflow(text, WIDTH - indent - 4), indent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_names_are_snake_case_codes() {
        assert_eq!(errc(Status::WrongThread), "wrong_thread");
        assert_eq!(errc_of(ErrorKind::InvalidArgument), "invalid_argument");
        assert_eq!(errc_of(ErrorKind::Failed), "failed");
    }
}
