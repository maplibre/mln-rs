//! Docstrings: the model's Markdown docs as reStructuredText, with intra-doc
//! links as Sphinx cross-references to the Python names of their targets.
//!
//! `# Threads` and `# Web` aren't rendered: Python never runs on the
//! library's threads, nor in a browser.

use std::fmt::Write as _;

use mln_ffi_model::index::{Segment, Target};
use mln_ffi_model::schema::{Doc, ErrorDoc, ErrorKind, Overflow, Pass, Platform, Role, TypeDef, TypeKind, TypeRef};

use super::names;
use super::plan::{Plan, PyFunction, Returns, Shape};
use crate::emit::text::{platform_list, reflow, words};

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
pub(crate) fn exception(kind: ErrorKind) -> &'static str {
    names::exception(kind).0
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
    format!("Only on {}.", platform_list(platforms))
}

/// A function's docstring: its doc, what its result is, where it works, its
/// arguments and its errors.
pub(crate) fn function(plan: &Plan<'_>, function: &PyFunction<'_>, width: usize) -> Vec<String> {
    let model = function.model;
    let mut extra = Vec::new();
    if function.is_command() {
        extra.push(
            "Sends the command before it returns. Await the result to learn when the command finishes, and whether \
             it failed."
                .to_owned(),
        );
    }
    if let Returns::Started(_) = function.returns {
        extra.push(format!(
            "Returns a :class:`~{PACKAGE}.Started` at once: await it for the object once it's ready, or take its \
             :attr:`~{PACKAGE}.Started.object` before then, when your own calls make it ready."
        ));
    }
    if let Returns::Stream { stream, revoke, command, .. } = function.returns {
        let item = names::pascal(&stream.item);
        let item_module = plan.index.ty(&stream.item).map_or(model.module.as_str(), |def| def.module.as_str());
        extra.push(format!(
            "Returns a :class:`~{PACKAGE}.Stream` of :class:`~{PACKAGE}.{}.{item}` items, which ends when the library \
             stops sending them, as when another call takes its place.",
            names::module(item_module)
        ));
        if command {
            extra.push(
                "Sends the command that registers the stream before it returns: when the command fails, the stream \
                 raises its error after the items that wait."
                    .to_owned(),
            );
        }
        if let Some(reference) = revoke.and_then(|revoke| plan.function_of(revoke)).and_then(|revoke| {
            function_reference(
                revoke.shape,
                def_of(plan, revoke.model.owner.as_deref()),
                &revoke.model.module,
                &revoke.name,
            )
        }) {
            extra.push(format!(
                "Closing the stream, or dropping it, ends it too, and calls :{}:`~{}` unless it ended already.",
                reference.0, reference.1
            ));
        }
        let capacity = stream.capacity;
        extra.push(match stream.overflow {
            Overflow::DropOldest | Overflow::DropNewest => {
                let dropped = if stream.overflow == Overflow::DropOldest { "the oldest" } else { "the newest" };
                format!(
                    "At most {capacity} items wait: a full stream drops {dropped}, and counts it in \
                     :attr:`~{PACKAGE}.Stream.dropped`."
                )
            }
            Overflow::Fail => format!(
                "At most {capacity} items wait: a stream that would hold more raises \
                 :class:`~{PACKAGE}.errors.StreamOverflowError` once you have the items that wait, which ends it."
            ),
        });
    }
    if model.consumes
        && let Some(owner) = &model.owner
    {
        extra.push(format!(
            "The call consumes the {}: a later call on it raises :class:`~{PACKAGE}.errors.{}`.",
            words(owner),
            exception(ErrorKind::InvalidState)
        ));
    }
    if let Some(owner) = model.owner.as_deref().filter(|_| model.retires) {
        extra.push(format!(
            "A call that succeeds ends the {}: a later call on it raises :class:`~{PACKAGE}.errors.{}`. After a \
             failure, you can call it again.",
            words(owner),
            exception(ErrorKind::InvalidState)
        ));
    }
    if let Some(owner) = model.owner.as_deref().filter(|_| model.thread_bound) {
        extra.push(format!(
            "The {} belongs to the first thread that calls one of its thread-bound methods, until it's released: a \
             call from another thread raises :class:`~{PACKAGE}.errors.WrongThreadError`.",
            words(owner)
        ));
    }
    if let Some(owner) = model.owner.as_deref().filter(|_| model.role == Role::Dispose && model.result.is_some()) {
        extra.push(format!(
            "The methods that take the {} after a release take it until the teardown that this starts ends. A dispose \
             while a release or dispose is pending leaves the {0} to that teardown.",
            words(owner)
        ));
    }
    if let Some(owner) = model.owner.as_deref().filter(|_| model.after_release) {
        extra.push(format!(
            "It takes the {} while a release or dispose of it is pending, until the teardown that it started ends.",
            words(owner)
        ));
    }
    if let Some(platforms) = &model.platforms {
        extra.push(format!(
            "{} Elsewhere, it raises :class:`~{PACKAGE}.errors.{}`.",
            self::platforms(platforms),
            exception(ErrorKind::Unsupported)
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
            if arg.ty == TypeRef::Wake {
                text.push(format!(
                    "The library feeds the :class:`~{PACKAGE}.Signal` once it has work ready for you. ``None`` \
                     turns it off."
                ));
            }
            if arg.pass == Pass::Consumed {
                text.push("The call consumes it: a later call on it raises".to_owned());
                text.push(format!(":class:`~{PACKAGE}.errors.{}`.", exception(ErrorKind::InvalidState)));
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
    // A function's options are its keyword arguments, which have no page of
    // their own to link to.
    if let Target::Type(def @ TypeDef { kind: TypeKind::Options { sized: true, .. }, .. }) = target
        && !plan.encoded.contains(def.id.as_str())
    {
        return label.unwrap_or("the keyword arguments").to_owned();
    }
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
            Some(("data", format!("{PACKAGE}.{}.{}", names::module(&constant.module), names::constant(&constant.id))))
        }
        Target::Field { owner, field } => {
            if let TypeKind::Record { .. } = owner.kind {
                Some((
                    "attr",
                    format!(
                        "{PACKAGE}.{}.{}.{}",
                        names::module(&owner.module),
                        names::pascal(&owner.id),
                        names::snake(&field.name)
                    ),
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
            format!(
                "{PACKAGE}.{}.{}.{}",
                names::module(&owner.module),
                names::pascal(&owner.id),
                names::constant(&value.name)
            ),
        )),
        Target::FlagConstant { owner, constant } => Some((
            "attr",
            format!(
                "{PACKAGE}.{}.{}.{}",
                names::module(&owner.module),
                names::pascal(&owner.id),
                names::constant(&constant.name)
            ),
        )),
        Target::FlagBit { owner, bit } => Some((
            "attr",
            format!(
                "{PACKAGE}.{}.{}.{}",
                names::module(&owner.module),
                names::pascal(&owner.id),
                names::constant(&bit.name)
            ),
        )),
        Target::Variant { owner, variant } => plan
            .variant_class(owner, variant)
            .ok()
            .map(|class| ("class", format!("{PACKAGE}.{}.{}", names::module(&owner.module), class.name))),
    };
    // A function's registrations and callbacks have no class: a link to one
    // names it, and leads to the function that takes it.
    let label = label.map(str::to_owned).or_else(|| match target {
        Target::Type(def) if matches!(def.kind, TypeKind::Registration { .. } | TypeKind::Callback { .. }) => {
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

/// The role and path of a type: a function's options, registrations and callbacks are
/// the function's that takes them.
fn type_reference(plan: &Plan<'_>, def: &TypeDef) -> Option<(&'static str, String)> {
    let path = format!("{PACKAGE}.{}.{}", names::module(&def.module), names::pascal(&def.id));
    match def.kind {
        TypeKind::Union { .. } => Some(("data", path)),
        // Options that Rust returns have a class of their own.
        TypeKind::Options { sized: true, .. } if plan.encoded.contains(def.id.as_str()) => Some(("class", path)),
        TypeKind::Options { sized: true, .. } | TypeKind::Registration { .. } | TypeKind::Callback { .. } => {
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
            Some(("class", format!("{PACKAGE}.{}.{}", names::module(&owner.module), names::pascal(&owner.id))))
        }
        (Shape::Static | Shape::Method, Some(owner)) => {
            Some(("meth", format!("{PACKAGE}.{}.{}.{name}", names::module(&owner.module), names::pascal(&owner.id))))
        }
        (Shape::Free, _) => Some(("func", format!("{PACKAGE}.{}.{name}", names::module(module)))),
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
