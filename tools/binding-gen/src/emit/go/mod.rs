//! The Go emitter: from the model alone, the Go binding's generated
//! sources, a `<module>_gen.go` for each module of the model and
//! `errors_gen.go`, and its public API dump, `api.txt`.
//!
//! The sources belong to package `mln` beside bindings/go/mln's handwritten
//! runtime: the arena that holds a call's C memory, completions, streams,
//! user data and the registry of objects. They call the C API through cgo,
//! each C name from the model's C projection and each C form from the
//! shared C ABI (`super::c_abi`). Go hides the library's threads:
//!
//! | Model | Go |
//! |---|---|
//! | enum | a defined `uint32` and a constant per value, with `String` |
//! | flags | a defined `uint32` or `uint64` and a constant per bit and named set |
//! | record, options | a struct; an optional field is a pointer, or the value's own nil |
//! | union | a sealed interface, which each variant's type implements |
//! | newtype | a defined type |
//! | object | a pointer to a struct of its handle, which a cleanup releases once it's unreachable |
//! | error kind | an `Err` value, which `errors.Is` matches |
//! | completion | a method that blocks until it completes, or its context is done |
//! | started object | `*Started[T]`: the object, and the wait until it's ready |
//! | stream callback | `*Stream[T]` of its items, which the function returns |
//! | synchronous callback | a func field of its registration, beside its rules |
//! | wake | `chan<- struct{}`, which each wake signals without blocking |
//! | text, JSON, bytes | `string`, `json.RawMessage`, `[]byte`, copied across |
//!
//! A function or type that has no Go form yet is left out, and `api.txt`
//! lists it with the reason.

mod code;
mod convert;
mod docs;
mod functions;
mod names;
mod types;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::c;
use mln_ffi_model::index::Index as Model;
use mln_ffi_model::schema::{Api, ErrorKind, Function, Role, TypeKind, TypeRef};

use self::code::{align, imports};
use self::docs::Links;
use super::c_abi;
use crate::Output;

/// The committed public API dump, relative to the repository.
pub const API_DUMP: &str = "bindings/go/api.txt";

/// The handwritten runtime's directory, relative to the repository, whose
/// exported declarations the API dump lists first.
pub const RUNTIME_DIR: &str = "bindings/go/mln";

/// The names that the handwritten runtime declares, which no generated
/// declaration can take.
const RUNTIME_NAMES: &[&str] = &[
    "Error",
    "Started",
    "Stream",
    "WebObject",
    "ErrStreamOverflow",
    "arena",
    "call",
    "mustCall",
    "readText",
    "objects",
    "completion",
    "newCompletion",
    "newStream",
    "statusError",
    "statusOf",
];

/// A declaration of the generated source, and its lines in the API dump.
#[derive(Default)]
pub(crate) struct Item {
    pub(crate) source: String,
    pub(crate) dump: Vec<String>,
}

/// The generated sources, `<module>_gen.go` and `errors_gen.go`, and the
/// API dump, `api.txt`, which lists the exported declarations of
/// `runtime`, the handwritten runtime's files by name, first.
///
/// # Errors
///
/// When the model holds a name that Go can't declare where it must, such as
/// two items of one Go name.
pub fn emit(api: &Api, runtime: &[(String, String)]) -> Result<Vec<Output>, String> {
    let (sources, dump) = render(api, runtime)?;
    let mut outputs: Vec<Output> =
        sources.into_iter().map(|(path, contents)| Output { path: PathBuf::from(path), contents }).collect();
    outputs.push(Output { path: PathBuf::from("api.txt"), contents: dump });
    Ok(outputs)
}

/// The committed public API dump, bindings/go/api.txt.
///
/// # Errors
///
/// As [`emit`].
pub fn api_dump(api: &Api, runtime: &[(String, String)]) -> Result<Output, String> {
    let (_, dump) = render(api, runtime)?;
    Ok(Output { path: PathBuf::from(API_DUMP), contents: dump })
}

type Sources = Vec<(String, String)>;

fn render(api: &Api, runtime: &[(String, String)]) -> Result<(Sources, String), String> {
    let model = Model::new(api);
    let mut emitter = Emitter::new(&model);
    emitter.plan()?;
    let mut sources = Vec::new();
    let mut dump = String::from(DUMP_HEADER);
    for (name, source) in runtime {
        let lines = runtime_api(source);
        if lines.is_empty() {
            continue;
        }
        let _ = writeln!(dump, "\n// {name}\n");
        for line in lines {
            dump.push_str(&line);
            dump.push('\n');
        }
    }
    let (errors, errors_dump) = errors();
    sources.push(("errors_gen.go".to_owned(), errors));
    let _ = writeln!(dump, "\n// errors_gen.go\n");
    dump.push_str(&errors_dump);
    for module in &api.modules {
        let (source, module_dump) = emitter.file(&module.name)?;
        let file = format!("{}_gen.go", module.name);
        if !module_dump.is_empty() {
            let _ = writeln!(dump, "\n// {file}\n");
            dump.push_str(&module_dump);
        }
        sources.push((file, source));
    }
    if !emitter.skipped.is_empty() {
        dump.push_str("\n// Left out: the model's items that this binding has no form for yet, and why.\n");
        for (id, reason) in &emitter.skipped {
            let _ = writeln!(dump, "// {id}: {reason}");
        }
    }
    Ok((sources, dump))
}

pub(crate) struct Emitter<'m, 'a> {
    pub(crate) model: &'m Model<'a>,
    pub(crate) links: Links,
    /// The functions that the binding leaves out, by id, with why.
    pub(crate) skipped: BTreeMap<String, String>,
    /// The records, options and unions that the binding encodes to C.
    pub(crate) encoded: BTreeSet<String>,
    /// The records, options and unions that the binding decodes from C.
    pub(crate) decoded: BTreeSet<String>,
}

impl<'m, 'a> Emitter<'m, 'a> {
    fn new(model: &'m Model<'a>) -> Self {
        Self {
            model,
            links: Links::default(),
            skipped: BTreeMap::new(),
            encoded: BTreeSet::new(),
            decoded: BTreeSet::new(),
        }
    }

    pub(crate) fn api(&self) -> &'a Api {
        self.model.api
    }

    /// Names every function and variant, checks that no two declarations
    /// share a name, finds what the binding encodes and decodes, and what it
    /// leaves out.
    fn plan(&mut self) -> Result<(), String> {
        for function in &self.api().functions {
            let name = self.function_name(function);
            let link = match (&function.owner, function.role) {
                (Some(owner), role) if role != Role::Constructor => format!("{}.{name}", names::pascal(owner)),
                _ => name,
            };
            for param in &function.params {
                let TypeRef::Ref(id) = &param.ty else { continue };
                if let TypeKind::Registration { callback, .. } = &self.model.ty(id)?.kind
                    && matches!(self.model.ty(callback)?.kind, TypeKind::Callback { stream: Some(_), .. })
                {
                    self.links.streams.insert(callback.clone(), link.clone());
                }
            }
            self.links.functions.insert(function.id.clone(), link);
        }
        for def in &self.api().types {
            if let TypeKind::Union { variants, .. } = &def.kind {
                for variant in variants {
                    let name = self.variant_type(def, variant)?;
                    self.links.variants.insert(format!("{}.{}", def.id, variant.name), name);
                }
            }
        }
        self.check_names()?;
        let mut encoded = BTreeSet::new();
        let mut decoded = BTreeSet::new();
        for function in &self.api().functions {
            for param in &function.params {
                self.walk(&param.ty, &mut encoded);
            }
            if let Some(result) = &function.result {
                self.walk(result, &mut decoded);
            }
        }
        for def in &self.api().types {
            match &def.kind {
                TypeKind::Callback { params, returns, stream, .. } => {
                    for param in params {
                        self.walk(&param.ty, &mut decoded);
                    }
                    // C flattens a stream's item into the callback's
                    // parameters, which the trampoline decodes.
                    if let Some(stream) = stream
                        && let Ok(item) = self.model.ty(&stream.item)
                        && !c_abi::flattened_only(self.model, item)
                    {
                        self.walk(&TypeRef::Ref(stream.item.clone()), &mut decoded);
                    }
                    if let Some(returns) = returns {
                        self.walk(returns, &mut encoded);
                    }
                }
                TypeKind::Registration { fields, .. } => {
                    for field in fields {
                        self.walk(&field.ty, &mut encoded);
                    }
                }
                _ => {}
            }
        }
        self.encoded = encoded;
        self.decoded = decoded;
        for function in &self.api().functions {
            if let Err(error) = self.function(function, None) {
                self.skipped.insert(function.id.clone(), error);
            }
        }
        Ok(())
    }

    /// Adds the records, options, unions and registrations that a value of
    /// `ty` holds to `found`.
    fn walk(&self, ty: &TypeRef, found: &mut BTreeSet<String>) {
        match ty {
            TypeRef::List(inner) | TypeRef::Optional(inner) | TypeRef::Completion(Some(inner)) => {
                self.walk(inner, found);
            }
            TypeRef::Ref(id) => {
                let Ok(def) = self.model.ty(id) else { return };
                match &def.kind {
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                        if found.insert(id.clone()) {
                            for field in fields {
                                self.walk(&field.ty, found);
                            }
                        }
                    }
                    TypeKind::Registration { fields, callback, .. } => {
                        if found.insert(id.clone()) {
                            for field in fields {
                                self.walk(&field.ty, found);
                            }
                            if let Ok(TypeKind::Callback { rules: Some(rules), .. }) =
                                self.model.ty(callback).map(|def| &def.kind)
                            {
                                self.walk(&TypeRef::Ref(rules.clone()), found);
                            }
                        }
                    }
                    TypeKind::Union { variants, .. } if found.insert(id.clone()) => {
                        for payload in variants.iter().filter_map(|variant| variant.payload.as_ref()) {
                            self.walk(payload, found);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// The Go name of `function`: a method's own, a constructor's
    /// `New<Type>` or `<Name><Type>`, and a free function's with its
    /// module's first. A getter's `get_` is left out, and a function that
    /// returns a stream is named for it.
    pub(crate) fn function_name(&self, function: &Function) -> String {
        let base = function.stream_name.as_deref().unwrap_or(&function.name);
        let siblings = |name: &str| {
            self.api().functions.iter().any(|other| {
                other.id != function.id
                    && other.owner == function.owner
                    && (function.owner.is_some() || other.module == function.module)
                    && other.name == name
            })
        };
        let base = match base.strip_prefix("get_") {
            Some(rest) if !siblings(rest) && !rest.is_empty() => rest,
            _ => base,
        };
        match (&function.owner, function.role) {
            (Some(owner), Role::Constructor) => {
                if matches!(function.name.as_str(), "create" | "new") {
                    format!("New{}", names::pascal(owner))
                } else {
                    format!("{}{}", names::pascal(base), names::pascal(owner))
                }
            }
            (Some(_), _) => names::pascal(base),
            (None, _) => format!("{}{}", names::pascal(&function.module), names::pascal(base)),
        }
    }

    /// The type of `union`'s `variant`: its payload, a record that no
    /// other variant carries, or `<Union><Variant>`.
    pub(crate) fn variant_type(
        &self,
        union: &mln_ffi_model::schema::TypeDef,
        variant: &mln_ffi_model::schema::Variant,
    ) -> Result<String, String> {
        let TypeKind::Union { variants, .. } = &union.kind else {
            return Err(format!("`{}` isn't a union", union.id));
        };
        if let Some(TypeRef::Ref(id)) = &variant.payload {
            let shared = variants.iter().filter(|other| other.payload == variant.payload).count() > 1;
            if matches!(self.model.ty(id)?.kind, TypeKind::Record { .. }) && !shared {
                return Ok(names::pascal(id));
            }
        }
        Ok(format!("{}{}", names::pascal(&union.id), names::pascal(&variant.name)))
    }

    /// Fails when two package-level declarations take one Go name.
    fn check_names(&self) -> Result<(), String> {
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        let mut declare = |name: String, what: String| -> Result<(), String> {
            if RUNTIME_NAMES.contains(&name.as_str()) {
                return Err(format!("{what} takes the Go name `{name}`, which the runtime declares"));
            }
            if let Some(other) = seen.insert(name.clone(), what.clone()) {
                return Err(format!("{what} and {other} both take the Go name `{name}`"));
            }
            Ok(())
        };
        for def in &self.api().types {
            if matches!(def.kind, TypeKind::Callback { stream: Some(_), .. }) {
                continue;
            }
            declare(names::pascal(&def.id), format!("type `{}`", def.id))?;
            match &def.kind {
                TypeKind::Enum { values, .. } => {
                    for value in values {
                        declare(
                            format!("{}{}", names::pascal(&def.id), names::pascal(&value.name)),
                            format!("`{}.{}`", def.id, value.name),
                        )?;
                    }
                }
                TypeKind::Flags { of: None, bits, constants, .. } => {
                    for name in bits.iter().map(|bit| &bit.name).chain(constants.iter().map(|constant| &constant.name))
                    {
                        declare(
                            format!("{}{}", names::pascal(&def.id), names::pascal(name)),
                            format!("`{}.{name}`", def.id),
                        )?;
                    }
                }
                TypeKind::Flags { of: Some(of), constants, .. } => {
                    if let Ok(TypeKind::Enum { values, .. }) = self.model.ty(of).map(|def| &def.kind) {
                        for name in values.iter().map(|value| &value.name).chain(constants.iter().map(|c| &c.name)) {
                            declare(
                                format!("{}{}", names::pascal(&def.id), names::pascal(name)),
                                format!("`{}.{name}`", def.id),
                            )?;
                        }
                    }
                }
                TypeKind::Union { variants, .. } => {
                    for variant in variants {
                        let name = self.variant_type(def, variant)?;
                        // A variant that carries a record is the record's
                        // type, which the record declares.
                        let record = matches!(&variant.payload, Some(TypeRef::Ref(id)) if name == names::pascal(id));
                        if !record {
                            declare(name, format!("`{}.{}`", def.id, variant.name))?;
                        }
                    }
                }
                _ => {}
            }
        }
        for constant in &self.api().constants {
            declare(names::pascal(&constant.id), format!("constant `{}`", constant.id))?;
        }
        for function in &self.api().functions {
            if function.owner.is_none() || function.role == Role::Constructor {
                declare(self.function_name(function), format!("function `{}`", function.id))?;
            }
        }
        for kind in ErrorKind::ALL.iter().map(|(_, kind)| *kind) {
            declare(docs::error_name(kind), format!("error kind `{kind:?}`"))?;
        }
        Ok(())
    }

    /// The source of `module`'s file and its part of the API dump.
    fn file(&self, module: &str) -> Result<(String, String), String> {
        let mut items: Vec<Item> = Vec::new();
        for constant in self.api().constants.iter().filter(|constant| constant.module == module) {
            items.push(self.constant(constant));
        }
        for def in self.api().types.iter().filter(|def| def.module == module) {
            items.extend(self.ty(def)?);
        }
        let free: Vec<&Function> = self
            .api()
            .functions
            .iter()
            .filter(|function| function.module == module && function.owner.is_none())
            .filter(|function| !self.skipped.contains_key(&function.id))
            .collect();
        for function in free {
            items.push(self.function(function, None)?);
        }
        let mut code = String::new();
        let mut dump = String::new();
        for item in items {
            if item.source.is_empty() {
                continue;
            }
            code.push('\n');
            code.push_str(&item.source);
            for line in item.dump {
                dump.push_str(&line);
                dump.push('\n');
            }
        }
        let code = align(&code);
        Ok((file(&code), dump))
    }
}

/// A generated file of `code`, with its preamble of the C API and the
/// trampolines that it takes the address of, and its imports.
fn file(code: &str) -> String {
    let mut out = String::from(HEADER);
    let mut externs: BTreeSet<String> = BTreeSet::new();
    for line in code.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("// extern ") {
            externs.insert(rest.to_owned());
        }
    }
    out.push_str("/*\n#include \"capi.h\"\n");
    if !externs.is_empty() {
        out.push('\n');
        for declaration in &externs {
            out.push_str(declaration);
            out.push('\n');
        }
    }
    out.push_str("*/\nimport \"C\"\n");
    let imports = imports(code);
    if !imports.is_empty() {
        out.push('\n');
        out.push_str(&imports);
    }
    // The markers of the declarations that the preamble holds.
    for line in code.lines() {
        if line.trim_start().starts_with("// extern ") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// `errors_gen.go`: an `Err` value for each failing status of the C API
/// (`c::Status`), and `statusError` and `statusOf` between the two, and its
/// part of the API dump.
fn errors() -> (String, String) {
    let failing = || c::Status::ALL.into_iter().filter(|status| *status != c::Status::Ok);
    let mut code = String::from(
        "\n// The kinds of failure, one for each failing status of the C API, which\n// errors.Is matches an [Error] \
         against.\nvar (\n",
    );
    let mut dump = String::new();
    for (index, status) in failing().enumerate() {
        let name = format!("Err{}", status.name());
        let summary = status.summary();
        let mut lower = summary.to_owned();
        if let Some(first) = lower.get(..1) {
            lower.replace_range(..1, &first.to_ascii_lowercase());
        }
        let mut doc = format!("{name} means {lower}");
        let base = match status {
            c::Status::Error(ErrorKind::Unsupported) => {
                doc.push_str(" errors.Is matches it against [errors.ErrUnsupported] too.");
                ", base: errors.ErrUnsupported"
            }
            c::Status::Error(ErrorKind::Failed) => {
                doc.push_str(" A status that this binding doesn't know is this failure too.");
                ""
            }
            _ => "",
        };
        if index > 0 {
            code.push('\n');
        }
        for paragraph in crate::emit::text::reflow(&doc, 76) {
            for line in paragraph {
                let _ = writeln!(code, "\t// {line}");
            }
        }
        let text = crate::emit::text::words(&mln_ffi_model::naming::snake(status.name()));
        let _ = writeln!(code, "\t{name} error = &errorKind{{text: \"{text}\"{base}}}");
        let _ = writeln!(dump, "var {name} error");
    }
    code.push_str(")\n\n// statusError returns the failure of a failing status, with message, or nil\n// for MLN_STATUS_OK.\nfunc statusError(status C.mln_status, message string) error {\n\tvar kind error\n\tswitch status {\n\tcase C.MLN_STATUS_OK:\n\t\treturn nil\n");
    for status in failing() {
        let _ = writeln!(code, "\tcase C.{}:\n\t\tkind = Err{}", status.constant(), status.name());
    }
    code.push_str("\tdefault:\n\t\tkind = ErrFailed\n\t}\n\treturn &Error{Kind: kind, Message: message}\n}\n\n// statusOf returns the status of err's kind of failure, ErrFailed's for an\n// error of no kind, or MLN_STATUS_OK for nil.\nfunc statusOf(err error) C.mln_status {\n\tswitch {\n\tcase err == nil:\n\t\treturn C.MLN_STATUS_OK\n");
    for status in failing() {
        let _ = writeln!(code, "\tcase errors.Is(err, Err{}):\n\t\treturn C.{}", status.name(), status.constant());
    }
    code.push_str("\t}\n\treturn C.MLN_STATUS_NATIVE_ERROR\n}\n");
    let mut out = String::from(HEADER);
    out.push_str("// #include \"capi.h\"\nimport \"C\"\n\nimport \"errors\"\n");
    out.push_str(&code);
    (out, dump)
}

/// The exported declarations of a handwritten Go file, without their bodies
/// or docs: each exported function's and method's signature, and each
/// exported type with its exported fields and methods' signatures.
fn runtime_api(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        if line.starts_with("func ") {
            let head = line.trim_end_matches('{').trim_end();
            let name = function_head_name(head);
            if name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && receiver_exported(head) {
                out.push(head.to_owned());
            }
        } else if let Some(rest) = line.strip_prefix("type ") {
            if !rest.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                continue;
            }
            if rest.ends_with('{') {
                out.push(line.to_owned());
                for field in lines.by_ref() {
                    if field == "}" {
                        break;
                    }
                    let trimmed = field.trim();
                    if trimmed.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                        out.push(format!("\t{}", trimmed.split_whitespace().collect::<Vec<_>>().join(" ")));
                    }
                }
                out.push("}".to_owned());
            } else {
                out.push(line.to_owned());
            }
        } else if let Some(rest) = line.strip_prefix("var ").or_else(|| line.strip_prefix("const "))
            && rest.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        {
            let declaration: String = line.split(" = ").next().unwrap_or(line).to_owned();
            out.push(declaration);
        }
    }
    out
}

/// The name of the function or method that `head` declares.
fn function_head_name(head: &str) -> &str {
    let rest = head.trim_start_matches("func ");
    let rest = if rest.starts_with('(') { rest.split_once(") ").map_or(rest, |(_, rest)| rest) } else { rest };
    rest.split(['(', '[']).next().unwrap_or_default()
}

/// Whether the method that `head` declares has an exported receiver type,
/// or `head` declares a function.
fn receiver_exported(head: &str) -> bool {
    let rest = head.trim_start_matches("func ");
    let Some(receiver) = rest.strip_prefix('(') else { return true };
    let ty = receiver.split(')').next().unwrap_or_default().split_whitespace().last().unwrap_or_default();
    ty.trim_start_matches('*').chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

const HEADER: &str = "// Code generated by binding-gen emit go from mln-rs's binding model. DO NOT EDIT.

package mln

";

const DUMP_HEADER: &str = "// The public API of the Go binding, package mln, from `binding-gen emit go`:
// the exported declarations of its handwritten runtime and of its generated
// sources, without their bodies.
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot;

    /// What the emitter writes for every kind of item, as the snapshot in
    /// tests/fixtures/surface/go has it.
    #[test]
    #[cfg_attr(
        any(target_os = "android", target_env = "ohos"),
        ignore = "reads the fixtures, which the device's copy of this package lacks"
    )]
    fn the_fixture_surface_emits_its_snapshot() {
        let outputs: Vec<(PathBuf, String)> = emit(&snapshot::surface(), &snapshot::go_runtime())
            .unwrap()
            .into_iter()
            .map(|output| (output.path, output.contents))
            .collect();
        snapshot::check_dir(&snapshot::fixtures().join("surface/go"), &outputs);
    }

    #[test]
    fn the_runtime_dump_lists_exported_declarations_without_bodies() {
        let source = "package mln\n\n// Doc.\ntype Stream[T any] struct {\n\tcore *core[T]\n\tName string\n}\n\nfunc \
                      (s *Stream[T]) Next(ctx context.Context) (T, error) {\n\treturn s.next(ctx)\n}\n\nfunc (s \
                      *Stream[T]) next() {}\n\nfunc (c *core[T]) Push() {}\n\nfunc helper() {}\n\nvar ErrX error = \
                      &errorKind{}\n\ntype hidden int\n\ntype WebObject uint32\n";
        assert_eq!(
            runtime_api(source),
            [
                "type Stream[T any] struct {",
                "\tName string",
                "}",
                "func (s *Stream[T]) Next(ctx context.Context) (T, error)",
                "var ErrX error",
                "type WebObject uint32",
            ]
        );
    }
}
