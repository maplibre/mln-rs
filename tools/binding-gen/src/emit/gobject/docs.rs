//! gtk-doc comment blocks, with introspection annotations, as gi-docgen
//! reads them: the model's Markdown, with intra-doc links as gi-docgen's
//! links to the `GObject` names of their targets, such as
//! `[class@MapLibre.Runtime]`, and enum values and constants as `%NAME`.
//!
//! `# Threads` and `# Web` aren't rendered: the binding delivers on the
//! host's main context, and doesn't run in a browser.

use std::fmt::Write as _;

use mln_ffi_model::index::{Segment, Target};
use mln_ffi_model::naming::upper;
use mln_ffi_model::schema::{Doc, ErrorDoc, ErrorKind, TypeKind};

use super::names::{self, CONSTANT_PREFIX, NAMESPACE};
use super::plan::{GFunction, Plan, Returns, Shape};
use crate::emit::text::{platform_list, reflow};

/// The longest line of the header, which its comments wrap within.
const WIDTH: usize = 80;

/// A line of a block's head: a parameter, a field or an enum's value, with
/// its annotations and text.
pub(crate) struct Tag {
    pub(crate) name: String,
    pub(crate) annotations: Vec<String>,
    pub(crate) text: String,
}

impl Tag {
    pub(crate) fn new(name: impl Into<String>, annotations: &[&str], text: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            annotations: annotations.iter().map(|&annotation| annotation.to_owned()).collect(),
            text: text.into(),
        }
    }

    /// A tag of the annotations `annotations`.
    pub(crate) fn owned(name: impl Into<String>, annotations: Vec<String>, text: impl Into<String>) -> Self {
        Self { name: name.into(), annotations, text: text.into() }
    }
}

/// A gtk-doc comment block of `symbol`, with `annotations` of its own, its
/// `tags`, the paragraphs of `body` and the text of its `Returns:` tag.
pub(crate) fn block(
    symbol: &str,
    annotations: &[String],
    tags: &[Tag],
    body: &[String],
    returns: Option<&Tag>,
) -> String {
    let mut lines = vec!["/**".to_owned()];
    let head =
        if annotations.is_empty() { format!("{symbol}:") } else { format!("{symbol}: {}", annotations.join(" ")) };
    lines.push(format!(" * {head}"));
    for tag in tags {
        lines.extend(tag_lines(&format!("@{}", tag.name), tag));
    }
    for paragraph in body {
        lines.push(" *".to_owned());
        for paragraph in reflow(&commented(paragraph), WIDTH - 3) {
            lines.extend(paragraph.into_iter().map(|line| format!(" * {line}")));
        }
    }
    if let Some(returns) = returns {
        lines.push(" *".to_owned());
        lines.extend(tag_lines("Returns", returns));
    }
    lines.push(" */".to_owned());
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// The lines of a tag: `@name: (annotations): text`, wrapped under it.
fn tag_lines(name: &str, tag: &Tag) -> Vec<String> {
    let mut head = format!("{name}:");
    for annotation in &tag.annotations {
        head.push(' ');
        head.push_str(annotation);
    }
    if !tag.annotations.is_empty() {
        head.push(':');
    }
    let text = format!("{head} {}", commented(tag.text.trim()));
    let mut lines = Vec::new();
    for (index, line) in reflow(&text, WIDTH - 5).into_iter().flatten().enumerate() {
        lines.push(if index == 0 { format!(" * {line}") } else { format!(" *   {line}") });
    }
    lines
}

/// The paragraphs of `doc`: its summary and its body.
pub(crate) fn paragraphs(plan: &Plan<'_>, doc: &Doc) -> Vec<String> {
    [&doc.summary, &doc.body].into_iter().filter(|text| !text.is_empty()).map(|source| text(plan, source)).collect()
}

/// `doc`'s summary and body as one line of text, for a tag.
pub(crate) fn inline(plan: &Plan<'_>, doc: &Doc) -> String {
    paragraphs(plan, doc).join(" ")
}

/// The paragraphs that say how a call fails: each of `errors` as the code
/// that it sets `@error` to, and when.
pub(crate) fn errors(plan: &Plan<'_>, errors: &[&ErrorDoc]) -> Vec<String> {
    if errors.is_empty() {
        return Vec::new();
    }
    let mut items = String::new();
    for error in errors {
        let _ = writeln!(items, "- %{} {}", error_code(error.kind), text(plan, &error.doc));
    }
    vec!["It sets @error to:".to_owned(), items]
}

/// The constant of `kind`'s code in `MAPLIBRE_ERROR`.
pub(crate) fn error_code(kind: ErrorKind) -> String {
    let name = ErrorKind::ALL.iter().find(|(_, known)| *known == kind).map_or("", |(name, _)| name);
    format!("{CONSTANT_PREFIX}_ERROR_{}", upper(name))
}

/// The note on a function or variant that works only on some platforms.
pub(crate) fn platforms(platforms: &[mln_ffi_model::schema::Platform]) -> String {
    format!("Only on {}. Elsewhere, it fails with %{}.", platform_list(platforms), error_code(ErrorKind::Unsupported))
}

/// Doc text `source`, with its intra-doc links rendered.
pub(crate) fn text(plan: &Plan<'_>, source: &str) -> String {
    let mut out = String::new();
    for segment in plan.index.segments(source) {
        match segment {
            Segment::Text(text) => out.push_str(text),
            Segment::Link { id, target, label } => {
                let link = target.and_then(|target| link(plan, target));
                match (link, label) {
                    (Some(link), Some(label)) => {
                        let _ = write!(out, "{label} ({link})");
                    }
                    (Some(link), None) => out.push_str(&link),
                    (None, Some(label)) => out.push_str(label),
                    (None, None) => {
                        let _ = write!(out, "`{}`", id.rsplit(['.', ':']).next().unwrap_or(id));
                    }
                }
            }
        }
    }
    out
}

/// The gi-docgen link to `target`, or `None` when the binding has no
/// declaration of it.
fn link(plan: &Plan<'_>, target: Target<'_>) -> Option<String> {
    Some(match target {
        Target::Type(def) => match &def.kind {
            TypeKind::Callback { stream: Some(stream), .. } => {
                plan.stream_class(&stream.item)?;
                format!("[class@{NAMESPACE}.{}Stream]", names::pascal(&stream.item))
            }
            _ => type_link(plan, &def.id)?,
        },
        Target::Function(function) => function_link(plan, plan.function_of(&function.id)?),
        Target::Constant(constant) => format!("[const@{NAMESPACE}.{}]", upper(&constant.id)),
        Target::Field { owner, field } => {
            let ty = plan.ty(&owner.id)?;
            match ty.shape {
                Shape::Options => {
                    format!("[property@{NAMESPACE}.{}:{}]", names::pascal(&owner.id), names::kebab(&field.name))
                }
                Shape::Record => {
                    format!("[method@{NAMESPACE}.{}.get_{}]", names::pascal(&owner.id), field.name)
                }
                _ => format!("`{}.{}`", names::type_name(&owner.id), field.name),
            }
        }
        Target::EnumValue { owner, value } => {
            plan.ty(&owner.id)?;
            format!("%{}", names::constant(&owner.id, &value.name))
        }
        Target::FlagConstant { owner, constant } => {
            plan.ty(&owner.id)?;
            format!("%{}", names::constant(&owner.id, &constant.name))
        }
        Target::FlagBit { owner, bit } => {
            plan.ty(&owner.id)?;
            format!("%{}", names::constant(&owner.id, &bit.name))
        }
        Target::Variant { owner, variant } => {
            plan.ty(&owner.id)?;
            format!("[ctor@{NAMESPACE}.{}.new_{}]", names::pascal(&owner.id), variant.name)
        }
    })
}

/// The gi-docgen link to the declared type `id`.
pub(crate) fn type_link(plan: &Plan<'_>, id: &str) -> Option<String> {
    let kind = match plan.ty(id)?.shape {
        Shape::Class | Shape::Options => "class",
        Shape::Plain | Shape::Record | Shape::Union => "struct",
        Shape::Enum => "enum",
        Shape::Flags => "flags",
    };
    Some(format!("[{kind}@{NAMESPACE}.{}]", names::pascal(id)))
}

/// The gi-docgen link to `function`: its `_async` for a completion's.
pub(crate) fn function_link(plan: &Plan<'_>, function: &GFunction<'_>) -> String {
    let symbol = if function.is_async() { format!("{}_async", function.symbol) } else { function.symbol.clone() };
    if let Some(owner) = &function.model.owner {
        let name = symbol.strip_prefix(&format!("{}_", names::symbol(owner))).unwrap_or(&symbol);
        let kind = if function.model.role == mln_ffi_model::schema::Role::Constructor { "ctor" } else { "method" };
        return format!("[{kind}@{NAMESPACE}.{}.{name}]", names::pascal(owner));
    }
    // A free function whose name begins with a type's prefix is that
    // type's function in introspection.
    let owner = plan
        .types
        .iter()
        .filter(|ty| symbol.starts_with(&format!("{}_", names::symbol(&ty.def.id))))
        .max_by_key(|ty| ty.def.id.len());
    match owner {
        Some(owner) => {
            let name = &symbol[names::symbol(&owner.def.id).len() + 1..];
            format!("[type_func@{NAMESPACE}.{}.{name}]", names::pascal(&owner.def.id))
        }
        None => format!("[func@{NAMESPACE}.{}]", &symbol[names::SYMBOL_PREFIX.len() + 1..]),
    }
}

/// The paragraphs that a stream-returning function adds to its doc.
pub(crate) fn stream(plan: &Plan<'_>, function: &GFunction<'_>) -> Vec<String> {
    let Returns::Stream { stream, revoke, command, .. } = function.returns else { return Vec::new() };
    let class = format!("[class@{NAMESPACE}.{}Stream]", names::pascal(&stream.item));
    let mut out = vec![format!(
        "Returns a {class}, which emits [signal@{NAMESPACE}.{}Stream::item] for each item, in order, on the main \
         context that was thread-default where you called it, and [signal@{NAMESPACE}.Stream::closed] once the \
         library stops sending them, as when another call takes its place.",
        names::pascal(&stream.item)
    )];
    if command {
        out.push(
            "Sends the command that registers the stream before it returns: when the command fails, the stream \
             closes with its error after the items that wait."
                .to_owned(),
        );
    }
    let ends = match revoke.and_then(|revoke| plan.function_of(&revoke.id)) {
        Some(revoke) => format!(", and calls {} unless the stream closed already", function_link(plan, revoke)),
        None => String::new(),
    };
    out.push(format!(
        "[method@{NAMESPACE}.Stream.close], or dropping the stream's last reference, ends it too{ends}: no signal \
         follows."
    ));
    let capacity = stream.capacity;
    out.push(match stream.overflow {
        mln_ffi_model::schema::Overflow::DropOldest | mln_ffi_model::schema::Overflow::DropNewest => {
            let dropped = if stream.overflow == mln_ffi_model::schema::Overflow::DropOldest {
                "the oldest"
            } else {
                "the newest"
            };
            format!(
                "At most {capacity} items wait: a full stream drops {dropped}, and counts it in \
                 [property@{NAMESPACE}.Stream:dropped]."
            )
        }
        mln_ffi_model::schema::Overflow::Fail => format!(
            "At most {capacity} items wait: a stream that would hold more closes with \
             %{CONSTANT_PREFIX}_ERROR_STREAM_OVERFLOW once the items that wait are emitted."
        ),
    });
    out
}

/// The text of a value that names `id`'s type in prose, such as "runtime".
pub(crate) fn noun(id: &str) -> String {
    crate::emit::text::noun(id)
}

/// `text` as a block comment can hold it: a code span that would open or
/// close the comment, as a URL glob does, becomes HTML code whose `*` is an
/// entity, which gi-docgen renders as the same text.
fn commented(text: &str) -> String {
    if !text.contains("/*") && !text.contains("*/") {
        return text.to_owned();
    }
    let mut out = String::new();
    for (index, part) in text.split('`').enumerate() {
        if index % 2 == 1 && (part.contains("/*") || part.contains("*/")) {
            out.push_str("<code>");
            out.push_str(&part.replace('*', "&ast;"));
            out.push_str("</code>");
        } else if index % 2 == 1 {
            out.push('`');
            out.push_str(part);
            out.push('`');
        } else {
            out.push_str(&part.replace("/*", "/&ast;").replace("*/", "&ast;/"));
        }
    }
    out
}
