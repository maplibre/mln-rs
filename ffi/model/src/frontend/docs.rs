//! Rustdoc, split into a summary, a body and sections.
//!
//! The summary is the first paragraph. The body is the paragraphs after it
//! and before the first `# Heading`. The sections are `# Errors` and
//! `# Completion errors`, whose bullets each start with the
//! [`ErrorKind`] they describe, and `# Threads` and `# Lifetimes`.
//! Intra-doc links become `[[RustPath]]`, or `[[RustPath|text]]`.

use core::fmt::Write as _;

use quote::ToTokens;
use syn::{Attribute, Expr, ExprLit, Lit, Meta};

use super::Errors;
use crate::schema::{Doc, ErrorDoc, ErrorKind, Sections};

/// A function's or type's doc, with the errors a function documents.
#[derive(Default)]
pub(crate) struct ItemDoc {
    pub(crate) doc: Doc,
    pub(crate) errors: Vec<ErrorDoc>,
    pub(crate) completion_errors: Vec<ErrorDoc>,
}

/// What an item's doc may hold.
#[derive(Clone, Copy)]
pub(crate) struct Allowed {
    /// `# Errors` and `# Completion errors`, which only functions have.
    pub(crate) errors: bool,
}

/// The doc of an item, which has a summary. `owner` is what `Self` in its
/// links names.
pub(crate) fn item(
    attrs: &[Attribute],
    at: impl ToTokens,
    owner: Option<&str>,
    allowed: Allowed,
    errors: &mut Errors,
) -> ItemDoc {
    let lines = lines(attrs);
    let (pre, sections) = split(&lines);
    let (summary, body) = summary_and_body(&pre, owner);
    if summary.is_empty() {
        errors.at(&at, "an item of the binding surface has a doc comment, which starts with a one-sentence summary");
    }
    let mut parsed = ItemDoc { doc: Doc { summary, body, sections: Sections::default() }, ..ItemDoc::default() };
    let mut seen = Vec::new();
    for (name, content) in sections {
        if seen.contains(&name) {
            errors.at(&at, format!("the doc comment has two `# {name}` sections"));
            continue;
        }
        seen.push(name.clone());
        match name.as_str() {
            "Errors" | "Completion errors" if allowed.errors => {
                let list = error_bullets(&content, &name, owner, &at, errors);
                if name == "Errors" {
                    parsed.errors = list;
                } else {
                    parsed.completion_errors = list;
                }
            }
            "Threads" => parsed.doc.sections.threads = Some(rewrite_links(&join(&content), owner)),
            "Lifetimes" => parsed.doc.sections.lifetimes = Some(rewrite_links(&join(&content), owner)),
            "Errors" | "Completion errors" => {
                errors.at(&at, format!("only a function's doc has a `# {name}` section"));
            }
            _ => errors.at(
                &at,
                format!(
                    "unknown doc section `# {name}`: the binding surface's are Errors, Completion errors, Threads and \
                     Lifetimes"
                ),
            ),
        }
    }
    parsed
}

/// The doc of a field, variant or constant, which is optional and has no
/// sections.
pub(crate) fn member(attrs: &[Attribute], at: impl ToTokens, errors: &mut Errors) -> Doc {
    let lines = lines(attrs);
    let (pre, sections) = split(&lines);
    if !sections.is_empty() {
        errors.at(&at, "a member's doc comment has no sections");
    }
    let (summary, body) = summary_and_body(&pre, None);
    Doc { summary, body, sections: Sections::default() }
}

/// The doc of a module, from its inner doc comments, which has a summary
/// and no sections.
///
/// # Errors
///
/// When the doc has no summary or has sections; `at` is where to report
/// it.
pub(crate) fn module(attrs: &[Attribute], at: proc_macro2::Span) -> syn::Result<Doc> {
    let lines = lines(attrs);
    let (pre, sections) = split(&lines);
    let (summary, body) = summary_and_body(&pre, None);
    if summary.is_empty() {
        return Err(syn::Error::new(
            at,
            "a module of the binding surface has a doc comment, which starts with a summary",
        ));
    }
    if !sections.is_empty() {
        return Err(syn::Error::new(at, "a module's doc comment has no sections"));
    }
    Ok(Doc { summary, body, sections: Sections::default() })
}

/// The lines of the doc attributes, without the space after `///`.
fn lines(attrs: &[Attribute]) -> Vec<String> {
    let mut lines = Vec::new();
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("doc")) {
        let Meta::NameValue(value) = &attr.meta else { continue };
        let Expr::Lit(ExprLit { lit: Lit::Str(text), .. }) = &value.value else { continue };
        for line in text.value().split('\n') {
            lines.push(line.strip_prefix(' ').unwrap_or(line).trim_end().to_owned());
        }
    }
    lines
}

/// The lines before the first heading, and each section's name and lines.
fn split(lines: &[String]) -> (Vec<String>, Vec<(String, Vec<String>)>) {
    let mut pre = Vec::new();
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    let mut fence = false;
    for line in lines {
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        if !fence && let Some(heading) = line.strip_prefix("# ") {
            sections.push((heading.trim().to_owned(), Vec::new()));
            continue;
        }
        match sections.last_mut() {
            Some((_, content)) => content.push(line.clone()),
            None => pre.push(line.clone()),
        }
    }
    (pre, sections)
}

/// The first paragraph on one line, and the rest.
fn summary_and_body(lines: &[String], owner: Option<&str>) -> (String, String) {
    let text = trim_blank(lines);
    let end = text.iter().position(String::is_empty).unwrap_or(text.len());
    let summary: Vec<&str> = text[..end].iter().map(|line| line.trim()).collect();
    let body = trim_blank(&text[end..]);
    (rewrite_links(&summary.join(" "), owner), rewrite_links(&body.join("\n"), owner))
}

/// `lines` without the blank lines at either end.
fn trim_blank(lines: &[String]) -> &[String] {
    let start = lines.iter().position(|line| !line.is_empty()).unwrap_or(lines.len());
    let end = lines.iter().rposition(|line| !line.is_empty()).map_or(start, |end| end + 1);
    &lines[start..end]
}

fn join(lines: &[String]) -> String {
    trim_blank(lines).join("\n")
}

/// The bullets of an errors section: `- [``ErrorKind::X``] when ..`, each
/// perhaps continued on indented lines.
fn error_bullets(
    lines: &[String],
    section: &str,
    owner: Option<&str>,
    at: &impl ToTokens,
    errors: &mut Errors,
) -> Vec<ErrorDoc> {
    let mut bullets: Vec<String> = Vec::new();
    for line in trim_blank(lines) {
        if let Some(bullet) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            bullets.push(bullet.trim().to_owned());
        } else if let (Some(last), true) = (bullets.last_mut(), line.starts_with(' ')) {
            last.push(' ');
            last.push_str(line.trim());
        } else {
            errors.at(at, format!("a `# {section}` section is a list of ``- [`ErrorKind::X`] when ..`` bullets"));
            return Vec::new();
        }
    }
    let mut list = Vec::new();
    for bullet in bullets {
        let parsed = bullet.strip_prefix("[`ErrorKind::").and_then(|rest| rest.split_once("`]"));
        let Some((kind, doc)) = parsed else {
            errors.at(at, format!("a `# {section}` bullet starts with the error's kind: ``[`ErrorKind::X`]``"));
            continue;
        };
        let Some(kind) = ErrorKind::from_rust(kind) else {
            let kinds: Vec<_> = ErrorKind::ALL.iter().map(|(name, _)| *name).collect();
            errors.at(at, format!("`ErrorKind::{kind}` isn't an error kind: use {}", kinds.join(", ")));
            continue;
        };
        let doc = doc.trim();
        if doc.is_empty() {
            errors.at(at, format!("a `# {section}` bullet says when the error happens"));
            continue;
        }
        list.push(ErrorDoc { kind, doc: rewrite_links(doc, owner) });
    }
    list
}

/// `text` with its intra-doc links as `[[RustPath]]` or `[[RustPath|text]]`,
/// and `Self` in their paths as `owner`. Links to URLs and reference-style
/// links stay as they are.
pub(crate) fn rewrite_links(text: &str, owner: Option<&str>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut in_code = false;
    while let Some(i) = rest.find(['[', '`']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with('`') {
            in_code = !in_code;
            out.push('`');
            rest = &rest[1..];
            continue;
        }
        let Some(close) = rest.find(']').filter(|_| !in_code) else {
            out.push('[');
            rest = &rest[1..];
            continue;
        };
        let inner = &rest[1..close];
        let after = &rest[close + 1..];
        if let Some(target) = after.strip_prefix('(')
            && let Some(end) = target.find(')')
        {
            let path = &target[..end];
            if is_path(path) {
                let _ = write!(out, "[[{}|{inner}]]", own(path, owner));
            } else {
                out.push_str(&rest[..=(close + 2 + end)]);
            }
            rest = &target[end + 1..];
            continue;
        }
        if after.starts_with('[')
            && let Some(end) = after.find(']')
        {
            out.push_str(&rest[..=(close + 1 + end)]);
            rest = &after[end + 1..];
            continue;
        }
        let target = inner.trim_matches('`');
        let target = target.strip_suffix("()").unwrap_or(target);
        if is_path(target) {
            let _ = write!(out, "[[{}]]", own(target, owner));
        } else {
            out.push_str(&rest[..=close]);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// `path` with a leading `Self` as `owner`.
fn own(path: &str, owner: Option<&str>) -> String {
    match (owner, path.strip_prefix("Self")) {
        (Some(owner), Some(rest)) if rest.is_empty() || rest.starts_with("::") => format!("{owner}{rest}"),
        _ => path.to_owned(),
    }
}

/// Whether `text` is a Rust path, as an intra-doc link names one.
fn is_path(text: &str) -> bool {
    !text.is_empty()
        && text.split("::").all(|segment| {
            segment.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
                && segment.chars().all(|c| c.is_alphanumeric() || c == '_')
        })
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::*;

    fn attrs(text: &str) -> Vec<Attribute> {
        text.lines()
            .map(|line| {
                let line = format!(" {line}");
                parse_quote!(#[doc = #line])
            })
            .collect()
    }

    #[test]
    fn a_doc_splits_into_summary_body_and_sections() {
        let doc = "Evaluates a style expression\nand writes its result.\n\nA number that isn't finite\nbecomes null.\n\n\
                   # Errors\n\n- [`ErrorKind::InvalidArgument`] when the expression fails,\n  such as on a missing \
                   input.\n- [`ErrorKind::Busy`] when [`Self::release`] runs.\n\n# Threads\n\nAny thread.\n\n\
                   # Lifetimes\n\n`json` stays valid.";
        let mut errors = Errors::default();
        let parsed =
            item(&attrs(doc), quote::quote!(x), Some("StyleExpression"), Allowed { errors: true }, &mut errors);
        assert_eq!(errors.len(), 0);
        assert_eq!(parsed.doc.summary, "Evaluates a style expression and writes its result.");
        assert_eq!(parsed.doc.body, "A number that isn't finite\nbecomes null.");
        assert_eq!(parsed.doc.sections.threads.as_deref(), Some("Any thread."));
        assert_eq!(parsed.doc.sections.lifetimes.as_deref(), Some("`json` stays valid."));
        assert_eq!(
            parsed.errors,
            [
                ErrorDoc {
                    kind: ErrorKind::InvalidArgument,
                    doc: "when the expression fails, such as on a missing input.".to_owned()
                },
                ErrorDoc { kind: ErrorKind::Busy, doc: "when [[StyleExpression::release]] runs.".to_owned() },
            ]
        );
    }

    #[test]
    fn broken_docs_are_errors() {
        let cases = [
            ("", "starts with a one-sentence summary"),
            ("Summary.\n\n# Panics\n\nNever.", "unknown doc section `# Panics`"),
            ("Summary.\n\n# Errors\n\nWhen it fails.", "a list of"),
            ("Summary.\n\n# Errors\n\n- when it fails.", "starts with the error's kind"),
            ("Summary.\n\n# Errors\n\n- [`ErrorKind::Oops`] when.", "`ErrorKind::Oops` isn't an error kind"),
            ("Summary.\n\n# Threads\n\nA.\n\n# Threads\n\nB.", "two `# Threads` sections"),
        ];
        for (doc, message) in cases {
            let mut errors = Errors::default();
            item(&attrs(doc), quote::quote!(x), None, Allowed { errors: true }, &mut errors);
            let error = errors.finish(()).unwrap_err().to_string();
            assert!(error.contains(message), "{doc:?}: {error}");
        }
        let mut errors = Errors::default();
        item(
            &attrs("Summary.\n\n# Errors\n\n- [`ErrorKind::Busy`] when."),
            quote::quote!(x),
            None,
            Allowed { errors: false },
            &mut errors,
        );
        assert!(errors.finish(()).unwrap_err().to_string().contains("only a function's doc"));
    }

    #[test]
    fn intra_doc_links_become_rust_paths() {
        let cases = [
            ("See [`LogSeverity`].", "See [[LogSeverity]]."),
            ("See [`LogSeverities::DEFAULT`] and [Info].", "See [[LogSeverities::DEFAULT]] and [[Info]]."),
            ("Call [`Self::evaluate()`].", "Call [[StyleExpression::evaluate]]."),
            ("The [default set](LogSeverities::DEFAULT).", "The [[LogSeverities::DEFAULT|default set]]."),
            ("An [expression](https://maplibre.org/x).", "An [expression](https://maplibre.org/x)."),
            ("A `[code]` span and [a][ref].", "A `[code]` span and [a][ref]."),
            ("`[\"rgba\", r]` and [0, 1].", "`[\"rgba\", r]` and [0, 1]."),
        ];
        for (text, expected) in cases {
            assert_eq!(rewrite_links(text, Some("StyleExpression")), expected);
        }
    }
}
