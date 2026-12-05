//! Rustdoc, split into a summary, a body and sections.
//!
//! The summary is the first paragraph. The body is the paragraphs after it
//! and before the first `# Heading`. The sections are `# Errors` and
//! `# Completion errors`, whose bullets each start with the
//! [`ErrorKind`] they describe, `# Threads`, `# Web`, and an object's
//! `# Release`. How long a value stays
//! valid is a fact of its type, such as a borrowed parameter's, rather than
//! a section.
//! Intra-doc links become `[[RustPath]]`, or `[[RustPath|text]]`.
//!
//! A doc names the surface's items by intra-doc links, which each binding
//! renders in its own language, and never by their C names, such as
//! `mln_runtime_options` or `maplibre_native_c/base.h`, which are one
//! binding's.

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
    /// `# Release`, which only objects have.
    pub(crate) release: bool,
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
    lint(&lines, &at, errors);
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
            "Web" => parsed.doc.sections.web = Some(rewrite_links(&join(&content), owner)),
            "Release" if allowed.release => {
                parsed.doc.sections.release = Some(rewrite_links(&join(&content), owner));
            }
            "Release" => errors.at(&at, "only an object's doc has a `# Release` section"),
            "Errors" | "Completion errors" => {
                errors.at(&at, format!("only a function's doc has a `# {name}` section"));
            }
            "Lifetimes" => {
                errors.at(&at, "a lifetime is a type fact: borrow the parameter (`&str`), or say it in the body");
            }
            _ => errors.at(
                &at,
                format!(
                    "unknown doc section `# {name}`: the binding surface's are Errors, Completion errors, Threads, \
                     Web and Release"
                ),
            ),
        }
    }
    parsed
}

/// The doc of a field, variant or constant, which is optional and has no
/// sections. `owner`, the item that declares the member, is what `Self` in
/// its links names.
pub(crate) fn member(attrs: &[Attribute], at: impl ToTokens, owner: Option<&str>, errors: &mut Errors) -> Doc {
    let lines = lines(attrs);
    lint(&lines, &at, errors);
    let (pre, sections) = split(&lines);
    if !sections.is_empty() {
        errors.at(&at, "a member's doc comment has no sections");
    }
    let (summary, body) = summary_and_body(&pre, owner);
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
    if let Some(name) = c_names(&lines).next() {
        return Err(syn::Error::new(at, c_name_message(name)));
    }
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

/// Rejects the C names among `lines`, and the words of one binding's
/// representation of none.
fn lint(lines: &[String], at: &impl ToTokens, errors: &mut Errors) {
    for name in c_names(lines) {
        errors.at(at, c_name_message(name));
    }
    for word in null_words(lines) {
        errors.at(
            at,
            format!(
                "`{word}` is how some bindings write none: say what the value means instead, such as \"none\", \
                 \"empty\" or \"without one\""
            ),
        );
    }
}

/// Reports each code span in the doc of `attrs` that names one of `fields`
/// whose name has more than one word, such as `` `logical_size` ``: each
/// binding would show it in Rust's case, where an intra-doc link,
/// [`logical_size`](Self::logical_size), takes the binding's own name for
/// the field.
pub(crate) fn unlinked_fields(attrs: &[Attribute], at: &impl ToTokens, fields: &[&str], errors: &mut Errors) {
    let lines = lines(attrs);
    let mut named: Vec<&str> = Vec::new();
    for line in &lines {
        for field in fields.iter().filter(|field| field.contains('_')) {
            let span = format!("`{field}`");
            let mut search = 0;
            while let Some(found) = line[search..].find(&span).map(|found| search + found) {
                search = found + span.len();
                let label = line[..found].ends_with('[') && line[search..].starts_with(']');
                if !label && !named.contains(field) {
                    named.push(field);
                }
            }
        }
    }
    for field in named {
        errors.at(
            at,
            format!(
                "`{field}` names a field in Rust's case, which each binding names in its own: link it, \
                 [`{field}`](Self::{field})"
            ),
        );
    }
}

/// The words for a null value among `lines`, outside code spans.
fn null_words(lines: &[String]) -> impl Iterator<Item = &str> {
    lines.iter().flat_map(|line| {
        line.split('`')
            .step_by(2)
            .flat_map(|prose| prose.split(|c: char| !c.is_ascii_alphanumeric() && c != '_'))
            .filter(|word| matches!(*word, "null" | "Null" | "NULL" | "nullptr" | "nil"))
    })
}

/// The C names among `lines`, outside URLs.
fn c_names(lines: &[String]) -> impl Iterator<Item = &str> {
    lines.iter().flat_map(|line| line.split_whitespace()).filter(|word| !word.contains("://")).filter_map(c_name)
}

fn c_name_message(name: &str) -> String {
    format!("`{name}` is a C name: link the item instead, e.g. [`RuntimeOptions::cache_path`]")
}

/// The C name in `word`, if it has one: an identifier that starts with
/// `mln_` or `MLN_`, or a header's file name, `<name>.h`.
fn c_name(word: &str) -> Option<&str> {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let bytes = word.as_bytes();
    for (start, _) in word.char_indices() {
        let rest = &word[start..];
        let starts = start == 0 || !is_word(char::from(bytes[start - 1]));
        if !starts {
            continue;
        }
        let lower = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        let upper = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
        if let Some(name) = identifier(rest, "mln_", lower).or_else(|| identifier(rest, "MLN_", upper)) {
            return Some(name);
        }
    }
    let is_path = |c: char| is_word(c) || c == '/' || c == '-';
    let mut search = 0;
    while let Some(dot) = word[search..].find(".h").map(|dot| search + dot) {
        search = dot + 2;
        let ends = !word[dot + 2..].starts_with(is_word);
        let start = word[..dot].rfind(|c: char| !is_path(c)).map_or(0, |start| start + 1);
        if ends && word[start..dot].chars().any(is_word) {
            return Some(&word[start..dot + 2]);
        }
    }
    None
}

/// The identifier at the start of `text` that starts with `prefix`, whose
/// other characters are `allowed`.
fn identifier<'a>(text: &'a str, prefix: &str, allowed: impl Fn(char) -> bool) -> Option<&'a str> {
    let tail = text.strip_prefix(prefix)?;
    let len = tail.find(|c: char| !allowed(c)).unwrap_or(tail.len());
    let ends = !tail[len..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
    (len > 0 && ends).then(|| &text[..prefix.len() + len])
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
                let path = own(path, owner);
                // A label that only names the target in code is Rust's name
                // for it, which each binding replaces with its own.
                if names_target(inner, &path, owner) {
                    let _ = write!(out, "[[{path}]]");
                } else {
                    let _ = write!(out, "[[{path}|{inner}]]");
                }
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

/// Whether link text `label` is one code span of a path that `path` ends
/// with, such as `` `release` `` or `` `release()` `` for
/// `RenderSession::release`.
fn names_target(label: &str, path: &str, owner: Option<&str>) -> bool {
    let Some(code) = label.strip_prefix('`').and_then(|code| code.strip_suffix('`')) else {
        return false;
    };
    let code = code.strip_suffix("()").unwrap_or(code);
    if !is_path(code) {
        return false;
    }
    let code = own(code, owner);
    path == code || path.strip_suffix(code.as_str()).is_some_and(|rest| rest.ends_with("::"))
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
        let doc = "Evaluates a style expression\nand writes its result.\n\nA number that isn't finite\nhas no value.\n\n\
                   # Errors\n\n- [`ErrorKind::InvalidArgument`] when the expression fails,\n  such as on a missing \
                   input.\n- [`ErrorKind::Busy`] when [`Self::release`] runs.\n\n# Threads\n\nAny thread.";
        let mut errors = Errors::default();
        let parsed = item(
            &attrs(doc),
            quote::quote!(x),
            Some("StyleExpression"),
            Allowed { errors: true, release: false },
            &mut errors,
        );
        assert_eq!(errors.len(), 0);
        assert_eq!(parsed.doc.summary, "Evaluates a style expression and writes its result.");
        assert_eq!(parsed.doc.body, "A number that isn't finite\nhas no value.");
        assert_eq!(parsed.doc.sections.threads.as_deref(), Some("Any thread."));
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
            ("Summary.\n\n# Lifetimes\n\n`json` stays valid.", "a lifetime is a type fact"),
            ("Summary.\n\n# Release\n\nEnds the work.", "only an object's doc has a `# Release` section"),
        ];
        for (doc, message) in cases {
            let mut errors = Errors::default();
            item(&attrs(doc), quote::quote!(x), None, Allowed { errors: true, release: false }, &mut errors);
            let error = errors.finish(()).unwrap_err().to_string();
            assert!(error.contains(message), "{doc:?}: {error}");
        }
        let mut errors = Errors::default();
        item(
            &attrs("Summary.\n\n# Errors\n\n- [`ErrorKind::Busy`] when."),
            quote::quote!(x),
            None,
            Allowed { errors: false, release: false },
            &mut errors,
        );
        assert!(errors.finish(()).unwrap_err().to_string().contains("only a function's doc"));
    }

    #[test]
    fn docs_name_no_c_items() {
        let cases = [
            ("the file that mln_runtime_options.cache_path names", Some("mln_runtime_options")),
            ("`MLN_STATUS_INVALID_ARGUMENT`, as it says", Some("MLN_STATUS_INVALID_ARGUMENT")),
            ("see maplibre_native_c/base.h.", Some("maplibre_native_c/base.h")),
            ("see `vulkan.h`", Some("vulkan.h")),
            ("see [the header](https://example.org/x/mln_base.h)", None),
            ("unmln_like and MLN_ alone", None),
            ("Math.hypot, e.g. this", None),
            ("[`RuntimeOptions::cache_path`]", None),
        ];
        for (text, expected) in cases {
            let found = c_names(&[text.to_owned()]).next().map(ToOwned::to_owned);
            let expected = expected.map(ToOwned::to_owned);
            assert_eq!(found, expected, "{text}");
        }
        let mut errors = Errors::default();
        item(
            &attrs("Reads mln_runtime_options."),
            quote::quote!(x),
            None,
            Allowed { errors: false, release: false },
            &mut errors,
        );
        let error = errors.finish(()).unwrap_err().to_string();
        assert!(error.contains("link the item instead, e.g. [`RuntimeOptions::cache_path`]"), "{error}");
    }

    #[test]
    fn docs_name_no_null() {
        let cases = [
            ("A number that isn't finite becomes null.", Some("null")),
            ("Pass NULL for none.", Some("NULL")),
            ("The `null` literal of JSON, and nullable text.", None),
        ];
        for (text, expected) in cases {
            assert_eq!(null_words(&[text.to_owned()]).next(), expected, "{text}");
        }
    }

    #[test]
    fn intra_doc_links_become_rust_paths() {
        let cases = [
            ("See [`LogSeverity`].", "See [[LogSeverity]]."),
            ("See [`LogSeverities::DEFAULT`] and [Info].", "See [[LogSeverities::DEFAULT]] and [[Info]]."),
            ("Call [`Self::evaluate()`].", "Call [[StyleExpression::evaluate]]."),
            ("The [default set](LogSeverities::DEFAULT).", "The [[LogSeverities::DEFAULT|default set]]."),
            ("Call [`evaluate()`](Self::evaluate).", "Call [[StyleExpression::evaluate]]."),
            ("A [`Severity::Info`](crate::Severity::Info).", "A [[crate::Severity::Info]]."),
            ("A [`level`](crate::Severity::Info).", "A [[crate::Severity::Info|`level`]]."),
            ("[`Info`](Severity::Info) as [`fo`](Severity::Info).", "[[Severity::Info]] as [[Severity::Info|`fo`]]."),
            ("An [expression](https://maplibre.org/x).", "An [expression](https://maplibre.org/x)."),
            ("A `[code]` span and [a][ref].", "A `[code]` span and [a][ref]."),
            ("`[\"rgba\", r]` and [0, 1].", "`[\"rgba\", r]` and [0, 1]."),
        ];
        for (text, expected) in cases {
            assert_eq!(rewrite_links(text, Some("StyleExpression")), expected);
        }
    }
}
