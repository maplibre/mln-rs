//! The C++ emitter: from the model alone, the C++ binding's generated
//! header, `maplibre_native.hpp`, its errors, `maplibre_native/errors.hpp`,
//! and its public API dump, `api.txt`.
//!
//! The binding calls the C API directly, through `<maplibre_native_c.h>`,
//! and bindings/cpp's handwritten runtime, `maplibre_native/support.hpp`,
//! holds what every function shares: errors, delivery queues, completions,
//! the arena of a call's C values and the user data of its callbacks. Every
//! C name comes from the model's C projection, and every C form from the
//! shared C ABI (`super::c_abi`), so that the binding calls each function as
//! the headers declare it. A function or type that has no C form yet is
//! left out, and `api.txt` lists it with the reason. The emitter writes the
//! header as clang-format lays it out, near enough that the repository's
//! formatter, which `binding-gen` runs over it, changes only its line
//! breaks.
//!
//! | Model | C++ |
//! |---|---|
//! | enum | `enum class` of the C constants, open to values it doesn't name |
//! | flags | a `FlagSet` class, with its bits' and named sets' constants |
//! | record, options | an aggregate `struct`, with `to_c` and, where decoded, `from_c` |
//! | optional | `std::optional<T>`, which a field's bit records |
//! | error kind | `Errc` |
//! | union | a class of a `std::variant` over a struct for each kind |
//! | newtype | `enum class` of the integer |
//! | object | a move-only class that owns its handle and tears it down |
//! | object in a value | `Borrowed<T>`, which never ends the object |
//! | callback | `std::function` |
//! | registration | `struct` of the callback, its queue and its settings |
//! | wake | `Wake`, a `std::function` |
//! | text, JSON | `std::string`, or `std::string_view` as a parameter |
//! | bytes | `std::vector<std::uint8_t>`, or a `std::span` as a parameter |
//! | list | `std::vector<T>`, or a `std::span` as a parameter |
//! | list of a fixed capacity | `FixedList<T, capacity>` |
//! | callback's list | `Strided<T>`, which decodes items as they're read |
//! | completion | a `Completion<T>` parameter, which a command may leave empty |
//! | started object | the object, with a `Completion<void>` of its readiness |
//! | constant | `inline constexpr` |
//!
//! A value that the library returns or gives a callback is a copy of its
//! text and lists, so it outlives the call; its objects stay the library's.

mod api;
mod docs;
mod errors;
mod names;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::index::Index as Model;
use mln_ffi_model::schema::{
    Api, Doc, ErrorDoc, ErrorKind, Execution, Field, Function, IdWidth, Param, Pass, Phases, Prim,
    REGISTRATION_CALLBACK, Role, TypeDef, TypeKind, TypeRef, Variant,
};

use self::docs::{Docs, Extra};
use super::c_abi::{self, CType, ModuleFunction, Place, Returns};
use super::text::{join_and, words};
use crate::Output;

/// The committed public API dump, relative to the repository.
pub const API_DUMP: &str = "bindings/cpp/api.txt";

/// The generated header, relative to the directory it's emitted to.
pub const HEADER: &str = "maplibre_native.hpp";

/// The generated errors, relative to the directory they're emitted to.
pub const ERRORS: &str = "maplibre_native/errors.hpp";

/// The handwritten runtime, relative to the repository, whose public
/// declarations the API dump lists first.
pub const SUPPORT: &str = "bindings/cpp/include/maplibre_native/support.hpp";

/// The names that the binding declares in `mln` itself, besides the
/// model's types, constants and modules.
const TOP_LEVEL: &[&str] = &[
    "Adopt",
    "Arena",
    "Borrowed",
    "Completion",
    "DeliveryQueue",
    "Errc",
    "Error",
    "ErrorCategory",
    "FixedList",
    "FlagSet",
    "Result",
    "Strided",
    "Wake",
    "WebObject",
    "adopt",
    "check_version",
    "detail",
    "errc_category",
    "error_category_category",
    "make_error_code",
    "make_error_condition",
];

/// The locals of generated functions, which no parameter can take.
const LOCALS: &[&str] = &["arena", "completion", "handle", "has", "item", "out", "text"];

/// The locals of the trampolines that C calls for callbacks, and the names
/// that a trampoline inside an options struct's `to_c` would shadow, which no
/// callback's parameter can take.
const CALLBACK_LOCALS: &[&str] = &[
    "answer",
    "arena",
    "boxed",
    "callback",
    "item",
    "out_response",
    "out_result",
    "raw",
    "result",
    "status",
    "user_data",
];

/// The members that the binding gives every record and union, which no
/// field can take.
const VALUE_MEMBERS: &[&str] = &["c_type", "to_c", "from_c", "raw", "arena"];

/// The members that the binding gives every object, which no method can
/// take.
const OBJECT_MEMBERS: &[&str] = &["c_type", "handle", "into_handle", "teardown"];

/// The members of `FlagSet`, which no bit or set can take.
const FLAG_MEMBERS: &[&str] = &["c_type", "from_bits", "from_c", "bits", "to_c", "empty", "contains"];

/// The generated header, the errors and the public API dump, `api.txt`,
/// which lists the public declarations of `support`, the text of
/// [`SUPPORT`], first. The header is as the emitter writes it, before the
/// formatter.
///
/// # Errors
///
/// When the model holds a name that C++ can't declare where it must, such
/// as a parameter named like a local of the generated code.
pub fn emit(api: &Api, support: &str) -> Result<Vec<Output>, String> {
    let (header, dump) = render(api, support)?;
    Ok(vec![
        Output { path: PathBuf::from(HEADER), contents: header },
        Output { path: PathBuf::from(ERRORS), contents: errors::header() },
        Output { path: PathBuf::from("api.txt"), contents: dump },
    ])
}

/// The committed public API dump, bindings/cpp/api.txt.
///
/// # Errors
///
/// As [`emit`].
pub fn api_dump(api: &Api, support: &str) -> Result<Output, String> {
    let (_, dump) = render(api, support)?;
    Ok(Output { path: PathBuf::from(API_DUMP), contents: dump })
}

fn render(api: &Api, support: &str) -> Result<(String, String), String> {
    let model = Model::new(api);
    let constructors = constructors(api);
    let docs = Docs { model: &model, constructors: &constructors };
    let mut emitter = Emitter::new(&model, &docs);
    emitter.plan()?;
    let header = emitter.file()?;
    let mut dump = String::from(DUMP_HEADER);
    let mut section = |title: &str, source: &str| {
        let _ = writeln!(dump, "\n// {title}\n");
        for line in api::declarations(source) {
            dump.push_str(&line);
            dump.push('\n');
        }
    };
    section("The handwritten runtime, maplibre_native/support.hpp.", support);
    section("The errors, maplibre_native/errors.hpp.", &errors::header());
    section("The generated header, maplibre_native.hpp.", &header);
    let skipped: Vec<(&String, &String)> =
        emitter.skipped_types.iter().chain(emitter.skipped_functions.iter()).collect();
    if !skipped.is_empty() {
        dump.push_str("\n// Left out: the model's items that this binding has no form for yet, and why.\n");
        for (id, reason) in skipped {
            let _ = writeln!(dump, "// {id}: {reason}");
        }
    }
    Ok((header, dump))
}

/// The functions that are their object's C++ constructor: an object's one
/// constructor, unless it returns the object at once with a completion of
/// its readiness. An object with several has static functions instead.
fn constructors(api: &Api) -> BTreeSet<String> {
    let mut by_owner: BTreeMap<&str, Vec<&Function>> = BTreeMap::new();
    for function in api.functions.iter().filter(|function| function.role == Role::Constructor) {
        if let Some(owner) = &function.owner {
            by_owner.entry(owner).or_default().push(function);
        }
    }
    by_owner
        .into_values()
        .filter_map(|functions| match functions.as_slice() {
            [one] if !matches!(one.result, Some(TypeRef::Started(_))) => Some(one.id.clone()),
            _ => None,
        })
        .collect()
}

/// Where a value of a type is, which decides its C++ type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Use {
    /// A record's, options' or union's own value.
    Field,
    /// A function's parameter, which the call only reads.
    Param,
    /// A callback's parameter, which the library lends until it returns.
    Callback,
    /// A function's result, which the caller owns.
    Result,
}

/// A class of the header: its declaration, the out-of-class definitions of
/// its members, and the types that must be complete before it.
struct Class {
    id: String,
    declaration: String,
    definitions: String,
    after: BTreeSet<String>,
}

/// A function's C++ form.
struct Wrapper {
    doc: String,
    /// `[[nodiscard]]` and the like, before the declaration.
    attributes: String,
    returns: String,
    name: String,
    params: Vec<String>,
    /// The parameters' defaults, by index.
    defaults: BTreeMap<usize, String>,
    /// `const`, `&&` or nothing, after the parameters.
    qualifiers: String,
    body: Vec<String>,
    /// The options types whose `= {}` default the declaration names.
    defaulted: BTreeSet<String>,
}

struct Emitter<'m, 'a> {
    model: &'m Model<'a>,
    docs: &'m Docs<'m, 'a>,
    /// The types that the binding leaves out, with why.
    skipped_types: BTreeMap<String, String>,
    /// The functions that the binding leaves out, by id, with why.
    skipped_functions: BTreeMap<String, String>,
    /// The records, options and unions that the binding decodes from C,
    /// because functions return them or callbacks receive them.
    decoded: BTreeSet<String>,
    /// The records, options and unions that the binding encodes to C,
    /// because functions take them or callbacks return them.
    encoded: BTreeSet<String>,
}

impl<'m, 'a> Emitter<'m, 'a> {
    fn new(model: &'m Model<'a>, docs: &'m Docs<'m, 'a>) -> Self {
        Self {
            model,
            docs,
            skipped_types: BTreeMap::new(),
            skipped_functions: BTreeMap::new(),
            decoded: BTreeSet::new(),
            encoded: BTreeSet::new(),
        }
    }

    fn api(&self) -> &'a Api {
        self.model.api
    }

    fn kind(&self, id: &str) -> Result<&'a TypeKind, String> {
        Ok(&self.model.ty(id)?.kind)
    }

    fn is_object(&self, ty: &TypeRef) -> bool {
        matches!(ty, TypeRef::Ref(id) if matches!(self.kind(id), Ok(TypeKind::Object { .. })))
    }

    fn is_registration(&self, ty: &TypeRef) -> bool {
        matches!(ty, TypeRef::Ref(id) if matches!(self.kind(id), Ok(TypeKind::Registration { .. })))
    }

    /// Finds what the binding decodes and encodes, and what it leaves out:
    /// a type whose form fails, or that names a type left out, and a
    /// function whose C form fails or whose C++ form does.
    fn plan(&mut self) -> Result<(), String> {
        self.check_names()?;
        let mut decoded = BTreeSet::new();
        let mut encoded = BTreeSet::new();
        for function in &self.api().functions {
            if let Some(result) = &function.result {
                self.walk(result, &mut decoded);
            }
            for param in &function.params {
                self.walk(&param.ty, &mut encoded);
            }
        }
        for def in &self.api().types {
            match &def.kind {
                TypeKind::Callback { params, returns, .. } => {
                    for param in params {
                        self.walk(&param.ty, &mut decoded);
                    }
                    if let Some(returns) = returns {
                        self.walk(returns, &mut encoded);
                    }
                }
                TypeKind::Registration { .. } => self.walk(&TypeRef::Ref(def.id.clone()), &mut encoded),
                _ => {}
            }
        }
        self.decoded = decoded;
        self.encoded = encoded;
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
        for function in &self.api().functions {
            if let Err(error) = self.function(function) {
                self.skipped_functions.insert(function.id.clone(), error);
            }
        }
        Ok(())
    }

    /// Adds the records, options, unions and registrations that a value of
    /// `ty` holds to `found`.
    fn walk(&self, ty: &TypeRef, found: &mut BTreeSet<String>) {
        match ty {
            TypeRef::List(inner)
            | TypeRef::Optional(inner)
            | TypeRef::Completion(Some(inner))
            | TypeRef::Started(inner) => self.walk(inner, found),
            TypeRef::Ref(id) => {
                let Ok(def) = self.model.ty(id) else { return };
                let held: Vec<TypeRef> = match &def.kind {
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                        fields.iter().map(|field| field.ty.clone()).collect()
                    }
                    TypeKind::Registration { callback, fields, .. } => c_abi::rules_fields(self.model, callback)
                        .unwrap_or_default()
                        .iter()
                        .chain(fields)
                        .map(|field| field.ty.clone())
                        .collect(),
                    TypeKind::Union { variants, .. } => {
                        variants.iter().filter_map(|variant| variant.payload.clone()).collect()
                    }
                    _ => return,
                };
                if found.insert(id.clone()) {
                    for ty in &held {
                        self.walk(ty, found);
                    }
                }
            }
            _ => {}
        }
    }

    /// Fails when a module, a constant, a parameter or a member takes a
    /// name that the binding declares itself.
    fn check_names(&self) -> Result<(), String> {
        let modules: BTreeSet<String> = self.api().modules.iter().map(|module| names::ident(&module.name)).collect();
        for module in &modules {
            if TOP_LEVEL.contains(&module.as_str()) {
                return Err(format!("the C++ binding declares `{module}` itself, so no module can take its name"));
            }
        }
        for constant in &self.api().constants {
            let name = names::ident(&constant.id);
            if TOP_LEVEL.contains(&name.as_str()) || modules.contains(&name) {
                return Err(format!("the C++ binding declares `{name}` itself, so no constant can take its name"));
            }
        }
        for def in &self.api().types {
            let name = names::ty(&def.id);
            if TOP_LEVEL.contains(&name.as_str()) {
                return Err(format!("the C++ binding declares `{name}` itself, so no type can take its name"));
            }
        }
        // A body names `adopt` and `detail` of `mln`, which a parameter
        // would hide.
        let param = |owner: &str, name: &str, locals: &[&str]| {
            if locals.contains(&name) || ["adopt", "detail"].contains(&name) || name.starts_with("raw_") {
                Err(format!("`{owner}`: the C++ binding declares `{name}` itself, so no parameter can take its name"))
            } else {
                Ok(())
            }
        };
        for function in &self.api().functions {
            if function.owner.is_some() && OBJECT_MEMBERS.contains(&function.name.as_str()) {
                return Err(format!(
                    "`{}`: an object's C++ class declares `{}` itself, so no method can take its name",
                    function.id, function.name
                ));
            }
            for p in &function.params {
                param(&function.id, &p.name, LOCALS)?;
            }
        }
        for def in &self.api().types {
            let fields: Vec<&str> = match &def.kind {
                TypeKind::Callback { params, .. } => {
                    for p in params {
                        param(&def.id, &p.name, CALLBACK_LOCALS)?;
                        if p.name.starts_with("decoded_") {
                            return Err(format!("`{}`: the C++ binding declares `{}` itself", def.id, p.name));
                        }
                    }
                    continue;
                }
                TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                    fields.iter().map(|field| field.name.as_str()).collect()
                }
                TypeKind::Registration { fields, .. } => {
                    let mut names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
                    // The binding's own field.
                    if names.contains(&"queue") {
                        return Err(format!("`{}`: a registration's C++ struct declares `queue` itself", def.id));
                    }
                    names.retain(|name| *name != REGISTRATION_CALLBACK);
                    names
                }
                TypeKind::Union { variants, .. } => {
                    for variant in variants {
                        let name = names::ty(&variant.name);
                        if name == "Kind" || name == "Variant" {
                            return Err(format!("`{}`: a union's C++ class declares `{name}` itself", def.id));
                        }
                    }
                    continue;
                }
                TypeKind::Flags { bits, constants, .. } => {
                    for name in bits.iter().map(|bit| &bit.name).chain(constants.iter().map(|constant| &constant.name))
                    {
                        if FLAG_MEMBERS.contains(&name.as_str()) {
                            return Err(format!("`{}`: a flag set's C++ class declares `{name}` itself", def.id));
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            for name in fields {
                if VALUE_MEMBERS.contains(&name) {
                    return Err(format!(
                        "`{}`: the C++ binding declares `{name}` itself, so no field can take its name",
                        def.id
                    ));
                }
            }
        }
        Ok(())
    }

    /// The whole header.
    fn file(&self) -> Result<String, String> {
        let mut out = String::from(HEADER_START);
        let mut early = String::new();
        let mut forward = String::new();
        let mut aliases = String::new();
        let mut classes = Vec::new();
        for constant in &self.api().constants {
            let ty = prim(constant.ty);
            early.push('\n');
            early.push_str(&self.docs.comment(&constant.doc, &Extra { c: Some(&constant.c), ..Extra::default() }, 0));
            let _ = writeln!(early, "inline constexpr {ty} {} = {};", names::ident(&constant.id), constant.c);
        }
        // Enums first, as flags name them.
        let order = |def: &&TypeDef| match def.kind {
            TypeKind::Enum { .. } => 0,
            TypeKind::Newtype { .. } => 1,
            TypeKind::Flags { .. } => 2,
            _ => 3,
        };
        let mut simple: Vec<&TypeDef> =
            self.api().types.iter().filter(|def| order(def) < 3 && !self.skipped_types.contains_key(&def.id)).collect();
        simple.sort_by_key(order);
        for def in simple {
            early.push('\n');
            early.push_str(&self.simple(def)?);
        }
        for def in &self.api().types {
            if self.skipped_types.contains_key(&def.id) || c_abi::flattened_only(self.model, def) {
                continue;
            }
            match &def.kind {
                TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Registration { .. } => {
                    let _ = writeln!(forward, "struct {};", names::ty(&def.id));
                }
                TypeKind::Union { .. } | TypeKind::Object { .. } => {
                    let _ = writeln!(forward, "class {};", names::ty(&def.id));
                }
                TypeKind::Callback { .. } => {
                    aliases.push('\n');
                    aliases.push_str(&self.callback(def)?);
                }
                _ => {}
            }
            if let Some(class) = self.class(def)? {
                classes.push(class);
            }
        }
        out.push_str(&early);
        if !forward.is_empty() {
            out.push('\n');
            out.push_str(&forward);
        }
        out.push_str(&aliases);
        let classes = ordered(classes);
        for class in &classes {
            out.push('\n');
            out.push_str(&class.declaration);
        }
        for class in &classes {
            out.push_str(&class.definitions);
        }
        for module in &self.api().modules {
            let functions: Vec<&Function> = self
                .api()
                .functions
                .iter()
                .filter(|function| function.module == module.name && function.owner.is_none())
                .filter(|function| !self.skipped_functions.contains_key(&function.id))
                .collect();
            if functions.is_empty() {
                continue;
            }
            let name = names::ident(&module.name);
            out.push('\n');
            out.push_str(&self.docs.comment(&module.doc, &Extra::default(), 0));
            let _ = writeln!(out, "namespace {name} {{");
            for function in functions {
                let wrapper = self.function(function)?;
                out.push('\n');
                out.push_str(&wrapper.doc);
                let _ = write!(out, "{}", free_function(&wrapper));
            }
            let _ = writeln!(out, "\n}}  // namespace {name}");
        }
        out.push_str(HEADER_END);
        Ok(out)
    }

    /// The type's checks, which fail for a type that the binding leaves out.
    fn ty(&self, def: &TypeDef) -> Result<(), String> {
        match &def.kind {
            TypeKind::Enum { .. } | TypeKind::Newtype { .. } | TypeKind::Flags { .. } => self.simple(def).map(drop),
            TypeKind::Callback { .. } => self.callback(def).map(drop),
            _ if c_abi::flattened_only(self.model, def) => Ok(()),
            _ => self.class(def).map(drop),
        }
    }

    /// An enum, newtype or flags type, which name no other type but an enum.
    fn simple(&self, def: &TypeDef) -> Result<String, String> {
        let name = names::ty(&def.id);
        match &def.kind {
            TypeKind::Enum { values, .. } => {
                let mut out = self.docs.comment(
                    &def.doc,
                    &Extra {
                        notes: vec!["A newer library can return values that this binding doesn't name.".to_owned()],
                        c: Some(&def.c.name),
                        ..Extra::default()
                    },
                    0,
                );
                let _ = writeln!(out, "enum class {name} : std::uint32_t {{");
                for value in values {
                    out.push_str(&self.docs.comment(&value.doc, &Extra::default(), 2));
                    let _ = writeln!(out, "  {} = {},", names::ident(&value.name), value.c);
                }
                out.push_str("};\n");
                Ok(out)
            }
            TypeKind::Newtype { inner } => {
                let ty = match inner {
                    TypeRef::Prim(inner) if inner.range().is_some() => prim(*inner),
                    TypeRef::NativeId(IdWidth::U32) | TypeRef::WebObject => "std::uint32_t",
                    TypeRef::NativeId(IdWidth::U64) => "std::uint64_t",
                    _ => return Err(format!("`{}`: the C++ emitter has no form for a newtype of {inner:?}", def.id)),
                };
                let mut out = self.doc(&def.doc, &def.c.name, 0);
                let _ = writeln!(out, "enum class {name} : {ty} {{}};");
                Ok(out)
            }
            TypeKind::Flags { of, .. } => self.flags(def, of.as_deref()),
            _ => Err(format!("`{}` is no enum, newtype or flags", def.id)),
        }
    }

    fn doc(&self, doc: &Doc, c: &str, indent: usize) -> String {
        self.docs.comment(doc, &Extra { c: Some(c), ..Extra::default() }, indent)
    }

    fn flags(&self, def: &TypeDef, of: Option<&str>) -> Result<String, String> {
        let name = names::ty(&def.id);
        let TypeKind::Flags { constants, .. } = &def.kind else { return Err(format!("`{}` is no flags", def.id)) };
        let bits = self.model.flag_bits(def)?;
        let c_type = &def.c.name;
        let mut out = self.doc(&def.doc, c_type, 0);
        let _ = writeln!(
            out,
            "class {name} : public FlagSet<{name}, {c_type}> {{\n public:\n  /// The empty set.\n  constexpr {name}() \
             noexcept = default;"
        );
        let mut statics = Vec::new();
        let mut definitions = String::new();
        if let Some(of) = of {
            let value_type = names::ty(of);
            let _ = writeln!(
                out,
                "  /// The set of `value` alone.\n  // NOLINTNEXTLINE(*-explicit-constructor)\n  constexpr \
                 {name}({value_type} value) noexcept : FlagSet(bit_of(value)) {{}}"
            );
            let _ = write!(
                definitions,
                "\nconstexpr {c_type} {name}::bit_of({value_type} value) noexcept {{\n  switch (value) {{\n"
            );
            for bit in &bits {
                let c = bit.c.ok_or_else(|| format!("`{}.{}` has no C bit", def.id, bit.name))?;
                let _ = writeln!(definitions, "    case {value_type}::{}:\n      return {c};", names::ident(bit.name));
            }
            // The values below the set's first bit, such as a `none`, have
            // no bit of their own.
            let TypeKind::Enum { values, .. } = self.kind(of)? else {
                return Err(format!("`{}` is a set of `{of}`, which is no enum", def.id));
            };
            for value in values.iter().filter(|value| !bits.iter().any(|bit| bit.name == value.name)) {
                let _ = writeln!(definitions, "    case {value_type}::{}:", names::ident(&value.name));
            }
            if values.len() > bits.len() {
                definitions.push_str("      return 0;\n");
            }
            let _ = write!(
                definitions,
                "  }}\n  return 0;\n}}\n\n/// The set of `a` and `b`.\nconstexpr {name} operator|({value_type} a, \
                 {value_type} b) noexcept {{\n  return {name}(a) | b;\n}}\n"
            );
        } else {
            for bit in &bits {
                let c = bit.c.ok_or_else(|| format!("`{}.{}` has no C bit", def.id, bit.name))?;
                statics.push((bit.name.to_owned(), bit.doc.clone(), c.to_owned()));
            }
        }
        for constant in constants {
            if bits.iter().any(|bit| bit.name == constant.name) {
                return Err(format!("`{}.{}` names both a bit and a set", def.id, constant.name));
            }
            statics.push((constant.name.clone(), constant.doc.clone(), constant.c.clone()));
        }
        for (constant, doc, c) in &statics {
            let ident = names::ident(constant);
            out.push('\n');
            out.push_str(&self.docs.comment(doc, &Extra::default(), 2));
            let _ = writeln!(out, "  static const {name} {ident};");
            let _ = write!(definitions, "\ninline constexpr {name} {name}::{ident} = from_bits({c});\n");
        }
        if let Some(of) = of {
            let _ = writeln!(out, "\n private:\n  static constexpr {c_type} bit_of({} value) noexcept;", names::ty(of));
        }
        out.push_str("};\n");
        out.push_str(&definitions);
        Ok(out)
    }

    /// The class of a record, options, union, registration or object.
    fn class(&self, def: &TypeDef) -> Result<Option<Class>, String> {
        Ok(Some(match &def.kind {
            TypeKind::Record { sized, fields } | TypeKind::Options { sized, fields } => {
                if c_abi::flattened_only(self.model, def) {
                    return Ok(None);
                }
                self.record(def, *sized, fields)?
            }
            TypeKind::Union { sized, variants, .. } => self.union(def, *sized, variants)?,
            TypeKind::Registration { callback, optional_callback, fields, .. } => {
                self.registration(def, callback, *optional_callback, fields)?
            }
            TypeKind::Object { phases } => self.object(def, *phases)?,
            _ => return Ok(None),
        }))
    }

    /// The types that a value of `ty` needs complete where a class holds it.
    fn held(&self, ty: &TypeRef, after: &mut BTreeSet<String>) {
        match ty {
            TypeRef::List(inner) | TypeRef::Optional(inner) => self.held(inner, after),
            TypeRef::Ref(id) => {
                if matches!(
                    self.kind(id),
                    Ok(TypeKind::Record { .. }
                        | TypeKind::Options { .. }
                        | TypeKind::Union { .. }
                        | TypeKind::Registration { .. }
                        | TypeKind::Object { .. })
                ) {
                    after.insert(id.clone());
                }
            }
            _ => {}
        }
    }

    /// The C++ type of a value of `ty` at `place`. A parameter's is the
    /// type it's passed as, without `const&`, which [`Self::param_type`]
    /// adds.
    fn cpp_type(&self, ty: &TypeRef, place: Use) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(value) => prim(*value).to_owned(),
            TypeRef::String | TypeRef::Json => match place {
                Use::Param | Use::Callback => "std::string_view".to_owned(),
                Use::Field | Use::Result => "std::string".to_owned(),
            },
            TypeRef::Bytes => match place {
                Use::Param | Use::Callback => "std::span<const std::uint8_t>".to_owned(),
                Use::Field | Use::Result => "std::vector<std::uint8_t>".to_owned(),
            },
            TypeRef::List(item) => {
                let item_type = self.cpp_type(item, Use::Field)?;
                match place {
                    Use::Param => format!("std::span<const {item_type}>"),
                    Use::Callback if matches!(**item, TypeRef::Prim(_)) => format!("std::span<const {item_type}>"),
                    Use::Callback => format!("Strided<{item_type}>"),
                    Use::Field | Use::Result => format!("std::vector<{item_type}>"),
                }
            }
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::NativePointer => "void*".to_owned(),
                TypeRef::Ref(id) if self.is_object(inner) => match place {
                    Use::Field => format!("std::optional<Borrowed<{}>>", names::ty(id)),
                    Use::Param => format!("const {}*", names::ty(id)),
                    Use::Result => format!("std::optional<{}>", names::ty(id)),
                    Use::Callback => {
                        return Err("the C++ emitter passes no optional object to a callback yet".to_owned());
                    }
                },
                inner => format!("std::optional<{}>", self.cpp_type(inner, place)?),
            },
            TypeRef::Ref(id) => {
                if let Some(reason) = self.skipped_types.get(id) {
                    return Err(format!("`{id}` is left out: {reason}"));
                }
                match self.kind(id)? {
                    TypeKind::Callback { .. } => {
                        return Err(format!("the C++ emitter passes the callback `{id}` only in its registration"));
                    }
                    TypeKind::Object { .. } if place == Use::Field => format!("Borrowed<{}>", names::ty(id)),
                    _ => names::ty(id),
                }
            }
            TypeRef::NativePointer => "void*".to_owned(),
            TypeRef::NativeId(IdWidth::U32) => "std::uint32_t".to_owned(),
            TypeRef::NativeId(IdWidth::U64) => "std::uint64_t".to_owned(),
            TypeRef::WebObject => "WebObject".to_owned(),
            TypeRef::ErrorKind => "Errc".to_owned(),
            TypeRef::Wake => "Wake".to_owned(),
            TypeRef::Completion(_) => return Err("a completion is no value".to_owned()),
            TypeRef::Started(object) => self.cpp_type(object, place)?,
        })
    }

    /// Whether a value of `ty` is a class that a parameter takes by
    /// reference.
    fn by_reference(&self, ty: &TypeRef) -> bool {
        match ty {
            TypeRef::Optional(inner) => {
                matches!(&**inner, TypeRef::Ref(id) if !self.is_object(inner) && matches!(self.kind(id), Ok(TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. })))
            }
            TypeRef::Ref(id) => matches!(
                self.kind(id),
                Ok(TypeKind::Record { .. }
                    | TypeKind::Options { .. }
                    | TypeKind::Union { .. }
                    | TypeKind::Registration { .. }
                    | TypeKind::Object { .. })
            ),
            _ => false,
        }
    }

    /// The declared type of a function's parameter.
    fn param_type(&self, param: &Param) -> Result<String, String> {
        let ty = self.cpp_type(&param.ty, Use::Param)?;
        Ok(if param.pass == Pass::Consumed || !self.by_reference(&param.ty) { ty } else { format!("const {ty}&") })
    }

    /// The declared type of a callback's parameter.
    fn callback_param_type(&self, param: &Param) -> Result<String, String> {
        let ty = self.cpp_type(&param.ty, Use::Callback)?;
        Ok(match &param.ty {
            TypeRef::Ref(_) if self.is_object(&param.ty) && param.pass == Pass::Owned => ty,
            ty_ref if self.by_reference(ty_ref) => format!("const {ty}&"),
            _ => ty,
        })
    }

    /// The default member initializer of a field of C++ type `ty`.
    fn initializer(&self, ty: &TypeRef) -> &'static str {
        match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::WebObject | TypeRef::ErrorKind => "{}",
            TypeRef::NativePointer => " = nullptr",
            TypeRef::Optional(inner) if matches!(**inner, TypeRef::NativePointer) => " = nullptr",
            TypeRef::Ref(id) if matches!(self.kind(id), Ok(TypeKind::Enum { .. } | TypeKind::Newtype { .. })) => "{}",
            _ => "",
        }
    }

    /// Whether converting a value of `ty` to C needs an arena: for memory
    /// of converted lists, or for user data of callbacks.
    fn needs_arena(&self, ty: &TypeRef) -> bool {
        match ty {
            TypeRef::Wake => true,
            TypeRef::List(item) => !matches!(**item, TypeRef::Prim(_)) || self.needs_arena(item),
            TypeRef::Optional(inner) => self.is_registration(inner) || self.needs_arena(inner),
            TypeRef::Ref(id) => match self.kind(id) {
                Ok(TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) => {
                    fields.iter().any(|field| self.field_needs_arena(field))
                }
                Ok(TypeKind::Registration { .. }) => true,
                Ok(TypeKind::Union { variants, .. }) => variants
                    .iter()
                    .filter_map(|variant| variant.payload.as_ref())
                    .any(|payload| self.needs_arena(payload)),
                _ => false,
            },
            _ => false,
        }
    }

    fn field_needs_arena(&self, field: &Field) -> bool {
        match (&field.ty, &field.capacity) {
            (TypeRef::List(item), Some(_)) => self.needs_arena(item),
            (ty, _) => self.needs_arena(ty),
        }
    }

    /// The C value of `value`, a C++ value of `ty` that is one C member.
    /// An object is `value->handle()` in a value, as a `Borrowed`, and
    /// `value.handle()` elsewhere.
    fn encode(&self, ty: &TypeRef, value: &str, place: Use) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativePointer | TypeRef::NativeId(_) => value.to_owned(),
            TypeRef::String | TypeRef::Json => format!("detail::view({value})"),
            TypeRef::WebObject => format!("static_cast<mln_web_object>({value})"),
            TypeRef::ErrorKind => format!("detail::status_of({value})"),
            TypeRef::Wake => format!("detail::wake_to_c({value}, arena)"),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Enum { .. } | TypeKind::Newtype { .. } => {
                        format!("static_cast<{}>({value})", def.c.name)
                    }
                    TypeKind::Flags { .. } => format!("{value}.to_c()"),
                    TypeKind::Object { .. } if place == Use::Field => format!("{value}->handle()"),
                    TypeKind::Object { .. } => format!("{value}.handle()"),
                    TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                        if !self.encoded.contains(id) {
                            return Err(format!("the C++ emitter encodes no `{id}`"));
                        }
                        if self.needs_arena(ty) { format!("{value}.to_c(arena)") } else { format!("{value}.to_c()") }
                    }
                    TypeKind::Registration { .. } => format!("{value}.to_c(arena)"),
                    TypeKind::Callback { .. } => return Err(format!("the C++ emitter converts no `{id}` in place")),
                }
            }
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String | TypeRef::Json => format!("detail::view({value})"),
                TypeRef::ErrorKind => format!("detail::status_of({value})"),
                TypeRef::NativePointer => value.to_owned(),
                TypeRef::NativeId(_) => format!("{value}.value_or(0)"),
                TypeRef::WebObject => format!("static_cast<mln_web_object>({value}.value_or(WebObject{{}}))"),
                TypeRef::Ref(_) if self.is_object(inner) => format!("detail::handle_of({value})"),
                TypeRef::Ref(id) if self.kind(id)?.is_platform_newtype() => {
                    format!("static_cast<{}>({value}.value_or({}{{}}))", self.model.ty(id)?.c.name, names::ty(id))
                }
                TypeRef::Ref(_) if self.is_registration(inner) => {
                    format!("{value} ? arena.keep({value}->to_c(arena)) : nullptr")
                }
                other => {
                    return Err(format!("the C++ emitter has no single C member for an optional {other:?}"));
                }
            },
            other => return Err(format!("the C++ emitter has no single C member for {other:?}")),
        })
    }

    /// The C pointer to the items of `value`, a list or bytes of `ty`:
    /// the items themselves when their C form is theirs, and otherwise
    /// their C values in `arena`.
    fn list_pointer(&self, ty: &TypeRef, value: &str) -> Result<String, String> {
        match ty {
            TypeRef::Bytes => Ok(format!("{value}.data()")),
            TypeRef::List(item) if matches!(**item, TypeRef::Prim(_)) => Ok(format!("{value}.data()")),
            TypeRef::List(item) => {
                let encoded = self.encode(item, "item", Use::Field)?;
                let capture = if mentions(&encoded, "arena") { "&" } else { "" };
                Ok(format!("arena.list({value}, [{capture}](const auto& item) {{ return {encoded}; }})"))
            }
            other => Err(format!("{other:?} is no list")),
        }
    }

    /// The statements of `to_c` that set `field`'s members of `raw`.
    fn field_to_c(&self, def: &TypeDef, field: &Field, out: &mut Vec<String>) -> Result<(), String> {
        let ident = names::ident(&field.name);
        let member = &field.name;
        let count = || {
            field
                .c
                .as_ref()
                .and_then(|c| c.count.as_deref())
                .ok_or_else(|| format!("`{}.{}` has no C count", def.id, field.name))
        };
        if let Some(bit) = field.bit.get() {
            let TypeRef::Optional(inner) = &field.ty else {
                return Err(format!("`{}.{}` has a bit but isn't optional", def.id, field.name));
            };
            let c_bit = field
                .c
                .as_ref()
                .and_then(|c| c.bit.as_deref())
                .ok_or_else(|| format!("`{}.{}` has bit {bit} but no C name for it", def.id, field.name))?;
            let mut statements = vec![format!("raw.fields |= {c_bit};")];
            if matches!(**inner, TypeRef::NativePointer) {
                // A null pointer stands for none.
                statements.push(format!("raw.{member} = {ident};"));
            } else if let TypeRef::List(_) | TypeRef::Bytes = &**inner {
                statements.push(format!("raw.{member} = {};", self.list_pointer(inner, &format!("(*{ident})"))?));
                statements.push(format!("raw.{} = {ident}->size();", count()?));
            } else {
                statements.push(format!("raw.{member} = {};", self.encode(inner, &format!("(*{ident})"), Use::Field)?));
            }
            out.push(format!("if ({ident}) {{\n{}\n}}", indent(&statements.join("\n"), 2)));
            return Ok(());
        }
        match &field.ty {
            TypeRef::List(item) if field.capacity.is_some() => {
                let encoded = self.encode(item, "item", Use::Field)?;
                let capture = if mentions(&encoded, "arena") { "&" } else { "" };
                out.push(format!(
                    "raw.{} = {ident}.to_c(raw.{member}, [{capture}](const auto& item) {{ return {encoded}; }});",
                    count()?
                ));
            }
            TypeRef::List(item) => {
                out.push(format!("raw.{member} = {};", self.list_pointer(&field.ty, &ident)?));
                out.push(format!("raw.{} = {ident}.size();", count()?));
                if let Some(stride) = field.c.as_ref().and_then(|c| c.stride.as_deref()) {
                    let c_item = c_abi::value(self.model, item, Place::Field)?.c();
                    out.push(format!("raw.{stride} = sizeof({c_item});"));
                }
            }
            TypeRef::Bytes => {
                out.push(format!("raw.{member} = {ident}.data();"));
                out.push(format!("raw.{} = {ident}.size();", count()?));
            }
            ty => out.push(format!("raw.{member} = {};", self.encode(ty, &ident, Use::Field)?)),
        }
        Ok(())
    }

    /// The C++ value of `raw`, a C member of `ty`, which a value owns.
    fn decode(&self, ty: &TypeRef, raw: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::NativePointer => raw.to_owned(),
            TypeRef::String | TypeRef::Json => format!("std::string(detail::text({raw}))"),
            TypeRef::WebObject => format!("static_cast<WebObject>({raw})"),
            TypeRef::ErrorKind => format!("detail::errc_of({raw})"),
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String | TypeRef::Json => format!("detail::optional_string({raw})"),
                TypeRef::ErrorKind => format!("detail::optional_errc({raw})"),
                TypeRef::NativePointer => raw.to_owned(),
                TypeRef::NativeId(width) => {
                    let ty = if *width == IdWidth::U32 { "std::uint32_t" } else { "std::uint64_t" };
                    format!("detail::nonzero<{ty}>({raw})")
                }
                TypeRef::WebObject => format!("detail::nonzero<WebObject>({raw})"),
                TypeRef::Ref(id) if self.is_object(inner) => {
                    format!("detail::nonzero<Borrowed<{}>>({raw})", names::ty(id))
                }
                TypeRef::Ref(id) if self.kind(id)?.is_platform_newtype() => {
                    format!("detail::nonzero<{}>({raw})", names::ty(id))
                }
                other => return Err(format!("the C++ emitter decodes no optional {other:?} without a bit")),
            },
            TypeRef::Ref(id) => match self.kind(id)? {
                TypeKind::Enum { .. } | TypeKind::Newtype { .. } => format!("static_cast<{}>({raw})", names::ty(id)),
                TypeKind::Flags { .. } => format!("{}::from_c({raw})", names::ty(id)),
                TypeKind::Object { .. } => format!("Borrowed<{}>({raw})", names::ty(id)),
                TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                    if !self.decoded.contains(id) {
                        return Err(format!("the C++ emitter decodes no `{id}`"));
                    }
                    format!("{}::from_c({raw})", names::ty(id))
                }
                _ => return Err(format!("the C++ emitter decodes no `{id}`")),
            },
            other => return Err(format!("the C++ emitter decodes no {other:?}")),
        })
    }

    /// The C++ value of `field` of `raw`, a C record or options `def`.
    fn field_from_c(&self, def: &TypeDef, field: &Field) -> Result<String, String> {
        let member = format!("raw.{}", field.name);
        let count = || {
            field
                .c
                .as_ref()
                .and_then(|c| c.count.as_deref())
                .map(|count| format!("raw.{count}"))
                .ok_or_else(|| format!("`{}.{}` has no C count", def.id, field.name))
        };
        let list = |ty: &TypeRef| -> Result<String, String> {
            Ok(match ty {
                TypeRef::Bytes => format!("detail::list<std::uint8_t>({member}, {})", count()?),
                TypeRef::List(item) => {
                    let item_type = self.cpp_type(item, Use::Field)?;
                    match field.c.as_ref().and_then(|c| c.stride.as_deref()) {
                        Some(stride) => format!("detail::list<{item_type}>({member}, {}, raw.{stride})", count()?),
                        None => format!("detail::list<{item_type}>({member}, {})", count()?),
                    }
                }
                ty => self.decode(ty, &member)?,
            })
        };
        if let (Some(_), TypeRef::Optional(inner)) = (field.bit.get(), &field.ty) {
            let c_bit = field
                .c
                .as_ref()
                .and_then(|c| c.bit.as_deref())
                .ok_or_else(|| format!("`{}.{}` has a bit but no C name for it", def.id, field.name))?;
            if matches!(**inner, TypeRef::NativePointer) {
                return Ok(format!("(raw.fields & {c_bit}) != 0 ? {member} : nullptr"));
            }
            let ty = self.cpp_type(inner, Use::Field)?;
            return Ok(format!("(raw.fields & {c_bit}) != 0 ? std::optional<{ty}>({}) : std::nullopt", list(inner)?));
        }
        match &field.ty {
            TypeRef::List(_) if field.capacity.is_some() => {
                Ok(format!("{}::from_c({member}, {})", self.field_type(field)?, count()?))
            }
            ty => list(ty),
        }
    }

    /// The C++ type of a field.
    fn field_type(&self, field: &Field) -> Result<String, String> {
        if let (Some(capacity), TypeRef::List(item)) = (&field.capacity, &field.ty) {
            let len = &self.model.constant(capacity).ok_or_else(|| format!("no constant `{capacity}`"))?.c;
            return Ok(format!("FixedList<{}, {len}>", self.cpp_type(item, Use::Field)?));
        }
        self.cpp_type(&field.ty, Use::Field)
    }

    /// Whether every field of options `id` has a default of its own, so
    /// that `{}` is a value of them that a function takes.
    fn has_defaults(&self, id: &str) -> Result<bool, String> {
        let TypeKind::Options { fields, .. } = self.kind(id)? else { return Ok(false) };
        for field in fields {
            let defaulted = match &field.ty {
                TypeRef::Optional(_)
                | TypeRef::List(_)
                | TypeRef::Bytes
                | TypeRef::String
                | TypeRef::Json
                | TypeRef::Wake => true,
                TypeRef::Ref(inner) if matches!(self.kind(inner)?, TypeKind::Options { .. }) => {
                    self.has_defaults(inner)?
                }
                _ => false,
            };
            if !defaulted {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether a C++ value of `ty` compares with `==`: a callback doesn't.
    fn comparable(&self, ty: &TypeRef, seen: &mut Vec<String>) -> bool {
        match ty {
            TypeRef::Wake => false,
            TypeRef::List(inner) | TypeRef::Optional(inner) => self.comparable(inner, seen),
            TypeRef::Ref(id) => {
                if seen.contains(id) {
                    return true;
                }
                seen.push(id.clone());
                match self.kind(id) {
                    Ok(TypeKind::Registration { .. } | TypeKind::Callback { .. }) => false,
                    Ok(TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) => {
                        fields.iter().all(|field| self.comparable(&field.ty, seen))
                    }
                    Ok(TypeKind::Union { variants, .. }) => variants
                        .iter()
                        .filter_map(|variant| variant.payload.as_ref())
                        .all(|payload| self.comparable(payload, seen)),
                    _ => true,
                }
            }
            _ => true,
        }
    }

    /// Whether decoding a C value of `ty` can fail: a union's kind may be
    /// one that this binding doesn't know.
    fn decode_fails(&self, ty: &TypeRef) -> bool {
        fn walk(emitter: &Emitter<'_, '_>, ty: &TypeRef, seen: &mut Vec<String>) -> bool {
            match ty {
                TypeRef::Optional(inner) | TypeRef::List(inner) => walk(emitter, inner, seen),
                TypeRef::Ref(id) if !seen.contains(id) => {
                    seen.push(id.clone());
                    match emitter.kind(id) {
                        Ok(TypeKind::Union { .. }) => true,
                        Ok(TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) => {
                            fields.iter().any(|field| walk(emitter, &field.ty, seen))
                        }
                        _ => false,
                    }
                }
                _ => false,
            }
        }
        walk(self, ty, &mut Vec::new())
    }

    /// A record or options type: an aggregate of its fields.
    fn record(&self, def: &TypeDef, sized: bool, fields: &[Field]) -> Result<Class, String> {
        let name = names::ty(&def.id);
        let c_type = &def.c.name;
        c_abi::record_members(self.model, def)?;
        let options = matches!(def.kind, TypeKind::Options { .. });
        let mut declaration = self.doc(&def.doc, c_type, 0);
        let _ = writeln!(declaration, "struct {name} {{\n  using c_type = {c_type};\n");
        let mut after = BTreeSet::new();
        for field in fields {
            declaration.push_str(&self.docs.comment(&field.doc, &Extra::default(), 2));
            let ty = self.field_type(field)?;
            let init = if field.capacity.is_some() { "" } else { self.initializer(&field.ty) };
            let _ = writeln!(declaration, "  {ty} {}{init};", names::ident(&field.name));
            self.held(&field.ty, &mut after);
        }
        let mut definitions = String::new();
        let encoded = self.encoded.contains(&def.id);
        let decoded = self.decoded.contains(&def.id);
        if encoded {
            let arena = fields.iter().any(|field| self.field_needs_arena(field));
            let (param, doc) = if arena {
                (
                    "Arena& arena",
                    "The C value of the record, which points into its text and lists, and\n  /// into `arena`'s memory.",
                )
            } else {
                ("", "The C value of the record, which points into its text and lists.")
            };
            let doc = if options { doc.replace("the record", "the options") } else { doc.to_owned() };
            let _ = writeln!(declaration, "\n  /// {doc}\n  [[nodiscard]] {c_type} to_c({param}) const;");
            let mut statements = vec![format!("{c_type} raw{{}};")];
            if sized {
                statements.push("raw.size = sizeof(raw);".to_owned());
            }
            for field in fields {
                self.field_to_c(def, field, &mut statements)?;
            }
            statements.push("return raw;".to_owned());
            let _ = write!(
                definitions,
                "\ninline {c_type} {name}::to_c({param}) const {{\n{}\n}}\n",
                indent(&statements.join("\n"), 2)
            );
        }
        if decoded {
            let mut doc = "The value of `raw`, the C form of one, with a copy of its text and lists.".to_owned();
            if self.decode_fails(&TypeRef::Ref(def.id.clone())) {
                doc.push_str(
                    " Throws `Errc::failed` for a kind of union that this binding doesn't know, of a newer library's.",
                );
            }
            declaration.push('\n');
            declaration.push_str(&docs::plain(&doc, 2));
            let _ = writeln!(declaration, "  [[nodiscard]] static {name} from_c(const {c_type}& raw);");
            let mut values = Vec::new();
            for field in fields {
                values.push(format!(".{} = {},", names::ident(&field.name), self.field_from_c(def, field)?));
            }
            let body = if values.is_empty() {
                "  static_cast<void>(raw);\n  return {};".to_owned()
            } else {
                format!("  return {{\n{}\n  }};", indent(&values.join("\n"), 4))
            };
            let _ = write!(definitions, "\ninline {name} {name}::from_c(const {c_type}& raw) {{\n{body}\n}}\n");
        }
        if self.comparable(&TypeRef::Ref(def.id.clone()), &mut Vec::new()) {
            let _ = writeln!(declaration, "\n  friend bool operator==(const {name}&, const {name}&) = default;");
        }
        declaration.push_str("};\n");
        Ok(Class { id: def.id.clone(), declaration, definitions, after })
    }

    fn union(&self, def: &TypeDef, sized: bool, variants: &[Variant]) -> Result<Class, String> {
        let name = names::ty(&def.id);
        let c_type = &def.c.name;
        c_abi::union_members(self.model, def)?;
        let kind = def.c.kind.as_deref().ok_or_else(|| format!("`{}` has no C kind enum", def.id))?;
        let mut declaration = self.doc(&def.doc, c_type, 0);
        let _ = write!(
            declaration,
            "class {name} {{\n public:\n  using c_type = {c_type};\n\n  /// The kind of a {}.\n  ///\n  /// C: \
             `{kind}`\n  enum class Kind : std::uint32_t {{\n",
            words(&def.id)
        );
        for variant in variants {
            let _ = writeln!(declaration, "    {} = {},", names::ident(&variant.name), variant.c);
        }
        declaration.push_str("  };\n");
        let comparable = self.comparable(&TypeRef::Ref(def.id.clone()), &mut Vec::new());
        let mut after = BTreeSet::new();
        let mut alternatives = Vec::new();
        for variant in variants {
            let alternative = names::ty(&variant.name);
            let extra = Extra { platforms: variant.platforms.as_deref(), ..Extra::default() };
            declaration.push('\n');
            declaration.push_str(&self.docs.comment(&variant.doc, &extra, 2));
            let _ = writeln!(
                declaration,
                "  struct {alternative} {{\n    static constexpr Kind kind = Kind::{};",
                names::ident(&variant.name)
            );
            if let Some(payload) = &variant.payload {
                let ty = self.cpp_type(payload, Use::Field)?;
                let _ = writeln!(declaration, "\n    {ty} value{};", self.initializer(payload));
                self.held(payload, &mut after);
            }
            if comparable {
                let _ = writeln!(
                    declaration,
                    "\n    friend bool operator==(const {alternative}&, const {alternative}&) = default;"
                );
            }
            declaration.push_str("  };\n");
            alternatives.push(alternative);
        }
        let _ = writeln!(declaration, "\n  using Variant = std::variant<{}>;", alternatives.join(", "));
        // A union holds its first kind until it's given another, unless that
        // kind's payload is an object, which has no default.
        let first_default = variants
            .first()
            .is_none_or(|variant| !variant.payload.as_ref().is_some_and(|payload| self.is_object(payload)));
        if first_default {
            let _ = writeln!(declaration, "\n  /// A {} of the first kind.\n  {name}() = default;", words(&def.id));
        }
        for alternative in &alternatives {
            let _ = writeln!(
                declaration,
                "  // NOLINTNEXTLINE(*-explicit-constructor)\n  {name}({alternative} alternative)\n      : \
                 value_(std::move(alternative)) {{}}"
            );
        }
        let _ = write!(
            declaration,
            "\n  /// The union's kind.\n  [[nodiscard]] Kind kind() const noexcept {{\n    return std::visit(\n      \
             [](const auto& alternative) {{ return alternative.kind; }}, value_\n    );\n  }}\n\n  /// The union's \
             value: one of its kinds' structs.\n  [[nodiscard]] const Variant& value() const noexcept {{ return value_; \
             }}\n\n  /// The value of kind `Alternative`, or null when the union is of another.\n  template <class \
             Alternative>\n  [[nodiscard]] const Alternative* get_if() const noexcept {{\n    return \
             std::get_if<Alternative>(&value_);\n  }}\n"
        );
        let mut definitions = String::new();
        if self.encoded.contains(&def.id) {
            let arena =
                variants.iter().filter_map(|variant| variant.payload.as_ref()).any(|payload| self.needs_arena(payload));
            let (param, doc) = if arena {
                (
                    "Arena& arena",
                    "The C value of the union, which points into its text and lists, and\n  /// into `arena`'s memory.",
                )
            } else {
                ("", "The C value of the union, which points into its text and lists.")
            };
            let _ = writeln!(declaration, "\n  /// {doc}\n  [[nodiscard]] {c_type} to_c({param}) const;");
            let mut statements = vec![format!("{c_type} raw{{}};")];
            if sized {
                statements.push("raw.size = sizeof(raw);".to_owned());
            }
            statements.push(format!("raw.kind = static_cast<{kind}>(kind());"));
            let mut branches = Vec::new();
            for (variant, alternative) in variants.iter().zip(&alternatives) {
                if let Some(payload) = &variant.payload {
                    let value = self.encode(payload, "alternative->value", Use::Field)?;
                    branches.push(format!(
                        "if (const auto* alternative = get_if<{alternative}>()) {{\n  raw.data.{} = {value};\n}}",
                        variant.name
                    ));
                }
            }
            if !branches.is_empty() {
                // Separate statements, so that no `alternative` hides another.
                statements.push(branches.join("\n"));
            }
            statements.push("return raw;".to_owned());
            let _ = write!(
                definitions,
                "\ninline {c_type} {name}::to_c({param}) const {{\n{}\n}}\n",
                indent(&statements.join("\n"), 2)
            );
        }
        if self.decoded.contains(&def.id) {
            let _ = writeln!(
                declaration,
                "\n  /// The value of `raw`, the C form of one, with a copy of its text and lists.\n  /// Throws \
                 `Errc::failed` for a kind that this binding doesn't know, of a newer\n  /// library's.\n  \
                 [[nodiscard]] static {name} from_c(const {c_type}& raw);"
            );
            let mut cases = Vec::new();
            for (variant, alternative) in variants.iter().zip(&alternatives) {
                let value = match &variant.payload {
                    Some(payload) => {
                        format!("{alternative}{{{}}}", self.decode(payload, &format!("raw.data.{}", variant.name))?)
                    }
                    None => format!("{alternative}{{}}"),
                };
                cases.push(format!("  case {}:\n    return {value};", variant.c));
            }
            let _ = write!(
                definitions,
                "\ninline {name} {name}::from_c(const {c_type}& raw) {{\n  switch (raw.kind) {{\n{}\n    default:\n      \
                 throw Error(\n        Errc::failed, \"the library gave a kind of {} that this binding doesn't know\"\n      \
                 );\n  }}\n}}\n",
                indent(&cases.join("\n"), 2),
                words(&def.id)
            );
        }
        if comparable {
            let _ = writeln!(declaration, "\n  friend bool operator==(const {name}&, const {name}&) = default;");
        }
        declaration.push_str("\n private:\n  Variant value_;\n};\n");
        Ok(Class { id: def.id.clone(), declaration, definitions, after })
    }

    /// A callback's `std::function` alias.
    fn callback(&self, def: &TypeDef) -> Result<String, String> {
        let TypeKind::Callback { method_doc, params, returns, synchronous, .. } = &def.kind else {
            return Err(format!("`{}` is no callback", def.id));
        };
        // The C form, which fails for what C has no form for yet.
        c_abi::callback_params(self.model, params)?;
        let out = c_abi::callback_out(self.model, def)?;
        let returns_cpp = match returns {
            Some(ty) => self.cpp_type(ty, Use::Result)?,
            None => "void".to_owned(),
        };
        let mut cpp_params = Vec::new();
        for param in params {
            cpp_params.push(format!("{} {}", self.callback_param_type(param)?, names::ident(&param.name)));
        }
        let mut notes = Vec::new();
        let lent: Vec<String> = params
            .iter()
            .filter(|param| param.pass == Pass::Lent || matches!(param.ty, TypeRef::List(_)))
            .map(|param| format!("`{}`", names::ident(&param.name)))
            .collect();
        if !lent.is_empty() {
            let verb = if lent.len() == 1 { "is" } else { "are" };
            notes.push(format!("{} {verb} valid only until the callback returns.", join_and(&lent)));
        }
        let given: Vec<String> = params
            .iter()
            .filter(|param| param.pass == Pass::Owned && self.is_object(&param.ty))
            .map(|param| format!("`{}`", names::ident(&param.name)))
            .collect();
        if !given.is_empty() {
            notes.push(format!("The callback owns {}.", join_and(&given)));
        }
        if *synchronous {
            notes.push("The library waits for the callback to return.".to_owned());
        }
        if returns.is_some() {
            notes.push(
                "An exception that leaves the callback makes the library go on as if it had no callback.".to_owned(),
            );
        } else {
            notes.push("An exception that leaves the callback ends the program.".to_owned());
        }
        if out.as_ref().is_some_and(|out| out.name == "out_response") {
            notes.push("The library copies the result before the callback returns.".to_owned());
        }
        let mut doc = def.doc.clone();
        for part in [&method_doc.summary, &method_doc.body] {
            if !part.is_empty() {
                if !doc.body.is_empty() {
                    doc.body.push_str("\n\n");
                }
                doc.body.push_str(part);
            }
        }
        let mut source = self.docs.comment(&doc, &Extra { notes, c: Some(&def.c.name), ..Extra::default() }, 0);
        let _ =
            writeln!(source, "using {} = std::function<{returns_cpp}({})>;", names::ty(&def.id), cpp_params.join(", "));
        Ok(source)
    }

    /// The lambda that C calls for callback `id`, whose user data holds a
    /// `std::function` of its alias.
    fn trampoline(&self, id: &str) -> Result<String, String> {
        let def = self.model.ty(id)?;
        let TypeKind::Callback { params, returns, .. } = &def.kind else {
            return Err(format!("`{id}` is no callback"));
        };
        let mut c_params = c_abi::callback_params(self.model, params)?;
        let out = c_abi::callback_out(self.model, def)?;
        c_params.extend(out.clone());
        let returns_status = c_abi::callback_returns_status(def);
        let alias = names::ty(id);
        // Not `callback`, which an options struct's member of that name would
        // shadow when the lambda sits in its `to_c`.
        let mut statements = vec![format!("const auto& boxed = detail::unbox<{alias}>(user_data);")];
        let mut args = Vec::new();
        let fail = if returns_status { "return MLN_STATUS_NATIVE_ERROR;" } else { "return;" };
        for param in params {
            let name = &param.name;
            let value = match &param.ty {
                TypeRef::String | TypeRef::Json => format!("detail::text({name})"),
                TypeRef::Optional(inner) if matches!(**inner, TypeRef::String | TypeRef::Json) => {
                    format!("detail::optional_text({name})")
                }
                TypeRef::Bytes => {
                    let count = param.c_count.as_deref().ok_or_else(|| format!("`{name}` has no C count"))?;
                    format!("detail::bytes({name}, {count})")
                }
                TypeRef::List(item) => {
                    let item_type = self.cpp_type(item, Use::Field)?;
                    let view =
                        matches!(&**item, TypeRef::Ref(id) if self.model.ty(id).is_ok_and(|def| def.c.list.is_some()));
                    if view {
                        format!("Strided<{item_type}>::from_list(*{name})")
                    } else {
                        let count = param.c_count.as_deref().ok_or_else(|| format!("`{name}` has no C count"))?;
                        if matches!(**item, TypeRef::Prim(_)) {
                            format!("std::span<const {item_type}>({name}, {count})")
                        } else {
                            format!("Strided<{item_type}>({name}, sizeof(*{name}), {count})")
                        }
                    }
                }
                TypeRef::Ref(object) if self.is_object(&param.ty) => {
                    if param.pass == Pass::Owned {
                        format!("{}(adopt, {name})", names::ty(object))
                    } else {
                        format!("*Borrowed<{}>({name})", names::ty(object))
                    }
                }
                TypeRef::Optional(inner) if !c_abi::holds_none(self.model, inner)? => {
                    format!("detail::optional_from<{}>({name})", self.cpp_type(inner, Use::Field)?)
                }
                ty => {
                    let raw = if let CType::Pointer { .. } = c_abi::value(self.model, ty, Place::CallbackParam)? {
                        format!("*{name}")
                    } else {
                        name.clone()
                    };
                    self.decode(ty, &raw)?
                }
            };
            if self.decode_fails(&param.ty) && !matches!(param.ty, TypeRef::List(_)) {
                let local = format!("decoded_{name}");
                statements.push(format!(
                    "const auto {local} = detail::try_decode([&] {{ return {value}; }});\nif (!{local}) {{\n  // A kind \
                     that this binding doesn't know, of a newer library's.\n  {fail}\n}}"
                ));
                args.push(format!("*{local}"));
            } else {
                args.push(value);
            }
        }
        let call = format!("boxed({})", args.join(", "));
        match (returns, &out) {
            (Some(ty), Some(out)) => {
                let mut answer = vec![format!("const {} result = {call};", self.cpp_type(ty, Use::Result)?)];
                if out.name == "out_response" {
                    answer.extend(self.answer(def, ty)?);
                } else {
                    answer.push(format!("*out_result = {};", self.encode(ty, "result", Use::Field)?));
                    answer.push("return MLN_STATUS_OK;".to_owned());
                }
                statements.push(format!(
                    "try {{\n{}\n}} catch (...) {{\n  return MLN_STATUS_NATIVE_ERROR;\n}}",
                    indent(&answer.join("\n"), 2)
                ));
            }
            _ if returns_status => {
                statements.push(format!("detail::invoke(boxed{});\nreturn MLN_STATUS_OK;", prefixed(&args)));
            }
            _ => statements.push(format!("detail::invoke(boxed{});", prefixed(&args))),
        }
        let c_params: Vec<String> = c_params.iter().map(|member| member.ty.declare(&member.name)).collect();
        let returns = if returns_status { " -> mln_status" } else { "" };
        Ok(format!("[]({}) noexcept{returns} {{\n{}\n}}", c_params.join(", "), indent(&statements.join("\n"), 2)))
    }

    /// The statements that answer synchronous callback `def` through its
    /// response with `result`, of `ty`: each item of a list pushed, or the
    /// value set, as C copies them.
    fn answer(&self, def: &TypeDef, ty: &TypeRef) -> Result<Vec<String>, String> {
        let (function, signature, answering) = c_abi::response_function(self.model, def)?;
        let (item, value) = match answering {
            c_abi::Answering::Push => {
                let TypeRef::List(item) = ty else { return Err(format!("`{}` pushes no list", def.id)) };
                (&**item, "item")
            }
            c_abi::Answering::Set => (ty, "result"),
        };
        let c_value = &signature.params[1].ty;
        let (raw_type, argument) = match c_value {
            CType::Pointer { to, .. } => (to.c(), "&answer"),
            ty => (ty.c(), "answer"),
        };
        let encoded = self.encode(item, value, Use::Field)?;
        let mut statements = Vec::new();
        if mentions(&encoded, "arena") {
            statements.push("Arena arena;".to_owned());
        }
        statements.push(format!("const {raw_type} answer = {encoded};"));
        Ok(match answering {
            c_abi::Answering::Push => {
                statements.push(format!("const mln_status status = {function}(out_response, {argument}, nullptr);"));
                statements.push("if (status != MLN_STATUS_OK) return status;".to_owned());
                vec![
                    format!("for (const auto& item : result) {{\n{}\n}}", indent(&statements.join("\n"), 2)),
                    "return MLN_STATUS_OK;".to_owned(),
                ]
            }
            c_abi::Answering::Set => {
                statements.push(format!("return {function}(out_response, {argument}, nullptr);"));
                statements
            }
        })
    }

    fn registration(
        &self,
        def: &TypeDef,
        callback: &str,
        optional_callback: bool,
        fields: &[Field],
    ) -> Result<Class, String> {
        let name = names::ty(&def.id);
        let c_type = &def.c.name;
        let TypeKind::Callback { synchronous, .. } = self.kind(callback)? else {
            return Err(format!("`{}` registers `{callback}`, which is no callback", def.id));
        };
        if let Some(reason) = self.skipped_types.get(callback) {
            return Err(format!("`{callback}` is left out: {reason}"));
        }
        c_abi::registration_members(self.model, callback, *synchronous, fields)?;
        let rules = c_abi::rules_fields(self.model, callback)?;
        let alias = names::ty(callback);
        let field = names::ident(REGISTRATION_CALLBACK);
        let mut declaration = self.doc(&def.doc, c_type, 0);
        let callback_doc = if optional_callback {
            "The callback that the library calls, or none."
        } else if rules.is_empty() {
            "The callback that the library calls."
        } else {
            "The callback that the library calls, or none for the rules that follow,\n  /// which stand in for it."
        };
        let _ = writeln!(
            declaration,
            "struct {name} {{\n  using c_type = {c_type};\n\n  /// {callback_doc}\n  {alias} {field};"
        );
        if !synchronous {
            declaration.push_str(
                "  /// The queue whose dispatch runs the callback, or null to run it on the\n  /// library's \
                 threads.\n  const DeliveryQueue* queue = nullptr;\n",
            );
        }
        let mut after = BTreeSet::new();
        for field in rules.iter().chain(fields) {
            declaration.push_str(&self.docs.comment(&field.doc, &Extra::default(), 2));
            let ty = self.field_type(field)?;
            let init = if field.capacity.is_some() { "" } else { self.initializer(&field.ty) };
            let _ = writeln!(declaration, "  {ty} {}{init};", names::ident(&field.name));
            self.held(&field.ty, &mut after);
        }
        let _ = writeln!(
            declaration,
            "\n  /// The C value of the registration, whose user data, which holds a copy of\n  /// the callback, \
             `arena` holds until the call that takes it commits it.\n  [[nodiscard]] {c_type} to_c(Arena& arena) \
             const;\n}};"
        );
        let mut statements = vec![format!("{c_type} raw{{}};"), "raw.size = sizeof(raw);".to_owned()];
        statements.push(format!(
            "if ({field}) {{\n  raw.{REGISTRATION_CALLBACK} = {};\n  raw.user_data = \
             arena.hold(detail::box({field}));\n  raw.release_user_data = detail::release_user_data;\n}}",
            indent(&self.trampoline(callback)?, 2).trim_start()
        ));
        if !synchronous {
            statements.push("raw.queue = detail::queue_of(queue);".to_owned());
        }
        for field in rules.iter().chain(fields) {
            self.field_to_c(def, field, &mut statements)?;
        }
        statements.push("return raw;".to_owned());
        let definitions = format!(
            "\ninline {c_type} {name}::to_c(Arena& arena) const {{\n{}\n}}\n",
            indent(&statements.join("\n"), 2)
        );
        Ok(Class { id: def.id.clone(), declaration, definitions, after })
    }

    fn object(&self, def: &TypeDef, phases: Phases) -> Result<Class, String> {
        let name = names::ty(&def.id);
        let c_type = &def.c.name;
        let owned: Vec<&Function> = {
            // The object's own module's functions, then those of impls in
            // other modules.
            let mut functions: Vec<&Function> = c_abi::module_functions(self.model, &def.module)
                .into_iter()
                .filter_map(|entry| match entry {
                    ModuleFunction::Function(function) if function.owner.as_deref() == Some(def.id.as_str()) => {
                        Some(function)
                    }
                    _ => None,
                })
                .collect();
            functions.extend(self.api().functions.iter().filter(|function| {
                function.owner.as_deref() == Some(def.id.as_str()) && function.module != def.module
            }));
            functions
        };
        let retiring: Vec<&Function> = owned.iter().copied().filter(|function| function.retires).collect();
        let (teardown, note) = if retiring.is_empty() {
            match phases {
                Phases::One => {
                    let release = def.c.release.as_deref().ok_or_else(|| format!("`{}` has no C release", def.id))?;
                    (format!("{release}(handle);"), "Destroying the object releases it.".to_owned())
                }
                Phases::Two => {
                    let dispose = owned
                        .iter()
                        .find(|function| function.role == Role::Dispose)
                        .ok_or_else(|| format!("`{}` has two phases but no dispose", def.id))?;
                    if !dispose.params.is_empty() {
                        return Err(format!("`{}` takes parameters", dispose.id));
                    }
                    let release = owned.iter().find(|function| function.role == Role::Release);
                    let note = match release {
                        Some(release) => format!(
                            "Destroying the object disposes of it, which finishes its teardown in the background: \
                             `{}()` tears it down in order, and completes once the teardown finishes.",
                            names::ident(&release.name)
                        ),
                        None => "Destroying the object disposes of it.".to_owned(),
                    };
                    (format!("static_cast<void>({}(handle, nullptr));", dispose.c), note)
                }
            }
        } else {
            // The method that ends the object without a result of its own,
            // which a host that does nothing with the object means.
            let ender = retiring
                .iter()
                .find(|function| function.name == "discard")
                .or_else(|| retiring.iter().find(|function| function.params.is_empty()))
                .copied();
            let enders = join_or(
                &retiring.iter().map(|function| format!("`{}()`", names::ident(&function.name))).collect::<Vec<_>>(),
            );
            match ender {
                Some(ender) if ender.params.is_empty() => (
                    format!("static_cast<void>({}(handle, nullptr));", ender.c),
                    format!("Destroying the object calls `{}()`, unless {enders} ended it.", names::ident(&ender.name)),
                ),
                _ => ("static_cast<void>(handle);".to_owned(), format!("End the object with {enders}.")),
            }
        };
        let mut doc = self.docs.comment(&def.doc, &Extra { notes: vec![note], c: Some(c_type), ..Extra::default() }, 0);
        let _ = writeln!(doc, "class {name} {{\n public:\n  using c_type = {c_type};");
        let mut declaration = doc;
        let mut definitions = String::new();
        let mut after = BTreeSet::new();
        for function in owned {
            if self.skipped_functions.contains_key(&function.id) {
                continue;
            }
            // A method that the binding leaves out leaves its object in;
            // `plan` records why.
            let Ok(wrapper) = self.function(function) else { continue };
            after.extend(wrapper.defaulted.iter().cloned());
            declaration.push('\n');
            declaration.push_str(&wrapper.doc);
            declaration.push_str(&member_declaration(&wrapper));
            definitions.push('\n');
            definitions.push_str(&member_definition(&name, &wrapper));
        }
        let _ = write!(
            declaration,
            "\n  /// Takes over `handle`, which the object then tears down.\n  {name}(Adopt /*tag*/, {c_type} handle) \
             noexcept : handle_(handle) {{}}\n\n  /// The C API's handle, or the null handle once the object is moved \
             or\n  /// ended.\n  [[nodiscard]] {c_type} handle() const noexcept {{ return handle_.get(); }}\n\n  /// \
             Gives up the C API's handle without tearing it down.\n  [[nodiscard]] {c_type} into_handle() && noexcept \
             {{ return handle_.release(); }}\n\n private:\n  static void teardown({c_type} handle) noexcept;\n\n  using \
             Handle = detail::UniqueHandle<{c_type}, &teardown>;\n  Handle handle_;\n}};\n"
        );
        let _ = write!(definitions, "\ninline void {name}::teardown({c_type} handle) noexcept {{\n  {teardown}\n}}\n");
        Ok(Class { id: def.id.clone(), declaration, definitions, after })
    }

    /// The C++ form of `function`.
    fn function(&self, function: &Function) -> Result<Wrapper, String> {
        let signature = c_abi::signature(self.model, function)?;
        let constructor = self.docs.constructors.contains(&function.id);
        let name = if constructor {
            names::ty(function.owner.as_deref().unwrap_or_default())
        } else {
            names::ident(&function.name)
        };
        if let (Returns::Value(_), Some(result)) = (&signature.returns, &function.result) {
            let returns = self.cpp_type(result, Use::Result)?;
            let value = self.decode(result, &format!("{}()", function.c))?;
            let extra = Extra { platforms: function.platforms.as_deref(), c: Some(&function.c), ..Extra::default() };
            return Ok(Wrapper {
                doc: self.docs.comment(&function.doc, &extra, member_indent(function)),
                attributes: "[[nodiscard]] ".to_owned(),
                returns,
                name,
                params: Vec::new(),
                defaults: BTreeMap::new(),
                qualifiers: String::new(),
                body: vec![format!("return {value};")],
                defaulted: BTreeSet::new(),
            });
        }
        let mut params: Vec<String> = Vec::new();
        let mut defaults: BTreeMap<usize, String> = BTreeMap::new();
        let mut defaulted = BTreeSet::new();
        let mut statements: Vec<String> = Vec::new();
        let mut args: Vec<String> = Vec::new();
        let mut qualifiers = String::new();
        let queued: Vec<&str> =
            c_abi::queued_registrations(self.model, function)?.iter().map(|param| param.name.as_str()).collect();
        if let Some(owner) = &function.owner
            && function.role != Role::Constructor
        {
            let owner = self.model.ty(owner)?;
            if function.consumes {
                statements.push(format!("const {} handle = handle_.release();", owner.c.name));
                args.push("handle".to_owned());
                qualifiers = " &&".to_owned();
            } else {
                args.push("handle()".to_owned());
                if !function.retires {
                    qualifiers = " const".to_owned();
                }
            }
        }
        for param in &function.params {
            let ident = names::ident(&param.name);
            params.push(format!("{} {ident}", self.param_type(param)?));
            let raw = format!("raw_{}", param.name);
            match &param.ty {
                TypeRef::List(_) | TypeRef::Bytes => {
                    args.push(self.list_pointer(&param.ty, &ident)?);
                    args.push(format!("{ident}.size()"));
                }
                TypeRef::Ref(id) => {
                    let def = self.model.ty(id)?;
                    match &def.kind {
                        TypeKind::Object { .. } if param.pass == Pass::Consumed => {
                            args.push(format!("std::move({ident}).into_handle()"));
                        }
                        TypeKind::Record { .. }
                        | TypeKind::Options { .. }
                        | TypeKind::Union { .. }
                        | TypeKind::Registration { .. } => {
                            let encoded = self.encode(&param.ty, &ident, Use::Param)?;
                            if let CType::Pointer { .. } = c_abi::value(self.model, &param.ty, Place::Param)? {
                                statements.push(format!("const {} {raw} = {encoded};", def.c.name));
                                args.push(format!("&{raw}"));
                            } else {
                                args.push(encoded);
                            }
                            if matches!(def.kind, TypeKind::Options { .. }) && self.has_defaults(id)? {
                                defaults.insert(params.len() - 1, "{}".to_owned());
                                defaulted.insert(id.clone());
                            }
                        }
                        _ => args.push(self.encode(&param.ty, &ident, Use::Param)?),
                    }
                }
                TypeRef::Optional(inner) if !c_abi::holds_none(self.model, inner)? => {
                    // A pointer to the C value, null for none.
                    let c_type = c_abi::value(self.model, inner, Place::Field)?.c();
                    let encoded = self.encode(inner, &format!("(*{ident})"), Use::Param)?;
                    if encoded == format!("(*{ident})") {
                        // The value is its C value.
                        args.push(format!("{ident} ? &*{ident} : nullptr"));
                    } else {
                        statements
                            .push(format!("std::optional<{c_type}> {raw};\nif ({ident}) {{\n  {raw} = {encoded};\n}}"));
                        args.push(format!("{raw} ? &*{raw} : nullptr"));
                    }
                }
                ty => args.push(self.encode(ty, &ident, Use::Param)?),
            }
        }
        let mut returns = "void".to_owned();
        let mut ending: Vec<String> = Vec::new();
        let mut text = false;
        let mut notes = Vec::new();
        let decode_fails = match &function.result {
            Some(TypeRef::Completion(_) | TypeRef::Started(_)) | None => false,
            Some(result) => self.decode_fails(result),
        };
        let consumed: Vec<String> = function
            .params
            .iter()
            .filter(|param| param.pass == Pass::Consumed)
            .map(|param| format!("`{}`", names::ident(&param.name)))
            .collect();
        if function.consumes {
            notes.push("The call ends the object whatever it returns.".to_owned());
        }
        if !consumed.is_empty() {
            notes.push(format!("The call ends {} whatever it returns.", join_and(&consumed)));
        }
        if function.retires {
            notes.push(
                "The call ends the object once it succeeds, and leaves it to call again after a failure.".to_owned(),
            );
        }
        match &function.result {
            None => {}
            // A dispose's completion stays with C, which retires the handle
            // once the teardown ends.
            Some(TypeRef::Completion(None)) if function.role == Role::Dispose => {}
            Some(TypeRef::Completion(value)) => {
                let value = match value.as_deref() {
                    Some(value) => self.completion_type(value)?,
                    None => "void".to_owned(),
                };
                params.push(format!("Completion<{value}> completion"));
                if function.execution == Execution::Command {
                    defaults.insert(params.len() - 1, "{}".to_owned());
                    notes.push("`completion` may be empty when the caller doesn't need the result.".to_owned());
                    statements.push(
                        "std::optional<mln_completion> raw_completion;\nif (completion) {\n  raw_completion = \
                         std::move(completion).to_c(arena);\n}"
                            .to_owned(),
                    );
                    args.push("raw_completion ? &*raw_completion : nullptr".to_owned());
                } else {
                    statements
                        .push("const mln_completion raw_completion = std::move(completion).to_c(arena);".to_owned());
                    args.push("&raw_completion".to_owned());
                }
            }
            Some(TypeRef::Started(object)) => {
                returns = self.cpp_type(object, Use::Result)?;
                let c_type = c_abi::value(self.model, object, Place::Field)?.c();
                notes.push("Returns the new object at once; `completion` runs once it's ready.".to_owned());
                params.push("Completion<void> completion".to_owned());
                statements.push(format!("{c_type} out{{}};"));
                statements.push("const mln_completion raw_completion = std::move(completion).to_c(arena);".to_owned());
                args.push("&out".to_owned());
                args.push("&raw_completion".to_owned());
                ending.push(format!("return {returns}(adopt, out);"));
            }
            Some(TypeRef::List(item)) if function.result_len.is_some() => {
                let input = names::ident(function.result_len.as_deref().unwrap_or_default());
                let c_item = c_abi::value(self.model, item, Place::Field)?.c();
                let item_type = self.cpp_type(item, Use::Field)?;
                returns = format!("std::vector<{item_type}>");
                statements.push(format!("std::vector<{c_item}> out({input}.size());"));
                args.push("out.data()".to_owned());
                ending.push(format!("return detail::list<{item_type}>(out.data(), out.size());"));
                notes.push(format!("The result holds as many values as `{input}`."));
            }
            Some(TypeRef::List(item)) => {
                let TypeRef::Ref(id) = &**item else {
                    return Err(format!("the C++ emitter returns no list of {item:?}"));
                };
                let view = self.model.ty(id)?.c.list.as_deref().ok_or_else(|| format!("`{id}` has no C list view"))?;
                let item_type = self.cpp_type(item, Use::Field)?;
                returns = format!("std::vector<{item_type}>");
                statements.push(format!("{view} out{{}};\nout.size = sizeof(out);"));
                args.push("&out".to_owned());
                ending.push(format!("return Strided<{item_type}>::from_list(out).to_vector();"));
            }
            Some(TypeRef::String | TypeRef::Json) => {
                text = true;
                returns = "std::string".to_owned();
            }
            Some(TypeRef::Optional(inner)) if matches!(**inner, TypeRef::String | TypeRef::Json) => {
                return Err("the C++ emitter returns no optional text yet".to_owned());
            }
            Some(result @ (TypeRef::Prim(_) | TypeRef::Ref(_) | TypeRef::Optional(_))) => {
                let (value, optional) = match result {
                    TypeRef::Optional(inner) => (&**inner, true),
                    value => (value, false),
                };
                returns = self.cpp_type(result, Use::Result)?;
                let c_type = match value {
                    TypeRef::Ref(id) if matches!(self.kind(id)?, TypeKind::Options { .. }) => {
                        self.model.ty(id)?.c.name.clone()
                    }
                    value => c_abi::value(self.model, value, Place::Field)?.c(),
                };
                let decoded = match value {
                    TypeRef::Ref(id) if self.is_object(value) => {
                        statements.push(format!("{c_type} out{{}};"));
                        if constructor {
                            ending.push("handle_ = Handle(out);".to_owned());
                        } else if optional {
                            ending.push(format!("if (out == {c_type}{{}}) return std::nullopt;"));
                            ending.push(format!("return {}(adopt, out);", names::ty(id)));
                        } else {
                            ending.push(format!("return {}(adopt, out);", names::ty(id)));
                        }
                        None
                    }
                    TypeRef::Ref(id) => {
                        let def = self.model.ty(id)?;
                        statements.push(format!("{c_type} out{{}};"));
                        if let TypeKind::Record { sized: true, .. }
                        | TypeKind::Options { sized: true, .. }
                        | TypeKind::Union { sized: true, .. } = def.kind
                        {
                            statements.push("out.size = sizeof(out);".to_owned());
                        }
                        Some(self.decode(value, "out")?)
                    }
                    value => {
                        statements.push(format!("{c_type} out{{}};"));
                        Some(self.decode(value, "out")?)
                    }
                };
                args.push("&out".to_owned());
                if let Some(decoded) = decoded {
                    if optional && !c_abi::holds_none(self.model, value)? {
                        statements.push("bool has = false;".to_owned());
                        args.push("&has".to_owned());
                        ending.push("if (!has) return std::nullopt;".to_owned());
                    }
                    ending.push(format!("return {decoded};"));
                }
            }
            Some(other) => return Err(format!("the C++ emitter returns no {other:?}")),
        }
        let expected = signature.params.len() - 1 - usize::from(text) * 3;
        if args.len() != expected {
            return Err(format!(
                "`{}`: the C++ emitter passes {} arguments where C takes {expected}",
                function.id,
                args.len()
            ));
        }
        // A trailing run of defaults.
        let mut first_default = params.len();
        while first_default > 0 && defaults.contains_key(&(first_default - 1)) {
            first_default -= 1;
        }
        defaults.retain(|index, _| *index >= first_default);
        let kept: BTreeSet<String> = function
            .params
            .iter()
            .enumerate()
            .filter(|(index, _)| defaults.contains_key(index))
            .filter_map(|(_, param)| match &param.ty {
                TypeRef::Ref(id) => Some(id.clone()),
                _ => None,
            })
            .collect();
        defaulted.retain(|id| kept.contains(id));
        let mut errors_doc = function.errors.clone();
        for name in &queued {
            errors_doc
                .push(ErrorDoc { kind: ErrorKind::InvalidState, doc: format!("when `{name}`'s queue was released.") });
        }
        if decode_fails {
            errors_doc.push(ErrorDoc {
                kind: ErrorKind::Failed,
                doc: "when the result holds a kind of union that this binding doesn't know, of a newer library's."
                    .to_owned(),
            });
        }
        if function.result.as_ref().is_some_and(|result| c_abi::holds_handle(self.model, result))
            && c_abi::lent_result(self.model, function)
        {
            let enders: Vec<String> = self
                .api()
                .functions
                .iter()
                .filter(|method| method.retires && method.owner.is_some() && method.owner == function.owner)
                .map(|method| format!("`{}()`", names::ident(&method.name)))
                .collect();
            let ends = if enders.is_empty() {
                "the object is destroyed".to_owned()
            } else {
                format!("{} ends the object", join_or(&enders))
            };
            notes.push(format!(
                "The objects that the result names stay valid until the next call of this function on this object, \
                 from any thread, or until {ends}."
            ));
        }
        if function.thread_bound {
            notes.push(
                "The object belongs to the first thread that calls one of its thread-bound functions, until it's \
                 destroyed: a call from another thread fails with `Errc::wrong_thread`."
                    .to_owned(),
            );
        }
        if function.role == Role::Dispose && function.result.is_some() {
            notes.push(
                "The functions that take the object after a release take it until the teardown that this starts \
                 ends. A dispose while a release or dispose is pending leaves the object to that teardown."
                    .to_owned(),
            );
        }
        if function.after_release {
            notes.push(
                "It takes the object while a release or dispose of it is pending, until the teardown that it started \
                 ends."
                    .to_owned(),
            );
        }
        let extra = Extra {
            errors: &errors_doc,
            notes,
            completion_errors: &function.completion_errors,
            platforms: function.platforms.as_deref(),
            c: Some(&function.c),
        };
        let doc = self.docs.comment(&function.doc, &extra, member_indent(function));
        let c_function = &function.c;
        let mut body = Vec::new();
        let uses_arena = statements.iter().chain(&args).any(|text| mentions(text, "arena"));
        if uses_arena {
            body.push("Arena arena;".to_owned());
        }
        body.extend(statements);
        if text {
            if uses_arena {
                body.push(format!("std::string text = detail::read_text({c_function}{});", prefixed(&args)));
                body.push("arena.commit();".to_owned());
                body.push("return text;".to_owned());
            } else {
                body.push(format!("return detail::read_text({c_function}{});", prefixed(&args)));
            }
        } else {
            body.push(format!("detail::call({c_function}{});", prefixed(&args)));
            if uses_arena {
                body.push("arena.commit();".to_owned());
            }
            if function.retires {
                body.push("handle_.release();".to_owned());
            }
            body.extend(ending);
        }
        let attributes = if constructor {
            // A constructor that one argument can call doesn't convert.
            let required = params.len() - defaults.len();
            if !params.is_empty() && required <= 1 { "explicit ".to_owned() } else { String::new() }
        } else {
            let mut attributes = String::new();
            if returns != "void" {
                attributes.push_str("[[nodiscard]] ");
            }
            if function.owner.is_some() && function.role == Role::Constructor {
                attributes.push_str("static ");
            }
            attributes
        };
        Ok(Wrapper {
            doc,
            attributes,
            returns: if constructor { String::new() } else { returns },
            name,
            params,
            defaults,
            qualifiers,
            body,
            defaulted,
        })
    }

    /// The C++ type of a completion's value.
    fn completion_type(&self, ty: &TypeRef) -> Result<String, String> {
        c_abi::completion_value(self.model, ty)?;
        self.cpp_type(ty, Use::Result)
    }
}

/// `", a, b"` of `args`, after a function that they follow.
fn prefixed(args: &[String]) -> String {
    let mut out = String::new();
    for arg in args {
        out.push_str(", ");
        out.push_str(arg);
    }
    out
}

/// `items` as alternatives in prose: `a`, `a or b`, `a, b or c`.
fn join_or(items: &[String]) -> String {
    match items.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => items.concat(),
    }
}

/// Whether `text` names `word` as a whole identifier.
fn mentions(text: &str, word: &str) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back().is_none_or(|c| !ident(c));
        let after = text[at + word.len()..].chars().next().is_none_or(|c| !ident(c));
        before && after
    })
}

/// The indent of `function`'s declaration, to which its doc comment wraps
/// so that clang-format keeps the lines as they are: a method's in its
/// class, a free function's at the namespace's.
fn member_indent(function: &Function) -> usize {
    if function.owner.is_some() { 2 } else { 0 }
}

/// `text` with each nonempty line indented by `by` spaces.
fn indent(text: &str, by: usize) -> String {
    let pad = " ".repeat(by);
    let mut out = text
        .lines()
        .map(|line| if line.is_empty() { String::new() } else { format!("{pad}{line}") })
        .collect::<Vec<_>>()
        .join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// The parameters of `wrapper`, with their defaults or without.
fn parameters(wrapper: &Wrapper, defaults: bool) -> String {
    wrapper
        .params
        .iter()
        .enumerate()
        .map(|(index, param)| match wrapper.defaults.get(&index) {
            Some(default) if defaults => format!("{param} = {default}"),
            _ => param.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A method's declaration in its class, after its doc.
fn member_declaration(wrapper: &Wrapper) -> String {
    let returns = if wrapper.returns.is_empty() { String::new() } else { format!("{} ", wrapper.returns) };
    format!("  {}{returns}{}({}){};\n", wrapper.attributes, wrapper.name, parameters(wrapper, true), wrapper.qualifiers)
}

/// A method's definition after its class.
fn member_definition(class: &str, wrapper: &Wrapper) -> String {
    let returns = if wrapper.returns.is_empty() { String::new() } else { format!("{} ", wrapper.returns) };
    format!(
        "inline {returns}{class}::{}({}){} {{\n{}\n}}\n",
        wrapper.name,
        parameters(wrapper, false),
        wrapper.qualifiers,
        indent(&wrapper.body.join("\n"), 2)
    )
}

/// A free function's definition, after its doc.
fn free_function(wrapper: &Wrapper) -> String {
    format!(
        "{}inline {} {}({}) {{\n{}\n}}\n",
        wrapper.attributes,
        wrapper.returns,
        wrapper.name,
        parameters(wrapper, true),
        indent(&wrapper.body.join("\n"), 2)
    )
}

/// `classes` ordered so that each comes after the types it holds, and
/// otherwise as given.
fn ordered(classes: Vec<Class>) -> Vec<Class> {
    let ids: BTreeSet<String> = classes.iter().map(|class| class.id.clone()).collect();
    let mut by_id: BTreeMap<String, Class> = BTreeMap::new();
    let order: Vec<String> = classes.iter().map(|class| class.id.clone()).collect();
    for class in classes {
        by_id.insert(class.id.clone(), class);
    }
    let mut done = BTreeSet::new();
    let mut visiting = BTreeSet::new();
    let mut out = Vec::new();
    for id in &order {
        visit(id, &ids, &mut by_id, &mut done, &mut visiting, &mut out);
    }
    out
}

/// A primitive's C++ type.
/// Moves class `id` of `by_id` to `out` after the classes that it follows,
/// depth first.
fn visit(
    id: &str,
    ids: &BTreeSet<String>,
    by_id: &mut BTreeMap<String, Class>,
    done: &mut BTreeSet<String>,
    visiting: &mut BTreeSet<String>,
    out: &mut Vec<Class>,
) {
    if done.contains(id) || !visiting.insert(id.to_owned()) {
        return;
    }
    let after: Vec<String> = by_id.get(id).map(|class| class.after.iter().cloned().collect()).unwrap_or_default();
    for dependency in after {
        if dependency != id && ids.contains(&dependency) {
            visit(&dependency, ids, by_id, done, visiting, out);
        }
    }
    done.insert(id.to_owned());
    if let Some(class) = by_id.remove(id) {
        out.push(class);
    }
}

fn prim(prim: Prim) -> &'static str {
    match prim {
        Prim::Bool => "bool",
        Prim::U8 => "std::uint8_t",
        Prim::U16 => "std::uint16_t",
        Prim::U32 => "std::uint32_t",
        Prim::U64 => "std::uint64_t",
        Prim::I8 => "std::int8_t",
        Prim::I16 => "std::int16_t",
        Prim::I32 => "std::int32_t",
        Prim::I64 => "std::int64_t",
        Prim::F32 => "float",
        Prim::F64 => "double",
        Prim::Usize => "std::size_t",
    }
}

const HEADER_START: &str = "/// @file
/// MapLibre Native for C++: the binding of mln-rs's C API.
///
/// Generated from mln-rs's binding model by `binding-gen emit cpp`; don't edit
/// it.
///
/// The types and constants are declared in namespace `mln`, and each module's
/// free functions in a namespace of its name, such as `mln::logging`. An
/// object owns its C handle and tears it down when it's destroyed. A function
/// that fails throws `mln::Error`, and a completion receives a `Result`.
/// Callbacks and completions run on the library's threads, or in the dispatch
/// of the `DeliveryQueue` that they name, on a thread of yours.

#ifndef MAPLIBRE_NATIVE_HPP
#define MAPLIBRE_NATIVE_HPP

#include <cstddef>
#include <cstdint>
#include <functional>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <variant>
#include <vector>

#include <maplibre_native_c.h>

#include \"maplibre_native/support.hpp\"

namespace mln {
";

const HEADER_END: &str = "
}  // namespace mln

#endif  // MAPLIBRE_NATIVE_HPP
";

const DUMP_HEADER: &str = "// The public API of the C++ binding, from `binding-gen emit cpp`: the
// declarations of its handwritten runtime, of its generated errors and of its
// generated header, without their bodies or docs.
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot;

    /// What the emitter writes for every kind of item, as the snapshot in
    /// tests/fixtures/surface/cpp has it.
    #[test]
    #[cfg_attr(
        any(target_os = "android", target_env = "ohos"),
        ignore = "reads the fixtures, which the device's copy of this package lacks"
    )]
    fn the_fixture_surface_emits_its_snapshot() {
        let outputs: Vec<(PathBuf, String)> = emit(&snapshot::surface(), &snapshot::cpp_support())
            .unwrap()
            .into_iter()
            .map(|output| (output.path, output.contents))
            .collect();
        snapshot::check_dir(&snapshot::fixtures().join("surface/cpp"), &outputs);
    }

    #[test]
    fn identifiers_are_found_whole() {
        assert!(mentions("arena.list(x)", "arena"));
        assert!(mentions("to_c(arena)", "arena"));
        assert!(!mentions("arena_size", "arena"));
        assert!(!mentions("my_arena", "arena"));
    }

    #[test]
    fn classes_follow_what_they_hold() {
        let class = |id: &str, after: &[&str]| Class {
            id: id.to_owned(),
            declaration: String::new(),
            definitions: String::new(),
            after: after.iter().map(|id| (*id).to_owned()).collect(),
        };
        let order: Vec<String> = ordered(vec![class("a", &["c"]), class("b", &[]), class("c", &["b", "missing"])])
            .into_iter()
            .map(|class| class.id)
            .collect();
        assert_eq!(order, ["b", "c", "a"]);
    }
}
