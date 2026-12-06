//! The Dart emitter: from the model alone, the Dart binding's generated
//! libraries, which its build writes to `lib/src/generated`, and its public
//! API dump, `api.txt`.
//!
//! - `ffi.dart` declares the C API as `dart:ffi` calls it, from the shared
//!   C ABI (`super::c_abi`) alone.
//! - `status.dart` holds an exception class for each failing status.
//! - `api.dart` is the binding's surface, which hides the library's threads:
//!   each call runs on the calling isolate, and what the library delivers
//!   later reaches it through the isolate's delivery queue, which the
//!   handwritten runtime (`bindings/dart/lib/src/runtime`) dispatches.
//!
//! | Model | Dart |
//! |---|---|
//! | enum | `extension type` of its integer, with a constant for each value, open to values it doesn't name |
//! | flags | `extension type` of its bits, with a constant for each bit and named set |
//! | newtype | `extension type` of its value |
//! | record | `final class` of final fields, compared by value |
//! | options parameter | the options' fields as named parameters, each with its default |
//! | options elsewhere | `final class` like a record, whose fields have the same defaults |
//! | union | `sealed class`, which a record payload that no other variant carries implements, and a class for each other variant |
//! | object | `final class` that a native finalizer disposes of, with `release` and `dispose` |
//! | text, JSON, bytes | `String`, the decoded JSON value, `List<int>` |
//! | list, optional | `List<T>`, `T?` |
//! | error kind | `ErrorKind` |
//! | completion | `Future<T>`; a command's runs whether or not it's awaited |
//! | started object | `Started<T>`: the object at once, and a future of it once it's ready |
//! | stream callback | the function's result, a `BoundedStream` of its items |
//! | synchronous callback | its rules, a parameter, where the model gives them |
//! | wake | a `Signal` |
//! | constant | a top-level `const` |
//!
//! A function or type without a Dart form yet is left out, and `api.txt`
//! lists it with the reason.

mod docs;
mod ffi;
mod functions;
mod names;
mod status;
mod values;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::index::{Index as Model, Target};
use mln_ffi_model::schema::{Api, Doc, Function, Role, TypeDef, TypeKind, TypeRef};

use self::docs::Extra;
use super::c_abi;
use crate::Output;

/// The committed public API dump, relative to the repository.
pub const API_DUMP: &str = "bindings/dart/api.txt";

/// The handwritten runtime's public declarations, relative to the
/// repository, which the API dump lists first.
pub const PUBLIC_RUNTIME: &str = "bindings/dart/lib/src/runtime/public.dart";

/// The generated libraries: `api.dart`, the surface, `ffi.dart`, its C
/// declarations, and `status.dart`, its exceptions.
///
/// # Errors
///
/// When the model holds a name that Dart can't declare where it must, such
/// as two parameters of one Dart name.
pub fn emit(api: &Api) -> Result<Vec<Output>, String> {
    let model = Model::new(api);
    let (source, _) = render(&model, "")?;
    Ok(vec![
        Output { path: PathBuf::from("api.dart"), contents: source },
        Output { path: PathBuf::from("ffi.dart"), contents: ffi::file(&model)? },
        Output { path: PathBuf::from("status.dart"), contents: status::file() },
    ])
}

/// The public API dump, [`API_DUMP`], which lists the public declarations
/// of `runtime`, the text of [`PUBLIC_RUNTIME`], then those of the
/// exceptions and the generated surface, without their bodies or docs.
///
/// # Errors
///
/// As [`emit`].
pub fn api_dump(api: &Api, runtime: &str) -> Result<Output, String> {
    let model = Model::new(api);
    let (_, dump) = render(&model, runtime)?;
    Ok(Output { path: PathBuf::from(API_DUMP), contents: dump })
}

fn render(model: &Model<'_>, runtime: &str) -> Result<(String, String), String> {
    let mut emitter = Emitter::new(model);
    emitter.plan()?;
    let (source, generated) = emitter.file()?;
    check_members(&generated)?;
    let mut dump = String::from(DUMP_HEADER);
    dump.push_str("\n// The handwritten runtime, lib/src/runtime/public.dart.\n\n");
    for line in public_api(runtime) {
        dump.push_str(&line);
        dump.push('\n');
    }
    dump.push_str("\n// The exceptions, status.dart.\n\n");
    for line in public_api(&status::file()) {
        dump.push_str(&line);
        dump.push('\n');
    }
    dump.push_str("\n// The generated surface, api.dart.\n\n");
    dump.push_str(&generated);
    Ok((source, dump))
}

/// Fails when a class of the generated surface's dump declares two members
/// of one name, such as a static function and a method, which Dart rejects.
fn check_members(dump: &str) -> Result<(), String> {
    let mut class = "";
    let mut seen = BTreeSet::new();
    for line in dump.lines() {
        let Some(member) = line.strip_prefix("  ") else {
            class = line
                .split(['{', '(', '<', '.'])
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .next_back()
                .unwrap_or("");
            seen.clear();
            continue;
        };
        let signature = member.split(['(', ';', '=']).next().unwrap_or_default();
        let constructor = signature.starts_with("factory ")
            || signature.split_whitespace().next_back().is_some_and(|name| name.split('.').next() == Some(class));
        if constructor || signature.contains("operator ") {
            continue;
        }
        let name = signature.split_whitespace().next_back().unwrap_or_default();
        if !name.is_empty() && !seen.insert(name.to_owned()) {
            return Err(format!("`{class}` declares `{name}` twice in Dart"));
        }
    }
    Ok(())
}

/// The public declarations of a Dart file as `dart format` writes it,
/// without their bodies or docs: each top-level declaration's head, and
/// its public members' signatures and enum values.
fn public_api(source: &str) -> Vec<String> {
    const TYPES: &[&str] = &[
        "class ",
        "final class ",
        "base class ",
        "sealed class ",
        "abstract ",
        "enum ",
        "extension type ",
        "typedef ",
        "mixin ",
    ];
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut parens = 0i32;
    let mut start = 0;
    let mut head = String::new();
    // Whether the members of the current top-level declaration are left
    // out: those of a private type, and a function's body.
    let mut hidden = false;
    for line in source.lines() {
        let trimmed = line.trim();
        if head.is_empty() {
            if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('@') {
                continue;
            }
            start = depth;
        } else if !head.ends_with(['(', '[', '{']) && !trimmed.starts_with([')', ']', '}']) {
            head.push(' ');
        }
        head.push_str(trimmed);
        let (braces, open) = nesting(trimmed);
        depth += braces;
        parens += open;
        if parens > 0 || !head.ends_with(['{', ';', ',', '}']) {
            continue;
        }
        let text = std::mem::take(&mut head).replace(",)", ")").replace(",}", "}").replace(",]", "]");
        if text.starts_with('}') {
            if start == 1 && depth == 0 && !hidden {
                out.push("}".to_owned());
            }
            continue;
        }
        if start == 0 {
            hidden = false;
        }
        if start > 1
            || hidden
            || ["library", "import", "export", "part"].iter().any(|keyword| text.starts_with(keyword))
        {
            continue;
        }
        let pad = if start == 1 { "  " } else { "" };
        if start == 0 && TYPES.iter().any(|keyword| text.starts_with(keyword)) {
            let name = text
                .split(['(', '{', '<', '='])
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .next_back()
                .unwrap_or_default();
            hidden = name.starts_with('_');
            if !hidden {
                out.push(text);
            }
            continue;
        }
        hidden = start == 0;
        let signature = text.split_once(" =>").map_or(text.as_str(), |(head, _)| head);
        let name = signature
            .split(['(', '=', '{', ';'])
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .next_back()
            .unwrap_or_default();
        if name.starts_with('_') || name.contains("._") || start == 0 && !signature.contains(' ') {
            continue;
        }
        let signature = signature.trim_end_matches(['{', ';']).trim_end();
        if start == 1 && signature.ends_with(',') {
            out.push(format!("{pad}{signature}"));
        } else {
            out.push(format!("{pad}{signature};"));
        }
    }
    out
}

/// How much `line` opens braces, and parentheses and brackets, less what
/// it closes, outside strings.
fn nesting(line: &str) -> (i32, i32) {
    let (mut braces, mut parens) = (0, 0);
    let mut quote = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(_), '\\') => {
                chars.next();
            }
            (None, '\'' | '"') => quote = Some(c),
            (Some(open), _) if c == open => quote = None,
            (None, '{') => braces += 1,
            (None, '}') => braces -= 1,
            (None, '(' | '[') => parens += 1,
            (None, ')' | ']') => parens -= 1,
            (None, '/') if chars.clone().next() == Some('/') => break,
            _ => {}
        }
    }
    (braces, parens)
}

/// A declaration of the generated source, and its lines in the API dump.
#[derive(Default)]
struct Item {
    source: String,
    dump: Vec<String>,
}

/// What a declaration converts between Dart and C: the ids of the records,
/// options and unions that it encodes into C, and that it decodes from C.
#[derive(Default, Clone)]
struct Needs {
    encode: BTreeSet<String>,
    decode: BTreeSet<String>,
    /// The ids of the callbacks whose trampolines it registers.
    callbacks: BTreeSet<String>,
}

impl Needs {
    fn merge(&mut self, other: Self) {
        self.encode.extend(other.encode);
        self.decode.extend(other.decode);
        self.callbacks.extend(other.callbacks);
    }
}

struct Emitter<'m, 'a> {
    model: &'m Model<'a>,
    types: ffi::Types,
    /// The types that the binding leaves out, with why.
    skipped_types: BTreeMap<String, String>,
    /// The functions that the binding leaves out, by id, with why.
    skipped_functions: BTreeMap<String, String>,
    /// The options that are values of their own, outside a function's
    /// parameters, so that they need a class.
    option_classes: BTreeSet<String>,
    /// What the planned functions and their streams convert.
    needs: Cell<Needs>,
}

impl<'m, 'a> Emitter<'m, 'a> {
    fn new(model: &'m Model<'a>) -> Self {
        Self {
            model,
            types: ffi::Types::new(model),
            skipped_types: BTreeMap::new(),
            skipped_functions: BTreeMap::new(),
            option_classes: BTreeSet::new(),
            needs: Cell::new(Needs::default()),
        }
    }

    fn api(&self) -> &'a Api {
        self.model.api
    }

    /// Finds what the binding declares, leaves out and converts.
    fn plan(&mut self) -> Result<(), String> {
        self.check_names()?;
        // The options that a value holds, or that a function returns.
        let mut values: Vec<TypeRef> = Vec::new();
        for def in &self.api().types {
            match &def.kind {
                TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                    values.extend(fields.iter().map(|field| field.ty.clone()));
                }
                TypeKind::Union { variants, .. } => {
                    values.extend(variants.iter().filter_map(|variant| variant.payload.clone()));
                }
                TypeKind::Callback { params, .. } => values.extend(params.iter().map(|param| param.ty.clone())),
                TypeKind::Registration { fields, .. } => values.extend(fields.iter().map(|field| field.ty.clone())),
                _ => {}
            }
        }
        values.extend(self.api().functions.iter().filter_map(|function| function.result.clone()));
        for function in &self.api().functions {
            for param in &function.params {
                if !matches!(&param.ty, TypeRef::Ref(_)) {
                    values.push(param.ty.clone());
                }
            }
        }
        for ty in &values {
            self.note_options(ty);
        }
        loop {
            let mut changed = false;
            for def in &self.api().types {
                if self.skipped_types.contains_key(&def.id) {
                    continue;
                }
                if let Err(error) = self.ty(def) {
                    self.skipped_types.insert(def.id.clone(), error);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // A function's conversions count only once it's in; a stream's
        // revocation needs the function that revokes it, so a function
        // left out can leave out another.
        loop {
            let mut changed = false;
            for function in &self.api().functions {
                if self.skipped_functions.contains_key(&function.id) {
                    continue;
                }
                let saved = self.needs.take();
                let result = self.function(function);
                let needs = self.needs.replace(saved);
                if let Err(error) = result.and_then(|_| self.check_needs(&needs)) {
                    let error = error.strip_prefix(&format!("`{}`: ", function.id)).unwrap_or(&error).to_owned();
                    self.skipped_functions.insert(function.id.clone(), error);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for function in &self.api().functions {
            if self.skipped_functions.contains_key(&function.id) {
                continue;
            }
            self.function(function)?;
        }
        self.check_needs(&self.needs())?;
        Ok(())
    }

    /// Notes the options that a value of `ty` is, which need a class.
    fn note_options(&mut self, ty: &TypeRef) {
        match ty {
            TypeRef::List(inner)
            | TypeRef::Optional(inner)
            | TypeRef::Started(inner)
            | TypeRef::Completion(Some(inner)) => self.note_options(inner),
            TypeRef::Ref(id) => {
                if let Ok(def) = self.model.ty(id)
                    && matches!(def.kind, TypeKind::Options { .. })
                {
                    self.option_classes.insert(id.clone());
                }
            }
            _ => {}
        }
    }

    /// Checks that each conversion that `needs` holds has a form, and adds
    /// the conversions that each of those needs in turn.
    fn check_needs(&self, needs: &Needs) -> Result<(), String> {
        let mut done = Needs::default();
        let mut pending = needs.clone();
        let next = |pending: &Needs, done: &Needs| {
            let encode = pending.encode.iter().find(|id| !done.encode.contains(*id)).map(|id| (id.clone(), true));
            encode.or_else(|| pending.decode.iter().find(|id| !done.decode.contains(*id)).map(|id| (id.clone(), false)))
        };
        while let Some((id, encode)) = next(&pending, &done) {
            let def = self.model.ty(&id)?;
            let saved = self.needs.take();
            let result = if encode {
                done.encode.insert(id);
                self.encoder(def)
            } else {
                done.decode.insert(id);
                self.decoder(def)
            };
            let more = self.needs.replace(saved);
            result?;
            pending.merge(more);
        }
        for id in pending.encode.iter().chain(&pending.decode) {
            if let Some(reason) = self.skipped_types.get(id) {
                return Err(format!("`{id}` is left out: {reason}"));
            }
        }
        self.note(|needs| needs.merge(pending));
        Ok(())
    }

    /// What the binding converts so far.
    fn needs(&self) -> Needs {
        let needs = self.needs.take();
        self.needs.set(needs.clone());
        needs
    }

    /// Adds to what the binding converts.
    fn note(&self, add: impl FnOnce(&mut Needs)) {
        let mut needs = self.needs.take();
        add(&mut needs);
        self.needs.set(needs);
    }

    fn need_encode(&self, id: &str) {
        self.note(|needs| _ = needs.encode.insert(id.to_owned()));
    }

    fn need_decode(&self, id: &str) {
        self.note(|needs| _ = needs.decode.insert(id.to_owned()));
    }

    /// Fails when a module or a type takes a name that the binding declares
    /// itself.
    fn check_names(&self) -> Result<(), String> {
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        for def in &self.api().types {
            if matches!(def.kind, TypeKind::Callback { .. } | TypeKind::Registration { .. }) {
                continue;
            }
            let name = names::ty(&def.id);
            if RUNTIME_NAMES.contains(&name.as_str()) {
                return Err(format!("`{}`: the Dart binding declares `{name}` itself", def.id));
            }
            if let Some(other) = seen.insert(name.clone(), def.id.clone()) {
                return Err(format!("`{other}` and `{}` are both `{name}` in Dart", def.id));
            }
        }
        Ok(())
    }

    /// The whole of `api.dart` and the generated part of the API dump.
    fn file(&self) -> Result<(String, String), String> {
        let mut source = String::from(HEADER);
        let mut dump = String::new();
        let mut push = |item: Item| {
            source.push('\n');
            source.push_str(&item.source);
            for line in item.dump {
                dump.push_str(&line);
                dump.push('\n');
            }
        };
        let namespaces = self.namespaces();
        let statics_of = |def: &TypeDef| {
            let name = names::ty(&def.id);
            namespaces.values().find(|(class, _)| *class == name).map(|(_, functions)| functions.as_slice())
        };
        for module in &self.api().modules {
            for constant in self.api().constants.iter().filter(|constant| constant.module == module.name) {
                push(self.constant(constant));
            }
            for def in self.api().types.iter().filter(|def| def.module == module.name) {
                if self.skipped_types.contains_key(&def.id) || !self.declares(def) {
                    continue;
                }
                push(self.ty_with(def, statics_of(def))?);
            }
            if let Some((class, functions)) = namespaces.get(&module.name)
                && !self.api().types.iter().any(|def| {
                    self.declares(def) && !self.skipped_types.contains_key(&def.id) && names::ty(&def.id) == *class
                })
            {
                push(self.namespace(class, &module.doc, functions)?);
            }
        }
        let needs = self.needs();
        let mut conversions = String::new();
        for id in &needs.encode {
            conversions.push('\n');
            conversions.push_str(&self.encoder(self.model.ty(id)?)?);
        }
        for id in &needs.decode {
            conversions.push('\n');
            conversions.push_str(&self.decoder(self.model.ty(id)?)?);
        }
        for id in &needs.callbacks {
            conversions.push('\n');
            conversions.push_str(&self.trampoline(self.model.ty(id)?)?);
        }
        source.push_str(&conversions);
        // An options field that the binding leaves none, which no class or
        // parameter shows.
        let supplied: Vec<(String, String)> = self
            .api()
            .types
            .iter()
            .filter_map(|def| match &def.kind {
                TypeKind::Options { fields, .. } | TypeKind::Record { fields, .. } => Some((def, fields)),
                _ => None,
            })
            .flat_map(|(def, fields)| {
                fields.iter().filter(|field| self.supplied(&field.ty)).map(|field| {
                    (
                        format!("{}.{}", def.id, field.name),
                        "a synchronous callback, which the library calls on its own threads and waits for, and which a \
                         Dart isolate can't answer there: the field stays none"
                            .to_owned(),
                    )
                })
            })
            .collect();
        let skipped: Vec<(&String, &String)> = self
            .skipped_types
            .iter()
            .chain(self.skipped_functions.iter())
            .chain(supplied.iter().map(|(id, reason)| (id, reason)))
            .collect();
        if !skipped.is_empty() {
            dump.push_str("\n// Left out: the model's items that this binding has no form for yet, and why.\n");
            for (id, reason) in skipped {
                let _ = writeln!(dump, "// {id}: {reason}");
            }
        }
        let body = source.split_off(HEADER.len());
        source.push_str(&imports(&body));
        source.push_str(&body);
        Ok((source, dump))
    }

    /// Whether the binding declares a Dart type for `def`: a callback and a
    /// registration are a function's parameters and result instead.
    fn declares(&self, def: &TypeDef) -> bool {
        match &def.kind {
            TypeKind::Callback { .. } | TypeKind::Registration { .. } => false,
            TypeKind::Options { .. } => self.option_classes.contains(&def.id),
            _ => true,
        }
    }

    /// Each module's free functions that the binding keeps, with the class
    /// that holds them as static methods: the module's type of the module's
    /// name, or an `abstract final class` of its own.
    fn namespaces(&self) -> BTreeMap<String, (String, Vec<&'a Function>)> {
        let mut out: BTreeMap<String, (String, Vec<&'a Function>)> = BTreeMap::new();
        for function in &self.api().functions {
            if function.owner.is_some() || self.skipped_functions.contains_key(&function.id) {
                continue;
            }
            out.entry(function.module.clone())
                .or_insert_with(|| (self.namespace_class(&function.module), Vec::new()))
                .1
                .push(function);
        }
        out
    }

    /// The class that holds `module`'s free functions.
    fn namespace_class(&self, module: &str) -> String {
        let own = names::ty(module);
        self.api()
            .types
            .iter()
            .find(|def| {
                names::ty(&def.id) == own
                    && self.declares(def)
                    && !self.skipped_types.contains_key(&def.id)
                    && !matches!(def.kind, TypeKind::Enum { .. } | TypeKind::Flags { .. } | TypeKind::Newtype { .. })
            })
            .map_or_else(|| names::ty(module), |def| names::ty(&def.id))
    }

    /// The Dart name of a link's target, or none when the binding has no
    /// such item.
    fn link(&self, target: &Target<'_>) -> Option<String> {
        match target {
            Target::Type(def) => {
                if self.skipped_types.contains_key(&def.id) || !self.declares(def) {
                    None
                } else {
                    Some(names::ty(&def.id))
                }
            }
            Target::Function(function) => {
                if self.skipped_functions.contains_key(&function.id) {
                    return None;
                }
                let (class, member) = self.function_name(function);
                Some(format!("{class}.{member}"))
            }
            Target::Constant(constant) => Some(names::member(&constant.id)),
            Target::Field { owner, field } => (self.declares(owner)
                && !self.skipped_types.contains_key(&owner.id)
                && !matches!(owner.kind, TypeKind::Registration { .. }))
            .then(|| format!("{}.{}", names::ty(&owner.id), names::member(&field.name))),
            Target::EnumValue { owner, value } => {
                Some(format!("{}.{}", names::ty(&owner.id), names::member(&value.name)))
            }
            Target::FlagConstant { owner, constant } => {
                Some(format!("{}.{}", names::ty(&owner.id), names::flag_set(&constant.name)))
            }
            Target::FlagBit { owner, bit } => Some(format!("{}.{}", names::ty(&owner.id), names::member(&bit.name))),
            Target::Variant { owner, variant } => self.variant_class(owner, variant).ok().map(|class| class.name),
        }
    }

    /// The class and member that Dart calls `function` by.
    fn function_name(&self, function: &Function) -> (String, String) {
        let class = function.owner.as_deref().map_or_else(|| self.namespace_class(&function.module), names::ty);
        if function.role == Role::Constructor
            && let Some(owner) = &function.owner
            && self.unnamed_constructor(owner, function)
        {
            return (class, "new".to_owned());
        }
        // An accessor names what it returns, without `get`, as Effective
        // Dart has it.
        let name = function.stream_name.as_deref().unwrap_or(&function.name);
        let name = name.strip_prefix("get_").unwrap_or(name);
        (class, names::member(name))
    }

    /// Whether `function` is its object's unnamed constructor: the only
    /// constructor that returns the object itself.
    fn unnamed_constructor(&self, owner: &str, function: &Function) -> bool {
        let constructors = self
            .api()
            .functions
            .iter()
            .filter(|other| other.owner.as_deref() == Some(owner) && other.role == Role::Constructor)
            .count();
        constructors == 1 && matches!(function.result, Some(TypeRef::Ref(_)))
    }

    fn doc(&self, doc: &Doc, extra: &Extra<'_>, indent: usize) -> String {
        docs::comment(self.model, &|target| self.link(target), doc, extra, indent)
    }

    fn text(&self, text: &str) -> String {
        docs::text(self.model, &|target| self.link(target), text)
    }

    fn constant(&self, constant: &mln_ffi_model::schema::Constant) -> Item {
        let mut source = self.doc(&constant.doc, &Extra::default(), 0);
        let name = names::member(&constant.id);
        let ty = ffi::prim(constant.ty).1;
        // A value past `int`'s range is its two's complement, which a hex
        // literal gives.
        let value = if constant.value > i128::from(i64::MAX) {
            format!("0x{:X}", constant.value)
        } else {
            constant.value.to_string()
        };
        let _ = writeln!(source, "const {ty} {name} = {value};");
        Item { source, dump: vec![format!("const {ty} {name} = {value};")] }
    }

    /// The C form of a value of `ty`, as `c_abi` lowers it, at `place`.
    fn c_value(&self, ty: &TypeRef, place: c_abi::Place) -> Result<c_abi::CType, String> {
        c_abi::value(self.model, ty, place)
    }

    /// The `dart:ffi` type of `ty` in `api.dart`.
    fn native(&self, ty: &c_abi::CType) -> Result<String, String> {
        self.types.native(ty, "ffi.", "c.")
    }
}

/// The names that the binding's handwritten code declares, which no type
/// can take.
const RUNTIME_NAMES: &[&str] =
    &["BoundedStream", "Overflow", "Signal", "Started", "WebObject", "MapLibreException", "ErrorKind"];

const HEADER: &str = "// Generated by `binding-gen emit dart`. Do not edit.
//
// The surface of the Dart binding of mln-rs's C API.

/// MapLibre Native for Dart: the binding of mln-rs's C API.
library;
";

/// The imports of `api.dart` whose names `body` uses.
fn imports(body: &str) -> String {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.');
    // Whether `body` has `text` where no word goes on before it, and, with
    // `whole`, after it.
    let has = |text: &str, whole: bool| {
        body.match_indices(text).any(|(at, _)| {
            let before = word(body[..at].chars().next_back());
            let after = whole && word(body[at + text.len()..].chars().next());
            !before && !after
        })
    };
    let names = |name: &str| has(name, true);
    let prefixed = |alias: &str| has(&format!("{alias}."), false);
    let mut out = String::from("\n");
    for (alias, library) in [("convert", "dart:convert"), ("ffi", "dart:ffi"), ("typed_data", "dart:typed_data")] {
        if prefixed(alias) {
            let _ = writeln!(out, "import '{library}' as {alias};");
        }
    }
    out.push_str("\nimport 'package:maplibre_native/src/generated/status.dart';\n");
    if prefixed("rt") {
        out.push_str("import 'package:maplibre_native/src/runtime/runtime.dart' as rt;\n");
    }
    let shown: Vec<&str> =
        ["BoundedStream", "Signal", "Started", "WebObject"].into_iter().filter(|name| names(name)).collect();
    if !shown.is_empty() {
        let _ =
            writeln!(out, "import 'package:maplibre_native/src/runtime/runtime.dart'\n    show {};", shown.join(", "));
    }
    out.push_str("\nimport 'ffi.dart' as c;\n");
    out
}

const DUMP_HEADER: &str = "// The public API of the Dart binding, from `binding-gen emit dart`: the
// public declarations of the handwritten runtime and of the generated
// libraries, without their bodies or docs. `mise run generate:bindings`
// writes it; review its diff as the API's.
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot;

    #[test]
    #[cfg_attr(
        any(target_os = "android", target_env = "ohos"),
        ignore = "reads the fixture's snapshot, which the device's copy of this package lacks"
    )]
    fn the_fixture_surface_emits_its_snapshot() {
        let surface = snapshot::surface();
        let mut outputs: Vec<(PathBuf, String)> =
            emit(&surface).unwrap().into_iter().map(|output| (output.path, output.contents)).collect();
        let dump = api_dump(&surface, &snapshot::dart_runtime()).unwrap();
        outputs.push((PathBuf::from("api.txt"), dump.contents));
        snapshot::check_dir(&snapshot::fixtures().join("surface/dart"), &outputs);
    }

    #[test]
    fn a_class_that_declares_a_name_twice_fails() {
        let cases = [
            ("final class A {\n  const A({required int x});\n  final int x;\n  int y();\n}\n", None),
            ("final class A {\n  void x();\n  static void x();\n}\n", Some("`A` declares `x` twice in Dart")),
            (
                "extension type const E._(int raw) implements Object {\n  static const E name = E._(0);\n  String get \
                 name;\n}\n",
                Some("`E` declares `name` twice in Dart"),
            ),
        ];
        for (dump, error) in cases {
            assert_eq!(check_members(dump).err().as_deref(), error, "{dump}");
        }
    }

    #[test]
    fn the_public_api_lists_declarations_without_bodies() {
        let source = "/// A doc.\nfinal class Thing<T> extends Stream<T> {\n  Thing._(this._value);\n\n  final int \
                      _value;\n\n  /// The count.\n  int get count => _value;\n\n  @override\n  StreamSubscription<T> \
                      listen(\n    void Function(T event)? onData, {\n    bool? cancelOnError,\n  }) => \
                      throw 0;\n}\n\nenum Kind {\n  /// One.\n  one,\n}\n\nfinal class _Hidden {\n  int get \
                      shown => 0;\n}\n\nint kindOf(int raw) => switch (raw) {\n  0 => 1,\n  _ => 2,\n};\n";
        assert_eq!(
            public_api(source),
            [
                "final class Thing<T> extends Stream<T> {",
                "  int get count;",
                "  StreamSubscription<T> listen(void Function(T event)? onData, {bool? cancelOnError});",
                "}",
                "enum Kind {",
                "  one,",
                "}",
                "int kindOf(int raw);",
            ]
        );
    }
}
