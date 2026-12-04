//! Docstrings: the model's Markdown docs as reStructuredText, with intra-doc
//! links as Sphinx cross-references to the Python names of their targets.
//!
//! `# Threads` isn't rendered: Python never runs on the library's threads.

use std::fmt::Write as _;

use mln_ffi_model::index::{Segment, Target};
use mln_ffi_model::schema::{Doc, ErrorDoc, ErrorKind, Overflow, Pass, Platform, TypeDef, TypeKind};

use super::names;
use super::plan::{Plan, PyFunction, Returns, Shape};
use crate::emit::c::reflow;

/// The package that the modules belong to.
pub(crate) const PACKAGE: &str = "mln";

/// The longest line of a Python file.
pub(crate) const WIDTH: usize = 88;

/// A field of a docstring's field list, such as `:param name:`.
pub(crate) struct Item {
    pub(crate) field: String,
    pub(crate) text: String,
}

/// The exception class of `kind`, as `mln.errors` names it.
pub(crate) fn exception(kind: ErrorKind) -> String {
    let rust = ErrorKind::ALL.iter().find(|(_, known)| *known == kind).map_or("", |(rust, _)| rust);
    format!("{rust}Error")
}

/// The `:raises:` items of `errors`.
pub(crate) fn raises(plan: &Plan<'_>, errors: &[ErrorDoc]) -> Vec<Item> {
    errors
        .iter()
        .map(|error| Item {
            field: format!(":raises ~{PACKAGE}.errors.{}:", exception(error.kind)),
            text: text(plan, &error.doc),
        })
        .collect()
}

/// A note that names the platforms where an item works.
pub(crate) fn platforms(platforms: &[Platform]) -> String {
    let names: Vec<&str> = platforms.iter().map(|platform| platform_name(*platform)).collect();
    let list = match names.as_slice() {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    format!("Only on {list}.")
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

/// A function's docstring: its doc, what its result is, where it works, its
/// arguments and its errors.
pub(crate) fn function(plan: &Plan<'_>, function: &PyFunction<'_>, width: usize) -> Vec<String> {
    let model = function.model;
    let mut extra = Vec::new();
    if let Returns::Stream { stream, .. } = function.returns {
        let item = names::pascal(&stream.item);
        let dropped = match stream.overflow {
            Overflow::DropOldest => "the oldest",
            Overflow::DropNewest => "the newest",
        };
        extra.push(format!(
            "Returns an async iterator of the callback's calls, as :class:`~{PACKAGE}.{}.{item}` items, which ends \
             once the library drops the callback, as when another call replaces it. At most {} items wait, and a \
             full iterator drops {dropped}.",
            model.module, stream.capacity
        ));
    }
    if model.consumes
        && let Some(owner) = &model.owner
    {
        extra.push(format!(
            "The call consumes the {}: a later call on it raises :class:`~{PACKAGE}.errors.InvalidStateError`.",
            names::words(owner)
        ));
    }
    if let Some(platforms) = &model.platforms {
        extra.push(format!(
            "{} Elsewhere, it raises :class:`~{PACKAGE}.errors.UnsupportedError`.",
            self::platforms(platforms)
        ));
    }
    let mut items: Vec<Item> = function
        .args
        .iter()
        .filter_map(|arg| {
            let mut text: Vec<String> = arg
                .doc
                .iter()
                .flat_map(|doc| [doc.summary.as_str(), doc.body.as_str()])
                .filter(|text| !text.is_empty())
                .map(|text| self::text(plan, text))
                .collect();
            if arg.pass == Pass::Consumed {
                text.push("The call consumes it: a later call on it raises".to_owned());
                text.push(format!(":class:`~{PACKAGE}.errors.InvalidStateError`."));
            }
            (!text.is_empty()).then(|| Item { field: format!(":param {}:", arg.name), text: text.join(" ") })
        })
        .collect();
    items.extend(raises(plan, &model.errors));
    items.extend(raises(plan, &model.completion_errors));
    lines(plan, &model.doc, &extra, &items, width)
}

/// A docstring's lines, at most `width` long: `doc`'s summary and body,
/// `extra` paragraphs, and `items` as a field list.
pub(crate) fn lines(plan: &Plan<'_>, doc: &Doc, extra: &[String], items: &[Item], width: usize) -> Vec<String> {
    let mut paragraphs: Vec<Vec<String>> = Vec::new();
    for source in [&doc.summary, &doc.body] {
        if !source.is_empty() {
            paragraphs.extend(reflow(&text(plan, source), width));
        }
    }
    for source in extra {
        paragraphs.extend(reflow(source, width));
    }
    let fields: Vec<String> = items
        .iter()
        .filter(|item| !item.text.is_empty() || item.field.starts_with(":raises"))
        .flat_map(|item| wrap(&format!("{} {}", item.field, item.text), width, "    "))
        .collect();
    if !fields.is_empty() {
        paragraphs.push(fields);
    }
    let mut out = Vec::new();
    for (index, paragraph) in paragraphs.into_iter().enumerate() {
        if index > 0 {
            out.push(String::new());
        }
        out.extend(paragraph);
    }
    out
}

/// `text`'s words in lines of at most `width`, continued under `indent`.
fn wrap(text: &str, width: usize, indent: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(core::mem::take(&mut line));
            line.push_str(indent);
        } else if !line.is_empty() && !line.ends_with(' ') {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.trim().is_empty() {
        lines.push(line);
    }
    lines
}

/// `markdown` as reStructuredText: code spans as literals, links as
/// hyperlinks, and intra-doc links as cross-references.
pub(crate) fn text(plan: &Plan<'_>, markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    for segment in plan.index.segments(markdown) {
        match segment {
            Segment::Text(text) => out.push_str(&inline(text)),
            Segment::Link { target: Some(target), label, .. } => out.push_str(&link(plan, target, label)),
            Segment::Link { id, target: None, label } => {
                let _ = write!(out, "``{}``", label.unwrap_or(id));
            }
        }
    }
    out
}

/// Markdown's code spans and links in `text` as reStructuredText's.
fn inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let next = rest.find(['`', '[']).unwrap_or(rest.len());
        out.push_str(&rest[..next]);
        rest = &rest[next..];
        if let Some(after) = rest.strip_prefix('`') {
            if let Some(end) = after.find('`') {
                let _ = write!(out, "``{}``", &after[..end]);
                rest = &after[end + 1..];
                continue;
            }
            out.push('`');
            rest = after;
        } else if let Some(after) = rest.strip_prefix('[') {
            let link = after.find("](").and_then(|middle| {
                after[middle + 2..].find(')').map(|end| (&after[..middle], &after[middle + 2..middle + 2 + end]))
            });
            match link {
                Some((label, url)) if !label.contains('[') => {
                    let _ = write!(out, "`{label} <{url}>`_");
                    rest = &after[label.len() + url.len() + 3..];
                }
                _ => {
                    out.push('[');
                    rest = after;
                }
            }
        }
    }
    out
}

/// A cross-reference to `target`, with `label` as its text if it has one.
fn link(plan: &Plan<'_>, target: Target<'_>, label: Option<&str>) -> String {
    let reference = match target {
        Target::Type(def) => type_reference(plan, def),
        Target::Function(function) => match plan.function_of(function) {
            Some(python) => function_reference(
                python.shape,
                def_of(plan, function.owner.as_deref()),
                &function.module,
                &python.name,
            ),
            None => None,
        },
        Target::Constant(constant) => {
            Some(("data", format!("{PACKAGE}.{}.{}", constant.module, names::constant(&constant.id))))
        }
        Target::Field { owner, field } => {
            if let TypeKind::Record { .. } = owner.kind {
                Some((
                    "attr",
                    format!("{PACKAGE}.{}.{}.{}", owner.module, names::pascal(&owner.id), names::snake(&field.name)),
                ))
            } else {
                // An argument of the function that takes the options or
                // registration, which the link names.
                let name = names::snake(&field.name);
                let label = label.unwrap_or(&name);
                return match plan.taker(&owner.id).and_then(|taker| taker_reference(plan, taker)) {
                    Some((role, path)) => format!(":{role}:`{label} <{path}>`"),
                    None => format!("``{label}``"),
                };
            }
        }
        Target::EnumValue { owner, value } => Some((
            "attr",
            format!("{PACKAGE}.{}.{}.{}", owner.module, names::pascal(&owner.id), names::constant(&value.name)),
        )),
        Target::FlagConstant { owner, constant } => Some((
            "attr",
            format!("{PACKAGE}.{}.{}.{}", owner.module, names::pascal(&owner.id), names::constant(&constant.name)),
        )),
        Target::Variant { owner, variant } => plan
            .variant_class(owner, variant)
            .ok()
            .map(|class| ("class", format!("{PACKAGE}.{}.{}", owner.module, class.name))),
    };
    // Options, registrations and callbacks have no class: a link to one
    // names it, and leads to the function that takes it.
    let label = label.map(str::to_owned).or_else(|| match target {
        Target::Type(def)
            if matches!(
                def.kind,
                TypeKind::Options { .. } | TypeKind::Registration { .. } | TypeKind::Callback { .. }
            ) =>
        {
            Some(names::pascal(&def.id))
        }
        _ => None,
    });
    let label = label.as_deref();
    match (reference, label) {
        (Some((role, path)), Some(label)) => format!(":{role}:`{label} <{path}>`"),
        (Some((role, path)), None) => format!(":{role}:`~{path}`"),
        (None, Some(label)) => format!("``{label}``"),
        (None, None) => "``?``".to_owned(),
    }
}

/// The object `owner`, if any.
fn def_of<'a>(plan: &Plan<'a>, owner: Option<&str>) -> Option<&'a TypeDef> {
    let owner = owner?;
    plan.index.ty(owner).ok()
}

/// The role and path of a type: options, registrations and callbacks are
/// the function's that takes them.
fn type_reference(plan: &Plan<'_>, def: &TypeDef) -> Option<(&'static str, String)> {
    let path = format!("{PACKAGE}.{}.{}", def.module, names::pascal(&def.id));
    match def.kind {
        TypeKind::Union { .. } => Some(("data", path)),
        TypeKind::Options { .. } | TypeKind::Registration { .. } | TypeKind::Callback { .. } => {
            let taker = plan.taker(&def.id)?;
            taker_reference(plan, taker)
        }
        _ => Some(("class", path)),
    }
}

fn taker_reference(plan: &Plan<'_>, taker: &PyFunction<'_>) -> Option<(&'static str, String)> {
    function_reference(taker.shape, def_of(plan, taker.model.owner.as_deref()), &taker.model.module, &taker.name)
}

/// The role and path of a function that Python calls as `name`.
fn function_reference(
    shape: Shape,
    owner: Option<&TypeDef>,
    module: &str,
    name: &str,
) -> Option<(&'static str, String)> {
    match (shape, owner) {
        (Shape::Class, Some(owner)) => {
            Some(("class", format!("{PACKAGE}.{}.{}", owner.module, names::pascal(&owner.id))))
        }
        (Shape::Static | Shape::Method, Some(owner)) => {
            Some(("meth", format!("{PACKAGE}.{}.{}.{name}", owner.module, names::pascal(&owner.id))))
        }
        (Shape::Free, _) => Some(("func", format!("{PACKAGE}.{module}.{name}"))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_becomes_restructured_text() {
        assert_eq!(
            inline("Reads `zoom` from [the spec](https://example.com/spec), and [not a link]."),
            "Reads ``zoom`` from `the spec <https://example.com/spec>`_, and [not a link]."
        );
        assert_eq!(
            wrap(":param zoom: The zoom level of the map.", 20, "    "),
            [":param zoom: The", "    zoom level of", "    the map."]
        );
        assert_eq!(
            platforms(&[Platform::Linux, Platform::Freebsd, Platform::Windows]),
            "Only on Linux, FreeBSD and Windows."
        );
    }
}
