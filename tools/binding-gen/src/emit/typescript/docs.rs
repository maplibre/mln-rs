//! `TSDoc`: the model's Markdown docs, with intra-doc links as `{@link}`s
//! to the TypeScript names of their targets, errors as `@throws`, and
//! `# Web` as a remark on the browser, where the package runs too.
//!
//! `# Threads` isn't rendered: the package never runs a host's code on the
//! library's threads.

use mln_ffi_model::index::{Segment, Target};
use mln_ffi_model::schema::{Doc, ErrorDoc, ErrorKind, Overflow, Pass, Platform, Role, TypeDef, TypeKind, TypeRef};

use super::names;
use super::plan::{ArgType, Plan, Returns, Shape, TsFunction};
use crate::emit::text::{noun, platform_list, reflow};

/// `MapLibreError` of `kind`, as a `@throws` tag's text.
fn throws(kind: ErrorKind) -> String {
    format!("{{@link MapLibreError}} with kind \"{}\"", names::error_kind(kind))
}

/// The `@throws` tags of `errors`.
fn throws_tags(plan: &Plan<'_>, errors: &[ErrorDoc], scope: &[&str]) -> Vec<String> {
    errors
        .iter()
        .map(|error| format!("@throws {} {}", throws(error.kind), text_naming(plan, &error.doc, scope)))
        .collect()
}

/// A note that names the platforms where an item works.
pub(crate) fn platforms(platforms: &[Platform]) -> String {
    format!("Only on {}.", platform_list(platforms))
}

/// The `@remarks` of an item's `# Web` section, if it has one.
fn web(plan: &Plan<'_>, doc: &Doc, scope: &[&str]) -> Option<String> {
    let web = doc.sections.web.as_deref()?;
    Some(format!("@remarks In a browser, {}", lower_first(&text_naming(plan, web, scope))))
}

/// A doc comment's lines for `doc`, with `extra` paragraphs, then `tags`.
/// Its code spans that name one of `scope`, the model's names of the
/// parameters or fields in scope, take their TypeScript names.
pub(crate) fn lines(
    plan: &Plan<'_>,
    doc: &Doc,
    scope: &[&str],
    extra: &[String],
    tags: &[String],
    width: usize,
) -> Vec<String> {
    let mut paragraphs: Vec<Vec<String>> = Vec::new();
    for source in [&doc.summary, &doc.body] {
        if !source.is_empty() {
            paragraphs.extend(reflow(&text_naming(plan, source, scope), width));
        }
    }
    for source in extra {
        paragraphs.extend(reflow(source, width));
    }
    let mut tags: Vec<String> = tags.to_vec();
    tags.extend(web(plan, doc, scope));
    let tags: Vec<String> = tags.iter().flat_map(|tag| wrap(tag, width)).collect();
    if !tags.is_empty() {
        paragraphs.push(tags);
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

/// A function's doc comment: its doc, what its result is, where it works,
/// its arguments and its errors.
pub(crate) fn function(plan: &Plan<'_>, function: &TsFunction<'_>, width: usize) -> Vec<String> {
    let model = function.model;
    let params: Vec<&str> = model.params.iter().map(|param| param.name.as_str()).collect();
    let scope = params.as_slice();
    let mut extra = Vec::new();
    if function.is_command() {
        extra.push(
            "Sends the command before it returns: the promise resolves once the command finishes, or rejects \
             with its failure."
                .to_owned(),
        );
    }
    if let (Returns::Started(_), Some(owner)) = (function.returns, &model.owner) {
        let object = match &model.result {
            Some(TypeRef::Started(object)) => match &**object {
                TypeRef::Ref(id) => noun(id),
                _ => noun(owner),
            },
            _ => noun(owner),
        };
        extra.push(format!("Resolves with the {object} once it's ready."));
    }
    if function.is_abortable() {
        extra.push(
            "Aborting the signal rejects the promise with its reason and drops the value; the library's work goes \
             on."
            .to_owned(),
        );
    }
    if let Returns::Stream { stream, revoke, command, .. } = function.returns {
        extra.push(format!(
            "Returns a {{@link Stream}} of {{@link {}}} items, which ends when the library stops sending them, as \
             when another call takes its place.",
            names::pascal(&stream.item)
        ));
        if command {
            extra.push(
                "Sends the command that registers the stream before it returns: when the command fails, the stream \
                 throws its error after the items that wait."
                    .to_owned(),
            );
        }
        if let Some(reference) =
            revoke.and_then(|revoke| plan.function_of(revoke)).map(|revoke| reference(plan, revoke))
        {
            extra.push(format!(
                "Ending the stream, as a `break` out of its loop or its disposal does, calls {{@link {reference}}} \
                 unless the stream ended already."
            ));
        }
        let capacity = stream.capacity;
        extra.push(match stream.overflow {
            Overflow::DropOldest | Overflow::DropNewest => {
                let dropped = if stream.overflow == Overflow::DropOldest { "the oldest" } else { "the newest" };
                format!(
                    "At most {capacity} items wait: a full stream drops {dropped}, and counts it in \
                     {{@link Stream.dropped}}."
                )
            }
            Overflow::Fail => format!(
                "At most {capacity} items wait: a stream that would hold more throws a {{@link MapLibreError}} with \
                 kind \"stream-overflow\" once you have the items that wait, which ends it."
            ),
        });
    }
    let invalid_state = throws(ErrorKind::InvalidState);
    if model.consumes
        && let Some(owner) = &model.owner
    {
        extra.push(format!("The call consumes the {}: a later call on it throws a {invalid_state}.", noun(owner)));
    }
    if let Some(owner) = model.owner.as_deref().filter(|_| model.retires) {
        extra.push(format!(
            "A call that succeeds ends the {}: a later call on it throws a {invalid_state}. After a failure, you can \
             call it again.",
            noun(owner)
        ));
    }
    if let Some(owner) = model.owner.as_deref().filter(|_| model.thread_bound) {
        extra.push(format!(
            "The {} belongs to the first thread that calls one of its thread-bound methods, until it's released: a \
             call from another thread throws a {{@link MapLibreError}} with kind \"wrong-thread\".",
            noun(owner)
        ));
    }
    if let Some(owner) = model.owner.as_deref().filter(|_| model.role == Role::Dispose && model.result.is_some()) {
        extra.push(format!(
            "The methods that take the {} after a release take it until the teardown that this starts ends. A dispose \
             while a release or dispose is pending leaves the {0} to that teardown.",
            noun(owner)
        ));
    }
    if let Some(owner) = model.owner.as_deref().filter(|_| model.after_release) {
        extra.push(format!(
            "It takes the {} while a release or dispose of it is pending, until the teardown that it started ends.",
            noun(owner)
        ));
    }
    if let Some(platforms) = &model.platforms {
        extra.push(format!(
            "{} Elsewhere, it throws a {}.",
            self::platforms(platforms),
            throws(ErrorKind::Unsupported)
        ));
    }
    let mut tags: Vec<String> = function
        .args
        .iter()
        .filter_map(|arg| {
            let mut text: Vec<String> = match arg.ty {
                // Options and registrations document their fields
                // themselves.
                ArgType::Options(_) | ArgType::Registration(_) => Vec::new(),
                ArgType::Value(_) | ArgType::Rules(_) => arg
                    .doc
                    .iter()
                    .flat_map(|doc| [doc.summary.as_str(), doc.body.as_str()])
                    .filter(|text| !text.is_empty())
                    .map(|text| text_naming(plan, text, scope))
                    .collect(),
            };
            if arg.pass == Pass::Consumed {
                text.push(format!("The call consumes it: a later call on it throws a {invalid_state}."));
            }
            (!text.is_empty()).then(|| format!("@param {} - {}", arg.name, text.join(" ")))
        })
        .collect();
    tags.extend(throws_tags(plan, &model.errors, scope));
    tags.extend(throws_tags(plan, &model.completion_errors, scope));
    lines(plan, &model.doc, scope, &extra, &tags, width)
}

/// `text`'s words in lines of at most `width`, continued under two spaces.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut words: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        // A code span or a link stays on one line.
        match words.last_mut() {
            Some(last)
                if last.matches('`').count() % 2 == 1 || last.matches('{').count() > last.matches('}').count() =>
            {
                last.push(' ');
                last.push_str(word);
            }
            _ => words.push(word.to_owned()),
        }
    }
    for word in words {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(core::mem::take(&mut line));
            line.push_str("  ");
        } else if !line.is_empty() && !line.ends_with(' ') {
            line.push(' ');
        }
        line.push_str(&word);
    }
    if !line.trim().is_empty() {
        lines.push(line);
    }
    lines
}

/// `markdown` with its intra-doc links as `{@link}`s, and its code spans
/// and links as they are, which `TSDoc` reads as Markdown.
pub(crate) fn text(plan: &Plan<'_>, markdown: &str) -> String {
    text_naming(plan, markdown, &[])
}

/// [`text`], with each code span that names one of `scope`, the model's
/// names of the parameters or fields in scope, in its TypeScript name.
fn text_naming(plan: &Plan<'_>, markdown: &str, scope: &[&str]) -> String {
    let mut out = String::with_capacity(markdown.len());
    for segment in plan.index.segments(markdown) {
        match segment {
            Segment::Text(text) => out.push_str(&spans(text, scope)),
            Segment::Link { target: Some(target), label, .. } => out.push_str(&link(plan, target, label)),
            Segment::Link { id, target: None, label } => {
                out.push('`');
                out.push_str(label.unwrap_or(id));
                out.push('`');
            }
        }
    }
    out
}

/// `text` with each code span that names one of `scope` in its camel-case
/// name.
fn spans(text: &str, scope: &[&str]) -> String {
    let parts: Vec<&str> = text.split('`').collect();
    let mut out = String::with_capacity(text.len());
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push('`');
        }
        let span = index % 2 == 1 && index + 1 < parts.len();
        if span && scope.contains(part) {
            out.push_str(&names::camel(part));
        } else {
            out.push_str(part);
        }
    }
    out
}

/// A link to `target`, with `label` as its text if it has one.
fn link(plan: &Plan<'_>, target: Target<'_>, label: Option<&str>) -> String {
    let linked = |path: String| match label {
        Some(label) => format!("{{@link {path} | {label}}}"),
        None => format!("{{@link {path}}}"),
    };
    match target {
        Target::Type(def) => match def.kind {
            TypeKind::Registration { fields: ref registration, .. } if registration.is_empty() => {
                taker_link(plan, def, label)
            }
            TypeKind::Callback { .. } => taker_link(plan, def, label),
            _ => linked(names::pascal(&def.id)),
        },
        Target::Function(function) => match plan.function_of(function) {
            Some(ts) => linked(reference(plan, ts)),
            None => format!("`{}`", label.unwrap_or(&function.name)),
        },
        Target::Constant(constant) => linked(names::constant(&constant.id)),
        Target::Field { owner, field } => linked(format!("{}.{}", names::pascal(&owner.id), names::camel(&field.name))),
        Target::EnumValue { owner, value } => match label {
            Some(label) => format!("{{@link {} | {label}}}", names::pascal(&owner.id)),
            None => format!("`\"{}\"`", names::kebab(&value.name)),
        },
        Target::FlagConstant { owner, constant } => {
            linked(format!("{}.{}", names::pascal(&owner.id), names::constant(&constant.name)))
        }
        Target::FlagBit { owner, bit } => {
            linked(format!("{}.{}", names::pascal(&owner.id), names::constant(&bit.name)))
        }
        Target::Variant { owner, variant } => match label {
            Some(label) => format!("{{@link {} | {label}}}", names::pascal(&owner.id)),
            None => format!("`{{ kind: \"{}\" }}`", names::kebab(&variant.name)),
        },
    }
}

/// A link to the function that takes the registration or callback `def`,
/// which has no TypeScript type of its own, so that a label that would name
/// it names what it does instead: `LogCallback` is `log`.
fn taker_link(plan: &Plan<'_>, def: &TypeDef, label: Option<&str>) -> String {
    let label = match label {
        Some(label) if label.trim_matches('`') != names::pascal(&def.id) => label.to_owned(),
        _ => noun(def.id.strip_suffix("_callback").unwrap_or(&def.id)),
    };
    match plan.taker(&def.id) {
        Some(taker) => format!("{{@link {} | {label}}}", reference(plan, taker)),
        None => format!("`{label}`"),
    }
}

/// The `TSDoc` path of `function`: `Runtime.release`, `log.messages`, or
/// its class for its constructor.
pub(crate) fn reference(plan: &Plan<'_>, function: &TsFunction<'_>) -> String {
    let owner = function.model.owner.as_deref().and_then(|owner| plan.index.ty(owner).ok());
    match (function.shape, owner) {
        (Shape::Class, Some(owner)) => names::pascal(&owner.id),
        (Shape::Static | Shape::Method, Some(owner)) => format!("{}.{}", names::pascal(&owner.id), function.name),
        _ => format!("{}.{}", names::module(&function.model.module), function.name),
    }
}

/// `text` with its first letter in upper case, as a sentence starts.
pub(crate) fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// `text` with its first letter in lower case, unless its first word is a
/// name, as `WebGL` is.
fn lower_first(text: &str) -> String {
    let word = text.split_whitespace().next().unwrap_or_default();
    if word.chars().skip(1).any(char::is_uppercase) {
        return text.to_owned();
    }
    let mut chars = text.chars();
    chars.next().map(|first| first.to_lowercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_wrap_under_two_spaces_and_keep_links_whole() {
        assert_eq!(
            wrap("@throws {@link MapLibreError} with kind \"busy\" when the frame is held.", 30),
            ["@throws {@link MapLibreError}", "  with kind \"busy\" when the", "  frame is held."]
        );
        assert_eq!(lower_first("A request fails."), "a request fails.");
        assert_eq!(lower_first("WebGL draws."), "WebGL draws.");
        assert_eq!(platforms(&[Platform::Macos, Platform::Ios]), "Only on macOS and iOS.");
    }

    #[test]
    fn code_spans_that_name_a_parameter_take_its_typescript_name() {
        let cases = [
            ("Moves `source_id` before `before_layer_id`.", "Moves `sourceId` before `beforeLayerId`."),
            (
                "Leaves `other_name` and `source_id.x` as they are.",
                "Leaves `other_name` and `source_id.x` as they are.",
            ),
            ("An unclosed `source_id", "An unclosed `source_id"),
        ];
        for (text, expected) in cases {
            assert_eq!(spans(text, &["source_id", "before_layer_id"]), expected, "{text}");
        }
    }
}
